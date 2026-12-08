// Meari: offscreen pixel tests for `filter` `currentColor`, `backdrop-filter: blur(...)`, `accent-color`, and native form chrome.
use crate::{
    backdrop_filter::{SceneRasterizer, composite_scene_with_filters},
    prepare_scene_checked,
};
use anyrender::{ImageRenderer, PaintScene, Scene, recording::RenderCommand};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::DocumentConfig;
use blitz_html::HtmlDocument;
use blitz_traits::shell::{ColorScheme, Viewport};
use kurbo::Affine;

struct CpuRasterizer {
    renderer: VelloCpuImageRenderer,
}

impl CpuRasterizer {
    fn new(width: u32, height: u32) -> Self {
        Self {
            renderer: VelloCpuImageRenderer::new(width, height),
        }
    }
}

impl SceneRasterizer for CpuRasterizer {
    fn rasterize_commands(
        &mut self,
        commands: &[RenderCommand],
        width: u32,
        height: u32,
    ) -> Vec<u8> {
        self.renderer.reset();
        let mut scene = Scene::new();
        scene.commands.extend_from_slice(commands);
        let mut rgba = Vec::new();
        self.renderer.render_to_vec(
            |painter| painter.append_scene(scene, Affine::IDENTITY),
            &mut rgba,
        );
        let _ = (width, height);
        rgba
    }
}

fn render_html_pixels(html: &str, width: u32, height: u32) -> Vec<u8> {
    let mut doc = HtmlDocument::from_html(
        html,
        DocumentConfig {
            viewport: Some(Viewport::new(width, height, 1.0, ColorScheme::Light)),
            ..Default::default()
        },
    );
    doc.resolve(0.0);
    let scene = prepare_scene_checked(&mut doc, 1.0, width, height, 0, 0).unwrap();
    let mut rasterizer = CpuRasterizer::new(width, height);
    composite_scene_with_filters(&scene, width, height, &mut rasterizer)
}

fn px(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let idx = ((y * width + x) * 4) as usize;
    [rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]]
}

#[test]
fn drop_shadow_resolves_element_current_color() {
    let html = r#"<!doctype html><style>body{margin:0;background:rgb(255,255,255)}</style>
        <div style="position:absolute;left:10px;top:10px;width:24px;height:24px;background:rgb(0,0,255);color:rgb(255,0,0);filter:drop-shadow(10px 0px 0px currentColor)"></div>"#;
    let rgba = render_html_pixels(html, 80, 50);
    // Element box at (20, 20) is blue.
    assert_eq!(px(&rgba, 80, 20, 20), [0, 0, 255, 255]);
    // Hard shadow shifted +10px right at (38, 20) must be red (`currentColor`), not black.
    let shadow = px(&rgba, 80, 38, 20);
    assert!(
        shadow[0] > 230 && shadow[1] < 20 && shadow[2] < 20,
        "shadow={shadow:?}"
    );
}

#[test]
fn backdrop_filter_blur_blends_red_and_blue_backdrop_on_vello_cpu() {
    let html = r#"<!doctype html><style>body{margin:0;background:rgb(255,255,255)}</style>
        <div style="position:absolute;left:0;top:0;width:60px;height:80px;background:rgb(255,0,0)"></div>
        <div style="position:absolute;left:60px;top:0;width:60px;height:80px;background:rgb(0,0,255)"></div>
        <div style="position:absolute;left:30px;top:15px;width:60px;height:50px;backdrop-filter:blur(8px);background:rgba(255,255,255,0.2)"></div>"#;
    let rgba = render_html_pixels(html, 120, 80);
    // Right across the red/blue seam inside the frosted overlay (x=60, y=40), blur mixes red and blue.
    let seam = px(&rgba, 120, 60, 40);
    assert!(seam[0] > 40 && seam[2] > 40, "blurred seam={seam:?}");
    // Outside the overlay (x=10, y=5), backdrop stays pure red.
    assert_eq!(px(&rgba, 120, 10, 5), [255, 0, 0, 255]);
}

#[test]
fn native_form_chrome_paints_accent_color_select_swatch_and_range() {
    let html = r##"<!doctype html><style>body{margin:0;background:rgb(255,255,255);font-size:14px}</style>
        <input id="chk" type="checkbox" checked style="position:absolute;left:10px;top:10px;width:16px;height:16px;margin:0;accent-color:rgb(220,38,38)" />
        <input id="clr" type="color" value="#2563eb" style="position:absolute;left:10px;top:40px;width:48px;height:24px;border:1px solid rgb(200,200,200);padding:2px;background:rgb(255,255,255);box-sizing:border-box" />
        <input id="rng" type="range" min="0" max="100" value="60" style="position:absolute;left:10px;top:80px;width:120px;height:24px;border:0 solid;padding:0;background:transparent" />
        <select id="sel" style="position:absolute;left:10px;top:120px;width:120px;height:28px;border:1px solid rgb(200,200,200);background:rgb(255,255,255);padding:2px 6px;box-sizing:border-box">
            <option value="grid" selected>Grid</option>
            <option value="list">List</option>
        </select>"##;
    let rgba = render_html_pixels(html, 160, 170);

    // Checkbox border/fill uses resolved accent-color rgb(220, 38, 38).
    let chk_px = px(&rgba, 160, 12, 12);
    assert!(
        chk_px[0] > 190 && chk_px[1] < 70 && chk_px[2] < 70,
        "checkbox={chk_px:?}"
    );

    // Color input swatch inside padding/border box is #2563eb (37, 99, 235).
    let clr_px = px(&rgba, 160, 30, 52);
    assert!(
        clr_px[0] < 60 && clr_px[1] > 70 && clr_px[2] > 210,
        "color={clr_px:?}"
    );

    // Range input filled left portion (x=35, y=92) has Chromium default accent blue (#0075ff).
    let rng_fill = px(&rgba, 160, 35, 92);
    assert!(
        rng_fill[0] < 30 && rng_fill[1] > 90 && rng_fill[2] > 220,
        "range fill={rng_fill:?}"
    );
    // Range input unfilled right track (x=115, y=92) is light gray #efefef.
    let rng_track = px(&rgba, 160, 115, 92);
    assert!(
        rng_track[0] > 220 && rng_track[1] > 220 && rng_track[2] > 220,
        "range track={rng_track:?}"
    );

    // Select renders non-white ink pixels in both the text area and right chevron area.
    let mut text_ink = 0usize;
    for y in 124..144 {
        for x in 16..95 {
            let p = px(&rgba, 160, x, y);
            if p[0] < 200 || p[1] < 200 || p[2] < 200 {
                text_ink += 1;
            }
        }
    }
    assert!(
        text_ink > 10,
        "expected <select> option label ink pixels, got {text_ink}"
    );

    let mut chevron_ink = 0usize;
    for y in 126..142 {
        for x in 108..126 {
            let p = px(&rgba, 160, x, y);
            if p[0] < 200 || p[1] < 200 || p[2] < 200 {
                chevron_ink += 1;
            }
        }
    }
    assert!(
        chevron_ink > 5,
        "expected <select> chevron ink pixels, got {chevron_ink}"
    );
}
