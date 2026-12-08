//! Pointer event conversion, local-coordinate resolution, and pointer capture state.
use blitz_dom::{BaseDocument, NodeId};
use blitz_traits::events::{
    BlitzPointerEvent, BlitzPointerId, MouseEventButton, MouseEventButtons,
};
use keyboard_types::Modifiers;
use meari::domain::interaction_events::{
    EventModifiers, PointerButton, PointerButtons, PointerEventData, PointerEventKind,
};
use std::collections::BTreeMap;

use super::{EventScope, InteractiveTarget};

#[derive(Default)]
pub(super) struct PointerCaptureTable {
    captures: BTreeMap<i64, NodeId>,
}

impl PointerCaptureTable {
    pub(super) fn set(&mut self, pointer_id: i64, target: NodeId) {
        self.captures.insert(pointer_id, target);
    }

    pub(super) fn release(&mut self, pointer_id: i64) -> Option<NodeId> {
        self.captures.remove(&pointer_id)
    }

    pub(super) fn target(&self, pointer_id: i64) -> Option<NodeId> {
        self.captures.get(&pointer_id).copied()
    }
}

pub fn pointer_id_to_i64(id: BlitzPointerId) -> i64 {
    match id {
        BlitzPointerId::Mouse => 1,
        BlitzPointerId::Pen => 2,
        BlitzPointerId::Finger(finger) => i64::try_from(finger)
            .unwrap_or(i64::MAX - 10)
            .saturating_add(10),
    }
}

pub fn convert_modifiers(mods: Modifiers) -> EventModifiers {
    EventModifiers {
        shift: mods.shift(),
        ctrl: mods.ctrl(),
        alt: mods.alt(),
        meta: mods.meta(),
    }
}

pub fn convert_button(button: MouseEventButton) -> PointerButton {
    match button {
        MouseEventButton::Main => PointerButton::Primary,
        MouseEventButton::Secondary => PointerButton::Secondary,
        MouseEventButton::Auxiliary => PointerButton::Auxiliary,
        MouseEventButton::Fourth => PointerButton::Back,
        MouseEventButton::Fifth => PointerButton::Forward,
    }
}

pub fn convert_buttons(buttons: MouseEventButtons) -> PointerButtons {
    let mut bits = 0u16;
    if buttons.contains(MouseEventButtons::Primary) {
        bits |= PointerButtons::PRIMARY;
    }
    if buttons.contains(MouseEventButtons::Secondary) {
        bits |= PointerButtons::SECONDARY;
    }
    if buttons.contains(MouseEventButtons::Auxiliary) {
        bits |= PointerButtons::AUXILIARY;
    }
    if buttons.contains(MouseEventButtons::Fourth) {
        bits |= PointerButtons::BACK;
    }
    if buttons.contains(MouseEventButtons::Fifth) {
        bits |= PointerButtons::FORWARD;
    }
    PointerButtons::from_bits(bits)
}

pub(super) fn target_for_node(doc: &BaseDocument, node_id: NodeId) -> Option<InteractiveTarget> {
    let node = doc.get_node(node_id)?;
    let element_id = node
        .attr(blitz_dom::LocalName::from("id"))
        .map(str::to_owned);
    let bridge_path = node
        .attr(blitz_dom::LocalName::from("data-bridge-path"))
        .map(str::to_owned);
    Some(InteractiveTarget {
        node_id,
        element_id,
        bridge_path,
    })
}

pub(super) fn resolve_pointer_target(
    doc: &BaseDocument,
    captures: &PointerCaptureTable,
    kind: PointerEventKind,
    event: &BlitzPointerEvent,
) -> (Option<NodeId>, EventScope) {
    let pointer_id = pointer_id_to_i64(event.id);
    if matches!(
        kind,
        PointerEventKind::Move | PointerEventKind::Up | PointerEventKind::Cancel
    ) && let Some(captured) = captures.target(pointer_id)
        && doc.get_node(captured).is_some()
    {
        return (Some(captured), EventScope::Captured);
    }
    let hit_node = doc
        .hit(event.page_x(), event.page_y())
        .map(|hit| hit.node_id)
        .or_else(|| doc.get_hover_node_id());
    (hit_node, EventScope::Target)
}

pub(super) fn build_pointer_event_data(
    doc: &BaseDocument,
    kind: PointerEventKind,
    event: &BlitzPointerEvent,
    target: Option<NodeId>,
) -> PointerEventData {
    let x = f64::from(event.coords.client_x);
    let y = f64::from(event.coords.client_y);
    let (local_x, local_y) = target
        .and_then(|node_id| doc.get_client_bounding_rect(node_id))
        .map_or((x, y), |rect| (x - rect.x, y - rect.y));
    let button = match kind {
        PointerEventKind::Down | PointerEventKind::Up | PointerEventKind::Cancel => {
            convert_button(event.button)
        }
        PointerEventKind::Move | PointerEventKind::Enter | PointerEventKind::Leave => {
            PointerButton::None
        }
    };
    PointerEventData {
        kind,
        x,
        y,
        local_x,
        local_y,
        button,
        buttons: convert_buttons(event.buttons),
        modifiers: convert_modifiers(event.mods),
        pointer_id: pointer_id_to_i64(event.id),
    }
}
