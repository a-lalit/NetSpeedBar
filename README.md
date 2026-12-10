<div align="center">
  <img src="assets/icon.png" alt="NetSpeedBar Icon" width="96" height="96" />
  <h1>NetSpeedBar</h1>
  <p>
    <strong>A featherweight, native ARM64 network speed indicator for the Windows 11 taskbar.</strong><br />
    Pure Rust &bull; Win32 + GDI &bull; Zero background runtime &bull; Snapdragon / ARM64 native
  </p>

  <p>
    <img src="https://img.shields.io/badge/Windows%2011-ARM64%20Native-0078D4?style=flat-square&logo=windows11&logoColor=white" alt="Windows 11 ARM64" />
    <img src="https://img.shields.io/badge/Rust-Pure%20Win32-DEA584?style=flat-square&logo=rust&logoColor=black" alt="Pure Rust" />
    <img src="https://img.shields.io/badge/Binary-272%20KB-2EA043?style=flat-square" alt="Binary Size 272 KB" />
    <img src="https://img.shields.io/badge/Private%20Commit-2.68%20MB-2EA043?style=flat-square" alt="Memory 2.68 MB" />
    <img src="https://img.shields.io/badge/Tick%20Allocs-0-2EA043?style=flat-square" alt="Zero Tick Allocations" />
    <img src="https://img.shields.io/badge/License-MIT-blue?style=flat-square" alt="MIT License" />
  </p>
</div>

---

## Why NetSpeedBar?

Windows 11 removed classic taskbar deskbands, leaving no built-in way to monitor live upload (`↑`) and download (`↓`) speeds directly on the taskbar. **NetSpeedBar** fills that gap as a single tiny native `.exe` designed specifically for battery-conscious Windows 11 ARM64 laptops (like Snapdragon X / Copilot+ PCs) with zero WebViews, zero frameworks, and zero idle wakeups when paused.

## Features

- **Live Taskbar Readout** — Shows real-time upload (`↑`) and download (`↓`) throughput every second using read-only Windows IP Helper counters (`GetIfTable2` / `GetIfEntry2`). Never modifies Wi-Fi or network adapter settings.
- **Smart Auto Adapter Filtering** — Sums active physical hardware adapters (Wi-Fi, Ethernet, WWAN/5G) and excludes loopback, tunnels, Hyper-V/WSL virtual switches, and duplicate VPN counters.
- **Native Windows 11 Styling** — Transparent (`1/255` alpha hit-testable) background, automatic dark/light theme colors (`SystemUsesLightTheme`), and `Segoe UI Variable Text`.
- **Normal & Small Taskbar Scaling** — Automatically scales widget height, font size, and layout proportionally to the taskbar height (`48 DIP` normal and `32–36 DIP` small taskbars) across `100%`–`200%` DPI without clipping.
- **Compute & Battery Efficient**
  - Single UI thread with a Win32 message loop (`no async runtime`, `no background worker threads`).
  - **0 heap allocations per steady-state tick** (verified across 1,000 ticks with a counting global allocator).
  - **Change-only redraw**: skips rendering and `UpdateLayeredWindow` whenever formatted text hasn't changed.
  - **EcoQoS & event-driven pause**: runs on efficiency cores (`PROCESS_POWER_THROTTLING_EXECUTION_SPEED`), uses `SetCoalescableTimer` (`100 ms` tolerance), scopes `EVENT_OBJECT_LOCATIONCHANGE` strictly to `Shell_TrayWnd`'s thread, and kills its timer completely when fullscreen, locked, display-off, or suspended.
- **Right-Click Context Menu & Lazy Tooltip**
  - **Units**: `Bytes/s (KB/s, MB/s)` or `Bits/s (Kbps, Mbps)`
  - **Layout**: `Two lines` or `One line`
  - **Tray Offset**: `0 px`, `8 px (Default)`, `16 px`, `24 px`, `32 px`
  - **Adapter**: `Auto (Physical)` or pin a specific adapter (persisted by stable `LUID`)
  - **Start with Windows**: lightweight `HKCU\...\Run` entry (no service or scheduled task)
  - **Reload config** & **Exit** (tears down all hooks/timers and exits completely)
- **Hover Tooltip** — Populated lazily only on hover (`TTN_GETDISPINFOW`) with active adapter name(s) and session totals (`↓` / `↑`).

---

## Measured Footprint (`aarch64-pc-windows-msvc`)

| Metric | Target Budget | Measured (`v0.1.0`) |
| --- | --- | --- |
| **Executable Size** | &le; 1.5 MB | **279,040 bytes (~272 KB)** |
| **Time to First Paint** | &le; 150 ms | **21.39 ms** |
| **Private Memory (`--stats`)** | &le; 6 MB | **2,740–2,748 KB (~2.68 MB)** |
| **Steady-State Tick Allocations** | 0 / tick | **0 across 1,000 ticks** |
| **Idle CPU (`--stats`)** | &le; 0.1% of 1 core | **0.0000%** |
| **Architecture** | Native ARM64 | **`AA64 machine (ARM64)`** |

---

## Installation

1. Download `netspeedbar.exe` (or `NetSpeedBar-0.1.0-arm64.zip`) from the [**Releases**](https://github.com/a-lalit/NetSpeedBar/releases) page.
2. Place `netspeedbar.exe` in any folder and run it — no installer, runtime, or administrator privileges required.
   > **SmartScreen note:** Because the binary is currently unsigned, Windows SmartScreen may show a prompt on first run. Click **More info** &rarr; **Run anyway** (or verify the SHA-256 checksum from the release assets).
3. Right-click the speed readout on the taskbar to change units, layout, offset, adapter, autostart, or **Exit**.

---

## Configuration

Settings are saved atomically to `%APPDATA%\NetSpeedBar\config.toml`:

```toml
# NetSpeedBar configuration
units = "bytes"      # "bytes" or "bits"
layout = "two_line"  # "two_line" or "single_line"
adapter = "auto"     # "auto", "luid:0x...", "name:Wi-Fi", or "index:<number>"
offset_dip = 8       # 0..=200
smoothing = 0.00     # 0.00..=0.90
```

Corrupted, partial, or unknown configuration entries safely fall back to defaults. Unexpected panics write a one-line diagnostic to `%APPDATA%\NetSpeedBar\crash.log`.

---

## Diagnostic CLI Flags

```powershell
# List all network interfaces and the Auto-mode inclusion verdict
.\netspeedbar.exe --list-adapters

# Stream live speeds in the console without UI
.\netspeedbar.exe --cli [--bits] [--adapter <idx>] [--count <n>]

# Log startup paint time, CPU%, working set, private bytes, handles, and GDI/USER objects
.\netspeedbar.exe --stats [--stats-interval <sec>] [--stats-count <n>]

# Render an off-screen preview BMP for any DPI, theme, or taskbar height
.\netspeedbar.exe --render-test preview.bmp --backend gdi --theme dark --dpi 96 --taskbar-dip 32
```

---

## Architecture

```text
src/
├── main.rs       Entry point, single-instance mutex, panic hook, CLI flags, zero-alloc test
├── window.rs     Win32 message loop, layered HWND, MeterCore change-only redraw, --stats
├── taskbar.rs    Event-driven taskbar placement, thread-scoped WinEvent hooks, fullscreen/auto-hide
├── layout.rs     Pure-Rust DPI/taskbar-height scaling & placement math (unit-tested)
├── render.rs     Renderer trait + GdiRenderer (default, 2.68 MB) & D2dRenderer, Win11 theme reader
├── sampler.rs    Read-only IP Helper (GetIfTable2/GetIfEntry2) + NotifyIpInterfaceChange wakeup
├── rate.rs       Pure-Rust delta/elapsed rate math, reset/wrap protection, Auto filter (unit-tested)
├── format.rs     Zero-allocation StackStr<32> speed & total formatters (unit-tested)
├── power.rs      EcoQoS, SetCoalescableTimer, session lock / display-off / suspend pause rules
├── menu.rs       Right-click popup menu & lazy callback tooltip (TTN_GETDISPINFOW)
├── config.rs     Zero-dependency TOML config parser & atomic writer (unit-tested)
├── autostart.rs  HKCU\Software\Microsoft\Windows\CurrentVersion\Run toggle
└── error.rs      Lightweight Result / AppError enum (no unwrap/expect in production)
```

---

## Building from Source

Requires the native Windows ARM64 Rust toolchain (`aarch64-pc-windows-msvc`), Visual Studio 2022 Build Tools (MSVC ARM64), and Windows 11 SDK:

```powershell
rustc -vV   # confirm host: aarch64-pc-windows-msvc
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --release
```

---

## License

MIT &mdash; see [LICENSE](LICENSE).
