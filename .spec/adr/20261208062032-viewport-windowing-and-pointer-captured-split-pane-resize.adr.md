---
id: adr:meari/20261208062032
title: Viewport windowing and pointer-captured split pane resize contract
status: active
created: 2026-12-08T06:20:32Z
updated: 2026-12-08T06:21:20Z
---

# Viewport windowing and pointer-captured split pane resize contract

## Context

Rendering thousands of rows or nested tree nodes via eager DOM expansion causes prohibitive layout and paint costs. Interactive multi-pane applications also need deterministic divider dragging backed by pointer capture and minimum pane constraints. Both capabilities must share portable domain specifications across Core, Native, and Web hosts.

See [[sot:meari/architecture-and-support-boundaries]] and [[sot:meari/implementation-status]].

## Decision

1. **Viewport windowing contract (`crates/meari/src/domain/controls/virtual_list.rs`)**
   - Define `VirtualListRowHeight` (`Fixed(u32)` and `Measured { estimated: u32 }`), `VirtualListSpec` (`item_count`, `row_height`, `overscan`, `viewport_height_px`), and `VirtualWindowSlice` (`start_index`, `end_index`, `offset_top_px`, `total_height_px`).
   - Virtualized lists and flattened trees materialize only `[start_index, end_index)` plus overscan while preserving stable item keys, `total_height_px` scroll geometry, and `offset_top_px` positioning.
   - Reserve `crates/meari-native/src/application/virtual_list/mod.rs` and `crates/meari-native/src/infrastructure/document/virtual_list.rs` for Wave B windowing calculation and DOM slice reconciliation.

2. **Pointer-captured split pane resize contract (`crates/meari/src/domain/controls/virtual_list.rs`)**
   - Define `SplitPaneSpec` with `orientation` (horizontal or vertical), `min_primary_px`, `min_secondary_px`, and `initial_ratio_bp` (basis points `0..=10_000`).
   - Divider dragging binds to existing `PointerEventData` capture (`onPointerDown` acquires pointer capture, `onPointerMove` clamps against `min_primary_px`/`min_secondary_px`, `onPointerUp`/`onPointerCancel` releases capture and commits the final ratio).

## Consequences

- Downstream list/tree virtualization and split-pane runtime lanes compile against a shared, serializable portable specification without exposing renderer node IDs in `meari::domain`.
- Existing `.map()` repeat IR remains unaffected.
