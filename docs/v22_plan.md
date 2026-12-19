# NetSpeedBar v2.2.0 — Architectural & Feature Plan

This document details the technical architecture, pure-logic data models, zero-allocation rendering strategies, and phased execution plan for **NetSpeedBar v2.2.0**.

---

## 1. Executive Summary & Problem Statement

In v2.1.0, 4 experimental styles (`aurora`, `waveform`, `hud`, `spectrum`) were added, but several felt cluttered, noisy, or poorly suited for the narrow height of the Windows 11 taskbar. Additionally, the widget was hardcoded to anchor strictly to the left of `TrayNotifyWnd`, preventing users from placing it near the Start button on the left side of a centered-icons taskbar.

### v2.2.0 Objectives
1. **Comprehensive Taskbar Anchor Engine (`TaskbarAnchor`)**: Support 7 distinct anchor positions (`Near Tray`, `Taskbar Left`, `Taskbar Center`, `Taskbar Right`, `Taskbar Bottom`, `Taskbar Top`, `Floating Desktop`) with 100% pure-Rust geometry math in `layout.rs`, auto-detection for Windows 11 centered/left taskbar icons, and dynamic multi-monitor taskbar discovery.
2. **Curated, High-Polish Style Portfolio (14 Total + Classic)**:
   - **Retire & Replace Weak Styles**: Remove `aurora`, `waveform`, `hud`, and `bento` in favor of clean, modern, high-legibility designs.
   - **Polish Existing Keepers**: Refine `pulse`, `rings`, `gauge`, `terminal`, `liquid_glass`, `heat_map`, `stacked_area`, `led_meter`, `orbit`, and `spectrum` with cleaner padding, balanced color palettes, and legible strip glyphs at all DPI and taskbar heights (32 DIP small bar to 56+ DIP large bar).
   - **New Flagship Styles**:
     - **`Neon`**: Dual-layer arcs with subtle outer glow ring and dual down/up network speed bars.
     - **`Spark`**: Dual-row sparkline micro-card with high-contrast numeric readout and traffic-light threshold status dot.
     - **`Wave`**: Smooth dual-sine oscilloscope wave with clean grid baseline and dual arrows.
     - **`Tile`**: Sleek dual-pill tile (Upload pill + Download pill) with rounded pill fills and precise monospace-aligned text.
3. **Newer Ways to Display Stats**:
   - **Layout Modes**: Keep `two_line` and `single_line`, and add a new **`Card` (Compact Pill)** display mode that groups speed, active adapter icon badge, and mini-gauge into a unified floating badge.
   - **Interactive Flyout Enhancements**: Modernized flyout popover featuring interactive adapter selection chips, prominent peak/avg rate cards, and a live network throughput area graph.
4. **Zero Performance Regression**:
   - **0 Heap Allocations Per Tick**: All new geometry math, anchor detection, and rendering continue to operate on stack buffers (`StackStr<N>`, `RingHistory<48>`, `TextCmdList`).
   - **< 0.4 ms Strip Render Cost**: Maintain GDI & Direct2D backend efficiency without per-frame heap allocations.
   - **Event-Driven Placement**: Zero polling; reacts instantly to `EVENT_OBJECT_LOCATIONCHANGE`, `WM_DISPLAYCHANGE`, `WM_DPICHANGED`, `WM_SETTINGCHANGE`, and `TaskbarCreated`.

---

## 2. Deep Technical Architecture

### 2.1 Taskbar Anchor Engine (`src/layout.rs` & `src/taskbar.rs`)

#### 2.1.1 Pure Anchor Geometry (`src/layout.rs`)
We introduce a pure, unit-testable `TaskbarAnchor` enum and `compute_taskbar_placement_v2`:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TaskbarAnchor {
    /// Immediately to the left of TrayNotifyWnd (or right of task list on left-anchored bars).
    #[default]
    NearTray,
    /// Far left edge of the taskbar (adjacent to Start / Search / Widgets on left-aligned or centered bars).
    TaskbarLeft,
    /// Exact geometric center of the taskbar free area.
    TaskbarCenter,
    /// Far right edge of the taskbar (adjacent to the Show Desktop sliver / right edge).
    TaskbarRight,
    /// Bottom edge of a vertical taskbar (Windows 11 left/right sidebar position).
    TaskbarBottom,
    /// Top edge of a vertical taskbar.
    TaskbarTop,
    /// Floating at a custom percentage coordinate on the primary monitor desktop.
    FloatingDesktop,
}
```

**Placement Rules in `compute_taskbar_placement_v2`**:
- **Horizontal Taskbar (`taskbar.width() >= taskbar.height()`)**:
  - `NearTray`: Anchored immediately left of `tray.left - offset_px` (or right of task view icons if tray is missing). If centered taskbar icons are active and `NearTray` is chosen, anchors to the left boundary of the centered task icon cluster.
  - `TaskbarLeft`: Anchored at `taskbar.left + offset_px` (placed next to the Windows Start button cluster).
  - `TaskbarCenter`: Anchored at `(taskbar.left + taskbar.right) / 2 - widget_width / 2`.
  - `TaskbarRight`: Anchored at `taskbar.right - offset_px - widget_width` (before the far right notification corner).
- **Vertical Taskbar (`taskbar.width() < taskbar.height()`)**:
  - `NearTray`: Anchored immediately above `tray.top - offset_px`.
  - `TaskbarBottom`: Anchored at `taskbar.bottom - offset_px - widget_height`.
  - `TaskbarTop`: Anchored at `taskbar.top + offset_px`.
  - `TaskbarCenter`: Vertically centered along `taskbar`.
- **Clamping & Collision Avoidance**:
  - The computed rectangle is strictly clamped within `[taskbar.left + 2, taskbar.right - widget_width - 2]` horizontally and `[taskbar.top + 2, taskbar.bottom - widget_height - 2]` vertically.
  - If the widget would overlap `TrayNotifyWnd`, placement shifts outward cleanly.

#### 2.1.2 Windows 11 Taskbar Region & Alignment Discovery (`src/taskbar.rs`)
To ensure `TaskbarLeft`, `NearTray` on centered bars, and vertical bars are pixel-perfect:
1. **Shell Window Hierarchy Discovery**:
   - Primary taskbar: `FindWindowW("Shell_TrayWnd")`.
   - Secondary taskbars: Enumerate top-level windows with class `"Shell_SecondaryTrayWnd"` via `EnumWindows` to support multi-monitor taskbars.
2. **Taskbar Alignment Detection**:
   - On Windows 11 22H2+, taskbar alignment (Left vs Center) is governed by `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced` -> `TaskbarAl`.
   - `TaskbarAl = 0` -> Left-aligned icons.
   - `TaskbarAl = 1` -> Center-aligned icons.
   - Additionally, we query `FindWindowExW` for `"TaskListThumbnailWnd"` or `"MSTaskListWClass"` inside `Shell_TrayWnd` to dynamically locate the exact bounding box of running taskbar app icons.
3. **Notification Area & Clock Bounds**:
   - `TrayNotifyWnd` provides the bounds of the system notification area (clock, calendar, system icons).
   - In Windows 11, `TrayNotifyWnd` encompasses the entire right-side cluster including Quick Settings and Notification Bell.

---

### 2.2 Context Menu & Configuration Upgrades (`src/menu.rs` & `src/config.rs`)

#### 2.2.1 New Context Menu Structure (`src/menu.rs`)
The right-click popup menu will be reorganized for clarity and quick access:
1. **Open Resource Monitor** (Toggle Flyout)
2. **Display Mode** *(Submenu: Resource Monitor, Net Speed Only, Compact Card/Pill)*
3. **Taskbar Position** *(Submenu: Near Tray [Default], Taskbar Left, Taskbar Center, Taskbar Right, Taskbar Bottom, Taskbar Top, Floating Desktop)*
4. **Theme Style** *(Submenu: 14 Curated Styles + Classic)*
5. **Units** *(Submenu: Bytes/s, Bits/s)*
6. **Layout** *(Submenu: Two Lines, Single Line)*
7. **Separator**
8. **Adapter** *(Submenu: Auto + all physical interfaces)*
9. **Metrics Visibility** *(Submenu: Show CPU, Show RAM, Show Disk)*
10. **Separator**
11. **Start with Windows** *(Checkable)*
12. **Animate History** *(Checkable)*
13. **Reset Session Stats**
14. **Reload Config**
15. **Exit**

#### 2.2.2 TOML Configuration Schema (`src/config.rs`)
```toml
# NetSpeedBar v2.2 Configuration
units = "bytes"             # "bytes" or "bits"
layout = "two_line"         # "two_line" or "single_line"
position = "near_tray"      # "near_tray", "left", "center", "right", "bottom", "top", "floating"
display_mode = "resource"   # "resource", "net_only", "compact"
style = "neon"              # Curated style key
adapter = "auto"
offset_dip = 8
smoothing = 0.00
refresh_ms = 1000
animate = true
accent = "#RRGGBB"
opacity = 100
show_cpu = true
show_ram = true
show_disk = true
```

---

### 2.3 Curated Style Portfolio & Visual Specifications (`src/theme.rs` & `src/draw.rs`)

We will elevate NetSpeedBar from a cluttered experimental prototype into a **premium, modern Windows 11 native utility**.

#### 2.3.1 Final Style Roster (15 Total + Classic = 16 Styles)

| # | Key | Display Name | Aesthetic & Visual Identity | Taskbar Strip Focus | Flyout Focus |
|---|-----|--------------|------------------------------|---------------------|--------------|
| 01 | `neon` | **Neon** *(New Default)* | Cyberpunk / Modern HUD. Deep charcoal glass pill, glowing cyan/violet accents, smooth outer ring glow on network. | Dual mini-bars for Up/Down + crisp CPU/RAM % badges. | Live oscilloscope bandwidth graph + session peak telemetry cards. |
| 02 | `spark` | **Spark** *(New)* | Minimalist Apple / Fluent Design. Sleek semi-transparent rounded capsule with dual-sparkline micro-strip and color-coded status dot. | 48-sample dual sparkline strip (Down=cyan, Up=violet) + live speed text. | Detailed CPU, Memory, Network, and Disk trend graphs. |
| 03 | `wave` | **Wave** *(New)* | Fluid dynamic sine wave badge. Animated dual-sine wave crest moving smoothly with download/upload flow. | Flowing cyan/violet wave ribbon across the bottom of the badge + speed text. | Interactive wave frequency analyzer and history buffer. |
| 04 | `tile` | **Tile** *(New)* | Modern Windows 11 Mica / Fluent segmented tile. Two compact rounded sub-pills: Left (Upload), Right (Download). | Two distinct rounded pills with arrow glyphs, speeds, and subtle fill levels. | Per-adapter tile breakdown with live throughput bars. |
| 05 | `pulse` | **Pulse** | Clean taskbar sparkline trio (CPU, RAM, Net). Kept from v2.0 with improved anti-aliased padding. | 3 mini sparklines + formatted speeds. | Hero CPU trend card + resource rows. |
| 06 | `rings` | **Rings** | Circular progress gauges. Concentric network rings (inner Up, outer Down). | 3 compact ring gauges (CPU, RAM, Net). | 2×2 circular system monitor grid. |
| 07 | `gauge` | **Gauge** | Instrument cluster 180° semicircular dials with white needles. | 3 semicircular dial needles. | Performance dashboard with horizontal utilization bars. |
| 08 | `terminal` | **Terminal** | High-contrast developer console. Monospace font, phosphor green/amber accents, block bars. | Clean `CPU x% MEM x% NET x` monospace readout. | `$ netspeedbar --details` full console telemetry panel. |
| 09 | `liquid_glass` | **Liquid Glass** | Apple Vision Pro / Win11 Mica glassmorphism. Frosted translucent card with gentle wave fill. | 3 liquid tanks (CPU, RAM, NET). | Dual-wave frosted glass network monitor. |
| 10 | `heat_map` | **Heat Map** | Thermal utilization matrix. Cold-blue to hot-red cells representing recent load density. | 4×4 thermal grid + 7-bin time strip. | 8×2 thermal matrix & 48-second history strips. |
| 11 | `stacked_area` | **Stacked Area** | Task Manager style layered utilization area chart (User / System / Disk). | 3 layered area sparkline cards. | Full 48-second multi-stream stacked area chart. |
| 12 | `led_meter` | **LED Meter** | Retro audio VU meter. Vertical segmented LED columns climbing green -> amber -> red. | 4 vertical segmented LED columns. | 4-channel VU meter bank with peak-hold. |
| 13 | `orbit` | **Orbit** | Concentric 270° open-ring telemetry dial. Outer CPU, Middle RAM, Inner Network. | Single compact 270° multi-ring glyph. | Multi-ring telemetry overview. |
| 14 | `spectrum` | **Spectrum** | Audio frequency band analyzer. 5 clean vertical frequency bars. | 5 frequency bands (CPU, RAM, Disk, Down, Up). | Full spectrum analyzer across all system metrics. |
| 15 | `classic` | **Classic (v1)** | Original minimalist transparent taskbar text (`↑ 12.4 MB/s` / `↓ 1.20 MB/s`). | 100% transparent text with zero background chrome. | Clean Windows native tooltip / flyout. |

#### 2.3.2 New Display Mode: `Compact Card / Pill`
In addition to `ResourceMonitor`, `NetSpeedOnly`, and `CompactPill`, we introduce **`Compact Card`**:
- Renders a unified floating rounded card on the taskbar containing:
  - Left: Live ↓ and ↑ speeds.
  - Right: Mini circular ring or bar showing active network utilization percentage.
  - Optional subtle glass highlight matching the Windows 11 taskbar theme.

---

### 2.4 Zero-Allocation & Performance Invariants

1. **Stack-Only Buffers**:
   - `StackStr<48>` for all speed strings and labels.
   - `TextCmdList` with fixed capacity `MAX_TEXT_CMDS = 64` for flyout text commands.
   - `Canvas` operating directly on pre-allocated `DibSurface` pixel slices (`&mut [u32]`).
2. **O(1) History Access**:
   - `RingHistory<48>` tracks `max_value` incrementally to avoid rescanning 48 elements on every tick.
3. **Dirty-Frame Tracking**:
   - `StripFrameKey` and `FlyoutFrameKey` perform bitwise / struct comparison before calling `UpdateLayeredWindow`. If speeds and CPU percentages have not changed, GDI rasterization and window updates are completely skipped (`0 ms` cost).
4. **Coalesced WinEvents & Timers**:
   - Taskbar move/resize events use `SetWinEventHook` scoped to `Shell_TrayWnd`'s thread PID/TID.
   - Foreground changes and flyout openings are coalesced into `WM_APP_TASKBAR_EVENT` to prevent message queue flooding.
   - Timer uses `SetCoalescableTimer` with `100 ms` tolerance.

---

## 3. Phased Execution Plan

### Phase 1: Pure Logic & Data Model Upgrades
- **`src/layout.rs`**:
  - Implement `TaskbarAnchor` enum and `PlacementInputV2`.
  - Write comprehensive unit tests in `layout.rs` covering:
    - All 7 anchor modes on horizontal taskbars (bottom, top, left-aligned, centered icons, right-aligned).
    - All 5 anchor modes on vertical taskbars (left, right sidebars).
    - Boundary clamping when widget width exceeds available free space.
    - Multi-monitor coordinate offset correctness.
- **`src/config.rs`**:
  - Add `position: TaskbarAnchor` field with backward-compatible parsing (`position = "near_tray"`, `"left"`, `"center"`, `"right"`, etc.).
  - Add unit tests verifying round-trip serialization and fallback on unknown/legacy configs.
- **`src/menu.rs`**:
  - Add `MenuAction::SetAnchor(TaskbarAnchor)`.
  - Add "Taskbar Position" submenu with all anchor choices and checkmark state.

### Phase 2: Windows Shell Integration & Taskbar Discovery (`src/taskbar.rs`)
- Implement `ShellTaskbarInfo` discovery in `taskbar.rs`:
  - Detect primary `Shell_TrayWnd` and secondary `Shell_SecondaryTrayWnd` windows.
  - Read `TaskbarAl` registry setting (`HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced`) to detect centered vs left-aligned taskbar icons.
  - Locate `TrayNotifyWnd` and taskbar icon cluster bounds (`TaskListThumbnailWnd` / `MSTaskListWClass`).
  - Support taskbars docked on all 4 edges: Bottom, Top, Left, Right.
- Update `LayeredTaskbarPlacer` to use `compute_taskbar_placement_v2` based on user-selected `cfg.position`.
- Ensure `TaskbarCreated` broadcast recovery and `EVENT_OBJECT_LOCATIONCHANGE` reactivity remain intact.

### Phase 3: Curated Style Engine & Canvas Primitives (`src/theme.rs` & `src/draw.rs`)
- **`src/theme.rs`**:
  - Update `StyleTheme` enum to the 16-style roster (14 curated + Classic).
  - Add rich `ThemePalette` definitions for `Neon`, `Spark`, `Wave`, and `Tile`.
  - Ensure all colors have proper contrast on both light and dark Windows 11 taskbars.
- **`src/draw.rs`**:
  - Add new canvas primitives as needed:
    - `draw_glow_arc` / radial gradient glow for `Neon`.
    - `draw_sine_wave_fill` for `Wave`.
    - `draw_dual_sparkline_micro` for `Spark`.
    - `draw_segmented_pill_meter` for `Tile`.
  - Refine `render_taskbar_strip` and `render_resource_flyout` so every style renders cleanly at:
    - 32 DIP (small taskbar)
    - 40 DIP (standard taskbar)
    - 48 DIP (default taskbar)
    - 150% and 200% DPI scaling
    - Dark and Light themes

### Phase 4: Verification, Benchmarks & Release Packaging
- **Unit & Integration Tests**:
  - Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test`.
  - Verify zero-allocation test suite in `tests/zero_alloc.rs` passes for all 16 styles.
- **Off-Screen Visual Verification**:
  - Generate preview BMPs via `--render-test` and `--flyout-test` for all 16 styles across 100%, 150%, 200% DPI, light/dark themes, and 32/48 DIP taskbar heights.
  - Visually inspect all BMPs to verify zero clipping, zero overlapping text, and perfect alignment.
- **Performance Benchmark**:
  - Run `--bench-render --count 200` to confirm strip render cost stays under `0.40 ms` average and flyout renders stay under `6.0 ms`.
- **Release Build & Docs**:
  - Bump version to `2.2.0` in `Cargo.toml`.
  - Build native ARM64 release executable.
  - Update `README.md`, `docs/spikes.md`, and `docs/verification.md` with exact benchmark numbers and verification proof.
