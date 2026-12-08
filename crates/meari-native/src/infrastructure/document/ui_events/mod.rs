//! Interactive UI event dispatch entry point for [`InteractiveDocument`].
mod clipboard;
mod dispatch;
mod keyboard;
mod pointer;
#[cfg(test)]
mod tests;
mod wheel;
mod widget_handler;

use super::*;
use blitz_dom::{DocGuard, DocGuardMut, Document, EventDriver, NodeId};
use blitz_traits::events::UiEvent;

pub(super) use dispatch::InteractionState;
pub use dispatch::{EventScope, InteractiveEvent, InteractiveEventContext, InteractiveTarget};
pub use pointer::{convert_button, convert_buttons, convert_modifiers, pointer_id_to_i64};

impl InteractiveDocument {
    fn element_path_for_node(&self, node_id: NodeId) -> Option<String> {
        let doc = &self.renderer.document;
        let node = doc.get_node(node_id)?;
        let dom_id = node.attr(blitz_dom::LocalName::from("id"));
        let bridge_path = node.attr(blitz_dom::LocalName::from("data-bridge-path"));
        self.elements
            .iter()
            .find(|element| {
                dom_id.is_some_and(|id| element.id == id)
                    || bridge_path.is_some_and(|path| element.owns_path(path))
            })
            .map(|element| element.path.clone())
    }

    fn apply_input_events(
        &mut self,
        callback_inputs: &std::collections::BTreeSet<String>,
        input_events: Vec<(String, meari::domain::input_event::InputPayload)>,
    ) {
        use meari::domain::input_event::InputPayload;
        for (path, payload) in input_events {
            let result = if callback_inputs.contains(&path) {
                match &payload {
                    InputPayload::Text(value) => self.enqueue_callback_text(&path, value),
                    _ => Err("text callback received a non-text payload".into()),
                }
            } else if let InputPayload::Text(raw) = &payload
                && let Some(binding) = self.state_inputs.get(&path).cloned()
            {
                self.normalize_text_input_payload(&path, &binding, raw)
                    .and_then(|normalized| self.dispatch_source_input(&path, &normalized))
            } else {
                self.dispatch_source_input(&path, &payload)
            };
            match result {
                Ok(()) => {
                    if let InputPayload::Text(value) = payload {
                        self.input_values.insert(path, value);
                    }
                }
                Err(error) => {
                    // The engine edits its property before emitting Input; restore the model value.
                    self.last_error = Some(match self.patch() {
                        Ok(()) => error,
                        Err(restore) => {
                            self.source_input_poisoned = true;
                            format!("{error}; source input recovery failed: {restore}")
                        }
                    });
                }
            }
        }
    }

    pub(super) fn record_direct_text_edit(
        &mut self,
        focus_id: NodeId,
        new_text: String,
        callback_inputs: &std::collections::BTreeSet<String>,
    ) {
        self.renderer.document.shell_provider.request_redraw();
        let Some(path) = self.element_path_for_node(focus_id) else {
            return;
        };
        if callback_inputs.contains(&path) || self.state_inputs.contains_key(&path) {
            self.apply_input_events(
                callback_inputs,
                vec![(
                    path,
                    meari::domain::input_event::InputPayload::Text(new_text),
                )],
            );
        } else {
            self.input_values.insert(path, new_text);
        }
    }
}

impl Document for InteractiveDocument {
    fn inner(&self) -> DocGuard<'_> {
        self.renderer.document.inner()
    }
    fn inner_mut(&mut self) -> DocGuardMut<'_> {
        self.renderer.document.inner_mut()
    }
    fn handle_ui_event(&mut self, event: UiEvent) {
        if self.source_input_poisoned {
            self.last_error =
                Some("source input document requires remount after failed recovery".into());
            return;
        }
        if !matches!(event, UiEvent::KeyDown(ref key) if key.is_composing)
            && self.dispatch_interactive_ui_event(&event)
        {
            return;
        }
        let mut actions = Vec::new();
        let epoch = self
            .callback_scope()
            .map_or(self.application_generation, |scope| scope.source_generation);
        let definition = self
            .state_program
            .as_ref()
            .map_or(self.application_definition_revision, |program| {
                program.definition_revision()
            });
        let commit_owners = self.range_commit_owners();
        if matches!(&event, UiEvent::PointerCancel(_) | UiEvent::PointerLeave(_))
            || matches!(&event, UiEvent::KeyDown(key) if ["Escape", "Tab"].contains(&key.key.to_string().as_str()))
        {
            self.range_inputs.cancel();
        }
        if let Some((path, value)) =
            self.range_inputs
                .pending(&self.renderer.document, epoch, definition, &commit_owners)
        {
            if let Err(error) = self.enqueue_range_commit(&path, &value) {
                self.last_error = Some(error);
                return;
            }
            self.range_inputs.acknowledge();
        }
        match self.range_inputs.handle(
            &mut self.renderer.document,
            epoch,
            definition,
            &commit_owners,
            &event,
        ) {
            Ok(Some(outcome)) => {
                if let Some(value) = outcome.value
                    && let Err(error) = self.set_input_value(&outcome.path, &value)
                {
                    self.range_inputs.cancel();
                    self.last_error = Some(match self.patch() {
                        Ok(()) => error,
                        Err(restore) => {
                            self.source_input_poisoned = true;
                            format!("{error}; range input recovery failed: {restore}")
                        }
                    });
                    return;
                }
                let commit_owners = self.range_commit_owners();
                if let Err(error) = self.range_inputs.finish(
                    &self.renderer.document,
                    epoch,
                    definition,
                    &commit_owners,
                    outcome.release.as_ref(),
                ) {
                    self.range_inputs.cancel();
                    self.last_error = Some(error);
                    return;
                }
                if let Some((path, value)) = self.range_inputs.pending(
                    &self.renderer.document,
                    epoch,
                    definition,
                    &commit_owners,
                ) {
                    if let Err(error) = self.enqueue_range_commit(&path, &value) {
                        self.last_error = Some(error);
                        return;
                    }
                    self.range_inputs.acknowledge();
                }
                return;
            }
            Err(error) => {
                self.range_inputs.cancel();
                self.last_error = Some(error);
                return;
            }
            Ok(None) => {}
        }
        let callback_inputs = self
            .callbacks
            .as_ref()
            .map(|callbacks| callbacks.text_paths())
            .unwrap_or_default();
        let event = match event {
            UiEvent::Ime(ime_event) => {
                let Some(filtered) =
                    keyboard::filter_ime_event(&mut self.renderer.document, ime_event)
                else {
                    return;
                };
                filtered
            }
            UiEvent::KeyDown(ref key)
                if keyboard::focused_text_input_flags(&self.renderer.document).is_some() =>
            {
                let (focus_id, is_multiline, readonly) =
                    keyboard::focused_text_input_flags(&self.renderer.document)
                        .expect("focused text input checked");
                if key.is_composing {
                    return;
                }
                if self.handle_text_input_shortcut(
                    key,
                    focus_id,
                    is_multiline,
                    readonly,
                    &callback_inputs,
                ) {
                    return;
                }
                if readonly && keyboard::is_readonly_edit_key(key) {
                    return;
                }
                event
            }
            other => other,
        };
        let mut input_events = Vec::new();
        let handler = QueuedHandler {
            session: &self.session,
            actions: &mut actions,
            inputs: &mut self.input_values,
            source_inputs: &self.state_inputs,
            input_events: &mut input_events,
            callback_inputs: &callback_inputs,
        };
        let previous_focus = self.renderer.document.get_focussed_node_id();
        EventDriver::new(&mut self.renderer.document, handler).handle_ui_event(event);
        let current_focus = self.renderer.document.get_focussed_node_id();
        if previous_focus != current_focus {
            self.session.focus = current_focus.and_then(|id| self.element_path_for_node(id));
            if let Err(error) = self.sync_radio_focus() {
                self.last_error = Some(error);
                return;
            }
        }
        self.apply_input_events(&callback_inputs, input_events);
        for action in actions {
            if let Err(error) = self.dispatch(action) {
                self.last_error = Some(error);
            }
        }
    }
}
