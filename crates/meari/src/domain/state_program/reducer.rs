//! Typed payload `useReducer` contracts (`dispatch({ type: "...", ... })`).
use super::super::{
    Diagnostic, Span,
    component_state::{StateType, StateValue},
    hook_expression::Expression,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Declared scalar/structured field expected on a reducer action payload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReducerPayloadField {
    pub name: String,
    pub kind: StateType,
}

/// Runtime or static action payload passed to a payload-bearing `dispatch(...)`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReducerActionPayload {
    pub action_type: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, StateValue>,
}

impl ReducerActionPayload {
    pub fn validate(&self) -> Result<(), String> {
        if self.action_type.trim().is_empty()
            || self.action_type.len() > 256
            || self.action_type.chars().any(char::is_control)
        {
            return Err("reducer action payload requires a non-empty action_type".into());
        }
        for (key, value) in &self.fields {
            if key.trim().is_empty() || key.len() > 256 || key.chars().any(char::is_control) {
                return Err("reducer action payload field name is invalid".into());
            }
            if let StateValue::Structured(expression) = value {
                expression
                    .validate_literal()
                    .map_err(|diagnostic| diagnostic.message)?;
            }
        }
        Ok(())
    }
}

/// One `case "action_type":` transition branch in a declarative `useReducer`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReducerBranch {
    pub action_type: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub payload_fields: Vec<ReducerPayloadField>,
    pub next_state: Expression,
    pub span: Span,
}

impl ReducerBranch {
    pub fn validate(&self) -> Result<(), Diagnostic> {
        if self.action_type.trim().is_empty()
            || self.action_type.len() > 256
            || self.action_type.chars().any(char::is_control)
        {
            return Err(Diagnostic::unsupported(
                self.span,
                "reducer branch requires a non-empty action_type",
            ));
        }
        let mut field_names = BTreeSet::new();
        for field in &self.payload_fields {
            if !super::super::validation::identifier(&field.name)
                || !field_names.insert(&field.name)
            {
                return Err(Diagnostic::unsupported(
                    self.span,
                    "reducer branch has invalid or duplicate payload field",
                ));
            }
        }
        self.next_state.validate()
    }

    pub fn matches_payload(&self, payload: &ReducerActionPayload) -> Result<(), String> {
        if self.action_type != payload.action_type {
            return Err("reducer action type mismatch".into());
        }
        for field in &self.payload_fields {
            let Some(value) = payload.fields.get(&field.name) else {
                return Err(format!("missing reducer payload field: {}", field.name));
            };
            if value.kind() != field.kind {
                return Err(format!(
                    "reducer payload field type mismatch: {}",
                    field.name
                ));
            }
        }
        Ok(())
    }
}

/// Declared `useReducer(reducer, initial)` specification on a component.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReducerSpec {
    pub name: String,
    pub dispatch: String,
    pub initial: StateValue,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub branches: Vec<ReducerBranch>,
    pub span: Span,
}

impl ReducerSpec {
    pub fn validate(&self) -> Result<(), Diagnostic> {
        if !super::super::validation::identifier(&self.name)
            || !super::super::validation::identifier(&self.dispatch)
            || self.name == self.dispatch
        {
            return Err(Diagnostic::unsupported(
                self.span,
                "invalid or colliding reducer state/dispatch identifier",
            ));
        }
        if let StateValue::Structured(expression) = &self.initial {
            expression.validate_literal()?;
        }
        let mut action_types = BTreeSet::new();
        for branch in &self.branches {
            if !action_types.insert(&branch.action_type) {
                return Err(Diagnostic::unsupported(
                    branch.span,
                    "duplicate reducer action_type branch",
                ));
            }
            branch.validate()?;
        }
        Ok(())
    }

    pub fn erase_spans(&mut self) {
        self.span = Span::default();
        if let StateValue::Structured(expression) = &mut self.initial {
            expression.erase_spans();
        }
        for branch in &mut self.branches {
            branch.span = Span::default();
            branch.next_state.erase_spans();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        Component, Node, NodeKind, Prop, PropType, Value,
        component_state::{StateType, StateValue},
        context::ContextConsumer,
        hook_expression::{Entry, Expression, Kind},
        hooks::HookSlot,
        ref_handle::{RefBinding, RefKind},
        state_program::{StateEvent, StateUpdate},
        validation::validate,
    };

    #[test]
    fn reducer_payload_refs_contexts_and_backwards_compat_component_validate() {
        let reducer = ReducerSpec {
            name: "state".into(),
            dispatch: "dispatch".into(),
            initial: StateValue::String("idle".into()),
            branches: vec![ReducerBranch {
                action_type: "select".into(),
                payload_fields: vec![ReducerPayloadField {
                    name: "id".into(),
                    kind: StateType::String,
                }],
                next_state: Expression {
                    span: Span::default(),
                    kind: Kind::Text("selected".into()),
                },
                span: Span::default(),
            }],
            span: Span::default(),
        };
        let payload = ReducerActionPayload {
            action_type: "select".into(),
            fields: BTreeMap::from([("id".into(), StateValue::String("node-1".into()))]),
        };
        reducer.branches[0].matches_payload(&payload).unwrap();

        let event = StateEvent {
            setter: "dispatch".into(),
            update: StateUpdate::DispatchPayload(payload),
        };
        event
            .validate_with_reducers(&[], std::slice::from_ref(&reducer))
            .unwrap();

        let component = Component {
            hook_order: vec![
                HookSlot::Id("field".into()),
                HookSlot::Ref("canvasRef".into()),
                HookSlot::Context("theme".into()),
            ],
            states: Vec::new(),
            refs: vec![RefBinding {
                name: "canvasRef".into(),
                kind: RefKind::CustomPaint,
                initial: None,
                span: Span::default(),
            }],
            contexts: vec![ContextConsumer {
                binding: "theme".into(),
                context: "ThemeContext".into(),
                span: Span::default(),
            }],
            reducers: vec![reducer],
            effects: Vec::new(),
            memos: Vec::new(),
            callbacks: Vec::new(),
            custom_hooks: Vec::new(),
            forward_refs: Vec::new(),
            error_boundaries: Vec::new(),
            client: false,
            name: "CanvasHost".into(),
            props: vec![Prop {
                name: "title".into(),
                kind: PropType::String,
            }],
            root: Node {
                kind: NodeKind::Element {
                    tag: "button".into(),
                    attributes: vec![crate::domain::Attribute {
                        name: "onClick".into(),
                        value: Value::Event(event),
                    }],
                    children: vec![Node {
                        kind: NodeKind::Text(Value::Id("field".into())),
                        span: Span::default(),
                    }],
                },
                span: Span::default(),
            },
        };
        validate(&component).unwrap();
        let json = serde_json::to_string(&component).unwrap();
        let restored: Component = serde_json::from_str(&json).unwrap();
        assert!(component.semantic_eq(&restored));

        // Legacy JSON without refs/contexts/reducers still deserializes cleanly.
        let legacy_json = serde_json::json!({
            "name": "Legacy",
            "props": [],
            "root": {
                "kind": { "Element": { "tag": "div", "attributes": [], "children": [] } },
                "span": { "start": 0, "end": 0 }
            }
        });
        let legacy: Component = serde_json::from_value(legacy_json).unwrap();
        assert!(legacy.refs.is_empty());
        assert!(legacy.contexts.is_empty());
        assert!(legacy.reducers.is_empty());
        validate(&legacy).unwrap();

        // Structured record array state works in Repeat.
        let mut repeat_component = legacy;
        repeat_component
            .states
            .push(crate::domain::state_program::StateBinding {
                name: "nodes".into(),
                setter: "setNodes".into(),
                initial: StateValue::Structured(Box::new(Expression {
                    span: Span::default(),
                    kind: Kind::Array(vec![Expression {
                        span: Span::default(),
                        kind: Kind::Record(vec![
                            Entry::Field {
                                key: "id".into(),
                                value: Expression {
                                    span: Span::default(),
                                    kind: Kind::Text("node-1".into()),
                                },
                            },
                            Entry::Field {
                                key: "label".into(),
                                value: Expression {
                                    span: Span::default(),
                                    kind: Kind::Text("Box".into()),
                                },
                            },
                        ]),
                    }]),
                })),
                span: Span::default(),
            });
        repeat_component.root = Node {
            kind: NodeKind::Element {
                tag: "ul".into(),
                attributes: vec![],
                children: vec![Node {
                    kind: NodeKind::Text(Value::Repeat(Box::new(crate::domain::repeat::Repeat {
                        source: Value::State("nodes".into()),
                        item: "item".into(),
                        key: "item".into(),
                        key_path: vec!["id".into()],
                        template: Node {
                            kind: NodeKind::Element {
                                tag: "li".into(),
                                attributes: vec![],
                                children: vec![Node {
                                    kind: NodeKind::Text(Value::Member(
                                        crate::domain::member_value::MemberValue {
                                            root: Box::new(Value::Local("item".into())),
                                            path: vec!["label".into()],
                                        },
                                    )),
                                    span: Span::default(),
                                }],
                            },
                            span: Span::default(),
                        },
                        source_span: Span::default(),
                        key_span: Span::default(),
                    }))),
                    span: Span::default(),
                }],
            },
            span: Span::default(),
        };
        validate(&repeat_component).unwrap();
    }
}
