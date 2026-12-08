use blitz_dom::{Document, LocalName};
use blitz_traits::events::{
    BlitzKeyEvent, BlitzPointerEvent, BlitzPointerId, KeyState, MouseEventButton,
    MouseEventButtons, PointerCoords, PointerDetails, UiEvent,
};
use keyboard_types::{Code, Key, Location, Modifiers, NamedKey};
use meari::domain::interaction_events::CursorKind;
use meari::domain::virtual_list::{
    SplitPaneOrientation, SplitPaneSpec, VirtualListRowHeight, VirtualListSpec,
};
use meari_native::application::Renderer;
use meari_native::application::virtual_list::VirtualList;
use meari_native::domain::Viewport;
use meari_native::domain::widgets::split_pane::SplitPane;
use meari_native::infrastructure::document::InteractiveDocument;
use meari_native::infrastructure::document::virtual_list::{
    VirtualListDomConfig, apply_split_pane_layout, apply_split_pane_outcome,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

fn build_doc(tsx: &str, css: &str, width: u32, height: u32) -> InteractiveDocument {
    let component = meari::parse(tsx, meari::application::Language::Tsx).unwrap();
    InteractiveDocument::new(
        component,
        css,
        Viewport {
            width,
            height,
            dark: false,
        },
    )
    .unwrap()
}

fn pointer_event(x: f32, y: f32, buttons: MouseEventButtons) -> BlitzPointerEvent {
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
        button: MouseEventButton::Main,
        buttons,
        mods: Modifiers::empty(),
        details: PointerDetails::default(),
        element: Default::default(),
        active_pointers: Default::default(),
    }
}

fn named_key(key: NamedKey, code: Code) -> BlitzKeyEvent {
    BlitzKeyEvent {
        key: Key::Named(key),
        code,
        modifiers: Modifiers::empty(),
        location: Location::Standard,
        is_auto_repeating: false,
        is_composing: false,
        state: KeyState::Pressed,
        text: None,
    }
}

#[test]
fn virtual_list_20k_rows_mounts_under_100_dom_nodes_and_updates_under_2ms() {
    let tsx = r#"
export function ListView() {
  return (
    <div id="scroller" className="scroller" tabIndex="0"></div>
  );
}
"#;
    let css = r#"
body { margin: 0; }
.scroller { position: relative; width: 320px; height: 480px; overflow-y: auto; }
"#;
    let viewport = Viewport {
        width: 400,
        height: 520,
        dark: false,
    };
    let mut doc = build_doc(tsx, css, viewport.width, viewport.height);
    let mut list = VirtualList::new(VirtualListSpec {
        item_count: 20_000,
        row_height: VirtualListRowHeight::Fixed(24),
        overscan: 4,
        viewport_height_px: 480,
    })
    .unwrap();

    let mut projection = doc
        .mount_virtual_list("scroller", &list, VirtualListDomConfig::default())
        .unwrap();
    doc.renderer.layout(&viewport, 0.0).unwrap();

    let mounted = projection.mounted_count();
    assert!(mounted < 100, "expected < 100 mounted rows, got {mounted}");
    let track_children = doc
        .renderer
        .document
        .get_node(projection.track_node())
        .unwrap()
        .children
        .len();
    assert_eq!(track_children, mounted);
    assert!(track_children < 100);

    // Overlay scrollbar extent reflects 20,000 * 24 = 480,000px content height.
    let scroller_node = projection.container_node();
    let scroller_dom = doc.renderer.document.get_node(scroller_node).unwrap();
    let content_scroll_height = scroller_dom.scroll_height();
    let scrollable_extent = scroller_dom.final_layout().scroll_height();
    assert!(
        (f64::from(content_scroll_height) - 480_000.0).abs() < 1.0,
        "expected scroll_height ~= 480000, got {content_scroll_height}"
    );
    assert!(
        (f64::from(scrollable_extent) - 479_520.0).abs() < 1.0,
        "expected final_layout().scroll_height() ~= 479520, got {scrollable_extent}"
    );
    let metrics = list.scrollbar_metrics();
    assert_eq!(metrics.content_height_px, 480_000);
    assert_eq!(metrics.max_scroll_px, 479_520);

    // Deterministic scroll jumps across 20,000 rows: each window update must stay < 2ms and < 100 DOM nodes.
    let jumps = [
        48_000u64, 180_000, 350_000, 479_520, 240_000, 1_200, 1_224, 96_048, 0,
    ];
    let mut max_ms = 0.0f64;
    let mut total_ms = 0.0f64;
    for &offset in &jumps {
        let start = Instant::now();
        list.scroll_to(offset);
        let stats = projection
            .reconcile(&mut doc.renderer.document, &list)
            .unwrap();
        projection.apply_scroll_to_document(&mut doc.renderer.document, &list);
        let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
        max_ms = max_ms.max(elapsed_ms);
        total_ms += elapsed_ms;

        assert!(
            stats.mounted_rows < 100,
            "mounted_rows={} exceeded 100 at offset={offset}",
            stats.mounted_rows
        );
        assert!(
            elapsed_ms < 2.0,
            "scroll jump to {offset} took {elapsed_ms:.3}ms (>= 2ms)"
        );
    }
    println!(
        "20k-row VirtualList scroll jumps ({} jumps): max={max_ms:.3}ms avg={:.3}ms mounted={mounted}",
        jumps.len(),
        total_ms / jumps.len() as f64
    );

    // Also verify small-scroll incremental update keeps surviving DOM nodes in place.
    list.scroll_to(24_000);
    projection
        .reconcile(&mut doc.renderer.document, &list)
        .unwrap();
    let row_1005_before = projection.mounted_node(1005).unwrap();
    list.scroll_to(24_024);
    let inc_stats = projection
        .reconcile(&mut doc.renderer.document, &list)
        .unwrap();
    let row_1005_after = projection.mounted_node(1005).unwrap();
    assert_eq!(row_1005_before, row_1005_after);
    assert!(inc_stats.kept_rows > 0);
}

#[test]
fn virtual_list_keyboard_navigation_variable_heights_and_aria_attributes() {
    let tsx = r#"
export function MeasuredList() {
  return (
    <div id="scroller" className="scroller" tabIndex="0"></div>
  );
}
"#;
    let css = r#"
body { margin: 0; }
.scroller { position: relative; width: 320px; height: 120px; overflow-y: auto; }
"#;
    let viewport = Viewport {
        width: 360,
        height: 200,
        dark: false,
    };
    let mut doc = build_doc(tsx, css, viewport.width, viewport.height);
    let mut list = VirtualList::new(VirtualListSpec {
        item_count: 20_000,
        row_height: VirtualListRowHeight::Measured { estimated: 24 },
        overscan: 2,
        viewport_height_px: 120,
    })
    .unwrap();
    list.measure_row(0, 40).unwrap();
    list.measure_row(1, 30).unwrap();
    list.measure_row(19_999, 48).unwrap();

    let projection = Rc::new(RefCell::new(
        doc.mount_virtual_list("scroller", &list, VirtualListDomConfig::default())
            .unwrap(),
    ));
    let list_state = Rc::new(RefCell::new(list));
    doc.renderer.layout(&viewport, 0.0).unwrap();

    let scroller_node = projection.borrow().container_node();
    doc.renderer.document.set_focus_to(scroller_node);

    let list_handler = Rc::clone(&list_state);
    doc.add_target_interactive_handler("scroller", move |event, ctx| {
        if let meari_native::infrastructure::document::InteractiveEvent::KeyDown(key) = event {
            let mut l = list_handler.borrow_mut();
            if l.handle_key_event(key) {
                ctx.prevent_default();
            }
        }
    });

    // Drive key events through InteractiveDocument and sync projection.
    for ev in [
        named_key(NamedKey::ArrowDown, Code::ArrowDown),
        named_key(NamedKey::PageDown, Code::PageDown),
        named_key(NamedKey::ArrowUp, Code::ArrowUp),
        named_key(NamedKey::End, Code::End),
    ] {
        doc.handle_ui_event(UiEvent::KeyDown(ev));
        let mut p = projection.borrow_mut();
        let l = list_state.borrow();
        p.apply_scroll_to_document(&mut doc.renderer.document, &l);
        p.reconcile(&mut doc.renderer.document, &l).unwrap();
    }

    {
        let l = list_state.borrow();
        let p = projection.borrow();
        assert_eq!(l.active_index(), Some(19_999));
        let last_node_id = p.mounted_node(19_999).unwrap();
        let last_node = doc.renderer.document.get_node(last_node_id).unwrap();
        assert_eq!(
            last_node.attr(LocalName::from("aria-setsize")),
            Some("20000")
        );
        assert_eq!(
            last_node.attr(LocalName::from("aria-posinset")),
            Some("20000")
        );
        assert_eq!(
            last_node.attr(LocalName::from("aria-selected")),
            Some("true")
        );
        assert!(
            doc.renderer.document.scrollbar_opacity(scroller_node) > 0.0,
            "programmatic scroll via keyboard navigation flashes overlay scrollbar"
        );
    }

    doc.handle_ui_event(UiEvent::KeyDown(named_key(NamedKey::Home, Code::Home)));
    {
        let mut p = projection.borrow_mut();
        let l = list_state.borrow();
        p.apply_scroll_to_document(&mut doc.renderer.document, &l);
        p.reconcile(&mut doc.renderer.document, &l).unwrap();
        assert_eq!(l.active_index(), Some(0));
        assert_eq!(l.scroll_offset_px(), 0);
        let first_node_id = p.mounted_node(0).unwrap();
        let first_node = doc.renderer.document.get_node(first_node_id).unwrap();
        assert_eq!(first_node.attr(LocalName::from("aria-posinset")), Some("1"));
        assert_eq!(
            first_node.attr(LocalName::from("aria-setsize")),
            Some("20000")
        );
        assert_eq!(
            first_node.attr(LocalName::from("aria-selected")),
            Some("true")
        );
    }
}

#[test]
fn split_pane_pointer_capture_resizes_and_clamps_in_interactive_document() {
    let tsx = r#"
export function SplitView() {
  return (
    <div id="split" className="split">
      <div id="primary" className="primary">Left</div>
      <div id="divider" className="divider"></div>
      <div id="secondary" className="secondary">Right</div>
    </div>
  );
}
"#;
    let css = r#"
body { margin: 0; }
.split { display: flex; flex-direction: row; width: 608px; height: 240px; }
.primary { width: 300px; height: 240px; flex-shrink: 0; }
.divider { width: 8px; height: 240px; flex-shrink: 0; }
.secondary { width: 300px; height: 240px; flex-shrink: 0; }
"#;
    let viewport = Viewport {
        width: 640,
        height: 300,
        dark: false,
    };
    let mut doc = build_doc(tsx, css, viewport.width, viewport.height);
    let primary_node = doc.renderer.document.get_element_by_id("primary").unwrap();
    let divider_node = doc.renderer.document.get_element_by_id("divider").unwrap();
    let secondary_node = doc
        .renderer
        .document
        .get_element_by_id("secondary")
        .unwrap();

    let pane = Rc::new(RefCell::new(
        SplitPane::with_divider_thickness(
            SplitPaneSpec {
                orientation: SplitPaneOrientation::Horizontal,
                min_primary_px: 120,
                min_secondary_px: 150,
                initial_ratio_bp: 5_000,
            },
            608,
            8,
        )
        .unwrap(),
    ));
    let latest_outcome = Rc::new(RefCell::new(None));
    let pane_ref = Rc::clone(&pane);
    let outcome_ref = Rc::clone(&latest_outcome);
    doc.add_target_interactive_handler("divider", move |event, ctx| {
        if let meari_native::infrastructure::document::InteractiveEvent::Pointer(data) = event {
            let outcome = pane_ref.borrow_mut().handle_pointer_event(data);
            apply_split_pane_outcome(ctx, divider_node, outcome);
            *outcome_ref.borrow_mut() = Some(outcome);
            if outcome.dragging {
                ctx.prevent_default();
            }
        }
    });

    // PointerDown on divider (304, 120) -> acquires capture + sets ColResize cursor.
    Document::handle_ui_event(
        &mut doc,
        UiEvent::PointerDown(pointer_event(304.0, 120.0, MouseEventButtons::Primary)),
    );
    assert_eq!(doc.pointer_capture_target(1), Some(divider_node));
    assert_eq!(doc.cursor(), CursorKind::ColResize);

    // PointerMove far right outside divider (560, 120) -> captured and clamped to 600 - 150 = 450.
    Document::handle_ui_event(
        &mut doc,
        UiEvent::PointerMove(pointer_event(560.0, 120.0, MouseEventButtons::Primary)),
    );
    {
        let p = pane.borrow();
        assert_eq!(p.primary_px(), 450);
        assert_eq!(p.secondary_px(), 150);
        apply_split_pane_layout(
            &mut doc.renderer.document,
            p.orientation(),
            primary_node,
            secondary_node,
            p.primary_px(),
            p.secondary_px(),
        );
    }
    doc.renderer.layout(&viewport, 0.0).unwrap();
    assert_eq!(doc.renderer.bounds("primary").unwrap().width, 450.0);
    assert_eq!(doc.renderer.bounds("secondary").unwrap().width, 150.0);

    // PointerMove far left (20, 120) -> clamped to min_primary_px = 120, then PointerUp releases capture.
    Document::handle_ui_event(
        &mut doc,
        UiEvent::PointerMove(pointer_event(20.0, 120.0, MouseEventButtons::Primary)),
    );
    Document::handle_ui_event(
        &mut doc,
        UiEvent::PointerUp(pointer_event(20.0, 120.0, MouseEventButtons::None)),
    );
    assert_eq!(doc.pointer_capture_target(1), None);
    assert_eq!(doc.cursor(), CursorKind::Default);
    {
        let p = pane.borrow();
        assert_eq!(p.primary_px(), 120);
        assert_eq!(p.secondary_px(), 480);
        assert_eq!(p.ratio_bp(), 2_000);
    }
}
