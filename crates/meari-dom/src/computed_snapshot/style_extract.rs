//! Resolved CSS style extraction for [`ComputedNodeSnapshot`](super::ComputedNodeSnapshot).

use crate::computed_snapshot::{
    ComputedNodeSnapshot, CornerRadii, EdgeSizes, FlexGridSnapshot, RgbaColor, TransformMatrix2D,
    TypographySnapshot,
};
use crate::{BaseDocument, Node, resolve_2d_transform};
use style::properties::ComputedValues;
use style::values::computed::font::LineHeight;
use style::values::computed::length::CSSPixelLength;
use style::values::computed::{BorderCornerRadius, ZIndex};
use style::values::generics::NonNegative;
use style::values::generics::length::GenericLengthPercentageOrNormal;
use style::values::specified::box_::DisplayInside;
use style_traits::ToCss;

/// Populates resolved visual, typography, flex/grid, and transform fields on `snapshot`
/// using Stylo [`ComputedValues`] and [`BaseDocument::resolved_style_value`].
pub(super) fn populate_resolved_styles(
    doc: &BaseDocument,
    node: &Node,
    styles: &ComputedValues,
    snapshot: &mut ComputedNodeSnapshot,
) {
    let current_color = styles.clone_color();
    let bg = styles
        .get_background()
        .background_color
        .resolve_to_absolute(&current_color);
    snapshot.background_color = Some(RgbaColor::from_absolute(&bg));

    let border_styles = styles.get_border();
    snapshot.border_color = Some(resolve_border_color(
        border_styles,
        &current_color,
        snapshot.border,
    ));
    snapshot.border_radius =
        resolve_corner_radii(border_styles, snapshot.bounds.width, snapshot.bounds.height);

    snapshot.opacity = styles.get_effects().opacity;
    snapshot.z_index = match styles.get_position().z_index {
        ZIndex::Integer(v) => Some(v),
        ZIndex::Auto => None,
    };
    snapshot.overflow_x = styles.clone_overflow_x().to_css_string();
    snapshot.overflow_y = styles.clone_overflow_y().to_css_string();
    snapshot.position = styles.clone_position().to_css_string();

    snapshot.typography = Some(extract_typography(doc, node, styles, &current_color));
    snapshot.flex_grid = Some(extract_flex_grid(
        doc,
        node,
        styles,
        snapshot.content_box.width,
        snapshot.content_box.height,
    ));
    snapshot.transform = extract_transform(doc, node, styles);
}

fn resolve_border_color(
    border_styles: &style::properties::style_structs::Border,
    current_color: &style::color::AbsoluteColor,
    widths: EdgeSizes,
) -> RgbaColor {
    let chosen = if widths.top > 0.0 {
        &border_styles.border_top_color
    } else if widths.right > 0.0 {
        &border_styles.border_right_color
    } else if widths.bottom > 0.0 {
        &border_styles.border_bottom_color
    } else if widths.left > 0.0 {
        &border_styles.border_left_color
    } else {
        &border_styles.border_top_color
    };
    let resolved = chosen.resolve_to_absolute(current_color);
    RgbaColor::from_absolute(&resolved)
}

fn resolve_corner_radius(radius: &BorderCornerRadius, width: f32, height: f32) -> f32 {
    let rx = radius.0.width.0.resolve(CSSPixelLength::new(width)).px();
    let ry = radius.0.height.0.resolve(CSSPixelLength::new(height)).px();
    if (rx - ry).abs() <= f32::EPSILON {
        rx
    } else {
        0.5 * (rx + ry)
    }
}

fn resolve_corner_radii(
    border_styles: &style::properties::style_structs::Border,
    width: f32,
    height: f32,
) -> CornerRadii {
    CornerRadii {
        top_left: resolve_corner_radius(&border_styles.border_top_left_radius, width, height),
        top_right: resolve_corner_radius(&border_styles.border_top_right_radius, width, height),
        bottom_right: resolve_corner_radius(
            &border_styles.border_bottom_right_radius,
            width,
            height,
        ),
        bottom_left: resolve_corner_radius(&border_styles.border_bottom_left_radius, width, height),
    }
}

fn extract_typography(
    doc: &BaseDocument,
    node: &Node,
    styles: &ComputedValues,
    current_color: &style::color::AbsoluteColor,
) -> TypographySnapshot {
    let font = styles.get_font();
    let text_styles = styles.get_inherited_text();
    let font_size = font.font_size.computed_size().px();

    let line_height = match font.line_height {
        LineHeight::Normal => None,
        LineHeight::Number(multiplier) => Some(font_size * multiplier.0),
        LineHeight::Length(length) => Some(length.0.px()),
    };

    let letter_spacing_raw = doc.resolved_style_value(node.id, "letter-spacing");
    let letter_spacing = if letter_spacing_raw.is_empty() || letter_spacing_raw == "normal" {
        None
    } else {
        Some(
            text_styles
                .letter_spacing
                .0
                .resolve(CSSPixelLength::new(font_size))
                .px(),
        )
    };

    TypographySnapshot {
        font_family: doc.resolved_style_value(node.id, "font-family"),
        font_size,
        font_weight: font.font_weight.value(),
        line_height,
        letter_spacing,
        text_align: text_styles.text_align.to_css_string(),
        color: Some(RgbaColor::from_absolute(current_color)),
    }
}

fn resolve_gap(
    gap: &GenericLengthPercentageOrNormal<NonNegative<style::values::computed::LengthPercentage>>,
    basis: f32,
) -> Option<f32> {
    match gap {
        GenericLengthPercentageOrNormal::Normal => None,
        GenericLengthPercentageOrNormal::LengthPercentage(lp) => {
            Some(lp.0.resolve(CSSPixelLength::new(basis)).px())
        }
    }
}

fn extract_flex_grid(
    doc: &BaseDocument,
    node: &Node,
    styles: &ComputedValues,
    content_width: f32,
    content_height: f32,
) -> FlexGridSnapshot {
    let display = styles.clone_display();
    let pos = styles.get_position();
    let is_flex = display.inside() == DisplayInside::Flex;
    let is_grid = display.inside() == DisplayInside::Grid;

    FlexGridSnapshot {
        display: display.to_css_string(),
        flex_direction: is_flex.then(|| doc.resolved_style_value(node.id, "flex-direction")),
        flex_wrap: is_flex.then(|| doc.resolved_style_value(node.id, "flex-wrap")),
        justify_content: (is_flex || is_grid)
            .then(|| doc.resolved_style_value(node.id, "justify-content")),
        align_items: (is_flex || is_grid).then(|| doc.resolved_style_value(node.id, "align-items")),
        align_self: Some(doc.resolved_style_value(node.id, "align-self")),
        flex_grow: pos.flex_grow.0,
        flex_shrink: pos.flex_shrink.0,
        row_gap: resolve_gap(&pos.row_gap, content_height),
        column_gap: resolve_gap(&pos.column_gap, content_width),
        grid_template_columns: is_grid
            .then(|| doc.resolved_style_value(node.id, "grid-template-columns")),
        grid_template_rows: is_grid
            .then(|| doc.resolved_style_value(node.id, "grid-template-rows")),
    }
}

fn extract_transform(
    doc: &BaseDocument,
    node: &Node,
    styles: &ComputedValues,
) -> Option<TransformMatrix2D> {
    let scale = doc.viewport().scale() as f64;
    if let Some(affine) = node.transform().as_deref() {
        let [a, b, c, d, e, f] = affine.as_coeffs();
        let (e, f) = if scale.is_finite() && scale > 0.0 && (scale - 1.0).abs() > f64::EPSILON {
            (e / scale, f / scale)
        } else {
            (e, f)
        };
        return Some(TransformMatrix2D { a, b, c, d, e, f });
    }

    let size = node.final_layout().size;
    let reference_box = euclid::Rect::new(
        euclid::Point2D::new(CSSPixelLength::new(0.0), CSSPixelLength::new(0.0)),
        euclid::Size2D::new(
            CSSPixelLength::new(size.width),
            CSSPixelLength::new(size.height),
        ),
    );
    resolve_2d_transform(styles.get_box(), reference_box).map(|affine| {
        let [a, b, c, d, e, f] = affine.as_coeffs();
        TransformMatrix2D { a, b, c, d, e, f }
    })
}
