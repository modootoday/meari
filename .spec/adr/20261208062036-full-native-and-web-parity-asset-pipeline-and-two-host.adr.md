---
id: adr:meari/20261208062036
title: "Full Native and Web parity, asset pipeline, and two-host synchronized HMR"
status: active
created: 2026-12-08T06:20:36Z
updated: 2026-12-08T06:21:21Z
---

# Full Native and Web parity, asset pipeline, and two-host synchronized HMR

## Context

Native and Web hosts currently diverge across typed source inputs, custom paint surfaces, overlay/virtual-list controls, asset/CSS bundling in `meari-builder`, and coordinated live updates. `WebDocument` rejects typed source inputs and lacks parity for newer contracts, while synchronized two-host HMR lacks completed transport and dual-host frame acknowledgement wiring.

See [[sot:meari/architecture-and-support-boundaries]] and [[sot:meari/implementation-status]].

## Decision

1. **Full Native and Web `WebDocument` parity**
   - Align `WebDocument` (`crates/meari` with `wasm` feature) with `InteractiveDocument` across controlled `<input>`, `<textarea>`, `<select>`, `type="number"|"range"|"color"`, interactive pointer/wheel/key/cursor events, `CustomPaintSurface` canvas callbacks, top-layer overlays, virtualized lists, and runtime hook state snapshots.
   - Preserve identical domain diagnostics and revision/generation rejection guards across both targets.

2. **`meari-builder` asset and CSS pipeline**
   - Unify declared font, image, SVG icon, and CSS/Tailwind project rewriting across Native embedded resources and Web static output bundles, preserving SHA-256 content integrity manifests and deterministic asset URL mapping.

3. **Two-host synchronized HMR protocol**
   - Drive Native and Web hosts through a shared revision coordinator: compile/prepare both targets, commit reversible source replacements on each host, require explicit frame/DOM acknowledgements (`render_application_frame` receipt on Native, committed DOM/paint receipt on Web) before advancing the shared high-water mark, and roll back both hosts atomically using committed rollback tokens if either target fails.

## Consequences

- Downstream Wave B Web parity, builder asset pipeline, and HMR transport lanes share one explicit architectural contract without duplicating policy inside `meari-builder` or browser glue.
- Passing compilation or single-host DOM commit remains distinct from two-host synchronized frame acknowledgement.
