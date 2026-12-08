//! CSS `@container` query containment type and resolved evaluation environment.
pub(crate) mod rules;
use crate::{BaseDocument, Node, NodeId};
use app_units::Au;
use euclid::default::Size2D;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use style::invalidation::element::restyle_hints::RestyleHint;
use style::values::computed::ContainerType as StyloContainerType;
use style::values::specified::Display;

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

    // Meari: build container query environment from an element's computed style and laid-out box.
    pub fn from_node(node: &Node) -> Option<Self> {
        let el = node.element_data()?;
        let styles = node.primary_styles()?;
        let display = styles.clone_display();
        if display.is_none() || display.is_contents() {
            return None;
        }
        let stylo_type = styles.get_box().clone_container_type();
        let container_type = if stylo_type.intersects(StyloContainerType::SIZE) {
            ContainerType::Size
        } else if stylo_type.intersects(StyloContainerType::INLINE_SIZE) {
            ContainerType::InlineSize
        } else {
            return None;
        };
        let layout_data = el.layout_data.as_deref()?;
        let layout = &layout_data.final_layout;
        let width_px = (layout.size.width
            - layout.padding.left
            - layout.padding.right
            - layout.border.left
            - layout.border.right)
            .max(0.0);
        let height_px = (layout.size.height
            - layout.padding.top
            - layout.padding.bottom
            - layout.border.top
            - layout.border.bottom)
            .max(0.0);
        let (inline_size_px, block_size_px) = if styles.writing_mode.is_horizontal() {
            (width_px, height_px)
        } else {
            (height_px, width_px)
        };
        let container_name = styles.get_box().clone_container_name();
        let name = if container_name.0.is_empty() {
            None
        } else {
            Some(
                container_name
                    .0
                    .iter()
                    .map(|ident| ident.0.to_string())
                    .collect::<Vec<_>>()
                    .join(" "),
            )
        };
        Some(Self {
            name,
            container_type,
            inline_size_px,
            block_size_px,
        })
    }

    // Meari: convert container dimensions to Stylo's physical `Size2D<Option<Au>>` per containment mode.
    pub fn to_stylo_size(&self, is_horizontal: bool) -> Size2D<Option<Au>> {
        let (width_px, height_px) = if is_horizontal {
            (self.inline_size_px, self.block_size_px)
        } else {
            (self.block_size_px, self.inline_size_px)
        };
        match self.container_type {
            ContainerType::Normal => Size2D::new(None, None),
            ContainerType::Size => Size2D::new(
                Some(Au::from_f32_px(width_px)),
                Some(Au::from_f32_px(height_px)),
            ),
            ContainerType::InlineSize => {
                if is_horizontal {
                    Size2D::new(Some(Au::from_f32_px(width_px)), None)
                } else {
                    Size2D::new(None, Some(Au::from_f32_px(height_px)))
                }
            }
        }
    }
}

// Meari: resolve Stylo's `TElement::query_container_size` from the element's settled layout box.
pub(crate) fn query_container_size_for_node(node: &Node, display: &Display) -> Size2D<Option<Au>> {
    if display.is_contents() || display.is_none() {
        return Size2D::new(None, None);
    }
    let Some(env) = ContainerQueryEnv::from_node(node) else {
        return Size2D::new(None, None);
    };
    let is_horizontal = node
        .primary_styles()
        .is_none_or(|styles| styles.writing_mode.is_horizontal());
    env.to_stylo_size(is_horizontal)
}

// Meari: detect container dimension changes after layout and mark descendants for `@container` restyle.
pub(crate) fn sync_changed_containers(doc: &mut BaseDocument) -> bool {
    let mut next: BTreeMap<NodeId, ContainerQueryEnv> = BTreeMap::new();
    for (node_id, node) in doc.nodes.iter() {
        if !node.is_element() || !node.flags.is_in_document() {
            continue;
        }
        if let Some(env) = ContainerQueryEnv::from_node(node) {
            next.insert(node_id, env);
        }
    }
    let mut dirty_containers = Vec::new();
    for (&node_id, env) in &next {
        if doc.container_query_envs.get(&node_id) != Some(env) {
            dirty_containers.push(node_id);
        }
    }
    for &node_id in doc.container_query_envs.keys() {
        if !next.contains_key(&node_id) {
            dirty_containers.push(node_id);
        }
    }
    doc.container_query_envs = next;
    if dirty_containers.is_empty() {
        return false;
    }
    for node_id in dirty_containers {
        if let Some(node) = doc.nodes.get_mut(node_id)
            && node.flags.is_in_document()
        {
            node.set_restyle_hint(RestyleHint::RESTYLE_DESCENDANTS);
        }
    }
    true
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

#[cfg(test)]
#[path = "../../tests/container_query_and_timeline.rs"]
mod dom_integration_tests;
