//! Split from the parent module to keep files under the 600-line structure limit.
use super::*;
use crate::domain::widgets::{Action, Family};
use blitz_dom::{BaseDocument, DocGuard, DocGuardMut, Document, EventDriver, EventHandler, NodeId};
use blitz_traits::events::{
    BlitzImeEvent, BlitzKeyEvent, DomEvent, DomEventData, EventState, UiEvent,
};
use keyboard_types::{Code, Key, NamedKey};

fn focused_text_input_flags(doc: &BaseDocument) -> Option<(NodeId, bool, bool)> {
    let focus_id = doc.get_focussed_node_id()?;
    let node = doc.get_node(focus_id)?;
    let element = node.element_data()?;
    let input = element.text_input_data()?;
    let readonly = element.has_attr(blitz_dom::local_name!("disabled"))
        || element.has_attr(blitz_dom::local_name!("readonly"))
        || element.attr(blitz_dom::local_name!("aria-disabled")) == Some("true")
        || element.attr(blitz_dom::local_name!("aria-readonly")) == Some("true");
    Some((focus_id, input.is_multiline, readonly))
}

fn has_action_modifier(key: &BlitzKeyEvent) -> bool {
    use meari_platform::PlatformHost as _;
    if meari_platform::current().os_family() == meari_platform::OsFamily::MacOs {
        key.modifiers.meta() && !key.modifiers.ctrl() && !key.modifiers.alt()
    } else {
        key.modifiers.ctrl() && !key.modifiers.alt() && !key.modifiers.meta()
    }
}

fn shortcut_letter(key: &BlitzKeyEvent) -> Option<&'static str> {
    if let Key::Character(text) = &key.key {
        match text.to_ascii_lowercase().as_str() {
            "a" => return Some("a"),
            "c" => return Some("c"),
            "v" => return Some("v"),
            "x" => return Some("x"),
            _ => {}
        }
    }
    match key.code {
        Code::KeyA => Some("a"),
        Code::KeyC => Some("c"),
        Code::KeyV => Some("v"),
        Code::KeyX => Some("x"),
        _ => None,
    }
}

fn sanitize_preedit_cursor(text: &str, cursor: Option<(usize, usize)>) -> Option<(usize, usize)> {
    let (start, end) = cursor?;
    let clamp_boundary = |idx: usize| -> usize {
        let mut pos = idx.min(text.len());
        while pos > 0 && !text.is_char_boundary(pos) {
            pos -= 1;
        }
        pos
    };
    let start = clamp_boundary(start);
    let end = clamp_boundary(end).max(start);
    Some((start, end))
}

fn normalize_clipboard_paste(raw: &str, is_multiline: bool) -> String {
    if is_multiline {
        raw.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        raw.chars().filter(|&ch| ch != '\r' && ch != '\n').collect()
    }
}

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

    fn record_direct_text_edit(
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

impl EventHandler for QueuedHandler<'_> {
    fn handle_event(
        &mut self,
        chain: &[NodeId],
        event: &mut DomEvent,
        document: &mut dyn Document,
        state: &mut EventState,
    ) {
        let doc = document.inner();
        let paths: Vec<_> = chain
            .iter()
            .filter_map(|id| {
                doc.get_node(*id)?
                    .attr(blitz_dom::LocalName::from("data-bridge-path"))
                    .map(str::to_owned)
            })
            .collect();
        let path = paths.first().cloned();
        let Some(path) = path else {
            return;
        };
        if let DomEventData::Input(input) = &event.data {
            use meari::domain::input_event::{InputKind, InputPayload};
            if self.callback_inputs.contains(&path) {
                self.input_events
                    .push((path.clone(), InputPayload::Text(input.value.clone())));
            } else if let Some(binding) = self.source_inputs.get(&path) {
                let payload = match binding.kind {
                    InputKind::Text
                    | InputKind::Select
                    | InputKind::Textarea
                    | InputKind::Color => Some(InputPayload::Text(input.value.clone())),
                    InputKind::Number | InputKind::Range => input
                        .value
                        .parse::<f64>()
                        .ok()
                        .and_then(serde_json::Number::from_f64)
                        .map(InputPayload::Number)
                        .or_else(|| Some(InputPayload::Text(input.value.clone()))),
                    InputKind::Checked => chain
                        .first()
                        .and_then(|id| doc.get_node(*id))
                        .and_then(|node| node.element_data())
                        .and_then(|data| data.checkbox_input_checked())
                        .map(InputPayload::Checked),
                };
                if let Some(payload) = payload {
                    self.input_events.push((path.clone(), payload));
                }
            } else {
                self.inputs.insert(path.clone(), input.value.clone());
            }
        }
        if let DomEventData::Click(_) = &event.data
            && let Some(overlay) = self.session.top_overlay()
        {
            let inside = overlay
                .content
                .as_ref()
                .into_iter()
                .chain(overlay.trigger.as_ref())
                .any(|scope| path == *scope || path.starts_with(&format!("{scope}/")));
            if !inside {
                self.actions
                    .push(Action::DismissOutside { path: path.clone() });
                if overlay.modal && [Family::Dialog, Family::AlertDialog].contains(&overlay.family)
                {
                    state.prevent_default();
                    return;
                }
            }
        }
        if let DomEventData::Click(_) = &event.data
            && let Some(button) = chain.iter().find_map(|id| {
                let node = doc.get_node(*id)?;
                ([
                    blitz_dom::local_name!("button"),
                    blitz_dom::local_name!("summary"),
                ]
                .contains(&node.element_data()?.name.local))
                .then(|| {
                    node.attr(blitz_dom::LocalName::from("data-bridge-path"))
                        .map(str::to_owned)
                })
                .flatten()
            })
            && !self.session.is_control(&button)
        {
            self.actions.push(Action::Activate { path: button });
            state.prevent_default();
            return;
        }
        if let DomEventData::KeyDown(key) = &event.data
            && !key.is_composing
            && ["Enter", " "].contains(&key.key.to_string().as_str())
            && !self.session.is_control(&path)
            && chain
                .first()
                .and_then(|id| doc.get_node(*id))
                .and_then(|node| node.element_data())
                .is_some_and(|e| {
                    [
                        blitz_dom::local_name!("button"),
                        blitz_dom::local_name!("summary"),
                    ]
                    .contains(&e.name.local)
                })
        {
            let controlled_toggle = chain.iter().any(|id| {
                doc.get_node(*id).is_some_and(|node| {
                    node.attr(blitz_dom::LocalName::from("data-meari-controlled-toggle"))
                        .is_some()
                })
            });
            self.actions.push(if controlled_toggle {
                Action::Key {
                    path,
                    key: key.key.to_string(),
                    shift: key.modifiers.shift(),
                }
            } else {
                Action::Activate { path }
            });
            state.prevent_default();
            return;
        }
        let Some(widget) = self.session.owner(&path) else {
            return;
        };
        match &event.data {
            DomEventData::Click(_) => {
                if let Some(path) = paths.iter().find(|path| {
                    widget.trigger.as_ref() == Some(path)
                        || widget.close_paths.contains(path)
                        || widget.items.iter().any(|item| item.path == **path)
                }) {
                    self.actions.push(Action::Activate { path: path.clone() });
                    state.prevent_default();
                }
            }
            DomEventData::KeyDown(key) if !key.is_composing => {
                let key_name = key.key.to_string();
                let trap = key_name == "Tab"
                    && widget.open
                    && widget.modal
                    && [Family::Dialog, Family::AlertDialog].contains(&widget.family);
                let navigation = widget.items.iter().any(|i| i.path == path)
                    || widget.trigger.as_deref() == Some(&path);
                let control = if widget.family == Family::RadioGroup {
                    navigation
                        && (key_name == "Enter" || widget.radio_model(false).handles_key(&key_name))
                } else {
                    trap || key_name == "Escape"
                        || (widget.close_paths.contains(&path)
                            && ["Enter", " "].contains(&key_name.as_str()))
                        || (navigation
                            && [
                                "ArrowLeft",
                                "ArrowRight",
                                "ArrowUp",
                                "ArrowDown",
                                "Home",
                                "End",
                                "Enter",
                                " ",
                            ]
                            .contains(&key_name.as_str()))
                };
                if control {
                    self.actions.push(Action::Key {
                        path,
                        key: key_name,
                        shift: key.modifiers.shift(),
                    });
                    state.prevent_default();
                }
            }
            _ => {}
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
                let Some((focus_id, _, readonly)) =
                    focused_text_input_flags(&self.renderer.document)
                else {
                    return;
                };
                if readonly {
                    if matches!(ime_event, BlitzImeEvent::Disabled) {
                        self.renderer
                            .document
                            .with_text_input(focus_id, |mut driver| {
                                if driver.editor.is_composing() {
                                    driver.clear_compose();
                                }
                            });
                    }
                    return;
                }
                match ime_event {
                    BlitzImeEvent::Commit(text) => {
                        self.renderer
                            .document
                            .with_text_input(focus_id, |mut driver| {
                                if driver.editor.is_composing() {
                                    driver.clear_compose();
                                }
                            });
                        UiEvent::Ime(BlitzImeEvent::Commit(text))
                    }
                    BlitzImeEvent::Preedit(text, cursor) => {
                        let cursor = sanitize_preedit_cursor(&text, cursor);
                        UiEvent::Ime(BlitzImeEvent::Preedit(text, cursor))
                    }
                    other => UiEvent::Ime(other),
                }
            }
            UiEvent::KeyDown(ref key)
                if focused_text_input_flags(&self.renderer.document).is_some() =>
            {
                let (focus_id, is_multiline, readonly) =
                    focused_text_input_flags(&self.renderer.document)
                        .expect("focused text input checked");
                if key.is_composing {
                    return;
                }
                if key.key != Key::Named(NamedKey::Tab) && has_action_modifier(key) {
                    match shortcut_letter(key) {
                        Some("a") => {
                            let shift = key.modifiers.shift();
                            self.renderer
                                .document
                                .with_text_input(focus_id, |mut driver| {
                                    if shift {
                                        driver.collapse_selection();
                                    } else {
                                        driver.select_all();
                                    }
                                });
                            self.renderer.document.shell_provider.request_redraw();
                            return;
                        }
                        Some("c") => {
                            let mut copied = None;
                            self.renderer.document.with_text_input(focus_id, |driver| {
                                copied = driver.editor.selected_text().map(str::to_owned);
                            });
                            if let Some(text) = copied {
                                let _ = self
                                    .renderer
                                    .document
                                    .shell_provider
                                    .set_clipboard_text(text);
                            }
                            return;
                        }
                        Some("x") => {
                            if readonly {
                                return;
                            }
                            let mut cut: Option<(Option<String>, String)> = None;
                            self.renderer
                                .document
                                .with_text_input(focus_id, |mut driver| {
                                    let selected = driver.editor.selected_text().map(str::to_owned);
                                    if selected.is_some() {
                                        if driver.editor.is_composing() {
                                            driver.clear_compose();
                                        }
                                        driver.delete_selection();
                                    }
                                    cut = Some((selected, driver.editor.raw_text().to_string()));
                                });
                            if let Some((Some(selected), new_text)) = cut {
                                let _ = self
                                    .renderer
                                    .document
                                    .shell_provider
                                    .set_clipboard_text(selected);
                                self.record_direct_text_edit(focus_id, new_text, &callback_inputs);
                            }
                            return;
                        }
                        Some("v") => {
                            if readonly {
                                return;
                            }
                            if let Ok(raw) =
                                self.renderer.document.shell_provider.get_clipboard_text()
                            {
                                let text = normalize_clipboard_paste(&raw, is_multiline);
                                let mut new_text = None;
                                self.renderer
                                    .document
                                    .with_text_input(focus_id, |mut driver| {
                                        if driver.editor.is_composing() {
                                            driver.clear_compose();
                                        }
                                        driver.insert_or_replace_selection(&text);
                                        new_text = Some(driver.editor.raw_text().to_string());
                                    });
                                if let Some(new_text) = new_text {
                                    self.record_direct_text_edit(
                                        focus_id,
                                        new_text,
                                        &callback_inputs,
                                    );
                                }
                            }
                            return;
                        }
                        _ => {}
                    }
                }
                if readonly
                    && (matches!(
                        key.key,
                        Key::Named(NamedKey::Backspace | NamedKey::Delete | NamedKey::Enter)
                    ) || matches!(key.key, Key::Character(_)))
                {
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
