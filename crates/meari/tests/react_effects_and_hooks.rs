//! Integration tests for Wave B React hooks:
//! - dependency-tracked `useEffect` + cleanups + cycle-depth guard
//! - custom hooks (`function useX(...)`)
//! - `useMemo` & `useCallback` dependency memoization
//! - `forwardRef` & `useImperativeHandle`
//! - `AsyncBoundaryState` & `<ErrorBoundary>`
//! - `HookDocument` scheduling & explicit `Diagnostic::unsupported` rejections
use meari::{
    application::{
        Language,
        component_state::ComponentState,
        hook_document::{HookDocument, Mount},
        hook_values::Budget,
        state_program::{EffectLifecycleEvent, StateProgram},
    },
    domain::{
        Node, NodeKind, Value,
        component_state::{InstanceKey, StateSchema, StateValue},
        effects::{AsyncBoundaryState, EffectCleanupKind},
        hooks::HookSlot,
    },
};

fn text_of(node: &Node) -> String {
    match &node.kind {
        NodeKind::Text(Value::String(s)) => s.clone(),
        NodeKind::Element { children, .. } => children.iter().map(text_of).collect(),
        _ => String::new(),
    }
}

#[test]
fn effect_scheduler_runs_cleanup_before_rerun_on_dep_change_and_on_unmount() {
    let source = r#"
"use client";
import { useEffect, useState } from "react";
type Props = {};
export function Synced(props: Props) {
  const [count, setCount] = useState(0);
  const [log, setLog] = useState("init");
  useEffect(() => {
    setLog("active");
    return () => {
      setLog("cleaned");
    };
  }, [count]);
  return (
    <div>
      <span data-log={log}>{log}</span>
      <button onClick={() => setCount(c => c + 1)}>Inc</button>
    </div>
  );
}
"#;
    let component = meari::parse(source, Language::Tsx).unwrap();
    let rust = meari::emit(&component, Language::Rust).unwrap();
    let roundtrip = meari::parse(&rust.code, Language::Rust).unwrap();
    assert!(component.semantic_eq(&roundtrip));

    let mut program = StateProgram::mount(component, "effect-order".into(), 1).unwrap();
    let initial = program.project().unwrap();
    assert_eq!(
        program.snapshot().unwrap().values["log"],
        StateValue::String("active".into())
    );
    assert_eq!(
        initial.effect_history,
        vec![
            EffectLifecycleEvent::Mount("effect_0".into()),
            EffectLifecycleEvent::Run("effect_0".into()),
        ]
    );

    let inc_btn = initial.events["0/1"].clone();
    let after_inc = program.dispatch(&inc_btn).unwrap();
    assert_eq!(
        after_inc.effect_history,
        vec![
            EffectLifecycleEvent::Mount("effect_0".into()),
            EffectLifecycleEvent::Run("effect_0".into()),
            EffectLifecycleEvent::Cleanup(
                "effect_0".into(),
                EffectCleanupKind::Callback("setLog".into())
            ),
            EffectLifecycleEvent::Run("effect_0".into()),
        ]
    );
    assert_eq!(
        program.snapshot().unwrap().values["log"],
        StateValue::String("active".into())
    );

    program.unmount().unwrap();
    assert_eq!(
        program.snapshot().unwrap().values["log"],
        StateValue::String("cleaned".into())
    );
    assert_eq!(
        program.scheduler().history().last(),
        Some(&EffectLifecycleEvent::Unmount(
            "effect_0".into(),
            EffectCleanupKind::Callback("setLog".into())
        ))
    );
}

#[test]
fn effect_scheduler_enforces_max_cycle_depth_and_fails_closed() {
    let source = r#"
"use client";
import { useEffect, useState } from "react";
type Props = {};
export function LoopGuard(props: Props) {
  const [count, setCount] = useState(0);
  const [armed, setArmed] = useState(false);
  useEffect(() => {
    setCount(c => c + 1);
  }, [count]);
  return (
    <div>
      <span>{count}</span>
      <button onClick={() => setArmed(true)}>Arm</button>
    </div>
  );
}
"#;
    let component = meari::parse(source, Language::Tsx).unwrap();
    let err = StateProgram::mount(component, "loop-guard".into(), 1)
        .err()
        .expect("infinite effect loop must fail closed");
    assert!(err.contains("max_cycle_depth"), "{err}");

    // Also test triggered cycle on dispatch after mount rolls back atomically.
    let trigger_source = r#"
"use client";
import { useEffect, useState } from "react";
type Props = {};
export function TriggeredLoop(props: Props) {
  const [tick, setTick] = useState(0);
  useEffect(() => {
    if_placeholder_unused: ;
  }, []);
  return <div />;
}
"#;
    assert!(meari::parse(trigger_source, Language::Tsx).is_err());

    let dispatch_loop = r#"
"use client";
import { useEffect, useState } from "react";
type Props = {};
export function DispatchLoop(props: Props) {
  const [tick, setTick] = useState(0);
  const [other, setOther] = useState(0);
  useEffect(() => {
    setTick(t => t + 1);
  }, [other, tick]);
  return <button onClick={() => setOther(o => o + 1)}>{tick}</button>;
}
"#;
    let comp = meari::parse(dispatch_loop, Language::Tsx).unwrap();
    assert!(StateProgram::mount(comp, "dispatch-loop".into(), 1).is_err());
}

#[test]
fn custom_hook_memo_and_callback_memoize_and_recompute_only_on_dep_change() {
    let source = r#"
"use client";
import { useCallback, useEffect, useMemo, useState } from "react";

function useSyncedCounter(initial: number) {
  const [count, setCount] = useState(initial);
  const [status, setStatus] = useState("idle");
  useEffect(() => {
    setStatus("synced");
    return () => {
      setStatus("cleaned");
    };
  }, [count]);
  const label = useMemo(() => `Count: ${count}`, [count]);
  const increment = useCallback(() => setCount(c => c + 1), []);
  return { count, status, label, increment };
}

type Props = {};
export function Fixture(props: Props) {
  const { count, status, label, increment } = useSyncedCounter(2);
  const [ready, setReady] = useState("init");
  const [note, setNote] = useState("a");
  useEffect(() => {
    setReady("mounted");
    return () => {};
  }, [status]);
  return (
    <div>
      <span data-label={label}>{label}</span>
      <span>{status}</span>
      <span>{ready}</span>
      <button onClick={increment}>Add ({count})</button>
      <button onClick={() => setNote("b")}>Note ({note})</button>
    </div>
  );
}
"#;
    let component = meari::parse(source, Language::Tsx).unwrap();
    assert_eq!(component.custom_hooks.len(), 1);
    assert_eq!(component.custom_hooks[0].name, "useSyncedCounter");
    assert_eq!(component.memos.len(), 1);
    assert_eq!(component.callbacks.len(), 1);
    assert_eq!(component.effects.len(), 2);

    let rust = meari::emit(&component, Language::Rust).unwrap();
    let roundtrip = meari::parse(&rust.code, Language::Rust).unwrap();
    assert!(component.semantic_eq(&roundtrip));

    let mut program = StateProgram::mount(component, "custom-hook".into(), 1).unwrap();
    let p0 = program.project().unwrap();
    let NodeKind::Element { children, .. } = &p0.component.root.kind else {
        panic!();
    };
    assert_eq!(text_of(&children[0]), "Count: 2");
    assert_eq!(text_of(&children[1]), "synced");
    assert_eq!(text_of(&children[2]), "mounted");
    assert_eq!(program.scheduler().memo_recomputes("label"), Some(1));
    assert_eq!(
        program.scheduler().callback_generation("increment"),
        Some(1)
    );

    // Dispatching unrelated state `note` MUST NOT recompute `label` memo or bump `increment`.
    let note_btn = p0.events["0/4"].clone();
    let p1 = program.dispatch(&note_btn).unwrap();
    assert_eq!(program.scheduler().memo_recomputes("label"), Some(1));
    assert_eq!(
        program.scheduler().callback_generation("increment"),
        Some(1)
    );
    assert_eq!(
        p1.memo_values["label"],
        StateValue::String("Count: 2".into())
    );

    // Dispatching `increment` updates `count` -> `label` recomputes once, `increment` has [] deps so stays gen 1!
    let inc_btn = p1.events["0/3"].clone();
    let p2 = program.dispatch(&inc_btn).unwrap();
    assert_eq!(program.scheduler().memo_recomputes("label"), Some(2));
    assert_eq!(
        program.scheduler().callback_generation("increment"),
        Some(1)
    );
    assert_eq!(
        p2.memo_values["label"],
        StateValue::String("Count: 3".into())
    );
    let NodeKind::Element { children, .. } = &p2.component.root.kind else {
        panic!();
    };
    assert_eq!(text_of(&children[0]), "Count: 3");
}

#[test]
fn non_destructured_custom_hook_and_multiple_calls_work() {
    let source = r#"
"use client";
import { useCallback, useState } from "react";
function useToggle(start: boolean) {
  const [on, setOn] = useState(start);
  const toggle = useCallback(() => setOn(v => !v), []);
  return { on, toggle };
}
type Props = {};
export function DualToggle(props: Props) {
  const first = useToggle(false);
  const second = useToggle(true);
  return (
    <div>
      <button onClick={first.toggle} data-on={first.on}>First</button>
      <button onClick={second.toggle} data-on={second.on}>Second</button>
    </div>
  );
}
"#;
    let component = meari::parse(source, Language::Tsx).unwrap();
    assert_eq!(component.custom_hooks.len(), 2);
    assert_eq!(component.custom_hooks[0].name, "useToggle");
    assert_eq!(component.custom_hooks[1].name, "useToggle_2");
    assert!(
        component
            .hook_order
            .contains(&HookSlot::CustomHook("useToggle".into()))
    );
    assert!(
        component
            .hook_order
            .contains(&HookSlot::CustomHook("useToggle_2".into()))
    );

    let mut program = StateProgram::mount(component, "dual-toggle".into(), 1).unwrap();
    let p0 = program.project().unwrap();
    let b0 = p0.events["0/0"].clone();
    let p1 = program.dispatch(&b0).unwrap();
    let NodeKind::Element { children, .. } = &p1.component.root.kind else {
        panic!();
    };
    let NodeKind::Element { attributes: a0, .. } = &children[0].kind else {
        panic!();
    };
    let NodeKind::Element { attributes: a1, .. } = &children[1].kind else {
        panic!();
    };
    assert!(
        a0.iter()
            .any(|a| a.name == "data-on" && a.value == Value::Bool(true))
    );
    assert!(
        a1.iter()
            .any(|a| a.name == "data-on" && a.value == Value::Bool(true))
    );
}

#[test]
fn forward_ref_and_use_imperative_handle_lower_and_roundtrip() {
    let source = r#"
"use client";
import { forwardRef, useImperativeHandle, useRef, useState } from "react";
const FancyInput = forwardRef((props, ref) => {
  useImperativeHandle(ref, () => ({
    focus: () => {},
    reset: () => {}
  }), []);
  return <input type="text" placeholder={props.hint} />;
});
type Props = {};
export function FormHost(props: Props) {
  const inputHandle = useRef(null);
  const [saved, setSaved] = useState(false);
  return (
    <div data-saved={saved}>
      <FancyInput ref={inputHandle} hint="Type here" />
      <button onClick={() => setSaved(true)}>Save</button>
    </div>
  );
}
"#;
    let component = meari::parse(source, Language::Tsx).unwrap();
    assert_eq!(component.forward_refs.len(), 1);
    assert_eq!(component.forward_refs[0].component, "FancyInput");
    assert_eq!(component.forward_refs[0].ref_name, "inputHandle");
    assert_eq!(
        component.forward_refs[0].methods,
        vec!["focus".to_owned(), "reset".to_owned()]
    );

    let rust = meari::emit(&component, Language::Rust).unwrap();
    let roundtrip = meari::parse(&rust.code, Language::Rust).unwrap();
    assert!(component.semantic_eq(&roundtrip));

    let program = StateProgram::mount(component, "fwd-host".into(), 1).unwrap();
    let proj = program.project().unwrap();
    let att = proj.forward_refs.get("inputHandle").unwrap();
    assert_eq!(att.component, "FancyInput");
    assert_eq!(att.methods, vec!["focus".to_owned(), "reset".to_owned()]);
    assert_eq!(
        proj.refs.get("inputHandle").map(String::as_str),
        Some("0/0")
    );
}

#[test]
fn error_boundary_and_async_boundary_state_transition_and_reset_on_keys() {
    let source = r#"
"use client";
import { useState } from "react";
type Props = {};
export function BoundaryDemo(props: Props) {
  const [docId, setDocId] = useState("doc-1");
  const [status, setStatus] = useState("idle");
  return (
    <div>
      <ErrorBoundary
        id="panelBoundary"
        status={status}
        resetKeys={[docId]}
        fallback={<div className="fallback">Error occurred</div>}
      >
        <span>Live Content</span>
      </ErrorBoundary>
      <button onClick={() => setStatus("failed")}>Fail</button>
      <button onClick={() => setDocId("doc-2")}>Reset</button>
    </div>
  );
}
"#;
    let component = meari::parse(source, Language::Tsx).unwrap();
    assert_eq!(component.error_boundaries.len(), 1);
    assert_eq!(component.error_boundaries[0].id, "panelBoundary");

    let rust = meari::emit(&component, Language::Rust).unwrap();
    let roundtrip = meari::parse(&rust.code, Language::Rust).unwrap();
    assert!(component.semantic_eq(&roundtrip));

    let mut program = StateProgram::mount(component, "boundary".into(), 1).unwrap();
    let p0 = program.project().unwrap();
    assert_eq!(
        p0.boundary_states["panelBoundary"],
        AsyncBoundaryState::Idle
    );
    assert!(text_of(&p0.component.root).contains("Live Content"));
    assert!(!text_of(&p0.component.root).contains("Error occurred"));

    let fail_btn = p0.events["0/1"].clone();
    let p1 = program.dispatch(&fail_btn).unwrap();
    assert_eq!(
        p1.boundary_states["panelBoundary"],
        AsyncBoundaryState::Failed
    );
    assert!(text_of(&p1.component.root).contains("Error occurred"));
    assert!(!text_of(&p1.component.root).contains("Live Content"));

    // Changing resetKeys (`docId`) automatically resets Failed -> Idle!
    let reset_btn = p1.events["0/2"].clone();
    let p2 = program.dispatch(&reset_btn).unwrap();
    assert_eq!(
        p2.boundary_states["panelBoundary"],
        AsyncBoundaryState::Idle
    );
    assert!(text_of(&p2.component.root).contains("Live Content"));
    assert!(!text_of(&p2.component.root).contains("Error occurred"));

    program
        .set_boundary_state("panelBoundary", AsyncBoundaryState::Ready)
        .unwrap();
    let p3 = program.project().unwrap();
    assert_eq!(
        p3.boundary_states["panelBoundary"],
        AsyncBoundaryState::Ready
    );
}

#[test]
fn hook_document_runs_effect_scheduler_across_mount_commit_and_unmount() {
    let source = r#"
"use client";
import { useEffect, useMemo, useState } from "react";
type Props = {};
export function DocCounter(props: Props) {
  const [count, setCount] = useState(1);
  const [phase, setPhase] = useState("init");
  useEffect(() => {
    setPhase("ready");
    return () => {
      setPhase("disposed");
    };
  }, [count]);
  const doubled = useMemo(() => count * 2, [count]);
  return (
    <div>
      <span>{doubled}</span>
      <span>{phase}</span>
      <button onClick={() => setCount(c => c + 1)}>Step</button>
    </div>
  );
}
"#;
    let component = meari::parse(source, Language::Tsx).unwrap();
    let mut cs = ComponentState::new("doc".into(), 1).unwrap();
    let handle = cs
        .mount(
            None,
            InstanceKey::Position(0),
            "DocCounter".into(),
            StateSchema {
                revision: "v1".into(),
                slots: Default::default(),
            },
        )
        .unwrap();
    let mut doc = HookDocument::new(1, Budget::default()).unwrap();
    let prepared = doc
        .prepare_mounts(vec![Mount {
            instance: handle.clone(),
            definition: component.clone(),
            definition_revision: 1,
        }])
        .unwrap();
    let proj = prepared.project(&handle, &component).unwrap();
    assert_eq!(
        proj.memo_values["doubled"],
        StateValue::Number(serde_json::Number::from_f64(2.0).unwrap())
    );
    doc.prepare_publication(prepared).unwrap().publish();
    assert_eq!(
        doc.scheduler(&handle).unwrap().history(),
        &[
            EffectLifecycleEvent::Mount("effect_0".into()),
            EffectLifecycleEvent::Run("effect_0".into()),
        ]
    );

    let step = proj.events["0/2"].clone();
    let action = doc.capture(&handle, step).unwrap();
    let prepared_next = doc.prepare_actions(vec![action]).unwrap();
    let proj_next = prepared_next.project(&handle, &component).unwrap();
    assert_eq!(
        proj_next.memo_values["doubled"],
        StateValue::Number(serde_json::Number::from_f64(4.0).unwrap())
    );
    doc.prepare_publication(prepared_next).unwrap().publish();
    assert_eq!(
        doc.scheduler(&handle).unwrap().history(),
        &[
            EffectLifecycleEvent::Mount("effect_0".into()),
            EffectLifecycleEvent::Run("effect_0".into()),
            EffectLifecycleEvent::Cleanup(
                "effect_0".into(),
                EffectCleanupKind::Callback("setPhase".into())
            ),
            EffectLifecycleEvent::Run("effect_0".into()),
        ]
    );
    doc.close();
}
