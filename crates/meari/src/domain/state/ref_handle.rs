//! Declarative `useRef` source contracts without live DOM or mutable heap pointers.
use super::super::Span;
use super::component_state::StateValue;
use serde::{Deserialize, Serialize};

/// Category of imperative or mutable handle referenced by a `useRef` hook.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefKind {
    Element,
    Value,
    CustomPaint,
}

/// Declared `useRef` hook binding on a component.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RefBinding {
    pub name: String,
    pub kind: RefKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial: Option<StateValue>,
    pub span: Span,
}

impl RefBinding {
    pub fn validate(&self) -> Result<(), String> {
        if !super::super::validation::identifier(&self.name) {
            return Err("invalid ref binding identifier".into());
        }
        if let Some(StateValue::Structured(expression)) = &self.initial {
            expression
                .validate_literal()
                .map_err(|diagnostic| diagnostic.message)?;
        }
        Ok(())
    }
}
