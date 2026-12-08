//! Cumulative viewport geometry extraction from Taffy layout and inline fragments.

use crate::computed_snapshot::{EdgeSizes, LayoutRect};
use crate::{BaseDocument, Node};

/// Computed box-model geometry for a single node in CSS pixels (viewport coordinates).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct NodeGeometry {
    pub bounds: LayoutRect,
    pub content_box: LayoutRect,
    pub margin: EdgeSizes,
    pub border: EdgeSizes,
    pub padding: EdgeSizes,
}

/// Computes viewport-relative border-box bounds, content box, and physical edge sizes
/// for a node with layout data (element, anonymous block, or document).
pub(super) fn extract_node_geometry(doc: &BaseDocument, node: &Node) -> NodeGeometry {
    let layout = node.final_layout();
    let margin = EdgeSizes::from(layout.margin);
    let border = EdgeSizes::from(layout.border);
    let padding = EdgeSizes::from(layout.padding);

    // Non-atomic inline elements (e.g. `<span>` inside an inline root) do not own a
    // Taffy layout box; use the union of their per-line-box fragment rects instead.
    if let Some(inline_bounds) = inline_fragment_bounds(doc, node) {
        let content_width =
            (inline_bounds.width - border.left - border.right - padding.left - padding.right)
                .max(0.0);
        let content_height =
            (inline_bounds.height - border.top - border.bottom - padding.top - padding.bottom)
                .max(0.0);
        let content_box = LayoutRect {
            x: inline_bounds.x + border.left + padding.left,
            y: inline_bounds.y + border.top + padding.top,
            width: content_width,
            height: content_height,
        };
        return NodeGeometry {
            bounds: inline_bounds,
            content_box,
            margin,
            border,
            padding,
        };
    }

    let (x, y) = cumulative_viewport_origin(doc, node);
    let bounds = LayoutRect {
        x,
        y,
        width: layout.size.width,
        height: layout.size.height,
    };
    let content_box = LayoutRect {
        x: bounds.x + border.left + padding.left,
        y: bounds.y + border.top + padding.top,
        width: layout.content_box_width().max(0.0),
        height: layout.content_box_height().max(0.0),
    };

    NodeGeometry {
        bounds,
        content_box,
        margin,
        border,
        padding,
    }
}

fn inline_fragment_bounds(doc: &BaseDocument, node: &Node) -> Option<LayoutRect> {
    let union = doc
        .inline_fragment_rects(node.id)?
        .reduce(crate::BoundingRect::union)?;
    Some(LayoutRect {
        x: union.x as f32,
        y: union.y as f32,
        width: union.width as f32,
        height: union.height as f32,
    })
}

fn is_viewport_fixed_node(doc: &BaseDocument, node: &Node) -> bool {
    if node.taffy_position() != taffy::Position::Fixed {
        return false;
    }
    let root_node_id = doc.root_node().id;
    let root_elem_id = doc.try_root_element().map(|el| el.id);
    match node.containing_block() {
        None => true,
        Some(cb_id) => cb_id == root_node_id || Some(cb_id) == root_elem_id,
    }
}

/// Resolves `node`'s border-box top-left corner in CSS pixels relative to the viewport.
///
/// Taffy's `final_layout().location` is relative to the containing block's border box
/// (already accounting for ancestor borders and padding). Walking `containing_block()`
/// accumulates ancestor border-box offsets minus each ancestor's `scroll_offset` without
/// shifting `node`'s own border box by `node`'s own scroll offset.
fn cumulative_viewport_origin(doc: &BaseDocument, node: &Node) -> (f32, f32) {
    let mut x = node.final_layout().location.x;
    let mut y = node.final_layout().location.y;

    let mut anchored_to_viewport = is_viewport_fixed_node(doc, node);
    let mut ancestor_id = node.containing_block();
    while let Some(id) = ancestor_id {
        let Some(ancestor) = doc.get_node(id) else {
            break;
        };
        let loc = ancestor.final_layout().location;
        x += loc.x;
        y += loc.y;
        // Ancestor scroll offsets shift descendants, except once a viewport-fixed
        // box on the chain anchors geometry to the initial containing block.
        if !anchored_to_viewport {
            let scroll = ancestor.scroll_offset();
            x -= scroll.x as f32;
            y -= scroll.y as f32;
        }
        if is_viewport_fixed_node(doc, ancestor) {
            anchored_to_viewport = true;
        }
        ancestor_id = ancestor.containing_block();
    }

    if !anchored_to_viewport {
        let viewport_scroll = doc.viewport_scroll();
        x -= viewport_scroll.x as f32;
        y -= viewport_scroll.y as f32;
    }

    (x, y)
}
