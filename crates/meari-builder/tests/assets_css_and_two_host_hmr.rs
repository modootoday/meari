//! Integration tests for asset/CSS/module graph bundling and two-host Native+Web synchronized HMR.
use meari::{
    application::builder::BuildInputs,
    domain::{
        build::{BuildPath, ContentHash, InputRole},
        component_state::StateValue,
        input_event::InputPayload,
    },
};
use meari_builder::application::{
    graph_resolver,
    hmr_session::TwoHostHmrDriver,
    project::{ProjectFile, ProjectRequest},
};
use meari_native::domain::widgets::Action;
use std::collections::{BTreeMap, BTreeSet};

fn path(value: &str) -> BuildPath {
    value.to_owned().try_into().unwrap()
}

struct MemInputs(BTreeMap<BuildPath, Vec<u8>>);
impl BuildInputs for MemInputs {
    fn read(&self, name: &BuildPath) -> Result<Vec<u8>, String> {
        self.0
            .get(name)
            .cloned()
            .ok_or_else(|| format!("missing input: {}", name.as_str()))
    }
}

fn make_request(files: Vec<(&str, InputRole)>, entry: &str) -> ProjectRequest {
    ProjectRequest {
        entry: path(entry),
        configuration: path("app.json"),
        files: files
            .into_iter()
            .map(|(name, role)| {
                (
                    path(name),
                    ProjectFile {
                        role: role.clone(),
                        dependencies: BTreeSet::new(),
                        license: matches!(
                            role,
                            InputRole::Icon | InputRole::Image | InputRole::Font
                        )
                        .then(|| "MIT".into()),
                    },
                )
            })
            .collect(),
    }
}

#[test]
fn graph_resolver_traces_tsx_modules_css_imports_and_asset_manifests() {
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><path fill="#ff0000" d="M0 0h16v16H0z"/></svg>"##;
    let png = br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><path fill="#00ff00" d="M0 0h16v16H0z"/></svg>"##;
    let req = make_request(
        vec![
            ("src/entry.tsx", InputRole::Component),
            ("src/badge.tsx", InputRole::Component),
            ("app.json", InputRole::Runtime),
            ("styles/app.css", InputRole::Stylesheet),
            ("styles/tokens.css", InputRole::Stylesheet),
            ("assets/logo.svg", InputRole::Icon),
            ("assets/hero.svg", InputRole::Image),
        ],
        "src/entry.tsx",
    );
    let inputs = MemInputs(BTreeMap::from([
        (
            path("src/entry.tsx"),
            br#"import { Badge } from './badge'; type Props = {}; export function Entry(props: Props) { return <main><Badge /><img src="../assets/hero.svg" alt="Hero" width="16" height="16" /></main>; }"#.to_vec(),
        ),
        (
            path("src/badge.tsx"),
            br#"type Props = {}; export function Badge(props: Props) { return <span className="badge">OK</span>; }"#.to_vec(),
        ),
        (
            path("app.json"),
            serde_json::to_vec(&serde_json::json!({
                "language": "tsx",
                "title": "Graph Bundler",
                "native_viewport": { "width": 320, "height": 240, "dark": false },
                "props": {},
                "stylesheet": { "mode": "css", "entry": "styles/app.css", "bridge_theme": false }
            }))
            .unwrap(),
        ),
        (
            path("styles/app.css"),
            br#"@import "./tokens.css"; main { background-image: url('../assets/logo.svg'); }"#.to_vec(),
        ),
        (
            path("styles/tokens.css"),
            br#".badge { color: rgb(255, 0, 0); }"#.to_vec(),
        ),
        (path("assets/logo.svg"), svg.to_vec()),
        (path("assets/hero.svg"), png.to_vec()),
    ]));

    let resolved = graph_resolver::resolve_project_graph(&req, &inputs).unwrap();
    let entry_deps = &resolved.loaded.graph.files[&path("src/entry.tsx")].dependencies;
    assert!(entry_deps.contains(&path("src/badge.tsx")));
    assert!(entry_deps.contains(&path("assets/hero.svg")));
    assert!(entry_deps.contains(&path("app.json")));
    assert!(entry_deps.contains(&path("styles/app.css")));

    let style_deps = &resolved.loaded.graph.files[&path("styles/app.css")].dependencies;
    assert!(style_deps.contains(&path("styles/tokens.css")));
    assert!(style_deps.contains(&path("assets/logo.svg")));

    let manifest = resolved.bundle_manifest("main{color:red}").unwrap();
    assert_eq!(
        manifest.modules,
        vec![path("src/badge.tsx"), path("src/entry.tsx")]
    );
    assert_eq!(
        manifest.stylesheets,
        vec![path("styles/app.css"), path("styles/tokens.css")]
    );
    assert!(manifest.asset_manifest_hash.is_some());
    assert_eq!(
        manifest.asset_url_map[&path("assets/logo.svg")],
        format!("/assets/{}.svg", ContentHash::of(svg).as_str())
    );
}

#[test]
fn two_host_hmr_driver_hot_swaps_css_commits_revisions_and_rolls_back_on_host_rejection() {
    let original_tsx = r#"
"use client";
import { useState } from "react";
type Props = {};
export function CounterApp(props: Props) {
  const [count, setCount] = useState(0);
  const [draft, setDraft] = useState("init");
  return (
    <main>
      <p id="status">{count}</p>
      <button id="inc" onClick={() => setCount(n => n + 1)}>Inc</button>
      <input id="draft" value={draft} onChange={e => setDraft(e.currentTarget.value)} />
    </main>
  );
}
"#;
    let req = make_request(
        vec![
            ("counter.tsx", InputRole::Component),
            ("app.json", InputRole::Runtime),
            ("styles.css", InputRole::Stylesheet),
        ],
        "counter.tsx",
    );
    let mut files = BTreeMap::from([
        (path("counter.tsx"), original_tsx.as_bytes().to_vec()),
        (
            path("app.json"),
            serde_json::to_vec(&serde_json::json!({
                "language": "tsx",
                "title": "Two Host HMR",
                "native_viewport": { "width": 320, "height": 240, "dark": false },
                "props": {},
                "stylesheet": { "mode": "css", "entry": "styles.css", "bridge_theme": false }
            }))
            .unwrap(),
        ),
        (
            path("styles.css"),
            b"main { background: rgb(240, 240, 240); width: 320px; height: 240px; }".to_vec(),
        ),
    ]);

    let session_id = ContentHash::of(b"two-host-driver-session");
    let mut driver = TwoHostHmrDriver::mount_project(
        &req,
        &MemInputs(files.clone()),
        session_id,
        "x86_64-pc-windows-msvc",
    )
    .unwrap();
    assert_eq!(driver.published_generation(), 1);

    // Mutate state & typed controlled input on the live Native InteractiveDocument.
    let btn_path = driver
        .native
        .document()
        .elements()
        .iter()
        .find(|e| e.id == "inc")
        .unwrap()
        .path
        .clone();
    let input_path = driver
        .native
        .document()
        .elements()
        .iter()
        .find(|e| e.id == "draft")
        .unwrap()
        .path
        .clone();
    driver
        .native
        .document_mut()
        .dispatch(Action::Activate {
            path: btn_path.clone(),
        })
        .unwrap();
    driver
        .native
        .document_mut()
        .dispatch_source_input(&input_path, &InputPayload::Text("preserved draft".into()))
        .unwrap();
    let baseline_frame = driver
        .native
        .document_mut()
        .render_application_frame()
        .unwrap();

    // 1. CSS hot-swap without remounting component or losing state/input!
    let next_css = "main { background: rgb(16, 48, 128); width: 320px; height: 240px; }";
    files.insert(path("styles.css"), next_css.as_bytes().to_vec());
    let css_swap = driver
        .hot_swap_project_css(&req, &MemInputs(files.clone()))
        .unwrap();
    assert_eq!(css_swap.css_revision, 1);
    assert_eq!(css_swap.published_generation, 1);
    assert_ne!(css_swap.native_ack.frame_hash, baseline_frame.frame_hash);
    assert_eq!(css_swap.native_ack.css_hash, css_swap.web_ack.css_hash);
    assert_eq!(
        driver.native.document().component_state().unwrap().values["count"],
        StateValue::Number(serde_json::Number::from_f64(1.0).unwrap())
    );
    assert_eq!(
        driver.native.document().component_state().unwrap().values["draft"],
        StateValue::String("preserved draft".into())
    );

    // 2. Coordinated two-host revision gen 2 preserves state & advances both frame ACKs.
    let gen2_tsx = original_tsx.replace("n + 1", "n + 10");
    files.insert(path("counter.tsx"), gen2_tsx.as_bytes().to_vec());
    let commit2 = driver
        .update_project(&req, &MemInputs(files.clone()))
        .unwrap();
    assert_eq!(commit2.published_generation, 2);
    assert_eq!(commit2.native_ack.stamp.generation, 2);
    assert_eq!(commit2.web_ack.stamp.generation, 2);
    assert_eq!(
        commit2.native_ack.source_schema,
        commit2.web_ack.source_schema
    );

    driver
        .native
        .document_mut()
        .dispatch(Action::Activate {
            path: btn_path.clone(),
        })
        .unwrap();
    assert_eq!(
        driver.native.document().component_state().unwrap().values["count"],
        StateValue::Number(serde_json::Number::from_f64(11.0).unwrap())
    );

    // 3. Reject Web ACK on gen 3 -> atomic rollback on BOTH Native and Web to gen 2!
    let gen3_tsx = original_tsx.replace("n + 1", "n + 100");
    files.insert(path("counter.tsx"), gen3_tsx.as_bytes().to_vec());
    driver.web.inject_ack_failure("simulated web frame reject");
    assert!(
        driver
            .update_project(&req, &MemInputs(files.clone()))
            .is_err()
    );
    assert_eq!(driver.published_generation(), 2);
    let native_frame_after_rb = driver
        .native
        .document_mut()
        .render_application_frame()
        .unwrap();
    assert_eq!(native_frame_after_rb.stamp.generation, 2);
    assert_eq!(
        driver.web.wire_log().last().map(|m| matches!(
            m,
            meari_builder::infrastructure::hmr_transport::HmrWireMessage::Rollback { .. }
        )),
        Some(true)
    );
    assert_eq!(
        driver.native.document().component_state().unwrap().values["draft"],
        StateValue::String("preserved draft".into())
    );

    // 4. Reject Native ACK on retry -> atomic rollback preserves gen 2 on both hosts.
    driver
        .native
        .inject_ack_failure("simulated native raster error");
    assert!(
        driver
            .update_project(&req, &MemInputs(files.clone()))
            .is_err()
    );
    assert_eq!(driver.published_generation(), 2);
    assert_eq!(
        driver
            .native
            .document_mut()
            .render_application_frame()
            .unwrap()
            .stamp
            .generation,
        2
    );

    // 5. Retry succeeds cleanly at generation 5 (never replaying rolled-back generations 3/4) once transient host errors clear!
    let commit3 = driver.update_project(&req, &MemInputs(files)).unwrap();
    assert_eq!(commit3.published_generation, 5);
    driver
        .native
        .document_mut()
        .dispatch(Action::Activate { path: btn_path })
        .unwrap();
    assert_eq!(
        driver.native.document().component_state().unwrap().values["count"],
        StateValue::Number(serde_json::Number::from_f64(111.0).unwrap())
    );
}

#[test]
fn module_graph_two_host_hmr_supports_css_hot_swap_and_rejects_css_import_cycles() {
    let req = make_request(
        vec![
            ("view.tsx", InputRole::Component),
            ("counter.tsx", InputRole::Component),
            ("app.json", InputRole::Runtime),
            ("styles/app.css", InputRole::Stylesheet),
            ("styles/b.css", InputRole::Stylesheet),
        ],
        "view.tsx",
    );
    let mut files = BTreeMap::from([
        (
            path("view.tsx"),
            b"import { Counter } from './counter'; type Props = {}; export function View(props: Props) { return <main><Counter /></main>; }".to_vec(),
        ),
        (
            path("counter.tsx"),
            b"import { useState } from 'react'; type Props = {}; export function Counter(props: Props) { const [n, setN] = useState(0); return <button onClick={() => setN(v => v + 1)}>{n}</button>; }".to_vec(),
        ),
        (
            path("app.json"),
            serde_json::to_vec(&serde_json::json!({
                "language": "tsx",
                "title": "Module Two Host",
                "native_viewport": { "width": 320, "height": 240, "dark": false },
                "props": {},
                "stylesheet": { "mode": "css", "entry": "styles/app.css", "bridge_theme": false }
            }))
            .unwrap(),
        ),
        (
            path("styles/app.css"),
            b"@import './b.css'; main { padding: 8px; }".to_vec(),
        ),
        (
            path("styles/b.css"),
            b"button { color: rgb(10, 20, 30); }".to_vec(),
        ),
    ]);

    let mut driver = TwoHostHmrDriver::mount_project(
        &req,
        &MemInputs(files.clone()),
        ContentHash::of(b"mod-hmr"),
        "x86_64-pc-windows-msvc",
    )
    .unwrap();
    assert_eq!(driver.published_generation(), 1);

    // Module-graph CSS hot-swap works & Web rejection rolls back Native CSS atomically.
    files.insert(
        path("styles/b.css"),
        b"button { color: rgb(200, 30, 40); }".to_vec(),
    );
    driver.web.inject_css_swap_failure("web css reject");
    assert!(
        driver
            .hot_swap_project_css(&req, &MemInputs(files.clone()))
            .is_err()
    );
    assert_eq!(driver.css_revision(), 0);
    assert!(driver.native.css().contains("rgb(10, 20, 30)"));

    let swap = driver
        .hot_swap_project_css(&req, &MemInputs(files.clone()))
        .unwrap();
    assert_eq!(swap.css_revision, 1);
    assert!(driver.native.css().contains("rgb(200, 30, 40)"));

    // CSS @import cycle is rejected cleanly by graph_resolver.
    files.insert(
        path("styles/b.css"),
        b"@import './app.css'; button { color: red; }".to_vec(),
    );
    assert!(graph_resolver::resolve_project_graph(&req, &MemInputs(files)).is_err());
}
