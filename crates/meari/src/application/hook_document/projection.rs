use super::{PreparedDocument, Roots, evaluate};
use crate::{
    application::{
        hook_expression::Bindings,
        hook_values::{Transaction, Value, ValueKind},
        state_program::{StateProgram, StateProjection},
    },
    domain::{
        Component, Diagnostic, Span,
        component_state::{InstanceHandle, StateValue},
        state_program::{StateBinding, StateEvent},
    },
};
use std::collections::BTreeMap;

pub(super) fn has_runtime_hooks(definition: &Component) -> bool {
    !definition.effects.is_empty()
        || !definition.memos.is_empty()
        || !definition.callbacks.is_empty()
        || !definition.error_boundaries.is_empty()
}

pub(super) fn apply_hook_effect_events(
    candidate: &mut Option<Transaction>,
    bindings: &[StateBinding],
    roots: &mut Roots,
    events: &[StateEvent],
    states_map: &mut BTreeMap<String, StateValue>,
) -> Result<bool, String> {
    let mut changed = false;
    for event in events {
        let binding = bindings
            .iter()
            .find(|b| b.setter == event.setter)
            .ok_or_else(|| format!("effect calls unknown setter `{}`", event.setter))?;
        let expression = event.hook_expression(binding.span).map_err(|d| d.message)?;
        let captured = roots.clone();
        let previous = roots.get(&binding.name);
        let next_root = evaluate(
            candidate,
            &expression,
            Bindings {
                states: &captured,
                previous,
            },
        )
        .map_err(|(d, _)| d.message)?;
        let expected = crate::domain::hook_expression::shape::state(&binding.initial)?;
        let tx = candidate.as_ref().expect("owned transaction");
        let valid = super::shape::accepts(tx, &next_root, &expected).map_err(|e| e.to_string())?;
        if !valid {
            candidate
                .as_mut()
                .expect("owned transaction")
                .reject_expression();
            return Err("effect update result does not satisfy the declared state shape".into());
        }
        let same = match roots.get(&binding.name) {
            Some(old) => tx.same_value(old, &next_root).map_err(|e| e.to_string())?,
            None => false,
        };
        if !same {
            changed = true;
        }
        roots.insert(binding.name.clone(), next_root);
    }
    if changed {
        let tx = candidate.as_ref().expect("owned transaction");
        *states_map = roots_to_state_values(tx, roots, |msg| {
            Diagnostic::unsupported(Span::default(), msg)
        })
        .map_err(|d| d.message)?;
    }
    Ok(changed)
}

pub(super) fn roots_to_state_values(
    tx: &Transaction,
    roots: &BTreeMap<String, Value>,
    fail: impl Fn(&str) -> Diagnostic,
) -> Result<BTreeMap<String, StateValue>, Diagnostic> {
    let mut scalars = BTreeMap::new();
    for (name, root) in roots {
        let value = match tx.kind(root).map_err(|e| fail(&e.to_string()))? {
            ValueKind::Boolean => {
                StateValue::Bool(tx.read_boolean(root).map_err(|e| fail(&e.to_string()))?)
            }
            ValueKind::String => StateValue::String(
                tx.read_text(root)
                    .map_err(|e| fail(&e.to_string()))?
                    .to_owned(),
            ),
            ValueKind::Number => StateValue::Number(
                serde_json::Number::from_f64(
                    tx.read_number(root).map_err(|e| fail(&e.to_string()))?,
                )
                .ok_or_else(|| {
                    fail("nonfinite hook projection requires a numeric expression adapter")
                })?,
            ),
            ValueKind::Array => {
                let mut arr = Vec::new();
                let mut idx = 0usize;
                let mut convertible = true;
                while let Some(item) = tx.element(root, idx).map_err(|e| fail(&e.to_string()))? {
                    idx += 1;
                    match tx.kind(&item).map_err(|e| fail(&e.to_string()))? {
                        ValueKind::String => arr.push(serde_json::Value::String(
                            tx.read_text(&item)
                                .map_err(|e| fail(&e.to_string()))?
                                .to_owned(),
                        )),
                        ValueKind::Record => {
                            let mut obj = serde_json::Map::new();
                            for (key, field) in
                                tx.fields(&item).map_err(|e| fail(&e.to_string()))?
                            {
                                let val = match tx.kind(&field).map_err(|e| fail(&e.to_string()))? {
                                    ValueKind::String => serde_json::Value::String(
                                        tx.read_text(&field)
                                            .map_err(|e| fail(&e.to_string()))?
                                            .to_owned(),
                                    ),
                                    ValueKind::Boolean => serde_json::Value::Bool(
                                        tx.read_boolean(&field)
                                            .map_err(|e| fail(&e.to_string()))?,
                                    ),
                                    ValueKind::Number => serde_json::Number::from_f64(
                                        tx.read_number(&field).map_err(|e| fail(&e.to_string()))?,
                                    )
                                    .map(serde_json::Value::Number)
                                    .ok_or_else(|| fail("nonfinite hook array record number"))?,
                                    _ => {
                                        convertible = false;
                                        break;
                                    }
                                };
                                obj.insert(key.to_owned(), val);
                            }
                            if !convertible {
                                break;
                            }
                            arr.push(serde_json::Value::Object(obj));
                        }
                        _ => {
                            convertible = false;
                            break;
                        }
                    }
                }
                if convertible && !arr.is_empty() {
                    StateValue::Json(serde_json::Value::Array(arr))
                } else {
                    continue;
                }
            }
            ValueKind::Record => continue,
            ValueKind::Undefined | ValueKind::Null => {
                return Err(fail(
                    "nullable hook projection requires a union expression adapter",
                ));
            }
        };
        scalars.insert(name.clone(), value);
    }
    Ok(scalars)
}

impl PreparedDocument {
    pub fn project(
        &self,
        instance: &InstanceHandle,
        definition: &Component,
    ) -> Result<StateProjection, Diagnostic> {
        let fail = |message: &str| Diagnostic::unsupported(definition.root.span, message);
        let state = self
            .instances
            .get(instance)
            .ok_or_else(|| fail("hook projection instance is not mounted"))?;
        if state.bindings != definition.states {
            return Err(fail("hook projection definition changed"));
        }
        let tx = self.values();
        // These are ephemeral scalar render bindings, never an authoritative state snapshot.
        // Collection roots stay in the original candidate and are captured by bound handlers.
        let scalars = roots_to_state_values(tx, &state.roots, fail)?;
        StateProgram::project_with_scheduler(
            definition,
            &scalars,
            &state.scheduler,
            &BTreeMap::new(),
            true,
        )
        .map_err(|message| fail(&message))
    }
}
