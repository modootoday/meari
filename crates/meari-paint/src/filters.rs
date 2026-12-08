use blitz_dom::util::ToColorColor as _;
use style::color::AbsoluteColor;
pub(crate) use style::computed_values::filter::single_value::T as StyloFilter;

use anyrender::filters::{Filter, FilterEffect};

// Meari: pass element `currentColor` into filter conversion so `drop-shadow` resolves `currentColor` accurately.
pub(crate) fn convert_filters(
    filters: &[StyloFilter],
    current_color: &AbsoluteColor,
) -> Option<Filter> {
    if filters.is_empty() {
        return None;
    }

    let filter = Filter::linear_list(
        filters
            .iter()
            .filter_map(|filter| convert_single_filter(filter, current_color)),
    );
    (!filter.nodes().is_empty()).then_some(filter)
}

pub(crate) fn convert_single_filter(
    filter: &StyloFilter,
    current_color: &AbsoluteColor,
) -> Option<FilterEffect> {
    Some(match filter {
        StyloFilter::Blur(radius) => FilterEffect::blur(radius.px()),
        StyloFilter::Brightness(amount) => FilterEffect::brightness(amount.0),
        StyloFilter::Contrast(amount) => FilterEffect::contrast(amount.0),
        StyloFilter::Grayscale(amount) => FilterEffect::grayscale(amount.0),
        StyloFilter::HueRotate(angle) => FilterEffect::hue_rotate(angle.radians()),
        StyloFilter::Invert(amount) => FilterEffect::invert(amount.0),
        StyloFilter::Opacity(amount) => FilterEffect::opacity(amount.0),
        StyloFilter::Saturate(amount) => FilterEffect::saturate(amount.0),
        StyloFilter::Sepia(amount) => FilterEffect::sepia(amount.0),
        StyloFilter::DropShadow(shadow) => FilterEffect::drop_shadow(
            shadow.horizontal.px(),
            shadow.vertical.px(),
            shadow.blur.px(),
            // Meari: resolve CSS `currentColor` against the element's computed color instead of black.
            shadow
                .color
                .resolve_to_absolute(current_color)
                .as_color_color(),
        ),
        StyloFilter::Url(_) => return None,
    })
}
