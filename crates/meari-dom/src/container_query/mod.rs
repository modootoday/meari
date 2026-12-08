//! CSS `@container` query containment type and resolved evaluation environment.
use serde::{Deserialize, Serialize};

/// CSS `container-type` declaration mode for an ancestor element.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerType {
    #[default]
    Normal,
    InlineSize,
    Size,
}

/// Resolved container query evaluation environment passed to layout/style matching.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ContainerQueryEnv {
    pub name: Option<String>,
    pub container_type: ContainerType,
    pub inline_size_px: f32,
    pub block_size_px: f32,
}

impl ContainerQueryEnv {
    pub fn matches_min_width(&self, min_width_px: f32) -> bool {
        matches!(
            self.container_type,
            ContainerType::InlineSize | ContainerType::Size
        ) && self.inline_size_px >= min_width_px
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn container_query_env_checks_inline_size() {
        let env = ContainerQueryEnv {
            name: Some("sidebar".into()),
            container_type: ContainerType::InlineSize,
            inline_size_px: 420.0,
            block_size_px: 720.0,
        };
        assert!(env.matches_min_width(320.0));
        assert!(!env.matches_min_width(480.0));
    }
}
