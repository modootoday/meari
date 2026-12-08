# Meari paint backend correction

This is a source-pinned fork of the published Rust `blitz-paint` 0.3.0-beta.4
package, from DioxusLabs/blitz revision
`92b11f1bd8ab7975411328b0406a95a09445b4e7`, directory `packages/blitz-paint`.
It is published as `meari-paint` (library name `blitz_paint`); the MIT OR Apache-2.0
licenses and upstream attribution are retained.
See [upstream](https://github.com/DioxusLabs/blitz/tree/92b11f1bd8ab7975411328b0406a95a09445b4e7/packages/blitz-paint).

Meari changes SVG background/mask image layers to repeat vector tiles using
the same origin, clipping, positioning and per-axis repetition rules as other
CSS image layers. The upstream path painted one SVG tile regardless of repeat.
`paint_scene_checked` reports the bounded vector tile budget instead of
publishing an incomplete frame as successful. The offscreen CPU and GL paint
adapters use this checked entry point. `prepare_scene_checked` records a validated
vector scene and reports unsupported custom/resource paint instead of silently
recording transparency. Native first-frame and redraw adapters now call the
checked prepare/replay path.

Additional Wave B/C Meari extensions (annotated with `// Meari:` in source):

- **`DropShadow` `currentColor` resolution.** `convert_filters` and
  `convert_single_filter` (`src/filters.rs`) accept the element's computed
  `AbsoluteColor` so `filter: drop-shadow(... currentColor)` resolves to the
  element's color rather than black.
- **`backdrop-filter: blur` & `filter` raster/GPU fallback.**
  `src/backdrop_filter/{mod.rs,raster.rs}` and `src/render/element_tree.rs`
  provide `BackdropFilterSpec`, CPU-backed `vello_cpu` scene/backdrop blur
  rasterization (`composite_scene_with_filters`), and GPU-safe lowered image
  layer fallbacks (`lower_scene_filters_for_gpu`) while preserving rounded
  border-box clips on backdrop-only layers.
- **Native form control chrome & `accent-color`.**
  `src/render/form_controls.rs` resolves CSS `accent-color` (including custom
  properties) and paints `<select>` label + chevron chrome, `<input type="color">`
  swatches, and unstyled `<input type="range">` Chromium track, filled progress,
  and thumb.

Scoped resource recording and full parity with browser paint pipelines remain
additional work.
Generated Native applications use the same path dependency and registry patch.

The fork is a renderer implementation dependency, not a replacement UI SDK.
It does not claim complete CSS, font, accessibility or browser parity.
