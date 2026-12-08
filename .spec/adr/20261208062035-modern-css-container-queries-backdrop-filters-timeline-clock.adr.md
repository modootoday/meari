---
id: adr:meari/20261208062035
title: "Modern CSS container queries, backdrop filters, timeline clock, and form chrome"
status: active
created: 2026-12-08T06:20:35Z
updated: 2026-12-08T06:21:21Z
---

# Modern CSS container queries, backdrop filters, timeline clock, and form chrome

## Context

Meari's CSS and painting pipelines lack `@container` query evaluation environments, `backdrop-filter` / `filter` with `currentColor` resolution and GPU-safe raster fallbacks, deterministic animation frame stepping for `transition` and `@keyframes`, and native form chrome parity for `<select>`, `<input type="color">`, and `<input type="range">` (currently tracked as `gaps/react-native-form-chrome`).

See [[sot:meari/architecture-and-support-boundaries]] and [[sot:meari/implementation-status]].

## Decision

1. **Container queries (`crates/meari-dom/src/container_query/mod.rs`)**
   - Define `ContainerType` (`Normal`, `InlineSize`, `Size`) and `ContainerQueryEnv` storing resolved inline/block dimensions and optional container name so Stylo/layout integration can evaluate `@container` rules deterministically without global viewport leakage.

2. **Backdrop filter and filter contracts (`crates/meari-paint/src/backdrop_filter/mod.rs`)**
   - Define `BackdropFilterSpec` capturing blur radius, brightness/contrast/saturate/opacity multipliers, `currentColor`-resolved tint/shadow inputs, and explicit GPU-safe offscreen raster fallback flags when a target backend cannot execute shader backdrop sampling directly.

3. **Deterministic animation `TimelineClock` (`crates/meari/src/domain/host_boundary/timeline.rs`, `crates/meari-dom/src/animation_timeline/mod.rs`)**
   - Define `TimelineMode` (`DeterministicStep`, `LiveMonotonic`) and `TimelineClock` in `meari::domain` so headless tests and visual verification step transitions and `@keyframes` reproducibly at exact millisecond timestamps, while interactive windows advance monotonically.
   - Define `AnimationStepResult` and `AnimationTimeline` in `meari-dom` to track active property transitions, keyframes progress, and restyle dirty flags per step.

4. **Native form chrome paint parity**
   - Close `gaps/react-native-form-chrome` in downstream paint waves by rendering `<select>` selected label text and dropdown chevron, `<input type="color">` color swatch fill, and `<input type="range">` track/thumb chrome consistently with UA styling and resolved `currentColor`/accent tokens.

## Consequences

- Visual verification can test CSS `transition` and `@keyframes` deterministically at pinned timestamps under `TimelineMode::DeterministicStep` instead of leaving animations unverified.
- `meari-paint/src/` keeps its direct `.rs` file count at 8 by placing `backdrop_filter` in a dedicated subdirectory module.
