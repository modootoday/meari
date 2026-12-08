//! Portable top-layer overlay, dismissal, focus-trap, and clamping contracts.
use serde::{Deserialize, Serialize};

/// Target mount layer for a portal or floating surface.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortalTarget {
    #[default]
    RootTopLayer,
    Named(String),
}

impl PortalTarget {
    pub fn validate(&self) -> Result<(), String> {
        if let Self::Named(name) = self
            && (name.trim().is_empty() || name.len() > 128 || name.chars().any(char::is_control))
        {
            return Err("named portal target must be a non-empty bounded identifier".into());
        }
        Ok(())
    }
}

/// Semantic kind of floating top-layer surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayKind {
    Portal,
    Popover,
    ContextMenu,
    Modal,
}

/// Declarative dismissal triggers admitted by an overlay layer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DismissPolicy {
    pub escape: bool,
    pub outside_pointer: bool,
}

impl DismissPolicy {
    pub const fn modal_default() -> Self {
        Self {
            escape: true,
            outside_pointer: false,
        }
    }

    pub const fn popover_default() -> Self {
        Self {
            escape: true,
            outside_pointer: true,
        }
    }

    pub const fn manual_only() -> Self {
        Self {
            escape: false,
            outside_pointer: false,
        }
    }
}

/// Focus containment policy while an overlay layer is active.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FocusTrapPolicy {
    #[default]
    None,
    Contain,
    TrapAndRestore,
}

/// Viewport boundary clamping policy for anchored popovers and context menus.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewportClampPolicy {
    #[default]
    None,
    FlipAndShift,
    ClampEdges {
        margin_px: u32,
    },
}

/// Portable descriptor for a top-layer overlay entry without host pointers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OverlayLayer {
    pub id: String,
    pub kind: OverlayKind,
    #[serde(default)]
    pub target: PortalTarget,
    pub z_index: i32,
    #[serde(default)]
    pub modal_backdrop: bool,
    #[serde(default)]
    pub dismiss: DismissPolicy,
    #[serde(default)]
    pub focus_trap: FocusTrapPolicy,
    #[serde(default)]
    pub clamp: ViewportClampPolicy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor_node: Option<String>,
}

impl OverlayLayer {
    pub fn validate(&self) -> Result<(), String> {
        if self.id.trim().is_empty() || self.id.len() > 128 || self.id.chars().any(char::is_control)
        {
            return Err("overlay layer id must be a non-empty bounded string".into());
        }
        self.target.validate()?;
        if let Some(anchor) = &self.anchor_node
            && (anchor.trim().is_empty()
                || anchor.len() > 128
                || anchor.chars().any(char::is_control))
        {
            return Err("overlay anchor node id must be non-empty".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_layer_validates_and_roundtrips() {
        let layer = OverlayLayer {
            id: "ctx-menu-1".into(),
            kind: OverlayKind::ContextMenu,
            target: PortalTarget::RootTopLayer,
            z_index: 1000,
            modal_backdrop: false,
            dismiss: DismissPolicy::popover_default(),
            focus_trap: FocusTrapPolicy::Contain,
            clamp: ViewportClampPolicy::ClampEdges { margin_px: 8 },
            anchor_node: Some("trigger-btn".into()),
        };
        layer.validate().unwrap();
        let json = serde_json::to_string(&layer).unwrap();
        let decoded: OverlayLayer = serde_json::from_str(&json).unwrap();
        assert_eq!(layer, decoded);
    }
}
