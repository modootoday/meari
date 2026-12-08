//! CPU-backed rasterized backdrop/filter fallback for `NativeRenderer` and GPU-safe scenes.
use super::NativeRenderer;
use anyrender::{ImageRenderer, PaintScene, Scene, recording::RenderCommand};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_paint::backdrop_filter::{
    SceneRasterizer, composite_scene_with_filters, lower_scene_filters_for_gpu,
    scene_has_filter_layers,
};
use blitz_paint::custom_paint::Affine;

struct VelloCpuCommandRasterizer {
    renderer: VelloCpuImageRenderer,
    size: (u32, u32),
}

impl VelloCpuCommandRasterizer {
    fn new(width: u32, height: u32) -> Self {
        Self {
            renderer: VelloCpuImageRenderer::new(width.max(1), height.max(1)),
            size: (width.max(1), height.max(1)),
        }
    }
}

impl SceneRasterizer for VelloCpuCommandRasterizer {
    fn rasterize_commands(
        &mut self,
        commands: &[RenderCommand],
        width: u32,
        height: u32,
    ) -> Vec<u8> {
        let w = width.max(1);
        let h = height.max(1);
        if self.size != (w, h) {
            self.renderer.resize(w, h);
            self.size = (w, h);
        } else {
            self.renderer.reset();
        }
        let mut scene = Scene::new();
        scene.commands.extend_from_slice(commands);
        let mut rgba = Vec::new();
        self.renderer.render_to_vec(
            |painter| painter.append_scene(scene, Affine::IDENTITY),
            &mut rgba,
        );
        rgba
    }
}

/// Rasterizes a recorded [`Scene`] through `VelloCpuImageRenderer`, evaluating any
/// `backdrop_filter` and multi-node `filter` layers via CPU pixel compositing.
pub(crate) fn rasterize_scene(scene: &Scene, width: u32, height: u32) -> Vec<u8> {
    let mut rasterizer = VelloCpuCommandRasterizer::new(width, height);
    if !scene_has_filter_layers(scene) {
        return rasterizer.rasterize_commands(&scene.commands, width, height);
    }
    composite_scene_with_filters(scene, width, height, &mut rasterizer)
}

/// Lowers any `PushLayer` `filter` or `backdrop_filter` commands in `scene` into GPU-safe
/// CPU-rasterized `Paint::Image` fills so GPU scene submission never drops or rejects filters.
pub fn lower_scene_for_gpu(scene: &Scene, width: u32, height: u32) -> Scene {
    if !scene_has_filter_layers(scene) {
        return scene.clone();
    }
    let mut rasterizer = VelloCpuCommandRasterizer::new(width, height);
    lower_scene_filters_for_gpu(scene, width, height, &mut rasterizer)
}

impl NativeRenderer {
    /// Prepares a GPU-safe [`anyrender::Scene`] where any `filter` or `backdrop-filter` layers
    /// are lowered into CPU-rasterized `Paint::Image` commands instead of being dropped.
    pub fn prepare_gpu_safe_scene(&mut self, insets: (u32, u32)) -> Result<Scene, String> {
        self.prepare_scene_with_custom_surfaces(insets)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{application::Renderer, domain::Viewport};

    #[test]
    fn gpu_safe_scene_lowers_backdrop_blur_and_filter_drop_shadow_layers() {
        let html = r#"<!doctype html><style>body{margin:0;background:rgb(255,255,255)}</style>
            <div style="position:absolute;left:0;top:0;width:40px;height:60px;background:rgb(255,0,0)"></div>
            <div style="position:absolute;left:40px;top:0;width:40px;height:60px;background:rgb(0,0,255)"></div>
            <div style="position:absolute;left:20px;top:10px;width:40px;height:40px;backdrop-filter:blur(6px);background:rgba(255,255,255,0.2)"></div>
            <div style="position:absolute;left:10px;top:65px;width:20px;height:20px;background:rgb(0,200,0);color:rgb(255,0,0);filter:drop-shadow(8px 0px 0px currentColor)"></div>"#;
        let vp = Viewport {
            width: 100,
            height: 100,
            dark: false,
        };
        let mut renderer = NativeRenderer::from_html(html);
        renderer.layout(&vp, 0.0).unwrap();

        let gpu_safe = renderer.prepare_gpu_safe_scene((0, 0)).unwrap();
        assert!(
            !scene_has_filter_layers(&gpu_safe),
            "GPU-safe lowered scene must not retain PushLayer filter/backdrop_filter"
        );
        let has_image_fill = gpu_safe.commands.iter().any(|cmd| {
            matches!(
                cmd,
                RenderCommand::Fill(fill) if matches!(fill.brush, anyrender::Paint::Image(_))
            )
        });
        assert!(
            has_image_fill,
            "lowered scene should contain CPU-rasterized image commands"
        );

        let pixels = renderer.rasterize(&vp).unwrap();
        let seam_idx = (30 * 100 + 40) * 4;
        assert!(
            pixels[seam_idx] > 40 && pixels[seam_idx + 2] > 40,
            "backdrop blur seam {:?}",
            &pixels[seam_idx..seam_idx + 4]
        );
        let shadow_idx = (75 * 100 + 34) * 4;
        assert!(
            pixels[shadow_idx] > 200 && pixels[shadow_idx + 1] < 40,
            "currentColor drop-shadow {:?}",
            &pixels[shadow_idx..shadow_idx + 4]
        );
    }
}
