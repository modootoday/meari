use std::sync::{
    Arc,
    atomic::{AtomicU8, AtomicUsize, Ordering},
};

use anyrender::{ImageRenderer as _, Paint, PaintRef, PaintScene, ResourceId, Scene};
use blitz_dom::{DocumentConfig, NodeId};
use blitz_html::HtmlDocument;
use blitz_traits::shell::{ColorScheme, Viewport};
use kurbo::{Affine, BezPath, Rect};
use peniko::{Color, Fill, ImageBrush, ImageSampler};

use super::*;
use crate::checked_recording::CheckedRecording;

struct TestSurface;

impl CustomPaintCallback for TestSurface {
    fn paint(&self, scene: &mut impl PaintScene, command: &CustomPaintCommand) {
        scene.fill(
            Fill::NonZero,
            command.viewport_transform,
            Color::BLACK,
            None,
            &command.content_rect,
        );
    }
}

struct OversizedVectorSurface;

impl CustomPaintCallback for OversizedVectorSurface {
    fn paint(&self, scene: &mut impl PaintScene, _command: &CustomPaintCommand) {
        // Deliberately paint far outside the element's bounds to prove strict clipping.
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgb8(255, 0, 0),
            None,
            &Rect::new(-200.0, -200.0, 500.0, 500.0),
        );
        let mut path = BezPath::new();
        path.move_to((0.0, 0.0));
        path.line_to((400.0, 400.0));
        scene.stroke(
            &kurbo::Stroke::new(4.0),
            Affine::IDENTITY,
            Color::from_rgb8(255, 255, 0),
            None,
            &path,
        );
    }
}

struct SolidFillSurface(Color);

impl CustomPaintCallback for SolidFillSurface {
    fn paint(&self, scene: &mut impl PaintScene, command: &CustomPaintCommand) {
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            self.0,
            None,
            &command.content_rect,
        );
    }
}

struct DynamicSquareSurface {
    paint_calls: Arc<AtomicUsize>,
    color_mode: Arc<AtomicU8>,
}

impl CustomPaintCallback for DynamicSquareSurface {
    fn paint(&self, scene: &mut impl PaintScene, _command: &CustomPaintCommand) {
        self.paint_calls.fetch_add(1, Ordering::SeqCst);
        let color = match self.color_mode.load(Ordering::SeqCst) {
            0 => Color::from_rgb8(255, 0, 0),
            _ => Color::from_rgb8(0, 0, 255),
        };
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            color,
            None,
            &Rect::new(0.0, 0.0, 20.0, 20.0),
        );
    }
}

struct ForbiddenBrushSurface {
    use_resource: bool,
}

impl CustomPaintCallback for ForbiddenBrushSurface {
    fn paint(&self, scene: &mut impl PaintScene, command: &CustomPaintCommand) {
        if self.use_resource {
            let brush: PaintRef<'_> = Paint::Resource(ImageBrush {
                image: ResourceId::new(),
                sampler: ImageSampler::default(),
            });
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                brush,
                None,
                &command.content_rect,
            );
        } else {
            let custom = "forbidden custom paint".to_owned();
            let brush: PaintRef<'_> = Paint::Custom(&custom as &(dyn std::any::Any + Send + Sync));
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                brush,
                None,
                &command.content_rect,
            );
        }
    }
}

fn layout_html(html: &str, width: u32, height: u32, scale: f32) -> HtmlDocument {
    let mut doc = HtmlDocument::from_html(html, DocumentConfig::default());
    doc.set_viewport(Viewport::new(width, height, scale, ColorScheme::Light));
    doc.resolve(0.0);
    doc
}

fn render_direct_cpu(
    doc: &mut HtmlDocument,
    scale: f64,
    width: u32,
    height: u32,
    registry: &CustomPaintRegistry,
) -> Vec<u8> {
    let mut renderer = anyrender_vello_cpu::VelloCpuImageRenderer::new(width, height);
    let mut rgba = Vec::new();
    let mut result = Ok(());
    renderer.render_to_vec(
        |scene| {
            result = paint_scene_checked_with_custom_surfaces(
                scene, doc, scale, width, height, 0, 0, registry,
            );
        },
        &mut rgba,
    );
    result.unwrap();
    rgba
}

fn render_prepared_cpu(
    doc: &mut HtmlDocument,
    scale: f64,
    width: u32,
    height: u32,
    registry: &CustomPaintRegistry,
) -> Vec<u8> {
    let prepared =
        prepare_scene_checked_with_custom_surfaces(doc, scale, width, height, 0, 0, registry)
            .unwrap();
    let mut renderer = anyrender_vello_cpu::VelloCpuImageRenderer::new(width, height);
    let mut rgba = Vec::new();
    renderer.render_to_vec(
        |scene| {
            scene.append_scene(prepared, Affine::IDENTITY);
        },
        &mut rgba,
    );
    rgba
}

fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let idx = ((y * width + x) * 4) as usize;
    [rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]]
}

#[test]
fn registry_erases_callback_into_scene_and_tracks_invalidations() {
    let mut registry = CustomPaintRegistry::new();
    assert!(registry.is_empty());
    registry.register_callback(7, Some(NodeId::from_u64(1)), TestSurface);
    assert_eq!(registry.len(), 1);
    assert_eq!(registry.invalidate(7), Some(1));

    let surface = registry.get(7).unwrap();
    let command = CustomPaintCommand {
        surface_id: 7,
        node_id: NodeId::from_u64(1),
        clip_rect: Rect::new(0.0, 0.0, 32.0, 32.0),
        content_rect: Rect::new(0.0, 0.0, 32.0, 32.0),
        viewport_size: (32, 32),
        dpi_scale: 1.0,
        viewport_transform: Affine::IDENTITY,
        invalidation_tick: surface.invalidation_tick,
    };
    let mut scene = Scene::new();
    surface.paint(&mut scene, &command);
    assert_eq!(scene.commands.len(), 1);

    let mut doc = HtmlDocument::from_html(
        "<!doctype html><html><body><div>ok</div></body></html>",
        DocumentConfig::default(),
    );
    doc.resolve(0.0);
    let prepared =
        prepare_scene_checked_with_custom_surfaces(&mut doc, 1.0, 64, 64, 0, 0, &registry).unwrap();
    assert!(!prepared.commands.is_empty());
    let _renderer = anyrender_vello_cpu::VelloCpuImageRenderer::new(64, 64);
}

#[test]
fn custom_surface_is_strictly_clipped_to_styled_box_and_matches_prepared_scene() {
    let html = r#"<!doctype html><html><body style="margin:0;background:rgb(255,255,255)">
        <div id="stage" style="position:absolute;left:20px;top:20px;width:80px;height:60px;box-sizing:border-box;border:4px solid rgb(0,0,255);padding:4px;border-radius:16px;background:rgb(255,255,255)"></div>
    </body></html>"#;
    let mut doc = layout_html(html, 140, 120, 1.0);
    let node_id = doc.get_element_by_id("stage").unwrap();

    let mut registry = CustomPaintRegistry::new();
    registry.register_callback(1, Some(node_id), OversizedVectorSurface);

    let direct = render_direct_cpu(&mut doc, 1.0, 140, 120, &registry);
    let prepared = render_prepared_cpu(&mut doc, 1.0, 140, 120, &registry);
    assert_eq!(
        direct, prepared,
        "direct CPU paint and CheckedRecording prepared scene must composite identically"
    );

    // Outside box must remain untouched white.
    assert_eq!(pixel(&direct, 140, 10, 10), [255, 255, 255, 255]);
    assert_eq!(pixel(&direct, 140, 115, 50), [255, 255, 255, 255]);
    // Border must remain blue.
    assert_eq!(pixel(&direct, 140, 21, 50), [0, 0, 255, 255]);
    // Padding strip inside border must remain white (strictly clipped to content box).
    assert_eq!(pixel(&direct, 140, 26, 50), [255, 255, 255, 255]);
    // Corner clipped by border-radius must NOT be red.
    assert_ne!(pixel(&direct, 140, 29, 29), [255, 0, 0, 255]);
    // Interior of content box (away from diagonal stroke) must be solid red.
    assert_eq!(pixel(&direct, 140, 75, 45), [255, 0, 0, 255]);
}

#[test]
fn overlying_dom_children_and_later_siblings_composite_on_top() {
    let html = r#"<!doctype html><html><body style="margin:0;background:rgb(255,255,255)">
        <div data-meari-surface="42" style="position:relative;width:120px;height:80px">
            <div style="position:absolute;left:10px;top:10px;width:30px;height:20px;background:rgb(255,0,0)"></div>
        </div>
        <div style="position:absolute;left:70px;top:20px;width:30px;height:30px;background:rgb(0,0,255)"></div>
    </body></html>"#;
    let mut doc = layout_html(html, 140, 100, 1.0);

    let mut registry = CustomPaintRegistry::new();
    registry.register_callback(42, None, SolidFillSurface(Color::from_rgb8(0, 200, 0)));

    let rgba = render_direct_cpu(&mut doc, 1.0, 140, 100, &registry);
    // Exposed custom surface pixels are green.
    assert_eq!(pixel(&rgba, 140, 55, 40), [0, 200, 0, 255]);
    // Child element composites on top of the custom surface.
    assert_eq!(pixel(&rgba, 140, 20, 20), [255, 0, 0, 255]);
    // Later HTML sibling panel composites on top of the custom surface.
    assert_eq!(pixel(&rgba, 140, 85, 35), [0, 0, 255, 255]);
    // Outside the surface remains white.
    assert_eq!(pixel(&rgba, 140, 130, 50), [255, 255, 255, 255]);
}

#[test]
fn hidpi_pan_zoom_invalidation_and_scene_cache_work_without_dom_restyle() {
    let html = r#"<!doctype html><html><body style="margin:0;background:rgb(255,255,255)">
        <div id="canvas-box" style="position:absolute;left:10px;top:10px;width:80px;height:80px;background:rgb(255,255,255)"></div>
    </body></html>"#;
    // Physical viewport 200x200 at scale 2.0 => 100x100 logical CSS px.
    // Surface box occupies logical (10..90, 10..90) => physical (20..180, 20..180).
    let mut doc = layout_html(html, 200, 200, 2.0);
    let paint_calls = Arc::new(AtomicUsize::new(0));
    let color_mode = Arc::new(AtomicU8::new(0));

    let mut registry = CustomPaintRegistry::new();
    registry.register_for_element(
        9,
        "canvas-box",
        DynamicSquareSurface {
            paint_calls: Arc::clone(&paint_calls),
            color_mode: Arc::clone(&color_mode),
        },
    );

    // Frame 1: scale = 2.0, identity transform => logical 0..20 maps to physical 20..60.
    let frame1 = render_direct_cpu(&mut doc, 2.0, 200, 200, &registry);
    assert_eq!(paint_calls.load(Ordering::SeqCst), 1);
    assert_eq!(pixel(&frame1, 200, 25, 25), [255, 0, 0, 255]);
    assert_eq!(pixel(&frame1, 200, 55, 55), [255, 0, 0, 255]);
    assert_eq!(pixel(&frame1, 200, 65, 25), [255, 255, 255, 255]);

    // Frame 2: unchanged key hits scene cache without re-running callback.
    let frame2 = render_direct_cpu(&mut doc, 2.0, 200, 200, &registry);
    assert_eq!(paint_calls.load(Ordering::SeqCst), 1);
    assert_eq!(frame1, frame2);

    // Frame 3: pan (30, 20) + 2x zoom => logical 0..20 maps to logical 30..70 x 20..60
    // => physical (20 + 60..20 + 140, 20 + 40..20 + 120) = (80..160, 60..140).
    registry.set_viewport_transform(9, Affine::translate((30.0, 20.0)) * Affine::scale(2.0));
    let frame3 = render_direct_cpu(&mut doc, 2.0, 200, 200, &registry);
    assert_eq!(paint_calls.load(Ordering::SeqCst), 2);
    assert_eq!(pixel(&frame3, 200, 25, 25), [255, 255, 255, 255]);
    assert_eq!(pixel(&frame3, 200, 100, 100), [255, 0, 0, 255]);
    assert_eq!(pixel(&frame3, 200, 155, 135), [255, 0, 0, 255]);

    // Frame 4: invalidate tick updates color to blue without DOM restyle.
    color_mode.store(1, Ordering::SeqCst);
    assert_eq!(registry.invalidate(9), Some(1));
    let frame4 = render_direct_cpu(&mut doc, 2.0, 200, 200, &registry);
    assert_eq!(paint_calls.load(Ordering::SeqCst), 3);
    assert_eq!(pixel(&frame4, 200, 100, 100), [0, 0, 255, 255]);
}

#[test]
fn checked_recording_rejects_custom_and_resource_brushes_in_custom_surfaces() {
    let html = r#"<!doctype html><html><body style="margin:0">
        <div id="bad" style="width:40px;height:40px"></div>
    </body></html>"#;
    let mut doc = layout_html(html, 64, 64, 1.0);

    for use_resource in [false, true] {
        let mut registry = CustomPaintRegistry::new();
        registry.register_for_element(1, "bad", ForbiddenBrushSurface { use_resource });
        assert!(
            prepare_scene_checked_with_custom_surfaces(&mut doc, 1.0, 64, 64, 0, 0, &registry)
                .is_err()
        );
    }

    // Also verify CheckedRecording::append_scene rejects Scene commands carrying Paint::Resource.
    let mut sub = Scene::new();
    let res_brush: PaintRef<'_> = Paint::Resource(ImageBrush {
        image: ResourceId::new(),
        sampler: ImageSampler::default(),
    });
    sub.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        res_brush,
        None,
        &Rect::new(0.0, 0.0, 10.0, 10.0),
    );
    let mut recorder = CheckedRecording::default();
    recorder.append_scene(sub, Affine::IDENTITY);
    assert!(recorder.finish().is_err());
}
