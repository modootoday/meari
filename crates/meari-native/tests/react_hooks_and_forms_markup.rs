//! Integration tests for meari-native persistent markup projection and form control widgets.
use meari::{
    application::{Language, state_program::StateProgram},
    domain::{
        input_event::{InputKind, InputPayload},
        interaction_events::InteractiveEventKind,
    },
};
use meari_native::{
    application::markup,
    domain::widgets::{FormControlSpec, Session},
};

#[test]
fn object_map_active_class_and_reducer_updates_project_cleanly_to_native_markup() {
    let source = r#"
"use client";
import { useState, useReducer } from "react";
type Props = {};
function reducer(state: string, action: { type: string; id?: string }) {
  switch (action.type) {
    case "select":
      return action.id;
  }
  return state;
}
export function Panel(props: Props) {
  const [selected, dispatch] = useReducer(reducer, "a");
  const [items, setItems] = useState([
    { id: "a", label: "First", order: 1 },
    { id: "b", label: "Second", order: 2 },
  ]);
  return (
    <div className="p-2">
      {items.map(item => (
        <div
          key={item.id}
          className={selected === item.id ? "bg-blue-600 text-white" : "bg-slate-100"}
          onClick={() => dispatch({ type: "select", id: item.id })}
        >
          {item.label}
        </div>
      ))}
    </div>
  );
}
"#;
    let component = meari::parse(source, Language::Tsx).unwrap();
    let mut program = StateProgram::mount(component, "native-map".into(), 1).unwrap();

    let first = program.project().unwrap();
    let session = Session::from_tree(&first.component.root).unwrap();
    let html_first = markup::build(&first.component, &session).unwrap();
    assert!(
        html_first
            .elements
            .iter()
            .find(|el| el.path == "0/0")
            .unwrap()
            .attributes["class"]
            .contains("bg-blue-600")
    );
    assert!(
        html_first
            .elements
            .iter()
            .find(|el| el.path == "0/1")
            .unwrap()
            .attributes["class"]
            .contains("bg-slate-100")
    );
    assert!(!html_first.html.contains("data-meari-class-cond"));
    assert!(!html_first.html.contains("data-meari-state-event"));

    let select_second = first.events["0/1"].clone();
    let second = program.dispatch(&select_second).unwrap();
    let session2 = Session::from_tree(&second.component.root).unwrap();
    let html_second = markup::build(&second.component, &session2).unwrap();
    assert!(
        html_second
            .elements
            .iter()
            .find(|el| el.path == "0/0")
            .unwrap()
            .attributes["class"]
            .contains("bg-slate-100")
    );
    assert!(
        html_second
            .elements
            .iter()
            .find(|el| el.path == "0/1")
            .unwrap()
            .attributes["class"]
            .contains("bg-blue-600")
    );
}

#[test]
fn context_provider_refs_and_interactive_events_project_into_native_markup() {
    let source = r#"
"use client";
import { createContext, useContext, useRef } from "react";
const ThemeContext = createContext("light");
function Label() {
  const theme = useContext(ThemeContext);
  return <span data-theme={theme}>{theme}</span>;
}
type Props = {
  onPointerDown: () => void;
  onWheel: () => void;
};
export function SurfacePanel(props: Props) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  return (
    <ThemeContext.Provider value="dark">
      <div className="p-2">
        <Label />
        <canvas
          ref={canvasRef}
          width="320"
          height="200"
          onPointerDown={e => {
            e.preventDefault();
            e.currentTarget.setPointerCapture(e.pointerId);
            props.onPointerDown(e);
          }}
          onWheel={props.onWheel}
        />
      </div>
    </ThemeContext.Provider>
  );
}
"#;
    let component = meari::parse(source, Language::Tsx).unwrap();
    let session = Session::from_tree(&component.root).unwrap();
    let out = markup::build(&component, &session).unwrap();
    assert!(out.html.contains("data-theme=\"dark\""));
    assert_eq!(out.refs.get("canvasRef").map(String::as_str), Some("0/1"));
    assert_eq!(out.interactive_events["0/1"].len(), 2);
    assert!(
        out.interactive_events["0/1"]
            .iter()
            .any(|e| e.kind == InteractiveEventKind::PointerDown && e.capture_pointer)
    );
    assert!(!out.html.contains("data-meari-event-"));
}

#[test]
fn controlled_select_textarea_and_typed_inputs_project_and_normalize() {
    let source = r##"
"use client";
import { useState } from "react";
type Props = {};
export function Controls(props: Props) {
  const [choice, setChoice] = useState("b");
  const [note, setNote] = useState("hello");
  const [amount, setAmount] = useState(20);
  const [tint, setTint] = useState("#0ea5e9");
  return (
    <form>
      <select value={choice} onChange={e => setChoice(e.target.value)}>
        <option value="a">Alpha</option>
        <option value="b">Beta</option>
      </select>
      <textarea rows="3" value={note} onChange={e => setNote(e.target.value)} />
      <input type="number" min="0" max="100" step="5" value={amount} onChange={e => setAmount(Number(e.target.value))} />
      <input type="color" value={tint} onChange={e => setTint(e.target.value)} />
    </form>
  );
}
"##;
    let component = meari::parse(source, Language::Tsx).unwrap();
    let mut program = StateProgram::mount(component, "controls".into(), 1).unwrap();
    let proj = program.project().unwrap();
    let session = Session::from_tree(&proj.component.root).unwrap();
    let out = markup::build(&proj.component, &session).unwrap();

    // Option "b" (path 0/0/1) is marked selected, option "a" (0/0/0) is not.
    assert!(
        !out.elements
            .iter()
            .find(|el| el.path == "0/0/0")
            .unwrap()
            .attributes
            .contains_key("selected")
    );
    assert!(
        out.elements
            .iter()
            .find(|el| el.path == "0/0/1")
            .unwrap()
            .attributes
            .contains_key("selected")
    );
    // Textarea projects controlled value into text_override.
    assert_eq!(
        out.elements
            .iter()
            .find(|el| el.path == "0/1")
            .unwrap()
            .text_override
            .as_deref(),
        Some("hello")
    );

    // FormControlSpec validates & normalizes payloads for all controls.
    let meari::domain::NodeKind::Element { children, .. } = &proj.component.root.kind else {
        panic!();
    };
    let select_spec = FormControlSpec::from_node(&children[0]).unwrap();
    assert_eq!(select_spec.kind, InputKind::Select);
    assert_eq!(select_spec.options, vec!["a", "b"]);
    assert_eq!(
        select_spec.normalize_payload("a", false).unwrap(),
        InputPayload::Text("a".into())
    );
    assert!(select_spec.normalize_payload("missing", false).is_err());

    let num_spec = FormControlSpec::from_node(&children[2]).unwrap();
    assert_eq!(num_spec.kind, InputKind::Number);
    // Clamped to max=100 and snapped to step=5.
    assert_eq!(
        num_spec.normalize_payload("142", true).unwrap(),
        InputPayload::Number(serde_json::Number::from_f64(100.0).unwrap())
    );
    assert_eq!(
        num_spec.normalize_payload("23", true).unwrap(),
        InputPayload::Number(serde_json::Number::from_f64(25.0).unwrap())
    );
    assert!(num_spec.normalize_payload("not-a-number", true).is_err());

    let color_spec = FormControlSpec::from_node(&children[3]).unwrap();
    assert_eq!(color_spec.kind, InputKind::Color);
    assert_eq!(
        color_spec.normalize_payload("#ABC", false).unwrap(),
        InputPayload::Text("#aabbcc".into())
    );
    assert!(color_spec.normalize_payload("rgb(1,2,3)", false).is_err());

    // Updating select state moves the `selected` attribute to option "a".
    let select_h = program.input_handler(proj.inputs["0/0"].clone()).unwrap();
    let updated = program
        .dispatch_input(&select_h, &InputPayload::Text("a".into()))
        .unwrap();
    let session2 = Session::from_tree(&updated.component.root).unwrap();
    let out2 = markup::build(&updated.component, &session2).unwrap();
    assert!(
        out2.elements
            .iter()
            .find(|el| el.path == "0/0/0")
            .unwrap()
            .attributes
            .contains_key("selected")
    );
    assert!(
        !out2
            .elements
            .iter()
            .find(|el| el.path == "0/0/1")
            .unwrap()
            .attributes
            .contains_key("selected")
    );
}
