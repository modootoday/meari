# Meari DOM layout correction

This is a source-pinned fork of the published Rust `blitz-dom` 0.3.0-beta.4
package, from DioxusLabs/blitz revision
`92b11f1bd8ab7975411328b0406a95a09445b4e7`, directory `packages/blitz-dom`.
It is published as `meari-dom` (library name `blitz_dom`); the MIT OR Apache-2.0
licenses and upstream attribution are retained.
See [upstream](https://github.com/DioxusLabs/blitz/tree/92b11f1bd8ab7975411328b0406a95a09445b4e7/packages/blitz-dom).

Meari changes (decision record: `adr:meari/20261030035135`):

- **Inline width rounding.** Upstream rounds the inline content width and the
  measured inline size up to a whole pixel (`.ceil()`). Chrome rounds up to a
  1/64px `LayoutUnit` (`LayoutUnit::FromFloatCeil`). Both points in
  `src/layout/inline/` now use `layout_unit_ceil`, marked with `Meari:`
  comments, so right-aligned text keeps Chrome's position.
- **Platform queries.** OS `cfg` checks (macOS action modifier, macOS
  Backspace handling, `-apple-system`/`BlinkMacSystemFont` aliases) ask
  `meari-platform` for the current OS family instead (`src/util.rs`). iOS is
  approximated by the macOS answer.
- **Stacking-context hit-testing & `ContextMenu` dispatch.**
  `Node::hit_inner` (`src/node/node/hit_testing.rs`) keeps border-box
  coordinates for `pos_z`/`neg_z` hoisted children on inline roots and handles
  scrolled root `position: fixed` overlays via `is_root_sc`; `src/events/mod.rs`
  dispatches `DomEventData::ContextMenu` on secondary `MouseUp` outside drags and
  on `ContextMenu` / `Shift+F10` `KeyDown`.
- **CSS `@container` queries.** `UserAgentStylesheet::parse` enables Stylo
  `layout.container-queries.enabled` and injects `CssRule::Container` rules in
  Servo-mode stylesheets (`src/container_query/rules.rs`). `TElement::query_container_size`
  resolves ancestor `ContainerQueryEnv` dimensions (`src/container_query/mod.rs`,
  `src/stylo/element_traversal.rs`) and `BaseDocument::resolve` runs a bounded
  layout-restyle settle loop (`MAX_CONTAINER_SETTLE_PASSES = 4`,
  `src/styling/resolve.rs`).
- **Deterministic `AnimationTimeline`.** `src/animation_timeline/mod.rs` and
  `BaseDocument::{animation_timeline, advance_animation_timeline}` sync with
  Stylo `DocumentAnimationSet` (`src/stylo/document_styling.rs`) for stepped
  `@keyframes` / transition evaluation.
- **Form control intrinsic sizing & UA chrome defaults.**
  `src/layout/taffy_tree.rs` and `src/styling/font_metrics.rs` compute `<select>`
  intrinsic widths from `<option>` labels plus chevron spacing and Chromium-aligned
  dimensions for `<input type="color">` (`44x23`) and `<input type="range">`
  (`129x24`), backed by UA defaults in `UserAgentStylesheet::default_sheet`
  and `BaseDocument::custom_property_css` (`src/document/queries.rs`).
- **Source layout only.** To meet Meari's lint-structure rules, files over 600
  lines were split item by item into `x/mod.rs` plus child modules, a few long
  bodies were moved into helper functions verbatim, and inline test modules
  were moved to `tests/` files. Top-level modules are stored in the grouping
  folders `styling/`, `content/` and `tree_access/` and loaded with `#[path]`.
  Module paths, public API and behaviour are unchanged.

The fork is a layout implementation dependency, not a replacement UI SDK.
It does not claim complete CSS or browser parity.
