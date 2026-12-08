use std::sync::{
    Arc,
    atomic::{AtomicU8, AtomicUsize, Ordering},
};

use anyrender::{ImageRenderer, PaintScene};
use blitz_paint::{
    CustomPaintCallback, CustomPaintCommand,
    custom_paint::{Affine, Rect, peniko},
};
use meari::domain::host::{HostCapabilities, HostEnvironment, HostTarget, Support, VisualViewport};

use crate::{application::Renderer, domain::Viewport, infrastructure::engine::NativeRenderer};

struct ClipAndPathSurface {
    color_mode: Arc<AtomicU8>,
    calls: Arc<AtomicUsize>,
}

impl CustomPaintCallback for ClipAndPathSurface {
    fn paint(&self, scene: &mut impl PaintScene, _command: &CustomPaintCommand) {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let fill = match self.color_mode.load(Ordering::SeqCst) {
            0 => peniko::Color::from_rgb8(220, 40, 40),
            _ => peniko::Color::from_rgb8(30, 160, 80),
        };
        // Fill a huge background to verify strict clipping to the styled layout box.
        scene.fill(
            peniko::Fill::NonZero,
            Affine::IDENTITY,
            peniko::Color::from_rgb8(20, 20, 40),
            None,
            &Rect::new(-100.0, -100.0, 400.0, 400.0),
        );
        // Draw a foreground vector square in logical surface coordinates.
        scene.fill(
            peniko::Fill::NonZero,
            Affine::IDENTITY,
            fill,
            None,
            &Rect::new(0.0, 0.0, 20.0, 20.0),
        );
    }
}

fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let idx = ((y * width + x) * 4) as usize;
    [rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]]
}

#[test]
fn native_renderer_composites_custom_surface_clipped_under_html_overlay() {
    let html = r#"<!doctype html><html><body style="margin:0;background:rgb(255,255,255)">
        <div id="viewport-canvas" style="position:absolute;left:20px;top:20px;width:100px;height:80px;box-sizing:border-box;border:4px solid rgb(0,0,255);padding:6px;background:rgb(255,255,255)"></div>
        <div style="position:absolute;left:80px;top:40px;width:30px;height:30px;background:rgb(255,255,0)"></div>
    </body></html>"#;
    let vp = Viewport {
        width: 160,
        height: 120,
        dark: false,
    };
    let mut renderer = NativeRenderer::from_html(html);
    let color_mode = Arc::new(AtomicU8::new(0));
    let calls = Arc::new(AtomicUsize::new(0));
    renderer.register_custom_surface_for_element(
        1,
        "viewport-canvas",
        ClipAndPathSurface {
            color_mode: Arc::clone(&color_mode),
            calls: Arc::clone(&calls),
        },
    );
    assert_eq!(renderer.custom_paint_registry().len(), 1);

    renderer.layout(&vp, 0.0).unwrap();
    let rgba = renderer.rasterize(&vp).unwrap();
    assert!(!renderer.has_custom_surface_updates());

    // Outside the box: untouched white.
    assert_eq!(pixel(&rgba, 160, 5, 5), [255, 255, 255, 255]);
    // Border: blue.
    assert_eq!(pixel(&rgba, 160, 21, 50), [0, 0, 255, 255]);
    // Padding inside border: untouched white.
    assert_eq!(pixel(&rgba, 160, 26, 50), [255, 255, 255, 255]);
    // Content box origin is (20 + 4 + 6, 20 + 4 + 6) = (30, 30); foreground square is 30..50.
    assert_eq!(pixel(&rgba, 160, 35, 35), [220, 40, 40, 255]);
    // Content box outside the 20x20 square: dark canvas backdrop.
    assert_eq!(pixel(&rgba, 160, 65, 65), [20, 20, 40, 255]);
    // Overlying HTML panel at (80..110, 40..70) composites cleanly ON TOP of custom surface.
    assert_eq!(pixel(&rgba, 160, 95, 55), [255, 255, 0, 255]);
}

#[test]
fn canvas_only_repaint_updates_transform_and_invalidation_without_dom_restyle() {
    let html = r#"<!doctype html><html><body style="margin:0;background:rgb(255,255,255)">
        <div id="canvas" style="position:absolute;left:10px;top:10px;width:100px;height:100px;background:rgb(255,255,255)"></div>
    </body></html>"#;
    let vp = Viewport {
        width: 120,
        height: 120,
        dark: false,
    };
    let mut renderer = NativeRenderer::from_html(html);
    let color_mode = Arc::new(AtomicU8::new(0));
    let calls = Arc::new(AtomicUsize::new(0));
    renderer.register_custom_surface_for_element(
        7,
        "canvas",
        ClipAndPathSurface {
            color_mode: Arc::clone(&color_mode),
            calls: Arc::clone(&calls),
        },
    );

    renderer.layout(&vp, 0.0).unwrap();
    let initial_resolves = renderer.resolve_pass_count();
    assert_eq!(initial_resolves, 1);

    // First canvas-only repaint does NOT run Stylo/resolve_assets again.
    let frame1 = renderer.rasterize_custom_surface_update(&vp).unwrap();
    assert_eq!(renderer.resolve_pass_count(), initial_resolves);
    assert_eq!(pixel(&frame1, 120, 15, 15), [220, 40, 40, 255]);
    assert_eq!(pixel(&frame1, 120, 60, 50), [20, 20, 40, 255]);

    // Reject non-finite transform cleanly.
    assert!(
        renderer
            .set_custom_surface_transform(7, Affine::translate((f64::NAN, 0.0)))
            .is_err()
    );

    // Pan & zoom transform updates pixels cleanly without DOM restyle.
    renderer
        .set_custom_surface_transform(7, Affine::translate((30.0, 25.0)) * Affine::scale(2.0))
        .unwrap();
    assert!(renderer.has_custom_surface_updates());
    let frame2 = renderer.rasterize_custom_surface_update(&vp).unwrap();
    assert_eq!(renderer.resolve_pass_count(), initial_resolves);
    assert_eq!(pixel(&frame2, 120, 15, 15), [20, 20, 40, 255]);
    // Transformed square covers logical (30..70, 25..65) => screen (40..80, 35..75).
    assert_eq!(pixel(&frame2, 120, 60, 50), [220, 40, 40, 255]);

    // Invalidation tick updates callback output without DOM restyle.
    color_mode.store(1, Ordering::SeqCst);
    assert_eq!(renderer.invalidate_custom_surface(7), Some(1));
    let frame3 = renderer.rasterize_custom_surface_update(&vp).unwrap();
    assert_eq!(renderer.resolve_pass_count(), initial_resolves);
    assert_eq!(pixel(&frame3, 120, 60, 50), [30, 160, 80, 255]);

    // Prepared scene matches CPU rasterization identically and still skips restyle.
    let prepared = renderer.prepare_scene_with_custom_surfaces((0, 0)).unwrap();
    assert_eq!(renderer.resolve_pass_count(), initial_resolves);
    let mut cpu = anyrender_vello_cpu::VelloCpuImageRenderer::new(120, 120);
    let mut prepared_rgba = Vec::new();
    cpu.render_to_vec(
        |scene| scene.append_scene(prepared, Affine::IDENTITY),
        &mut prepared_rgba,
    );
    assert_eq!(frame3, prepared_rgba);

    // Unregistering removes the custom surface cleanly.
    assert!(renderer.unregister_custom_surface(7).is_some());
    let frame4 = renderer.rasterize_custom_surface_update(&vp).unwrap();
    assert_eq!(renderer.resolve_pass_count(), initial_resolves);
    assert_eq!(pixel(&frame4, 120, 60, 50), [255, 255, 255, 255]);
}

#[test]
fn hidpi_environment_composites_custom_surface_crisply_without_restyle() {
    let html = r#"<!doctype html><html><body style="margin:0;background:rgb(255,255,255)">
        <div id="hidpi-canvas" style="position:absolute;left:10px;top:10px;width:80px;height:80px;background:rgb(255,255,255)"></div>
    </body></html>"#;
    let mut renderer = NativeRenderer::from_html(html);
    let color_mode = Arc::new(AtomicU8::new(0));
    let calls = Arc::new(AtomicUsize::new(0));
    renderer.register_custom_surface_for_element(
        3,
        "hidpi-canvas",
        ClipAndPathSurface { color_mode, calls },
    );

    let env = HostEnvironment {
        target: HostTarget::Native,
        device_scale: 2.0,
        layout_zoom: Some(1.0),
        layout: Viewport {
            width: 100,
            height: 100,
            dark: false,
        },
        visual: VisualViewport {
            width: 100.0,
            height: 100.0,
            offset_x: 0.0,
            offset_y: 0.0,
            scale: 1.0,
        },
        safe_area: None,
        capabilities: HostCapabilities {
            client_resize: Support::Supported,
            preview_resize: Support::Unsupported,
            reduced_motion: Support::Unknown,
            contrast: Support::Unknown,
            pointer_hover: Support::Supported,
            accessibility: Support::Supported,
        },
    };
    renderer.layout_environment(&env).unwrap();
    let resolves = renderer.resolve_pass_count();

    let physical_vp = Viewport {
        width: 200,
        height: 200,
        dark: false,
    };
    let rgba = renderer
        .rasterize_custom_surface_update(&physical_vp)
        .unwrap();
    assert_eq!(renderer.resolve_pass_count(), resolves);
    // Logical origin (10, 10) * 2 = physical (20, 20); logical 20x20 square => physical 20..60.
    assert_eq!(pixel(&rgba, 200, 10, 10), [255, 255, 255, 255]);
    assert_eq!(pixel(&rgba, 200, 25, 25), [220, 40, 40, 255]);
    assert_eq!(pixel(&rgba, 200, 55, 55), [220, 40, 40, 255]);
    assert_eq!(pixel(&rgba, 200, 65, 25), [20, 20, 40, 255]);
}
