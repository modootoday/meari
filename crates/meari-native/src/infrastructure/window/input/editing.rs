//! Window keyboard/clipboard/IME translation and focus-coupled IME synchronization.
use super::super::{Application, access};
use blitz_dom::BaseDocument;
use blitz_traits::events::{BlitzImeEvent, BlitzKeyEvent, KeyState, UiEvent};
use keyboard_types::{Code, Key, Modifiers, NamedKey};
use winit::{
    dpi::{LogicalPosition, LogicalSize},
    event::{ElementState, Ime, KeyEvent, WindowEvent},
    keyboard::{Key as WinitKey, KeyCode, ModifiersState, NativeKey, NativeKeyCode, PhysicalKey},
    window::{ImeCapabilities, ImeEnableRequest, ImeRequest, ImeRequestData, WindowId},
};

#[derive(Default)]
pub(in super::super) struct WindowInputState {
    pub ime_composing: bool,
    pub ime_enabled: bool,
    pub last_cursor: Option<meari::domain::interaction_events::CursorKind>,
    pub file_drop: super::file_drop::FileDropState,
}

fn is_macos_host() -> bool {
    use meari_platform::PlatformHost as _;
    meari_platform::current().os_family() == meari_platform::OsFamily::MacOs
}

fn convert_modifiers(mods: ModifiersState) -> Modifiers {
    let mut out = Modifiers::empty();
    if mods.control_key() {
        out.insert(Modifiers::CONTROL);
    }
    if mods.alt_key() {
        out.insert(Modifiers::ALT);
    }
    if mods.shift_key() {
        out.insert(Modifiers::SHIFT);
    }
    if mods.meta_key() {
        out.insert(Modifiers::META);
    }
    out
}

fn convert_physical_key(physical: &PhysicalKey) -> Code {
    match physical {
        PhysicalKey::Code(code) => *code,
        PhysicalKey::Unidentified(_) => Code::Unidentified,
    }
}

fn convert_logical_key(logical: &WinitKey) -> Key {
    match logical {
        WinitKey::Named(named) => Key::Named(*named),
        WinitKey::Character(text) => Key::Character(text.to_string()),
        WinitKey::Unidentified(_) => Key::Named(NamedKey::Unidentified),
        WinitKey::Dead(_) => Key::Named(NamedKey::Dead),
    }
}

fn is_windows_ime_process_key(event: &KeyEvent) -> bool {
    const VK_PROCESSKEY: u16 = 0x00E5;
    matches!(
        &event.logical_key,
        WinitKey::Unidentified(NativeKey::Windows(VK_PROCESSKEY))
    ) || matches!(
        &event.physical_key,
        PhysicalKey::Unidentified(NativeKeyCode::Windows(VK_PROCESSKEY))
    )
}

fn normalize_shortcut_key(logical: &WinitKey, physical: &PhysicalKey) -> Option<Key> {
    if let WinitKey::Character(text) = logical {
        let lower = text.to_ascii_lowercase();
        if matches!(lower.as_str(), "a" | "c" | "v" | "x") {
            return Some(Key::Character(lower));
        }
    }
    match physical {
        PhysicalKey::Code(KeyCode::KeyA) => Some(Key::Character("a".into())),
        PhysicalKey::Code(KeyCode::KeyC) => Some(Key::Character("c".into())),
        PhysicalKey::Code(KeyCode::KeyV) => Some(Key::Character("v".into())),
        PhysicalKey::Code(KeyCode::KeyX) => Some(Key::Character("x".into())),
        _ => None,
    }
}

pub(super) fn resolve_key_parts(
    logical: &WinitKey,
    physical: &PhysicalKey,
    text: Option<&str>,
    mods: ModifiersState,
    is_composing: bool,
) -> Key {
    let has_action_mod = if is_macos_host() {
        mods.meta_key() && !mods.control_key() && !mods.alt_key()
    } else {
        mods.control_key() && !mods.alt_key() && !mods.meta_key()
    };

    if has_action_mod {
        normalize_shortcut_key(logical, physical).unwrap_or_else(|| convert_logical_key(logical))
    } else if !is_composing
        && !mods.control_key()
        && !mods.meta_key()
        && !matches!(logical, WinitKey::Named(_))
        && let Some(text) = text
        && !text.is_empty()
        && !text.chars().any(char::is_control)
        && (text.chars().count() > 1
            || matches!(logical, WinitKey::Dead(_) | WinitKey::Unidentified(_)))
    {
        Key::Character(text.to_string())
    } else {
        convert_logical_key(logical)
    }
}

pub(super) fn translate_winit_key_event(
    event: &KeyEvent,
    mods: ModifiersState,
    ime_composing: bool,
) -> BlitzKeyEvent {
    let modifiers = convert_modifiers(mods);
    let is_composing = ime_composing || is_windows_ime_process_key(event);
    let key = resolve_key_parts(
        &event.logical_key,
        &event.physical_key,
        event.text.as_deref(),
        mods,
        is_composing,
    );

    BlitzKeyEvent {
        key,
        code: convert_physical_key(&event.physical_key),
        modifiers,
        location: event.location,
        is_auto_repeating: event.repeat,
        is_composing,
        state: match event.state {
            ElementState::Pressed => KeyState::Pressed,
            ElementState::Released => KeyState::Released,
        },
        text: event.text.clone(),
    }
}

fn convert_winit_ime(event: Ime) -> BlitzImeEvent {
    match event {
        Ime::Enabled => BlitzImeEvent::Enabled,
        Ime::Disabled => BlitzImeEvent::Disabled,
        Ime::Preedit(text, cursor) => BlitzImeEvent::Preedit(text, cursor),
        Ime::Commit(text) => BlitzImeEvent::Commit(text),
        Ime::DeleteSurrounding {
            before_bytes,
            after_bytes,
        } => BlitzImeEvent::DeleteSurrounding {
            before_bytes,
            after_bytes,
        },
        _ => BlitzImeEvent::Disabled,
    }
}

fn focused_node_accepts_ime(doc: &BaseDocument) -> bool {
    let Some(focus_id) = doc.get_focussed_node_id() else {
        return false;
    };
    let Some(node) = doc.get_node(focus_id) else {
        return false;
    };
    let Some(element) = node.element_data() else {
        return false;
    };
    if element.text_input_data().is_none() {
        return false;
    }
    !element.has_attr(blitz_dom::local_name!("disabled"))
        && !element.has_attr(blitz_dom::local_name!("readonly"))
        && element.attr(blitz_dom::local_name!("aria-disabled")) != Some("true")
        && element.attr(blitz_dom::local_name!("aria-readonly")) != Some("true")
}

fn focused_ime_cursor_area(doc: &BaseDocument) -> Option<(f32, f32, f32, f32)> {
    let focus_id = doc.get_focussed_node_id()?;
    let node = doc.get_node(focus_id)?;
    let element = node.element_data()?;
    let input = element.text_input_data()?;
    let rect = doc.get_client_bounding_rect(focus_id)?;
    let mut x = rect.x as f32;
    let mut y = rect.y as f32;
    let mut w = (rect.width as f32).max(1.0);
    let mut h = (rect.height as f32).max(1.0);
    if let Some(layout) = input.editor.try_layout() {
        let scale = layout.scale().max(1.0);
        let area = input.editor.ime_cursor_area();
        let rel_x = (area.x0 as f32) / scale
            - if input.is_multiline {
                0.0
            } else {
                input.scroll_offset
            };
        let rel_y = (area.y0 as f32) / scale
            - if input.is_multiline {
                input.scroll_offset
            } else {
                0.0
            };
        x += rel_x.max(0.0);
        y += rel_y.max(0.0);
        w = (((area.x1 - area.x0) as f32) / scale).max(1.0);
        h = (((area.y1 - area.y0) as f32) / scale).max(1.0);
    }
    Some((x, y, w, h))
}

impl Application {
    pub(in super::super) fn sync_ime_for_window(&mut self, id: WindowId) {
        let Some(view) = self.inner.windows.get(&id) else {
            return;
        };
        let state = self.input_states.entry(id).or_default();
        let ime_info = access::with(view.doc.as_ref(), |document| {
            let doc = &document.renderer.document;
            (focused_node_accepts_ime(doc), focused_ime_cursor_area(doc))
        });
        let Ok((wants_ime, cursor_area)) = ime_info else {
            return;
        };
        if wants_ime {
            let data = if let Some((x, y, w, h)) = cursor_area {
                ImeRequestData::default().with_cursor_area(
                    LogicalPosition::new(x, y).into(),
                    LogicalSize::new(w, h).into(),
                )
            } else {
                ImeRequestData::default()
            };
            if !state.ime_enabled {
                if let Some(enable) = ImeEnableRequest::new(ImeCapabilities::new(), data) {
                    let _ = view.window.request_ime_update(ImeRequest::Enable(enable));
                    state.ime_enabled = true;
                }
            } else if cursor_area.is_some() {
                let _ = view.window.request_ime_update(ImeRequest::Update(data));
            }
        } else if state.ime_enabled {
            let _ = view.window.request_ime_update(ImeRequest::Disable);
            state.ime_enabled = false;
            state.ime_composing = false;
        }
    }

    /// Handles IME and keyboard window events directly so shortcuts, multi-char input, and
    /// composition state stay consistent without deferring to `meari-shell`'s lossy defaults.
    /// Never logs keystrokes, clipboard text, or composition strings.
    pub(in super::super) fn handle_text_or_ime_window_event(
        &mut self,
        id: WindowId,
        event: &WindowEvent,
    ) -> bool {
        match event {
            WindowEvent::Focused(false) => {
                if let Some(state) = self.input_states.get_mut(&id) {
                    state.ime_composing = false;
                }
                false
            }
            WindowEvent::Ime(ime_event) => {
                let state = self.input_states.entry(id).or_default();
                match ime_event {
                    Ime::Preedit(text, _) => state.ime_composing = !text.is_empty(),
                    Ime::Commit(_) | Ime::Disabled => state.ime_composing = false,
                    Ime::Enabled | Ime::DeleteSurrounding { .. } => {}
                    _ => state.ime_composing = false,
                }
                let Some(view) = self.inner.windows.get_mut(&id) else {
                    return true;
                };
                view.doc
                    .handle_ui_event(UiEvent::Ime(convert_winit_ime(ime_event.clone())));
                view.window.request_redraw();
                self.sync_ime_for_window(id);
                true
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let ime_composing = self
                    .input_states
                    .get(&id)
                    .is_some_and(|state| state.ime_composing);
                let Some(view) = self.inner.windows.get_mut(&id) else {
                    return true;
                };
                let mods = view.keyboard_modifiers.state();
                let blitz_key = translate_winit_key_event(event, mods, ime_composing);
                let ui_event = if event.state.is_pressed() {
                    UiEvent::KeyDown(blitz_key)
                } else {
                    UiEvent::KeyUp(blitz_key)
                };
                view.doc.handle_ui_event(ui_event);
                let default_prevented = access::with(view.doc.as_ref(), |document| {
                    document.last_key_default_prevented()
                })
                .unwrap_or(false);
                if !default_prevented
                    && event.state.is_pressed()
                    && let PhysicalKey::Code(key_code) = event.physical_key
                    && (mods.control_key() || mods.meta_key())
                    && !mods.alt_key()
                {
                    match key_code {
                        KeyCode::Equal => view.doc.inner_mut().viewport_mut().zoom_by(0.1),
                        KeyCode::Minus => view.doc.inner_mut().viewport_mut().zoom_by(-0.1),
                        KeyCode::Digit0 => view.doc.inner_mut().viewport_mut().set_zoom(1.0),
                        _ => {}
                    }
                }
                view.window.request_redraw();
                self.sync_ime_for_window(id);
                self.sync_cursor_for_window(id);
                true
            }
            _ => false,
        }
    }
}
