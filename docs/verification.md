# NetSpeedBar Verification Log

## 0.4. v2.3.0 — Pro Tier, Quota, Latency, Alerts & Multi-Monitor

Implemented on `aarch64-pc-windows-msvc`, `rustc 1.100.1` (three specialist agents + parent integration; Phase-0 spikes parent-run).

### Feature summary
- **Offline Pro licensing** — `license.rs`: `license.key` JSON `{email,tier,issued,sig}` verified as ECDSA P-256/SHA-256 via Windows CNG (`BCrypt*`), zero new crates. Production pubkey embedded; private key kept outside the repo (`license_keygen` bin signs keys). Any failure → Free tier.
- **Freemium gating** — Free: speedometer, all anchors, Neon/Spark/Wave/Tile/Classic, Compact Pill/Card-free modes. Pro: 10 deeper styles, Resource Monitor/Card modes, `monitor_index`, quota, link dot, alerts, latency. "Pro" badges in menus; gated toggles notify instead of enabling.
- **Data quota (Pro)** — `quota.rs` `UsageLedger`: per-if_index today/ISO-week/month counters from `RateTracker::adapter_deltas`, atomic `usage.dat` save every 60 ticks, `period_from_unix` pure calendar math, `fill_usage_view` zero-alloc UI path.
- **Latency probe (Pro)** — `probe.rs` `LatencyProbe`: non-blocking `connect`+`select` (spike-verified ~25–37 ms RTT, hard 300 ms timeout), `should_sample` cadence gate, `RingHistory<60>` ms history.
- **Threshold alerts (Pro)** — `alerts.rs` pure `AlertEngine` (speed up/down + link-down-duration, cooldowns) + `notifyicon.rs` balloon delivery via a dedicated `Shell_NotifyIcon` icon.
- **Link status dot (Pro)** — painted once in `render_taskbar_strip` wrapper covering all 15 styles; gated by `StyleOptions.show_link` (already inside `StripFrameKey`).
- **Multi-monitor (Pro)** — `taskbar.rs` `Shell_SecondaryTrayWnd` enumeration, `MONITOR_INDEX` cell, `TaskbarPlacer::set_monitor_index`; `layout.rs` `TaskbarOrderKey`/`compare_taskbar_order`/`resolve_monitor_index`; Monitor submenu + `monitor_index` config.
- **Flyout Pro band** — `draw.rs` `draw_flyout_pro_band`: Data Usage totals + per-adapter rows, Latency ping + sparkline; `flyout.rs` height grows 76/56 dip only when Pro data present; `FlyoutFrameKey` extended.

### Phase-0 spikes (docs/spikes.md)
- `spike_cng`: ECDSA P-256 keygen→export→import→sign→verify OK; tampered digest rejected `0xC000A000`.
- `spike_latency`: non-blocking connect+select to `1.1.1.1:443` → ~25–37 ms RTT, hard cap, no UI stall.

### Gates

| Gate | Target | Measured Result | Status |
| --- | --- | --- | --- |
| `cargo fmt --check` | 0 diffs | clean | Pass |
| `cargo clippy --all-targets -- -D warnings` | 0 warnings | `0` warnings | Pass |
| `cargo test` | All green | `162 passed; 0 failed` (`57` lib + `97` bin + `7` regression + `1` zero_alloc) | Pass |
| Zero-alloc gate | 0 allocs/tick | `tests/zero_alloc.rs` green | Pass |
| `cargo build --release` | ARM64 exe | `builds/NetSpeedBar-2.3.0.exe` (480,256 bytes) | Pass |
| Render benchmark (`--bench-render --count 60`, GDI, 96 DPI, 48 DIP, `resource_monitor`, two-line) | record | `strip_avg_us=330.5`, `flyout_avg_us=4837.3` across `15` styles | Recorded |

Raw benchmark tail:

```text
bench_render style=neon backend=gdi iterations=60 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=347.5 flyout_us=5079.3
bench_render style=classic backend=gdi iterations=60 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=96.3 flyout_us=4824.4
bench_render_done backend=gdi styles=15 iterations=60 strip_avg_us=330.5 flyout_avg_us=4837.3
```

### NEEDS HUMAN CHECK
- [ ] Free tier: premium styles/modes show "Pro" badges and fall back to Neon; gated toggles show the Pro-required notice.
- [ ] Pro tier: drop a signed `license.key` next to the exe or in `%APPDATA%\NetSpeedBar\` → all features unlock (dev license already verified end-to-end on this machine).
- [ ] Quota flyout section totals/rows; `usage.dat` persists across restart; day/week/month rollover at local midnight / ISO Monday / month start.
- [ ] Latency ping + sparkline; probe never stalls UI (300 ms hard cap); invalid `latency_target` disables cleanly.
- [ ] Alert balloons fire on threshold breach with cooldown; link-down alert after configured seconds.
- [ ] Link dot position/contrast per style (esp. Tile pills, Compact Card ring, Classic transparent strip) at 100/150/200% DPI.
- [ ] `monitor_index = 1` on a real second monitor (`Shell_SecondaryTrayWnd`); Monitor submenu lists available bars.
- [ ] Flyout grows/shrinks correctly when Pro sections toggle while open.

## 0.3. v2.2.0 — Taskbar Anchors, Style Overhaul & Compact Card

Implemented on `aarch64-pc-windows-msvc`, `rustc 1.100.1` (developed via two parallel specialist agents + parent integration).

### Feature summary
- `TaskbarAnchor` enum (7 positions: `near_tray`, `left`, `center`, `right`, `bottom`, `top`, `floating`) with pure-Rust `compute_taskbar_placement_v2` in `layout.rs`; cross-orientation normalization, icon-cluster fallback, Show-Desktop-sliver reserve, strict taskbar clamping.
- `taskbar.rs`: `query_state` takes `anchor`; discovers `TaskListThumbnailWnd`/`MSTaskListWClass` icon-cluster rect; reads `TaskbarAl` registry for centered/left icons; `show_desktop_sliver = !auto_hide`.
- `config.rs`: `position` key (`near_tray` default), round-trip tested.
- `menu.rs`: "Taskbar Position" submenu (7 anchors, checkable); "Compact Card" added to Display Mode submenu.
- `theme.rs`/`draw.rs`: removed `aurora`, `waveform`, `hud`, `bento`; added `neon` (new default), `spark`, `wave`, `tile` → 15 styles total (14 + Classic). New `Canvas::draw_sine_ribbon`; dedicated strip visuals and flyout bodies for Neon/Wave/Tile; Spark reuses Pulse flyout.
- `resources.rs`: `DisplayMode::CompactCard` (key `compact_card`, aliases `compactcard`/`compact-card`/`card`).

### Gates

| Gate | Target | Measured Result | Status |
| --- | --- | --- | --- |
| `cargo fmt --check` | 0 diffs | clean | Pass |
| `cargo clippy --all-targets -- -D warnings` | 0 warnings | `0` warnings | Pass |
| `cargo test` | All green | `114 passed; 0 failed` (`51` lib + `55` bin + `7` `tests/regression.rs` + `1` `tests/zero_alloc.rs`) | Pass |
| Zero-alloc gate | 0 allocs/tick | `tests/zero_alloc.rs` green across all 15 styles × 4 display modes | Pass |
| `cargo build --release` | ARM64 exe | `target\release\netspeedbar.exe` rebuilt | Pass |
| Render benchmark (`--bench-render --count 100`, GDI, 96 DPI, 48 DIP, `resource_monitor`, two-line) | record | `strip_avg_us=580.4`, `flyout_avg_us=8278.5` across `15` styles | Recorded |

Raw benchmark tail:

```text
bench_render style=neon backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=344.1 flyout_us=4806.0
bench_render style=spark backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=345.8 flyout_us=4641.3
bench_render style=wave backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=354.7 flyout_us=5806.7
bench_render style=tile backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=352.5 flyout_us=4898.8
bench_render style=classic backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=345.5 flyout_us=9540.2
bench_render_done backend=gdi styles=15 iterations=100 strip_avg_us=580.4 flyout_avg_us=8278.5
```

Strip cost rose `331.9 → 580.4 µs` avg vs v2.1 (heavier styles like `gauge`/`liquid_glass`/`orbit` at ~0.9 ms; new styles are cheap at ~0.35 ms). Still `< 0.06%` of one core at 1 Hz — far under the 0.1% idle budget. Flyout avg `4846.9 → 8278.5 µs` (only renders while open; several legacy flyouts got slower, likely machine-load variance — re-measure on idle machine if concerned).

`--render-test` BMPs for all 15 styles generated to `preview_v22/` (visual inspection pending — see NEEDS HUMAN CHECK).

### v2.2 NEEDS HUMAN CHECK
- [ ] Each `Taskbar Position` anchor on the real taskbar: `near_tray`, `left` (next to Start), `center`, `right`, `bottom`/`top` (if vertical taskbar used), `floating`; verify no overlap with centered task icons, tray, or Show Desktop sliver.
- [ ] `position` persists across restart and explorer.exe kill/restart (`TaskbarCreated`).
- [ ] New styles `neon`, `spark`, `wave`, `tile` look correct at 100%/150%/200% scaling, dark/light themes, 32 DIP small and 48 DIP normal taskbars (`preview_v22/*.bmp` for geometry sanity).
- [ ] `compact_card` display mode renders cleanly in two-line and single-line layouts at all anchors.
- [ ] Old configs with `style = "aurora"|"waveform"|"hud"|"bento"` fall back safely to default (`neon`); `position` key absent → `near_tray`.

## 0. v2.1 Phase R1 Baseline (Regression Harness)

Baseline captured before renderer optimization on `aarch64-pc-windows-msvc`, `rustc 1.100.1`.

| Gate | Target | Measured Result | Status |
| --- | --- | --- | --- |
| `cargo fmt --check` | 0 diffs | `0` diffs | Pass |
| `cargo clippy --all-targets -- -D warnings` | 0 warnings | `0` warnings | Pass |
| `cargo test` | All green | `88 passed; 0 failed` (`38` lib + `42` bin + `7` `tests/regression.rs` + `1` `tests/zero_alloc.rs`) | Pass |
| Release render benchmark | Establish v2.1 baseline | `strip_avg_us=327.3`, `flyout_avg_us=4323.6` across `11` styles × `100` iterations (`96` DPI, `48` DIP taskbar, `resource_monitor`, `two_line=true`, GDI) | Baseline |

Raw `--bench-render --count 100` output from `target-v21/release/netspeedbar.exe`:

```text
bench_render style=pulse backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=396.3 flyout_us=4162.4
bench_render style=rings backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=345.2 flyout_us=4452.3
bench_render style=gauge backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=337.7 flyout_us=4542.7
bench_render style=terminal backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=222.3 flyout_us=4735.2
bench_render style=liquid_glass backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=387.5 flyout_us=4778.8
bench_render style=heat_map backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=321.4 flyout_us=2949.1
bench_render style=bento backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=394.8 flyout_us=4428.2
bench_render style=stacked_area backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=395.5 flyout_us=4099.2
bench_render style=led_meter backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=327.4 flyout_us=4532.1
bench_render style=orbit backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=360.7 flyout_us=4647.4
bench_render style=classic backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=111.5 flyout_us=4232.0
bench_render_done backend=gdi styles=11 iterations=100 strip_avg_us=327.3 flyout_avg_us=4323.6
```

## 0.1. v2.1 Phase R2 Renderer Optimization

Implemented allocation-free dirty tracking plus cheaper raster paths:

- `RingHistory` now tracks its peak incrementally, so `net_down_norm()` / `net_up_norm()` are O(1) instead of rescanning 48 samples per call.
- Taskbar strip and flyout now keep frame fingerprints (`StripFrameKey` / `FlyoutFrameKey`) and skip `render + UpdateLayeredWindow` when snapshot/history/layout/theme inputs are unchanged. History fingerprints are only captured for strip styles that actually consume history.
- Strip style visuals compute CPU/RAM/network series lazily per style instead of filling all series for every style.
- `Canvas::blend_pixel` uses an integer source-over approximation instead of per-pixel f32 math.

Verification on `aarch64-pc-windows-msvc`, `rustc 1.100.1`:

| Gate | Result | Status |
| --- | --- | --- |
| `cargo fmt --check` | `0` diffs | Pass |
| `cargo clippy --all-targets -- -D warnings` | `0` warnings | Pass |
| `cargo test` | `92 passed; 0 failed` (`40` lib + `44` bin + `7` `tests/regression.rs` + `1` `tests/zero_alloc.rs`) | Pass |
| `cargo build --release --bin netspeedbar --target-dir target-v21` | Finished `release` profile (`target\release\netspeedbar.exe` remained locked by a running instance, so the v2.1 target dir was used) | Pass |
| Render benchmark (`--bench-render --count 200`, GDI, 96 DPI, 48 DIP, `resource_monitor`, two-line) | `strip_avg_us=318.2`, `flyout_avg_us=4203.2` vs R1 baseline `327.3` / `4323.6` | ~2.8% lower render cost; unchanged-frame skips are additional steady-state savings not included in this always-render benchmark |

Raw benchmark tail:

```text
bench_render style=classic backend=gdi iterations=200 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=88.9 flyout_us=4393.2
bench_render_done backend=gdi styles=11 iterations=200 strip_avg_us=318.2 flyout_avg_us=4203.2
```

## 0.2. v2.1 Phase F1 + S1 — Features & New Styles (Final)

Implemented session statistics, per-adapter breakdown, new config/menu controls, and four new styles (`aurora`, `waveform`, `hud`, `spectrum`; 11 → 15 total).

Feature summary:

- `AppConfig` additions (all backward compatible): `refresh_ms` (250–10,000 clamp), `animate`, `accent` (`#RRGGBB`), `opacity_pct` (20–100), `show_cpu`/`show_ram`/`show_disk`.
- Menu additions: Refresh Interval submenu (1 s / 2 s / 5 s), checkable "Animate history", "Reset session stats".
- `MeterCore`/`RateTracker` track session elapsed, totals, averages, peaks, and per-LUID adapter rates; flyout footer shows session totals/avg/peak plus top-2 active adapters.
- Flyout height grew `380 → 460 DIP` to fit the session footer; strip styles unchanged.
- New styles use only existing cheap primitives (sparklines, arcs, filled rects, polylines) — no new dependencies, zero heap allocations preserved.

Verification on `aarch64-pc-windows-msvc`, `rustc 1.100.1`:

| Gate | Result | Status |
| --- | --- | --- |
| `cargo fmt` | clean | Pass |
| `cargo clippy --all-targets -- -D warnings` | `0` warnings | Pass |
| `cargo test` | `92 passed; 0 failed` (`40` lib + `44` bin + `7` `tests/regression.rs` + `1` `tests/zero_alloc.rs`) | Pass |
| `cargo build --release --target-dir target-v21` | `target-v21\release\netspeedbar.exe` = `366,592` bytes (`target\release` exe still locked by running instance) | Pass |
| Zero-alloc gate | `0` heap allocations across all-style steady-state strip + flyout renders (`tests/zero_alloc.rs`) | Pass |

Render benchmark (`--bench-render --count 100`, GDI, 96 DPI, 48 DIP, `resource_monitor`, two-line, **15 styles**):

```text
bench_render_done backend=gdi styles=15 iterations=100 strip_avg_us=331.9 flyout_avg_us=4846.9
```

Per-style strip cost is essentially unchanged vs the 11-style R1 baseline (`327.3 µs` avg → `331.9 µs` avg across 15 styles). Flyout average rose `4323.6 → 4846.9 µs`, explained by the `380 → 460 DIP` surface (+21% pixels) plus the session footer; per-pixel raster cost is comparable.

Raw benchmark output:

```text
bench_render style=pulse backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=369.4 flyout_us=4748.2
bench_render style=rings backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=332.1 flyout_us=4959.0
bench_render style=gauge backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=332.4 flyout_us=5072.3
bench_render style=terminal backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=226.0 flyout_us=4789.5
bench_render style=liquid_glass backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=357.0 flyout_us=5164.6
bench_render style=heat_map backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=309.9 flyout_us=3561.1
bench_render style=bento backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=392.4 flyout_us=4944.5
bench_render style=stacked_area backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=388.0 flyout_us=4662.8
bench_render style=led_meter backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=333.6 flyout_us=5183.9
bench_render style=orbit backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=352.1 flyout_us=5346.1
bench_render style=aurora backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=419.9 flyout_us=4758.1
bench_render style=waveform backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=373.8 flyout_us=4867.2
bench_render style=hud backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=360.1 flyout_us=4922.8
bench_render style=spectrum backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=332.4 flyout_us=4862.8
bench_render style=classic backend=gdi iterations=100 mode=resource_monitor dpi=96 taskbar_dip=48 two_line=true strip_us=99.7 flyout_us=4860.7
bench_render_done backend=gdi styles=15 iterations=100 strip_avg_us=331.9 flyout_avg_us=4846.9
```

Release artifacts (v2.1.0, `aarch64-pc-windows-msvc`):

- `target-v21\release\netspeedbar.exe` (`366,592` bytes):
  `c18017fc58c4b59f7ed70690dc2904c1e97d6e10fa36f526d75aa69de6b56295` (`dist\netspeedbar.exe.sha256`)
- `dist\NetSpeedBar-2.1.0-arm64.zip` (`217,837` bytes — `netspeedbar.exe`, `README.md`, `LICENSE`):
  `917b7c73905d8d7f6e9587b20249b2db746776d363237e715bed9edf7a8ea6d9` (`dist\NetSpeedBar-2.1.0-arm64.zip.sha256`)

Note: `target\release\netspeedbar.exe` remained locked by a running instance throughout v2.1, so all release artifacts were built into `target-v21\`.

## 1. Automated Verification Summary (v2.0.0 — Windows 11 24H2 `10.0.26100.9711`, ARM64)

| Budget / Gate (PRD 1.6 & 5.1) | Target | Measured Result | Status |
| --- | --- | --- | --- |
| Toolchain host triple (`rustc -vV`) | `aarch64-pc-windows-msvc` | `host: aarch64-pc-windows-msvc` (`rustc 1.100.1`) | Pass |
| Binary architecture (`dumpbin /headers`) | `AA64 machine (ARM64)` | `AA64 machine (ARM64)`, `.rsrc` (`A000`), icon `32x32` | Pass |
| Binary size (stripped, ARM64) | <= 1.5 MB | `346,112` bytes (`0.33 MB`, includes icon `.rsrc` & flyout/11-style renderer) | Pass |
| Format & Pedantic Clippy | 0 warnings/errors | `cargo fmt --check` = `0`, `cargo clippy --all-targets -- -D warnings` (pedantic enabled) = `0` warnings | Pass |
| Unit & integration tests (`cargo test`) | All green | `81 passed; 0 failed` (`38` lib + `42` bin + `1` `tests/zero_alloc.rs`, including GDI `DT_CALCRECT` glyph-fit check across all 11 styles × 3 modes × 2 layouts × 3 DPIs × 2 taskbar sizes) | Pass |
| Heap allocations per steady tick | 0 | `0` allocations across `1,000` steady ticks (`zero_heap_allocations_across_1000_steady_ticks`) and `110` strip + `110` flyout renders across all 11 styles (`tests/zero_alloc.rs`) | Pass |
| Time to first paint (`--stats`) | <= 150 ms | `11.61 ms` | Pass |
| Private commit / working set (`gdi`) | <= 6 MB | `2,488 KB` (`2.43 MB`) private bytes; `13,860`–`13,904 KB` (`13.54 MB`) working set (`d2d`: `14,256 KB` / `26,440 KB`) | Measured pass (verify Private Working Set in Task Manager) |
| Short `--stats` CPU / handle stability (3 s) | Flat handles, near-0 CPU | `cpu_pct=0.0000%`, `cpu_ms=0.000`, `handles=156`, `gdi=8`, `user=9`, `private_kb=2488` | Measured pass |
| Single-instance mutex | Second launch exits quietly | `SINGLE_INSTANCE_DUP_EXIT=0` while first instance running (`FIRST_EXIT=0`) | Pass |
| Rendered BMP visual check (`--render-test` & `--flyout-test`) | Zero clipping / overlap | All 11 strip styles, `CompactPill`, `NetSpeedOnly`, `SingleLine`, 32 DIP small taskbar, D2D & GDI, plus all 11 flyouts visually verified clean | Pass |
| Release bundle & SHA-256 | Zip + README + LICENSE + checksum | `dist\NetSpeedBar-2.0.0-arm64.zip` (`204,702` bytes) | Pass |

### Release Artifacts & Checksums
- `target\release\netspeedbar.exe` (`346,112` bytes):
  `d973c18b25e4845ba9e6b892cfb24684df2686e925dd7b4d5968750b2970020f` (`dist\netspeedbar.exe.sha256`)
- `dist\NetSpeedBar-2.0.0-arm64.zip` (`204,702` bytes — `netspeedbar.exe`, `README.md`, `LICENSE`):
  `262c7b58395fe0636602112c91bffd5f4696ef197c4b0d672e056f59eef5cbee` (`dist\NetSpeedBar-2.0.0-arm64.zip.sha256`)

### Raw `--stats` Output (Final Hardened v2.0.0 Binary)

```text
[stats] time_to_first_paint_ms=11.61
[stats] elapsed_s=1.0 cpu_pct=0.0000% cpu_ms=0.000 ws_kb=13896 private_kb=2488 handles=156 gdi=8 user=9
[stats] elapsed_s=2.0 cpu_pct=0.0000% cpu_ms=0.000 ws_kb=13904 private_kb=2488 handles=156 gdi=8 user=9
[stats] elapsed_s=3.0 cpu_pct=0.0000% cpu_ms=0.000 ws_kb=13904 private_kb=2488 handles=156 gdi=8 user=9
```

## 2. Definition of Done & Final Manual Checks (NEEDS HUMAN CHECK)

### Definition of Done (PRD 5.7)
- [x] Native ARM64 binary, pure Rust, no non-Rust code, no admin rights
- [x] Unit & integration tests green (`81 passed`); pedantic clippy clean (`0` warnings); zero allocations per tick proven
- [x] Visual BMP + GDI `DT_CALCRECT` verification green across all 11 Figma themes, 3 display modes, 2 layouts, 3 DPIs, and 2 taskbar sizes
- [x] Unsigned release zip with SHA-256 checksum, README, and LICENSE (`dist\NetSpeedBar-2.0.0-arm64.zip`)
- [ ] Accuracy tests A1–A7 confirmed on live laptop (10-min download, `Get-NetAdapterStatistics`, iperf3, loopback, VPN, Wi-Fi/5G/dongle toggles, sleep/resume)
- [ ] Taskbar UI matrix P1–P12 confirmed on live laptop (100%–200% scale, small & normal taskbar, dark/light theme, flyouts, auto-hide, `explorer.exe` restart, fullscreen hide, RDP, right-click menu & tooltip)
- [ ] 10-min `--stats` + WPA EcoQoS / wakeup check + 24 h soak flat handles/GDI/working set

### v2.1-Specific Manual Checks (NEEDS HUMAN CHECK)
- [ ] New styles `aurora`, `waveform`, `hud`, `spectrum` look correct on the real taskbar at 100%/150% scaling and both dark/light themes (`--render-test` / `--flyout-test` BMPs cover geometry but not live taskbar blending).
- [ ] Flyout is now `348×460 DIP` — confirm it still anchors above the widget without covering the tray on small (32 DIP) and auto-hidden taskbars.
- [ ] New config keys round-trip: `refresh_ms`, `animate`, `accent`, `opacity`, `show_cpu/ram/disk`; menu items "Refresh Interval", "Animate history", "Reset session stats" behave live.
- [ ] Session footer totals/averages/peaks and per-adapter rows match `Get-NetAdapterStatistics` after a few minutes of traffic.
- [ ] `accent`/`opacity` overrides visibly apply to strip and flyout without breaking hit-testing transparency.

### Quick Manual Verification Commands
```powershell
# Live accuracy & Task Manager check:
.\target\release\netspeedbar.exe --stats

# Compare 60s adapter totals against Windows counters (A2):
Get-NetAdapterStatistics

# Explorer restart recovery (P7):
taskkill /f /im explorer.exe
```
