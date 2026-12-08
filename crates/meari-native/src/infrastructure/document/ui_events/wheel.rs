//! Modifier-aware wheel event translation and target resolution.
use blitz_dom::{BaseDocument, NodeId};
use blitz_traits::events::{BlitzWheelDelta, BlitzWheelEvent};
use meari::domain::interaction_events::{WheelDeltaMode, WheelEventData};

use super::pointer::convert_modifiers;

pub(super) fn resolve_wheel_target(doc: &BaseDocument, event: &BlitzWheelEvent) -> Option<NodeId> {
    doc.hit(event.page_x(), event.page_y())
        .map(|hit| hit.node_id)
        .or_else(|| doc.get_hover_node_id())
}

pub(super) fn build_wheel_event_data(event: &BlitzWheelEvent) -> WheelEventData {
    let (delta_x, delta_y, delta_mode) = match event.delta {
        BlitzWheelDelta::Pixels(dx, dy) => (dx, dy, WheelDeltaMode::Pixel),
        BlitzWheelDelta::Lines(dx, dy) => (dx, dy, WheelDeltaMode::Line),
    };
    WheelEventData {
        delta_x,
        delta_y,
        delta_mode,
        modifiers: convert_modifiers(event.mods),
    }
}
