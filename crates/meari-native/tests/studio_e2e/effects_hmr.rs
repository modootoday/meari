//! `@container` + `backdrop-filter` + stepped `TimelineClock` and two-host HMR tests
//! for `studio_hooks_css_hmr_e2e`.

use super::hosts::{NativeDocHost, WebDocHost};
use meari::{
    application::{
        Language,
        app_bundle::{AppBuildStamp, ApplicationDefinition},
        hmr::{HmrHostPort, HmrRevisionSource, HostRevisionPayload, SynchronizedHmrSession},
    },
    domain::{
        build::{BuildTarget, ContentHash, TargetKind},
        component_state::StateValue,
        timeline::TimelineClock,
        viewport::Viewport as DomainViewport,
    },
};
use meari_native::{
    application::Renderer,
    domain::{Viewport, widgets::Action},
    infrastructure::engine::NativeRenderer,
};
use std::collections::BTreeMap;

#[test]
fn studio_container_query_backdrop_filter_and_stepped_timeline() {
    let html = r#"<!doctype html><style>
        body { margin: 0; background: rgb(255, 255, 255); }
        .shell { container-type: inline-size; position: relative; }
        #panel { width: 80px; height: 40px; background: rgb(220, 38, 38); }
        @container (width >= 240px) { #panel { width: 200px; height: 60px; background: rgb(37, 99, 235); } }
        #left { position: absolute; left: 0; top: 70px; width: 60px; height: 60px; background: rgb(255, 0, 0); }
        #right { position: absolute; left: 60px; top: 70px; width: 60px; height: 60px; background: rgb(0, 0, 255); }
        #glass { position: absolute; left: 30px; top: 80px; width: 60px; height: 40px; backdrop-filter: blur(8px); background: rgba(255, 255, 255, 0.2); }
        @keyframes step-pulse { 0% { opacity: 1; } 50% { opacity: 0.2; } 100% { opacity: 1; } }
        #pulse { position: absolute; left: 140px; top: 80px; width: 40px; height: 40px; background: rgb(0, 0, 0); animation: step-pulse 1000ms steps(4, end) infinite; }
    </style><div id="shell" class="shell" style="width:200px"><div id="panel"></div></div><div id="left"></div><div id="right"></div><div id="glass"></div><div id="pulse"></div>"#;
    let vp = Viewport {
        width: 260,
        height: 150,
        dark: false,
    };
    let mut engine = NativeRenderer::from_html(html);
    engine
        .set_timeline_clock(TimelineClock::deterministic(200))
        .unwrap();
    engine.layout(&vp, 0.0).unwrap();
    assert_eq!(
        (
            engine.bounds("panel").unwrap().width,
            engine.bounds("panel").unwrap().height
        ),
        (80.0, 40.0)
    );

    let shell_id = engine.document.get_element_by_id("shell").unwrap();
    engine
        .document
        .set_style_property(shell_id, "width", "300px");
    assert_eq!(
        engine
            .advance_timeline(&vp, Some(600))
            .unwrap()
            .advanced_to_ms,
        600
    );
    assert_eq!(
        (
            engine.bounds("panel").unwrap().width,
            engine.bounds("panel").unwrap().height
        ),
        (200.0, 60.0)
    );

    let pixels = engine.rasterize(&vp).unwrap();
    let px = |x: u32, y: u32| {
        let i = ((y * 260 + x) * 4) as usize;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    };
    assert_eq!(px(10, 10), [37, 99, 235, 255]);
    assert!(px(60, 100)[0] > 40 && px(60, 100)[2] > 40);
    assert!(px(160, 100)[0] > 180 && px(160, 100)[0] < 230);
}

fn hmr_app(kind: TargetKind, generation: u64, step: u64) -> ApplicationDefinition {
    let tsx = format!(
        r#""use client"; import {{ useState }} from "react"; type Props = {{}}; export function Counter(props: Props) {{ const [count, setCount] = useState(0); return <main><p>{{count}}</p><button id="inc" onClick={{() => setCount(n => n + {step})}}>Inc</button></main>; }}"#
    );
    ApplicationDefinition {
        component: meari::parse(&tsx, Language::Tsx).unwrap(),
        props: BTreeMap::new(),
        title: "HMR".into(),
        native_viewport: DomainViewport {
            width: 320,
            height: 180,
            dark: false,
        },
        stamp: AppBuildStamp {
            session: ContentHash::of(b"studio-hmr"),
            generation,
            graph_hash: ContentHash::of(tsx.as_bytes()),
            target: BuildTarget {
                kind,
                triple: if kind == TargetKind::Native {
                    "x86_64-pc-windows-msvc"
                } else {
                    "wasm32-unknown-unknown"
                }
                .into(),
            },
        },
    }
}

#[test]
fn studio_two_host_hmr_commit_css_hot_swap_and_atomic_rollback() {
    let css1 = "main { width: 320px; height: 180px; background: rgb(240, 240, 240); }";
    let mut native = NativeDocHost::new(&hmr_app(TargetKind::Native, 1, 1), css1);
    let mut web = WebDocHost::new(hmr_app(TargetKind::Web, 1, 1), css1);
    let mut session = SynchronizedHmrSession::new(1, css1.into()).unwrap();

    let btn_path = native
        .doc
        .elements()
        .iter()
        .find(|e| e.id == "inc")
        .unwrap()
        .path
        .clone();
    native
        .doc
        .dispatch(Action::Activate {
            path: btn_path.clone(),
        })
        .unwrap();
    let baseline = native.doc.render_application_frame().unwrap();

    let css2 = "main { width: 320px; height: 180px; background: rgb(30, 64, 175); }";
    let swap = session.hot_swap_css(&mut native, &mut web, css2).unwrap();
    assert_eq!(swap.published_generation, 1);
    assert_ne!(swap.native_ack.frame_hash, baseline.frame_hash);
    assert_eq!(swap.native_ack.css_hash, swap.web_ack.css_hash);
    let num = |n: f64| StateValue::Number(serde_json::Number::from_f64(n).unwrap());
    assert_eq!(
        native.doc.component_state().unwrap().values["count"],
        num(1.0)
    );

    let p2n = HostRevisionPayload::new(
        HmrRevisionSource::Single(hmr_app(TargetKind::Native, 2, 5)),
        css2.into(),
        None,
    )
    .unwrap();
    let p2w = HostRevisionPayload::new(
        HmrRevisionSource::Single(hmr_app(TargetKind::Web, 2, 5)),
        css2.into(),
        None,
    )
    .unwrap();
    assert_eq!(
        session
            .publish_revision(&mut native, &mut web, &p2n, &p2w)
            .unwrap()
            .published_generation,
        2
    );
    native
        .doc
        .dispatch(Action::Activate {
            path: btn_path.clone(),
        })
        .unwrap();
    assert_eq!(
        native.doc.component_state().unwrap().values["count"],
        num(6.0)
    );

    let p3n = HostRevisionPayload::new(
        HmrRevisionSource::Single(hmr_app(TargetKind::Native, 3, 50)),
        css2.into(),
        None,
    )
    .unwrap();
    let p3w = HostRevisionPayload::new(
        HmrRevisionSource::Single(hmr_app(TargetKind::Web, 3, 50)),
        css2.into(),
        None,
    )
    .unwrap();
    web.fail_ack = Some("web reject".into());
    assert!(
        session
            .publish_revision(&mut native, &mut web, &p3n, &p3w)
            .is_err()
    );
    assert_eq!(
        (
            session.published_generation(),
            native.current_definition_revision(),
            web.current_definition_revision()
        ),
        (2, 2, 2)
    );
    native
        .doc
        .dispatch(Action::Activate { path: btn_path })
        .unwrap();
    assert_eq!(
        native.doc.component_state().unwrap().values["count"],
        num(11.0)
    );
}
