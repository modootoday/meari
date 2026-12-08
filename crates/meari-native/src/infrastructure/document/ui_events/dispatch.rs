//! Interactive listener registry, pointer capture, cursor intent, and interactive event dispatch.
use super::super::InteractiveDocument;
use super::{keyboard, pointer, wheel};
use blitz_dom::NodeId;
use blitz_traits::events::UiEvent;
use meari::domain::interaction_events::{
    CursorKind, FileDropEvent, KeyEventData, PointerEventData, PointerEventKind, WheelEventData,
};
use meari_platform::ClipboardPort;

/// Target identity associated with an interactive event or pointer capture.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct InteractiveTarget {
    pub node_id: NodeId,
    pub element_id: Option<String>,
    pub bridge_path: Option<String>,
}

/// Delivery scope of a dispatched interactive event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventScope {
    Target,
    Captured,
    Global,
}

/// Interactive event delivered to registered document listeners.
#[derive(Clone, Debug, PartialEq)]
pub enum InteractiveEvent {
    Pointer(PointerEventData),
    Wheel(WheelEventData),
    KeyDown(KeyEventData),
    KeyUp(KeyEventData),
    FileDrop(FileDropEvent),
}

enum CaptureRequest {
    Set { pointer_id: i64, target: NodeId },
    Release { pointer_id: i64 },
}

/// Mutable control handle exposed to interactive event handlers during dispatch.
pub struct InteractiveEventContext<'a> {
    target: Option<&'a InteractiveTarget>,
    scope: EventScope,
    prevented_default: bool,
    stopped_propagation: bool,
    cursor_update: Option<CursorKind>,
    capture_requests: Vec<CaptureRequest>,
}

impl<'a> InteractiveEventContext<'a> {
    fn new(target: Option<&'a InteractiveTarget>, scope: EventScope) -> Self {
        Self {
            target,
            scope,
            prevented_default: false,
            stopped_propagation: false,
            cursor_update: None,
            capture_requests: Vec::new(),
        }
    }

    pub fn target(&self) -> Option<&'a InteractiveTarget> {
        self.target
    }

    pub fn scope(&self) -> EventScope {
        self.scope
    }

    pub fn prevent_default(&mut self) {
        self.prevented_default = true;
    }

    pub fn is_default_prevented(&self) -> bool {
        self.prevented_default
    }

    pub fn stop_propagation(&mut self) {
        self.stopped_propagation = true;
    }

    pub fn is_propagation_stopped(&self) -> bool {
        self.stopped_propagation
    }

    pub fn set_pointer_capture(&mut self, pointer_id: i64, target: NodeId) {
        self.capture_requests
            .push(CaptureRequest::Set { pointer_id, target });
    }

    pub fn release_pointer_capture(&mut self, pointer_id: i64) {
        self.capture_requests
            .push(CaptureRequest::Release { pointer_id });
    }

    pub fn set_cursor(&mut self, cursor: CursorKind) {
        self.cursor_update = Some(cursor);
    }
}

type InteractiveCallback = Box<dyn FnMut(&InteractiveEvent, &mut InteractiveEventContext<'_>)>;

enum ListenerScope {
    All,
    Target(String),
    GlobalKey,
}

struct ListenerEntry {
    id: u64,
    scope: ListenerScope,
    callback: InteractiveCallback,
}

#[derive(Default)]
pub(in super::super) struct InteractionState {
    captures: pointer::PointerCaptureTable,
    cursor: CursorKind,
    pending_cursor_update: Option<CursorKind>,
    last_key_default_prevented: bool,
    file_drop_events: Vec<FileDropEvent>,
    pub(super) clipboard: Option<Box<dyn ClipboardPort>>,
    next_listener_id: u64,
    listeners: Vec<ListenerEntry>,
}

struct DispatchOutcome {
    prevented_default: bool,
    captured_reassigned_pointer: Option<i64>,
}

impl InteractiveDocument {
    pub fn set_pointer_capture(&mut self, pointer_id: i64, target: NodeId) -> Result<(), String> {
        if self.renderer.document.get_node(target).is_none() {
            return Err("cannot capture pointer for missing DOM node".into());
        }
        self.interaction.captures.set(pointer_id, target);
        Ok(())
    }

    pub fn set_pointer_capture_by_id(
        &mut self,
        pointer_id: i64,
        element_id: &str,
    ) -> Result<NodeId, String> {
        let target = self
            .renderer
            .document
            .get_element_by_id(element_id)
            .ok_or_else(|| format!("missing pointer capture element `{element_id}`"))?;
        self.interaction.captures.set(pointer_id, target);
        Ok(target)
    }

    pub fn release_pointer_capture(&mut self, pointer_id: i64) -> bool {
        self.interaction.captures.release(pointer_id).is_some()
    }

    pub fn pointer_capture_target(&self, pointer_id: i64) -> Option<NodeId> {
        self.interaction.captures.target(pointer_id)
    }

    pub fn set_cursor(&mut self, cursor: CursorKind) {
        if self.interaction.cursor != cursor {
            self.interaction.cursor = cursor;
            self.interaction.pending_cursor_update = Some(cursor);
        }
    }

    pub fn cursor(&self) -> CursorKind {
        self.interaction.cursor
    }

    pub fn take_cursor_update(&mut self) -> Option<CursorKind> {
        self.interaction.pending_cursor_update.take()
    }

    pub fn last_key_default_prevented(&self) -> bool {
        self.interaction.last_key_default_prevented
    }

    pub fn set_clipboard_port(&mut self, clipboard: Box<dyn ClipboardPort>) {
        self.interaction.clipboard = Some(clipboard);
    }

    pub fn add_interactive_handler(
        &mut self,
        handler: impl FnMut(&InteractiveEvent, &mut InteractiveEventContext<'_>) + 'static,
    ) -> u64 {
        self.push_listener(ListenerScope::All, Box::new(handler))
    }

    pub fn add_target_interactive_handler(
        &mut self,
        target_id: impl Into<String>,
        handler: impl FnMut(&InteractiveEvent, &mut InteractiveEventContext<'_>) + 'static,
    ) -> u64 {
        self.push_listener(ListenerScope::Target(target_id.into()), Box::new(handler))
    }

    pub fn add_global_key_handler(
        &mut self,
        mut handler: impl FnMut(&KeyEventData, bool, &mut InteractiveEventContext<'_>) + 'static,
    ) -> u64 {
        self.push_listener(
            ListenerScope::GlobalKey,
            Box::new(move |event, ctx| match event {
                InteractiveEvent::KeyDown(data) => handler(data, true, ctx),
                InteractiveEvent::KeyUp(data) => handler(data, false, ctx),
                _ => {}
            }),
        )
    }

    pub fn remove_interactive_handler(&mut self, id: u64) -> bool {
        let before = self.interaction.listeners.len();
        self.interaction.listeners.retain(|entry| entry.id != id);
        self.interaction.listeners.len() != before
    }

    pub fn handle_file_drop_event(&mut self, event: FileDropEvent) {
        self.interaction.file_drop_events.push(event.clone());
        let interactive = InteractiveEvent::FileDrop(event);
        let _ = self.dispatch_interactive(&interactive, None, EventScope::Global);
        self.renderer.document.shell_provider.request_redraw();
    }

    pub fn take_file_drop_events(&mut self) -> Vec<FileDropEvent> {
        std::mem::take(&mut self.interaction.file_drop_events)
    }

    fn push_listener(&mut self, scope: ListenerScope, callback: InteractiveCallback) -> u64 {
        self.interaction.next_listener_id = self.interaction.next_listener_id.saturating_add(1);
        let id = self.interaction.next_listener_id;
        self.interaction.listeners.push(ListenerEntry {
            id,
            scope,
            callback,
        });
        id
    }

    fn target_matches_name(
        &self,
        target: &InteractiveTarget,
        scope: EventScope,
        name: &str,
    ) -> bool {
        if target.element_id.as_deref() == Some(name) || target.bridge_path.as_deref() == Some(name)
        {
            return true;
        }
        if scope == EventScope::Captured {
            return false;
        }
        let doc = &self.renderer.document;
        doc.node_chain(target.node_id).into_iter().any(|node_id| {
            doc.get_node(node_id).is_some_and(|node| {
                node.attr(blitz_dom::LocalName::from("id")) == Some(name)
                    || node.attr(blitz_dom::LocalName::from("data-bridge-path")) == Some(name)
            })
        })
    }

    fn dispatch_interactive(
        &mut self,
        event: &InteractiveEvent,
        target_node: Option<NodeId>,
        scope: EventScope,
    ) -> DispatchOutcome {
        if self.interaction.listeners.is_empty() {
            return DispatchOutcome {
                prevented_default: false,
                captured_reassigned_pointer: None,
            };
        }
        let target = target_node
            .and_then(|node_id| pointer::target_for_node(&self.renderer.document, node_id));
        let mut listeners = std::mem::take(&mut self.interaction.listeners);
        let mut ctx = InteractiveEventContext::new(target.as_ref(), scope);
        let is_key_event = matches!(
            event,
            InteractiveEvent::KeyDown(_) | InteractiveEvent::KeyUp(_)
        );

        // Phase 1: Target-scoped listeners (bubbling for normal events, direct for captured).
        if let Some(target_ref) = target.as_ref() {
            for entry in &mut listeners {
                if ctx.is_propagation_stopped() {
                    break;
                }
                if let ListenerScope::Target(name) = &entry.scope
                    && self.target_matches_name(target_ref, scope, name)
                {
                    (entry.callback)(event, &mut ctx);
                }
            }
        }

        // Phase 2: Global key listeners and document-wide interactive listeners.
        if !ctx.is_propagation_stopped() {
            let global_scope = if is_key_event && target.is_none() {
                EventScope::Global
            } else {
                scope
            };
            ctx.scope = global_scope;
            for entry in &mut listeners {
                if ctx.is_propagation_stopped() {
                    break;
                }
                match &entry.scope {
                    ListenerScope::All => (entry.callback)(event, &mut ctx),
                    ListenerScope::GlobalKey if is_key_event => {
                        ctx.scope = EventScope::Global;
                        (entry.callback)(event, &mut ctx);
                    }
                    _ => {}
                }
            }
        }

        let mut reentrant = std::mem::take(&mut self.interaction.listeners);
        listeners.append(&mut reentrant);
        self.interaction.listeners = listeners;

        let mut captured_reassigned_pointer = None;
        for req in ctx.capture_requests {
            match req {
                CaptureRequest::Set { pointer_id, target } => {
                    if self.renderer.document.get_node(target).is_some() {
                        self.interaction.captures.set(pointer_id, target);
                        captured_reassigned_pointer = Some(pointer_id);
                    }
                }
                CaptureRequest::Release { pointer_id } => {
                    self.interaction.captures.release(pointer_id);
                }
            }
        }
        if let Some(cursor) = ctx.cursor_update {
            self.set_cursor(cursor);
        }
        DispatchOutcome {
            prevented_default: ctx.prevented_default,
            captured_reassigned_pointer,
        }
    }

    pub(super) fn dispatch_interactive_ui_event(&mut self, event: &UiEvent) -> bool {
        match event {
            UiEvent::PointerDown(ev) => self.dispatch_pointer(PointerEventKind::Down, ev),
            UiEvent::PointerMove(ev) => self.dispatch_pointer(PointerEventKind::Move, ev),
            UiEvent::PointerUp(ev) => self.dispatch_pointer(PointerEventKind::Up, ev),
            UiEvent::PointerCancel(ev) => self.dispatch_pointer(PointerEventKind::Cancel, ev),
            UiEvent::PointerLeave(ev) => self.dispatch_pointer(PointerEventKind::Leave, ev),
            UiEvent::Wheel(ev) => {
                let target = wheel::resolve_wheel_target(&self.renderer.document, ev);
                let data = wheel::build_wheel_event_data(ev);
                self.dispatch_interactive(
                    &InteractiveEvent::Wheel(data),
                    target,
                    EventScope::Target,
                )
                .prevented_default
            }
            UiEvent::KeyDown(ev) => {
                let target = self.renderer.document.get_focussed_node_id();
                let data = keyboard::build_key_event_data(ev);
                let scope = if target.is_some() {
                    EventScope::Target
                } else {
                    EventScope::Global
                };
                let prevented = self
                    .dispatch_interactive(&InteractiveEvent::KeyDown(data), target, scope)
                    .prevented_default;
                self.interaction.last_key_default_prevented = prevented;
                prevented
            }
            UiEvent::KeyUp(ev) => {
                let target = self.renderer.document.get_focussed_node_id();
                let data = keyboard::build_key_event_data(ev);
                let scope = if target.is_some() {
                    EventScope::Target
                } else {
                    EventScope::Global
                };
                let prevented = self
                    .dispatch_interactive(&InteractiveEvent::KeyUp(data), target, scope)
                    .prevented_default;
                self.interaction.last_key_default_prevented = prevented;
                prevented
            }
            UiEvent::Ime(_) | UiEvent::AppleStandardKeybinding(_) => false,
        }
    }

    fn dispatch_pointer(
        &mut self,
        kind: PointerEventKind,
        ev: &blitz_traits::events::BlitzPointerEvent,
    ) -> bool {
        let pointer_id = pointer::pointer_id_to_i64(ev.id);
        let (target, scope) = pointer::resolve_pointer_target(
            &self.renderer.document,
            &self.interaction.captures,
            kind,
            ev,
        );
        let data = pointer::build_pointer_event_data(&self.renderer.document, kind, ev, target);
        let outcome = self.dispatch_interactive(&InteractiveEvent::Pointer(data), target, scope);
        if matches!(kind, PointerEventKind::Up | PointerEventKind::Cancel)
            && outcome.captured_reassigned_pointer != Some(pointer_id)
        {
            self.interaction.captures.release(pointer_id);
        }
        outcome.prevented_default
    }
}
