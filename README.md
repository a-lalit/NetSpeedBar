<div align="center">
  <img src="assets/icon.png" alt="NetSpeedBar Icon" width="96" height="96" />
  <h1>NetSpeedBar v2.3</h1>
  <p>
    <strong>A featherweight, native Windows 11 (ARM64 &amp; x86_64) taskbar network &amp; resource monitor with 14 visual theme styles.</strong><br />
    Pure Rust &bull; Win32 + GDI / Direct2D &bull; Zero background runtime &bull; 0 heap allocations/tick
  </p>

  <p>
    <img src="https://img.shields.io/badge/Windows%2011-ARM64%20%26%20x64-0078D4?style=flat-square&logo=windows11&logoColor=white" alt="Windows 11 ARM64 and x64" />
    <img src="https://img.shields.io/badge/Rust-Pure%20Win32-DEA584?style=flat-square&logo=rust&logoColor=black" alt="Pure Rust" />
    <img src="https://img.shields.io/badge/Themes-14%20Styles%20%2B%20Classic-8B5CF6?style=flat-square" alt="14 Themes plus Classic" />
    <img src="https://img.shields.io/badge/Tick%20Allocs-0-2EA043?style=flat-square" alt="Zero Tick Allocations" />
    <img src="https://img.shields.io/badge/License-MIT-blue?style=flat-square" alt="MIT License" />
  </p>
</div>

---

## What's New in v2.3.0

- **Pro Tier & Offline Licensing** — NetSpeedBar is now freemium. The free tier keeps the speedometer, all 7 taskbar positions, and the Neon/Spark/Wave/Tile/Classic styles. **Pro** ($10 one-time) unlocks all 14 visualization styles, Resource Monitor & Compact Card modes, multi-monitor taskbars, and the features below. Licensing is a fully offline `license.key` file — an ECDSA P-256 signature verified via Windows CNG (no new crates, no phone-home, no account).
- **Data Quota Counter (Pro)** — Tracks per-adapter bytes for today / this ISO week / this month, persisted to `%APPDATA%\NetSpeedBar\usage.dat`, shown in the flyout's new **Data Usage** section.
- **Latency Probe (Pro)** — Periodic TCP connect-time measurement to a configurable `host:port` (default `1.1.1.1:443`) on a non-blocking socket with a hard timeout — the UI thread never stalls. The flyout shows current ping plus a 60-sample history sparkline.
- **Threshold Alerts (Pro)** — Configurable speed and link-down thresholds fire Windows toast balloons via a dedicated tray icon, with cooldowns so they can't spam.
- **Link Status Dot (Pro)** — A small up/down indicator painted in the strip's padding gutter on every style, gated by `show_link_status`.
- **Multi-Monitor Taskbars (Pro)** — `monitor_index` in `config.toml` or the **Monitor** submenu places the widget on secondary `Shell_SecondaryTrayWnd` bars.

## What's New in v2.2.0

- **Taskbar Position Selector** — Pin the widget anywhere on the taskbar via the right-click **Taskbar Position** menu or `position` in `config.toml`: `near_tray` (default), `left` (next to Start), `center`, `right`, `bottom`/`top` (vertical taskbars), or `floating` (desktop overlay). Smart detection handles centered vs left-aligned taskbar icons, all four taskbar edges, vertical sidebars, the Show Desktop sliver, and multi-monitor `Shell_SecondaryTrayWnd` bars. Pure-Rust geometry in `layout.rs`, event-driven (no polling).
- **4 New Flagship Styles + Retirement of Weak Ones** — `aurora`, `waveform`, `hud`, and `bento` are gone. New: **Neon** (new default — dark glass pill, cyan/violet glow arcs), **Spark** (minimalist dual-sparkline capsule with status dot), **Wave** (fluid sine-ribbon flow), and **Tile** (dual Upload/Download pills with fill levels). 14 curated styles + Classic remain.
- **New Compact Card Display Mode** — `display_mode = "compact_card"` renders a unified rounded card: live ↓/↑ speeds plus a mini utilization ring.
- **Polished Visuals** — Cleaner padding, contrast, and anti-aliasing across all DPIs (96–192) and taskbar heights (32–56 DIP), dark and light themes.

## What's New in v2.1.0

- **4 New Themes** — `aurora`, `waveform`, `hud`, and `spectrum` join the existing 10 concepts + Classic (15 total), all rendered with the same zero-allocation primitives.
- **Session Statistics & Per-Adapter Breakdown** — The flyout footer now shows session elapsed time, total ↓/↑ bytes, average and peak speeds, plus the top active adapters; "Reset session stats" is in the right-click menu.
- **New Config & Menu Controls** — `refresh_ms` (250–10,000), `animate`, `accent` (`#RRGGBB`), `opacity` (20–100), and `show_cpu`/`show_ram`/`show_disk` toggles; Refresh Interval submenu and checkable "Animate history" in the menu.
- **Renderer Performance** — Dirty-frame tracking skips unchanged strip/flyout renders, cached chrome, integer pixel blending, O(1) history normalization, and lazy per-style series fills. Strip render cost held at ~`0.33 ms` average across all 15 styles.

## What's New in v2.0.0

- **Full-Fledged Resource Monitor (Taskbar Strip + Click-to-Open Flyout)** — Monitors live **CPU** (total + user/system split via `GetSystemTimes`), **RAM** (`GlobalMemoryStatusEx`), **Network** (`↑`/`↓` throughput + session totals via `GetIfTable2`/`GetIfEntry2`), and **Disk** (I/O activity % + read/write throughput via `IOCTL_DISK_PERFORMANCE` + `C:` volume usage via `GetDiskFreeSpaceExW`). Left-click the taskbar strip to toggle a live-updating `348×460 DIP` layered flyout popover anchored above the widget, including session totals/averages/peaks and a per-adapter breakdown.
- **All 14 Curated Theme Styles (+ Classic v1)** — Switch instantly from the right-click **Theme Style** menu or `config.toml`:
  1. **Neon** — Dark glass pill with glowing cyan/violet network arcs *(new default)*.
  2. **Spark** — Minimalist dual-sparkline capsule with traffic-light status dot.
  3. **Wave** — Fluid sine-ribbon flow driven by download/upload rates.
  4. **Tile** — Dual rounded Upload/Download pills with live fill levels.
  5. **Pulse** — Rolling sparklines (CPU traffic-light, Memory green, Network fixed blue `#60A5FA`) + expanded trend card flyout.
  6. **Rings** — Clockwise donut rings (concentric Down/Up for Network) + 2×2 system ring grid flyout.
  7. **Gauge** — 180° instrument-cluster gauges with white needles + performance dashboard flyout.
  8. **Terminal** — Monospace CRT-green/amber/red readout + `$ netspeedbar --details` block-bar flyout.
  9. **Liquid Glass** — Wavy liquid-filled rounded tanks + frosted dual-wave network flyout.
  10. **Heat Map** — 4×4 cold-blue-to-hot-red thermal grid + 8×2 thermal tiles & 48-second history strips flyout.
  11. **Stacked Area** — Task-Manager-style User/System/Disk I/O stacked area charts with alert outlines.
  12. **LED Meter** — Retro stereo segmented LED columns climbing green → amber → red with peak-hold markers.
  13. **Orbit** — Ultra-compact single concentric 270° open-ring glyph (outer CPU, middle RAM, inner Network) + overview flyout.
  14. **Spectrum** — Five frequency-band utilization bars (CPU/RAM/Disk/Down/Up).
  15. **Classic (v1)** — Original minimalist two-line / one-line network speed readout for full v1 backwards compatibility.
- **4 Display Modes** — `Resource Monitor` (CPU + RAM + Net/Disk strip), `Net Speed Only` (classic `↑`/`↓`), `Compact Pill` (single compact badge), and `Compact Card` (unified card with speeds + utilization ring).
- **Native ARM64 & x86_64 Support** — Builds natively for both `aarch64-pc-windows-msvc` (Snapdragon X / Copilot+ PCs) and `x86_64-pc-windows-msvc` (Intel / AMD64), with dual-architecture GitHub Actions CI.

---

## Compute & Battery Efficiency

NetSpeedBar v2 keeps the same strict low-overhead engineering discipline as v1:

- **100% Pure Rust + Official `windows` Crate Only** — No WebView, no Electron/Tauri, no GUI framework, no async runtime, no worker threads, and zero extra third-party crates.
- **0 Heap Allocations per Steady-State Tick** — All formatting (`StackStr<N>`), 48-second rolling history (`RingHistory<48>`), anti-aliased 2D rendering, and text draw commands (`TextCmdList`) operate strictly on stack/pre-allocated buffers. Verified by counting-allocator tests (`tests/zero_alloc.rs` and `src/main.rs`).
- **Measured Pure-Rust Render Cost** — `~0.33 ms/tick` average across all 15 taskbar styles (`< 0.05%` of 1 CPU core at 1 Hz); flyout renders only while open and skips unchanged frames (`0 ms` when closed).
- **EcoQoS & Event-Driven Pause** — Runs on efficiency cores (`PROCESS_POWER_THROTTLING_EXECUTION_SPEED`), uses `SetCoalescableTimer` (`100 ms` tolerance), scopes `EVENT_OBJECT_LOCATIONCHANGE` strictly to `Shell_TrayWnd`'s thread, and stops its timer completely when fullscreen, locked, display-off, or suspended.

---

## Configuration

Settings are saved atomically to `%APPDATA%\NetSpeedBar\config.toml` (fully backwards-compatible with v1 configs):

```toml
# NetSpeedBar configuration
units = "bytes"             # "bytes" or "bits"
layout = "two_line"         # "two_line" or "single_line"
position = "near_tray"      # "near_tray", "left", "center", "right",
                            # "bottom", "top", or "floating"
adapter = "auto"            # "auto", "luid:0x...", "name:Wi-Fi", or "index:<number>"
offset_dip = 8              # 0..=200
smoothing = 0.00            # 0.00..=0.90
style = "neon"              # "neon", "spark", "wave", "tile", "pulse", "rings",
                            # "gauge", "terminal", "liquid_glass", "heat_map",
                            # "stacked_area", "led_meter", "orbit", "spectrum", "classic"
display_mode = "resource"   # "resource", "net_only", "compact", or "compact_card"
refresh_ms = 1000            # 250..=10000 (1000 default, 2000/5000 for low power)
animate = true               # animated strip history (data-change driven)
accent = "#RRGGBB"           # optional accent override, e.g. "#22D3EE"
opacity = 100                # 20..=100 surface opacity percent
show_cpu = true              # metric visibility toggles
show_ram = true
show_disk = true
monitor_index = 0            # Pro: 0 = primary taskbar, 1.. = secondary monitors
quota_enabled = false        # Pro: per-adapter today/week/month byte counters
quota_warn_gb = 0.0          # Pro: warn threshold (0 = off)
show_link_status = false     # Pro: link up/down dot on the strip
alert_enabled = false        # Pro: tray-balloon threshold alerts
alert_down_mbps = 0.0        # Pro: down-speed alert threshold (0 = off)
alert_up_mbps = 0.0          # Pro: up-speed alert threshold (0 = off)
alert_link_down_secs = 0     # Pro: seconds link-down before alerting (0 = off)
latency_enabled = false      # Pro: TCP connect-time ping probe
latency_target = "1.1.1.1:443"  # Pro: host:port to probe
latency_interval_ms = 5000   # Pro: 1000..=60000
```

---

## Diagnostic CLI Flags

```powershell
# List all network interfaces and the Auto-mode inclusion verdict
.\netspeedbar.exe --list-adapters

# Stream live speeds in the console without UI
.\netspeedbar.exe --cli [--bits] [--adapter <idx>] [--count <n>]

# Log startup paint time, CPU%, working set, private bytes, handles, and GDI/USER objects
.\netspeedbar.exe --stats [--stats-interval <sec>] [--stats-count <n>]

# Render an off-screen taskbar preview BMP for any style, mode, DPI, or theme
.\netspeedbar.exe --render-test preview.bmp --style pulse --mode resource --theme dark --dpi 96 --taskbar-dip 48

# Render an off-screen flyout popover preview BMP for any style
.\netspeedbar.exe --flyout-test flyout.bmp --style bento --theme dark --dpi 96
```

---

## Architecture

```text
src/
├── lib.rs         Pure-Rust library exports (#![forbid(unsafe_code)] modules)
├── main.rs        Entry point, single-instance mutex, panic hook, CLI flags, zero-alloc test
├── window.rs      Win32 message loop, layered HWND, MeterCore, flyout toggle, --stats
├── flyout.rs      Click-to-open Win32 layered popup window (NetSpeedBarFlyout)
├── draw.rs        Pure-Rust premultiplied BGRA anti-aliased 2D renderer for all 14 styles + Classic
├── theme.rs       14 Figma style palettes + Classic, alert thresholds, thermal heat-map ramp
├── resources.rs   Pure-Rust CPU (user/sys split), RAM, Disk trackers & zero-alloc stack formatters
├── history.rs     Zero-allocation 48-second RingHistory<48> & ResourceHistory
├── sys_sampler.rs Read-only Win32 CPU/RAM/Disk sampler (ARM64 & x86_64)
├── render.rs      GdiRenderer (default), D2dRenderer, GdiTextOverlay, Win11 theme reader
├── taskbar.rs     Event-driven taskbar placement, thread-scoped WinEvent hooks, fullscreen/auto-hide
├── layout.rs      Pure-Rust DPI/taskbar-height scaling & flyout anchor placement math
├── sampler.rs     Read-only IP Helper (GetIfTable2/GetIfEntry2) + NotifyIpInterfaceChange wakeup
├── rate.rs        Pure-Rust delta/elapsed rate math, reset/wrap protection, Auto filter
├── format.rs      Zero-allocation StackStr<N> speed & total formatters
├── power.rs       EcoQoS, SetCoalescableTimer, session lock / display-off / suspend pause rules
├── menu.rs        Right-click context menu (Style/Mode/Units/Layout/Adapter/Monitor/Pro) & hover tooltip
├── config.rs      Zero-dependency TOML config parser & atomic writer
├── quota.rs       Pro: per-adapter usage ledger (today/week/month) with atomic .dat persistence
├── license.rs     Pro: offline ECDSA P-256 license verify via Windows CNG (license.key)
├── probe.rs       Pro: non-blocking TCP-connect latency probe + 60-sample history ring
├── alerts.rs      Pro: pure threshold/link-down alert state machine (cooldowns)
├── notifyicon.rs  Pro: minimal tray icon used only to deliver alert balloons
├── autostart.rs   HKCU\Software\Microsoft\Windows\CurrentVersion\Run toggle
└── error.rs       Lightweight Result / AppError enum (no unwrap/expect in production)
```

---

## Building from Source (ARM64 & x86_64)

Requires Rust stable (`1.85+` / Edition 2024), Visual Studio 2022 Build Tools (MSVC for ARM64 and/or x64), and Windows 11 SDK:

```powershell
# ARM64 (Snapdragon X / Copilot+ PC)
cargo fmt --check
cargo clippy --target aarch64-pc-windows-msvc --all-targets -- -D warnings
cargo test --target aarch64-pc-windows-msvc
cargo build --release --target aarch64-pc-windows-msvc

# x86_64 (Intel / AMD64)
cargo clippy --target x86_64-pc-windows-msvc --all-targets -- -D warnings
cargo test --target x86_64-pc-windows-msvc
cargo build --release --target x86_64-pc-windows-msvc
```

---

## License

MIT &mdash; see [LICENSE](LICENSE).
