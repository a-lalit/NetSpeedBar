# NetSpeedBar v2.1 Plan — Performance-First Visual & UX Upgrade

Status: **implemented — all phases R1, R2, F1, S1, V1 complete**

## 1. Baseline findings

Current repo is already a substantial pure-Rust v2 implementation, not the original minimal v1.

Confirmed baseline on this machine:

- `rustc -vV`: `rustc 1.100.1`, host `aarch64-pc-windows-msvc`
- `cargo test`: **81 passed, 0 failed**
  - `38` lib tests
  - `42` bin/main tests
  - `1` integration test (`tests/zero_alloc.rs`)
- `cargo clippy --all-targets -- -D warnings`: **pass**
- `cargo test --test zero_alloc -- --nocapture`:
  - taskbar strip: `110` renders across all `11` styles = `142.6362 ms` total, about `1.297 ms/render` in debug test profile
  - flyout: `110` renders = `2.4892842 s` total, about `22.630 ms/render` in debug test profile
  - heap allocations: `0`
- `cargo build --release`: **blocked by environment**, not code: `target\release\netspeedbar.exe` could not be overwritten because access was denied, likely because an instance is running or the file is locked.

Existing strengths to preserve:

- Pure Rust + official `windows` crate only.
- Single UI thread, Win32 message loop, no async runtime, no worker threads.
- GDI renderer is the low-memory default; D2D remains optional.
- Event-driven taskbar placement and power-aware timer pausing.
- Zero-allocation steady-state tick coverage.
- 11 visual styles, 3 display modes, flyout, tooltip, config, autostart, adapter selection.

## 2. Main gaps found

### Compute / rendering

- `window.rs` redraws every tick for every non-`Classic` style (`animated_style`), even when metrics/history do not visibly change.
- `draw.rs` rasterizes the whole strip/flyout surface with per-pixel SDF blending every render.
- `history.rs` normalization is accidentally quadratic in render paths: `net_down_norm()` / `net_up_norm()` call `max_value()` for every sample.
- Flyout re-renders the full `348×380 DIP` surface every second while open.
- Text overlay re-composites all commands every render.
- Some primitives are expensive per pixel: rounded-rect SDF, arc `atan2`, liquid wave `sin`, sparkline area fills.

### Styling / visualization

- Styles are preset-only; users cannot tune accent color, opacity, radius, animation, or visible metrics.
- Visualization is rich but mostly static-per-tick; there is no render caching or damage tracking.
- Network history normalization uses a global peak with a floor, which can flatten normal traffic.
- No per-adapter breakdown is exposed even though Auto mode may aggregate multiple adapters.

### UX / features

- No session peak/average/reset statistics.
- No configurable refresh interval for low-power use.
- No metric visibility controls for CPU/RAM/Disk.
- Tooltip is useful but flyout could expose richer network/session detail.
- Primary taskbar only; secondary-monitor taskbars remain a known non-goal.

### Regression safety

- Tests are good but mostly invariant-based; there is no release render benchmark CLI, no deterministic render-regression matrix for new options, and no property-style fuzz coverage for config/parser edge cases.

## 3. Proposed v2.1 scope

### A. Regression baseline first

Before visual changes:

1. Add a release-mode render benchmark path, likely `netspeedbar.exe --bench-render`, measuring strip/flyout render time across representative style/mode/DPI combinations.
2. Add deterministic render regression tests:
   - same inputs produce identical pixels;
   - no out-of-bounds or invalid alpha;
   - text command bounds still contain measured text;
   - damaged/cached render path, if added, must equal full render output.
3. Add property-style tests without new dependencies:
   - config parser fuzz/corrupt/partial/unknown keys;
   - format boundary and invalid-input tests;
   - rate tracker reset/wrap/sleep/adapter churn;
   - history ring normalization and peak tracking;
   - layout/placement clamping across DPI and taskbar sizes.
4. Record baseline benchmark numbers in `docs/verification.md` before optimization.

### B. Renderer performance work

Keep pure Rust and the existing `windows` crate only.

1. Replace unconditional non-Classic redraw with explicit dirty tracking:
   - render on snapshot/history/text/theme/layout changes;
   - optional `animate` config for motion, default off or data-change-driven only.
2. Add cached static chrome:
   - cache rounded background/borders/tracks/grid/static panels per style+theme+mode+DPI+size;
   - redraw only dynamic regions per tick.
3. Optimize hot primitives:
   - integer/premultiplied fast paths for `blend_pixel`;
   - rectangular fast paths for rounded fills;
   - bounded arc rasterization without per-pixel `atan2` where possible;
   - precomputed or LUT-based liquid wave / LED / sparkline fills where profitable.
4. Make history normalization O(1):
   - track peaks when samples are pushed instead of scanning inside every normalized sample.
5. Reduce flyout cost:
   - skip unchanged flyout frames;
   - consider rendering only while visible and only on data/layout changes.
6. Preserve GDI as default; keep D2D as opt-in comparison backend.

Target: lower steady-state render CPU versus the measured baseline while preserving visual output. Exact percentage gate will be set after the release benchmark baseline is captured.

### C. Styling system expansion

Add styling capability without adding dependencies:

1. Add a small set of new style themes, provisionally:
   - `aurora` — smooth gradient/flow bars;
   - `waveform` — oscilloscope-style up/down traces;
   - `hud` — target/radial telemetry with numeric readout;
   - `spectrum` — frequency-band utilization bars.
   Final names may be adjusted during implementation to avoid overlap with existing themes.
2. Add user styling controls:
   - `accent` optional hex color override;
   - `opacity` percent for styled strip/flyout surfaces;
   - `animate` bool;
   - optional `quality = "fast" | "quality"` if needed to trade effects for CPU.
3. Keep every new style within existing taskbar size constraints and test at 96/144/192 DPI and 32/48 DIP taskbars.
4. Prefer cheap primitives for the strip; reserve expensive effects for the flyout or cached/static layers.

### D. Useful user features

Implement only pure-Rust, low-allocation features:

1. Session statistics:
   - session totals already exist; add elapsed time, average up/down, peak up/down, peak combined;
   - add `Reset session stats` menu action;
   - show compact stats in tooltip and flyout footer where space allows.
2. Per-adapter breakdown:
   - extend rate tracking to retain per-LUID up/down/total/peak;
   - flyout shows top active adapters in Auto mode;
   - keep manual adapter selection working.
3. Config additions, all backward compatible:
   - `refresh_ms` = `1000` default, allow `2000`/`5000` low-power modes;
   - `animate` bool;
   - `opacity` percent;
   - `accent` optional `#RRGGBB`;
   - `show_cpu`, `show_ram`, `show_disk` bools for resource display modes.
4. Menu additions:
   - session reset;
   - refresh interval submenu;
   - metric visibility toggles if they remain compact.
5. Optional stretch only, not committed unless approved separately:
   - secondary-monitor taskbar support;
   - tray-icon fallback when taskbar placement fails.

### E. Verification and release

Every phase must end with:

- `cargo fmt`
- `cargo clippy --all-targets -- -D warnings`
- `cargo test`
- `cargo build --release`
- benchmark comparison against the v2.0/v2.1 baseline
- updated `docs/verification.md` with real pasted output
- `NEEDS HUMAN CHECK` checklist for anything requiring the real taskbar

Release packaging stays unchanged: single `.exe`, README, LICENSE, SHA-256, no installer/admin/runtime.

## 4. Proposed implementation order

1. **Phase R1 — Baseline & regression harness**
   - benchmark CLI/test output;
   - deterministic render invariant tests;
   - property tests for pure modules;
   - record baseline numbers.

2. **Phase R2 — Renderer optimization**
   - dirty tracking / cached chrome;
   - integer blending and primitive fast paths;
   - O(1) history normalization;
   - flyout skip-unchanged;
   - prove pixel-equivalent or visually equivalent output via tests/BMP review.

3. **Phase F1 — Config & session features**
   - session stats + reset;
   - per-adapter breakdown;
   - refresh interval, metric visibility, opacity/accent/animate config;
   - menu and tooltip/flyout updates.

4. **Phase S1 — New styles**
   - add new style variants one at a time;
   - strip + flyout + palette + menu/config/tests for each;
   - keep compute budget by using cached/static layers and cheap primitives.

5. **Phase V1 — Hardening**
   - full regression suite;
   - release benchmark comparison;
   - docs/README/verification updates;
   - optional release zip rebuild.

## 5. Hard constraints carried forward

- Pure Rust only; only FFI is official `windows` crate.
- No new third-party crates without explicit approval.
- Single UI thread; OS callbacks only `PostMessage`.
- Zero heap allocations per steady-state tick remains a hard gate.
- No polling for taskbar placement/z-order.
- Pure logic must not use Windows types and must have tests written first.
- Every `unsafe` block needs a `SAFETY` comment; RAII for handles.
- No `unwrap`/`expect` outside tests; `panic = abort`.
- Do not claim performance or visual correctness without pasted measurements or test output.

## 6. Approval requested

Approve one of:

- **Full v2.1 plan** — phases R1 through V1 including new styles and features.
- **Performance-first subset** — R1 + R2 + minimal config needed for animation/refresh controls, defer new styles/features.
- **Adjusted scope** — tell me which features/styles to keep, cut, or reorder.
