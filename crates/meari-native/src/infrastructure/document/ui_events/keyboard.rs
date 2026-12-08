//! Keyboard event translation, IME preedit sanitization, and focused text-input helpers.
use blitz_dom::{BaseDocument, NodeId};
use blitz_traits::events::{BlitzImeEvent, BlitzKeyEvent, UiEvent};
use keyboard_types::{Code, Key, NamedKey};
use meari::domain::interaction_events::KeyEventData;

use super::pointer::convert_modifiers;

pub(super) fn build_key_event_data(event: &BlitzKeyEvent) -> KeyEventData {
    let key = match &event.key {
        Key::Character(text) => text.clone(),
        Key::Named(named) => named.to_string(),
    };
    KeyEventData {
        key,
        code: event.code.to_string(),
        modifiers: convert_modifiers(event.modifiers),
        repeat: event.is_auto_repeating,
    }
}

pub(super) fn focused_text_input_flags(doc: &BaseDocument) -> Option<(NodeId, bool, bool)> {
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

pub(super) fn has_action_modifier(key: &BlitzKeyEvent) -> bool {
    use meari_platform::PlatformHost as _;
    if meari_platform::current().os_family() == meari_platform::OsFamily::MacOs {
        key.modifiers.meta() && !key.modifiers.ctrl() && !key.modifiers.alt()
    } else {
        key.modifiers.ctrl() && !key.modifiers.alt() && !key.modifiers.meta()
    }
}

pub(super) fn shortcut_letter(key: &BlitzKeyEvent) -> Option<&'static str> {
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

pub(super) fn sanitize_preedit_cursor(
    text: &str,
    cursor: Option<(usize, usize)>,
) -> Option<(usize, usize)> {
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

pub(super) fn is_readonly_edit_key(key: &BlitzKeyEvent) -> bool {
    matches!(
        key.key,
        Key::Named(NamedKey::Backspace | NamedKey::Delete | NamedKey::Enter)
    ) || matches!(key.key, Key::Character(_))
}

pub(super) fn filter_ime_event(
    doc: &mut BaseDocument,
    ime_event: BlitzImeEvent,
) -> Option<UiEvent> {
    let (focus_id, _, readonly) = focused_text_input_flags(doc)?;
    if readonly {
        if matches!(ime_event, BlitzImeEvent::Disabled) {
            doc.with_text_input(focus_id, |mut driver| {
                if driver.editor.is_composing() {
                    driver.clear_compose();
                }
            });
        }
        return None;
    }
    Some(match ime_event {
        BlitzImeEvent::Commit(text) => {
            doc.with_text_input(focus_id, |mut driver| {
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
    })
}
