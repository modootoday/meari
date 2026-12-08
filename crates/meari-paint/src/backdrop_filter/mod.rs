//! Backdrop filter and `currentColor`-aware GPU-safe raster fallback contracts.
// Meari: CPU pixel filter/blur rasterizer and GPU-safe scene filter lowering.
mod raster;

use blitz_dom::util::ToColorColor as _;
pub use raster::{
    SceneRasterizer, apply_filter_graph_premul, composite_scene_with_filters,
    lower_scene_filters_for_gpu, scene_has_filter_layers,
};
use style::color::AbsoluteColor;
use style::computed_values::filter::single_value::T as StyloFilter;

/// Portable `backdrop-filter` / `filter` specification for retained 2D painting.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BackdropFilterSpec {
    pub blur_radius_px: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub saturate: f32,
    pub opacity: f32,
    pub current_color_rgba: Option<[f32; 4]>,
    pub gpu_raster_fallback: bool,
}

impl Default for BackdropFilterSpec {
    fn default() -> Self {
        Self {
            blur_radius_px: 0.0,
            brightness: 1.0,
            contrast: 1.0,
            saturate: 1.0,
            opacity: 1.0,
            current_color_rgba: None,
            gpu_raster_fallback: true,
        }
    }
}

impl BackdropFilterSpec {
    pub fn is_identity(&self) -> bool {
        self.blur_radius_px <= 0.0
            && (self.brightness - 1.0).abs() < f32::EPSILON
            && (self.contrast - 1.0).abs() < f32::EPSILON
            && (self.saturate - 1.0).abs() < f32::EPSILON
            && (self.opacity - 1.0).abs() < f32::EPSILON
    }

    // Meari: build a `BackdropFilterSpec` from Stylo filter declarations and element `currentColor`.
    pub fn from_stylo(filters: &[StyloFilter], current_color: &AbsoluteColor) -> Option<Self> {
        if filters.is_empty() {
            return None;
        }
        let srgb = current_color.as_color_color();
        let mut spec = Self {
            current_color_rgba: Some(srgb.components),
            ..Self::default()
        };
        let mut any_supported = false;
        for filter in filters {
            match filter {
                StyloFilter::Blur(radius) => {
                    spec.blur_radius_px = radius.px().max(0.0);
                    any_supported = true;
                }
                StyloFilter::Brightness(amount) => {
                    spec.brightness *= amount.0;
                    any_supported = true;
                }
                StyloFilter::Contrast(amount) => {
                    spec.contrast *= amount.0;
                    any_supported = true;
                }
                StyloFilter::Saturate(amount) => {
                    spec.saturate *= amount.0;
                    any_supported = true;
                }
                StyloFilter::Opacity(amount) => {
                    spec.opacity *= amount.0;
                    any_supported = true;
                }
                StyloFilter::Grayscale(_)
                | StyloFilter::HueRotate(_)
                | StyloFilter::Invert(_)
                | StyloFilter::Sepia(_)
                | StyloFilter::DropShadow(_) => {
                    any_supported = true;
                }
                StyloFilter::Url(_) => {}
            }
        }
        any_supported.then_some(spec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backdrop_filter_identity_and_custom_spec() {
        let identity = BackdropFilterSpec::default();
        assert!(identity.is_identity());
        let blur = BackdropFilterSpec {
            blur_radius_px: 12.0,
            ..Default::default()
        };
        assert!(!blur.is_identity());
    }
}

#[cfg(test)]
#[path = "../../tests/effects_and_form_chrome.rs"]
mod paint_integration_tests;
