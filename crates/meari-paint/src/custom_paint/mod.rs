//! Inline retained 2D custom paint surface contracts composited in the same `anyrender` frame.
pub(crate) mod compositor;

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use anyrender::{PaintScene, Scene};
use blitz_dom::{BaseDocument, NodeId};
pub use kurbo::{self, Affine, Rect};
pub use peniko;

use crate::checked_recording::CheckedRecording;
use compositor::CachedSurfaceScene;
pub use compositor::SurfaceCacheKey;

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
///
/// Implementations emit vector commands in surface-local logical coordinates
/// (`0..command.content_rect.width()`, `0..command.content_rect.height()`).
/// The compositor automatically clips to the host element's content box (respecting
/// border-radius and `dpi_scale`) and applies `dpi_scale` and `viewport_transform`.
pub trait CustomPaintCallback: Send + Sync {
    fn paint(&self, scene: &mut impl PaintScene, command: &CustomPaintCommand);
}

type ErasedPaintFn = Arc<dyn Fn(&mut Scene, &CustomPaintCommand) + Send + Sync>;
type CheckedPaintFn = Arc<dyn Fn(&CustomPaintCommand) -> Result<Scene, &'static str> + Send + Sync>;

/// Registered custom 2D paint surface with erased scene callback, transform, and scene cache.
pub struct CustomPaintSurface {
    pub surface_id: u64,
    pub node_id: Option<NodeId>,
    pub invalidation_tick: u64,
    element_id: Option<String>,
    viewport_transform: Affine,
    callback: ErasedPaintFn,
    checked_callback: CheckedPaintFn,
    cache: Arc<Mutex<Option<CachedSurfaceScene>>>,
}

impl Clone for CustomPaintSurface {
    fn clone(&self) -> Self {
        let cached = self
            .cache
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone();
        Self {
            surface_id: self.surface_id,
            node_id: self.node_id,
            invalidation_tick: self.invalidation_tick,
            element_id: self.element_id.clone(),
            viewport_transform: self.viewport_transform,
            callback: Arc::clone(&self.callback),
            checked_callback: Arc::clone(&self.checked_callback),
            cache: Arc::new(Mutex::new(cached)),
        }
    }
}

impl fmt::Debug for CustomPaintSurface {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CustomPaintSurface")
            .field("surface_id", &self.surface_id)
            .field("node_id", &self.node_id)
            .field("element_id", &self.element_id)
            .field("viewport_transform", &self.viewport_transform)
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
        let shared = Arc::new(callback);
        let raw_cb = Arc::clone(&shared);
        let checked_cb = shared;
        Self {
            surface_id,
            node_id,
            invalidation_tick: 0,
            element_id: None,
            viewport_transform: Affine::IDENTITY,
            callback: Arc::new(move |scene: &mut Scene, command: &CustomPaintCommand| {
                raw_cb.paint(scene, command);
            }),
            checked_callback: Arc::new(move |command: &CustomPaintCommand| {
                let mut recording = CheckedRecording::default();
                checked_cb.paint(&mut recording, command);
                recording.finish()
            }),
            cache: Arc::new(Mutex::new(None)),
        }
    }

    pub fn from_erased(surface_id: u64, node_id: Option<NodeId>, callback: ErasedPaintFn) -> Self {
        let checked_source = Arc::clone(&callback);
        Self {
            surface_id,
            node_id,
            invalidation_tick: 0,
            element_id: None,
            viewport_transform: Affine::IDENTITY,
            callback,
            checked_callback: Arc::new(move |command: &CustomPaintCommand| {
                let mut scene = Scene::new();
                (checked_source)(&mut scene, command);
                let mut recording = CheckedRecording::default();
                recording.append_scene(scene, Affine::IDENTITY);
                recording.finish()
            }),
            cache: Arc::new(Mutex::new(None)),
        }
    }

    pub fn with_element_id(mut self, element_id: impl Into<String>) -> Self {
        self.element_id = Some(element_id.into());
        self
    }

    pub fn with_viewport_transform(mut self, transform: Affine) -> Self {
        self.viewport_transform = transform;
        self
    }

    pub fn element_id(&self) -> Option<&str> {
        self.element_id.as_deref()
    }

    pub fn set_element_id(&mut self, element_id: Option<String>) {
        self.element_id = element_id;
    }

    pub fn viewport_transform(&self) -> Affine {
        self.viewport_transform
    }

    pub fn set_viewport_transform(&mut self, transform: Affine) {
        self.viewport_transform = transform;
    }

    pub fn invalidate(&mut self) -> u64 {
        self.invalidation_tick = self.invalidation_tick.wrapping_add(1);
        self.clear_cache();
        self.invalidation_tick
    }

    pub fn clear_cache(&self) {
        *self.cache.lock().unwrap_or_else(|err| err.into_inner()) = None;
    }

    pub fn paint(&self, scene: &mut Scene, command: &CustomPaintCommand) {
        (self.callback)(scene, command);
    }

    pub(crate) fn paint_cached_checked(
        &self,
        command: &CustomPaintCommand,
    ) -> Result<Scene, &'static str> {
        let key = SurfaceCacheKey::from_command(command);
        {
            let guard = self.cache.lock().unwrap_or_else(|err| err.into_inner());
            if let Some(cached) = guard.as_ref()
                && cached.key == key
            {
                return Ok(cached.scene.clone());
            }
        }
        let recorded = (self.checked_callback)(command)?;
        {
            let mut guard = self.cache.lock().unwrap_or_else(|err| err.into_inner());
            *guard = Some(CachedSurfaceScene {
                key,
                scene: recorded.clone(),
            });
        }
        Ok(recorded)
    }
}

/// Registry of inline retained 2D custom paint surfaces keyed by `surface_id`.
#[derive(Clone, Default, Debug)]
pub struct CustomPaintRegistry {
    pub(crate) surfaces: HashMap<u64, CustomPaintSurface>,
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

    pub fn register_for_element<C: CustomPaintCallback + 'static>(
        &mut self,
        surface_id: u64,
        element_id: impl Into<String>,
        callback: C,
    ) -> Option<CustomPaintSurface> {
        self.register(
            CustomPaintSurface::new(surface_id, None, callback).with_element_id(element_id),
        )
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

    pub fn set_viewport_transform(&mut self, surface_id: u64, transform: Affine) -> Option<Affine> {
        let surface = self.surfaces.get_mut(&surface_id)?;
        let previous = surface.viewport_transform();
        surface.set_viewport_transform(transform);
        Some(previous)
    }

    pub fn viewport_transform(&self, surface_id: u64) -> Option<Affine> {
        self.surfaces
            .get(&surface_id)
            .map(CustomPaintSurface::viewport_transform)
    }

    pub fn clear_caches(&self) {
        for surface in self.surfaces.values() {
            surface.clear_cache();
        }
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
    crate::paint_scene_observed_into(
        scene,
        doc,
        (scale, width, height, x_offset, y_offset),
        None,
        Some(registry),
    )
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
    crate::checked_recording::prepare_scene_checked_with_custom_surfaces(
        doc, scale, width, height, x_offset, y_offset, registry,
    )
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
