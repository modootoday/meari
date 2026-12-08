// Meari: integration tests for `@container` queries, `<select>` intrinsic sizing, and `AnimationTimeline`.
use crate::{Attribute, BaseDocument, DocumentConfig, NodeId, UserAgentStylesheet, qual_name};
use blitz_traits::shell::{ColorScheme, Viewport};

fn attr(name: &str, value: &str) -> Attribute {
    Attribute {
        name: match name {
            "style" => qual_name!("style"),
            "class" => qual_name!("class"),
            "id" => qual_name!("id"),
            "label" => qual_name!("label"),
            "value" => qual_name!("value"),
            _ => unreachable!("unsupported test attr {name}"),
        },
        value: value.to_owned(),
    }
}

fn setup_container_doc(
    css: &str,
    container_width: u32,
    child_id: &str,
) -> (BaseDocument, NodeId, NodeId) {
    let mut doc = BaseDocument::new(DocumentConfig {
        viewport: Some(Viewport::new(800, 600, 1.0, ColorScheme::Light)),
        ..Default::default()
    });
    doc.add_user_agent_stylesheet(UserAgentStylesheet::parse(css));
    let root_id = doc.root_node().id;
    let mut m = doc.mutate();
    let html = m.create_element(qual_name!("html", html), vec![]);
    let body = m.create_element(qual_name!("body", html), vec![attr("style", "margin:0")]);
    let container = m.create_element(
        qual_name!("div", html),
        vec![
            attr("id", "container"),
            attr("class", "box"),
            attr(
                "style",
                &format!("width:{container_width}px;container-type:inline-size"),
            ),
        ],
    );
    let child = m.create_element(
        qual_name!("div", html),
        vec![attr("id", child_id), attr("class", "inner")],
    );
    m.append_children(container, &[child]);
    m.append_children(body, &[container]);
    m.append_children(html, &[body]);
    m.append_children(root_id, &[html]);
    drop(m);
    doc.resolve(0.0);
    (doc, container, child)
}

#[test]
fn container_query_breakpoints_settle_across_two_pass_layout_restyle() {
    let css = r#"
        .inner { height: 24px; width: 100px; }
        @container (width >= 240px) { .inner { height: 64px; width: 200px; } }
        @container (width >= 480px) { .inner { height: 96px; width: 320px; } }
    "#;
    let (mut doc, container, child) = setup_container_doc(css, 300, "target");
    let rect = doc.get_client_bounding_rect(child).unwrap();
    assert_eq!(rect.width, 200.0);
    assert_eq!(rect.height, 64.0);

    // Growing container above 480px re-evaluates `@container` rules cleanly.
    doc.set_style_property(container, "width", "520px");
    doc.resolve(0.0);
    let rect_lg = doc.get_client_bounding_rect(child).unwrap();
    assert_eq!(rect_lg.width, 320.0);
    assert_eq!(rect_lg.height, 96.0);

    // Shrinking container below 240px restores base style.
    doc.set_style_property(container, "width", "180px");
    doc.resolve(0.0);
    let rect_sm = doc.get_client_bounding_rect(child).unwrap();
    assert_eq!(rect_sm.width, 100.0);
    assert_eq!(rect_sm.height, 24.0);
}

#[test]
fn named_container_query_resolves_matching_ancestor_size() {
    let css = r#"
        .outer { container-type: inline-size; container-name: outer; width: 500px; }
        .card { container-type: inline-size; container-name: card; width: 220px; }
        .badge { height: 20px; }
        @container outer (min-width: 400px) { .badge { width: 140px; } }
        @container card (min-width: 300px) { .badge { height: 80px; } }
    "#;
    let mut doc = BaseDocument::new(DocumentConfig {
        viewport: Some(Viewport::new(800, 600, 1.0, ColorScheme::Light)),
        ..Default::default()
    });
    doc.add_user_agent_stylesheet(UserAgentStylesheet::parse(css));
    let root_id = doc.root_node().id;
    let mut m = doc.mutate();
    let html = m.create_element(qual_name!("html", html), vec![]);
    let body = m.create_element(qual_name!("body", html), vec![attr("style", "margin:0")]);
    let outer = m.create_element(qual_name!("div", html), vec![attr("class", "outer")]);
    let card = m.create_element(qual_name!("div", html), vec![attr("class", "card")]);
    let badge = m.create_element(qual_name!("div", html), vec![attr("class", "badge")]);
    m.append_children(card, &[badge]);
    m.append_children(outer, &[card]);
    m.append_children(body, &[outer]);
    m.append_children(html, &[body]);
    m.append_children(root_id, &[html]);
    drop(m);
    doc.resolve(0.0);

    let rect = doc.get_client_bounding_rect(badge).unwrap();
    assert_eq!(rect.width, 140.0);
    assert_eq!(rect.height, 20.0);
}

#[test]
fn select_intrinsic_width_grows_with_longest_option_and_chevron_space() {
    let mut doc = BaseDocument::new(DocumentConfig {
        viewport: Some(Viewport::new(800, 600, 1.0, ColorScheme::Light)),
        ..Default::default()
    });
    let root_id = doc.root_node().id;
    let mut m = doc.mutate();
    let html = m.create_element(qual_name!("html", html), vec![]);
    let body = m.create_element(qual_name!("body", html), vec![attr("style", "margin:0")]);

    let short_select = m.create_element(qual_name!("select", html), vec![]);
    let opt_short = m.create_element(qual_name!("option", html), vec![]);
    let txt_short = m.create_text_node("Go");
    m.append_children(opt_short, &[txt_short]);
    m.append_children(short_select, &[opt_short]);

    let long_select = m.create_element(qual_name!("select", html), vec![]);
    let opt_a = m.create_element(qual_name!("option", html), vec![]);
    let txt_a = m.create_text_node("Short");
    let opt_b = m.create_element(qual_name!("option", html), vec![]);
    let txt_b = m.create_text_node("Extraordinary Selection Label");
    m.append_children(opt_a, &[txt_a]);
    m.append_children(opt_b, &[txt_b]);
    m.append_children(long_select, &[opt_a, opt_b]);

    m.append_children(body, &[short_select, long_select]);
    m.append_children(html, &[body]);
    m.append_children(root_id, &[html]);
    drop(m);
    doc.resolve(0.0);

    let short_rect = doc.get_client_bounding_rect(short_select).unwrap();
    let long_rect = doc.get_client_bounding_rect(long_select).unwrap();
    assert!(short_rect.width >= 24.0, "short select {short_rect:?}");
    assert!(
        long_rect.width > short_rect.width + 60.0,
        "long select {long_rect:?} should exceed short select {short_rect:?}"
    );
}

#[test]
fn animation_timeline_steps_keyframes_deterministically_on_document() {
    let css = r#"
        @keyframes pulse-fade {
            0% { opacity: 1; }
            50% { opacity: 0.25; }
            100% { opacity: 1; }
        }
        #anim {
            width: 100px;
            height: 40px;
            animation: pulse-fade 1000ms steps(4, end) infinite;
        }
    "#;
    let mut doc = BaseDocument::new(DocumentConfig {
        viewport: Some(Viewport::new(400, 200, 1.0, ColorScheme::Light)),
        ..Default::default()
    });
    doc.add_user_agent_stylesheet(UserAgentStylesheet::parse(css));
    let root_id = doc.root_node().id;
    let mut m = doc.mutate();
    let html = m.create_element(qual_name!("html", html), vec![]);
    let body = m.create_element(qual_name!("body", html), vec![attr("style", "margin:0")]);
    let anim = m.create_element(qual_name!("div", html), vec![attr("id", "anim")]);
    m.append_children(body, &[anim]);
    m.append_children(html, &[body]);
    m.append_children(root_id, &[html]);
    drop(m);

    doc.resolve(0.0);
    assert_eq!(doc.animation_timeline().current_time_ms, 0);
    assert!(doc.animation_timeline().running);
    assert_eq!(doc.animation_timeline().active_animations, 1);
    let opacity_0 = doc.nodes[anim]
        .primary_styles()
        .unwrap()
        .get_effects()
        .opacity;
    assert!(
        (opacity_0 - 1.0).abs() < 0.01,
        "opacity at 0ms: {opacity_0}"
    );

    let step = doc.advance_animation_timeline(600);
    assert_eq!(step.advanced_to_ms, 600);
    assert!(step.needs_restyle);
    assert!(!step.completed);
    let opacity_600 = doc.nodes[anim]
        .primary_styles()
        .unwrap()
        .get_effects()
        .opacity;
    assert!(
        (opacity_600 - 0.25).abs() < 0.05,
        "steps(4, end) at 600ms (step 2 = 50% keyframe) should be ~0.25, got {opacity_600}"
    );
}
