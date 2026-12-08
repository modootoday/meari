use std::sync::{Arc, Mutex};

use crate::stylo_to_parley;
use app_units::Au;
use parley::{FontContext, FontVariation};
use skrifa::MetadataProvider as _;
use skrifa::charmap::Charmap;
use style::properties::style_structs::Font as FontStyles;
use style::{
    device::servo::FontMetricsProvider,
    font_metrics::FontMetrics,
    values::computed::{CSSPixelLength, font::QueryFontMetricsFlags},
};

/// Query fontique for the fonts matching `font_styles` (family list and attributes).
fn query_for_font_styles<'a>(
    font_ctx: &'a mut FontContext,
    font_styles: &'a FontStyles,
) -> parley::fontique::Query<'a> {
    use parley::fontique::Attributes;

    let mut query = font_ctx.collection.query(&mut font_ctx.source_cache);
    let families = font_styles
        .font_family
        .families
        .iter()
        .map(stylo_to_parley::query_font_family);
    query.set_families(families);
    query.set_attributes(Attributes {
        width: stylo_to_parley::font_width(font_styles.font_width),
        weight: stylo_to_parley::font_weight(font_styles.font_weight),
        style: stylo_to_parley::font_style(font_styles.font_style),
    });
    query
}

#[derive(Clone)]
pub(crate) struct BlitzFontMetricsProvider {
    pub(crate) font_ctx: Arc<Mutex<FontContext>>,
}

impl core::fmt::Debug for BlitzFontMetricsProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "BlitzFontMetricsProvider")
    }
}

impl FontMetricsProvider for BlitzFontMetricsProvider {
    fn query_font_metrics(
        &self,
        _vertical: bool,
        font_styles: &FontStyles,
        font_size: CSSPixelLength,
        _flags: QueryFontMetricsFlags,
    ) -> FontMetrics {
        use parley::fontique::{Query, QueryFont, QueryStatus};
        use skrifa::instance::{LocationRef, Size};
        use skrifa::metrics::{GlyphMetrics, Metrics};

        // Lock font_ctx. Explicit reborrow required for borrow checker.
        let mut font_ctx = self.font_ctx.lock().unwrap();
        let font_ctx = &mut *font_ctx;

        // Query fontique for the font that matches the font styles
        let mut query = query_for_font_styles(font_ctx, font_styles);
        // let fb_script = crate::swash_convert::script_to_fontique(script);
        // let fb_language = locale.and_then(crate::swash_convert::locale_to_fontique);
        // query.set_fallbacks(fontique::FallbackKey::new(fb_script, fb_language.as_ref()));

        let variations = stylo_to_parley::font_variations(&font_styles.font_variation_settings);
        // let features = self.rcx.features(style.font_features).unwrap_or(&[]);

        // fn name_of(font_ref: &skrifa::FontRef) -> String {
        //     use skrifa::string::StringId;
        //     font_ref
        //         .localized_strings(StringId::POSTSCRIPT_NAME)
        //         .english_or_first()
        //         .unwrap()
        //         .chars()
        //         .collect()
        // }

        fn find_font_for(query: &mut Query, ch: char) -> Option<QueryFont> {
            let mut font = None;
            query.matches_with(|q_font: &QueryFont| {
                use skrifa::MetadataProvider;

                let Ok(font_ref) = skrifa::FontRef::from_index(q_font.blob.as_ref(), q_font.index)
                else {
                    return QueryStatus::Continue;
                };

                let charmap = font_ref.charmap();
                if charmap.map(ch).is_some() {
                    font = Some(q_font.clone());
                    QueryStatus::Stop
                } else {
                    QueryStatus::Continue
                }
            });
            font
        }

        /// Scales the advance the same way as Parley's shaped glyph advances (font units × size / upem)
        /// rather than with skrifa's FreeType-compatible fixed-point scale, so that `ch`/`ic`
        /// lengths exactly match the width of the corresponding laid-out text.
        fn advance_of(
            query: &mut Query,
            ch: char,
            font_size: f32,
            variations: &[FontVariation],
        ) -> Option<f32> {
            let font = find_font_for(query, ch)?;
            let font_ref = skrifa::FontRef::from_index(font.blob.as_ref(), font.index).ok()?;
            let location = font_ref.axes().location(
                variations
                    .iter()
                    .map(|v| (skrifa::Tag::from_be_bytes(v.tag.to_bytes()), v.value)),
            );
            let location_ref = LocationRef::from(&location);
            let upem = Metrics::new(&font_ref, Size::unscaled(), location_ref).units_per_em;
            if upem == 0 {
                return None;
            }
            let glyph_metrics = GlyphMetrics::new(&font_ref, Size::unscaled(), location_ref);
            let char_map = Charmap::new(&font_ref);
            let glyph_id = char_map.map(ch)?;
            let advance = glyph_metrics.advance_width(glyph_id)?;
            Some(advance * (font_size / upem as f32))
        }

        fn metrics_of(
            query: &mut Query,
            ch: char,
            font_size: Size,
            variations: &[FontVariation],
        ) -> Option<(f32, Option<f32>, Option<f32>)> {
            let font = find_font_for(query, ch)?;
            let font_ref = skrifa::FontRef::from_index(font.blob.as_ref(), font.index).ok()?;
            let location = font_ref.axes().location(
                variations
                    .iter()
                    .map(|v| (skrifa::Tag::from_be_bytes(v.tag.to_bytes()), v.value)),
            );
            let location_ref = LocationRef::from(&location);
            let metrics = Metrics::new(&font_ref, font_size, location_ref);
            Some((metrics.ascent, metrics.x_height, metrics.cap_height))
        }

        let zero_advance = advance_of(&mut query, '0', font_size.px(), &variations);
        let ic_advance = advance_of(&mut query, '\u{6C34}', font_size.px(), &variations);
        let (ascent, x_height, cap_height) =
            metrics_of(&mut query, ' ', Size::new(font_size.px()), &variations)
                .unwrap_or((0.0, None, None));

        FontMetrics {
            ascent: CSSPixelLength::new(ascent),
            x_height: x_height.filter(|xh| *xh != 0.0).map(CSSPixelLength::new),
            cap_height: cap_height.map(CSSPixelLength::new),
            zero_advance_measure: zero_advance.map(CSSPixelLength::new),
            ic_width: ic_advance.map(CSSPixelLength::new),
            script_percent_scale_down: None,
            script_script_percent_scale_down: None,
        }
    }

    fn base_size_for_generic(
        &self,
        generic: style::values::computed::font::GenericFontFamily,
    ) -> style::values::computed::Length {
        let size = match generic {
            style::values::computed::font::GenericFontFamily::Monospace => 13.0,
            _ => 16.0,
        };
        style::values::computed::Length::from(Au::from_f32_px(size))
    }
}

// Meari: measure `<select>` intrinsic width from its widest `<option>` label plus dropdown chevron space.
pub(crate) fn measure_select_intrinsic(
    doc: &mut crate::BaseDocument,
    select_id: crate::NodeId,
    font_size: f32,
    line_height: f32,
) -> taffy::Size<f32> {
    let nodes = &doc.nodes;
    let font_ctx = &doc.font_ctx;
    let layout_ctx = &mut doc.layout_ctx;
    let mut labels = Vec::new();
    let mut pending = Vec::new();
    if let Some(node) = nodes.get(select_id) {
        pending.extend(node.children.iter().copied().rev());
    }
    while let Some(child_id) = pending.pop() {
        let Some(child) = nodes.get(child_id) else {
            continue;
        };
        if child
            .data
            .is_element_with_tag_name(&markup5ever::local_name!("option"))
        {
            let text = child
                .attr(markup5ever::local_name!("label"))
                .map(str::to_owned)
                .unwrap_or_else(|| child.text_content());
            let trimmed = text.trim().to_owned();
            if !trimmed.is_empty() {
                labels.push(trimmed);
            }
        } else if child
            .data
            .is_element_with_tag_name(&markup5ever::local_name!("optgroup"))
        {
            pending.extend(child.children.iter().copied().rev());
        }
    }
    let families: Vec<parley::FontFamilyName<'static>> = nodes
        .get(select_id)
        .and_then(|node| node.primary_styles())
        .map(|styles| {
            styles
                .get_font()
                .font_family
                .families
                .iter()
                .map(|family| match family {
                    style::values::computed::font::SingleFontFamily::FamilyName(name) => {
                        parley::FontFamilyName::Named(std::borrow::Cow::Owned(
                            name.name.to_string(),
                        ))
                    }
                    style::values::computed::font::SingleFontFamily::Generic(generic) => {
                        parley::FontFamilyName::Generic(
                            crate::stylo_to_parley::generic_font_family(*generic),
                        )
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let max_text_width = if labels.is_empty() {
        font_size * 2.5
    } else {
        let mut fonts = font_ctx.lock().unwrap();
        let mut max_w = 0.0f32;
        for label in &labels {
            let mut builder = layout_ctx.ranged_builder(&mut fonts, label, 1.0, true);
            builder.push_default(parley::StyleProperty::FontSize(font_size));
            if !families.is_empty() {
                builder.push_default(parley::StyleProperty::FontFamily(parley::FontFamily::List(
                    std::borrow::Cow::Borrowed(&families),
                )));
            }
            let mut layout = builder.build(label);
            layout.break_all_lines(None);
            max_w = max_w.max(layout.width());
        }
        max_w
    };
    let chevron_space = (font_size * 1.4).max(20.0);
    taffy::Size {
        width: (max_text_width + chevron_space).ceil(),
        height: line_height.max(font_size * 1.2),
    }
}
