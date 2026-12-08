//! Emission helpers for `useRef`, `useContext`, `useReducer`, and carrier attributes.
use super::values::{state_literal, value};
use crate::application::Language;
use crate::application::carriers::{
    CLASS_CONDITION_ATTRIBUTE, ClassCondition, INPUT_BLUR_ATTRIBUTE, INTERACTIVE_BLUR_ATTRIBUTE,
    INTERACTIVE_EVENT_PREFIX, REF_ATTRIBUTE, STATE_BLUR_ATTRIBUTE, STATE_CLICK_ATTRIBUTE,
    STATE_EVENT_PREFIX, decode_interactive_event, interactive_event_jsx_name,
    interactive_kind_from_slug,
};
use crate::domain::{
    Attribute, Component, Prop, Value, hooks::HookSlot, input_event::InputStateBinding,
    state_program::StateEvent,
};
use std::collections::BTreeSet;
use std::fmt::Write;

pub(super) fn effective_hooks(component: &Component) -> Vec<HookSlot> {
    if !component.hook_order.is_empty() {
        return component.hook_order.clone();
    }
    crate::domain::hooks::ids(&component.root)
        .into_iter()
        .map(HookSlot::Id)
        .chain(
            component
                .states
                .iter()
                .map(|state| HookSlot::State(state.name.clone())),
        )
        .chain(
            component
                .refs
                .iter()
                .map(|binding| HookSlot::Ref(binding.name.clone())),
        )
        .chain(
            component
                .contexts
                .iter()
                .map(|consumer| HookSlot::Context(consumer.binding.clone())),
        )
        .collect()
}

pub(super) fn emit_tsx_hook_imports(component: &Component, code: &mut String) {
    if !component.refs.is_empty() {
        code.push_str("import { useRef } from \"react\";\n");
    }
    if !component.contexts.is_empty() {
        code.push_str("import { createContext, useContext } from \"react\";\n");
        let mut declared = BTreeSet::new();
        for consumer in &component.contexts {
            if declared.insert(&consumer.context) {
                writeln!(code, "const {} = createContext(\"\");", consumer.context).unwrap();
            }
        }
    }
}

pub(super) fn emit_rust_hook(component: &Component, hook: &HookSlot, code: &mut String) -> bool {
    match hook {
        HookSlot::Ref(name) => {
            if let Some(binding) = component.refs.iter().find(|r| &r.name == name) {
                writeln!(
                    code,
                    "    let _ = (\"meari_ref\", {:?});",
                    serde_json::to_string(binding).unwrap()
                )
                .unwrap();
            }
            true
        }
        HookSlot::Context(name) => {
            if let Some(consumer) = component.contexts.iter().find(|c| &c.binding == name) {
                writeln!(
                    code,
                    "    let _ = (\"meari_context\", {:?});",
                    serde_json::to_string(consumer).unwrap()
                )
                .unwrap();
            }
            true
        }
        _ => false,
    }
}

pub(super) fn emit_rust_reducers(component: &Component, code: &mut String) {
    for reducer in &component.reducers {
        writeln!(
            code,
            "    let _ = (\"meari_reducer\", {:?});",
            serde_json::to_string(reducer).unwrap()
        )
        .unwrap();
    }
}

pub(super) fn emit_tsx_hook(component: &Component, hook: &HookSlot, code: &mut String) -> bool {
    match hook {
        HookSlot::Ref(name) => {
            if let Some(binding) = component.refs.iter().find(|r| &r.name == name) {
                let init = binding
                    .initial
                    .as_ref()
                    .map(state_literal)
                    .unwrap_or_else(|| "null".into());
                writeln!(code, "  const {} = useRef({init});", binding.name).unwrap();
            }
            true
        }
        HookSlot::Context(name) => {
            if let Some(consumer) = component.contexts.iter().find(|c| &c.binding == name) {
                writeln!(
                    code,
                    "  const {} = useContext({});",
                    consumer.binding, consumer.context
                )
                .unwrap();
            }
            true
        }
        _ => false,
    }
}

/// Emits carrier attributes back as idiomatic TSX attributes when targeting `Language::Tsx`.
pub(super) fn emit_tsx_carrier_attribute(
    attribute: &Attribute,
    props: &[Prop],
    code: &mut String,
) -> bool {
    let Value::String(raw) = &attribute.value else {
        return false;
    };
    if attribute.name == REF_ATTRIBUTE {
        write!(code, " ref={{{raw}}}").unwrap();
        return true;
    }
    if attribute.name == CLASS_CONDITION_ATTRIBUTE
        && let Ok(cond) = ClassCondition::decode(raw)
    {
        write!(code, " className={{{}}}", cond.emit_tsx()).unwrap();
        return true;
    }
    if attribute.name == STATE_CLICK_ATTRIBUTE
        && let Ok(event) = serde_json::from_str::<StateEvent>(raw)
    {
        let emitted = value(&Value::Event(event), Language::Tsx, props);
        write!(code, " onClick={{{emitted}}}").unwrap();
        return true;
    }
    if attribute.name == STATE_BLUR_ATTRIBUTE
        && let Ok(event) = serde_json::from_str::<StateEvent>(raw)
    {
        let emitted = value(&Value::Event(event), Language::Tsx, props);
        write!(code, " onBlur={{{emitted}}}").unwrap();
        return true;
    }
    if attribute.name == INPUT_BLUR_ATTRIBUTE
        && let Ok(binding) = serde_json::from_str::<InputStateBinding>(raw)
    {
        let emitted = value(&Value::Input(binding), Language::Tsx, props);
        write!(code, " onBlur={{{emitted}}}").unwrap();
        return true;
    }
    if attribute.name == INTERACTIVE_BLUR_ATTRIBUTE
        && let Ok(binding) = decode_interactive_event(raw)
    {
        write!(code, " onBlur={{props.{}}}", binding.target).unwrap();
        return true;
    }
    if let Some(slug) = attribute.name.strip_prefix(STATE_EVENT_PREFIX)
        && let Some(kind) = interactive_kind_from_slug(slug)
        && let Ok(event) = serde_json::from_str::<StateEvent>(raw)
    {
        let jsx = interactive_event_jsx_name(kind);
        let emitted = value(&Value::Event(event), Language::Tsx, props);
        write!(code, " {jsx}={{{emitted}}}").unwrap();
        return true;
    }
    if let Some(slug) = attribute.name.strip_prefix(INTERACTIVE_EVENT_PREFIX)
        && let Some(kind) = interactive_kind_from_slug(slug)
        && let Ok(binding) = decode_interactive_event(raw)
    {
        let jsx = interactive_event_jsx_name(kind);
        if binding.capture_pointer || binding.prevent_default || binding.stop_propagation {
            let mut stmts = Vec::new();
            if binding.prevent_default {
                stmts.push("event.preventDefault();".to_owned());
            }
            if binding.stop_propagation {
                stmts.push("event.stopPropagation();".to_owned());
            }
            if binding.capture_pointer {
                stmts.push("event.currentTarget.setPointerCapture(event.pointerId);".to_owned());
            }
            stmts.push(format!("props.{}(event);", binding.target));
            write!(code, " {jsx}={{event => {{ {} }}}}", stmts.join(" ")).unwrap();
        } else {
            write!(code, " {jsx}={{props.{}}}", binding.target).unwrap();
        }
        return true;
    }
    false
}
