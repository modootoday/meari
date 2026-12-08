//! Integration tests for two-host synchronized HMR, CSS hot-swap, rollback, and bundle manifests.
use meari::{
    application::{
        Language,
        app_bundle::{AppBuildStamp, ApplicationDefinition},
        builder::{BuildBundle, BuildCoordinator, TargetBuildSpec},
        hmr::{
            HmrHostPort, HmrRevisionSource, HmrRollbackToken, HostFrameAck, HostRevisionPayload,
            NativeFrameAck, SynchronizedHmrSession, Target, WebFrameAck,
        },
        module_app_bundle::ModuleApplicationDefinition,
    },
    domain::{
        assets::{AssetDescriptor, AssetManifest},
        build::{
            BuildGraph, BuildManifest, BuildPath, BuildTarget, BuildToolchain, ContentHash,
            InputFile, InputRole, OutputFile, OutputRole, TargetKind,
        },
        viewport::Viewport,
    },
};
use std::collections::{BTreeMap, BTreeSet};

fn path(value: &str) -> BuildPath {
    value.to_owned().try_into().unwrap()
}

fn app_def(kind: TargetKind, generation: u64, delta: &str) -> ApplicationDefinition {
    let source = include_str!("../fixtures/state-counter.tsx")
        .replace("previous + 1", &format!("previous + {delta}"));
    ApplicationDefinition {
        component: meari::parse(&source, Language::Tsx).unwrap(),
        props: BTreeMap::new(),
        title: "HMR Parity".into(),
        native_viewport: Viewport {
            width: 640,
            height: 480,
            dark: false,
        },
        stamp: AppBuildStamp {
            session: ContentHash::of(b"two-host-session"),
            generation,
            graph_hash: ContentHash::of(source.as_bytes()),
            target: BuildTarget {
                kind,
                triple: match kind {
                    TargetKind::Native => "x86_64-pc-windows-msvc".into(),
                    TargetKind::Web => "wasm32-unknown-unknown".into(),
                },
            },
        },
    }
}

struct MockHost {
    target: Target,
    source: HmrRevisionSource,
    css: String,
    css_hash: ContentHash,
    def_rev: u64,
    staged: BTreeMap<u64, HostRevisionPayload>,
    tokens: BTreeMap<u64, (HmrRevisionSource, String, ContentHash, u64)>,
    next_token: u64,
    fail_stage: Option<String>,
    fail_commit: Option<String>,
    fail_ack: Option<String>,
    fail_css: Option<String>,
    rollbacks: u64,
}

impl MockHost {
    fn new(target: Target, source: HmrRevisionSource, css: &str) -> Self {
        Self {
            target,
            source,
            css: css.to_owned(),
            css_hash: ContentHash::of(css.as_bytes()),
            def_rev: 1,
            staged: BTreeMap::new(),
            tokens: BTreeMap::new(),
            next_token: 1,
            fail_stage: None,
            fail_commit: None,
            fail_ack: None,
            fail_css: None,
            rollbacks: 0,
        }
    }
}

impl HmrHostPort for MockHost {
    fn target(&self) -> Target {
        self.target
    }

    fn current_stamp(&self) -> Option<AppBuildStamp> {
        Some(self.source.application().stamp.clone())
    }

    fn current_definition_revision(&self) -> u64 {
        self.def_rev
    }

    fn current_css_hash(&self) -> ContentHash {
        self.css_hash.clone()
    }

    fn stage_revision(
        &mut self,
        revision: u64,
        payload: &HostRevisionPayload,
    ) -> Result<(), String> {
        if let Some(err) = self.fail_stage.take() {
            return Err(err);
        }
        self.staged.insert(revision, payload.clone());
        Ok(())
    }

    fn commit_revision(&mut self, revision: u64) -> Result<HmrRollbackToken, String> {
        if let Some(err) = self.fail_commit.take() {
            return Err(err);
        }
        let payload = self.staged.remove(&revision).ok_or("missing staged")?;
        let token_id = self.next_token;
        self.next_token += 1;
        let previous_stamp = self.source.application().stamp.clone();
        let previous_css_hash = self.css_hash.clone();
        self.tokens.insert(
            token_id,
            (
                self.source.clone(),
                self.css.clone(),
                previous_css_hash.clone(),
                self.def_rev,
            ),
        );
        self.source = payload.source;
        self.css = payload.css;
        self.css_hash = payload.css_hash;
        self.def_rev += 1;
        Ok(HmrRollbackToken {
            revision,
            target: self.target,
            previous_stamp,
            previous_css_hash,
            token_id,
        })
    }

    fn acknowledge_frame(&mut self, revision: u64) -> Result<HostFrameAck, String> {
        if let Some(err) = self.fail_ack.take() {
            return Err(err);
        }
        let stamp = self.source.application().stamp.clone();
        let schema = self.source.state_schema_hash()?;
        match self.target {
            Target::Native => Ok(HostFrameAck::Native(NativeFrameAck {
                revision,
                stamp,
                definition_revision: self.def_rev,
                source_schema: schema,
                frame_hash: ContentHash::of(self.css.as_bytes()),
                css_hash: self.css_hash.clone(),
                width: 640,
                height: 480,
                rgba_bytes: 640 * 480 * 4,
            })),
            Target::Web => Ok(HostFrameAck::Web(WebFrameAck {
                revision,
                stamp,
                definition_revision: self.def_rev,
                source_schema: schema,
                dom_hash: ContentHash::of(self.css.as_bytes()),
                css_hash: self.css_hash.clone(),
                mounted_nodes: 5,
            })),
        }
    }

    fn hot_swap_css(
        &mut self,
        revision: u64,
        css: &str,
        css_hash: &ContentHash,
    ) -> Result<HostFrameAck, String> {
        if let Some(err) = self.fail_css.take() {
            return Err(err);
        }
        self.css = css.to_owned();
        self.css_hash = css_hash.clone();
        self.acknowledge_frame(revision)
    }

    fn rollback(&mut self, token: HmrRollbackToken) -> Result<(), String> {
        let (src, css, css_hash, rev) = self.tokens.remove(&token.token_id).ok_or("bad token")?;
        self.source = src;
        self.css = css;
        self.css_hash = css_hash;
        self.def_rev = rev;
        self.rollbacks += 1;
        Ok(())
    }

    fn restore_css(&mut self, css: &str, css_hash: &ContentHash) -> Result<(), String> {
        self.css = css.to_owned();
        self.css_hash = css_hash.clone();
        self.rollbacks += 1;
        Ok(())
    }
}

#[test]
fn synchronized_hmr_requires_dual_acks_hot_swaps_css_and_rolls_back_atomically() {
    let css1 = "button { color: #111; }";
    let mut native = MockHost::new(
        Target::Native,
        HmrRevisionSource::Single(app_def(TargetKind::Native, 1, "1")),
        css1,
    );
    let mut web = MockHost::new(
        Target::Web,
        HmrRevisionSource::Single(app_def(TargetKind::Web, 1, "1")),
        css1,
    );
    let mut session = SynchronizedHmrSession::new(1, css1.into()).unwrap();

    // 1. CSS hot-swap advances CSS revision without changing component generation or def_rev.
    let css2 = "button { color: #2255ff; }";
    let swap = session.hot_swap_css(&mut native, &mut web, css2).unwrap();
    assert_eq!(swap.css_revision, 1);
    assert_eq!(swap.published_generation, 1);
    assert_eq!(native.current_definition_revision(), 1);
    assert_eq!(web.current_definition_revision(), 1);
    assert_eq!(swap.native_ack.css_hash, ContentHash::of(css2.as_bytes()));
    assert_eq!(swap.web_ack.css_hash, ContentHash::of(css2.as_bytes()));

    // 2. CSS hot-swap failure on Web atomically restores Native & Web to css2.
    web.fail_css = Some("rejected stylesheet".into());
    assert!(
        session
            .hot_swap_css(&mut native, &mut web, "button { color: red; }")
            .is_err()
    );
    assert_eq!(native.css, css2);
    assert_eq!(web.css, css2);
    assert_eq!(session.css_revision(), 1);

    // 3. Coordinated revision gen 2 commits only when both NativeFrameAck & WebFrameAck succeed.
    let p_native_2 = HostRevisionPayload::new(
        HmrRevisionSource::Single(app_def(TargetKind::Native, 2, "2")),
        css2.into(),
        None,
    )
    .unwrap();
    let p_web_2 = HostRevisionPayload::new(
        HmrRevisionSource::Single(app_def(TargetKind::Web, 2, "2")),
        css2.into(),
        None,
    )
    .unwrap();
    let receipt = session
        .publish_revision(&mut native, &mut web, &p_native_2, &p_web_2)
        .unwrap();
    assert_eq!(receipt.published_generation, 2);
    assert_eq!(session.published_generation(), 2);

    // 4. Web ACK rejection on gen 3 rolls back BOTH Native & Web to gen 2 atomically.
    let p_native_3 = HostRevisionPayload::new(
        HmrRevisionSource::Single(app_def(TargetKind::Native, 3, "3")),
        css2.into(),
        None,
    )
    .unwrap();
    let p_web_3 = HostRevisionPayload::new(
        HmrRevisionSource::Single(app_def(TargetKind::Web, 3, "3")),
        css2.into(),
        None,
    )
    .unwrap();
    web.fail_ack = Some("web paint rejected".into());
    assert!(
        session
            .publish_revision(&mut native, &mut web, &p_native_3, &p_web_3)
            .is_err()
    );
    assert_eq!(session.published_generation(), 2);
    assert_eq!(native.current_stamp().unwrap().generation, 2);
    assert_eq!(web.current_stamp().unwrap().generation, 2);
    assert!(native.rollbacks >= 1 && web.rollbacks >= 1);

    // 5. Generation 4 succeeds once transient failure clears (gen 3 high-water mark is never replayed).
    let p_native_4 = HostRevisionPayload::new(
        HmrRevisionSource::Single(app_def(TargetKind::Native, 4, "3")),
        css2.into(),
        None,
    )
    .unwrap();
    let p_web_4 = HostRevisionPayload::new(
        HmrRevisionSource::Single(app_def(TargetKind::Web, 4, "3")),
        css2.into(),
        None,
    )
    .unwrap();
    assert!(
        session
            .publish_revision(&mut native, &mut web, &p_native_3, &p_web_3)
            .is_err()
    );
    let receipt4 = session
        .publish_revision(&mut native, &mut web, &p_native_4, &p_web_4)
        .unwrap();
    assert_eq!(receipt4.published_generation, 4);
}

#[test]
fn build_bundle_supports_module_hmr_artifacts_and_asset_manifests() {
    let sources = BTreeMap::from([
        (
            path("view.tsx"),
            "import { Counter } from './counter'; type Props={}; export function View(props:Props){return <main><Counter/></main>;}".to_owned(),
        ),
        (
            path("counter.tsx"),
            "import { useState } from 'react'; type Props={}; export function Counter(props:Props){const [n,setN]=useState(0); return <button onClick={()=>setN(v=>v+1)}>{n}</button>;}".to_owned(),
        ),
    ]);
    let modules = meari::parse_module_graph(&path("view.tsx"), &sources).unwrap();
    let app = ApplicationDefinition {
        component: modules
            .definition(&modules.entry)
            .unwrap()
            .component
            .clone(),
        props: BTreeMap::new(),
        title: "Module HMR".into(),
        native_viewport: Viewport {
            width: 320,
            height: 240,
            dark: false,
        },
        stamp: AppBuildStamp {
            session: ContentHash::of(b"mod-session"),
            generation: 1,
            graph_hash: ContentHash::of(b"graph"),
            target: BuildTarget {
                kind: TargetKind::Web,
                triple: "wasm32-unknown-unknown".into(),
            },
        },
    };
    let mut mod_def = ModuleApplicationDefinition {
        schema_version: 1,
        application: app.clone(),
        modules: modules.clone(),
    };
    let mut next_mod = mod_def.clone();
    next_mod.application.stamp.generation = 2;
    next_mod.validate_successor(&mod_def).unwrap();
    mod_def.application.stamp.generation = 1;

    let mut graph_files = BTreeMap::new();
    for (p, src) in &sources {
        graph_files.insert(
            p.clone(),
            InputFile {
                role: InputRole::Component,
                content: ContentHash::of(src.as_bytes()),
                length: src.len() as u64,
                dependencies: BTreeSet::new(),
                license: None,
            },
        );
    }
    let graph = BuildGraph {
        entry: path("view.tsx"),
        files: graph_files,
    };
    let mut coordinator = BuildCoordinator::new(app.stamp.session.clone());
    let target = app.stamp.target.clone();
    let ticket = coordinator
        .request(
            graph.clone(),
            BTreeMap::from([(
                target.clone(),
                TargetBuildSpec {
                    available_capabilities: BTreeSet::new(),
                    toolchain: BuildToolchain {
                        rustc_release: "test".into(),
                        rustc_commit: "test".into(),
                        cargo_release: "test".into(),
                        providers: BTreeMap::from([(
                            "test-only".into(),
                            meari::domain::build::ProviderPin {
                                version: "1".into(),
                                revision: "fixture".into(),
                                content: ContentHash::of(b"fixture"),
                            },
                        )]),
                        settings: BTreeMap::new(),
                    },
                },
            )]),
        )
        .unwrap();
    let mut bundle_app = app;
    bundle_app.stamp.generation = ticket.generation;
    bundle_app.stamp.graph_hash = ticket.graph_hash.clone();
    mod_def.application = bundle_app.clone();

    let asset_bytes = b"<svg xmlns='http://www.w3.org/2000/svg'/>";
    let asset_manifest = AssetManifest {
        schema_version: 1,
        files: BTreeMap::from([(
            path("icon.svg"),
            AssetDescriptor {
                role: InputRole::Icon,
                content: ContentHash::of(asset_bytes),
                length: asset_bytes.len() as u64,
                media_type: "image/svg+xml".into(),
                license: Some("MIT".into()),
            },
        )]),
    };

    let files = BTreeMap::from([
        (
            path("runtime/application.json"),
            serde_json::to_vec(&bundle_app).unwrap(),
        ),
        (
            path("runtime/module-application.json"),
            serde_json::to_vec(&mod_def).unwrap(),
        ),
        (
            path("runtime/asset-manifest.json"),
            serde_json::to_vec(&asset_manifest).unwrap(),
        ),
        (path("styles.css"), b"main{padding:8px}".to_vec()),
        (path("web/index.html"), b"<!doctype html>".to_vec()),
        (path("web/app.js"), b"export default {}".to_vec()),
        (path("web/app.wasm"), b"wasm".to_vec()),
    ]);
    let outputs = files
        .iter()
        .map(|(p, b)| {
            (
                p.clone(),
                OutputFile {
                    role: match p.as_str() {
                        "styles.css" => OutputRole::Stylesheet,
                        "web/index.html" => OutputRole::Bootstrap,
                        "web/app.js" => OutputRole::WebModule,
                        "web/app.wasm" => OutputRole::WasmModule,
                        _ => OutputRole::Asset,
                    },
                    content: ContentHash::of(b),
                    length: b.len() as u64,
                },
            )
        })
        .collect();
    let task = coordinator.task(&ticket, &target).unwrap();
    let bundle = BuildBundle {
        manifest: BuildManifest {
            schema_version: 1,
            session: ticket.session,
            generation: ticket.generation,
            graph_hash: ticket.graph_hash,
            graph,
            target,
            toolchain: task.toolchain,
            outputs,
            source_maps: Vec::new(),
            available_capabilities: BTreeSet::new(),
            required_capabilities: BTreeSet::new(),
            diagnostics: Vec::new(),
        },
        files,
    };
    let artifact = bundle.hmr_artifact_any().unwrap();
    assert_eq!(
        artifact.state_schema,
        mod_def.state_schema_fingerprint().unwrap().as_str()
    );
    assert_eq!(bundle.asset_manifest().unwrap(), Some(asset_manifest));
    assert_eq!(
        bundle.stylesheet_css().unwrap().as_deref(),
        Some("main{padding:8px}")
    );
    let payload = bundle.hmr_revision_payload().unwrap();
    assert!(matches!(payload.source, HmrRevisionSource::Modules(_)));
    assert!(payload.asset_manifest_hash.is_some());
}
