use super::*;
use crate::node::Attribute;
use crate::{DocumentConfig, LocalName, Point, QualName, UserAgentStylesheet, local_name, ns};
use blitz_traits::shell::{ColorScheme, Viewport};

fn approx_eq(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() <= 0.05,
        "expected {expected}, got {actual}"
    );
}

fn approx_eq_f64(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-4,
        "expected {expected}, got {actual}"
    );
}

fn make_doc(width: u32, height: u32, scale: f32, css: &str) -> BaseDocument {
    let mut doc = BaseDocument::new(DocumentConfig {
        viewport: Some(Viewport::new(width, height, scale, ColorScheme::Light)),
        ..Default::default()
    });
    if !css.is_empty() {
        doc.add_user_agent_stylesheet(UserAgentStylesheet::parse(css));
    }
    doc
}

fn elem(
    mutr: &mut crate::DocumentMutator<'_>,
    tag: &str,
    id: Option<&str>,
    class: Option<&str>,
    style: Option<&str>,
) -> crate::NodeId {
    let mut attrs = Vec::new();
    if let Some(id) = id {
        attrs.push(Attribute {
            name: QualName::new(None, ns!(), local_name!("id")),
            value: id.to_owned(),
        });
    }
    if let Some(class) = class {
        attrs.push(Attribute {
            name: QualName::new(None, ns!(), local_name!("class")),
            value: class.to_owned(),
        });
    }
    if let Some(style) = style {
        attrs.push(Attribute {
            name: QualName::new(None, ns!(), local_name!("style")),
            value: style.to_owned(),
        });
    }
    mutr.create_element(QualName::new(None, ns!(html), LocalName::from(tag)), attrs)
}

fn find_by_id<'a>(snapshot: &'a ComputedTreeSnapshot, id: &str) -> &'a ComputedNodeSnapshot {
    snapshot
        .nodes
        .iter()
        .find(|n| n.id_attr.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("missing node with id `{id}`"))
}

#[test]
fn computed_tree_snapshot_captures_layout_and_traits() {
    fn assert_serde<T: serde::Serialize + serde::de::DeserializeOwned>() {}
    assert_serde::<ComputedTreeSnapshot>();

    let mut doc = BaseDocument::new(DocumentConfig::default());
    doc.resolve(0.0);
    let snapshot = doc.computed_tree_snapshot();
    assert!(!snapshot.nodes.is_empty());
    assert_eq!(snapshot.root_node_id, doc.root_node().id.as_u64());
    assert_eq!(snapshot.clone(), snapshot);
}

#[test]
fn nested_box_model_accumulates_viewport_coordinates_and_content_box() {
    let mut doc = make_doc(
        800,
        600,
        1.0,
        "html, body { margin: 0; padding: 0; } * { box-sizing: border-box; }",
    );
    {
        let root_id = doc.root_node().id;
        let mut mutr = doc.mutate();
        let html = elem(&mut mutr, "html", None, None, None);
        let body = elem(&mut mutr, "body", None, None, None);
        let outer = elem(
            &mut mutr,
            "div",
            Some("outer"),
            Some("card primary"),
            Some(
                "margin: 10px 0 0 20px; padding: 8px 12px 16px 6px; border: 2px solid #000; width: 200px; height: 120px;",
            ),
        );
        let inner = elem(
            &mut mutr,
            "div",
            Some("inner"),
            None,
            Some("margin: 5px 0 0 7px; width: 50px; height: 30px;"),
        );
        mutr.append_children(root_id, &[html]);
        mutr.append_children(html, &[body]);
        mutr.append_children(body, &[outer]);
        mutr.append_children(outer, &[inner]);
    }
    doc.resolve(0.0);

    let snapshot = doc.computed_tree_snapshot();
    let outer = find_by_id(&snapshot, "outer");
    assert_eq!(outer.tag.as_deref(), Some("div"));
    assert_eq!(outer.classes, vec!["card", "primary"]);
    approx_eq(outer.bounds.x, 20.0);
    approx_eq(outer.bounds.y, 10.0);
    approx_eq(outer.bounds.width, 200.0);
    approx_eq(outer.bounds.height, 120.0);
    approx_eq(outer.border.left, 2.0);
    approx_eq(outer.padding.left, 6.0);
    approx_eq(outer.padding.top, 8.0);
    approx_eq(outer.padding.right, 12.0);
    approx_eq(outer.padding.bottom, 16.0);
    approx_eq(outer.content_box.x, 28.0);
    approx_eq(outer.content_box.y, 20.0);
    approx_eq(outer.content_box.width, 178.0);
    approx_eq(outer.content_box.height, 92.0);

    let inner = find_by_id(&snapshot, "inner");
    approx_eq(inner.bounds.x, 35.0);
    approx_eq(inner.bounds.y, 25.0);
    approx_eq(inner.bounds.width, 50.0);
    approx_eq(inner.bounds.height, 30.0);
    assert_eq!(inner.parent_id, Some(outer.node_id));
    assert_eq!(outer.children, vec![inner.node_id]);
}

#[test]
fn scroll_offsets_shift_descendants_not_scroll_container_and_respect_fixed() {
    let mut doc = make_doc(400, 300, 1.0, "html, body { margin: 0; padding: 0; }");
    let scroller_id;
    {
        let root_id = doc.root_node().id;
        let mut mutr = doc.mutate();
        let html = elem(&mut mutr, "html", None, None, None);
        let body = elem(&mut mutr, "body", None, None, Some("height: 1000px;"));
        let scroller = elem(
            &mut mutr,
            "div",
            Some("scroller"),
            None,
            Some("margin-top: 20px; width: 200px; height: 100px; overflow: auto;"),
        );
        scroller_id = scroller;
        let item = elem(
            &mut mutr,
            "div",
            Some("item"),
            None,
            Some("margin-top: 30px; width: 100px; height: 300px;"),
        );
        let fixed = elem(
            &mut mutr,
            "div",
            Some("fixed-bar"),
            None,
            Some("position: fixed; top: 12px; left: 15px; width: 80px; height: 24px;"),
        );
        mutr.append_children(root_id, &[html]);
        mutr.append_children(html, &[body]);
        mutr.append_children(body, &[scroller, fixed]);
        mutr.append_children(scroller, &[item]);
    }
    doc.resolve(0.0);

    // Scroll inner container by 40px and viewport by 25px.
    *doc.get_node_mut(scroller_id).unwrap().scroll_offset_mut() = Point { x: 0.0, y: 40.0 };
    doc.set_viewport_scroll(Point { x: 0.0, y: 25.0 });

    let snapshot = doc.computed_tree_snapshot();
    let scroller = find_by_id(&snapshot, "scroller");
    let item = find_by_id(&snapshot, "item");
    let fixed = find_by_id(&snapshot, "fixed-bar");

    // Scroller border box is shifted only by viewport scroll (-25), not its own scroll (-40).
    approx_eq(scroller.bounds.y, 20.0 - 25.0);
    // Child inside scroller is shifted by both scroller scroll (-40) and viewport scroll (-25).
    approx_eq(item.bounds.y, 20.0 + 30.0 - 40.0 - 25.0);
    // Viewport-fixed box stays anchored to the viewport regardless of viewport scroll.
    approx_eq(fixed.bounds.x, 15.0);
    approx_eq(fixed.bounds.y, 12.0);
}

#[test]
fn extracts_colors_borders_radii_opacity_and_z_index() {
    let mut doc = make_doc(400, 300, 1.0, "html, body { margin: 0; }");
    {
        let root_id = doc.root_node().id;
        let mut mutr = doc.mutate();
        let html = elem(&mut mutr, "html", None, None, None);
        let body = elem(&mut mutr, "body", None, None, None);
        let styled = elem(
            &mut mutr,
            "div",
            Some("panel"),
            None,
            Some(
                "position: relative; z-index: 7; opacity: 0.5; width: 100px; height: 80px; \
                 background-color: rgba(255, 0, 0, 0.5); \
                 border-left: 4px solid rgb(0, 255, 0); \
                 border-radius: 10px 20px 30px 40px;",
            ),
        );
        mutr.append_children(root_id, &[html]);
        mutr.append_children(html, &[body]);
        mutr.append_children(body, &[styled]);
    }
    doc.resolve(0.0);

    let snapshot = doc.computed_tree_snapshot();
    let panel = find_by_id(&snapshot, "panel");
    approx_eq(panel.opacity, 0.5);
    assert_eq!(panel.z_index, Some(7));
    assert_eq!(panel.position, "relative");

    let bg = panel.background_color.expect("background color");
    approx_eq(bg.r, 1.0);
    approx_eq(bg.g, 0.0);
    approx_eq(bg.b, 0.0);
    approx_eq(bg.a, 0.5);

    // Active side is border-left (4px green), so border_color resolves to green rather than default black.
    approx_eq(panel.border.left, 4.0);
    approx_eq(panel.border.top, 0.0);
    let border_color = panel.border_color.expect("border color");
    approx_eq(border_color.r, 0.0);
    approx_eq(border_color.g, 1.0);
    approx_eq(border_color.b, 0.0);
    approx_eq(border_color.a, 1.0);

    approx_eq(panel.border_radius.top_left, 10.0);
    approx_eq(panel.border_radius.top_right, 20.0);
    approx_eq(panel.border_radius.bottom_right, 30.0);
    approx_eq(panel.border_radius.bottom_left, 40.0);
}

#[test]
fn extracts_typography_and_line_height_variants() {
    let mut doc = make_doc(600, 400, 1.0, "html, body { margin: 0; }");
    {
        let root_id = doc.root_node().id;
        let mut mutr = doc.mutate();
        let html = elem(&mut mutr, "html", None, None, None);
        let body = elem(&mut mutr, "body", None, None, None);
        let px_text = elem(
            &mut mutr,
            "p",
            Some("px-lh"),
            None,
            Some(
                "font-family: sans-serif; font-size: 20px; font-weight: 700; \
                 line-height: 28px; letter-spacing: 1.5px; text-align: center; \
                 color: rgb(0, 0, 255);",
            ),
        );
        let unitless_text = elem(
            &mut mutr,
            "p",
            Some("unitless-lh"),
            None,
            Some("font-size: 16px; line-height: 1.5;"),
        );
        let normal_text = elem(
            &mut mutr,
            "p",
            Some("normal-lh"),
            None,
            Some("font-size: 14px; line-height: normal; letter-spacing: normal;"),
        );
        let label = mutr.create_text_node("Hello");
        mutr.append_children(px_text, &[label]);
        mutr.append_children(root_id, &[html]);
        mutr.append_children(html, &[body]);
        mutr.append_children(body, &[px_text, unitless_text, normal_text]);
    }
    doc.resolve(0.0);

    let snapshot = doc.computed_tree_snapshot();

    let px_node = find_by_id(&snapshot, "px-lh");
    let typo = px_node.typography.as_ref().expect("typography");
    assert!(typo.font_family.contains("sans-serif"));
    approx_eq(typo.font_size, 20.0);
    approx_eq(typo.font_weight, 700.0);
    approx_eq(typo.line_height.expect("px line-height"), 28.0);
    approx_eq(typo.letter_spacing.expect("letter-spacing"), 1.5);
    assert_eq!(typo.text_align, "center");
    let color = typo.color.expect("text color");
    approx_eq(color.b, 1.0);
    approx_eq(color.r, 0.0);

    // Child text node carries text content.
    let text_child = snapshot
        .nodes
        .iter()
        .find(|n| n.parent_id == Some(px_node.node_id))
        .expect("text child");
    assert_eq!(text_child.text.as_deref(), Some("Hello"));

    let unitless = find_by_id(&snapshot, "unitless-lh")
        .typography
        .as_ref()
        .expect("typography");
    approx_eq(unitless.line_height.expect("unitless line-height"), 24.0);

    let normal = find_by_id(&snapshot, "normal-lh")
        .typography
        .as_ref()
        .expect("typography");
    assert_eq!(normal.line_height, None);
    assert_eq!(normal.letter_spacing, None);
}

#[test]
fn extracts_flex_and_grid_resolved_properties() {
    let mut doc = make_doc(600, 400, 1.0, "html, body { margin: 0; }");
    {
        let root_id = doc.root_node().id;
        let mut mutr = doc.mutate();
        let html = elem(&mut mutr, "html", None, None, None);
        let body = elem(&mut mutr, "body", None, None, None);
        let flex = elem(
            &mut mutr,
            "div",
            Some("flex"),
            None,
            Some(
                "display: flex; flex-direction: row; flex-wrap: wrap; \
                 justify-content: space-between; align-items: center; \
                 row-gap: 10px; column-gap: 16px; width: 300px; height: 100px;",
            ),
        );
        let flex_item = elem(
            &mut mutr,
            "div",
            Some("flex-item"),
            None,
            Some("flex-grow: 2; flex-shrink: 0; align-self: center; height: 40px;"),
        );
        let grid = elem(
            &mut mutr,
            "div",
            Some("grid"),
            None,
            Some(
                "display: grid; grid-template-columns: 100px 200px; \
                 grid-template-rows: 40px 60px; row-gap: 8px; column-gap: 12px; width: 312px;",
            ),
        );
        let cell = elem(&mut mutr, "div", Some("cell"), None, None);
        mutr.append_children(flex, &[flex_item]);
        mutr.append_children(grid, &[cell]);
        mutr.append_children(root_id, &[html]);
        mutr.append_children(html, &[body]);
        mutr.append_children(body, &[flex, grid]);
    }
    doc.resolve(0.0);

    let snapshot = doc.computed_tree_snapshot();

    let flex = find_by_id(&snapshot, "flex")
        .flex_grid
        .as_ref()
        .expect("flex");
    assert_eq!(flex.display, "flex");
    assert_eq!(flex.flex_direction.as_deref(), Some("row"));
    assert_eq!(flex.flex_wrap.as_deref(), Some("wrap"));
    assert_eq!(flex.justify_content.as_deref(), Some("space-between"));
    assert_eq!(flex.align_items.as_deref(), Some("center"));
    approx_eq(flex.row_gap.expect("row gap"), 10.0);
    approx_eq(flex.column_gap.expect("column gap"), 16.0);
    assert_eq!(flex.grid_template_columns, None);

    let flex_item = find_by_id(&snapshot, "flex-item")
        .flex_grid
        .as_ref()
        .expect("flex item");
    approx_eq(flex_item.flex_grow, 2.0);
    approx_eq(flex_item.flex_shrink, 0.0);
    assert_eq!(flex_item.align_self.as_deref(), Some("center"));

    let grid = find_by_id(&snapshot, "grid")
        .flex_grid
        .as_ref()
        .expect("grid");
    assert_eq!(grid.display, "grid");
    approx_eq(grid.row_gap.expect("grid row gap"), 8.0);
    approx_eq(grid.column_gap.expect("grid column gap"), 12.0);
    assert_eq!(grid.grid_template_columns.as_deref(), Some("100px 200px"));
    assert_eq!(grid.grid_template_rows.as_deref(), Some("40px 60px"));
}

#[test]
fn extracts_2d_and_nested_transforms_in_css_pixels() {
    // Use scale = 2.0 to verify transform translation stays in CSS pixels rather than device pixels.
    let mut doc = make_doc(800, 600, 2.0, "html, body { margin: 0; }");
    {
        let root_id = doc.root_node().id;
        let mut mutr = doc.mutate();
        let html = elem(&mut mutr, "html", None, None, None);
        let body = elem(&mut mutr, "body", None, None, None);
        let parent = elem(
            &mut mutr,
            "div",
            Some("tx-parent"),
            None,
            Some("width: 100px; height: 50px; transform: translate(20px, 10px);"),
        );
        let child = elem(
            &mut mutr,
            "div",
            Some("tx-child"),
            None,
            Some("width: 40px; height: 20px; transform-origin: 0 0; transform: scale(2, 3);"),
        );
        let plain = elem(
            &mut mutr,
            "div",
            Some("tx-plain"),
            None,
            Some("width: 10px; height: 10px;"),
        );
        mutr.append_children(child, &[plain]);
        mutr.append_children(parent, &[child]);
        mutr.append_children(root_id, &[html]);
        mutr.append_children(html, &[body]);
        mutr.append_children(body, &[parent]);
    }
    doc.resolve(0.0);

    let snapshot = doc.computed_tree_snapshot();
    approx_eq(snapshot.scale, 2.0);

    let parent_tx = find_by_id(&snapshot, "tx-parent")
        .transform
        .expect("parent transform");
    approx_eq_f64(parent_tx.a, 1.0);
    approx_eq_f64(parent_tx.b, 0.0);
    approx_eq_f64(parent_tx.c, 0.0);
    approx_eq_f64(parent_tx.d, 1.0);
    approx_eq_f64(parent_tx.e, 20.0);
    approx_eq_f64(parent_tx.f, 10.0);

    let child_tx = find_by_id(&snapshot, "tx-child")
        .transform
        .expect("child transform");
    approx_eq_f64(child_tx.a, 2.0);
    approx_eq_f64(child_tx.b, 0.0);
    approx_eq_f64(child_tx.c, 0.0);
    approx_eq_f64(child_tx.d, 3.0);
    approx_eq_f64(child_tx.e, 0.0);
    approx_eq_f64(child_tx.f, 0.0);

    assert_eq!(find_by_id(&snapshot, "tx-plain").transform, None);
}
