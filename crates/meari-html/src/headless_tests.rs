use crate::{HtmlDocument, headless_computed_tree};
use blitz_dom::{ComputedNodeSnapshot, ComputedTreeSnapshot, DocumentConfig};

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

fn node_by_id<'a>(snapshot: &'a ComputedTreeSnapshot, id: &str) -> &'a ComputedNodeSnapshot {
    snapshot
        .nodes
        .iter()
        .find(|n| n.id_attr.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("missing node with id `{id}`"))
}

#[test]
fn flex_layout_produces_deterministic_coordinates_and_styles() {
    let html = r#"
        <!DOCTYPE html>
        <html>
          <head><title>Flex</title></head>
          <body>
            <div id="row" class="toolbar main">
              <div id="left"></div>
              <div id="mid"></div>
              <div id="right"></div>
            </div>
          </body>
        </html>
    "#;
    let css = r#"
        html, body { margin: 0; padding: 0; }
        * { box-sizing: border-box; }
        #row {
            display: flex;
            flex-direction: row;
            justify-content: space-between;
            align-items: center;
            column-gap: 20px;
            padding: 10px 16px;
            width: 400px;
            height: 80px;
        }
        #left { width: 60px; height: 20px; }
        #mid { flex-grow: 1; height: 40px; }
        #right { width: 80px; height: 20px; align-self: flex-end; }
    "#;

    let snapshot = headless_computed_tree(html, Some(css), 800, 600, 1.0);
    assert_eq!(snapshot.viewport_width, 800);
    assert_eq!(snapshot.viewport_height, 600);
    approx_eq(snapshot.scale, 1.0);

    let row = node_by_id(&snapshot, "row");
    assert_eq!(row.tag.as_deref(), Some("div"));
    assert_eq!(row.classes, vec!["toolbar", "main"]);
    approx_eq(row.bounds.x, 0.0);
    approx_eq(row.bounds.y, 0.0);
    approx_eq(row.bounds.width, 400.0);
    approx_eq(row.bounds.height, 80.0);
    approx_eq(row.content_box.x, 16.0);
    approx_eq(row.content_box.y, 10.0);
    approx_eq(row.content_box.width, 368.0);
    approx_eq(row.content_box.height, 60.0);

    let flex = row.flex_grid.as_ref().expect("flex metadata");
    assert_eq!(flex.display, "flex");
    assert_eq!(flex.flex_direction.as_deref(), Some("row"));
    assert_eq!(flex.justify_content.as_deref(), Some("space-between"));
    assert_eq!(flex.align_items.as_deref(), Some("center"));
    approx_eq(flex.column_gap.expect("column gap"), 20.0);

    // Content width = 400 - 32 = 368; gaps = 2 * 20 = 40; left = 60, right = 80 => mid = 188.
    let left = node_by_id(&snapshot, "left");
    let mid = node_by_id(&snapshot, "mid");
    let right = node_by_id(&snapshot, "right");

    approx_eq(left.bounds.x, 16.0);
    approx_eq(left.bounds.y, 30.0); // 10 + (60 - 20) / 2
    approx_eq(left.bounds.width, 60.0);

    approx_eq(mid.bounds.x, 96.0); // 16 + 60 + 20
    approx_eq(mid.bounds.y, 20.0); // 10 + (60 - 40) / 2
    approx_eq(mid.bounds.width, 188.0);
    approx_eq(mid.flex_grid.as_ref().unwrap().flex_grow, 1.0);

    approx_eq(right.bounds.x, 304.0); // 96 + 188 + 20
    approx_eq(right.bounds.y, 50.0); // 10 + (60 - 20)
    approx_eq(right.bounds.width, 80.0);

    // Determinism check: a second run produces an identical snapshot.
    let second = headless_computed_tree(html, Some(css), 800, 600, 1.0);
    assert_eq!(snapshot, second);
}

#[test]
fn grid_layout_resolves_tracks_gaps_and_cell_boxes() {
    let html = r#"
        <div id="grid">
          <div id="c1"></div>
          <div id="c2"></div>
          <div id="c3"></div>
          <div id="c4"></div>
        </div>
    "#;
    let css = r#"
        html, body { margin: 0; padding: 0; }
        #grid {
            display: grid;
            grid-template-columns: 120px 1fr;
            grid-template-rows: 40px 60px;
            row-gap: 10px;
            column-gap: 20px;
            width: 340px;
            padding: 8px;
            box-sizing: border-box;
        }
    "#;

    let snapshot = headless_computed_tree(html, Some(css), 600, 400, 1.0);
    let grid = node_by_id(&snapshot, "grid");
    let fg = grid.flex_grid.as_ref().expect("grid metadata");
    assert_eq!(fg.display, "grid");
    approx_eq(fg.row_gap.expect("row gap"), 10.0);
    approx_eq(fg.column_gap.expect("column gap"), 20.0);
    // Content width = 340 - 16 = 324; col1 = 120, gap = 20 => col2 = 184.
    assert_eq!(fg.grid_template_columns.as_deref(), Some("120px 184px"));
    assert_eq!(fg.grid_template_rows.as_deref(), Some("40px 60px"));

    let c1 = node_by_id(&snapshot, "c1");
    let c2 = node_by_id(&snapshot, "c2");
    let c3 = node_by_id(&snapshot, "c3");
    let c4 = node_by_id(&snapshot, "c4");

    approx_eq(c1.bounds.x, 8.0);
    approx_eq(c1.bounds.y, 8.0);
    approx_eq(c1.bounds.width, 120.0);
    approx_eq(c1.bounds.height, 40.0);

    approx_eq(c2.bounds.x, 148.0); // 8 + 120 + 20
    approx_eq(c2.bounds.y, 8.0);
    approx_eq(c2.bounds.width, 184.0);
    approx_eq(c2.bounds.height, 40.0);

    approx_eq(c3.bounds.x, 8.0);
    approx_eq(c3.bounds.y, 58.0); // 8 + 40 + 10
    approx_eq(c3.bounds.height, 60.0);

    approx_eq(c4.bounds.x, 148.0);
    approx_eq(c4.bounds.y, 58.0);
    approx_eq(c4.bounds.width, 184.0);
    approx_eq(c4.bounds.height, 60.0);
}

#[test]
fn typography_colors_borders_radius_and_opacity_resolve_cleanly() {
    let html = r#"
        <article id="card" class="elevated hero">
          <h1 id="title">Display Heading</h1>
        </article>
    "#;
    let css = r#"
        html, body { margin: 0; }
        #card {
            width: 320px;
            padding: 16px;
            background-color: #112233;
            border: 3px solid #ff8800;
            border-radius: 12px;
            opacity: 0.75;
        }
        #title {
            margin: 0;
            font-family: monospace;
            font-size: 24px;
            font-weight: 600;
            line-height: 1.25;
            letter-spacing: 2px;
            text-align: right;
            color: rgb(255, 255, 255);
        }
    "#;

    let snapshot = headless_computed_tree(html, Some(css), 640, 480, 1.0);
    let card = node_by_id(&snapshot, "card");
    assert_eq!(card.tag.as_deref(), Some("article"));
    assert_eq!(card.classes, vec!["elevated", "hero"]);
    approx_eq(card.opacity, 0.75);
    approx_eq(card.border.top, 3.0);
    approx_eq(card.border.right, 3.0);
    approx_eq(card.border.bottom, 3.0);
    approx_eq(card.border.left, 3.0);
    approx_eq(card.border_radius.top_left, 12.0);
    approx_eq(card.border_radius.bottom_right, 12.0);

    let bg = card.background_color.expect("card background");
    approx_eq(bg.r, 0x11 as f32 / 255.0);
    approx_eq(bg.g, 0x22 as f32 / 255.0);
    approx_eq(bg.b, 0x33 as f32 / 255.0);
    approx_eq(bg.a, 1.0);

    let border_col = card.border_color.expect("card border color");
    approx_eq(border_col.r, 1.0);
    approx_eq(border_col.g, 0x88 as f32 / 255.0);
    approx_eq(border_col.b, 0.0);

    let title = node_by_id(&snapshot, "title");
    let typo = title.typography.as_ref().expect("title typography");
    assert!(typo.font_family.contains("monospace"));
    approx_eq(typo.font_size, 24.0);
    approx_eq(typo.font_weight, 600.0);
    approx_eq(typo.line_height.expect("line height"), 30.0);
    approx_eq(typo.letter_spacing.expect("letter spacing"), 2.0);
    assert_eq!(typo.text_align, "right");
    let text_col = typo.color.expect("title color");
    approx_eq(text_col.r, 1.0);
    approx_eq(text_col.g, 1.0);
    approx_eq(text_col.b, 1.0);

    let text_node = snapshot
        .nodes
        .iter()
        .find(|n| n.parent_id == Some(title.node_id) && n.text.is_some())
        .expect("title text node");
    assert_eq!(text_node.text.as_deref(), Some("Display Heading"));
}

#[test]
fn nested_transforms_and_resolve_and_snapshot_match_headless_helper() {
    let html = r#"
        <!DOCTYPE html>
        <html>
          <head>
            <style>
              html, body { margin: 0; }
              #outer {
                width: 200px;
                height: 100px;
                transform: translate(30px, 40px);
              }
              #inner {
                width: 100px;
                height: 50px;
                transform-origin: 0 0;
                transform: rotate(90deg);
              }
              #leaf {
                width: 20px;
                height: 20px;
                transform-origin: 50% 50%;
                transform: scale(2);
              }
            </style>
          </head>
          <body>
            <div id="outer">
              <div id="inner">
                <div id="leaf"></div>
              </div>
            </div>
          </body>
        </html>
    "#;

    let via_helper = headless_computed_tree(html, None, 600, 400, 1.0);
    let mut doc = HtmlDocument::from_html(html, DocumentConfig::default());
    let via_method = doc.resolve_and_snapshot(600, 400, 1.0);
    assert_eq!(via_helper, via_method);

    let outer_tx = node_by_id(&via_helper, "outer")
        .transform
        .expect("outer transform");
    approx_eq_f64(outer_tx.a, 1.0);
    approx_eq_f64(outer_tx.d, 1.0);
    approx_eq_f64(outer_tx.e, 30.0);
    approx_eq_f64(outer_tx.f, 40.0);

    // 90deg clockwise rotation around (0, 0): [cos 90, sin 90, -sin 90, cos 90, 0, 0] = [0, 1, -1, 0, 0, 0].
    let inner_tx = node_by_id(&via_helper, "inner")
        .transform
        .expect("inner transform");
    approx_eq_f64(inner_tx.a, 0.0);
    approx_eq_f64(inner_tx.b, 1.0);
    approx_eq_f64(inner_tx.c, -1.0);
    approx_eq_f64(inner_tx.d, 0.0);
    approx_eq_f64(inner_tx.e, 0.0);
    approx_eq_f64(inner_tx.f, 0.0);

    // scale(2) around center (10, 10) of 20x20 box: [2, 0, 0, 2, -10, -10].
    let leaf_tx = node_by_id(&via_helper, "leaf")
        .transform
        .expect("leaf transform");
    approx_eq_f64(leaf_tx.a, 2.0);
    approx_eq_f64(leaf_tx.b, 0.0);
    approx_eq_f64(leaf_tx.c, 0.0);
    approx_eq_f64(leaf_tx.d, 2.0);
    approx_eq_f64(leaf_tx.e, -10.0);
    approx_eq_f64(leaf_tx.f, -10.0);
}

#[test]
fn absolute_positioning_percentage_radius_and_inline_spans_resolve() {
    let html = r#"
        <div id="stage">
          <div id="badge"></div>
          <p id="copy">Hello <span id="accent">world</span></p>
        </div>
    "#;
    let css = r#"
        html, body { margin: 0; padding: 0; }
        #stage {
            position: relative;
            margin: 15px 0 0 25px;
            width: 300px;
            height: 200px;
            padding: 10px;
            border: 4px solid #333;
            box-sizing: border-box;
        }
        #badge {
            position: absolute;
            top: 20px;
            left: 30px;
            width: 80px;
            height: 80px;
            border-radius: 50%;
            background-color: #00aa88;
        }
        #copy {
            margin: 0;
            font-size: 16px;
        }
    "#;

    let snapshot = headless_computed_tree(html, Some(css), 600, 400, 1.0);

    // #stage border-box starts at (25, 15) with 4px border -> padding-box starts at (29, 19).
    // #badge is position: absolute; left: 30px; top: 20px relative to #stage padding-box -> (59, 39).
    let badge = node_by_id(&snapshot, "badge");
    approx_eq(badge.bounds.x, 59.0);
    approx_eq(badge.bounds.y, 39.0);
    approx_eq(badge.bounds.width, 80.0);
    approx_eq(badge.bounds.height, 80.0);
    approx_eq(badge.border_radius.top_left, 40.0);
    approx_eq(badge.border_radius.top_right, 40.0);
    approx_eq(badge.border_radius.bottom_right, 40.0);
    approx_eq(badge.border_radius.bottom_left, 40.0);

    // Non-atomic inline <span> gets its fragment rect from the enclosing inline root.
    let accent = node_by_id(&snapshot, "accent");
    assert_eq!(accent.tag.as_deref(), Some("span"));
    assert!(
        accent.bounds.width > 0.0,
        "inline span should have non-zero width"
    );
    assert!(
        accent.bounds.height > 0.0,
        "inline span should have non-zero height"
    );
    assert!(accent.bounds.x >= 39.0); // >= stage x (25) + border (4) + padding (10)
    assert!(accent.bounds.y >= 29.0); // >= stage y (15) + border (4) + padding (10)
}
