---
id: adr:meari/20261208062033
title: "Runtime React hook scheduler, memoization, forwardRef, and error boundaries"
status: active
created: 2026-12-08T06:20:33Z
updated: 2026-12-08T06:21:20Z
---

# Runtime React hook scheduler, memoization, forwardRef, and error boundaries

## Context

Currently Meari folds mount-only `useEffect(..., [])` into initial state at compile time and rejects dependency arrays, cleanups, custom hooks, `useMemo`/`useCallback`, `forwardRef`/`useImperativeHandle`, and async/error boundaries. Expanding to interactive applications requires a deterministic, bounded portable IR for runtime hook scheduling without introducing arbitrary JavaScript evaluation.

See [[sot:meari/architecture-and-support-boundaries]] and [[sot:meari/implementation-status]].

## Decision

1. **Effect, memoization, custom hook, and boundary IR (`crates/meari/src/domain/state/effects.rs`)**
   - Define `EffectDependency`, `EffectCleanupKind`, `EffectNode`, `CustomHookDef`, `MemoSlot`, `CallbackSlot`, `ForwardRefHandle`, `AsyncBoundaryState` (`Idle`, `Pending`, `Ready`, `Failed`), and `ErrorBoundarySpec`.
   - Extend `HookSlot` (`crates/meari/src/domain/state/hooks.rs`) with `Effect(String)`, `Memo(String)`, `Callback(String)`, `CustomHook(String)`, and `ForwardRef(String)`.
   - Extend `Component` (`crates/meari/src/domain/mod.rs`) with `#[serde(default, skip_serializing_if = "Vec::is_empty")]` metadata collections (`effects`, `memos`, `callbacks`, `custom_hooks`, `forward_refs`, `error_boundaries`), updating `Component::semantic_eq` and `domain::validation` to erase spans and verify hook slot ordering and identifier uniqueness.

2. **Bounded runtime hook semantics**
   - Effects track explicit `EffectDependency` lists and declarative `EffectCleanupKind` actions; cleanups execute deterministically before re-running an effect on dependency change and on unmount.
   - `MemoSlot` and `CallbackSlot` cache derived scalar/record expressions or bound callback identities keyed by explicit dependencies.
   - `ForwardRefHandle` binds imperative ref targets (`focus`, `scrollIntoView`, custom imperative handles) without exposing raw DOM pointers.
   - `AsyncBoundaryState` and `ErrorBoundarySpec` model bounded pending/ready/failed transitions and fallback rendering without catching arbitrary JS exceptions.

## Consequences

- Existing serialized `Component` JSON payloads remain 100% backwards-compatible due to `#[serde(default, skip_serializing_if = "Vec::is_empty")]`.
- Unsupported dynamic expressions or unrestricted closure escapes continue to produce explicit `Diagnostic::unsupported` errors.
