//! `onPointer*`, `onWheel`, `onKeyDown`, and `onKeyUp` listener bindings for `WebDocument`.
use super::super::{Inner, WebDocument, listener::Listener};
use crate::domain::interaction_events::{
    InteractiveEventBinding, InteractiveEventKind, KeyEventData, Modifiers, PointerButton,
    PointerButtons, PointerEventData, PointerEventKind, WheelDeltaMode, WheelEventData,
};
use std::rc::Rc;
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, Event, KeyboardEvent, Node, PointerEvent};

#[wasm_bindgen]
extern "C" {
    type WheelEventAccess;
    #[wasm_bindgen(method, getter, structural, js_name = deltaX)]
    fn delta_x(this: &WheelEventAccess) -> f64;
    #[wasm_bindgen(method, getter, structural, js_name = deltaY)]
    fn delta_y(this: &WheelEventAccess) -> f64;
    #[wasm_bindgen(method, getter, structural, js_name = deltaZ)]
    fn delta_z(this: &WheelEventAccess) -> f64;
    #[wasm_bindgen(method, getter, structural, js_name = deltaMode)]
    fn delta_mode(this: &WheelEventAccess) -> u32;
    #[wasm_bindgen(method, getter, structural, js_name = clientX)]
    fn client_x(this: &WheelEventAccess) -> f64;
    #[wasm_bindgen(method, getter, structural, js_name = clientY)]
    fn client_y(this: &WheelEventAccess) -> f64;
    #[wasm_bindgen(method, getter, structural, js_name = ctrlKey)]
    fn ctrl_key(this: &WheelEventAccess) -> bool;
    #[wasm_bindgen(method, getter, structural, js_name = shiftKey)]
    fn shift_key(this: &WheelEventAccess) -> bool;
    #[wasm_bindgen(method, getter, structural, js_name = altKey)]
    fn alt_key(this: &WheelEventAccess) -> bool;
    #[wasm_bindgen(method, getter, structural, js_name = metaKey)]
    fn meta_key(this: &WheelEventAccess) -> bool;
}

/// Normalized interactive event delivered to Web listeners.
#[derive(Clone, Debug, PartialEq)]
pub enum WebInteractiveEvent {
    Pointer(PointerEventData),
    Wheel(WheelEventData),
    KeyDown(KeyEventData),
    KeyUp(KeyEventData),
}

pub(in super::super) type WebInteractiveCallback =
    Box<dyn FnMut(&str, &InteractiveEventBinding, &WebInteractiveEvent)>;

fn event_kind_for_dom(name: &str) -> Option<InteractiveEventKind> {
    Some(match name {
        "pointerdown" => InteractiveEventKind::PointerDown,
        "pointermove" => InteractiveEventKind::PointerMove,
        "pointerup" => InteractiveEventKind::PointerUp,
        "pointercancel" => InteractiveEventKind::PointerCancel,
        "pointerenter" => InteractiveEventKind::PointerEnter,
        "pointerleave" => InteractiveEventKind::PointerLeave,
        "wheel" => InteractiveEventKind::Wheel,
        "keydown" => InteractiveEventKind::KeyDown,
        "keyup" => InteractiveEventKind::KeyUp,
        _ => return None,
    })
}

fn pointer_kind(kind: InteractiveEventKind) -> Option<PointerEventKind> {
    Some(match kind {
        InteractiveEventKind::PointerDown => PointerEventKind::Down,
        InteractiveEventKind::PointerMove => PointerEventKind::Move,
        InteractiveEventKind::PointerUp => PointerEventKind::Up,
        InteractiveEventKind::PointerCancel => PointerEventKind::Cancel,
        InteractiveEventKind::PointerEnter => PointerEventKind::Enter,
        InteractiveEventKind::PointerLeave => PointerEventKind::Leave,
        _ => return None,
    })
}

fn to_pointer_button(button: i16) -> PointerButton {
    match button {
        0 => PointerButton::Primary,
        1 => PointerButton::Auxiliary,
        2 => PointerButton::Secondary,
        3 => PointerButton::Back,
        4 => PointerButton::Forward,
        other => PointerButton::Other(other),
    }
}

fn build_pointer_data(
    kind: PointerEventKind,
    event: &PointerEvent,
    target_id: Option<String>,
) -> PointerEventData {
    PointerEventData {
        kind,
        pointer_id: event.pointer_id() as i64,
        button: to_pointer_button(event.button()),
        buttons: PointerButtons::from_bits(event.buttons()),
        x: event.client_x() as f32,
        y: event.client_y() as f32,
        modifiers: Modifiers {
            ctrl: event.ctrl_key(),
            shift: event.shift_key(),
            alt: event.alt_key(),
            meta: event.meta_key(),
        },
        is_primary: event.is_primary(),
        target_id,
    }
}

fn build_wheel_data(event: &Event) -> WheelEventData {
    let wheel: &WheelEventAccess = event.unchecked_ref();
    WheelEventData {
        delta_x: wheel.delta_x(),
        delta_y: wheel.delta_y(),
        delta_z: wheel.delta_z(),
        delta_mode: match wheel.delta_mode() {
            1 => WheelDeltaMode::Line,
            2 => WheelDeltaMode::Page,
            _ => WheelDeltaMode::Pixel,
        },
        x: wheel.client_x() as f32,
        y: wheel.client_y() as f32,
        modifiers: Modifiers {
            ctrl: wheel.ctrl_key(),
            shift: wheel.shift_key(),
            alt: wheel.alt_key(),
            meta: wheel.meta_key(),
        },
    }
}

fn build_key_data(event: &KeyboardEvent) -> KeyEventData {
    KeyEventData {
        key: event.key(),
        code: event.code(),
        repeat: event.repeat(),
        is_composing: event.is_composing(),
        modifiers: Modifiers {
            ctrl: event.ctrl_key(),
            shift: event.shift_key(),
            alt: event.alt_key(),
            meta: event.meta_key(),
        },
    }
}

impl Inner {
    fn resolve_interactive_path(&self, event: &Event) -> Option<(String, Element)> {
        let target = event.target()?.dyn_into::<Node>().ok()?;
        if !self.shell.contains(Some(&target)) {
            return None;
        }
        let mut current = target
            .dyn_ref::<Element>()
            .cloned()
            .or_else(|| target.parent_element());
        while let Some(element) = current {
            if element.is_same_node(Some(self.shell.as_ref())) {
                break;
            }
            if let Some((path, _)) = self
                .frame
                .nodes
                .iter()
                .find(|(_, node)| node.is_same_node(Some(element.as_ref())))
                && (self.interactive_events.contains_key(path)
                    || self.interactive_state_events.contains_key(path))
            {
                return Some((path.clone(), element));
            }
            current = element.parent_element();
        }
        None
    }
}

impl WebDocument {
    pub fn add_interactive_handler(
        &mut self,
        handler: impl FnMut(&str, &InteractiveEventBinding, &WebInteractiveEvent) + 'static,
    ) -> u64 {
        let mut inner = self.inner.borrow_mut();
        inner.next_interactive_listener_id = inner.next_interactive_listener_id.saturating_add(1);
        let id = inner.next_interactive_listener_id;
        inner.interactive_listeners.push((id, Box::new(handler)));
        id
    }

    pub fn remove_interactive_handler(&mut self, id: u64) -> bool {
        let mut inner = self.inner.borrow_mut();
        let before = inner.interactive_listeners.len();
        inner
            .interactive_listeners
            .retain(|(entry_id, _)| *entry_id != id);
        inner.interactive_listeners.len() != before
    }

    pub fn interactive_bindings(&self, path: &str) -> Vec<InteractiveEventBinding> {
        self.inner
            .borrow()
            .interactive_events
            .get(path)
            .cloned()
            .unwrap_or_default()
    }

    pub(in super::super) fn install_interactive_dispatchers(&mut self) -> Result<(), String> {
        let shell = self.inner.borrow().shell.clone();
        let target: web_sys::EventTarget = shell.unchecked_into();
        for dom_kind in [
            "pointerdown",
            "pointermove",
            "pointerup",
            "pointercancel",
            "pointerenter",
            "pointerleave",
            "wheel",
            "keydown",
            "keyup",
        ] {
            let weak = Rc::downgrade(&self.inner);
            self.listeners
                .push(Listener::capture(target.clone(), dom_kind, move |event| {
                    let Some(owner) = weak.upgrade() else { return };
                    let Some(kind) = event_kind_for_dom(dom_kind) else {
                        return;
                    };
                    let result = (|| -> Result<(), String> {
                        let mut inner = owner.borrow_mut();
                        if inner.closed || inner.poisoned || inner.overlay_blocks_event(&event) {
                            return Ok(());
                        }
                        let Some((path, element)) = inner.resolve_interactive_path(&event) else {
                            return Ok(());
                        };
                        let bindings = inner
                            .interactive_events
                            .get(&path)
                            .map(|list| {
                                list.iter()
                                    .filter(|binding| binding.kind == kind)
                                    .cloned()
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_default();

                        if !bindings.is_empty() {
                            let target_id = element.get_attribute("id");
                            let normalized = if let Some(pkind) = pointer_kind(kind) {
                                let pe = event
                                    .dyn_ref::<PointerEvent>()
                                    .ok_or("expected PointerEvent")?;
                                Some(WebInteractiveEvent::Pointer(build_pointer_data(
                                    pkind, pe, target_id,
                                )))
                            } else if kind == InteractiveEventKind::Wheel {
                                Some(WebInteractiveEvent::Wheel(build_wheel_data(&event)))
                            } else if let Some(ke) = event.dyn_ref::<KeyboardEvent>() {
                                if ke.is_composing() {
                                    None
                                } else if kind == InteractiveEventKind::KeyDown {
                                    Some(WebInteractiveEvent::KeyDown(build_key_data(ke)))
                                } else {
                                    Some(WebInteractiveEvent::KeyUp(build_key_data(ke)))
                                }
                            } else {
                                None
                            };

                            if let Some(normalized) = normalized {
                                for binding in &bindings {
                                    if binding.prevent_default {
                                        event.prevent_default();
                                    }
                                    if binding.stop_propagation {
                                        event.stop_propagation();
                                    }
                                    if binding.capture_pointer
                                        && let Some(pe) = event.dyn_ref::<PointerEvent>()
                                    {
                                        let _ = element.set_pointer_capture(pe.pointer_id());
                                    }
                                    if matches!(
                                        kind,
                                        InteractiveEventKind::PointerUp
                                            | InteractiveEventKind::PointerCancel
                                    ) && let Some(pe) = event.dyn_ref::<PointerEvent>()
                                    {
                                        let _ = element.release_pointer_capture(pe.pointer_id());
                                    }
                                    let mut listeners =
                                        std::mem::take(&mut inner.interactive_listeners);
                                    for (_, cb) in &mut listeners {
                                        cb(&path, binding, &normalized);
                                    }
                                    let mut reentrant =
                                        std::mem::take(&mut inner.interactive_listeners);
                                    listeners.append(&mut reentrant);
                                    inner.interactive_listeners = listeners;
                                }
                            }
                        }

                        if let Some(state_event) =
                            inner.interactive_state_events.get(&path).and_then(|list| {
                                list.iter()
                                    .find(|(k, _)| *k == kind)
                                    .map(|(_, ev)| ev.clone())
                            })
                        {
                            let mut staged = inner.program.clone();
                            let projection = staged.dispatch(&state_event)?;
                            inner.apply_state_projection(staged, projection)?;
                        }
                        Ok(())
                    })();
                    if let Err(err) = result {
                        owner.borrow_mut().last_error = Some(err);
                    }
                })?);
        }
        Ok(())
    }
}
