use blitz_dom::Document;
use blitz_traits::events::{BlitzImeEvent, BlitzKeyEvent, KeyState, UiEvent};
use keyboard_types::{Code, Key, Location, Modifiers, NamedKey};
use meari::application::Language;
use meari_native::{
    domain::{Viewport, widgets::Action},
    infrastructure::{accessibility, document::InteractiveDocument},
};

fn document() -> InteractiveDocument {
    let source = "type Props = {}; export function Demo(props: Props) {return <div><Tabs defaultValue=\"one\"><TabsList><TabsTrigger id=\"one\" value=\"one\">One</TabsTrigger><TabsTrigger id=\"disabled\" value=\"two\" disabled={true}>Disabled</TabsTrigger><TabsTrigger id=\"three\" value=\"three\">Three</TabsTrigger></TabsList><TabsContent value=\"one\">First</TabsContent><TabsContent value=\"three\">Third</TabsContent></Tabs><Label htmlFor=\"name\">Your name</Label><Input id=\"name\" defaultValue=\"Initial\"/><Input id=\"readonly\" readOnly={true}/></div>;}";
    let component = meari::parse(source, Language::Tsx).unwrap();
    InteractiveDocument::new(
        component,
        "[hidden]{display:none!important}",
        Viewport {
            width: 600,
            height: 400,
            dark: false,
        },
    )
    .unwrap()
}

#[derive(Default)]
struct MemoryClipboard {
    text: std::sync::Mutex<String>,
}

impl blitz_traits::shell::ShellProvider for MemoryClipboard {
    fn get_clipboard_text(&self) -> Result<String, blitz_traits::shell::ClipboardError> {
        Ok(self.text.lock().unwrap().clone())
    }

    fn set_clipboard_text(&self, text: String) -> Result<(), blitz_traits::shell::ClipboardError> {
        *self.text.lock().unwrap() = text;
        Ok(())
    }
}

fn press_key(key: Key, code: Code, modifiers: Modifiers, is_composing: bool) -> UiEvent {
    UiEvent::KeyDown(BlitzKeyEvent {
        key,
        code,
        modifiers,
        location: Location::Standard,
        is_auto_repeating: false,
        is_composing,
        state: KeyState::Pressed,
        text: None,
    })
}

fn action_mod() -> Modifiers {
    use meari_platform::PlatformHost as _;
    if meari_platform::current().os_family() == meari_platform::OsFamily::MacOs {
        Modifiers::META
    } else {
        Modifiers::CONTROL
    }
}

#[test]
fn accesskit_tree_uses_window_title_exposes_bounds_roles_live_status_and_live_values() {
    let component = meari::parse(
        r#"type Props = {};
export function Demo(props: Props) {
  return <main>
    <Tabs defaultValue="one">
      <TabsList>
        <TabsTrigger id="t1" value="one">Overview</TabsTrigger>
        <TabsTrigger id="t2" value="two">Details</TabsTrigger>
      </TabsList>
      <TabsContent value="one">Pane 1</TabsContent>
    </Tabs>
    <Button id="btn">Refresh</Button>
    <Label htmlFor="inp">Address</Label>
    <Input id="inp"/>
    <div id="stat" role="status">Ready</div>
  </main>;
}"#,
        Language::Tsx,
    )
    .unwrap();
    let doc = InteractiveDocument::new(
        component,
        "main,div,button,input{display:block;width:120px;height:32px}",
        Viewport {
            width: 600,
            height: 400,
            dark: false,
        },
    )
    .unwrap();

    let default_tree = accessibility::tree(&doc);
    let default_root = &default_tree
        .nodes
        .iter()
        .find(|(id, _)| id.0 == u64::MAX)
        .unwrap()
        .1;
    assert_eq!(default_root.label(), Some("Meari Native"));

    let custom_tree = accessibility::tree_with_title(&doc, Some("Custom Meari Shell"));
    let custom_root = &custom_tree
        .nodes
        .iter()
        .find(|(id, _)| id.0 == u64::MAX)
        .unwrap()
        .1;
    assert_eq!(custom_root.label(), Some("Custom Meari Shell"));
    let root_bounds = custom_root.bounds().expect("root bounds");
    assert_eq!(
        (
            root_bounds.x0,
            root_bounds.y0,
            root_bounds.width(),
            root_bounds.height()
        ),
        (0.0, 0.0, 600.0, 400.0)
    );

    let find = |dom_id: &str| {
        let id = doc.renderer.document.get_element_by_id(dom_id).unwrap();
        custom_tree
            .nodes
            .iter()
            .find(|(node_id, _)| node_id.0 == id.as_u64())
            .unwrap()
            .1
            .clone()
    };

    let t1 = find("t1");
    assert_eq!(t1.role(), accesskit::Role::Tab);
    assert!(
        t1.bounds()
            .is_some_and(|b| b.width() > 0.0 && b.height() > 0.0)
    );

    let btn = find("btn");
    assert_eq!(btn.role(), accesskit::Role::Button);
    assert!(
        btn.bounds()
            .is_some_and(|b| b.width() > 0.0 && b.height() > 0.0)
    );

    let inp = find("inp");
    assert_eq!(inp.role(), accesskit::Role::TextInput);
    assert_eq!(inp.value(), Some(""));
    assert!(
        inp.bounds()
            .is_some_and(|b| b.width() > 0.0 && b.height() > 0.0)
    );

    let stat = find("stat");
    assert_eq!(stat.role(), accesskit::Role::Status);
    assert_eq!(stat.live(), Some(accesskit::Live::Polite));
    assert_eq!(stat.label(), Some("Ready"));
    assert!(
        stat.bounds()
            .is_some_and(|b| b.width() > 0.0 && b.height() > 0.0)
    );
}

#[test]
fn text_input_clipboard_editing_shortcuts_and_focus_survive_patch() {
    let component = meari::parse(
        r#"import {useState} from "react";
type Props = {};
export function Demo(props: Props) {
  const [count, setCount] = useState(0);
  return <main>
    <Button id="bump" onClick={() => setCount(c => c + 1)}>Count {count}</Button>
    <Input id="name" defaultValue="hello"/>
    <Input id="ro" readOnly={true} defaultValue="locked"/>
    <textarea id="notes"/>
  </main>;
}"#,
        Language::Tsx,
    )
    .unwrap();
    let mut doc = InteractiveDocument::new(
        component,
        "main,button,input,textarea{display:block;width:160px;height:32px}",
        Viewport {
            width: 600,
            height: 400,
            dark: false,
        },
    )
    .unwrap();
    let clipboard = std::sync::Arc::new(MemoryClipboard::default());
    doc.renderer.document.shell_provider = clipboard.clone();

    let name_id = doc.renderer.document.get_element_by_id("name").unwrap();
    let name_path = doc
        .elements()
        .iter()
        .find(|e| e.id == "name")
        .unwrap()
        .path
        .clone();
    doc.focus_path(&name_path).unwrap();

    // Ctrl+A -> Ctrl+C copies without mutating or failing
    doc.handle_ui_event(press_key(
        Key::Character("a".into()),
        Code::KeyA,
        action_mod(),
        false,
    ));
    doc.handle_ui_event(press_key(
        Key::Character("c".into()),
        Code::KeyC,
        action_mod(),
        false,
    ));
    assert_eq!(clipboard.text.lock().unwrap().as_str(), "hello");
    assert!(doc.last_error.is_none(), "{:?}", doc.last_error);

    // Multi-char entry + Backspace + Delete + cursor/selection + Enter
    doc.handle_ui_event(press_key(
        Key::Named(NamedKey::End),
        Code::End,
        Modifiers::empty(),
        false,
    ));
    doc.handle_ui_event(press_key(
        Key::Character(" world!".into()),
        Code::Space,
        Modifiers::empty(),
        false,
    ));
    doc.handle_ui_event(press_key(
        Key::Named(NamedKey::Backspace),
        Code::Backspace,
        Modifiers::empty(),
        false,
    ));
    doc.handle_ui_event(press_key(
        Key::Named(NamedKey::Home),
        Code::Home,
        Modifiers::empty(),
        false,
    ));
    doc.handle_ui_event(press_key(
        Key::Named(NamedKey::Delete),
        Code::Delete,
        Modifiers::empty(),
        false,
    ));
    doc.handle_ui_event(press_key(
        Key::Named(NamedKey::Enter),
        Code::Enter,
        Modifiers::empty(),
        false,
    ));
    assert_eq!(doc.renderer.document.get_focussed_node_id(), Some(name_id));
    assert_eq!(doc.input_values[&name_path], "ello world");

    // Ctrl+A -> Ctrl+X cuts text; Ctrl+V into single-line strips CR/LF
    doc.handle_ui_event(press_key(
        Key::Character("a".into()),
        Code::KeyA,
        action_mod(),
        false,
    ));
    doc.handle_ui_event(press_key(
        Key::Character("x".into()),
        Code::KeyX,
        action_mod(),
        false,
    ));
    assert_eq!(clipboard.text.lock().unwrap().as_str(), "ello world");
    assert_eq!(doc.input_values[&name_path], "");

    *clipboard.text.lock().unwrap() = "one\r\ntwo".into();
    doc.handle_ui_event(press_key(
        Key::Character("v".into()),
        Code::KeyV,
        action_mod(),
        false,
    ));
    assert_eq!(doc.input_values[&name_path], "onetwo");

    // Unrelated stateful patch preserves live focus & input value
    let bump_path = doc
        .elements()
        .iter()
        .find(|e| e.id == "bump")
        .unwrap()
        .path
        .clone();
    doc.dispatch(Action::Activate { path: bump_path }).unwrap();
    assert_eq!(doc.renderer.document.get_focussed_node_id(), Some(name_id));
    assert_eq!(doc.input_values[&name_path], "onetwo");

    // Multiline textarea preserves newlines from paste and Enter
    let notes_id = doc.renderer.document.get_element_by_id("notes").unwrap();
    doc.renderer.document.set_focus_to(notes_id);
    doc.handle_ui_event(press_key(
        Key::Character("v".into()),
        Code::KeyV,
        action_mod(),
        false,
    ));
    doc.handle_ui_event(press_key(
        Key::Named(NamedKey::Enter),
        Code::Enter,
        Modifiers::empty(),
        false,
    ));
    doc.handle_ui_event(press_key(
        Key::Character("three".into()),
        Code::KeyT,
        Modifiers::empty(),
        false,
    ));
    let notes_path = doc
        .elements()
        .iter()
        .find(|e| e.id == "notes")
        .unwrap()
        .path
        .clone();
    assert_eq!(doc.input_values[&notes_path], "one\ntwo\nthree");

    // Readonly input allows Ctrl+A / Ctrl+C and blocks mutations
    let ro_path = doc
        .elements()
        .iter()
        .find(|e| e.id == "ro")
        .unwrap()
        .path
        .clone();
    doc.focus_path(&ro_path).unwrap();
    doc.handle_ui_event(press_key(
        Key::Character("a".into()),
        Code::KeyA,
        action_mod(),
        false,
    ));
    doc.handle_ui_event(press_key(
        Key::Character("c".into()),
        Code::KeyC,
        action_mod(),
        false,
    ));
    assert_eq!(clipboard.text.lock().unwrap().as_str(), "locked");
    assert!(doc.last_error.is_none(), "{:?}", doc.last_error);
    doc.handle_ui_event(press_key(
        Key::Character("x".into()),
        Code::KeyX,
        action_mod(),
        false,
    ));
    doc.handle_ui_event(press_key(
        Key::Character("v".into()),
        Code::KeyV,
        action_mod(),
        false,
    ));
    doc.handle_ui_event(press_key(
        Key::Named(NamedKey::Backspace),
        Code::Backspace,
        Modifiers::empty(),
        false,
    ));
    let ro_id = doc.renderer.document.get_element_by_id("ro").unwrap();
    let tree = accessibility::tree(&doc);
    let ro_node = &tree
        .nodes
        .iter()
        .find(|(id, _)| id.0 == ro_id.as_u64())
        .unwrap()
        .1;
    assert_eq!(ro_node.value(), Some("locked"));
}

#[test]
fn text_input_handles_korean_ime_preedit_commit_cancel_and_composing_guards() {
    let mut doc = document();
    let name_id = doc.renderer.document.get_element_by_id("name").unwrap();
    let name_path = doc
        .elements()
        .iter()
        .find(|e| e.id == "name")
        .unwrap()
        .path
        .clone();
    doc.focus_path(&name_path).unwrap();

    // Clear existing value via Ctrl+A + Backspace
    doc.handle_ui_event(press_key(
        Key::Character("a".into()),
        Code::KeyA,
        action_mod(),
        false,
    ));
    doc.handle_ui_event(press_key(
        Key::Named(NamedKey::Backspace),
        Code::Backspace,
        Modifiers::empty(),
        false,
    ));

    // Preedit sequence ㅎ -> 하 -> 한 while composing guards KeyDown
    doc.handle_ui_event(UiEvent::Ime(BlitzImeEvent::Preedit(
        "ㅎ".into(),
        Some((0, 3)),
    )));
    doc.handle_ui_event(UiEvent::Ime(BlitzImeEvent::Preedit(
        "하".into(),
        Some((0, 3)),
    )));
    doc.handle_ui_event(UiEvent::Ime(BlitzImeEvent::Preedit(
        "한".into(),
        Some((1, 99)),
    )));
    doc.handle_ui_event(press_key(
        Key::Named(NamedKey::Backspace),
        Code::Backspace,
        Modifiers::empty(),
        true,
    ));
    doc.handle_ui_event(press_key(
        Key::Named(NamedKey::Enter),
        Code::Enter,
        Modifiers::empty(),
        true,
    ));

    // Commit clears preedit cleanly without duplicating "한한"
    doc.handle_ui_event(UiEvent::Ime(BlitzImeEvent::Commit("한".into())));
    assert_eq!(doc.input_values[&name_path], "한");
    assert_eq!(doc.renderer.document.get_focussed_node_id(), Some(name_id));

    // Preedit cancel via empty Preedit and Disabled leaves committed text intact
    doc.handle_ui_event(UiEvent::Ime(BlitzImeEvent::Preedit(
        "글".into(),
        Some((0, 3)),
    )));
    doc.handle_ui_event(UiEvent::Ime(BlitzImeEvent::Preedit(String::new(), None)));
    doc.handle_ui_event(UiEvent::Ime(BlitzImeEvent::Preedit(
        "국".into(),
        Some((0, 3)),
    )));
    doc.handle_ui_event(UiEvent::Ime(BlitzImeEvent::Disabled));
    let tree = accessibility::tree(&doc);
    let node = &tree
        .nodes
        .iter()
        .find(|(id, _)| id.0 == name_id.as_u64())
        .unwrap()
        .1;
    assert_eq!(node.value(), Some("한"));

    // Readonly input rejects IME composition & commit
    let ro_path = doc
        .elements()
        .iter()
        .find(|e| e.id == "readonly")
        .unwrap()
        .path
        .clone();
    doc.focus_path(&ro_path).unwrap();
    doc.handle_ui_event(UiEvent::Ime(BlitzImeEvent::Preedit(
        "가".into(),
        Some((0, 3)),
    )));
    doc.handle_ui_event(UiEvent::Ime(BlitzImeEvent::Commit("가".into())));
    assert!(!doc.input_values.contains_key(&ro_path));
}
