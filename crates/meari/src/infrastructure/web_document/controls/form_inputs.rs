//! Controlled `<select>`, `<textarea>`, and `<input type="number|range|color|text|checkbox">` adapters.
use super::super::{Inner, WebDocument, frame::Frame, listener::Listener};
use crate::{
    application::dom::DomNode,
    domain::input_event::{InputKind, InputPayload, InputStateBinding},
};
use std::{collections::BTreeSet, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, HtmlInputElement, HtmlTextAreaElement, Node};

#[wasm_bindgen]
extern "C" {
    type SelectElement;
    #[wasm_bindgen(method, getter, structural)]
    fn value(this: &SelectElement) -> String;
    #[wasm_bindgen(method, setter, structural)]
    fn set_value(this: &SelectElement, value: &str);
}

pub(in super::super) fn normalize_element_payload(
    element: &Element,
    binding: &InputStateBinding,
    expects_number: bool,
) -> Result<InputPayload, String> {
    match binding.kind {
        InputKind::Checked => {
            let input = element
                .dyn_ref::<HtmlInputElement>()
                .ok_or("checked input requires an <input> element")?;
            if input.type_() != "checkbox" {
                return Err("checked binding requires input type=\"checkbox\"".into());
            }
            Ok(InputPayload::Checked(input.checked()))
        }
        InputKind::Select => {
            if element.local_name() != "select" {
                return Err("select binding requires a <select> element".into());
            }
            let select: &SelectElement = element.unchecked_ref();
            Ok(InputPayload::Text(select.value()))
        }
        InputKind::Textarea => {
            let textarea = element
                .dyn_ref::<HtmlTextAreaElement>()
                .ok_or("textarea binding requires a <textarea> element")?;
            Ok(InputPayload::Text(textarea.value()))
        }
        InputKind::Color => {
            let input = element
                .dyn_ref::<HtmlInputElement>()
                .ok_or("color binding requires an <input> element")?;
            Ok(InputPayload::Text(input.value()))
        }
        InputKind::Number | InputKind::Range => {
            let input = element
                .dyn_ref::<HtmlInputElement>()
                .ok_or("numeric/range binding requires an <input> element")?;
            let raw = input.value();
            if expects_number {
                let parsed = raw
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .and_then(serde_json::Number::from_f64)
                    .ok_or("numeric input requires a finite number")?;
                Ok(InputPayload::Number(parsed))
            } else {
                Ok(InputPayload::Text(raw))
            }
        }
        InputKind::Text => {
            if let Some(input) = element.dyn_ref::<HtmlInputElement>() {
                Ok(InputPayload::Text(input.value()))
            } else if let Some(textarea) = element.dyn_ref::<HtmlTextAreaElement>() {
                Ok(InputPayload::Text(textarea.value()))
            } else if element.local_name() == "select" {
                let select: &SelectElement = element.unchecked_ref();
                Ok(InputPayload::Text(select.value()))
            } else {
                Err("text input binding requires <input>, <textarea>, or <select>".into())
            }
        }
    }
}

pub(in super::super) fn sync_controlled_controls(
    frame: &Frame,
    controlled_paths: &BTreeSet<String>,
) -> Result<(), String> {
    for path in controlled_paths {
        let mut plan = &frame.plan;
        for index in path.split('/').skip(1) {
            let index: usize = index.parse().map_err(|_| "invalid Web control path")?;
            plan = match plan {
                DomNode::Element { children, .. } => {
                    children.get(index).ok_or("Web control plan missing")?
                }
                _ => return Err("Web control path crosses text".into()),
            };
        }
        let DomNode::Element { attributes, .. } = plan else {
            return Err("Web controlled input is not an element".into());
        };
        let Some(node) = frame.nodes.get(path) else {
            continue;
        };
        if let Some(input) = node.dyn_ref::<HtmlInputElement>() {
            if input.type_() == "checkbox" {
                input.set_checked(attributes.contains_key("checked"));
            } else if let Some(value) = attributes.get("value") {
                input.set_value(value);
            }
        } else if let Some(textarea) = node.dyn_ref::<HtmlTextAreaElement>() {
            if let Some(value) = attributes.get("value") {
                textarea.set_value(value);
            }
        } else if let Some(element) = node.dyn_ref::<Element>()
            && element.local_name() == "select"
            && let Some(value) = attributes.get("value")
        {
            let select: &SelectElement = element.unchecked_ref();
            select.set_value(value);
        }
    }
    Ok(())
}

impl Inner {
    pub(in super::super) fn controlled_input_paths(&self) -> BTreeSet<String> {
        self.inputs
            .keys()
            .chain(self.blur_inputs.keys())
            .cloned()
            .collect()
    }

    pub(in super::super) fn dispatch_input_payload(
        &mut self,
        path: &str,
        payload: &InputPayload,
    ) -> Result<bool, String> {
        if self.closed || self.poisoned {
            return Err("Web document is closed or requires recovery".into());
        }
        if let Some(module_program) = &self.module_program {
            let mut staged = module_program.clone();
            let projection = staged
                .input(path, payload)
                .map_err(|err| err.diagnostic.message)?;
            let mut component = projection.component.clone();
            self.prepare_parity_component(&mut component)?;
            let plan = crate::application::dom::prepare(&component)?;
            if let Err((err, poisoned)) = self.frame.patch(plan, &self.shell) {
                self.poisoned = poisoned;
                return Err(err);
            }
            self.inputs = projection.input_bindings();
            self.module_program = Some(staged);
            sync_controlled_controls(&self.frame, &self.controlled_input_paths())?;
            self.run_effects_commit()?;
            self.last_error = None;
            return Ok(true);
        }

        let binding = self
            .inputs
            .get(path)
            .or_else(|| self.blur_inputs.get(path))
            .cloned()
            .ok_or("Web typed input handler missing")?;
        let mut staged = self.program.clone();
        let handler = staged.input_handler(binding)?;
        let projection = staged.dispatch_input(&handler, payload)?;
        self.apply_state_projection(staged, projection)?;
        Ok(true)
    }

    fn find_control_path(&self, target: &Node) -> Option<(String, Element)> {
        if !self.shell.contains(Some(target)) {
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
            {
                return Some((path.clone(), element));
            }
            current = element.parent_element();
        }
        None
    }
}

impl WebDocument {
    pub fn dispatch_input(&mut self, path: &str, payload: &InputPayload) -> Result<bool, String> {
        self.inner
            .borrow_mut()
            .dispatch_input_payload(path, payload)
    }

    pub(in super::super) fn install_controlled_input_dispatchers(&mut self) -> Result<(), String> {
        let shell = self.inner.borrow().shell.clone();
        let target: web_sys::EventTarget = shell.unchecked_into();
        for kind in ["input", "change", "focusout"] {
            let weak = Rc::downgrade(&self.inner);
            self.listeners
                .push(Listener::capture(target.clone(), kind, move |event| {
                    let Some(owner) = weak.upgrade() else { return };
                    let result = (|| -> Result<(), String> {
                        let mut inner = owner.borrow_mut();
                        if inner.closed || inner.poisoned || inner.callbacks.is_some() {
                            return Ok(());
                        }
                        if inner.overlay_blocks_event(&event) {
                            return Ok(());
                        }
                        let Some(target_node) =
                            event.target().and_then(|t| t.dyn_into::<Node>().ok())
                        else {
                            return Ok(());
                        };
                        let Some((path, element)) = inner.find_control_path(&target_node) else {
                            return Ok(());
                        };
                        if kind == "focusout" {
                            if let Some(binding) = inner.blur_inputs.get(&path).cloned() {
                                let expects_num = inner.program.input_expects_number(&binding);
                                let payload =
                                    normalize_element_payload(&element, &binding, expects_num)?;
                                inner.dispatch_input_payload(&path, &payload)?;
                                return Ok(());
                            }
                            if let Some(blur_event) = inner.blur_events.get(&path).cloned() {
                                let mut staged = inner.program.clone();
                                let projection = staged.dispatch(&blur_event)?;
                                inner.apply_state_projection(staged, projection)?;
                            }
                            return Ok(());
                        }
                        if let Some(binding) = inner.inputs.get(&path).cloned() {
                            let expects_num = inner.program.input_expects_number(&binding);
                            let payload =
                                normalize_element_payload(&element, &binding, expects_num)?;
                            inner.dispatch_input_payload(&path, &payload)?;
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
