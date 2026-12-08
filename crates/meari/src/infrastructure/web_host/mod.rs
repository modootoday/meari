use crate::{
    application::screen::measured_viewport,
    domain::{
        host::{HostCapabilities, HostEnvironment, HostTarget, Support, VisualViewport},
        overlays::ViewportClampPolicy,
    },
};
pub mod observer;

/// Browser viewport bounds used for top-layer overlay clamping.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportBounds {
    pub width: f64,
    pub height: f64,
}

/// Clamp a floating overlay rectangle inside the active browser viewport bounds.
pub fn clamp_overlay_position(
    x: f64,
    y: f64,
    overlay_width: f64,
    overlay_height: f64,
    viewport: ViewportBounds,
    policy: ViewportClampPolicy,
) -> (f64, f64) {
    match policy {
        ViewportClampPolicy::None => (x, y),
        ViewportClampPolicy::FlipAndShift => {
            let nx = if x + overlay_width > viewport.width && x >= overlay_width {
                (x - overlay_width).max(0.0)
            } else {
                x.clamp(0.0, (viewport.width - overlay_width).max(0.0))
            };
            let ny = if y + overlay_height > viewport.height && y >= overlay_height {
                (y - overlay_height).max(0.0)
            } else {
                y.clamp(0.0, (viewport.height - overlay_height).max(0.0))
            };
            (nx, ny)
        }
        ViewportClampPolicy::ClampEdges { margin_px } => {
            let margin = margin_px as f64;
            let max_x = (viewport.width - overlay_width - margin).max(margin);
            let max_y = (viewport.height - overlay_height - margin).max(margin);
            (x.clamp(margin, max_x), y.clamp(margin, max_y))
        }
    }
}

/// Reads browser values; it never resizes the browser window or invents safe-area data.
pub fn snapshot() -> Result<HostEnvironment, String> {
    let window = web_sys::window().ok_or("browser Window is unavailable")?;
    let visual = window
        .visual_viewport()
        .ok_or("VisualViewport is unavailable")?;
    let number = |value: Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue>| {
        value
            .map_err(|error| format!("browser viewport read failed: {error:?}"))?
            .as_f64()
            .ok_or_else(|| "browser viewport is not numeric".to_owned())
    };
    let dark = window
        .match_media("(prefers-color-scheme: dark)")
        .map_err(|error| format!("color scheme query failed: {error:?}"))?
        .ok_or("color scheme query unavailable")?
        .matches();
    let host = HostEnvironment {
        target: HostTarget::Web,
        layout: measured_viewport(
            number(window.inner_width())?,
            number(window.inner_height())?,
            dark,
        )?,
        visual: VisualViewport {
            width: visual.width(),
            height: visual.height(),
            offset_x: visual.offset_left(),
            offset_y: visual.offset_top(),
            scale: visual.scale(),
        },
        device_scale: window.device_pixel_ratio(),
        layout_zoom: None,
        safe_area: None,
        capabilities: HostCapabilities {
            client_resize: Support::Unsupported,
            preview_resize: Support::Unknown,
            reduced_motion: Support::Unknown,
            contrast: Support::Unknown,
            pointer_hover: Support::Unknown,
            accessibility: Support::Unknown,
        },
    };
    host.validate()?;
    Ok(host)
}
