use super::*;
use crate::domain::Viewport;
use blitz_traits::events::{
    BlitzKeyEvent, BlitzPointerEvent, BlitzPointerId, BlitzWheelDelta, BlitzWheelEvent, KeyState,
    MouseEventButton, MouseEventButtons, PointerCoords, PointerDetails, UiEvent,
};
use keyboard_types::{Code, Key, Location, Modifiers};
use meari::domain::interaction_events::{
    CursorKind, EventModifiers, FileDropEvent, PointerButton, PointerButtons, PointerEventData,
    PointerEventKind, WheelDeltaMode, WheelEventData,
};
use meari_platform::{ClipboardPort, PlatformPortError};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    rc::Rc,
    sync::{Arc, Mutex},
};

fn build_doc(tsx: &str, css: &str) -> InteractiveDocument {
    let component = meari::parse(tsx, meari::application::Language::Tsx).unwrap();
    InteractiveDocument::new(
        component,
        css,
        Viewport {
            width: 400,
            height: 300,
            dark: false,
        },
    )
    .unwrap()
}

fn pointer_event(
    id: BlitzPointerId,
    x: f32,
    y: f32,
    button: MouseEventButton,
    buttons: MouseEventButtons,
    mods: Modifiers,
) -> BlitzPointerEvent {
    BlitzPointerEvent {
        id,
        is_primary: true,
        coords: PointerCoords {
            page_x: x,
            page_y: y,
            screen_x: x,
            screen_y: y,
            client_x: x,
            client_y: y,
        },
        button,
        buttons,
        mods,
        details: PointerDetails::default(),
        element: Default::default(),
        active_pointers: Default::default(),
    }
}

fn key_event(
    key: Key,
    code: Code,
    modifiers: Modifiers,
    state: KeyState,
    repeat: bool,
) -> BlitzKeyEvent {
    let text = match &key {
        Key::Character(text) => Some(text.as_str().into()),
        _ => None,
    };
    BlitzKeyEvent {
        key,
        code,
        modifiers,
        location: Location::Standard,
        is_auto_repeating: repeat,
        is_composing: false,
        state,
        text,
    }
}

#[test]
fn pointer_capture_routes_outside_moves_up_and_cancel_to_captured_target() {
    let tsx = r#"
export function Canvas() {
  return (
    <div id="root" className="root">
      <div id="box-a" className="box-a">A</div>
      <div id="box-b" className="box-b">B</div>
    </div>
  );
}
"#;
    let css = r#"
body { margin: 0; }
.root { position: relative; width: 400px; height: 300px; }
.box-a { position: absolute; left: 20px; top: 30px; width: 80px; height: 60px; }
.box-b { position: absolute; left: 200px; top: 30px; width: 80px; height: 60px; }
"#;
    let mut doc = build_doc(tsx, css);
    let box_a_node = doc.renderer.document.get_element_by_id("box-a").unwrap();

    type PointerLog = Vec<(Option<String>, EventScope, PointerEventData)>;
    let log: Rc<RefCell<PointerLog>> = Rc::new(RefCell::new(Vec::new()));
    let log_ref = Rc::clone(&log);
    doc.add_target_interactive_handler("box-a", move |event, ctx| {
        if let InteractiveEvent::Pointer(data) = event {
            log_ref.borrow_mut().push((
                ctx.target().and_then(|t| t.element_id.clone()),
                ctx.scope(),
                *data,
            ));
            if data.kind == PointerEventKind::Down {
                ctx.set_pointer_capture(data.pointer_id, box_a_node);
                ctx.set_cursor(CursorKind::Grabbing);
                ctx.prevent_default();
            }
        }
    });

    // PointerDown inside box-a (50, 50) -> local (30, 20)
    doc.handle_ui_event(UiEvent::PointerDown(pointer_event(
        BlitzPointerId::Mouse,
        50.0,
        50.0,
        MouseEventButton::Main,
        MouseEventButtons::Primary,
        Modifiers::SHIFT,
    )));
    assert_eq!(doc.pointer_capture_target(1), Some(box_a_node));
    assert_eq!(doc.cursor(), CursorKind::Grabbing);
    assert_eq!(doc.take_cursor_update(), Some(CursorKind::Grabbing));

    // PointerMove far outside box-a (over box-b at 240, 70) -> still routes to box-a!
    doc.handle_ui_event(UiEvent::PointerMove(pointer_event(
        BlitzPointerId::Mouse,
        240.0,
        70.0,
        MouseEventButton::Main,
        MouseEventButtons::Primary,
        Modifiers::empty(),
    )));

    // PointerUp outside box-a (350, 250) -> still routes to box-a, then implicitly releases capture.
    doc.handle_ui_event(UiEvent::PointerUp(pointer_event(
        BlitzPointerId::Mouse,
        350.0,
        250.0,
        MouseEventButton::Main,
        MouseEventButtons::None,
        Modifiers::empty(),
    )));
    assert_eq!(doc.pointer_capture_target(1), None);

    // Subsequent PointerMove over box-b must NOT route to box-a.
    doc.handle_ui_event(UiEvent::PointerMove(pointer_event(
        BlitzPointerId::Mouse,
        240.0,
        70.0,
        MouseEventButton::Main,
        MouseEventButtons::None,
        Modifiers::empty(),
    )));

    let recorded = log.borrow();
    assert_eq!(recorded.len(), 3);
    assert_eq!(recorded[0].0.as_deref(), Some("box-a"));
    assert_eq!(recorded[0].1, EventScope::Target);
    assert_eq!(recorded[0].2.kind, PointerEventKind::Down);
    assert_eq!(recorded[0].2.button, PointerButton::Primary);
    assert_eq!(
        recorded[0].2.buttons,
        PointerButtons::from_bits(PointerButtons::PRIMARY)
    );
    assert!(recorded[0].2.modifiers.shift);
    assert!((recorded[0].2.local_x - 30.0).abs() < 1.0);
    assert!((recorded[0].2.local_y - 20.0).abs() < 1.0);

    assert_eq!(recorded[1].0.as_deref(), Some("box-a"));
    assert_eq!(recorded[1].1, EventScope::Captured);
    assert_eq!(recorded[1].2.kind, PointerEventKind::Move);
    assert_eq!(recorded[1].2.button, PointerButton::None);
    assert!((recorded[1].2.local_x - 220.0).abs() < 1.0);
    assert!((recorded[1].2.local_y - 40.0).abs() < 1.0);

    assert_eq!(recorded[2].0.as_deref(), Some("box-a"));
    assert_eq!(recorded[2].1, EventScope::Captured);
    assert_eq!(recorded[2].2.kind, PointerEventKind::Up);
    assert!((recorded[2].2.local_x - 330.0).abs() < 1.0);
    assert!((recorded[2].2.local_y - 220.0).abs() < 1.0);
    drop(recorded);

    // Also verify PointerCancel routes to captured target and releases capture.
    doc.set_pointer_capture(1, box_a_node).unwrap();
    doc.handle_ui_event(UiEvent::PointerCancel(pointer_event(
        BlitzPointerId::Mouse,
        310.0,
        10.0,
        MouseEventButton::Main,
        MouseEventButtons::None,
        Modifiers::empty(),
    )));
    assert_eq!(doc.pointer_capture_target(1), None);
    let recorded = log.borrow();
    assert_eq!(recorded.len(), 4);
    assert_eq!(recorded[3].1, EventScope::Captured);
    assert_eq!(recorded[3].2.kind, PointerEventKind::Cancel);
}

#[test]
fn modifier_aware_wheel_prevent_default_blocks_scroll_container() {
    let tsx = r#"
export function ScrollableCanvas() {
  return (
    <div id="scroller" className="scroller">
      <div id="content" className="content">Tall content</div>
    </div>
  );
}
"#;
    let css = r#"
.scroller { width: 300px; height: 120px; overflow-y: scroll; }
.content { width: 280px; height: 800px; }
"#;
    let mut doc = build_doc(tsx, css);
    let scroller_id = doc.renderer.document.get_element_by_id("scroller").unwrap();

    let wheel_events: Rc<RefCell<Vec<WheelEventData>>> = Rc::new(RefCell::new(Vec::new()));
    let wheel_ref = Rc::clone(&wheel_events);
    doc.add_interactive_handler(move |event, ctx| {
        if let InteractiveEvent::Wheel(data) = event {
            wheel_ref.borrow_mut().push(*data);
            if data.modifiers.ctrl || data.modifiers.meta {
                ctx.prevent_default();
            }
        }
    });

    // Move pointer over the scroll container so hover_node_id targets it.
    doc.handle_ui_event(UiEvent::PointerMove(pointer_event(
        BlitzPointerId::Mouse,
        50.0,
        50.0,
        MouseEventButton::Main,
        MouseEventButtons::None,
        Modifiers::empty(),
    )));

    // Ctrl+Wheel should be prevented from scrolling the container.
    doc.handle_ui_event(UiEvent::Wheel(BlitzWheelEvent {
        delta: BlitzWheelDelta::Pixels(0.0, -80.0),
        coords: PointerCoords {
            page_x: 50.0,
            page_y: 50.0,
            screen_x: 50.0,
            screen_y: 50.0,
            client_x: 50.0,
            client_y: 50.0,
        },
        buttons: MouseEventButtons::None,
        mods: Modifiers::CONTROL,
        element: Default::default(),
    }));
    let scroll_after_ctrl = doc
        .renderer
        .document
        .get_node(scroller_id)
        .unwrap()
        .scroll_offset()
        .y;
    assert_eq!(scroll_after_ctrl, 0.0);

    // Unmodified wheel is NOT prevented, so the scroll container scrolls normally.
    doc.handle_ui_event(UiEvent::Wheel(BlitzWheelEvent {
        delta: BlitzWheelDelta::Pixels(0.0, -80.0),
        coords: PointerCoords {
            page_x: 50.0,
            page_y: 50.0,
            screen_x: 50.0,
            screen_y: 50.0,
            client_x: 50.0,
            client_y: 50.0,
        },
        buttons: MouseEventButtons::None,
        mods: Modifiers::empty(),
        element: Default::default(),
    }));
    let scroll_after_plain = doc
        .renderer
        .document
        .get_node(scroller_id)
        .unwrap()
        .scroll_offset()
        .y;
    assert!(
        scroll_after_plain > 0.0,
        "expected unmodified wheel to scroll container, got {scroll_after_plain}"
    );

    let events = wheel_events.borrow();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].delta_mode, WheelDeltaMode::Pixel);
    assert_eq!(events[0].delta_y, -80.0);
    assert!(events[0].modifiers.ctrl);
    assert!(!events[1].modifiers.ctrl);
}

#[test]
fn global_and_focused_keyboard_prevent_default_stops_text_and_widget_handling() {
    let tsx = r#"
export function KeyboardScene() {
  return (
    <div id="root">
      <input id="field" type="text" value="abc" />
      <button id="btn">Run</button>
    </div>
  );
}
"#;
    let mut doc = build_doc(tsx, "");
    type KeyLog = Vec<(String, String, bool, EventModifiers, bool)>;
    let global_log: Rc<RefCell<KeyLog>> = Rc::new(RefCell::new(Vec::new()));
    let global_ref = Rc::clone(&global_log);
    doc.add_global_key_handler(move |data, is_down, ctx| {
        global_ref.borrow_mut().push((
            data.key.clone(),
            data.code.clone(),
            is_down,
            data.modifiers,
            data.repeat,
        ));
        if data.key == "k" && data.modifiers.ctrl {
            ctx.prevent_default();
        }
        if data.key == "z" {
            ctx.prevent_default();
        }
    });

    // Global key without focus
    doc.handle_ui_event(UiEvent::KeyDown(key_event(
        Key::Character("k".into()),
        Code::KeyK,
        Modifiers::CONTROL,
        KeyState::Pressed,
        false,
    )));
    assert!(doc.last_key_default_prevented());

    // Focus the text input and verify prevented key 'z' does NOT modify text,
    // whereas unprevented key 'x' DOES insert into the input.
    let field_path = doc
        .elements()
        .iter()
        .find(|e| e.id == "field")
        .unwrap()
        .path
        .clone();
    doc.focus_path(&field_path).unwrap();

    doc.handle_ui_event(UiEvent::KeyDown(key_event(
        Key::Character("z".into()),
        Code::KeyZ,
        Modifiers::empty(),
        KeyState::Pressed,
        true,
    )));
    assert!(doc.last_key_default_prevented());
    let field_node = doc.renderer.document.get_element_by_id("field").unwrap();
    let text_after_prevented = doc
        .renderer
        .document
        .get_node(field_node)
        .unwrap()
        .element_data()
        .unwrap()
        .text_input_data()
        .unwrap()
        .editor
        .raw_text()
        .to_string();
    assert_eq!(text_after_prevented, "abc");

    doc.handle_ui_event(UiEvent::KeyDown(key_event(
        Key::Character("x".into()),
        Code::KeyX,
        Modifiers::empty(),
        KeyState::Pressed,
        false,
    )));
    assert!(!doc.last_key_default_prevented());
    let text_after_allowed = doc
        .renderer
        .document
        .get_node(field_node)
        .unwrap()
        .element_data()
        .unwrap()
        .text_input_data()
        .unwrap()
        .editor
        .raw_text()
        .to_string();
    assert!(
        text_after_allowed.contains('x'),
        "expected unprevented key to edit text input, got {text_after_allowed:?}"
    );

    // KeyUp delivered cleanly too
    doc.handle_ui_event(UiEvent::KeyUp(key_event(
        Key::Character("x".into()),
        Code::KeyX,
        Modifiers::empty(),
        KeyState::Released,
        false,
    )));

    let recorded = global_log.borrow();
    assert_eq!(recorded.len(), 4);
    assert_eq!(recorded[0].0, "k");
    assert_eq!(recorded[0].1, "KeyK");
    assert!(recorded[0].2);
    assert!(recorded[0].3.ctrl);
    assert!(recorded[1].4); // repeat = true
    assert!(!recorded[3].2); // KeyUp
}

#[test]
fn file_drop_events_and_mock_clipboard_port_roundtrip() {
    #[derive(Default)]
    struct MockClipboard {
        text: Arc<Mutex<String>>,
        mimes: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    }
    impl ClipboardPort for MockClipboard {
        fn read_text(&self) -> Result<String, PlatformPortError> {
            Ok(self.text.lock().unwrap().clone())
        }
        fn write_text(&self, text: &str) -> Result<(), PlatformPortError> {
            *self.text.lock().unwrap() = text.to_owned();
            Ok(())
        }
        fn read_mime(&self, mime: &str) -> Result<Vec<u8>, PlatformPortError> {
            self.mimes
                .lock()
                .unwrap()
                .get(mime)
                .cloned()
                .ok_or_else(|| PlatformPortError::Unavailable(mime.to_owned()))
        }
        fn write_mime(&self, mime: &str, bytes: &[u8]) -> Result<(), PlatformPortError> {
            self.mimes
                .lock()
                .unwrap()
                .insert(mime.to_owned(), bytes.to_vec());
            Ok(())
        }
        fn available_mimes(&self) -> Result<Vec<String>, PlatformPortError> {
            Ok(self.mimes.lock().unwrap().keys().cloned().collect())
        }
    }

    let tsx = r#"
export function DropAndPaste() {
  return (
    <div id="root">
      <input id="field" type="text" value="" />
    </div>
  );
}
"#;
    let mut doc = build_doc(tsx, "");
    let drops: Rc<RefCell<Vec<FileDropEvent>>> = Rc::new(RefCell::new(Vec::new()));
    let drops_ref = Rc::clone(&drops);
    doc.add_interactive_handler(move |event, _ctx| {
        if let InteractiveEvent::FileDrop(drop_event) = event {
            drops_ref.borrow_mut().push(drop_event.clone());
        }
    });

    doc.handle_file_drop_event(FileDropEvent::Hovered {
        paths: vec!["/workspace/sample.svg".into()],
    });
    doc.handle_file_drop_event(FileDropEvent::Dropped {
        paths: vec!["/workspace/sample.svg".into()],
    });
    doc.handle_file_drop_event(FileDropEvent::Cancelled);

    assert_eq!(drops.borrow().len(), 3);
    let drained = doc.take_file_drop_events();
    assert_eq!(drained, *drops.borrow());
    assert!(doc.take_file_drop_events().is_empty());

    let shared_text = Arc::new(Mutex::new("pasted\r\nline".to_owned()));
    let shared_mimes = Arc::new(Mutex::new(BTreeMap::new()));
    let clipboard = MockClipboard {
        text: Arc::clone(&shared_text),
        mimes: Arc::clone(&shared_mimes),
    };
    clipboard
        .write_mime("application/x-meari-nodes", b"{\"nodes\":[]}")
        .unwrap();
    assert_eq!(
        clipboard.read_mime("application/x-meari-nodes").unwrap(),
        b"{\"nodes\":[]}"
    );
    assert_eq!(
        clipboard.available_mimes().unwrap(),
        vec!["application/x-meari-nodes".to_owned()]
    );
    doc.set_clipboard_port(Box::new(clipboard));

    let field_path = doc
        .elements()
        .iter()
        .find(|e| e.id == "field")
        .unwrap()
        .path
        .clone();
    doc.focus_path(&field_path).unwrap();

    use meari_platform::PlatformHost as _;
    let paste_mods = if meari_platform::current().os_family() == meari_platform::OsFamily::MacOs {
        Modifiers::META
    } else {
        Modifiers::CONTROL
    };
    doc.handle_ui_event(UiEvent::KeyDown(key_event(
        Key::Character("v".into()),
        Code::KeyV,
        paste_mods,
        KeyState::Pressed,
        false,
    )));
    assert_eq!(
        doc.input_values.get(&field_path).map(String::as_str),
        Some("pastedline")
    );
}
