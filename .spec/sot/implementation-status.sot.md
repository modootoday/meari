---
id: sot:meari/implementation-status
title: Implementation status (React + Tailwind on Native/Web)
status: draft
verify: cargo xtask visual-test
created: 2026-10-29
updated: 2026-12-08
rel:
  governs: [crates/meari-visual]
---

# Implementation status (React + Tailwind on Native/Web)

## Rule

이 표가 React + Tailwind 기능별 Native/Web 지원 현황의 정본이다. 기능을 추가·변경하면 visual-test 픽스처와 함께 이 표를 갱신한다.


Evidence: `cargo xtask visual-test` (Native blitz/vello_cpu offscreen vs headless Chrome, same Tailwind v4.3.3 CSS).
Fixtures in `crates/meari-visual/fixtures/{supported,gaps}`. Wave C integrated run 2026-12-08 (Windows 11 host, Tailwind v4.3.3, pinned Noto cache, 63 fixtures total: 62 supported + 1 gap, `--gate advisory`, exit `0`): **57 MATCH, 5 ADVISORY, 1 KNOWN-GAP, 0 MISMATCH, 0 LAYOUT-MISMATCH, 0 ERROR**. Of the 5 Wave B (`[[adr:meari/20261208062027]]`–`[[adr:meari/20261208062036]]`) supported fixtures: `react-effect-custom-hook` 0.400% MATCH; `tw-container-query` 0.583%, `portal-popover-modal` 0.910%, `tw-backdrop-animation` 1.021%, and `virtual-list-slice` 1.153% are ADVISORY (glyph AA / rounded-edge AA with equal layout, zero layout bugs); `react-use-reducer-payload` remains 0.591% ADVISORY. `gaps/react-native-form-chrome` improved from 2.587% (Wave 3) / 2.514% (pre-fix Wave C) to **2.140% KNOWN-GAP** after fixing Tailwind preflight `border: 0 solid` in `is_unstyled_range_input()`, and remains in `gaps/` due to unimplemented `<input type="color">` inner swatch wrapper padding and `<select>` native metrics. No `.tolerance` files were raised.
This is automated pixel comparison on Windows 11 only; **no human visual check, no Linux/macOS Wave C run, no real wasm-bindgen glue run**.

### CI (GitHub Actions, `.github/workflows/ci.yml`)

2026-10-30에 추가. 첫 실행(run 41005132053, push 트리거)은 세 OS 모두 실패했다:
- Windows: `cargo clippy`에서 LNK1104. `.cargo/config.toml`의 `[env]`가 TMP/TEMP를 `runtime/build-cache/tmp`로 강제하는데 이 폴더는 git 제외라 새 체크아웃에 없다. → 각 잡 초반에 `mkdir -p runtime/build-cache/tmp`.
- Linux·macOS: `cargo test`의 폰트 테스트(`both_profiles_resolve_generics_to_noto_first`, macOS는 `latin_slice_keeps_variable_gpos`도) 실패. Noto 캐시가 비어 있으면 병렬 테스트가 같은 파일을 동시에 받고, 프로세스 전역 `OnceLock`(generic_fonts `cached_faces`)이 다운로드 완료 전에 빈 목록으로 굳는다. → `cargo xtask fonts-fetch`를 `cargo test` 앞으로 옮겼다(개발 호스트와 같은 웜 캐시). 콜드 캐시 경합 자체는 코드상 잠재 결함으로 남는다.
수정 후 재실행 결과는 아직 없다.

**트리거: 수동 전용(workflow_dispatch).** push/PR 자동 실행은 없다. 입력 `linux`(기본 true), `windows`(기본 false), `macos`(기본 false)로 OS를 고른다. 예: `gh workflow run ci.yml -R modootoday/meari -f linux=false -f windows=true`. 선택된 잡은 모든 게이트를 그대로 돈다.

| 잡 | 트리거 | 게이트 | PixelGate |
|---|---|---|---|
| Linux `ubuntu-24.04` | 수동(기본 on) | fmt, clippy -D warnings, test, lint-structure --strict(위반 0, OS cfg는 meari-platform·테스트 코드에만), spec-check, visual-test | Strict |
| Windows `windows-2022` | 수동(기본 off) | clippy, test, visual-test | Advisory |
| macOS `macos-15` (arm64) | 수동(기본 off, 비용) | clippy, test, visual-test | Advisory |

모든 OS에서 렌더 실패(ERROR)와 레이아웃 불일치(LAYOUT-MISMATCH)는 실패다. 허용치는 픽스처의 `.tolerance`만 쓰고 CI에서 바꾸지 않는다.

macOS 러너의 한계: macOS 실기기가 없어 GitHub 호스티드 가상 머신으로 대체한다. 이 잡은 오프스크린 CPU 렌더와 헤드리스 Chrome 비교만 검증한다. 실제 창(winit), GL, Retina 배율, 입력·접근성, 앱 번들 실행은 검증하지 않으며 macOS용 GL 부트스트랩 어댑터는 원래 없다. `#[ignore]` 테스트는 어느 OS에서도 돌지 않는다([[guide:meari/ignored-tests]]). Linux Strict 기준선은 이 개발 장비에서 52 MATCH로 측정됐지만 러너의 시스템 폰트·Chrome 버전이 달라 첫 실행에서 차이가 날 수 있다. 차이가 나면 허용치를 올리지 말고 원인을 기록한다.

run 41013921431(dab9c74) 원인 기록:
- Linux Strict 텍스트 픽스처 다수 MISMATCH: native.png는 개발 장비와 동일, web.png만 다르다. Chrome 버전 차이가 아니다(개발 장비 156.0.8078.47, ubuntu-24.04 이미지 README도 156.0.8078.47). 러너 fontconfig가 `rgba=rgb`라 Chrome이 서브픽셀 LCD 텍스트(색 번짐)로 그린다. 개발 장비에서 `rgba=rgb`를 강제하면 러너 web.png와 0px 차이로 재현된다. → Linux에서는 호스트 설정 위에 `rgba=none`을 얹은 fontconfig(`host::chrome_fontconfig`)로 Chrome을 띄운다. 기준선·허용치 변경 없음. `--disable-lcd-text`는 opacity 레이어 아래 텍스트까지 바꿔 쓰지 않았다.
- macOS input-intrinsic-width LAYOUT-MISMATCH: macOS native는 개발 장비와 동일하고, Chrome 쪽 input border-box가 204px(개발 장비 255px)이다. 행 합계가 정확히 가용 폭(432px)이라 flex 축소인지 CoreText 평균 글자폭 차이인지 미확정. `cdp-screenshot.mjs`가 픽스처마다 `web-metrics.json`(Chrome 버전, input 실측 폭·제약 없는 복제본의 고유 폭·해석된 폰트)을 남겨 다음 macOS 실행에서 판별한다.

### Tailwind

| Feature | Status | Evidence |
|---|---|---|
| spacing / sizing | 구현됨 | tw-spacing-sizing |
| flex / grid layout | 구현됨 | tw-flex-layout, tw-grid-layout, flex-row, grid-cards |
| color, border, radius, shadow | 구현됨 | tw-color-border-shadow, rounded-border, solid-box |
| gradients (`in oklab`) | 구현됨 | peniko interpolation_cs mapping |
| typography | 부분 (text AA tolerance 1.6%) | tw-typography.tolerance |
| theme tokens | 구현됨 (AA tolerance) | tw-theme-tokens |
| responsive breakpoints | 구현됨 | tw-responsive |
| overflow clip (`overflow-hidden`) | 구현됨 | tw-scroll-overflow |
| internal scroll (`overflow-{x,y}-{auto,scroll,hidden}`, pinned scroll offsets) | 구현됨 (clip + offset pixel-matched; idle frame) | tw-overflow-scroll-offset + `.scroll` |
| wheel scroll, clamping, `overflow:hidden` ignores wheel | 구현됨 (blitz scroll chain) | meari-native tests/rendering/overflow_scroll.rs |
| ring / divide / space-x | 구현됨 (spread-only box-shadow painted as solid fill; 0.161%) | supported/tw-ring-divide-space, tests/rendering/ring_shadow.rs |
| transforms (rotate/translate/scale) | 구현됨 (0.000%) | supported/tw-transform |
| truncate / aspect-ratio / opacity | 구현됨 (0.348%) | supported/tw-truncate-aspect |
| scrollbars | 구현됨 (overlay, Chromium fade timing, thumb drag tested); visual test compares the idle frame with Chrome `--hide-scrollbars` — classic 15px Chrome scrollbars are not reproduced. 방침(2026-10-30): 비교 기준은 overlay(Chrome `--hide-scrollbars` idle frame)로 고정한다. 근거: meari native는 overlay 스크롤바(Chromium fade)를 정본으로 구현하고, classic 15px gutter는 layout width를 바꾸는 별도 모드라 정본이 아니다. classic 모드는 미구현으로 남긴다 | overflow_scroll.rs (opacity, thumb drag) |
| dark mode | 구현됨 | dark-tw-dark-mode, dark-scheme |
| state variants (hover/focus/disabled) | 구현됨 | tw-state-variants |
| `group-*` / `peer-*` variants | 부분: `group-hover:*` (idle frame), `group-[.cls]:*`, `peer-[.cls]:*` MATCH (1.271%, glyph AA tolerance 1.3% with bbox evidence). `peer-checked:*` with host `<input defaultChecked>` MATCH 0.350% at default 0.5% (defaultChecked → `checked` attribute seeds `:checked`) | supported/tw-group-peer, supported/tw-peer-checked |
| transition / animation | 구현됨 (Wave B/C, `tw-backdrop-animation` 1.021% ADVISORY glyph/edge AA at `t=600ms`): deterministic `TimelineClock` (`TimelineMode::DeterministicStep` vs `LiveMonotonic`), `AnimationTimeline`, and `<name>.timeline` (`time_ms=<u64>`) harness seeking (`NativeRenderer::layout(..., time_seconds)` + Web `document.getAnimations()` pause/seek) for `@keyframes` / `transition` | supported/tw-backdrop-animation + `.timeline`, `tests/studio_hooks_css_hmr_e2e.rs`, `[[adr:meari/20261208062035]]` |
| `backdrop-filter: blur(...)` & `filter` (`currentColor`) | 구현됨 (Wave B/C, `tw-backdrop-animation` 1.021% ADVISORY glyph/edge AA): `BackdropFilterSpec`, `DropShadow` `currentColor` resolution in `meari-paint/src/filters.rs`, and GPU-safe CPU-backed rasterized backdrop/filter fallback | supported/tw-backdrop-animation, `tests/studio_hooks_css_hmr_e2e.rs`, `[[adr:meari/20261208062035]]` |
| `@container` queries (`container-type: inline-size \| size`) | 구현됨 (Wave B/C, `tw-container-query` 0.583% ADVISORY glyph AA with equal layout): `ContainerQueryEnv` + `element_traversal.rs` ancestor containment resolution + two-pass layout-restyle settle | supported/tw-container-query, `tests/studio_hooks_css_hmr_e2e.rs`, `[[adr:meari/20261208062035]]` |
| indeterminate `<progress>` (no `value`) | 방침: 미지원 비교. Chrome animates the indeterminate bar, so no deterministic frame exists; native paints the empty track. Only determinate `value`/`max` is MATCH | supported/html-progress |
| generic `sans-serif`/`serif`/`monospace` family | 구현됨: 정본은 고정 핀 Noto (Sans/Serif + KR/JP/스크립트별, 다운로드 캐시, sot:meari/fonts); Chrome 비교 경로는 하네스가 generic 키워드를 Noto로 매핑 (0.704%); canonical-font 2.658% ≤ 3.1% (s5 슬라이스 GPOS 복구 후; AA 차이, 사용자 승인 2026-10-30 11:11 KST로 상향) | supported/generic-font-family, supported/canonical-font, supported/script-* |

### React / TSX

| Feature | Status | Evidence |
|---|---|---|
| useState + event handlers | 구현됨 | app-counter, state-counter |
| design components Card/Button with variant/size | 구현됨 (`asChild` rejected) | app-card-dashboard, tests/environment/dom.rs |
| `cond && <El/>` | 구현됨 (lowered to `hidden`) | react-conditional, tests/sources/jsx_text.rs |
| literal array `.map` | 부분 (static string arrays, unique keys, ≤1024) | react-static-list-map |
| dynamic `.map` over state | 구현됨 (부분): dense non-empty string-array state (`[...xs, "lit"]` append, `xs.filter(x => x !== "lit")` remove, duplicate keys rejected at dispatch; 0.438% / append-filter 0.735% glyph AA tolerance 0.9%) 및 keyed object-array `.map()` (`items.map(item => <... key={item.id}>{item.label}</...>)`, scalar fields, active styling, item-keyed click dispatch; 0.273% MATCH, [[adr:meari/20261207233504]]). Computed items and arbitrary filter/map expressions remain rejected with diagnostics | supported/react-state-list-map, supported/react-list-append-filter, supported/react-object-list-map (0.273% MATCH), tests/hooks/state_list_map.rs, tests/canvas_events_headless_showcase.rs |
| ternary `cond ? <A/> : <B/>` | 구현됨 (both branches JSX elements, lowered to `hidden`; 0.050%) | supported/react-ternary, tests/hooks/ternary.rs |
| controlled form inputs (`value` + `onChange` + `onBlur`) | 부분 → Wave B/C 구현 확장: `<input>` text/checkbox (0.269% MATCH) 및 `<select>`, `<textarea>`, `<input type="number"\|"range"\|"color">` TSX/IR/state/normalization/DOM-patch 구현 (`[[adr:meari/20261207233504]]`). `<textarea>`/`<input type="number">` 0.152% MATCH; Wave B/C에서 `accent-color` 해석 및 native `<select>` 텍스트·화살표, `<input type="color">` 스와치, unstyled `<input type="range">` 트랙·썸 페인팅(Tailwind `border: 0 solid` 포함) 구현(`[[adr:meari/20261208062035]]`), `gaps/react-native-form-chrome` 2.140% KNOWN-GAP (`<input type="color">` 내부 패딩 및 `<select>` 네이티브 메트릭 차이 잔존) | supported/react-controlled-input, supported/react-controlled-form-inputs (0.152% MATCH), gaps/react-native-form-chrome (2.140% KNOWN-GAP), tests/react_hooks_and_forms_markup.rs, tests/canvas_events_headless_showcase.rs |
| useReducer | 구현됨 (부분): module-level `function reducer(state, action)`; literal actions (`"x"`, `{ type: "x" }`, 0.037% / 0.185%) 및 typed scalar payload actions (`dispatch({ type: "select", id: "..." })` / numeric step payload via `ReducerSpec` + `StateUpdate::DispatchPayload`; 0.591% ADVISORY glyph AA on Windows with equal layout, [[adr:meari/20261207233504]]). Unsupported dynamic expressions, reducers reading free variables, and actions reaching `throw` remain rejected with source diagnostics | supported/react-use-reducer, supported/react-use-reducer-switch, supported/react-use-reducer-payload (0.591% ADVISORY), meari-native/tests/hooks/use_reducer.rs, tests/canvas_events_headless_showcase.rs |
| useEffect with deps `[x]` or cleanup | 구현됨 (Wave B/C, `react-effect-custom-hook` 0.400% MATCH): dependency-tracked `EffectNode` (`EffectDependency`, `EffectCleanupKind`) + deterministic `EffectScheduler` (runs cleanup before re-run on dep change and on unmount, enforces `max_cycle_depth` guard, `[[adr:meari/20261208062033]]`) | supported/react-effect-custom-hook (0.400% MATCH), `tests/studio_hooks_css_hmr_e2e.rs`, `[[adr:meari/20261208062033]]` |
| custom hooks (`useX`) | 구현됨 (Wave B/C, `react-effect-custom-hook` 0.400% MATCH): module-level `function useX(...)` composing built-in hooks (`CustomHookDef`, `HookSlot::CustomHook`, `[[adr:meari/20261208062033]]`) | supported/react-effect-custom-hook (0.400% MATCH), `tests/studio_hooks_css_hmr_e2e.rs`, `[[adr:meari/20261208062033]]` |
| `useMemo` / `useCallback` | 구현됨 (Wave B/C, `react-effect-custom-hook` 0.400% MATCH): dependency-keyed `MemoSlot` / `CallbackSlot` (`[[adr:meari/20261208062033]]`) | supported/react-effect-custom-hook (0.400% MATCH), `tests/studio_hooks_css_hmr_e2e.rs`, `[[adr:meari/20261208062033]]` |
| `forwardRef` / `useImperativeHandle` / `ErrorBoundary` | 구현됨 (Wave B/C, bounded declarative contracts): `ForwardRefHandle`, `AsyncBoundaryState` (`Idle`/`Pending`/`Ready`/`Failed`), `ErrorBoundarySpec` (`<ErrorBoundary fallback={...}>`); unlowerable arbitrary JS promises/try-catch rejected with `Diagnostic::unsupported` | `tests/react_effects_and_hooks_markup.rs`, `tests/studio_hooks_css_hmr_e2e.rs`, `[[adr:meari/20261208062033]]` |
| `Portal` / `Popover` / `ContextMenu` / `Modal` top-layer overlays | 구현됨 (Wave B/C, `portal-popover-modal` 0.910% ADVISORY glyph/edge AA with equal layout): `OverlayManager`/`OverlayStack` (`OverlayLayer`, `PortalTarget`, `DismissPolicy`, `FocusTrapPolicy`, `ViewportClampPolicy`), `z-index` aware hit-testing, and `ContextMenu` DOM event (`[[adr:meari/20261208062027]]`) | supported/portal-popover-modal (0.910% ADVISORY), `tests/studio_hooks_css_hmr_e2e.rs`, `[[adr:meari/20261208062027]]` |
| `VirtualList` / `SplitPane` | 구현됨 (Wave B/C, `virtual-list-slice` 1.153% ADVISORY glyph AA with equal layout): viewport-windowed `VirtualList` (`20,000+` rows, `< 100` mounted DOM nodes, O(log N) prefix offsets, keyboard nav, `aria-setsize`/`aria-posinset`) and pointer-captured `SplitPane` resize (`[[adr:meari/20261208062032]]`) | supported/virtual-list-slice (1.153% ADVISORY), `tests/virtual_list_split_pane.rs`, `tests/studio_hooks_css_hmr_e2e.rs`, `[[adr:meari/20261208062032]]` |
| createContext / useContext | 구현됨 (부분): static `<Ctx.Provider value={...}>` provider tree propagation read by `useContext(Ctx)` (`ContextDeclaration`, `ContextProvider`, `ContextConsumer`, `HookSlot::Context`; 0.352% MATCH, [[adr:meari/20261207233504]]). Dynamic runtime context subscriptions and non-static provider trees remain rejected | supported/react-use-context (0.352% MATCH), tests/canvas_events_headless_showcase.rs |
| useRef | 구현됨 (부분): declarative `useRef(initial)` element / value / custom-paint surface handle bindings (`RefBinding`, `RefKind::{Element, Value, CustomPaint}`, `HookSlot::Ref`, `InteractiveDocument::ref_node_id`, [[adr:meari/20261207233504]]). Unrestricted mutable heap escape remains rejected | [[adr:meari/20261207233504]], tests/react_hooks_and_forms_markup.rs, tests/canvas_events_headless_showcase.rs |
| interactive JSX event bindings | 구현됨 (계약·파서·디스패치): `onPointerDown`, `onPointerMove`, `onPointerUp`, `onPointerCancel`, `onWheel`, `onKeyDown`, `onKeyUp` (`InteractiveEventBinding`, `InteractiveDocument` pointer capture / modifier-aware wheel & key `prevent_default` / cursor / file-drop, [[adr:meari/20261207233504]]) | [[adr:meari/20261207233504]], tests/canvas_events_headless_showcase.rs |
| useEffect (mount-only `[]`) | 구현됨 (`[]` literal/toggle/add 0.008% MATCH; deps & cleanup handled by Wave B `EffectScheduler`) | supported/react-use-effect, supported/react-effect-custom-hook, meari/tests/hooks/use_effect.rs, meari-native/tests/hooks/use_effect.rs |
| HTML form/a/code/blockquote/figure/small etc. | 구현됨 | form-tag, html-* |
| input `defaultValue` | 구현됨 | app-form |
| input placeholder (`::placeholder` color) | 구현됨 (meari-native projects `::placeholder{color}` onto the host as `text-decoration-color`, UA default #757575; meari-paint lays out the attribute with the editor's style when empty). Limits: only `color` from `::placeholder` (no font/opacity), placeholder layout uses system fonts only (no `@font-face`) | input-placeholder (0.349%, glyph AA), tests/pages/input_placeholder.rs |
| input intrinsic width | 구현됨 (Chromium size=20, 0.244%) | supported/input-intrinsic-width |
| inline content width rounding (1/64px LayoutUnit, Chrome FromFloatCeil) | 구현됨 (vendored blitz-dom in crates/meari-dom, [[adr:meari/20261030035135]]) | app-list, layout_unit_tests |
| `<progress>` | 구현 (native/fallback 두 모양, 0.000%) | supported/html-progress, tests/rendering/html_progress.rs |

### Native Runtime, Custom Paint & Platform Ports

| Feature | Status | Evidence |
|---|---|---|
| inline retained 2D custom paint (`CustomPaintSurface`) | 구현됨 (계약·합성·렌더러 통합): `CustomPaintCommand`, `CustomPaintCallback`, `CustomPaintSurface`, `CustomPaintRegistry`, `paint_scene_with_custom_surfaces`, `NativeRenderer` / `InteractiveDocument` registration & canvas-only repaint without Stylo restyle (0.283% MATCH, [[adr:meari/20261207233504]]) | supported/inline-canvas-container (0.283% MATCH), `crates/meari-paint/src/custom_paint/mod.rs`, tests/canvas_events_headless_showcase.rs |
| headless layout & style snapshot (`ComputedTreeSnapshot`) | 구현됨: `BaseDocument::computed_tree_snapshot()` in `meari-dom`, `headless_computed_tree` / `HtmlDocument::resolve_and_snapshot` in `meari-html`, and `InteractiveDocument::computed_tree_snapshot()` export serializable `LayoutRect`, `EdgeSizes`, `CornerRadii`, `RgbaColor`, `TypographySnapshot`, `FlexGridSnapshot`, and `TransformMatrix2D` without requiring a live window ([[adr:meari/20261207233504]]) | `crates/meari-dom/src/computed_snapshot/mod.rs`, `crates/meari-html/src/headless.rs`, tests/canvas_events_headless_showcase.rs |
| interactive pointer/wheel/keyboard/capture/cursor events | 구현됨: `PointerEventData`, `WheelEventData`, `KeyEventData`, `CursorKind`, `FileDropEvent`, `InteractiveEventBinding` + `InteractiveDocument` pointer capture, modifier-aware wheel/key `prevent_default`, dynamic `winit::cursor::CursorIcon`, and file-drop forwarding ([[adr:meari/20261207233504]]) | `crates/meari/src/domain/host_boundary/interaction_events.rs`, `crates/meari-native/src/infrastructure/document/ui_events/mod.rs`, tests/canvas_events_headless_showcase.rs |
| OS clipboard, file-dialog (Open/Save-As), and file-drop ports | 구현됨 (Wave B 확장): `ClipboardPort` (`arboard` + Win32 custom MIME + Unix/macOS multi-MIME bridge), `FileDialogPort` (`rfd` open/save_as + `FileSaver`/`DialogFilePicker`), `FileDropSupport`, and `PlatformPortError` confined to `meari-platform` ([[adr:meari/20261207233504]], [[adr:meari/20261208062027]]) | `crates/meari-platform/src/port/mod.rs`, `crates/meari-native/src/application/file_picker.rs`, tests/canvas_events_headless_showcase.rs |
| native menu bar, context menu, and multi-window lifecycle | 구현됨 (Wave B): `NativeMenuPort` (`set_menubar`, `show_context_menu`, `poll_menu_event`) and `MultiWindowPort` (`create_window`, `focus_window`, `close_window`, `list_windows` with `WindowOwnership` / `WindowStamp` isolation) confined to `meari-platform` + `meari-native/src/infrastructure/window/` ([[adr:meari/20261208062027]]) | `crates/meari-platform/src/port/mod.rs`, `crates/meari-platform/src/adapter/`, `crates/meari-native/src/infrastructure/window/` |
| WebDocument parity, asset/CSS bundling & two-host synchronized HMR | 구현됨 (Wave B): `WebDocument` parity (`useEffect` deps/cleanup, `Portal`/`OverlayLayer`, `VirtualList`, keyed object `.map()`, `useReducer` payload, `createContext`/`useContext`, `useRef`, controlled `<select>`/`<textarea>`/`number`/`range`/`color`, pointer/wheel/key listeners), `meari-builder` asset/CSS graph bundling, and two-host HMR with `NativeFrameAck` + `WebFrameAck` + atomic rollback ([[adr:meari/20261208062036]]) | `crates/meari/src/infrastructure/web_document/`, `crates/meari-builder/src/`, `crates/meari/src/application/bundling/` |


### Examples status (every fixture, Wave C run 2026-12-08)

| Example (fixture) | Set | Status | Diff % | Threshold | Evidence test |
|---|---|---|---|---|---|
| app-card-dashboard | supported | MATCH | 0.608% | 0.800% | tests/environment/dom.rs |
| app-counter | supported | MATCH | 0.124% | 0.500% | visual-test pixel diff |
| app-form | supported | MATCH | 0.867% | 1.000% | visual-test pixel diff |
| app-list | supported | MATCH | 0.329% | 0.500% | visual-test pixel diff |
| button-input | supported | MATCH | 0.311% | 0.500% | visual-test pixel diff |
| dark-scheme | supported | MATCH | 0.000% | 0.500% | visual-test pixel diff |
| dark-tw-dark-mode | supported | MATCH | 0.117% | 0.500% | visual-test pixel diff |
| flex-row | supported | MATCH | 0.000% | 0.500% | visual-test pixel diff |
| form-tag | supported | MATCH | 0.311% | 0.500% | visual-test pixel diff |
| generic-font-family | supported | MATCH | 0.866% | 1.000% | visual-test pixel diff |
| canonical-font | supported | MATCH | 2.658% | 3.100% | visual-test pixel diff + per-line ink bbox |
| grid-cards | supported | MATCH | 0.000% | 0.500% | visual-test pixel diff |
| heading-text | supported | MATCH | 0.764% | 0.900% | visual-test pixel diff |
| html-a | supported | MATCH | 0.157% | 0.500% | visual-test pixel diff |
| html-blockquote | supported | MATCH | 0.319% | 0.500% | visual-test pixel diff |
| html-code | supported | MATCH | 0.144% | 0.500% | visual-test pixel diff |
| html-figure | supported | MATCH | 0.126% | 0.500% | visual-test pixel diff |
| html-progress | supported | MATCH | 0.000% | 0.500% | tests/rendering/html_progress.rs |
| html-small | supported | MATCH | 0.113% | 0.500% | visual-test pixel diff |
| input-intrinsic-width | supported | MATCH | 0.244% | 0.500% | visual-test pixel diff |
| input-placeholder | supported | MATCH | 0.349% | 0.500% | tests/pages/input_placeholder.rs |
| react-conditional | supported | MATCH | 0.175% | 0.500% | tests/sources/jsx_text.rs |
| react-controlled-input | supported | MATCH | 0.277% | 0.500% | visual-test pixel diff |
| react-state-list-map | supported | MATCH | 0.424% | 0.500% | meari+meari-native tests/hooks/state_list_map.rs |
| react-static-list-map | supported | MATCH | 0.029% | 0.500% | visual-test pixel diff |
| react-ternary | supported | MATCH | 0.040% | 0.500% | meari+meari-native tests/hooks/ternary.rs |
| react-use-effect | supported | MATCH | 0.008% | 0.500% | meari+meari-native tests/hooks/use_effect.rs |
| rounded-border | supported | MATCH | 0.104% | 0.500% | visual-test pixel diff |
| solid-box | supported | MATCH | 0.000% | 0.500% | visual-test pixel diff |
| state-counter | supported | MATCH | 0.117% | 0.500% | visual-test pixel diff |
| tw-color-border-shadow | supported | MATCH | 0.190% | 0.500% | visual-test pixel diff |
| tw-flex-layout | supported | MATCH | 0.000% | 0.500% | visual-test pixel diff |
| tw-grid-layout | supported | MATCH | 0.014% | 0.500% | visual-test pixel diff |
| tw-overflow-scroll-offset | supported | MATCH | 0.015% | 0.500% | tests/rendering/overflow_scroll.rs (wheel, clamp, thumb drag) |
| tw-responsive | supported | MATCH | 0.000% | 0.500% | visual-test pixel diff |
| tw-ring-divide-space | supported | MATCH | 0.161% | 0.500% | meari-native tests/rendering/ring_shadow.rs |
| tw-scroll-overflow | supported | MATCH | 0.008% | 0.500% | visual-test pixel diff |
| tw-spacing-sizing | supported | MATCH | 0.000% | 0.500% | visual-test pixel diff |
| tw-state-variants | supported | MATCH | 0.726% | 0.900% | visual-test pixel diff |
| tw-theme-tokens | supported | MATCH | 0.757% | 0.900% | visual-test pixel diff |
| tw-transform | supported | MATCH | 0.000% | 0.500% | visual-test pixel diff |
| tw-truncate-aspect | supported | MATCH | 0.348% | 0.500% | visual-test pixel diff |
| tw-typography | supported | MATCH | 1.430% | 1.600% | visual-test pixel diff |
| react-list-append-filter | supported | MATCH | 0.794% | 0.900% | tests/hooks/state_list_map.rs |
| react-use-reducer | supported | MATCH | 0.042% | 0.500% | meari-native tests/hooks/use_reducer.rs |
| react-use-reducer-switch | supported | MATCH | 0.410% | 0.500% | meari-native tests/hooks/use_reducer.rs |
| tw-group-peer | supported | MATCH | 1.271% | 1.300% | visual-test pixel diff (bbox equal) |
| tw-peer-checked | supported | MATCH | 0.350% | 0.500% | fixed 2026-10-30 |
| inline-canvas-container | supported | MATCH | 0.283% | 0.500% | inline custom-paint container clip + overlay layout; tests/canvas_events_headless_showcase.rs |
| react-controlled-form-inputs | supported | MATCH | 0.152% | 0.500% | controlled `<textarea>` + `<input type="number">`; tests/react_hooks_and_forms_markup.rs, tests/canvas_events_headless_showcase.rs |
| react-native-form-chrome | gap | KNOWN-GAP | 2.140% | 0.500% | Wave 3: 2.587%; Wave C: 2.140% after Tailwind `border: 0 solid` range fix; remains in `gaps/` due to `<input type="color">` inner swatch wrapper padding & `<select>` native metrics |
| portal-popover-modal | supported | ADVISORY | 0.910% | 0.500% | Portal / Popover / Modal stacking (`z-index` + backdrop layer); layout equal, glyph + rounded-edge AA |
| virtual-list-slice | supported | ADVISORY | 1.153% | 0.500% | VirtualList viewport slice layout with visible rows, spacers, `aria-setsize`/`aria-posinset`; layout equal, glyph AA across 7 rows |
| react-effect-custom-hook | supported | MATCH | 0.400% | 0.500% | `useEffect` deps/cleanup + custom hook (`useSyncedCounter`) + `useMemo`/`useCallback` |
| tw-container-query | supported | ADVISORY | 0.583% | 0.500% | `@container` query responsive boxes (`container-type: inline-size`); layout equal, glyph AA |
| tw-backdrop-animation | supported | ADVISORY | 1.021% | 0.500% | `backdrop-filter: blur(...)` & stepped `@keyframes` midpoint at `t=600ms` (`.timeline`); layout equal, glyph + blur/circle-edge AA |
| react-object-list-map | supported | MATCH | 0.273% | 0.500% | keyed object-array `.map()` with scalar fields; tests/canvas_events_headless_showcase.rs |
| react-use-context | supported | MATCH | 0.352% | 0.500% | `createContext` / `Provider` / `useContext` propagation; tests/canvas_events_headless_showcase.rs |
| react-use-reducer-payload | supported | ADVISORY | 0.591% | 0.500% | layout equal; glyph AA diff on Windows across 4 buttons + 2 labels; tests/canvas_events_headless_showcase.rs |
| script-arabic | supported | MATCH | 0.378% | 0.800% | visual-test pixel diff (Noto Sans Arabic) |
| script-devanagari | supported | MATCH | 0.613% | 0.800% | visual-test pixel diff (Noto Sans Devanagari) |
| script-hebrew | supported | MATCH | 0.572% | 0.800% | visual-test pixel diff (Noto Sans Hebrew) |
| script-thai | supported | MATCH | 0.376% | 0.800% | visual-test pixel diff (Noto Sans Thai) |

### Official React / Tailwind docs examples not covered
Inventory 2026-12-08 (react.dev Learn/Reference, tailwindcss.com docs). Order = 영향 큰 순, status as of this run:
- React react.dev "Extracting State Logic into a Reducer" / useReducer reference counter: 처리됨 (string, `{type}`, and typed scalar payload actions; arbitrary dynamic payload expressions and free-variable reducers remain rejected).
- React "Updating Arrays in State" (add with spread, remove with filter): 처리됨 for string literals; map-replace / insert-at-index / arbitrary object mutations 미구현.
- React "Rendering Lists" with object items (`items.map(item => <div key={item.id}>{item.label}</div>)`): 처리됨 for typed scalar record arrays (`[[adr:meari/20261207233504]]`, `react-object-list-map` 0.273% MATCH); arbitrary nested/computed transforms remain rejected.
- React "Synchronizing with Effects" (deps, cleanup): 처리됨 (`EffectScheduler` + `react-effect-custom-hook` 0.400% MATCH; arbitrary async/DOM effects remain rejected).
- React `useRef` / `useContext` ("Passing Data Deeply with Context"): static `createContext`/`Provider`/`useContext` propagation (`react-use-context` 0.352% MATCH) and declarative `useRef` handle bindings implemented (`[[adr:meari/20261207233504]]`); dynamic runtime subscriptions and arbitrary mutable ref escapes 미구현.
- React custom hooks, `useMemo`/`useCallback`, `forwardRef`, `Portal`/overlays, `ErrorBoundary`: 처리됨 for bounded Wave B/C contracts (`[[adr:meari/20261208062027]]`, `[[adr:meari/20261208062033]]`, `react-effect-custom-hook` 0.400% MATCH, `portal-popover-modal` 0.910% ADVISORY glyph/edge AA); Suspense/lazy/arbitrary async promises 미구현.
- Tailwind `group-*`/`peer-*`: 처리됨 (`peer-checked` 포함, 2026-10-30).
- Tailwind transitions/animations, indeterminate progress, 15px classic scrollbars: transitions/animations 처리됨 via deterministic `TimelineClock` (`tw-backdrop-animation` 1.021% ADVISORY glyph/edge AA at `t=600ms`); indeterminate `<progress>` and 15px classic scrollbars remain by-policy excluded.
- Tailwind `backdrop-blur`/filters, container queries (`@container`): 처리됨 in Wave B/C (`[[adr:meari/20261208062035]]`, `tw-container-query` 0.583% ADVISORY / `tw-backdrop-animation` 1.021% ADVISORY); `print`/`motion-reduce` media 미확인 (no fixture yet).
- The web reference is meari's own static render projected in headless Chrome, not live React DOM; useEffect/state behaviour equals React's committed state by construction, not by running React.

## Why

meari의 목표는 같은 TSX가 Native와 Web에서 같아 보이는 것이므로, 지원 경계를 증거(픽스처)와 함께 한 곳에 둔다.

## Verification

`cargo xtask visual-test` 결과 index.html. 자동 픽셀 비교일 뿐 사람 눈 검증이 아니다.
