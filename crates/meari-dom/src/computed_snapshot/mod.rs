//! Headless computed layout and resolved style snapshot IR for [`BaseDocument`].

mod geometry;
mod style_extract;
#[cfg(test)]
mod tests;

use crate::node::NodeData;
use crate::traversal::TreeTraverser;
use crate::{BaseDocument, Node};
use serde::{Deserialize, Serialize};

/// Axis-aligned rectangle in CSS pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LayoutRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Physical top/right/bottom/left edge sizes in CSS pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EdgeSizes {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl From<taffy::Rect<f32>> for EdgeSizes {
    fn from(rect: taffy::Rect<f32>) -> Self {
        Self {
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
            left: rect.left,
        }
    }
}

/// Corner radii in CSS pixels (clockwise from top-left).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CornerRadii {
    pub top_left: f32,
    pub top_right: f32,
    pub bottom_right: f32,
    pub bottom_left: f32,
}

/// Normalized sRGB color components in `[0.0, 1.0]`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RgbaColor {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl RgbaColor {
    pub(super) fn from_absolute(color: &style::color::AbsoluteColor) -> Self {
        let [r, g, b, a] = *color
            .to_color_space(style::color::ColorSpace::Srgb)
            .raw_components();
        Self { r, g, b, a }
    }
}

/// Resolved typography snapshot for an element node.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TypographySnapshot {
    pub font_family: String,
    pub font_size: f32,
    pub font_weight: f32,
    pub line_height: Option<f32>,
    pub letter_spacing: Option<f32>,
    pub text_align: String,
    pub color: Option<RgbaColor>,
}

/// Resolved flex/grid container and item layout snapshot.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FlexGridSnapshot {
    pub display: String,
    pub flex_direction: Option<String>,
    pub flex_wrap: Option<String>,
    pub justify_content: Option<String>,
    pub align_items: Option<String>,
    pub align_self: Option<String>,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub row_gap: Option<f32>,
    pub column_gap: Option<f32>,
    pub grid_template_columns: Option<String>,
    pub grid_template_rows: Option<String>,
}

/// 2D affine transform matrix `[a, b, c, d, e, f]`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TransformMatrix2D {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Default for TransformMatrix2D {
    fn default() -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: 0.0,
            f: 0.0,
        }
    }
}

/// Computed layout and resolved style snapshot for a single DOM node.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ComputedNodeSnapshot {
    pub node_id: u64,
    pub parent_id: Option<u64>,
    pub children: Vec<u64>,
    pub tag: Option<String>,
    pub id_attr: Option<String>,
    pub classes: Vec<String>,
    pub text: Option<String>,
    pub bounds: LayoutRect,
    pub content_box: LayoutRect,
    pub margin: EdgeSizes,
    pub border: EdgeSizes,
    pub padding: EdgeSizes,
    pub border_radius: CornerRadii,
    pub background_color: Option<RgbaColor>,
    pub border_color: Option<RgbaColor>,
    pub opacity: f32,
    pub z_index: Option<i32>,
    pub overflow_x: String,
    pub overflow_y: String,
    pub position: String,
    pub typography: Option<TypographySnapshot>,
    pub flex_grid: Option<FlexGridSnapshot>,
    pub transform: Option<TransformMatrix2D>,
}

/// Complete headless computed layout and style snapshot for a [`BaseDocument`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ComputedTreeSnapshot {
    pub viewport_width: u32,
    pub viewport_height: u32,
    pub scale: f32,
    pub root_node_id: u64,
    pub nodes: Vec<ComputedNodeSnapshot>,
}

fn node_snapshot(doc: &BaseDocument, node: &Node) -> ComputedNodeSnapshot {
    let children = node.children.iter().map(|id| id.as_u64()).collect();
    let parent_id = node.parent.map(|id| id.as_u64());
    let mut snapshot = ComputedNodeSnapshot {
        node_id: node.id.as_u64(),
        parent_id,
        children,
        opacity: 1.0,
        ..ComputedNodeSnapshot::default()
    };

    match &node.data {
        NodeData::Text(text) => {
            snapshot.text = Some(text.content.clone());
            return snapshot;
        }
        NodeData::Comment { .. } => return snapshot,
        NodeData::Element(el) | NodeData::AnonymousBlock(el) => {
            snapshot.tag = Some(el.name.local.to_string());
            snapshot.id_attr = el.id.as_ref().map(|id| id.to_string());
            snapshot.classes = el
                .attr(crate::local_name!("class"))
                .map(|raw| raw.split_whitespace().map(str::to_owned).collect())
                .unwrap_or_default();
        }
        NodeData::Document(_) => {}
    }

    let geom = geometry::extract_node_geometry(doc, node);
    snapshot.bounds = geom.bounds;
    snapshot.content_box = geom.content_box;
    snapshot.margin = geom.margin;
    snapshot.border = geom.border;
    snapshot.padding = geom.padding;

    if let Some(styles) = node.primary_styles() {
        style_extract::populate_resolved_styles(doc, node, &styles, &mut snapshot);
    }

    snapshot
}

impl BaseDocument {
    /// Captures a headless snapshot of computed layout boxes and resolved CSS styles.
    pub fn computed_tree_snapshot(&self) -> ComputedTreeSnapshot {
        let viewport = self.viewport();
        let nodes = TreeTraverser::new(self)
            .filter_map(|id| self.get_node(id))
            .map(|node| node_snapshot(self, node))
            .collect();
        ComputedTreeSnapshot {
            viewport_width: viewport.window_size.0,
            viewport_height: viewport.window_size.1,
            scale: viewport.scale(),
            root_node_id: self.root_node().id.as_u64(),
            nodes,
        }
    }
}
