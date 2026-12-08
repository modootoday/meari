//! End-to-end tests for `@container`, `filter` `currentColor`, `backdrop-filter: blur(...)`,
//! deterministic `TimelineClock` animation stepping, and native form chrome painting.
use meari::domain::timeline::TimelineClock;
use meari_native::{
    application::Renderer, domain::Viewport, infrastructure::engine::NativeRenderer,
};

fn px(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let idx = ((y * width + x) * 4) as usize;
    [rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]]
}

#[test]
fn native_renderer_resolves_container_query_breakpoints_and_repaints() {
    let html = r#"<!doctype html><style>
        body { margin: 0; background: rgb(255,255,255); }
        .wrap { container-type: inline-size; }
        #card { width: 80px; height: 30px; background: rgb(220, 38, 38); }
        @container (width >= 240px) {
            #card { width: 180px; height: 50px; background: rgb(37, 99, 235); }
        }
    </style><div id="wrap" class="wrap" style="width:200px"><div id="card"></div></div>"#;
    let vp = Viewport {
        width: 400,
        height: 120,
        dark: false,
    };
    let mut engine = NativeRenderer::from_html(html);
    engine.layout(&vp, 0.0).unwrap();
    let narrow = engine.bounds("card").unwrap();
    assert_eq!((narrow.width, narrow.height), (80.0, 30.0));
    let pixels_narrow = engine.rasterize(&vp).unwrap();
    assert_eq!(px(&pixels_narrow, 400, 10, 10), [220, 38, 38, 255]);

    let wrap_id = engine.document.get_element_by_id("wrap").unwrap();
    engine
        .document
        .set_style_property(wrap_id, "width", "320px");
    engine.layout(&vp, 0.0).unwrap();
    let wide = engine.bounds("card").unwrap();
    assert_eq!((wide.width, wide.height), (180.0, 50.0));
    let pixels_wide = engine.rasterize(&vp).unwrap();
    assert_eq!(px(&pixels_wide, 400, 10, 10), [37, 99, 235, 255]);
}

#[test]
fn native_renderer_steps_css_transition_and_keyframes_deterministically() {
    let html = r#"<!doctype html><style>
        body { margin: 0; background: rgb(255,255,255); }
        @keyframes pulse-mid { 0% { opacity: 1; } 50% { opacity: 0.2; } 100% { opacity: 1; } }
        #pulse { width: 40px; height: 40px; background: rgb(0,0,0); animation: pulse-mid 1000ms steps(4, end) infinite; }
        #fade { width: 40px; height: 40px; background: rgb(0,0,0); opacity: 1; transition: opacity 400ms linear; }
    </style><div id="pulse"></div><div id="fade"></div>"#;
    let vp = Viewport {
        width: 120,
        height: 120,
        dark: false,
    };
    let mut engine = NativeRenderer::from_html(html);
    engine
        .set_timeline_clock(TimelineClock::deterministic(200))
        .unwrap();
    engine.layout(&vp, 0.0).unwrap();

    // Trigger a CSS transition on #fade at t=0.0.
    let fade_id = engine.document.get_element_by_id("fade").unwrap();
    engine.document.set_style_property(fade_id, "opacity", "0");
    engine.layout(&vp, 0.0).unwrap();

    // Advance deterministically to 200ms (transition midpoint) and 600ms (stepped keyframe midpoint).
    let step200 = engine.step_timeline(&vp).unwrap();
    assert_eq!(step200.advanced_to_ms, 200);
    let fade_opacity = engine
        .document
        .get_node(fade_id)
        .unwrap()
        .primary_styles()
        .unwrap()
        .get_effects()
        .opacity;
    assert!(
        (fade_opacity - 0.5).abs() < 0.08,
        "transition midpoint at 200ms={fade_opacity}"
    );

    let step600 = engine.advance_timeline(&vp, Some(600)).unwrap();
    assert_eq!(step600.advanced_to_ms, 600);
    let pixels = engine.rasterize(&vp).unwrap();
    let pulse_px = px(&pixels, 120, 20, 20);
    // Black over white at ~0.2 opacity yields light gray (~204, 204, 204).
    assert!(
        pulse_px[0] > 180 && pulse_px[0] < 230,
        "stepped keyframe midpoint pixel={pulse_px:?}"
    );
}

#[test]
fn native_renderer_paints_backdrop_blur_current_color_shadow_and_form_chrome() {
    let html = r##"<!doctype html><style>
        body { margin: 0; background: rgb(255,255,255); font-size: 14px; }
    </style>
    <div style="position:absolute;left:0;top:0;width:60px;height:60px;background:rgb(255,0,0)"></div>
    <div style="position:absolute;left:60px;top:0;width:60px;height:60px;background:rgb(0,0,255)"></div>
    <div style="position:absolute;left:30px;top:10px;width:60px;height:40px;backdrop-filter:blur(8px);background:rgba(255,255,255,0.2)"></div>
    <div style="position:absolute;left:140px;top:10px;width:24px;height:24px;background:rgb(0,180,0);color:rgb(255,0,0);filter:drop-shadow(8px 0px 0px currentColor)"></div>
    <input id="rng" type="range" min="0" max="100" value="60" style="position:absolute;left:10px;top:80px;width:120px;height:24px" />
    <input id="clr" type="color" value="#16a34a" style="position:absolute;left:10px;top:120px;width:48px;height:24px;border:1px solid rgb(200,200,200);padding:2px;box-sizing:border-box" />
    <select id="sel" style="position:absolute;left:80px;top:120px;border:1px solid rgb(200,200,200);background:rgb(255,255,255);padding:2px 6px">
        <option value="grid" selected>Grid</option>
        <option value="list">List Selection</option>
    </select>"##;
    let vp = Viewport {
        width: 240,
        height: 180,
        dark: false,
    };
    let mut engine = NativeRenderer::from_html(html);
    engine.layout(&vp, 0.0).unwrap();
    let sel_bounds = engine.bounds("sel").unwrap();
    assert!(
        sel_bounds.width > 60.0,
        "select intrinsic bounds {sel_bounds:?}"
    );

    let gpu_safe = engine.prepare_gpu_safe_scene((0, 0)).unwrap();
    assert!(!meari_native::infrastructure::engine::filter_fallback::lower_scene_for_gpu(&gpu_safe, 240, 180)
        .commands
        .iter()
        .any(|cmd| matches!(cmd, anyrender::recording::RenderCommand::PushLayer(l) if l.filter.is_some() || l.backdrop_filter.is_some())));

    let pixels = engine.rasterize(&vp).unwrap();
    let blur_seam = px(&pixels, 240, 60, 30);
    assert!(
        blur_seam[0] > 40 && blur_seam[2] > 40,
        "blur seam {blur_seam:?}"
    );

    let shadow_px = px(&pixels, 240, 168, 22);
    assert!(
        shadow_px[0] > 200 && shadow_px[1] < 40,
        "currentColor shadow {shadow_px:?}"
    );

    let clr_px = px(&pixels, 240, 34, 132);
    assert!(
        clr_px[1] > 140 && clr_px[0] < 60 && clr_px[2] < 100,
        "color swatch {clr_px:?}"
    );

    let rng_fill = px(&pixels, 240, 35, 92);
    assert!(
        rng_fill[2] > 210 && rng_fill[0] < 40,
        "range fill {rng_fill:?}"
    );
}
