//! Backdrop filter and `currentColor`-aware GPU-safe raster fallback contracts.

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
