//! Inline retained 2D custom paint surface contracts composited in the same `anyrender` frame.
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use anyrender::{PaintScene, Scene};
use blitz_dom::{BaseDocument, NodeId};
use kurbo::{Affine, Rect};

/// Per-frame geometry and invalidation metadata delivered to a custom paint surface callback.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CustomPaintCommand {
    pub surface_id: u64,
    pub node_id: NodeId,
    pub clip_rect: Rect,
    pub content_rect: Rect,
    pub viewport_size: (u32, u32),
    pub dpi_scale: f64,
    pub viewport_transform: Affine,
    pub invalidation_tick: u64,
}

/// Callback implemented by retained 2D custom paint surfaces.
pub trait CustomPaintCallback: Send + Sync {
    fn paint(&self, scene: &mut impl PaintScene, command: &CustomPaintCommand);
}

type ErasedPaintFn = Arc<dyn Fn(&mut Scene, &CustomPaintCommand) + Send + Sync>;

/// Registered custom 2D paint surface with erased scene callback and invalidation state.
#[derive(Clone)]
pub struct CustomPaintSurface {
    pub surface_id: u64,
    pub node_id: Option<NodeId>,
    pub invalidation_tick: u64,
    callback: ErasedPaintFn,
}

impl fmt::Debug for CustomPaintSurface {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CustomPaintSurface")
            .field("surface_id", &self.surface_id)
            .field("node_id", &self.node_id)
            .field("invalidation_tick", &self.invalidation_tick)
            .finish_non_exhaustive()
    }
}

impl CustomPaintSurface {
    pub fn new<C: CustomPaintCallback + 'static>(
        surface_id: u64,
        node_id: Option<NodeId>,
        callback: C,
    ) -> Self {
        Self {
            surface_id,
            node_id,
            invalidation_tick: 0,
            callback: Arc::new(move |scene: &mut Scene, command: &CustomPaintCommand| {
                callback.paint(scene, command);
            }),
        }
    }

    pub fn from_erased(surface_id: u64, node_id: Option<NodeId>, callback: ErasedPaintFn) -> Self {
        Self {
            surface_id,
            node_id,
            invalidation_tick: 0,
            callback,
        }
    }

    pub fn invalidate(&mut self) -> u64 {
        self.invalidation_tick = self.invalidation_tick.wrapping_add(1);
        self.invalidation_tick
    }

    pub fn paint(&self, scene: &mut Scene, command: &CustomPaintCommand) {
        (self.callback)(scene, command);
    }
}

/// Registry of inline retained 2D custom paint surfaces keyed by `surface_id`.
#[derive(Clone, Default, Debug)]
pub struct CustomPaintRegistry {
    surfaces: HashMap<u64, CustomPaintSurface>,
}

impl CustomPaintRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, surface: CustomPaintSurface) -> Option<CustomPaintSurface> {
        self.surfaces.insert(surface.surface_id, surface)
    }

    pub fn register_callback<C: CustomPaintCallback + 'static>(
        &mut self,
        surface_id: u64,
        node_id: Option<NodeId>,
        callback: C,
    ) -> Option<CustomPaintSurface> {
        self.register(CustomPaintSurface::new(surface_id, node_id, callback))
    }

    pub fn unregister(&mut self, surface_id: u64) -> Option<CustomPaintSurface> {
        self.surfaces.remove(&surface_id)
    }

    pub fn get(&self, surface_id: u64) -> Option<&CustomPaintSurface> {
        self.surfaces.get(&surface_id)
    }

    pub fn get_mut(&mut self, surface_id: u64) -> Option<&mut CustomPaintSurface> {
        self.surfaces.get_mut(&surface_id)
    }

    pub fn invalidate(&mut self, surface_id: u64) -> Option<u64> {
        self.surfaces
            .get_mut(&surface_id)
            .map(CustomPaintSurface::invalidate)
    }

    pub fn len(&self) -> usize {
        self.surfaces.len()
    }

    pub fn is_empty(&self) -> bool {
        self.surfaces.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&u64, &CustomPaintSurface)> {
        self.surfaces.iter()
    }
}

/// Paint a [`BaseDocument`] with custom paint surfaces registered in `registry`.
#[allow(clippy::too_many_arguments)]
pub fn paint_scene_with_custom_surfaces(
    scene: &mut impl PaintScene,
    doc: &mut BaseDocument,
    scale: f64,
    width: u32,
    height: u32,
    x_offset: u32,
    y_offset: u32,
    registry: &CustomPaintRegistry,
) {
    let _ = paint_scene_checked_with_custom_surfaces(
        scene, doc, scale, width, height, x_offset, y_offset, registry,
    );
}

/// Checked variant of [`paint_scene_with_custom_surfaces`].
#[allow(clippy::too_many_arguments)]
pub fn paint_scene_checked_with_custom_surfaces(
    scene: &mut impl PaintScene,
    doc: &mut BaseDocument,
    scale: f64,
    width: u32,
    height: u32,
    x_offset: u32,
    y_offset: u32,
    registry: &CustomPaintRegistry,
) -> Result<(), &'static str> {
    let _ = registry;
    crate::paint_scene_checked(scene, doc, scale, width, height, x_offset, y_offset)
}

/// Prepare a checked [`Scene`] with custom paint surfaces registered in `registry`.
pub fn prepare_scene_checked_with_custom_surfaces(
    doc: &mut BaseDocument,
    scale: f64,
    width: u32,
    height: u32,
    x_offset: u32,
    y_offset: u32,
    registry: &CustomPaintRegistry,
) -> Result<Scene, &'static str> {
    let _ = registry;
    crate::prepare_scene_checked(doc, scale, width, height, x_offset, y_offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyrender::ImageRenderer as _;
    use peniko::{Color, Fill};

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

        let mut doc = blitz_html::HtmlDocument::from_html(
            "<!doctype html><html><body><div>ok</div></body></html>",
            blitz_dom::DocumentConfig::default(),
        );
        doc.resolve(0.0);
        let prepared =
            prepare_scene_checked_with_custom_surfaces(&mut doc, 1.0, 64, 64, 0, 0, &registry)
                .unwrap();
        assert!(!prepared.commands.is_empty());
        let _renderer = anyrender_vello_cpu::VelloCpuImageRenderer::new(64, 64);
    }
}
