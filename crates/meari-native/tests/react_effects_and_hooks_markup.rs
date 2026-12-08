//! Integration tests for persistent native DOM markup projection of Wave B React hooks.
use meari::{
    application::{Language, dom, state_program::StateProgram},
    domain::effects::AsyncBoundaryState,
};
use meari_native::{application::markup, domain::widgets::Session};

#[test]
fn custom_hook_effect_memo_forward_ref_and_error_boundary_project_to_native_markup() {
    let source = r#"
"use client";
import { forwardRef, useCallback, useEffect, useImperativeHandle, useMemo, useRef, useState } from "react";

function useCounterSummary(initial: number) {
  const [count, setCount] = useState(initial);
  const [phase, setPhase] = useState("idle");
  useEffect(() => {
    setPhase("mounted");
    return () => {
      setPhase("unmounted");
    };
  }, [count]);
  const summary = useMemo(() => `Count=${count}`, [count]);
  const increment = useCallback(() => setCount(c => c + 1), []);
  return { count, phase, summary, increment };
}

const FancyPanel = forwardRef((props, ref) => {
  useImperativeHandle(ref, () => ({
    focus: () => {},
    reset: () => {}
  }), []);
  return <div className="panel" data-title={props.title}>Panel</div>;
});

type Props = {};
export function WorkspaceShell(props: Props) {
  const panelRef = useRef(null);
  const { count, phase, summary, increment } = useCounterSummary(1);
  const [boundaryStatus, setBoundaryStatus] = useState("ready");
  return (
    <div className="p-2">
      <FancyPanel ref={panelRef} title="Inspector" />
      <span data-phase={phase}>{summary}</span>
      <ErrorBoundary
        id="mainBoundary"
        status={boundaryStatus}
        fallback={<div className="error-fallback">Boundary Tripped</div>}
      >
        <span className="ok-child">Healthy</span>
      </ErrorBoundary>
      <button onClick={increment}>Inc ({count})</button>
      <button onClick={() => setBoundaryStatus("failed")}>Trip</button>
    </div>
  );
}
"#;
    let component = meari::parse(source, Language::Tsx).unwrap();
    let mut program = StateProgram::mount(component, "native-hooks".into(), 1).unwrap();

    // Initial committed frame after mount effects
    let proj0 = program.project().unwrap();
    let web_dom0 = dom::prepare(&proj0.component).unwrap();
    assert!(matches!(web_dom0, dom::DomNode::Element { .. }));

    let session0 = Session::from_tree(&proj0.component.root).unwrap();
    let out0 = markup::build(&proj0.component, &session0).unwrap();
    assert!(out0.html.contains("Count=1"));
    assert!(out0.html.contains("data-phase=\"mounted\""));
    assert!(out0.html.contains("Healthy"));
    assert!(!out0.html.contains("Boundary Tripped"));
    assert!(!out0.html.contains("data-meari-hook-runtime"));
    assert!(!out0.html.contains("data-meari-memo-bind"));
    assert!(!out0.html.contains("data-meari-forward-ref"));
    assert!(!out0.html.contains("data-meari-error-boundary"));
    assert_eq!(out0.refs.get("panelRef").map(String::as_str), Some("0/0"));
    let fwd = out0.forward_refs.get("panelRef").unwrap();
    assert_eq!(fwd.component, "FancyPanel");
    assert_eq!(fwd.methods, vec!["focus".to_owned(), "reset".to_owned()]);

    // Increment via useCallback -> memo updates to Count=2
    let inc_btn = proj0.events["0/3"].clone();
    let proj1 = program.dispatch(&inc_btn).unwrap();
    let session1 = Session::from_tree(&proj1.component.root).unwrap();
    let out1 = markup::build(&proj1.component, &session1).unwrap();
    assert!(out1.html.contains("Count=2"));

    // Trip ErrorBoundary -> renders fallback in persistent native markup
    let trip_btn = proj1.events["0/4"].clone();
    let proj2 = program.dispatch(&trip_btn).unwrap();
    assert_eq!(
        proj2.boundary_states["mainBoundary"],
        AsyncBoundaryState::Failed
    );
    let session2 = Session::from_tree(&proj2.component.root).unwrap();
    let out2 = markup::build(&proj2.component, &session2).unwrap();
    assert!(out2.html.contains("Boundary Tripped"));
    assert!(!out2.html.contains("Healthy"));
    assert!(out2.html.contains("data-boundary-state=\"failed\""));
}
