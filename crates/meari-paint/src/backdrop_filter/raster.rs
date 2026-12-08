//! Meari: CPU-backed rasterized filter and `backdrop-filter` compositor and GPU-safe scene lowering.
use anyrender::{
    Filter, PaintScene, Scene,
    filters::{EdgeMode, FilterEffect},
    recording::{LayerCommand, RenderCommand},
};
use kurbo::{Affine, Rect, Shape};
use peniko::{Blob, Fill, ImageAlphaType, ImageBrush, ImageData, ImageFormat, ImageSampler};
use std::sync::Arc;

/// Host-supplied rasterizer for lowering `filter` and `backdrop-filter` layers to CPU bitmaps.
pub trait SceneRasterizer {
    fn rasterize_commands(
        &mut self,
        commands: &[RenderCommand],
        width: u32,
        height: u32,
    ) -> Vec<u8>;
}

/// Returns true if any `PushLayer` in `scene` carries a `filter` or `backdrop_filter`.
pub fn scene_has_filter_layers(scene: &Scene) -> bool {
    scene.commands.iter().any(|cmd| match cmd {
        RenderCommand::PushLayer(layer) => {
            layer.filter.is_some() || layer.backdrop_filter.is_some()
        }
        _ => false,
    })
}

/// Renders `scene` to a premultiplied RGBA8 buffer, evaluating `backdrop_filter` and `filter`
/// layers on the CPU so `vello_cpu` never drops backdrop filters or multi-node filter chains.
pub fn composite_scene_with_filters(
    scene: &Scene,
    width: u32,
    height: u32,
    rasterizer: &mut impl SceneRasterizer,
) -> Vec<u8> {
    let lowered = lower_scene_filters_for_gpu(scene, width, height, rasterizer);
    rasterizer.rasterize_commands(&lowered.commands, width, height)
}

/// Replaces `PushLayer` filter and `backdrop_filter` effects with pre-filtered CPU-rasterized
/// `Paint::Image` fills so GPU scene validation never rejects or silently drops filter layers.
pub fn lower_scene_filters_for_gpu(
    scene: &Scene,
    width: u32,
    height: u32,
    rasterizer: &mut impl SceneRasterizer,
) -> Scene {
    if !scene_has_filter_layers(scene) || width == 0 || height == 0 {
        return scene.clone();
    }
    let mut lowered = Scene::with_tolerance(scene.tolerance);
    lower_commands(&scene.commands, width, height, 0, rasterizer, &mut lowered);
    lowered
}

fn lower_commands(
    commands: &[RenderCommand],
    width: u32,
    height: u32,
    open_layers: usize,
    rasterizer: &mut impl SceneRasterizer,
    out: &mut Scene,
) {
    let mut i = 0;
    let mut depth = open_layers;
    while i < commands.len() {
        match &commands[i] {
            RenderCommand::PushLayer(layer)
                if layer.filter.is_some() || layer.backdrop_filter.is_some() =>
            {
                let pop_idx = find_matching_pop(commands, i);
                let inner = &commands[i + 1..pop_idx];
                emit_lowered_effect_layer(layer, inner, width, height, depth, rasterizer, out);
                i = pop_idx + 1;
            }
            RenderCommand::PushLayer(_) | RenderCommand::PushClipLayer(_) => {
                depth += 1;
                out.commands.push(commands[i].clone());
                i += 1;
            }
            RenderCommand::PopLayer => {
                depth = depth.saturating_sub(1);
                out.commands.push(RenderCommand::PopLayer);
                i += 1;
            }
            other => {
                out.commands.push(other.clone());
                i += 1;
            }
        }
    }
}

fn find_matching_pop(commands: &[RenderCommand], push_idx: usize) -> usize {
    let mut depth = 0usize;
    for (idx, cmd) in commands.iter().enumerate().skip(push_idx) {
        match cmd {
            RenderCommand::PushLayer(_) | RenderCommand::PushClipLayer(_) => depth += 1,
            RenderCommand::PopLayer => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return idx;
                }
            }
            _ => {}
        }
    }
    commands.len()
}

fn emit_lowered_effect_layer(
    layer: &LayerCommand,
    inner: &[RenderCommand],
    width: u32,
    height: u32,
    open_layers: usize,
    rasterizer: &mut impl SceneRasterizer,
    out: &mut Scene,
) {
    if let Some(backdrop_filter) = &layer.backdrop_filter {
        emit_backdrop_image(
            layer,
            backdrop_filter,
            width,
            height,
            open_layers,
            rasterizer,
            out,
        );
    }

    if let Some(filter) = &layer.filter {
        let mut inner_scene = Scene::with_tolerance(out.tolerance);
        lower_commands(inner, width, height, 0, rasterizer, &mut inner_scene);
        let mut rgba = rasterizer.rasterize_commands(&inner_scene.commands, width, height);
        apply_filter_graph_premul(&mut rgba, width, height, filter, false);
        if layer.alpha < 1.0 {
            scale_premul_alpha(&mut rgba, layer.alpha.clamp(0.0, 1.0));
        }
        let brush = premul_rgba_to_brush(rgba, width, height);
        let full_rect = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
        out.push_layer(
            layer.fill,
            layer.blend,
            1.0,
            layer.transform,
            &layer.clip,
            None,
            None,
        );
        out.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            brush.as_ref(),
            None,
            &full_rect,
        );
        out.pop_layer();
        return;
    }

    let needs_compositing = layer.alpha < 1.0 || layer.blend != Default::default();
    if needs_compositing {
        out.push_layer(
            layer.fill,
            layer.blend,
            layer.alpha,
            layer.transform,
            &layer.clip,
            None,
            None,
        );
    } else {
        out.push_clip_layer(layer.fill, layer.transform, &layer.clip);
    }
    lower_commands(inner, width, height, open_layers + 1, rasterizer, out);
    out.pop_layer();
}

fn emit_backdrop_image(
    layer: &LayerCommand,
    backdrop_filter: &Arc<Filter>,
    width: u32,
    height: u32,
    open_layers: usize,
    rasterizer: &mut impl SceneRasterizer,
    out: &mut Scene,
) {
    let mut backdrop_cmds = Vec::with_capacity(out.commands.len() + open_layers);
    backdrop_cmds.extend_from_slice(&out.commands);
    for _ in 0..open_layers {
        backdrop_cmds.push(RenderCommand::PopLayer);
    }
    let mut backdrop_rgba = rasterizer.rasterize_commands(&backdrop_cmds, width, height);

    let device_bbox = layer
        .transform
        .transform_rect_bbox(layer.clip.bounding_box());
    let x0 = (device_bbox.x0.floor() as i32).clamp(0, width as i32) as u32;
    let y0 = (device_bbox.y0.floor() as i32).clamp(0, height as i32) as u32;
    let x1 = (device_bbox.x1.ceil() as i32).clamp(0, width as i32) as u32;
    let y1 = (device_bbox.y1.ceil() as i32).clamp(0, height as i32) as u32;
    if x1 <= x0 || y1 <= y0 {
        return;
    }

    let expand = backdrop_filter.expansion_rect();
    let pad_l = (-expand.x0).ceil().max(0.0) as u32;
    let pad_t = (-expand.y0).ceil().max(0.0) as u32;
    let pad_r = expand.x1.ceil().max(0.0) as u32;
    let pad_b = expand.y1.ceil().max(0.0) as u32;

    let sx0 = x0.saturating_sub(pad_l);
    let sy0 = y0.saturating_sub(pad_t);
    let sx1 = (x1 + pad_r).min(width);
    let sy1 = (y1 + pad_b).min(height);
    let sw = sx1 - sx0;
    let sh = sy1 - sy0;

    let mut patch = crop_rgba(&backdrop_rgba, width, sx0, sy0, sw, sh);
    backdrop_rgba.clear();
    apply_filter_graph_premul(&mut patch, sw, sh, backdrop_filter, true);

    let crop_x = x0 - sx0;
    let crop_y = y0 - sy0;
    let cw = x1 - x0;
    let ch = y1 - y0;
    let cropped = crop_rgba(&patch, sw, crop_x, crop_y, cw, ch);
    let brush = premul_rgba_to_brush(cropped, cw, ch);
    let target_rect = Rect::new(f64::from(x0), f64::from(y0), f64::from(x1), f64::from(y1));

    out.push_clip_layer(layer.fill, layer.transform, &layer.clip);
    out.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        brush.as_ref(),
        Some(Affine::translate((f64::from(x0), f64::from(y0)))),
        &target_rect,
    );
    out.pop_layer();
}

fn crop_rgba(src: &[u8], src_w: u32, x0: u32, y0: u32, w: u32, h: u32) -> Vec<u8> {
    let mut dst = vec![0u8; (w * h * 4) as usize];
    for row in 0..h {
        let s = (((y0 + row) * src_w + x0) * 4) as usize;
        let d = (row * w * 4) as usize;
        dst[d..d + (w * 4) as usize].copy_from_slice(&src[s..s + (w * 4) as usize]);
    }
    dst
}

fn premul_rgba_to_brush(mut premul: Vec<u8>, width: u32, height: u32) -> ImageBrush {
    for px in premul.as_chunks_mut::<4>().0 {
        let a = px[3];
        if a > 0 && a < 255 {
            let inv = 255.0 / f32::from(a);
            px[0] = (f32::from(px[0]) * inv).round().clamp(0.0, 255.0) as u8;
            px[1] = (f32::from(px[1]) * inv).round().clamp(0.0, 255.0) as u8;
            px[2] = (f32::from(px[2]) * inv).round().clamp(0.0, 255.0) as u8;
        }
    }
    ImageBrush {
        image: ImageData {
            data: Blob::from(premul),
            format: ImageFormat::Rgba8,
            width,
            height,
            alpha_type: ImageAlphaType::Alpha,
        },
        sampler: ImageSampler {
            x_extend: peniko::Extend::Pad,
            y_extend: peniko::Extend::Pad,
            quality: peniko::ImageQuality::Medium,
            alpha: 1.0,
        },
    }
}

fn scale_premul_alpha(rgba: &mut [u8], alpha: f32) {
    for px in rgba.as_chunks_mut::<4>().0 {
        px[0] = (f32::from(px[0]) * alpha).round().clamp(0.0, 255.0) as u8;
        px[1] = (f32::from(px[1]) * alpha).round().clamp(0.0, 255.0) as u8;
        px[2] = (f32::from(px[2]) * alpha).round().clamp(0.0, 255.0) as u8;
        px[3] = (f32::from(px[3]) * alpha).round().clamp(0.0, 255.0) as u8;
    }
}

/// Applies all nodes of an [`anyrender::Filter`] graph in-place on a premultiplied RGBA8 buffer.
pub fn apply_filter_graph_premul(
    rgba: &mut [u8],
    width: u32,
    height: u32,
    filter: &Filter,
    duplicate_edges: bool,
) {
    if width == 0 || height == 0 || rgba.len() != (width * height * 4) as usize {
        return;
    }
    for node in filter.nodes() {
        match &node.effect {
            FilterEffect::GaussianBlur(blur) => {
                let dup = duplicate_edges || matches!(blur.edge_mode, EdgeMode::Duplicate);
                gaussian_blur_premul(rgba, width, height, blur.std_deviation, dup);
            }
            FilterEffect::ColorMatrix(matrix) => {
                apply_color_matrix_premul(rgba, &matrix.0);
            }
            FilterEffect::DropShadow(shadow) => {
                apply_drop_shadow_premul(
                    rgba,
                    width,
                    height,
                    shadow.dx,
                    shadow.dy,
                    shadow.std_deviation,
                    shadow.color.components,
                );
            }
            FilterEffect::Offset(offset) => {
                apply_offset_premul(rgba, width, height, offset.x as f32, offset.y as f32);
            }
            FilterEffect::Flood(color) => {
                let premul = color.premultiply().to_rgba8();
                for px in rgba.as_chunks_mut::<4>().0 {
                    px.copy_from_slice(&[premul.r, premul.g, premul.b, premul.a]);
                }
            }
            _ => {}
        }
    }
}

fn gaussian_blur_premul(rgba: &mut [u8], width: u32, height: u32, sigma: f32, duplicate: bool) {
    if !sigma.is_finite() || sigma <= 0.05 {
        return;
    }
    let radius = (sigma * 3.0).ceil().clamp(1.0, 96.0) as i32;
    let kernel = gaussian_kernel(sigma, radius);
    let w = width as usize;
    let h = height as usize;
    let mut temp = vec![0.0f32; w * h * 4];

    for y in 0..h {
        let row = y * w * 4;
        for x in 0..w {
            let mut acc = [0.0f32; 4];
            for (k_idx, &weight) in kernel.iter().enumerate() {
                let sx = x as i32 + k_idx as i32 - radius;
                let sample_x = if duplicate {
                    sx.clamp(0, width as i32 - 1) as usize
                } else if sx < 0 || sx >= width as i32 {
                    continue;
                } else {
                    sx as usize
                };
                let idx = row + sample_x * 4;
                acc[0] += f32::from(rgba[idx]) * weight;
                acc[1] += f32::from(rgba[idx + 1]) * weight;
                acc[2] += f32::from(rgba[idx + 2]) * weight;
                acc[3] += f32::from(rgba[idx + 3]) * weight;
            }
            let out = row + x * 4;
            temp[out..out + 4].copy_from_slice(&acc);
        }
    }

    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0f32; 4];
            for (k_idx, &weight) in kernel.iter().enumerate() {
                let sy = y as i32 + k_idx as i32 - radius;
                let sample_y = if duplicate {
                    sy.clamp(0, height as i32 - 1) as usize
                } else if sy < 0 || sy >= height as i32 {
                    continue;
                } else {
                    sy as usize
                };
                let idx = (sample_y * w + x) * 4;
                acc[0] += temp[idx] * weight;
                acc[1] += temp[idx + 1] * weight;
                acc[2] += temp[idx + 2] * weight;
                acc[3] += temp[idx + 3] * weight;
            }
            let out = (y * w + x) * 4;
            rgba[out] = acc[0].round().clamp(0.0, 255.0) as u8;
            rgba[out + 1] = acc[1].round().clamp(0.0, 255.0) as u8;
            rgba[out + 2] = acc[2].round().clamp(0.0, 255.0) as u8;
            rgba[out + 3] = acc[3].round().clamp(0.0, 255.0) as u8;
        }
    }
}

fn gaussian_kernel(sigma: f32, radius: i32) -> Vec<f32> {
    let two_sigma_sq = 2.0 * sigma * sigma;
    let mut weights = Vec::with_capacity((radius * 2 + 1) as usize);
    let mut sum = 0.0f32;
    for d in -radius..=radius {
        let df = d as f32;
        let w = (-df * df / two_sigma_sq).exp();
        weights.push(w);
        sum += w;
    }
    if sum > 0.0 {
        for w in &mut weights {
            *w /= sum;
        }
    }
    weights
}

fn apply_color_matrix_premul(rgba: &mut [u8], m: &[f32; 20]) {
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = f32::from(px[3]) / 255.0;
        let (r, g, b) = if a > 0.0 {
            (
                (f32::from(px[0]) / 255.0 / a).clamp(0.0, 1.0),
                (f32::from(px[1]) / 255.0 / a).clamp(0.0, 1.0),
                (f32::from(px[2]) / 255.0 / a).clamp(0.0, 1.0),
            )
        } else {
            (0.0, 0.0, 0.0)
        };
        let nr = (m[0] * r + m[1] * g + m[2] * b + m[3] * a + m[4]).clamp(0.0, 1.0);
        let ng = (m[5] * r + m[6] * g + m[7] * b + m[8] * a + m[9]).clamp(0.0, 1.0);
        let nb = (m[10] * r + m[11] * g + m[12] * b + m[13] * a + m[14]).clamp(0.0, 1.0);
        let na = (m[15] * r + m[16] * g + m[17] * b + m[18] * a + m[19]).clamp(0.0, 1.0);
        px[0] = (nr * na * 255.0).round().clamp(0.0, 255.0) as u8;
        px[1] = (ng * na * 255.0).round().clamp(0.0, 255.0) as u8;
        px[2] = (nb * na * 255.0).round().clamp(0.0, 255.0) as u8;
        px[3] = (na * 255.0).round().clamp(0.0, 255.0) as u8;
    }
}

fn apply_offset_premul(rgba: &mut [u8], width: u32, height: u32, dx: f32, dy: f32) {
    let shift_x = dx.round() as i32;
    let shift_y = dy.round() as i32;
    if shift_x == 0 && shift_y == 0 {
        return;
    }
    let src = rgba.to_vec();
    rgba.fill(0);
    let w = width as i32;
    let h = height as i32;
    for y in 0..h {
        let sy = y - shift_y;
        if sy < 0 || sy >= h {
            continue;
        }
        for x in 0..w {
            let sx = x - shift_x;
            if sx < 0 || sx >= w {
                continue;
            }
            let s = ((sy * w + sx) * 4) as usize;
            let d = ((y * w + x) * 4) as usize;
            rgba[d..d + 4].copy_from_slice(&src[s..s + 4]);
        }
    }
}

fn apply_drop_shadow_premul(
    rgba: &mut [u8],
    width: u32,
    height: u32,
    dx: f32,
    dy: f32,
    std_dev: f32,
    color: [f32; 4],
) {
    let src = rgba.to_vec();
    let mut shadow = vec![0u8; rgba.len()];
    let sr = color[0].clamp(0.0, 1.0);
    let sg = color[1].clamp(0.0, 1.0);
    let sb = color[2].clamp(0.0, 1.0);
    let sa = color[3].clamp(0.0, 1.0);

    let shift_x = dx.round() as i32;
    let shift_y = dy.round() as i32;
    let w = width as i32;
    let h = height as i32;
    for y in 0..h {
        let sy = y - shift_y;
        if sy < 0 || sy >= h {
            continue;
        }
        for x in 0..w {
            let sx = x - shift_x;
            if sx < 0 || sx >= w {
                continue;
            }
            let alpha = f32::from(src[((sy * w + sx) * 4 + 3) as usize]) / 255.0 * sa;
            let d = ((y * w + x) * 4) as usize;
            shadow[d] = (sr * alpha * 255.0).round().clamp(0.0, 255.0) as u8;
            shadow[d + 1] = (sg * alpha * 255.0).round().clamp(0.0, 255.0) as u8;
            shadow[d + 2] = (sb * alpha * 255.0).round().clamp(0.0, 255.0) as u8;
            shadow[d + 3] = (alpha * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    gaussian_blur_premul(&mut shadow, width, height, std_dev, false);

    // Porter-Duff SourceOver: src over shadow.
    for (idx, (dst, s)) in rgba
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(src.as_chunks::<4>().0)
        .enumerate()
    {
        let sh = &shadow[idx * 4..idx * 4 + 4];
        let sa_f = f32::from(s[3]) / 255.0;
        let inv = 1.0 - sa_f;
        dst[0] = (f32::from(s[0]) + f32::from(sh[0]) * inv)
            .round()
            .clamp(0.0, 255.0) as u8;
        dst[1] = (f32::from(s[1]) + f32::from(sh[1]) * inv)
            .round()
            .clamp(0.0, 255.0) as u8;
        dst[2] = (f32::from(s[2]) + f32::from(sh[2]) * inv)
            .round()
            .clamp(0.0, 255.0) as u8;
        dst[3] = (f32::from(s[3]) + f32::from(sh[3]) * inv)
            .round()
            .clamp(0.0, 255.0) as u8;
    }
}
