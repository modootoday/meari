//! Item-parameterized `.map()` click carrier IR.
use super::resolve_member_value;
use crate::domain::{
    Value,
    component_state::StateValue,
    state_expression::StateExpression,
    state_program::{ReducerActionPayload, StateEvent, StateUpdate},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ItemClickUpdate {
    SetField {
        path: Vec<String>,
    },
    StateTemplate {
        expression: StateExpression,
        placeholders: BTreeMap<String, Vec<String>>,
        uses_previous: bool,
    },
    DispatchPayload {
        action_type: String,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        static_fields: BTreeMap<String, StateValue>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        item_fields: BTreeMap<String, Vec<String>>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemClickSpec {
    pub setter: String,
    pub item: String,
    pub update: ItemClickUpdate,
}

fn value_to_state_value(value: &Value) -> Result<StateValue, String> {
    match value {
        Value::String(text) => Ok(StateValue::String(text.clone())),
        Value::Bool(flag) => Ok(StateValue::Bool(*flag)),
        _ => Err("item click field must be a scalar value".into()),
    }
}

fn resolve_item_state_value(
    record: &Value,
    raw_fields: Option<&BTreeMap<String, StateValue>>,
    path: &[String],
) -> Result<StateValue, String> {
    if let (Some(fields), [field]) = (raw_fields, path)
        && let Some(value) = fields.get(field)
    {
        return Ok(value.clone());
    }
    let resolved = resolve_member_value(record, path)?;
    value_to_state_value(&resolved)
}

fn substitute_expression_placeholders(
    expression: &StateExpression,
    resolved: &BTreeMap<String, StateValue>,
) -> StateExpression {
    match expression {
        StateExpression::State { name } => resolved
            .get(name)
            .cloned()
            .map(|value| StateExpression::Literal { value })
            .unwrap_or_else(|| StateExpression::State { name: name.clone() }),
        StateExpression::Unary { operator, argument } => StateExpression::Unary {
            operator: *operator,
            argument: Box::new(substitute_expression_placeholders(argument, resolved)),
        },
        StateExpression::Binary {
            operator,
            left,
            right,
        } => StateExpression::Binary {
            operator: *operator,
            left: Box::new(substitute_expression_placeholders(left, resolved)),
            right: Box::new(substitute_expression_placeholders(right, resolved)),
        },
        StateExpression::Conditional {
            test,
            consequent,
            alternate,
        } => StateExpression::Conditional {
            test: Box::new(substitute_expression_placeholders(test, resolved)),
            consequent: Box::new(substitute_expression_placeholders(consequent, resolved)),
            alternate: Box::new(substitute_expression_placeholders(alternate, resolved)),
        },
        other => other.clone(),
    }
}

impl ItemClickSpec {
    pub fn encode(&self) -> String {
        serde_json::to_string(self).expect("ItemClickSpec serialization is infallible")
    }

    pub fn decode(raw: &str) -> Result<Self, String> {
        serde_json::from_str(raw).map_err(|error| error.to_string())
    }

    pub fn resolve_for_record(
        &self,
        record: &Value,
        raw_fields: Option<&BTreeMap<String, StateValue>>,
    ) -> Result<StateEvent, String> {
        let update = match &self.update {
            ItemClickUpdate::SetField { path } => {
                StateUpdate::Set(resolve_item_state_value(record, raw_fields, path)?)
            }
            ItemClickUpdate::StateTemplate {
                expression,
                placeholders,
                uses_previous,
            } => {
                let mut resolved = BTreeMap::new();
                for (placeholder, path) in placeholders {
                    resolved.insert(
                        placeholder.clone(),
                        resolve_item_state_value(record, raw_fields, path)?,
                    );
                }
                let substituted = substitute_expression_placeholders(expression, &resolved);
                if let StateExpression::Literal { value } = substituted {
                    StateUpdate::Set(value)
                } else if *uses_previous {
                    StateUpdate::Reduce(substituted)
                } else {
                    StateUpdate::Capture(substituted)
                }
            }
            ItemClickUpdate::DispatchPayload {
                action_type,
                static_fields,
                item_fields,
            } => {
                let mut fields = static_fields.clone();
                for (key, path) in item_fields {
                    fields.insert(
                        key.clone(),
                        resolve_item_state_value(record, raw_fields, path)?,
                    );
                }
                StateUpdate::DispatchPayload(ReducerActionPayload {
                    action_type: action_type.clone(),
                    fields,
                })
            }
        };
        Ok(StateEvent {
            setter: self.setter.clone(),
            update,
        })
    }
}
