# NetSpeedBar Verification Log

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

### Quick Manual Verification Commands
```powershell
# Live accuracy & Task Manager check:
.\target\release\netspeedbar.exe --stats

# Compare 60s adapter totals against Windows counters (A2):
Get-NetAdapterStatistics

# Explorer restart recovery (P7):
taskkill /f /im explorer.exe
```
