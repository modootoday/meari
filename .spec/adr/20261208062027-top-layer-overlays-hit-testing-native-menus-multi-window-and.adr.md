---
id: adr:meari/20261208062027
title: "Top-layer overlays, hit-testing, native menus, multi-window, and multi-MIME clipboard"
status: active
created: 2026-12-08T06:20:27Z
updated: 2026-12-08T06:21:20Z
---

# Top-layer overlays, hit-testing, native menus, multi-window, and multi-MIME clipboard

## Context

Desktop and web-parity applications built on Meari require floating surfaces (`Portal`, `Popover`, `ContextMenu`, `Modal`) with deterministic stacking and dismiss semantics, native application menu bars and context menus, secondary window ownership, and reliable multi-MIME clipboard exchange across OS backends. Without frozen portable contracts, overlay stacking, hit-testing, menu events, and window lifetimes risk diverging between `meari`, `meari-platform`, and `meari-native`.

See [[sot:meari/architecture-and-support-boundaries]] and [[sot:meari/implementation-status]].

## Decision

1. **Top-layer overlay domain IR (`crates/meari/src/domain/overlays/mod.rs`)**
   - Define `PortalTarget`, `OverlayKind` (`Portal`, `Popover`, `ContextMenu`, `Modal`), `DismissPolicy`, `FocusTrapPolicy`, `ViewportClampPolicy`, and `OverlayLayer`.
   - `OverlayLayer` preserves explicit `z_index` ordering, backdrop/modal blocking flags, dismiss policy, focus trap policy, and viewport clamping without embedding OS window handles or DOM pointers in the portable domain layer.
   - Top-layer hit-testing resolves from the highest `OverlayLayer` downward before falling back to document layers; `Modal` layers block pointer/keyboard traversal to underlying layers unless dismissed under `DismissPolicy`.

2. **Native menu bar and context menu port (`crates/meari-platform/src/port/mod.rs`)**
   - Define `MenuAccelerator`, `MenuItemKind` (`Action`, `Checkbox`, `Separator`, `Submenu`), `MenuItemSpec`, `MenuSpec`, `MenuEvent`, and `NativeMenuPort` (`set_menubar`, `show_context_menu`, `poll_menu_event`).
   - All OS menu handles and event loops stay confined behind `meari-platform`; portable/native application layers interact solely through `MenuSpec` and `MenuEvent`.

3. **Multi-window lifecycle port (`crates/meari-platform/src/port/mod.rs`)**
   - Define `WindowOwnership` (`Root`, `OwnedBy(u64)`), `SecondaryWindowDescriptor`, `MultiWindowEvent` (`Opened`, `Focused`, `CloseRequested`, `Closed`), and `MultiWindowPort` (`create_window`, `focus_window`, `close_window`, `list_windows`).
   - Closing a parent window cascades or rejects child close lifecycles through explicit `MultiWindowEvent` states rather than implicit Drop.

4. **Cross-OS multi-MIME clipboard strategy (`meari-platform`)**
   - `ClipboardPort` remains the single OS clipboard boundary for text and arbitrary MIME payloads (`read_mime`, `write_mime`, `available_mimes`).
   - Windows registers and enumerates explicit MIME format names; Unix/X11/Wayland and macOS adapters map MIME identifiers to native clipboard targets/pasteboard UTIs and return explicit `PlatformPortError::Unsupported` or `Unavailable` rather than silently coercing arbitrary binary payloads to plain text.

## Consequences

- Wave B overlay manager (`crates/meari-native/src/application/overlays/mod.rs`) and `meari-platform` OS adapters can implement top-layer stacking, native menus, multi-window coordination, and cross-OS multi-MIME clipboard support independently against frozen contracts.
- Existing single-window `PlatformHost` and `ClipboardPort` callers remain backwards-compatible.
