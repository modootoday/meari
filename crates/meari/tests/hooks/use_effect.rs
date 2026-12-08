//! `useEffect` mount-only folding, dependency tracking, cleanup handlers, and explicit rejections.
use meari::{
    application::{Language, state_program::StateProgram},
    domain::component_state::StateValue,
};

fn source(effect: &str) -> String {
    format!(
        "import {{ useEffect, useState }} from 'react';type Props={{}};\
         export function Demo(props:Props){{const [n,setN]=useState(0);\
         const [on,setOn]=useState(false);{effect}return <p data-on={{on}}>{{n}}</p>;}}"
    )
}

#[test]
fn mount_effect_setters_fold_into_the_committed_state_in_order() {
    let component = meari::parse(
        &source("useEffect(() => { setN(1); setN(n => n + 2); setOn(v => !v); }, []);"),
        Language::Tsx,
    )
    .unwrap();
    let value = |name: &str| {
        component
            .states
            .iter()
            .find(|state| state.name == name)
            .unwrap()
            .initial
            .clone()
    };
    assert_eq!(
        value("n"),
        StateValue::Number(serde_json::Number::from_f64(3.0).unwrap())
    );
    assert_eq!(value("on"), StateValue::Bool(true));
}

#[test]
fn dependency_tracked_effects_and_cleanups_parse_and_execute() {
    let dep_src = source("useEffect(() => { setOn(true); return () => setOn(false); }, [n]);");
    let component = meari::parse(&dep_src, Language::Tsx).unwrap();
    assert_eq!(component.effects.len(), 1);
    assert!(!component.effects[0].mount_only);

    let program = StateProgram::mount(component, "dep-demo".into(), 1).unwrap();
    assert_eq!(
        program.snapshot().unwrap().values["on"],
        StateValue::Bool(true)
    );

    let mount_cleanup_src = source("useEffect(() => { setN(1); return () => setN(0); }, []);");
    let mount_comp = meari::parse(&mount_cleanup_src, Language::Tsx).unwrap();
    assert_eq!(mount_comp.effects.len(), 1);
    assert!(mount_comp.effects[0].mount_only);
    let mut mount_prog = StateProgram::mount(mount_comp, "mount-cleanup".into(), 1).unwrap();
    assert_eq!(
        mount_prog.snapshot().unwrap().values["n"],
        StateValue::Number(serde_json::Number::from_f64(1.0).unwrap())
    );
    mount_prog.unmount().unwrap();
    assert_eq!(
        mount_prog.snapshot().unwrap().values["n"],
        StateValue::Number(serde_json::Number::from_f64(0.0).unwrap())
    );
}

#[test]
fn unsupported_effect_shapes_are_rejected_with_diagnostics() {
    for effect in [
        "useEffect(() => { setN(1); });",
        "useEffect(() => { setN('x'); }, []);",
        "useEffect(() => { console.log(n); }, []);",
        "useEffect(async () => { setN(1); }, []);",
        "useEffect(() => setN(1), []);",
        "useEffect(() => {}, []);",
        "",
    ] {
        let diag = meari::parse(&source(effect), Language::Tsx).unwrap_err();
        assert_eq!(diag.code, "unsupported", "accepted: {effect:?}");
    }
}

#[test]
fn unsupported_promises_try_catch_and_dynamic_hooks_fail_with_source_diagnostics() {
    let cases = [
        r#"
import { useState } from "react";
type Props = {};
export function Bad(props: Props) {
  const [x, setX] = useState(0);
  try { return <div>{x}</div>; } catch (e) { return <div />; }
}
"#,
        r#"
import { useEffect, useState } from "react";
type Props = {};
export function Bad(props: Props) {
  const [x, setX] = useState(0);
  useEffect(() => { fetch("/api"); }, [x]);
  return <div>{x}</div>;
}
"#,
        r#"
import { useEffect, useState } from "react";
type Props = {};
export function Bad(props: Props) {
  const [x, setX] = useState(0);
  useEffect(async () => { setX(1); }, [x]);
  return <div>{x}</div>;
}
"#,
        r#"
type Props = {};
export function Bad(props: Props) {
  return <div>{new Promise(() => {})}</div>;
}
"#,
        r#"
import { useMemo, useState } from "react";
type Props = {};
export function Bad(props: Props) {
  const [x, setX] = useState(1);
  const y = useMemo(() => x * 2);
  return <div>{y}</div>;
}
"#,
        r#"
import { useCallback } from "react";
type Props = {};
export function Bad(props: Props) {
  const fn = useCallback(() => console.log("hi"), []);
  return <button onClick={fn}>Click</button>;
}
"#,
        r#"
type Props = {};
export function Bad(props: Props) {
  return <ErrorBoundary><span>Ok</span></ErrorBoundary>;
}
"#,
        r#"
type Props = {};
export function Bad(props: Props) {
  return <ErrorBoundary status="exploded" fallback={<span>Err</span>}><span>Ok</span></ErrorBoundary>;
}
"#,
        r#"
import { forwardRef, useImperativeHandle } from "react";
type Props = {};
export const Bad = forwardRef((props: Props, ref) => {
  useImperativeHandle(ref, () => ({ run: () => fetch("/bad") }), []);
  return <div />;
});
"#,
        r#"
import { useEffect, useState } from "react";
type Props = {};
export function Bad(props: Props) {
  const [x, setX] = useState(0);
  useEffect(() => {
    const id = setTimeout(() => { setX(1); }, 100);
    return () => clearTimeout(id);
  }, [x]);
  return <div>{x}</div>;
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
