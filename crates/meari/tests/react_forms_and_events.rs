//! Integration tests for controlled form inputs (`select`, `textarea`, `number`, `range`, `color`,
//! `onBlur`) and interactive JSX event bindings (`onPointer*`, `onWheel`, `onKey*`).
use meari::{
    application::{Language, state_program::StateProgram},
    domain::{
        component_state::StateValue,
        input_event::{InputKind, InputPayload},
        interaction_events::InteractiveEventKind,
    },
};

#[test]
fn rich_controlled_form_inputs_and_on_blur_dispatch_and_roundtrip() {
    let source = r##"
"use client";
import { useState } from "react";
type Props = {};
export function InspectorForm(props: Props) {
  const [blend, setBlend] = useState("multiply");
  const [notes, setNotes] = useState("initial");
  const [opacity, setOpacity] = useState(50);
  const [scale, setScale] = useState(100);
  const [fill, setFill] = useState("#3b82f6");
  const [blurred, setBlurred] = useState(false);
  return (
    <form>
      <select value={blend} onChange={e => setBlend(e.target.value)} onBlur={() => setBlurred(true)}>
        <option value="normal">Normal</option>
        <option value="multiply">Multiply</option>
      </select>
      <textarea value={notes} onChange={e => setNotes(e.target.value)} onBlur={e => setNotes(e.target.value)} />
      <input type="number" min="0" max="100" value={opacity} onChange={e => setOpacity(Number(e.target.value))} />
      <input type="range" min="10" max="200" step="10" value={scale} onChange={e => setScale(e.currentTarget.valueAsNumber)} />
      <input type="color" value={fill} onChange={e => setFill(e.target.value)} />
      <span data-blurred={blurred}>{blend}</span>
    </form>
  );
}
"##;
    let component = meari::parse(source, Language::Tsx).unwrap();
    let rust = meari::emit(&component, Language::Rust).unwrap();
    let parsed_rust = meari::parse(&rust.code, Language::Rust).unwrap();
    assert!(component.semantic_eq(&parsed_rust));

    let mut program = StateProgram::mount(component, "inspector-form".into(), 1).unwrap();
    let proj = program.project().unwrap();
    assert_eq!(proj.inputs["0/0"].kind, InputKind::Select);
    assert_eq!(proj.inputs["0/1"].kind, InputKind::Textarea);
    assert_eq!(proj.inputs["0/2"].kind, InputKind::Number);
    assert_eq!(proj.inputs["0/3"].kind, InputKind::Range);
    assert_eq!(proj.inputs["0/4"].kind, InputKind::Color);
    assert!(proj.blur_events.contains_key("0/0"));
    assert_eq!(proj.blur_inputs["0/1"].kind, InputKind::Textarea);

    let select_h = program.input_handler(proj.inputs["0/0"].clone()).unwrap();
    program
        .dispatch_input(&select_h, &InputPayload::Text("normal".into()))
        .unwrap();
    let notes_h = program
        .input_handler(proj.blur_inputs["0/1"].clone())
        .unwrap();
    program
        .dispatch_input(&notes_h, &InputPayload::Text("edited on blur".into()))
        .unwrap();
    let num_h = program.input_handler(proj.inputs["0/2"].clone()).unwrap();
    program
        .dispatch_input(
            &num_h,
            &InputPayload::Number(serde_json::Number::from_f64(75.0).unwrap()),
        )
        .unwrap();
    let range_h = program.input_handler(proj.inputs["0/3"].clone()).unwrap();
    program
        .dispatch_input(
            &range_h,
            &InputPayload::Number(serde_json::Number::from_f64(150.0).unwrap()),
        )
        .unwrap();
    let color_h = program.input_handler(proj.inputs["0/4"].clone()).unwrap();
    program
        .dispatch_input(&color_h, &InputPayload::Text("#ef4444".into()))
        .unwrap();
    program.dispatch(&proj.blur_events["0/0"]).unwrap();

    let values = program.snapshot().unwrap().values;
    assert_eq!(values["blend"], StateValue::String("normal".into()));
    assert_eq!(values["notes"], StateValue::String("edited on blur".into()));
    assert_eq!(
        values["opacity"],
        StateValue::Number(serde_json::Number::from_f64(75.0).unwrap())
    );
    assert_eq!(
        values["scale"],
        StateValue::Number(serde_json::Number::from_f64(150.0).unwrap())
    );
    assert_eq!(values["fill"], StateValue::String("#ef4444".into()));
    assert_eq!(values["blurred"], StateValue::Bool(true));
}

#[test]
fn interactive_pointer_wheel_and_keyboard_bindings_roundtrip_and_dispatch() {
    let source = r#"
"use client";
import { useState } from "react";
type Props = {
  onPointerDown: () => void;
  onPointerMove: () => void;
  onPointerUp: () => void;
  onPointerCancel: () => void;
  onWheel: () => void;
};
export function InteractiveCanvas(props: Props) {
  const [keys, setKeys] = useState(0);
  return (
    <div
      tabIndex="0"
      onPointerDown={e => {
        e.preventDefault();
        e.currentTarget.setPointerCapture(e.pointerId);
        props.onPointerDown(e);
      }}
      onPointerMove={props.onPointerMove}
      onPointerUp={props.onPointerUp}
      onPointerCancel={props.onPointerCancel}
      onWheel={e => {
        e.preventDefault();
        e.stopPropagation();
        props.onWheel(e);
      }}
      onKeyDown={() => setKeys(k => k + 1)}
      onKeyUp={() => setKeys(k => k + 10)}
    >
      {keys}
    </div>
  );
}
"#;
    let component = meari::parse(source, Language::Tsx).unwrap();
    let rust = meari::emit(&component, Language::Rust).unwrap();
    let from_rust = meari::parse(&rust.code, Language::Rust).unwrap();
    assert!(component.semantic_eq(&from_rust));

    let tsx = meari::emit(&component, Language::Tsx).unwrap();
    assert!(tsx.code.contains("onPointerDown="));
    assert!(tsx.code.contains("onWheel="));
    assert!(tsx.code.contains("onKeyDown="));
    let from_tsx = meari::parse(&tsx.code, Language::Tsx).unwrap();
    assert!(component.semantic_eq(&from_tsx));

    let mut program = StateProgram::mount(component, "canvas-events".into(), 1).unwrap();
    let proj = program.project().unwrap();
    let bindings = &proj.interactive_events["0"];
    assert_eq!(bindings.len(), 5);
    let pdown = bindings
        .iter()
        .find(|b| b.kind == InteractiveEventKind::PointerDown)
        .unwrap();
    assert_eq!(pdown.target, "onPointerDown");
    assert!(pdown.capture_pointer);
    assert!(pdown.prevent_default);
    let wheel = bindings
        .iter()
        .find(|b| b.kind == InteractiveEventKind::Wheel)
        .unwrap();
    assert!(wheel.prevent_default);
    assert!(wheel.stop_propagation);

    let key_events = &proj.interactive_state_events["0"];
    assert_eq!(key_events.len(), 2);
    let key_down = &key_events
        .iter()
        .find(|(k, _)| *k == InteractiveEventKind::KeyDown)
        .unwrap()
        .1;
    let key_up = &key_events
        .iter()
        .find(|(k, _)| *k == InteractiveEventKind::KeyUp)
        .unwrap()
        .1;
    program.dispatch(key_down).unwrap();
    program.dispatch(key_up).unwrap();
    assert_eq!(
        program.snapshot().unwrap().values["keys"],
        StateValue::Number(serde_json::Number::from_f64(11.0).unwrap())
    );
}

#[test]
fn unsupported_form_and_interactive_event_expressions_return_diagnostics() {
    let cases = [
        // Undeclared prop callback on onPointerDown
        r#"
type Props = {};
export function Bad(props: Props) {
  return <div onPointerDown={props.missing} />;
}
"#,
        // Arbitrary side effect in onWheel
        r#"
type Props = {};
export function Bad(props: Props) {
  return <div onWheel={e => console.log(e)} />;
}
"#,
        // Async onKeyDown rejected
        r#"
import { useState } from "react";
type Props = {};
export function Bad(props: Props) {
  const [n, setN] = useState(0);
  return <div onKeyDown={async () => setN(1)}>{n}</div>;
}
"#,
        // Number(e.target.value) on text input rejected
        r#"
import { useState } from "react";
type Props = {};
export function Bad(props: Props) {
  const [n, setN] = useState(0);
  return <input type="text" value={n} onChange={e => setN(Number(e.target.value))} />;
}
"#,
        // Unsupported onBlur expression
        r#"
type Props = {};
export function Bad(props: Props) {
  return <input onBlur={e => alert(e)} />;
}
"#,
    ];
    for source in cases {
        let diag = meari::parse(source, Language::Tsx).unwrap_err();
        assert_eq!(diag.code, "unsupported", "{source}");
        assert!(diag.span.start < diag.span.end, "{diag:?}");
        assert!(diag.span.end <= source.len(), "{diag:?}");
    }
}
