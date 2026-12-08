//! Typed IR carrier attributes that pass frozen domain validation and project cleanly at runtime.
mod class_condition;
mod item_click;

pub use class_condition::{ClassCondition, ConditionOperand, ConditionRoot, ConditionTest};
pub use item_click::{ItemClickSpec, ItemClickUpdate};

use crate::domain::{
    Value,
    interaction_events::{InteractiveEventBinding, InteractiveEventKind},
    member_value::MemberValue,
};

pub const REF_ATTRIBUTE: &str = "data-meari-ref";
pub const CLASS_CONDITION_ATTRIBUTE: &str = "data-meari-class-cond";
pub const ITEM_CLICK_ATTRIBUTE: &str = "data-meari-item-click";
pub const INPUT_BLUR_ATTRIBUTE: &str = "data-meari-input-blur";
pub const STATE_EVENT_PREFIX: &str = "data-meari-state-event-";
pub const INTERACTIVE_EVENT_PREFIX: &str = "data-meari-event-";
pub const STATE_CLICK_ATTRIBUTE: &str = "data-meari-state-event-click";
pub const STATE_BLUR_ATTRIBUTE: &str = "data-meari-state-event-blur";
pub const INTERACTIVE_BLUR_ATTRIBUTE: &str = "data-meari-event-blur";

pub fn interactive_event_kind(jsx_name: &str) -> Option<InteractiveEventKind> {
    Some(match jsx_name {
        "onPointerDown" => InteractiveEventKind::PointerDown,
        "onPointerUp" => InteractiveEventKind::PointerUp,
        "onPointerMove" => InteractiveEventKind::PointerMove,
        "onPointerEnter" => InteractiveEventKind::PointerEnter,
        "onPointerLeave" => InteractiveEventKind::PointerLeave,
        "onPointerCancel" => InteractiveEventKind::PointerCancel,
        "onWheel" => InteractiveEventKind::Wheel,
        "onKeyDown" => InteractiveEventKind::KeyDown,
        "onKeyUp" => InteractiveEventKind::KeyUp,
        _ => return None,
    })
}

pub fn interactive_event_jsx_name(kind: InteractiveEventKind) -> &'static str {
    match kind {
        InteractiveEventKind::PointerDown => "onPointerDown",
        InteractiveEventKind::PointerUp => "onPointerUp",
        InteractiveEventKind::PointerMove => "onPointerMove",
        InteractiveEventKind::PointerEnter => "onPointerEnter",
        InteractiveEventKind::PointerLeave => "onPointerLeave",
        InteractiveEventKind::PointerCancel => "onPointerCancel",
        InteractiveEventKind::Wheel => "onWheel",
        InteractiveEventKind::KeyDown => "onKeyDown",
        InteractiveEventKind::KeyUp => "onKeyUp",
        InteractiveEventKind::FileDrop => "onFileDrop",
    }
}

pub fn interactive_event_slug(kind: InteractiveEventKind) -> &'static str {
    match kind {
        InteractiveEventKind::PointerDown => "pointer-down",
        InteractiveEventKind::PointerUp => "pointer-up",
        InteractiveEventKind::PointerMove => "pointer-move",
        InteractiveEventKind::PointerEnter => "pointer-enter",
        InteractiveEventKind::PointerLeave => "pointer-leave",
        InteractiveEventKind::PointerCancel => "pointer-cancel",
        InteractiveEventKind::Wheel => "wheel",
        InteractiveEventKind::KeyDown => "key-down",
        InteractiveEventKind::KeyUp => "key-up",
        InteractiveEventKind::FileDrop => "file-drop",
    }
}

pub fn interactive_kind_from_slug(slug: &str) -> Option<InteractiveEventKind> {
    Some(match slug {
        "pointer-down" => InteractiveEventKind::PointerDown,
        "pointer-up" => InteractiveEventKind::PointerUp,
        "pointer-move" => InteractiveEventKind::PointerMove,
        "pointer-enter" => InteractiveEventKind::PointerEnter,
        "pointer-leave" => InteractiveEventKind::PointerLeave,
        "pointer-cancel" => InteractiveEventKind::PointerCancel,
        "wheel" => InteractiveEventKind::Wheel,
        "key-down" => InteractiveEventKind::KeyDown,
        "key-up" => InteractiveEventKind::KeyUp,
        "file-drop" => InteractiveEventKind::FileDrop,
        _ => return None,
    })
}

pub fn interactive_event_attribute(kind: InteractiveEventKind) -> String {
    format!("{INTERACTIVE_EVENT_PREFIX}{}", interactive_event_slug(kind))
}

pub fn state_event_attribute(kind: InteractiveEventKind) -> String {
    format!("{STATE_EVENT_PREFIX}{}", interactive_event_slug(kind))
}

pub fn decode_interactive_event(raw: &str) -> Result<InteractiveEventBinding, String> {
    let binding: InteractiveEventBinding =
        serde_json::from_str(raw).map_err(|error| error.to_string())?;
    binding.validate()?;
    Ok(binding)
}

pub(super) fn resolve_member_value(root: &Value, path: &[String]) -> Result<Value, String> {
    if path.is_empty() {
        return Ok(root.clone());
    }
    MemberValue {
        root: Box::new(root.clone()),
        path: path.to_vec(),
    }
    .bound()?
    .ok_or_else(|| "carrier record member was not bound".into())
}

pub fn merge_class_attribute(attributes: &mut Vec<crate::domain::Attribute>, extra: &str) {
    if extra.is_empty() {
        return;
    }
    if let Some(existing) = attributes.iter_mut().find(|attr| attr.name == "className") {
        if let Value::String(current) = &mut existing.value {
            if current.is_empty() {
                *current = extra.to_owned();
            } else {
                current.push(' ');
                current.push_str(extra);
            }
        }
    } else {
        attributes.push(crate::domain::Attribute {
            name: "className".into(),
            value: Value::String(extra.to_owned()),
        });
    }
}
