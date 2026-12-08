//! Meari: native form control chrome painting (`accent-color`, `<select>`, `<input type="color">`, `<input type="range">`, checkbox, radio).
use super::ElementCx;
use crate::color::{Color, ToColorColor as _};
use anyrender::PaintScene;
use blitz_dom::{NodeId, local_name};
use blitz_traits::shell::ColorScheme;
use kurbo::{Affine, BezPath, Cap, Circle, Join, Point, Rect, RoundedRect, Stroke, Vec2};
use parley::{FontFamily, FontFamilyName, FontStyle, FontWeight, GenericFamily, StyleProperty};
use peniko::Fill;
use std::borrow::Cow;
use style::{
    computed_values::border_style::T as BorderStyle,
    dom::TElement as _,
    values::{
        computed::font::{GenericFontFamily, SingleFontFamily},
        generics::image::GenericImage,
    },
};

const CHROMIUM_ACCENT_LIGHT: Color = Color::from_rgba8(0, 117, 255, 255);
const CHROMIUM_ACCENT_DARK: Color = Color::from_rgba8(153, 200, 255, 255);
const DISABLED_ACCENT: Color = Color::from_rgba8(209, 209, 209, 255);

impl ElementCx<'_, '_> {
    // Meari: identify unstyled `<input type="range">` (excluding custom `range-parts` or author-styled backgrounds/borders).
    pub(super) fn is_unstyled_range_input(&self) -> bool {
        if self.node.local_name() != "input"
            || self.node.attr(local_name!("type")) != Some("range")
            || self
                .element
                .attrs()
                .iter()
                .any(|attr| &*attr.name.local == "data-meari-range-parts")
        {
            return false;
        }
        // Meari: treat Tailwind preflight zero-width `border: 0 solid` the same as `border: none`.
        let border = self.style.get_border();
        let no_border = [
            (
                border.border_top_style,
                (self.frame.padding_box.y0 - self.frame.border_box.y0).abs(),
            ),
            (
                border.border_right_style,
                (self.frame.border_box.x1 - self.frame.padding_box.x1).abs(),
            ),
            (
                border.border_bottom_style,
                (self.frame.border_box.y1 - self.frame.padding_box.y1).abs(),
            ),
            (
                border.border_left_style,
                (self.frame.padding_box.x0 - self.frame.border_box.x0).abs(),
            ),
        ]
        .iter()
        .all(|(side, width)| *side == BorderStyle::None || *width < 0.01);
        if !no_border {
            return false;
        }
        let current = self.style.clone_color();
        let bg = self
            .style
            .get_background()
            .background_color
            .resolve_to_absolute(&current)
            .as_srgb_color();
        if bg.components[3] != 0.0 {
            return false;
        }
        let layers = &self.style.get_background().background_image.0;
        let ua_range_layers = layers.len() == 2
            && matches!(layers[0], GenericImage::Gradient(_))
            && matches!(layers[1], GenericImage::Gradient(_));
        let empty_layers = layers.iter().all(|img| matches!(img, GenericImage::None));
        empty_layers || ua_range_layers
    }

    pub(super) fn draw_input(&self, scene: &mut impl PaintScene) {
        let local = self.node.local_name();
        if local == "select" {
            self.draw_select(scene);
            return;
        }
        if local != "input" {
            return;
        }

        let type_attr = self.node.attr(local_name!("type"));
        let disabled = self.node.attr(local_name!("disabled")).is_some();
        let accent_color = self.resolve_accent_color(disabled);

        match type_attr {
            Some("checkbox") => {
                let Some(checked) = self.element.checkbox_input_checked() else {
                    return;
                };
                let width = self.frame.border_box.width();
                let height = self.frame.border_box.height();
                let scale = (width.min(height) - 4.0).max(0.0) / 16.0;
                let frame = self.frame.border_box.to_rounded_rect(scale * 2.0);
                draw_checkbox(scene, checked, frame, self.transform, accent_color, scale);
            }
            Some("radio") => {
                let Some(checked) = self.element.checkbox_input_checked() else {
                    return;
                };
                let width = self.frame.border_box.width();
                let height = self.frame.border_box.height();
                let scale = (width.min(height) - 4.0).max(0.0) / 16.0;
                let frame = self.frame.border_box.to_rounded_rect(scale * 2.0);
                draw_radio_button(
                    scene,
                    checked,
                    frame.center(),
                    self.transform,
                    accent_color,
                    scale,
                );
            }
            Some("color") => {
                self.draw_color_input(scene);
            }
            Some("range") if self.is_unstyled_range_input() => {
                self.draw_range_input(scene, accent_color, disabled);
            }
            _ => {}
        }
    }

    // Meari: resolve CSS `accent-color` from inline styles, inherited custom properties, or Chromium default.
    fn resolve_accent_color(&self, disabled: bool) -> Color {
        if disabled {
            return DISABLED_ACCENT;
        }
        let dark = self.context.dom.viewport().color_scheme == ColorScheme::Dark;
        let default_accent = if dark {
            CHROMIUM_ACCENT_DARK
        } else {
            CHROMIUM_ACCENT_LIGHT
        };
        let current_color = self.style.clone_color().as_srgb_color();

        let mut cursor = Some(self.node.id);
        while let Some(node_id) = cursor {
            let Some(node) = self.context.dom.get_node(node_id) else {
                break;
            };
            if let Some(raw_style) = node.attr(local_name!("style"))
                && let Some(raw_accent) = extract_style_property(raw_style, "accent-color")
            {
                let trimmed = raw_accent.trim();
                if trimmed.eq_ignore_ascii_case("auto") {
                    return default_accent;
                }
                if let Some(resolved) = self.parse_accent_value(trimmed, current_color) {
                    return resolved;
                }
            }
            cursor = node.parent;
        }

        for name in ["accent-color", "meari-accent-color"] {
            if let Some(css) = blitz_dom::BaseDocument::custom_property_css(&self.style, name)
                && let Some(resolved) = self.parse_accent_value(css.trim(), current_color)
            {
                return resolved;
            }
        }

        default_accent
    }

    fn parse_accent_value(&self, raw: &str, current_color: Color) -> Option<Color> {
        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case("currentcolor") {
            return Some(current_color);
        }
        if let Some(inner) = trimmed
            .strip_prefix("var(")
            .and_then(|s| s.strip_suffix(')'))
        {
            let var_name = inner.split(',').next()?.trim().strip_prefix("--")?;
            let css = blitz_dom::BaseDocument::custom_property_css(&self.style, var_name)?;
            return self.parse_accent_value(&css, current_color);
        }
        color::parse_color(trimmed)
            .ok()
            .map(|c| c.to_alpha_color::<color::Srgb>())
    }

    // Meari: paint `<select>` selected option text and dropdown chevron inside its content box.
    fn draw_select(&self, scene: &mut impl PaintScene) {
        if self.node.data.has_attr(local_name!("multiple"))
            || self
                .element
                .attr_parsed::<usize>(local_name!("size"))
                .is_some_and(|s| s > 1)
        {
            return;
        }

        let content = self.frame.content_box;
        if content.width() <= 0.0 || content.height() <= 0.0 {
            return;
        }

        let text_color = self.style.clone_color().as_srgb_color();
        let chevron_space = (16.0 * self.scale).min(content.width() * 0.4);
        let text_clip = Rect::new(
            content.x0,
            content.y0,
            (content.x1 - chevron_space).max(content.x0),
            content.y1,
        );

        if let Some(label) = self.selected_select_label()
            && !label.is_empty()
            && text_clip.width() > 1.0
        {
            self.draw_select_label(scene, &label, text_clip, text_color);
        }

        let cx = (content.x1 - 5.0 * self.scale).max(content.x0 + 4.0 * self.scale);
        let cy = content.center().y;
        let arm = 3.5 * self.scale;
        let drop = 1.75 * self.scale;
        let mut chevron = BezPath::new();
        chevron.move_to((cx - arm, cy - drop));
        chevron.line_to((cx, cy + drop));
        chevron.line_to((cx + arm, cy - drop));
        let stroke = Stroke {
            width: 1.4 * self.scale,
            join: Join::Round,
            start_cap: Cap::Round,
            end_cap: Cap::Round,
            ..Default::default()
        };
        scene.stroke(&stroke, self.transform, text_color, None, &chevron);
    }

    fn selected_select_label(&self) -> Option<String> {
        let mut options: Vec<(bool, Option<String>, String)> = Vec::new();
        let mut pending: Vec<NodeId> = self.node.children.iter().copied().rev().collect();
        while let Some(child_id) = pending.pop() {
            let Some(child) = self.context.dom.get_node(child_id) else {
                continue;
            };
            if child.data.is_element_with_tag_name(&local_name!("option")) {
                let selected = child.data.has_attr(local_name!("selected"));
                let value = child.attr(local_name!("value")).map(str::to_owned);
                let label = child
                    .attr(local_name!("label"))
                    .map(str::to_owned)
                    .unwrap_or_else(|| child.text_content())
                    .trim()
                    .to_owned();
                options.push((selected, value, label));
            } else if child
                .data
                .is_element_with_tag_name(&local_name!("optgroup"))
            {
                pending.extend(child.children.iter().copied().rev());
            }
        }
        if let Some((_, _, label)) = options.iter().rfind(|(selected, _, _)| *selected) {
            return Some(label.clone());
        }
        if let Some(select_val) = self.node.attr(local_name!("value"))
            && let Some((_, _, label)) = options
                .iter()
                .find(|(_, val, label)| val.as_deref().unwrap_or(label.as_str()) == select_val)
        {
            return Some(label.clone());
        }
        options.into_iter().next().map(|(_, _, label)| label)
    }

    fn draw_select_label(
        &self,
        scene: &mut impl PaintScene,
        text: &str,
        clip_rect: Rect,
        text_color: Color,
    ) {
        let font = self.style.get_font();
        let font_size = font.font_size.computed_size().px() * self.scale as f32;
        let font_weight = FontWeight::new(font.font_weight.value());
        let font_style = match font.font_style {
            style::values::computed::FontStyle::NORMAL => FontStyle::Normal,
            style::values::computed::FontStyle::ITALIC => FontStyle::Italic,
            other => FontStyle::Oblique(Some(other.oblique_degrees())),
        };
        let families: Vec<FontFamilyName<'static>> = font
            .font_family
            .families
            .iter()
            .map(|family| match family {
                SingleFontFamily::FamilyName(name) => {
                    FontFamilyName::Named(Cow::Owned(name.name.to_string()))
                }
                SingleFontFamily::Generic(generic) => FontFamilyName::Generic(match generic {
                    GenericFontFamily::Serif => GenericFamily::Serif,
                    GenericFontFamily::Monospace => GenericFamily::Monospace,
                    GenericFontFamily::Cursive => GenericFamily::Cursive,
                    GenericFontFamily::Fantasy => GenericFamily::Fantasy,
                    GenericFontFamily::SystemUi => GenericFamily::SystemUi,
                    _ => GenericFamily::SansSerif,
                }),
            })
            .collect();

        let layout = super::PLACEHOLDER_CONTEXT.with_borrow_mut(|(font_cx, layout_cx)| {
            let mut shared = super::PLACEHOLDER_FONTS
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let fonts = shared.as_mut().unwrap_or(font_cx);
            let mut builder = layout_cx.ranged_builder(fonts, text, 1.0, true);
            builder.push_default(StyleProperty::FontSize(font_size));
            builder.push_default(StyleProperty::FontWeight(font_weight));
            builder.push_default(StyleProperty::FontStyle(font_style));
            if !families.is_empty() {
                builder.push_default(StyleProperty::FontFamily(FontFamily::List(Cow::Owned(
                    families,
                ))));
            }
            let mut layout = builder.build(text);
            layout.break_all_lines(None);
            layout
        });

        let y = clip_rect.y0 + ((clip_rect.height() - f64::from(layout.height())) * 0.5).max(0.0);
        let transform = self.transform * Affine::translate((clip_rect.x0, y));
        self.context.layer_manager.maybe_with_layer(
            scene,
            true,
            1.0,
            self.transform,
            &clip_rect,
            None,
            None,
            |scene| {
                let mut draw_text_context = self.context.draw_text_context.borrow_mut();
                draw_text_context.color_override = Some(text_color);
                crate::text::stroke_text(
                    scene,
                    layout.lines(),
                    self.context.dom,
                    transform,
                    self.scale,
                    self.node.id,
                    &mut draw_text_context,
                );
                draw_text_context.color_override = None;
            },
        );
    }

    // Meari: paint `<input type="color">` swatch inside its border and padding box.
    fn draw_color_input(&self, scene: &mut impl PaintScene) {
        let swatch_box = self.frame.content_box;
        if swatch_box.width() <= 0.0 || swatch_box.height() <= 0.0 {
            return;
        }
        let raw = self
            .node
            .attr(local_name!("value"))
            .unwrap_or("#000000")
            .trim();
        let swatch = color::parse_color(raw)
            .ok()
            .map(|c| c.to_alpha_color::<color::Srgb>())
            .unwrap_or(Color::BLACK);
        let radius = 1.0 * self.scale;
        let shape = swatch_box.to_rounded_rect(radius);
        scene.fill(Fill::NonZero, self.transform, swatch, None, &shape);
        let edge = Color::from_rgba8(0, 0, 0, 38);
        scene.stroke(
            &Stroke::new(1.0 * self.scale),
            self.transform,
            edge,
            None,
            &shape,
        );
    }

    // Meari: paint unstyled `<input type="range">` Chromium track, filled progress, and thumb.
    fn draw_range_input(&self, scene: &mut impl PaintScene, accent_color: Color, disabled: bool) {
        let box_rect = self.frame.content_box;
        if box_rect.width() <= 0.0 || box_rect.height() <= 0.0 {
            return;
        }
        let min = self
            .node
            .attr(local_name!("min"))
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(0.0);
        let max = self
            .node
            .attr(local_name!("max"))
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > min)
            .unwrap_or(if 100.0 > min { 100.0 } else { min + 100.0 });
        let value = self
            .node
            .attr(local_name!("value"))
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or((min + max) * 0.5)
            .clamp(min, max);
        let fraction = ((value - min) / (max - min)).clamp(0.0, 1.0);

        let thumb_d = (16.0 * self.scale)
            .min(box_rect.width())
            .min(box_rect.height());
        let thumb_r = thumb_d * 0.5;
        let track_h = (8.0 * self.scale).min(box_rect.height());
        let track_r = track_h * 0.5;
        let cy = box_rect.center().y;
        let track = Rect::new(box_rect.x0, cy - track_r, box_rect.x1, cy + track_r);
        let track_shape = track.to_rounded_rect(track_r);

        let dark = self.context.dom.viewport().color_scheme == ColorScheme::Dark;
        let track_bg = if dark {
            Color::from_rgba8(59, 59, 59, 255)
        } else {
            Color::from_rgba8(239, 239, 239, 255)
        };
        let track_border = Color::from_rgba8(118, 118, 118, 128);
        let alpha = if disabled { 0.5 } else { 1.0 };

        scene.fill(
            Fill::NonZero,
            self.transform,
            track_bg.multiply_alpha(alpha),
            None,
            &track_shape,
        );
        scene.stroke(
            &Stroke::new(1.0 * self.scale),
            self.transform,
            track_border.multiply_alpha(alpha),
            None,
            &track_shape,
        );

        let thumb_x = track.x0 + thumb_r + fraction * (track.width() - thumb_d).max(0.0);
        let fill_rect = Rect::new(track.x0, track.y0, thumb_x.max(track.x0), track.y1);
        if fill_rect.width() > 0.0 {
            let fill_shape = fill_rect.to_rounded_rect(track_r);
            scene.fill(
                Fill::NonZero,
                self.transform,
                accent_color.multiply_alpha(alpha),
                None,
                &fill_shape,
            );
        }

        let thumb = Circle::new((thumb_x, cy), thumb_r);
        scene.fill(
            Fill::NonZero,
            self.transform,
            accent_color.multiply_alpha(alpha),
            None,
            &thumb,
        );
    }
}

fn extract_style_property<'a>(raw_style: &'a str, target_prop: &str) -> Option<&'a str> {
    let mut depth = 0usize;
    let mut start = 0usize;
    let mut result = None;
    for (idx, ch) in raw_style.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ';' if depth == 0 => {
                if let Some((prop, val)) = raw_style[start..idx].split_once(':')
                    && prop.trim().eq_ignore_ascii_case(target_prop)
                {
                    result = Some(val.trim());
                }
                start = idx + 1;
            }
            _ => {}
        }
    }
    if start < raw_style.len()
        && let Some((prop, val)) = raw_style[start..].split_once(':')
        && prop.trim().eq_ignore_ascii_case(target_prop)
    {
        result = Some(val.trim());
    }
    result
}

fn draw_checkbox(
    scene: &mut impl PaintScene,
    checked: bool,
    frame: RoundedRect,
    transform: Affine,
    accent_color: Color,
    scale: f64,
) {
    if checked {
        scene.fill(Fill::NonZero, transform, accent_color, None, &frame);
        let mut path = BezPath::new();
        path.move_to((2.0, 9.0));
        path.line_to((6.0, 13.0));
        path.line_to((14.0, 2.0));

        path.apply_affine(Affine::translate(Vec2 { x: 2.0, y: 1.0 }).then_scale(scale));

        let style = Stroke {
            width: 2.0 * scale,
            join: Join::Round,
            miter_limit: 10.0,
            start_cap: Cap::Round,
            end_cap: Cap::Round,
            dash_pattern: Default::default(),
            dash_offset: 0.0,
        };

        scene.stroke(&style, transform, Color::WHITE, None, &path);
    } else {
        scene.fill(Fill::NonZero, transform, Color::WHITE, None, &frame);
        scene.stroke(&Stroke::default(), transform, accent_color, None, &frame);
    }
}

fn draw_radio_button(
    scene: &mut impl PaintScene,
    checked: bool,
    center: Point,
    transform: Affine,
    accent_color: Color,
    scale: f64,
) {
    let outer_ring = Circle::new(center, 8.0 * scale);
    let gap = Circle::new(center, 6.0 * scale);
    let inner_circle = Circle::new(center, 4.0 * scale);
    if checked {
        scene.fill(Fill::NonZero, transform, accent_color, None, &outer_ring);
        scene.fill(Fill::NonZero, transform, Color::WHITE, None, &gap);
        scene.fill(Fill::NonZero, transform, accent_color, None, &inner_circle);
    } else {
        const GRAY: Color = color::palette::css::GRAY;
        scene.fill(Fill::NonZero, transform, GRAY, None, &outer_ring);
        scene.fill(Fill::NonZero, transform, Color::WHITE, None, &gap);
    }
}
