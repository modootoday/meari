#![cfg(all(target_arch = "wasm32", feature = "wasm"))]
//! Browser/WASM parity tests for `WebDocument`.
use meari::{
    application::Language,
    domain::{
        Component, Node, NodeKind, Span, Value,
        controls::virtual_list::{VirtualListRowHeight, VirtualListSpec},
        input_event::InputPayload,
        overlays::{
            DismissPolicy, FocusTrapPolicy, OverlayKind, OverlayLayer, PortalTarget,
            ViewportClampPolicy,
        },
        state::effects::{EffectCleanupKind, EffectDependency, EffectNode},
    },
    infrastructure::web_document::WebDocument,
};
use std::collections::BTreeMap;
use wasm_bindgen::JsCast;
use wasm_bindgen_test::*;
use web_sys::{Element, Event, HtmlElement, HtmlInputElement, KeyboardEvent, KeyboardEventInit};

wasm_bindgen_test_configure!(run_in_browser);

fn container() -> Element {
    let document = web_sys::window().unwrap().document().unwrap();
    let host = document.create_element("section").unwrap();
    document.body().unwrap().append_child(&host).unwrap();
    host
}

#[wasm_bindgen_test]
fn web_document_controls_select_textarea_number_range_color_and_events_work() {
    let source = r##"
"use client";
import { useState, useReducer, createContext, useContext, useRef } from "react";
const ThemeCtx = createContext("dark");
function reducer(state: string, action: { type: string; id?: string }) {
  if (action.type === "select") return action.id;
  return state;
}
type Props = {};
export function ParityApp(props: Props) {
  const theme = useContext(ThemeCtx);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [selected, dispatch] = useReducer(reducer, "row-1");
  const [blend, setBlend] = useState("multiply");
  const [notes, setNotes] = useState("hello");
  const [opacity, setOpacity] = useState(50);
  const [scale, setScale] = useState(100);
  const [fill, setFill] = useState("#3b82f6");
  const [keys, setKeys] = useState(0);
  return (
    <main data-theme={theme}>
      <canvas ref={canvasRef} width="120" height="80" onKeyDown={() => setKeys(k => k + 1)} tabIndex="0" />
      <select value={blend} onChange={e => setBlend(e.target.value)}>
        <option value="normal">Normal</option>
        <option value="multiply">Multiply</option>
      </select>
      <textarea value={notes} onChange={e => setNotes(e.target.value)} />
      <input type="number" value={opacity} onChange={e => setOpacity(Number(e.target.value))} />
      <input type="range" value={scale} onChange={e => setScale(e.currentTarget.valueAsNumber)} />
      <input type="color" value={fill} onChange={e => setFill(e.target.value)} />
      <button onClick={() => dispatch({ type: "select", id: "row-2" })}>{selected}:{keys}</button>
    </main>
  );
}
"##;
    let component = meari::parse(source, Language::Tsx).unwrap();
    let host = container();
    let mut doc = WebDocument::mount(
        &host,
        &component,
        &BTreeMap::new(),
        "main { color: rgb(10, 20, 30); }",
        "web-parity-controls".into(),
        1,
    )
    .unwrap();

    assert_eq!(doc.ref_path("canvasRef").as_deref(), Some("0/0"));
    assert_eq!(doc.register_custom_surface_for_ref("canvasRef").unwrap(), 1);
    assert_eq!(doc.invalidate_custom_surface("canvasRef").unwrap(), 2);

    doc.dispatch_input("0/1", &InputPayload::Text("normal".into()))
        .unwrap();
    doc.dispatch_input("0/2", &InputPayload::Text("updated".into()))
        .unwrap();
    doc.dispatch_input(
        "0/3",
        &InputPayload::Number(serde_json::Number::from_f64(80.0).unwrap()),
    )
    .unwrap();
    doc.dispatch_input(
        "0/4",
        &InputPayload::Number(serde_json::Number::from_f64(150.0).unwrap()),
    )
    .unwrap();
    doc.dispatch_input("0/5", &InputPayload::Text("#ef4444".into()))
        .unwrap();

    let btn: HtmlElement = doc.element("0/6").unwrap().unchecked_into();
    btn.click();
    let canvas = doc.element("0/0").unwrap();
    let init = KeyboardEventInit::new();
    init.set_key("a");
    canvas
        .dispatch_event(
            &KeyboardEvent::new_with_keyboard_event_init_dict("keydown", &init).unwrap(),
        )
        .unwrap();

    let state = doc.snapshot().unwrap().values;
    assert_eq!(
        state["blend"],
        meari::domain::component_state::StateValue::String("normal".into())
    );
    assert_eq!(
        state["notes"],
        meari::domain::component_state::StateValue::String("updated".into())
    );
    assert_eq!(
        state["selected"],
        meari::domain::component_state::StateValue::String("row-2".into())
    );
    assert_eq!(
        state["keys"],
        meari::domain::component_state::StateValue::Number(
            serde_json::Number::from_f64(1.0).unwrap()
        )
    );
    let range_el: HtmlInputElement = doc.element("0/4").unwrap().unchecked_into();
    assert_eq!(range_el.value(), "150");
    doc.replace_stylesheet("main { color: rgb(40, 50, 60); }")
        .unwrap();
    let _ = Event::new("change");
    doc.close();
    host.remove();
}

#[wasm_bindgen_test]
fn web_document_effects_overlays_and_virtual_list_work() {
    let mut component = meari::parse(
        "import { useState } from 'react'; type Props = {}; export function App(props: Props) { const [n, setN] = useState(0); return <main><button onClick={() => setN(x => x + 1)}>{n}</button></main>; }",
        Language::Tsx,
    )
    .unwrap();
    component.effects.push(EffectNode {
        id: "sync".into(),
        mount_only: false,
        dependencies: vec![EffectDependency::State("n".into())],
        cleanup: EffectCleanupKind::Timer("clearTimer".into()),
        span: Span::default(),
    });
    let host = container();
    let mut doc = WebDocument::mount(
        &host,
        &component,
        &BTreeMap::new(),
        "",
        "web-parity-effects".into(),
        1,
    )
    .unwrap();
    assert_eq!(doc.effect_run_count("sync"), Some(1));
    assert_eq!(doc.effect_cleanup_count("sync"), Some(0));
    doc.dispatch("0/0").unwrap();
    assert_eq!(doc.effect_run_count("sync"), Some(2));
    assert_eq!(doc.effect_cleanup_count("sync"), Some(1));

    let overlay_content = Component {
        name: "DialogBody".into(),
        client: false,
        props: Vec::new(),
        hook_order: Vec::new(),
        states: Vec::new(),
        refs: Vec::new(),
        contexts: Vec::new(),
        reducers: Vec::new(),
        effects: Vec::new(),
        memos: Vec::new(),
        callbacks: Vec::new(),
        custom_hooks: Vec::new(),
        forward_refs: Vec::new(),
        error_boundaries: Vec::new(),
        root: Node {
            kind: NodeKind::Element {
                tag: "div".into(),
                attributes: Vec::new(),
                children: vec![Node {
                    kind: NodeKind::Text(Value::String("Overlay".into())),
                    span: Span::default(),
                }],
            },
            span: Span::default(),
        },
    };
    doc.mount_overlay(
        OverlayLayer {
            id: "modal-1".into(),
            kind: OverlayKind::Modal,
            target: PortalTarget::RootTopLayer,
            z_index: 50,
            modal_backdrop: true,
            dismiss: DismissPolicy::modal_default(),
            focus_trap: FocusTrapPolicy::TrapAndRestore,
            clamp: ViewportClampPolicy::ClampEdges { margin_px: 8 },
            anchor_node: None,
        },
        &overlay_content,
        &BTreeMap::new(),
        Some((10.0, 10.0, 200.0, 100.0)),
    )
    .unwrap();
    assert_eq!(doc.active_overlays().len(), 1);
    assert!(doc.dismiss_overlay("modal-1").unwrap());
    assert!(doc.active_overlays().is_empty());

    let slice = doc
        .register_virtual_list(
            "rows",
            VirtualListSpec {
                item_count: 20_000,
                row_height: VirtualListRowHeight::Fixed(30),
                overscan: 3,
                viewport_height_px: 300,
            },
        )
        .unwrap();
    assert!(slice.len() < 100);
    let scrolled = doc.update_virtual_list_scroll("rows", 3000).unwrap();
    assert!(scrolled.start_index >= 97);
    assert!(scrolled.len() < 100);

    doc.close();
    assert_eq!(doc.effect_cleanup_count("sync"), Some(2));
    host.remove();
}
