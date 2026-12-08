//! Scene caching, node matching, and inline compositing for custom 2D paint surfaces.
use std::collections::HashMap;

use anyrender::{PaintScene, Scene};
use blitz_dom::{ElementData, LocalName, NodeId, local_name};
use kurbo::{Affine, Rect, Vec2};

use super::{CustomPaintCommand, CustomPaintRegistry, CustomPaintSurface};
use crate::kurbo_css::CssBox;
use crate::layers::LayerManager;

/// Canonical cache key for a recorded custom paint surface scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SurfaceCacheKey {
    pub invalidation_tick: u64,
    pub content_width_bits: u64,
    pub content_height_bits: u64,
    pub dpi_scale_bits: u64,
    pub viewport_transform_bits: [u64; 6],
}

impl SurfaceCacheKey {
    pub fn from_command(command: &CustomPaintCommand) -> Self {
        let coeffs = command.viewport_transform.as_coeffs();
        Self {
            invalidation_tick: command.invalidation_tick,
            content_width_bits: canonical_f64_bits(command.content_rect.width()),
            content_height_bits: canonical_f64_bits(command.content_rect.height()),
            dpi_scale_bits: canonical_f64_bits(command.dpi_scale),
            viewport_transform_bits: [
                canonical_f64_bits(coeffs[0]),
                canonical_f64_bits(coeffs[1]),
                canonical_f64_bits(coeffs[2]),
                canonical_f64_bits(coeffs[3]),
                canonical_f64_bits(coeffs[4]),
                canonical_f64_bits(coeffs[5]),
            ],
        }
    }
}

fn canonical_f64_bits(value: f64) -> u64 {
    if value == 0.0 {
        0.0_f64.to_bits()
    } else {
        value.to_bits()
    }
}

#[derive(Clone)]
pub(super) struct CachedSurfaceScene {
    pub(super) key: SurfaceCacheKey,
    pub(super) scene: Scene,
}

/// Per-frame lookup table built once from a [`CustomPaintRegistry`].
pub(crate) struct SurfaceLookup<'a> {
    registry: &'a CustomPaintRegistry,
    by_node_id: HashMap<NodeId, &'a CustomPaintSurface>,
    by_element_id: HashMap<&'a str, &'a CustomPaintSurface>,
    has_unbound_numeric: bool,
}

impl<'a> SurfaceLookup<'a> {
    pub(crate) fn from_registry(registry: &'a CustomPaintRegistry) -> Option<Self> {
        if registry.is_empty() {
            return None;
        }
        let mut by_node_id = HashMap::new();
        let mut by_element_id = HashMap::new();
        let mut has_unbound_numeric = false;
        for surface in registry.surfaces.values() {
            if let Some(node_id) = surface.node_id {
                by_node_id.insert(node_id, surface);
            } else {
                has_unbound_numeric = true;
            }
            if let Some(element_id) = surface.element_id() {
                by_element_id.insert(element_id, surface);
            }
        }
        Some(Self {
            registry,
            by_node_id,
            by_element_id,
            has_unbound_numeric,
        })
    }

    pub(crate) fn resolve(
        &self,
        node_id: NodeId,
        element: &ElementData,
    ) -> Option<&'a CustomPaintSurface> {
        if let Some(surface) = self.by_node_id.get(&node_id) {
            return Some(*surface);
        }
        if self.by_element_id.is_empty() && !self.has_unbound_numeric {
            return None;
        }

        if let Some(attr) = element.attr(LocalName::from("data-meari-surface")) {
            if let Some(surface) = self.by_element_id.get(attr)
                && (surface.node_id.is_none() || surface.node_id == Some(node_id))
            {
                return Some(*surface);
            }
            if let Ok(surface_id) = attr.parse::<u64>()
                && let Some(surface) = self.registry.get(surface_id)
                && (surface.node_id.is_none() || surface.node_id == Some(node_id))
            {
                return Some(surface);
            }
        }

        if let Some(id_attr) = element.attr(local_name!("id")) {
            if let Some(surface) = self.by_element_id.get(id_attr)
                && (surface.node_id.is_none() || surface.node_id == Some(node_id))
            {
                return Some(*surface);
            }
            if let Ok(surface_id) = id_attr.parse::<u64>()
                && let Some(surface) = self.registry.get(surface_id)
                && surface.node_id.is_none()
                && surface.element_id().is_none()
            {
                return Some(surface);
            }
        }

        None
    }
}

/// Geometry context passed from `BlitzDomPainter` when compositing an inline custom surface.
pub(crate) struct CompositeContext<'a> {
    pub(crate) node_id: NodeId,
    pub(crate) frame: &'a CssBox,
    pub(crate) transform: Affine,
    pub(crate) screen_transform: Affine,
    pub(crate) clip_rect: Rect,
    pub(crate) scale: f64,
    pub(crate) viewport_size: (u32, u32),
    pub(crate) layer_manager: &'a LayerManager,
}

/// Composite a registered [`CustomPaintSurface`] inline into `scene`, strictly clipped to the
/// element's content box (respecting border-radius and DPI scale).
pub(crate) fn composite_surface(
    scene: &mut impl PaintScene,
    surface: &CustomPaintSurface,
    ctx: &CompositeContext<'_>,
) -> Result<(), &'static str> {
    if !ctx.scale.is_finite() || ctx.scale <= 0.0 {
        return Ok(());
    }
    let content_box = ctx.frame.content_box;
    let phys_w = content_box.width();
    let phys_h = content_box.height();
    if !phys_w.is_finite() || !phys_h.is_finite() || phys_w <= 0.0 || phys_h <= 0.0 {
        return Ok(());
    }

    let viewport_transform = surface.viewport_transform();
    if !viewport_transform
        .as_coeffs()
        .iter()
        .all(|coeff| coeff.is_finite())
    {
        return Err("custom paint surface viewport transform must be finite");
    }

    let screen_content = ctx.screen_transform.transform_rect_bbox(content_box);
    let visible_screen = screen_content.intersect(ctx.clip_rect);
    if visible_screen.width() <= 0.0 || visible_screen.height() <= 0.0 {
        return Ok(());
    }

    let content_rect = Rect::new(0.0, 0.0, phys_w / ctx.scale, phys_h / ctx.scale);
    let content_to_screen = ctx.screen_transform
        * Affine::translate(Vec2::new(content_box.x0, content_box.y0))
        * Affine::scale(ctx.scale);
    let local_clip = if content_to_screen.determinant().abs() > 1e-12 {
        content_to_screen
            .inverse()
            .transform_rect_bbox(visible_screen)
            .intersect(content_rect)
    } else {
        content_rect
    };

    let command = CustomPaintCommand {
        surface_id: surface.surface_id,
        node_id: ctx.node_id,
        clip_rect: local_clip,
        content_rect,
        viewport_size: ctx.viewport_size,
        dpi_scale: ctx.scale,
        viewport_transform,
        invalidation_tick: surface.invalidation_tick,
    };

    let cached_scene = surface.paint_cached_checked(&command)?;
    if cached_scene.commands.is_empty() {
        return Ok(());
    }

    let clip_shape = ctx.frame.content_box_path();
    let append_transform = ctx.transform
        * Affine::translate(Vec2::new(content_box.x0, content_box.y0))
        * Affine::scale(ctx.scale)
        * viewport_transform;

    if ctx
        .layer_manager
        .maybe_push_layer(scene, true, 1.0, ctx.transform, &clip_shape, None, None)
    {
        scene.append_scene(cached_scene, append_transform);
        ctx.layer_manager.maybe_pop_layer(scene, true);
    }

    Ok(())
}
