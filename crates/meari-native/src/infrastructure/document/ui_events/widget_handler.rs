//! DOM EventHandler bridging Blitz DOM events to Meari widget actions and controlled inputs.
use super::super::QueuedHandler;
use crate::domain::widgets::{Action, Family};
use blitz_dom::{Document, EventHandler, NodeId};
use blitz_traits::events::{DomEvent, DomEventData, EventState};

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
        let Some(path) = paths.first().cloned() else {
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
