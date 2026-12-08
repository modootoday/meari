//! Integration tests for keyed object-array `.map()` and payload `useReducer`.
use meari::{
    application::{Language, binding, state_program::StateProgram},
    domain::{
        Attribute, Component, Node, NodeKind, Prop, PropType, Span, Value,
        array_value::ArrayValue,
        component_state::{StateType, StateValue},
        hook_expression::{Expression, Kind},
        record_value::RecordValue,
        state_program::{
            ReducerActionPayload, ReducerBranch, ReducerPayloadField, ReducerSpec, StateEvent,
            StateUpdate,
        },
    },
};
use std::collections::BTreeMap;

fn class_of(node: &Node) -> Option<&str> {
    let NodeKind::Element { attributes, .. } = &node.kind else {
        return None;
    };
    attributes
        .iter()
        .find(|attr| attr.name == "className")
        .and_then(|attr| match &attr.value {
            Value::String(s) => Some(s.as_str()),
            _ => None,
        })
}

fn text_of(node: &Node) -> String {
    match &node.kind {
        NodeKind::Text(Value::String(s)) => s.clone(),
        NodeKind::Element { children, .. } => children.iter().map(text_of).collect(),
        _ => String::new(),
    }
}

#[test]
fn keyed_object_array_state_map_with_div_and_payload_reducer_toggles_active_class() {
    let source = r#"
"use client";
import { useState, useReducer } from "react";
type Props = {};
function reducer(state: string, action: { type: string; id?: string }) {
  switch (action.type) {
    case "select":
      return action.id;
    case "clear":
      return "";
  }
  return state;
}
export function LayerList(props: Props) {
  const [selected, dispatch] = useReducer(reducer, "node-1");
  const [items, setItems] = useState([
    { id: "node-1", label: "Header", count: 2, visible: true },
    { id: "node-2", label: "Canvas", count: 5, visible: false },
  ]);
  return (
    <div className="list">
      {items.map(item => (
        <div
          key={item.id}
          className={selected === item.id ? "active" : ""}
          data-visible={item.visible}
          onClick={() => dispatch({ type: "select", id: item.id })}
        >
          {item.label} ({item.count})
        </div>
      ))}
    </div>
  );
}
"#;
    let component = meari::parse(source, Language::Tsx).unwrap();
    let rust = meari::emit(&component, Language::Rust).unwrap();
    let from_rust = meari::parse(&rust.code, Language::Rust).unwrap();
    assert!(component.semantic_eq(&from_rust));

    let mut program = StateProgram::mount(component, "layer-list".into(), 1).unwrap();
    let first = program.project().unwrap();
    let NodeKind::Element { children, .. } = &first.component.root.kind else {
        panic!("expected root div");
    };
    assert_eq!(children.len(), 2);
    assert_eq!(class_of(&children[0]), Some("active"));
    assert_eq!(class_of(&children[1]), None);
    assert_eq!(text_of(&children[0]), "Header (2)");
    assert_eq!(text_of(&children[1]), "Canvas (5)");

    let select_second = first.events["0/1"].clone();
    let updated = program.dispatch(&select_second).unwrap();
    assert_eq!(
        program.snapshot().unwrap().values["selected"],
        StateValue::String("node-2".into())
    );
    let NodeKind::Element { children, .. } = &updated.component.root.kind else {
        panic!("expected root div");
    };
    assert_eq!(class_of(&children[0]), None);
    assert_eq!(class_of(&children[1]), Some("active"));
}

#[test]
fn static_object_array_map_and_template_classname_work_with_state_setter() {
    let source = r#"
"use client";
import { useState } from "react";
type Props = {};
export function TabsDemo(props: Props) {
  const [selected, setSelected] = useState("a");
  return (
    <nav>
      {[
        { id: "a", label: "One", badge: 1, enabled: true },
        { id: "b", label: "Two", badge: 2, enabled: false },
      ].map(item => (
        <button
          key={item.id}
          className={`tab ${selected === item.id ? "active" : "idle"}`}
          disabled={!item.enabled}
          onClick={() => setSelected(item.id)}
        >
          {item.label}:{item.badge}
        </button>
      ))}
    </nav>
  );
}
"#;
    let component = meari::parse(source, Language::Tsx).unwrap();
    let mut program = StateProgram::mount(component, "tabs-demo".into(), 1).unwrap();
    let first = program.project().unwrap();
    let NodeKind::Element { children, .. } = &first.component.root.kind else {
        panic!();
    };
    assert_eq!(class_of(&children[0]), Some("tab active"));
    assert_eq!(class_of(&children[1]), Some("tab idle"));
    assert_eq!(text_of(&children[0]), "One:1");
    assert_eq!(text_of(&children[1]), "Two:2");

    let click_b = first.events["0/1"].clone();
    let second = program.dispatch(&click_b).unwrap();
    let NodeKind::Element { children, .. } = &second.component.root.kind else {
        panic!();
    };
    assert_eq!(class_of(&children[0]), Some("tab idle"));
    assert_eq!(class_of(&children[1]), Some("tab active"));
}

#[test]
fn prop_object_array_map_binds_conditional_active_class() {
    let source = r#"
type Props = {
  selected: string;
  items: Array<{ id: string; label: string; active: boolean }>;
};
export function PropList(props: Props) {
  return (
    <ul>
      {props.items.map(item => (
        <li
          key={item.id}
          className={props.selected === item.id ? "selected" : "normal"}
          data-active={item.active}
        >
          {item.label}
        </li>
      ))}
    </ul>
  );
}
"#;
    let component = meari::parse(source, Language::Tsx).unwrap();
    let schema = vec![
        Prop {
            name: "id".into(),
            kind: PropType::String,
        },
        Prop {
            name: "label".into(),
            kind: PropType::String,
        },
        Prop {
            name: "active".into(),
            kind: PropType::Bool,
        },
    ];
    let row = |id: &str, label: &str, active: bool| {
        Value::Record(
            RecordValue::new(
                schema.clone(),
                BTreeMap::from([
                    ("id".into(), Value::String(id.into())),
                    ("label".into(), Value::String(label.into())),
                    ("active".into(), Value::Bool(active)),
                ]),
            )
            .unwrap(),
        )
    };
    let bound = binding::bind(
        &component,
        &BTreeMap::from([
            ("selected".into(), Value::String("r2".into())),
            (
                "items".into(),
                Value::Array(ArrayValue {
                    element: PropType::Record(schema.clone()),
                    items: vec![row("r1", "Alpha", true), row("r2", "Beta", false)],
                }),
            ),
        ]),
    )
    .unwrap();
    let NodeKind::Element { children, .. } = &bound.root.kind else {
        panic!();
    };
    assert_eq!(class_of(&children[0]), Some("normal"));
    assert_eq!(class_of(&children[1]), Some("selected"));
    assert_eq!(text_of(&children[1]), "Beta");
}

#[test]
fn payload_use_reducer_handles_if_switch_and_ternary_scalar_payloads() {
    let source = r#"
"use client";
import { useReducer } from "react";
type Props = {};
function counter(state: number, action: { type: string; by?: number; value?: number; reset?: boolean }) {
  if (action.type === "add") {
    return state + action.by;
  }
  switch (action.type) {
    case "set":
      return action.value;
    case "maybeReset":
      return action.reset ? 0 : state + 1;
  }
  return state;
}
export function Counter(props: Props) {
  const [count, dispatch] = useReducer(counter, 10);
  return (
    <div>
      <button onClick={() => dispatch({ type: "add", by: 5 })}>+5</button>
      <button onClick={() => dispatch({ type: "set", value: 42 })}>42</button>
      <button onClick={() => dispatch({ type: "maybeReset", reset: true })}>Reset</button>
      <button onClick={() => dispatch({ type: "maybeReset", reset: false })}>Inc</button>
      <span>{count}</span>
    </div>
  );
}
"#;
    let component = meari::parse(source, Language::Tsx).unwrap();
    let rust = meari::emit(&component, Language::Rust).unwrap();
    assert!(component.semantic_eq(&meari::parse(&rust.code, Language::Rust).unwrap()));

    let mut program = StateProgram::mount(component, "counter".into(), 1).unwrap();
    let proj = program.project().unwrap();
    program.dispatch(&proj.events["0/0"]).unwrap();
    assert_eq!(
        program.snapshot().unwrap().values["count"],
        StateValue::Number(serde_json::Number::from_f64(15.0).unwrap())
    );
    program.dispatch(&proj.events["0/1"]).unwrap();
    assert_eq!(
        program.snapshot().unwrap().values["count"],
        StateValue::Number(serde_json::Number::from_f64(42.0).unwrap())
    );
    program.dispatch(&proj.events["0/3"]).unwrap();
    assert_eq!(
        program.snapshot().unwrap().values["count"],
        StateValue::Number(serde_json::Number::from_f64(43.0).unwrap())
    );
    program.dispatch(&proj.events["0/2"]).unwrap();
    assert_eq!(
        program.snapshot().unwrap().values["count"],
        StateValue::Number(serde_json::Number::from_f64(0.0).unwrap())
    );
}

#[test]
fn direct_reducer_spec_and_dispatch_payload_roundtrip_and_execute() {
    let reducer = ReducerSpec {
        name: "selected".into(),
        dispatch: "dispatch".into(),
        initial: StateValue::String("none".into()),
        branches: vec![ReducerBranch {
            action_type: "select".into(),
            payload_fields: vec![ReducerPayloadField {
                name: "id".into(),
                kind: StateType::String,
            }],
            next_state: Expression {
                span: Span::default(),
                kind: Kind::Field {
                    target: Box::new(Expression {
                        span: Span::default(),
                        kind: Kind::State("action".into()),
                    }),
                    key: "id".into(),
                },
            },
            span: Span::default(),
        }],
        span: Span::default(),
    };
    let payload = ReducerActionPayload {
        action_type: "select".into(),
        fields: BTreeMap::from([("id".into(), StateValue::String("node-7".into()))]),
    };
    let component = Component {
        hook_order: Vec::new(),
        states: Vec::new(),
        refs: Vec::new(),
        contexts: Vec::new(),
        reducers: vec![reducer],
        effects: Vec::new(),
        memos: Vec::new(),
        callbacks: Vec::new(),
        custom_hooks: Vec::new(),
        forward_refs: Vec::new(),
        error_boundaries: Vec::new(),
        client: true,
        name: "ReducerDirect".into(),
        props: Vec::new(),
        root: Node {
            kind: NodeKind::Element {
                tag: "button".into(),
                attributes: vec![Attribute {
                    name: "onClick".into(),
                    value: Value::Event(StateEvent {
                        setter: "dispatch".into(),
                        update: StateUpdate::DispatchPayload(payload),
                    }),
                }],
                children: vec![Node {
                    kind: NodeKind::Text(Value::String("Select".into())),
                    span: Span::default(),
                }],
            },
            span: Span::default(),
        },
    };
    let rust = meari::emit(&component, Language::Rust).unwrap();
    let restored = meari::parse(&rust.code, Language::Rust).unwrap();
    assert!(component.semantic_eq(&restored));

    let mut program = StateProgram::mount(restored, "reducer-direct".into(), 1).unwrap();
    let proj = program.project().unwrap();
    program.dispatch(&proj.events["0"]).unwrap();
    assert_eq!(
        program.snapshot().unwrap().values["selected"],
        StateValue::String("node-7".into())
    );
}

#[test]
fn unsupported_map_and_reducer_expressions_emit_diagnostics_with_spans() {
    let cases = [
        // Missing payload field in dispatch
        r#"
import { useReducer } from "react";
type Props = {};
function r(s: number, a: { type: string; by?: number }) { return a.type === "add" ? s + a.by : s; }
export function Bad(props: Props) {
  const [n, d] = useReducer(r, 0);
  return <button onClick={() => d({ type: "add" })}>{n}</button>;
}
"#,
        // Dynamic expression in dispatch payload
        r#"
import { useReducer } from "react";
type Props = {};
function r(s: number, a: { type: string; by?: number }) { return a.type === "add" ? s + a.by : s; }
export function Bad(props: Props) {
  const [n, d] = useReducer(r, 0);
  return <button onClick={() => d({ type: "add", by: Math.random() })}>{n}</button>;
}
"#,
        // Dynamic action object
        r#"
import { useReducer } from "react";
type Props = {};
function r(s: number, a: { type: string }) { return s; }
export function Bad(props: Props) {
  const [n, d] = useReducer(r, 0);
  return <button onClick={() => d(makeAction())}>{n}</button>;
}
"#,
        // Non-string branch in conditional className
        r#"
import { useState } from "react";
type Props = {};
export function Bad(props: Props) {
  const [on, setOn] = useState(true);
  return <div className={on ? computeClass() : ""} />;
}
"#,
        // Loose equality in conditional className
        r#"
import { useState } from "react";
type Props = {};
export function Bad(props: Props) {
  const [id, setId] = useState("a");
  return <div className={id == "a" ? "yes" : "no"} />;
}
"#,
        // Duplicate key in static object array map
        r#"
type Props = {};
export function Bad(props: Props) {
  return <div>{[{ id: "a", label: "One" }, { id: "a", label: "Two" }].map(i => <span key={i.id}>{i.label}</span>)}</div>;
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
