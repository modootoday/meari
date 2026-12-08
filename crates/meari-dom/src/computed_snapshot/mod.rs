//! Headless computed layout and resolved style snapshot IR for [`BaseDocument`].
use crate::node::NodeData;
use crate::traversal::TreeTraverser;
use crate::{BaseDocument, Node, resolve_2d_transform};
use serde::{Deserialize, Serialize};
use style::values::computed::length::CSSPixelLength;
use style::values::computed::{BorderCornerRadius, ZIndex};
use style::values::specified::box_::DisplayInside;
use style_traits::ToCss;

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
    fn from_absolute(color: &style::color::AbsoluteColor) -> Self {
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

fn resolve_corner_radius(radius: &BorderCornerRadius, width: f32, height: f32) -> f32 {
    let rx = radius.0.width.0.resolve(CSSPixelLength::new(width)).px();
    let ry = radius.0.height.0.resolve(CSSPixelLength::new(height)).px();
    if (rx - ry).abs() <= f32::EPSILON {
        rx
    } else {
        0.5 * (rx + ry)
    }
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

    let layout = node.final_layout();
    let scroll = doc.viewport_scroll();
    if let Some(rect) = doc.get_client_bounding_rect(node.id) {
        snapshot.bounds = LayoutRect {
            x: (rect.x + scroll.x) as f32,
            y: (rect.y + scroll.y) as f32,
            width: rect.width as f32,
            height: rect.height as f32,
        };
    } else {
        snapshot.bounds = LayoutRect {
            x: layout.location.x,
            y: layout.location.y,
            width: layout.size.width,
            height: layout.size.height,
        };
    }
    snapshot.margin = layout.margin.into();
    snapshot.border = layout.border.into();
    snapshot.padding = layout.padding.into();
    snapshot.content_box = LayoutRect {
        x: snapshot.bounds.x + layout.border.left + layout.padding.left,
        y: snapshot.bounds.y + layout.border.top + layout.padding.top,
        width: layout.content_box_width(),
        height: layout.content_box_height(),
    };

    let Some(styles) = node.primary_styles() else {
        return snapshot;
    };

    let current_color = styles.clone_color();
    let bg = styles
        .get_background()
        .background_color
        .resolve_to_absolute(&current_color);
    snapshot.background_color = Some(RgbaColor::from_absolute(&bg));

    let border_styles = styles.get_border();
    let border_top = border_styles
        .border_top_color
        .resolve_to_absolute(&current_color);
    snapshot.border_color = Some(RgbaColor::from_absolute(&border_top));
    snapshot.border_radius = CornerRadii {
        top_left: resolve_corner_radius(
            &border_styles.border_top_left_radius,
            layout.size.width,
            layout.size.height,
        ),
        top_right: resolve_corner_radius(
            &border_styles.border_top_right_radius,
            layout.size.width,
            layout.size.height,
        ),
        bottom_right: resolve_corner_radius(
            &border_styles.border_bottom_right_radius,
            layout.size.width,
            layout.size.height,
        ),
        bottom_left: resolve_corner_radius(
            &border_styles.border_bottom_left_radius,
            layout.size.width,
            layout.size.height,
        ),
    };

    snapshot.opacity = styles.get_effects().opacity;
    snapshot.z_index = match styles.get_position().z_index {
        ZIndex::Integer(v) => Some(v),
        ZIndex::Auto => None,
    };
    snapshot.overflow_x = styles.clone_overflow_x().to_css_string();
    snapshot.overflow_y = styles.clone_overflow_y().to_css_string();
    snapshot.position = styles.clone_position().to_css_string();

    let font = styles.get_font();
    let text_styles = styles.get_inherited_text();
    let line_height = doc
        .resolved_style_value(node.id, "line-height")
        .strip_suffix("px")
        .and_then(|s| s.parse::<f32>().ok());
    let letter_spacing = doc
        .resolved_style_value(node.id, "letter-spacing")
        .strip_suffix("px")
        .and_then(|s| s.parse::<f32>().ok());
    snapshot.typography = Some(TypographySnapshot {
        font_family: doc.resolved_style_value(node.id, "font-family"),
        font_size: font.font_size.computed_size().px(),
        font_weight: font.font_weight.value(),
        line_height,
        letter_spacing,
        text_align: text_styles.text_align.to_css_string(),
        color: Some(RgbaColor::from_absolute(&current_color)),
    });

    let display = styles.clone_display();
    let pos = styles.get_position();
    let is_flex = display.inside() == DisplayInside::Flex;
    let is_grid = display.inside() == DisplayInside::Grid;
    let row_gap = doc
        .resolved_style_value(node.id, "row-gap")
        .strip_suffix("px")
        .and_then(|s| s.parse::<f32>().ok());
    let column_gap = doc
        .resolved_style_value(node.id, "column-gap")
        .strip_suffix("px")
        .and_then(|s| s.parse::<f32>().ok());
    snapshot.flex_grid = Some(FlexGridSnapshot {
        display: display.to_css_string(),
        flex_direction: is_flex.then(|| doc.resolved_style_value(node.id, "flex-direction")),
        flex_wrap: is_flex.then(|| doc.resolved_style_value(node.id, "flex-wrap")),
        justify_content: (is_flex || is_grid)
            .then(|| doc.resolved_style_value(node.id, "justify-content")),
        align_items: (is_flex || is_grid).then(|| doc.resolved_style_value(node.id, "align-items")),
        align_self: Some(doc.resolved_style_value(node.id, "align-self")),
        flex_grow: pos.flex_grow.0,
        flex_shrink: pos.flex_shrink.0,
        row_gap,
        column_gap,
        grid_template_columns: is_grid
            .then(|| doc.resolved_style_value(node.id, "grid-template-columns")),
        grid_template_rows: is_grid
            .then(|| doc.resolved_style_value(node.id, "grid-template-rows")),
    });

    let reference_box = euclid::Rect::new(
        euclid::Point2D::new(CSSPixelLength::new(0.0), CSSPixelLength::new(0.0)),
        euclid::Size2D::new(
            CSSPixelLength::new(layout.size.width),
            CSSPixelLength::new(layout.size.height),
        ),
    );
    snapshot.transform = resolve_2d_transform(styles.get_box(), reference_box).map(|affine| {
        let [a, b, c, d, e, f] = affine.as_coeffs();
        TransformMatrix2D { a, b, c, d, e, f }
    });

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DocumentConfig;

    #[test]
    fn computed_tree_snapshot_captures_layout_and_traits() {
        fn assert_serde<T: serde::Serialize + serde::de::DeserializeOwned>() {}
        assert_serde::<ComputedTreeSnapshot>();

        let mut doc = BaseDocument::new(DocumentConfig::default());
        doc.resolve(0.0);
        let snapshot = doc.computed_tree_snapshot();
        assert!(!snapshot.nodes.is_empty());
        assert_eq!(snapshot.root_node_id, doc.root_node().id.as_u64());
        assert_eq!(snapshot.clone(), snapshot);
    }
}
