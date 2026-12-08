//! Integration tests for `createContext` / `useContext` and `useRef`.
use meari::{
    application::{Language, state_program::StateProgram},
    domain::{Node, NodeKind, Value, hooks::HookSlot, ref_handle::RefKind},
};

fn text_of(node: &Node) -> String {
    match &node.kind {
        NodeKind::Text(Value::String(s)) => s.clone(),
        NodeKind::Element { children, .. } => children.iter().map(text_of).collect(),
        _ => String::new(),
    }
}

#[test]
fn context_provider_propagation_shadowing_and_reactive_state_work() {
    let source = r#"
"use client";
import { createContext, useContext, useState } from "react";
const ThemeContext = createContext("default");
function Badge() {
  const theme = useContext(ThemeContext);
  return <span data-theme={theme}>{theme}</span>;
}
type Props = {};
export function ContextApp(props: Props) {
  const [mode, setMode] = useState("dark");
  return (
    <div>
      <Badge />
      <ThemeContext.Provider value={mode}>
        <Badge />
        <ThemeContext.Provider value="high-contrast">
          <Badge />
        </ThemeContext.Provider>
      </ThemeContext.Provider>
      <button onClick={() => setMode("light")}>Toggle</button>
    </div>
  );
}
"#;
    let component = meari::parse(source, Language::Tsx).unwrap();
    let mut program = StateProgram::mount(component, "ctx-app".into(), 1).unwrap();
    let initial = program.project().unwrap();
    let NodeKind::Element { children, .. } = &initial.component.root.kind else {
        panic!();
    };
    assert_eq!(text_of(&children[0]), "default");
    assert_eq!(text_of(&children[1]), "dark");
    assert_eq!(text_of(&children[2]), "high-contrast");

    let toggle = initial.events["0/3"].clone();
    let updated = program.dispatch(&toggle).unwrap();
    let NodeKind::Element { children, .. } = &updated.component.root.kind else {
        panic!();
    };
    assert_eq!(text_of(&children[0]), "default");
    assert_eq!(text_of(&children[1]), "light");
    assert_eq!(text_of(&children[2]), "high-contrast");
}

#[test]
fn object_context_and_direct_use_context_roundtrip_through_rust() {
    let source = r#"
"use client";
import { createContext, useContext } from "react";
const UiContext = createContext({ theme: "dark", compact: true });
type Props = {};
export function DirectCtx(props: Props) {
  const ui = useContext(UiContext);
  return <div data-theme={ui.theme} data-compact={ui.compact}>{ui.theme}</div>;
}
"#;
    let component = meari::parse(source, Language::Tsx).unwrap();
    assert_eq!(component.contexts.len(), 1);
    assert_eq!(component.contexts[0].binding, "ui");
    assert_eq!(component.contexts[0].context, "UiContext");
    assert_eq!(component.hook_order, vec![HookSlot::Context("ui".into())]);
    assert_eq!(text_of(&component.root), "dark");

    let rust = meari::emit(&component, Language::Rust).unwrap();
    let parsed = meari::parse(&rust.code, Language::Rust).unwrap();
    assert!(component.semantic_eq(&parsed));
}

#[test]
fn use_ref_attaches_element_and_custom_paint_handles_and_roundtrips() {
    let source = r#"
"use client";
import { useRef, useState } from "react";
type Props = {};
export function SurfaceHost(props: Props) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const surfaceRef = useRef<HTMLCanvasElement>(null);
  const versionRef = useRef(1);
  const [ready, setReady] = useState(true);
  return (
    <div ref={scrollRef} data-ready={ready}>
      <canvas ref={surfaceRef} width="640" height="480" />
    </div>
  );
}
"#;
    let component = meari::parse(source, Language::Tsx).unwrap();
    assert_eq!(component.refs.len(), 3);
    assert_eq!(component.refs[0].name, "scrollRef");
    assert_eq!(component.refs[0].kind, RefKind::Element);
    assert_eq!(component.refs[1].name, "surfaceRef");
    assert_eq!(component.refs[1].kind, RefKind::CustomPaint);
    assert_eq!(component.refs[2].name, "versionRef");
    assert_eq!(component.refs[2].kind, RefKind::Value);

    let rust = meari::emit(&component, Language::Rust).unwrap();
    let from_rust = meari::parse(&rust.code, Language::Rust).unwrap();
    assert!(component.semantic_eq(&from_rust));

    let tsx = meari::emit(&component, Language::Tsx).unwrap();
    assert!(tsx.code.contains("useRef(null)"));
    assert!(tsx.code.contains("ref={surfaceRef}"));

    let program = StateProgram::mount(component, "surface-host".into(), 1).unwrap();
    let projected = program.project().unwrap();
    assert_eq!(
        projected.refs.get("scrollRef").map(String::as_str),
        Some("0")
    );
    assert_eq!(
        projected.refs.get("surfaceRef").map(String::as_str),
        Some("0/0")
    );
}

#[test]
fn invalid_context_and_ref_usages_fail_with_source_diagnostics() {
    let cases = [
        // Undeclared context in useContext
        r#"
import { useContext } from "react";
type Props = {};
export function Bad(props: Props) {
  const x = useContext(MissingCtx);
  return <div>{x}</div>;
}
"#,
        // Dynamic createContext default
        r#"
import { createContext, useContext } from "react";
const Ctx = createContext(compute());
type Props = {};
export function Bad(props: Props) {
  const x = useContext(Ctx);
  return <div>{x}</div>;
}
"#,
        // Provider without value prop
        r#"
import { createContext, useContext } from "react";
const Ctx = createContext("a");
function C() { const v = useContext(Ctx); return <span>{v}</span>; }
type Props = {};
export function Bad(props: Props) {
  return <Ctx.Provider><C /></Ctx.Provider>;
}
"#,
        // Legacy Consumer rejected
        r#"
import { createContext } from "react";
const Ctx = createContext("a");
type Props = {};
export function Bad(props: Props) {
  return <Ctx.Consumer />;
}
"#,
        // Undeclared ref handle
        r#"
type Props = {};
export function Bad(props: Props) {
  return <div ref={unknownRef} />;
}
"#,
        // Callback ref rejected
        r#"
import { useRef } from "react";
type Props = {};
export function Bad(props: Props) {
  const r = useRef(null);
  return <div ref={el => assign(el)} />;
}
"#,
        // Duplicate ref attachment rejected
        r#"
import { useRef } from "react";
type Props = {};
export function Bad(props: Props) {
  const r = useRef(null);
  return <div><span ref={r} /><span ref={r} /></div>;
}
"#,
        // Dynamic useRef initializer rejected
        r#"
import { useRef } from "react";
type Props = {};
export function Bad(props: Props) {
  const r = useRef(Date.now());
  return <div />;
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
