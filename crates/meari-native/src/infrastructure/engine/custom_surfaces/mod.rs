//! Inline retained 2D custom paint surface management and canvas-only repaint on `NativeRenderer`.
use anyrender::ImageRenderer;
use blitz_dom::NodeId;
use blitz_paint::{
    CustomPaintCallback, CustomPaintRegistry, CustomPaintSurface, custom_paint::Affine,
};

use super::NativeRenderer;
use crate::{application::Renderer, domain::Viewport};

impl NativeRenderer {
    pub fn register_custom_surface(
        &mut self,
        surface: CustomPaintSurface,
    ) -> Option<CustomPaintSurface> {
        let previous = self.custom_surfaces.register(surface);
        self.mark_custom_surface_dirty();
        previous
    }

    pub fn register_custom_surface_callback<C: CustomPaintCallback + 'static>(
        &mut self,
        surface_id: u64,
        node_id: Option<NodeId>,
        callback: C,
    ) -> Option<CustomPaintSurface> {
        let previous = self
            .custom_surfaces
            .register_callback(surface_id, node_id, callback);
        self.mark_custom_surface_dirty();
        previous
    }

    pub fn register_custom_surface_for_element<C: CustomPaintCallback + 'static>(
        &mut self,
        surface_id: u64,
        element_id: impl Into<String>,
        callback: C,
    ) -> Option<CustomPaintSurface> {
        let previous = self
            .custom_surfaces
            .register_for_element(surface_id, element_id, callback);
        self.mark_custom_surface_dirty();
        previous
    }

    pub fn unregister_custom_surface(&mut self, surface_id: u64) -> Option<CustomPaintSurface> {
        let removed = self.custom_surfaces.unregister(surface_id);
        if removed.is_some() {
            self.mark_custom_surface_dirty();
        }
        removed
    }

    pub fn set_custom_surface_transform(
        &mut self,
        surface_id: u64,
        transform: Affine,
    ) -> Result<Affine, String> {
        if !transform.as_coeffs().iter().all(|coeff| coeff.is_finite()) {
            return Err("custom surface viewport transform must be finite".into());
        }
        let previous = self
            .custom_surfaces
            .set_viewport_transform(surface_id, transform)
            .ok_or_else(|| format!("missing custom surface: {surface_id}"))?;
        self.mark_custom_surface_dirty();
        Ok(previous)
    }

    pub fn invalidate_custom_surface(&mut self, surface_id: u64) -> Option<u64> {
        let tick = self.custom_surfaces.invalidate(surface_id)?;
        self.mark_custom_surface_dirty();
        Some(tick)
    }

    pub fn custom_paint_registry(&self) -> &CustomPaintRegistry {
        &self.custom_surfaces
    }

    pub fn custom_paint_registry_mut(&mut self) -> &mut CustomPaintRegistry {
        self.mark_custom_surface_dirty();
        &mut self.custom_surfaces
    }

    pub fn has_custom_surface_updates(&self) -> bool {
        self.custom_surface_dirty
    }

    pub fn resolve_pass_count(&self) -> u64 {
        self.resolve_passes
    }

    /// Repaint the current document including inline custom surfaces without re-running Stylo
    /// restyle or asset resolution when layout is already settled for `viewport`.
    pub fn rasterize_custom_surface_update(
        &mut self,
        viewport: &Viewport,
    ) -> Result<Vec<u8>, String> {
        viewport.validate()?;
        let layout_matches = self.layout_settled
            && self.document.viewport().window_size == (viewport.width, viewport.height)
            && !self.document.has_pending_critical_resources();
        if !layout_matches {
            self.layout(viewport, self.layout_time)?;
        }
        self.rasterize_settled(viewport)
    }

    /// Prepare a checked [`anyrender::Scene`] for the settled document with registered inline
    /// custom paint surfaces composited in the same frame, without re-running Stylo restyle.
    pub fn prepare_scene_with_custom_surfaces(
        &mut self,
        insets: (u32, u32),
    ) -> Result<anyrender::Scene, String> {
        let viewport = self.document.viewport();
        let (width, height) = viewport.window_size;
        let scale = self.current_paint_scale();
        if width == 0 || height == 0 {
            return Err("checked custom surface scene requires nonzero bounds".into());
        }
        if self.document.has_pending_critical_resources() {
            return Err("checked custom surface scene is waiting for critical resources".into());
        }
        let scene = blitz_paint::prepare_scene_checked_with_custom_surfaces(
            &mut self.document,
            scale,
            width,
            height,
            insets.0,
            insets.1,
            &self.custom_surfaces,
        )
        .map_err(str::to_owned)?;
        self.custom_surface_dirty = false;
        Ok(scene)
    }

    pub(super) fn rasterize_settled(&mut self, viewport: &Viewport) -> Result<Vec<u8>, String> {
        let scale = self.current_paint_scale();
        let mut renderer =
            anyrender_vello_cpu::VelloCpuImageRenderer::new(viewport.width, viewport.height);
        let mut rgba = Vec::new();
        let mut paint_result = Ok(());
        renderer.render_to_vec(
            |scene| {
                paint_result = blitz_paint::paint_scene_checked_with_custom_surfaces(
                    scene,
                    &mut self.document,
                    scale,
                    viewport.width,
                    viewport.height,
                    0,
                    0,
                    &self.custom_surfaces,
                )
            },
            &mut rgba,
        );
        paint_result.map_err(str::to_owned)?;
        self.custom_surface_dirty = false;
        Ok(rgba)
    }

    pub(super) fn current_paint_scale(&self) -> f64 {
        let scale = self.document.viewport().scale_f64();
        if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        }
    }

    fn mark_custom_surface_dirty(&mut self) {
        self.custom_surface_dirty = true;
        #[cfg(feature = "window")]
        self.invalidate_surface_paint();
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
