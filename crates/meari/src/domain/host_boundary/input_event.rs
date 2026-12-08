use super::super::{
    component_state::{StateAction, StateType, StateValue},
    state_program::StateBinding,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputKind {
    Text,
    Checked,
    Select,
    Textarea,
    Number,
    Range,
    Color,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum InputPayload {
    Text(String),
    Checked(bool),
    Number(serde_json::Number),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputStateBinding {
    pub setter: String,
    pub kind: InputKind,
}

impl InputStateBinding {
    pub fn validate(&self, bindings: &[StateBinding]) -> Result<(), String> {
        let binding = bindings
            .iter()
            .find(|binding| binding.setter == self.setter)
            .ok_or("input state setter is unknown")?;
        let matches_kind = matches!(
            (self.kind, binding.initial.kind()),
            (
                InputKind::Text | InputKind::Select | InputKind::Textarea | InputKind::Color,
                StateType::String,
            ) | (InputKind::Checked, StateType::Bool)
                | (
                    InputKind::Number | InputKind::Range,
                    StateType::Number | StateType::String
                )
        );
        if !matches_kind {
            return Err("input payload type differs from its state slot".into());
        }
        Ok(())
    }

    pub fn action(
        &self,
        bindings: &[StateBinding],
        payload: &InputPayload,
    ) -> Result<StateAction, String> {
        self.validate(bindings)?;
        let binding = bindings
            .iter()
            .find(|binding| binding.setter == self.setter)
            .ok_or("input state setter disappeared")?;
        let value = match (self.kind, binding.initial.kind(), payload) {
            (
                InputKind::Text
                | InputKind::Select
                | InputKind::Textarea
                | InputKind::Color
                | InputKind::Range
                | InputKind::Number,
                StateType::String,
                InputPayload::Text(value),
            ) => StateValue::String(value.clone()),
            (InputKind::Checked, StateType::Bool, InputPayload::Checked(value)) => {
                StateValue::Bool(*value)
            }
            (
                InputKind::Number | InputKind::Range,
                StateType::Number,
                InputPayload::Number(value),
            ) => StateValue::Number(value.clone()),
            _ => return Err("input event payload kind mismatch".into()),
        };
        Ok(StateAction::Set {
            slot: binding.name.clone(),
            value,
        })
    }
}
