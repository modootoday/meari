// Meari: unit tests covering z-index hit-testing order and ContextMenu event dispatch.
use super::*;
use crate::node::Attribute;
use crate::{
    BaseDocument, DocumentConfig, DocumentMutator, LocalName, NodeId, Point, QualName,
    UserAgentStylesheet, local_name, ns,
};
use blitz_traits::events::{
    BlitzKeyEvent, BlitzPointerEvent, BlitzPointerId, DomEvent, DomEventData, EventState, KeyState,
    MouseEventButton, MouseEventButtons, PointerCoords, UiEvent,
};
use blitz_traits::shell::{ColorScheme, Viewport};
use keyboard_types::{Code, Key, Location, Modifiers, NamedKey};

fn make_doc() -> (BaseDocument, NodeId) {
    let mut doc = BaseDocument::new(DocumentConfig {
        viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
        ..Default::default()
    });
    doc.add_user_agent_stylesheet(UserAgentStylesheet::parse(
        "html, body { margin: 0; padding: 0; } * { box-sizing: border-box; }",
    ));
    let body = {
        let doc_node = doc.root_node().id;
        let mut mutr = doc.mutate();
        let html = elem(&mut mutr, "html", "doc-html", "");
        let body = elem(&mut mutr, "body", "doc-body", "");
        mutr.append_children(doc_node, &[html]);
        mutr.append_children(html, &[body]);
        body
    };
    (doc, body)
}

fn elem(mutr: &mut DocumentMutator<'_>, tag: &str, id: &str, style: &str) -> NodeId {
    let attrs = vec![
        Attribute {
            name: QualName::new(None, ns!(), local_name!("id")),
            value: id.to_owned(),
        },
        Attribute {
            name: QualName::new(None, ns!(), local_name!("style")),
            value: style.to_owned(),
        },
    ];
    mutr.create_element(QualName::new(None, ns!(html), LocalName::from(tag)), attrs)
}

fn pointer_event(
    x: f32,
    y: f32,
    button: MouseEventButton,
    buttons: MouseEventButtons,
) -> BlitzPointerEvent {
    BlitzPointerEvent {
        id: BlitzPointerId::Mouse,
        is_primary: true,
        coords: PointerCoords {
            page_x: x,
            page_y: y,
            screen_x: x,
            screen_y: y,
            client_x: x,
            client_y: y,
        },
        mods: Modifiers::empty(),
        button,
        buttons,
        details: Default::default(),
        element: Default::default(),
        active_pointers: Default::default(),
    }
}

struct RecordingHandler {
    context_menu_targets: std::rc::Rc<std::cell::RefCell<Vec<NodeId>>>,
    click_targets: std::rc::Rc<std::cell::RefCell<Vec<NodeId>>>,
}

impl RecordingHandler {
    fn new() -> Self {
        Self {
            context_menu_targets: std::rc::Rc::new(std::cell::RefCell::new(Vec::new())),
            click_targets: std::rc::Rc::new(std::cell::RefCell::new(Vec::new())),
        }
    }
}

impl EventHandler for RecordingHandler {
    fn handle_event(
        &mut self,
        _chain: &[NodeId],
        event: &mut DomEvent,
        _doc: &mut dyn crate::Document,
        _event_state: &mut EventState,
    ) {
        match &event.data {
            DomEventData::ContextMenu(_) => {
                self.context_menu_targets.borrow_mut().push(event.target);
            }
            DomEventData::Click(_) => {
                self.click_targets.borrow_mut().push(event.target);
            }
            _ => {}
        }
    }
}

#[test]
fn z_index_hit_testing_prefers_highest_stacking_order() {
    let (mut doc, body) = make_doc();
    let (low, high, tied_first, tied_second) = {
        let mut mutr = doc.mutate();
        let container = elem(
            &mut mutr,
            "div",
            "container",
            "position: relative; width: 200px; height: 200px;",
        );
        let high = elem(
            &mut mutr,
            "div",
            "high",
            "position: absolute; left: 10px; top: 10px; width: 100px; height: 100px; z-index: 20;",
        );
        let low = elem(
            &mut mutr,
            "div",
            "low",
            "position: absolute; left: 10px; top: 10px; width: 100px; height: 100px; z-index: 5;",
        );
        let tied_first = elem(
            &mut mutr,
            "div",
            "tied-1",
            "position: absolute; left: 140px; top: 10px; width: 40px; height: 40px; z-index: 3;",
        );
        let tied_second = elem(
            &mut mutr,
            "div",
            "tied-2",
            "position: absolute; left: 140px; top: 10px; width: 40px; height: 40px; z-index: 3;",
        );
        // Append `high` before `low` in DOM order to verify z-index beats DOM order.
        mutr.append_children(container, &[high, low, tied_first, tied_second]);
        mutr.append_children(body, &[container]);
        (low, high, tied_first, tied_second)
    };
    doc.resolve(0.0);

    let hit = doc.hit(50.0, 50.0).expect("hit overlapping z-index boxes");
    assert_eq!(hit.node_id, high);
    assert_ne!(hit.node_id, low);

    let tied_hit = doc.hit(150.0, 20.0).expect("hit equal z-index boxes");
    assert_eq!(tied_hit.node_id, tied_second);
    assert_ne!(tied_hit.node_id, tied_first);
}

#[test]
fn inline_root_with_padding_hits_hoisted_z_index_in_border_box_coords() {
    let (mut doc, body) = make_doc();
    let hoisted = {
        let mut mutr = doc.mutate();
        let container = elem(
            &mut mutr,
            "div",
            "inline-sc",
            "position: relative; padding: 24px; width: 200px; height: 120px;",
        );
        let text = mutr.create_text_node("inline text");
        let hoisted = elem(
            &mut mutr,
            "div",
            "hoisted",
            "position: absolute; left: 4px; top: 4px; width: 20px; height: 20px; z-index: 15;",
        );
        mutr.append_children(container, &[text, hoisted]);
        mutr.append_children(body, &[container]);
        hoisted
    };
    doc.resolve(0.0);

    let hit = doc
        .hit(10.0, 10.0)
        .expect("hoisted z-index child inside padded inline root should hit");
    assert_eq!(hit.node_id, hoisted);
}

#[test]
fn negative_z_index_sits_below_normal_flow_and_above_stacking_context_self() {
    let (mut doc, body) = make_doc();
    let (sc, neg, normal) = {
        let mut mutr = doc.mutate();
        let sc = elem(
            &mut mutr,
            "div",
            "sc",
            "position: relative; z-index: 0; width: 200px; height: 200px;",
        );
        let neg = elem(
            &mut mutr,
            "div",
            "neg",
            "position: absolute; left: 0px; top: 0px; width: 120px; height: 120px; z-index: -1;",
        );
        let normal = elem(&mut mutr, "div", "normal", "width: 60px; height: 60px;");
        mutr.append_children(sc, &[neg, normal]);
        mutr.append_children(body, &[sc]);
        (sc, neg, normal)
    };
    doc.resolve(0.0);

    // Normal flow beats negative z-index; negative z-index beats stacking context root background.
    assert_eq!(doc.hit(30.0, 30.0).map(|h| h.node_id), Some(normal));
    assert_eq!(doc.hit(90.0, 90.0).map(|h| h.node_id), Some(neg));
    assert_eq!(doc.hit(150.0, 150.0).map(|h| h.node_id), Some(sc));
}

#[test]
fn fixed_z_index_overlay_hits_after_viewport_scroll() {
    let (mut doc, body) = make_doc();
    let overlay = {
        let mut mutr = doc.mutate();
        let spacer = elem(&mut mutr, "div", "spacer", "width: 300px; height: 900px;");
        let overlay = elem(
            &mut mutr,
            "div",
            "fixed-overlay",
            "position: fixed; left: 20px; top: 20px; width: 80px; height: 40px; z-index: 50;",
        );
        mutr.append_children(body, &[spacer, overlay]);
        overlay
    };
    doc.resolve(0.0);

    // Warm cached bbox at scroll (0, 0), then scroll without re-resolving layout.
    assert_eq!(doc.hit(30.0, 30.0).map(|h| h.node_id), Some(overlay));
    doc.set_viewport_scroll(Point { x: 0.0, y: 200.0 });
    assert_eq!(doc.hit(30.0, 230.0).map(|h| h.node_id), Some(overlay));
}

#[test]
fn secondary_mouse_up_and_context_menu_key_emit_context_menu_event() {
    let (mut doc, body) = make_doc();
    let (low, high) = {
        let mut mutr = doc.mutate();
        let low = elem(
            &mut mutr,
            "div",
            "low",
            "position: absolute; left: 0px; top: 0px; width: 120px; height: 120px; z-index: 1;",
        );
        let high = elem(
            &mut mutr,
            "div",
            "high",
            "position: absolute; left: 0px; top: 0px; width: 120px; height: 120px; z-index: 10;",
        );
        mutr.append_children(body, &[high, low]);
        (low, high)
    };
    doc.resolve(0.0);

    let handler = RecordingHandler::new();
    let context_menu_targets = handler.context_menu_targets.clone();
    let click_targets = handler.click_targets.clone();
    {
        let mut driver = EventDriver::new(&mut doc, handler);
        driver.handle_ui_event(UiEvent::PointerDown(pointer_event(
            40.0,
            40.0,
            MouseEventButton::Secondary,
            MouseEventButtons::Secondary,
        )));
        driver.handle_ui_event(UiEvent::PointerUp(pointer_event(
            40.0,
            40.0,
            MouseEventButton::Secondary,
            MouseEventButtons::None,
        )));
    }
    assert_eq!(*context_menu_targets.borrow(), vec![high]);
    assert!(click_targets.borrow().is_empty());

    let mut direct_emitted = Vec::new();
    let mut mouse_up = DomEvent::new(
        low,
        DomEventData::MouseUp(pointer_event(
            10.0,
            10.0,
            MouseEventButton::Secondary,
            MouseEventButtons::None,
        )),
    );
    doc.handle_dom_event(&mut mouse_up, |evt| direct_emitted.push(evt));
    assert!(matches!(
        direct_emitted.as_slice(),
        [DomEvent { target, data: DomEventData::ContextMenu(_), .. }] if *target == low
    ));

    let mut key_emitted = Vec::new();
    let mut key_down = DomEvent::new(
        high,
        DomEventData::KeyDown(BlitzKeyEvent {
            key: Key::Named(NamedKey::ContextMenu),
            code: Code::ContextMenu,
            modifiers: Modifiers::empty(),
            location: Location::Standard,
            is_auto_repeating: false,
            is_composing: false,
            state: KeyState::Pressed,
            text: None,
        }),
    );
    doc.handle_dom_event(&mut key_down, |evt| key_emitted.push(evt));
    assert!(matches!(
        key_emitted.as_slice(),
        [DomEvent { target, data: DomEventData::ContextMenu(ev), .. }]
            if *target == high && ev.button == MouseEventButton::Secondary
    ));
}
