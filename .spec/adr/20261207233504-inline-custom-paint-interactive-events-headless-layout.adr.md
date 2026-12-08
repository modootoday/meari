---
id: adr:meari/20261207233504
title: "Inline custom paint, interactive events, headless layout snapshot, and React TSX contracts"
status: active
created: 2026-12-07T23:35:04Z
updated: 2026-12-07T23:37:32Z
---

# Inline custom paint, interactive events, headless layout snapshot, and React TSX contracts

## Context

Meari needs shared, backwards-compatible domain IR, DOM snapshot, retained 2D paint, and OS port contracts before implementing runtime features for interactive canvas surfaces, richer React/TSX authoring, headless layout/style inspection, and desktop file/clipboard integration.

At the same time, `crates/meari-html` is transitioning from an unmodified vendored copy of `blitz-html` to a maintained fork (per `adr:meari/20261030065055`), and `xtask` vendored verification on Windows checkouts must tolerate CRLF line endings when LF-normalized content matches the recorded SHA-256 manifest.

## Decision

1. **Inline retained 2D custom paint surfaces (`meari-paint`)**
   - Add `crates/meari-paint/src/custom_paint/mod.rs` defining `CustomPaintCommand`, `CustomPaintCallback`, `CustomPaintSurface`, and `CustomPaintRegistry` (erasing callbacks into `Arc<dyn Fn(&mut anyrender::Scene, &CustomPaintCommand) + Send + Sync>`).
   - Provide `paint_scene_with_custom_surfaces`, `paint_scene_checked_with_custom_surfaces`, and `prepare_scene_checked_with_custom_surfaces` so custom 2D vector content composites inside the same `anyrender` / `vello` frame as surrounding DOM layers.

2. **Interactive pointer, wheel, keyboard, pointer capture, and cursor model (`meari`)**
   - Add `crates/meari/src/domain/host_boundary/interaction_events.rs` defining `EventModifiers`, `PointerButton`, `PointerButtons`, `PointerEventKind`, `PointerEventData`, `WheelDeltaMode`, `WheelEventData`, `KeyEventData`, `CursorKind`, `FileDropEvent`, `InteractiveEventKind`, and `InteractiveEventBinding`, keeping domain IR `PartialEq + Eq` compatible.
   - Extend `crates/meari/src/domain/host_boundary/input_event.rs` with `Select`, `Textarea`, `Number`, `Range`, and `Color` `InputKind` variants and a numeric `InputPayload::Number` variant while preserving backwards compatibility for existing `Text` and `Checked` bindings.

3. **Headless computed layout & resolved style snapshot IR (`meari-dom`) and `meari-html` fork transition**
   - Add `crates/meari-dom/src/computed_snapshot/mod.rs` defining serializable `LayoutRect`, `EdgeSizes`, `CornerRadii`, `RgbaColor`, `TypographySnapshot`, `FlexGridSnapshot`, `TransformMatrix2D`, `ComputedNodeSnapshot`, and `ComputedTreeSnapshot`, along with `BaseDocument::computed_tree_snapshot(&self) -> ComputedTreeSnapshot`.
   - Remove `crates/meari-html/VENDORED.sha256` per `adr:meari/20261030065055` so `meari-html` becomes a maintained workspace fork, and update `xtask/src/structure/vendored.rs` to normalize `\r\n` to `\n` for UTF-8 text files before reporting vendored hash drift.

4. **React/TSX authoring IR extensions (`meari`)**
   - Extend `HookSlot` with `Ref(String)` and `Context(String)` and add `crates/meari/src/domain/state/ref_handle.rs` (`RefBinding`, `RefKind`) and `crates/meari/src/domain/state/context.rs` (`ContextDeclaration`, `ContextProvider`, `ContextConsumer`).
   - Add `crates/meari/src/domain/state_program/reducer.rs` (`ReducerSpec`, `ReducerActionPayload`, `ReducerBranch`, `ReducerPayloadField`) and `StateUpdate::DispatchPayload` for typed payload `useReducer` actions.
   - Extend `Repeat` and `Component` validation/equality for typed object-array `.map()` (`Record` items with scalar fields, `key={item.id}`, conditional predicates, and click handlers) plus `refs`, `contexts`, and `reducers` component metadata.

5. **OS platform ports (`meari-platform`)**
   - Extend `crates/meari-platform/src/port/mod.rs` with `PlatformPortError`, `ClipboardPort` (text and multi-MIME read/write/enumeration), `FileFilter`, `FileDialogOptions`, `FileDialogPort` (open/save dialogs), and `FileDropSupport`, keeping all OS-specific implementations confined to `meari-platform`.

## Consequences

- Downstream runtime, parser, and renderer waves can build in parallel against frozen, backwards-compatible domain, DOM, paint, and platform port contracts.
- Existing serialized component IR, state bindings, and platform host traits remain valid without breaking existing callers or tests.
- Removing `crates/meari-html/VENDORED.sha256` subjects `meari-html` to workspace structure lints (file length, directory count, and OS-cfg boundaries), which it currently satisfies.
