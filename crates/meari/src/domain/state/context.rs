//! Declarative `createContext` / `Provider` / `useContext` contracts.
use super::super::{Span, Value};
use super::component_state::StateValue;
use serde::{Deserialize, Serialize};

/// Module- or component-scoped React context declaration (`createContext(defaultValue)`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextDeclaration {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<StateValue>,
    pub span: Span,
}

impl ContextDeclaration {
    pub fn validate(&self) -> Result<(), String> {
        if !super::super::validation::identifier(&self.name) {
            return Err("invalid context declaration identifier".into());
        }
        if let Some(StateValue::Structured(expression)) = &self.default_value {
            expression
                .validate_literal()
                .map_err(|diagnostic| diagnostic.message)?;
        }
        Ok(())
    }
}

/// Context value supplied to a subtree (`<MyContext.Provider value={...}>`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextProvider {
    pub context: String,
    pub value: Value,
    pub span: Span,
}

impl ContextProvider {
    pub fn validate(&self) -> Result<(), String> {
        if !super::super::validation::identifier(&self.context) {
            return Err("invalid context provider target".into());
        }
        Ok(())
    }
}

/// Hook consumer reading a declared context (`useContext(MyContext)`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextConsumer {
    pub binding: String,
    pub context: String,
    pub span: Span,
}

impl ContextConsumer {
    pub fn validate(&self) -> Result<(), String> {
        if !super::super::validation::identifier(&self.binding)
            || !super::super::validation::identifier(&self.context)
        {
            return Err("invalid context consumer binding or context identifier".into());
        }
        Ok(())
    }
}
