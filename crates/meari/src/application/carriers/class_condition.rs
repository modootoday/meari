//! Conditional `className` carrier IR (`cond ? "a" : "b"`).
use super::resolve_member_value;
use crate::domain::{Value, component_state::StateValue};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ConditionRoot {
    Local { name: String },
    Prop { name: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ConditionOperand {
    String {
        value: String,
    },
    Bool {
        value: bool,
    },
    Number {
        value: String,
    },
    State {
        name: String,
    },
    Prop {
        name: String,
    },
    Local {
        name: String,
    },
    Member {
        root: ConditionRoot,
        path: Vec<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum ConditionTest {
    Bool {
        value: bool,
    },
    StateBool {
        name: String,
    },
    PropBool {
        name: String,
    },
    MemberBool {
        root: ConditionRoot,
        path: Vec<String>,
    },
    Not {
        operand: Box<ConditionTest>,
    },
    Equal {
        left: ConditionOperand,
        right: ConditionOperand,
    },
    NotEqual {
        left: ConditionOperand,
        right: ConditionOperand,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClassCondition {
    pub test: ConditionTest,
    pub when_true: String,
    pub when_false: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ResolvedScalar {
    String(String),
    Bool(bool),
}

fn value_to_operand(value: Value) -> Result<ConditionOperand, String> {
    match value {
        Value::String(value) => Ok(ConditionOperand::String { value }),
        Value::Bool(value) => Ok(ConditionOperand::Bool { value }),
        _ => Err("conditional className operand requires a scalar value".into()),
    }
}

impl ConditionOperand {
    fn substitute_local(&mut self, item: &str, replacement: &Value) -> Result<(), String> {
        match self {
            Self::Local { name } if name == item => {
                *self = value_to_operand(replacement.clone())?;
            }
            Self::Member {
                root: ConditionRoot::Local { name },
                path,
            } if name == item => {
                *self = value_to_operand(resolve_member_value(replacement, path)?)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn bind_props(&mut self, props: &BTreeMap<String, Value>) -> Result<(), String> {
        match self {
            Self::Prop { name } => {
                let value = props
                    .get(name)
                    .ok_or_else(|| format!("missing prop binding for className condition: {name}"))?
                    .clone();
                *self = value_to_operand(value)?;
            }
            Self::Member {
                root: ConditionRoot::Prop { name },
                path,
            } => {
                let root = props.get(name).ok_or_else(|| {
                    format!("missing record prop for className condition: {name}")
                })?;
                *self = value_to_operand(resolve_member_value(root, path)?)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn is_unresolved(&self) -> bool {
        matches!(
            self,
            Self::Prop { .. } | Self::Local { .. } | Self::Member { .. }
        )
    }

    fn contains_state(&self) -> bool {
        matches!(self, Self::State { .. })
    }

    fn evaluate(&self, states: &BTreeMap<String, StateValue>) -> Result<ResolvedScalar, String> {
        match self {
            Self::String { value } | Self::Number { value } => {
                Ok(ResolvedScalar::String(value.clone()))
            }
            Self::Bool { value } => Ok(ResolvedScalar::Bool(*value)),
            Self::State { name } => {
                let state = states
                    .get(name)
                    .ok_or_else(|| format!("missing state slot for className condition: {name}"))?;
                match crate::domain::state_program::render_value(state)? {
                    Value::String(value) => Ok(ResolvedScalar::String(value)),
                    Value::Bool(value) => Ok(ResolvedScalar::Bool(value)),
                    _ => Err("state slot in className condition must be scalar".into()),
                }
            }
            Self::Prop { .. } | Self::Local { .. } | Self::Member { .. } => {
                Err("unresolved operand in className condition".into())
            }
        }
    }

    fn emit_tsx(&self) -> String {
        match self {
            Self::String { value } => serde_json::to_string(value).unwrap(),
            Self::Bool { value } => value.to_string(),
            Self::Number { value } => value.clone(),
            Self::State { name } | Self::Local { name } => name.clone(),
            Self::Prop { name } => format!("props.{name}"),
            Self::Member { root, path } => {
                let prefix = match root {
                    ConditionRoot::Local { name } => name.clone(),
                    ConditionRoot::Prop { name } => format!("props.{name}"),
                };
                format!("{prefix}.{}", path.join("."))
            }
        }
    }
}

impl ConditionTest {
    pub fn substitute_local(&mut self, item: &str, replacement: &Value) -> Result<(), String> {
        match self {
            Self::Bool { .. } | Self::StateBool { .. } | Self::PropBool { .. } => Ok(()),
            Self::MemberBool {
                root: ConditionRoot::Local { name },
                path,
            } if name == item => {
                let Value::Bool(value) = resolve_member_value(replacement, path)? else {
                    return Err("conditional className boolean field requires a bool".into());
                };
                *self = Self::Bool { value };
                Ok(())
            }
            Self::MemberBool { .. } => Ok(()),
            Self::Not { operand } => operand.substitute_local(item, replacement),
            Self::Equal { left, right } | Self::NotEqual { left, right } => {
                left.substitute_local(item, replacement)?;
                right.substitute_local(item, replacement)
            }
        }
    }

    pub fn bind_props(&mut self, props: &BTreeMap<String, Value>) -> Result<(), String> {
        match self {
            Self::Bool { .. } | Self::StateBool { .. } => Ok(()),
            Self::PropBool { name } => {
                let Some(Value::Bool(value)) = props.get(name) else {
                    return Err(format!(
                        "boolean prop missing for className condition: {name}"
                    ));
                };
                *self = Self::Bool { value: *value };
                Ok(())
            }
            Self::MemberBool {
                root: ConditionRoot::Prop { name },
                path,
            } => {
                let root = props.get(name).ok_or_else(|| {
                    format!("record prop missing for className condition: {name}")
                })?;
                let Value::Bool(value) = resolve_member_value(root, path)? else {
                    return Err("record field in className condition requires bool".into());
                };
                *self = Self::Bool { value };
                Ok(())
            }
            Self::MemberBool { .. } => Ok(()),
            Self::Not { operand } => operand.bind_props(props),
            Self::Equal { left, right } | Self::NotEqual { left, right } => {
                left.bind_props(props)?;
                right.bind_props(props)
            }
        }
    }

    pub fn is_unresolved(&self) -> bool {
        match self {
            Self::Bool { .. } | Self::StateBool { .. } => false,
            Self::PropBool { .. } | Self::MemberBool { .. } => true,
            Self::Not { operand } => operand.is_unresolved(),
            Self::Equal { left, right } | Self::NotEqual { left, right } => {
                left.is_unresolved() || right.is_unresolved()
            }
        }
    }

    pub fn contains_state(&self) -> bool {
        match self {
            Self::StateBool { .. } => true,
            Self::Bool { .. } | Self::PropBool { .. } | Self::MemberBool { .. } => false,
            Self::Not { operand } => operand.contains_state(),
            Self::Equal { left, right } | Self::NotEqual { left, right } => {
                left.contains_state() || right.contains_state()
            }
        }
    }

    pub fn evaluate(&self, states: &BTreeMap<String, StateValue>) -> Result<bool, String> {
        match self {
            Self::Bool { value } => Ok(*value),
            Self::StateBool { name } => match states.get(name) {
                Some(StateValue::Bool(value)) => Ok(*value),
                _ => Err(format!(
                    "boolean state missing for className condition: {name}"
                )),
            },
            Self::Not { operand } => Ok(!operand.evaluate(states)?),
            Self::Equal { left, right } | Self::NotEqual { left, right } => {
                let left = left.evaluate(states)?;
                let right = right.evaluate(states)?;
                if std::mem::discriminant(&left) != std::mem::discriminant(&right) {
                    return Err(
                        "className condition operands must have matching scalar types".into(),
                    );
                }
                let equal = left == right;
                Ok(if matches!(self, Self::Equal { .. }) {
                    equal
                } else {
                    !equal
                })
            }
            Self::PropBool { .. } | Self::MemberBool { .. } => {
                Err("unresolved prop or local in className condition".into())
            }
        }
    }

    pub fn emit_tsx(&self) -> String {
        match self {
            Self::Bool { value } => value.to_string(),
            Self::StateBool { name } => name.clone(),
            Self::PropBool { name } => format!("props.{name}"),
            Self::MemberBool { root, path } => {
                let prefix = match root {
                    ConditionRoot::Local { name } => name.clone(),
                    ConditionRoot::Prop { name } => format!("props.{name}"),
                };
                format!("{prefix}.{}", path.join("."))
            }
            Self::Not { operand } => format!("!({})", operand.emit_tsx()),
            Self::Equal { left, right } => format!("{} === {}", left.emit_tsx(), right.emit_tsx()),
            Self::NotEqual { left, right } => {
                format!("{} !== {}", left.emit_tsx(), right.emit_tsx())
            }
        }
    }
}

impl ClassCondition {
    pub fn encode(&self) -> String {
        serde_json::to_string(self).expect("ClassCondition serialization is infallible")
    }

    pub fn decode(raw: &str) -> Result<Self, String> {
        serde_json::from_str(raw).map_err(|error| error.to_string())
    }

    pub fn evaluate_if_ready(
        &self,
        states: &BTreeMap<String, StateValue>,
    ) -> Result<Option<&str>, String> {
        if self.test.is_unresolved() {
            return Ok(None);
        }
        let branch = if self.test.evaluate(states)? {
            self.when_true.as_str()
        } else {
            self.when_false.as_str()
        };
        Ok(Some(branch))
    }

    pub fn emit_tsx(&self) -> String {
        format!(
            "{} ? {} : {}",
            self.test.emit_tsx(),
            serde_json::to_string(&self.when_true).unwrap(),
            serde_json::to_string(&self.when_false).unwrap()
        )
    }
}
