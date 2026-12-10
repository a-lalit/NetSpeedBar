# NetSpeedBar Verification Log

## 1. Automated Verification Summary (Windows 11 24H2 `10.0.26100.9711`, ARM64)

| Budget / Gate (PRD 1.6 & 5.1) | Target | Measured Result | Status |
| --- | --- | --- | --- |
| Toolchain host triple (`rustc -vV`) | `aarch64-pc-windows-msvc` | `host: aarch64-pc-windows-msvc` (`rustc 1.100.1`) | Pass |
| Binary architecture (`dumpbin /headers`) | `AA64 machine (ARM64)` | `AA64 machine (ARM64)` | Pass |
| Binary size (stripped, ARM64) | <= 1.5 MB | `279,040` bytes (`0.27 MB`, includes PNG-compressed 256×256 icon `.rsrc`) | Pass |
| Format & Pedantic Clippy | 0 warnings/errors | `cargo fmt --check` = `0`, `cargo clippy --all-targets -- -D warnings` (pedantic enabled) = `0` warnings | Pass |
| Unit tests (`cargo test`) | All green | `29 passed; 0 failed` | Pass |
| Heap allocations per steady tick | 0 | `0` allocations across `1,000` steady ticks (`zero_heap_allocations_across_1000_steady_ticks`) | Pass |
| Time to first paint (`--stats`) | <= 150 ms | `21.39 ms` | Pass |
| Private commit / working set (`gdi`) | <= 6 MB | `2,740`–`2,748 KB` (`2.68 MB`) private bytes; `14,708`–`14,728 KB` working set | Measured pass (verify Private Working Set in Task Manager) |
| Short `--stats` CPU / handle stability (2 s) | Flat handles, near-0 CPU | `cpu_pct=0.0000%`, `cpu_ms=0.000`, `handles=158`, `gdi=11`, `user=8` | Measured pass |
| Single-instance mutex | Second launch exits quietly | `second_instance_exit=0` while first instance running | Pass |
| Release bundle & SHA-256 | Zip + README + LICENSE + checksum | `dist\NetSpeedBar-0.1.0-arm64.zip` (`165,646` bytes) | Pass |

### Release Artifacts & Checksums
- `target\release\netspeedbar.exe` (`279,040` bytes):
  `03483b3f12153bbe7dededdceba1d7ee577db9209c9e1f2728971edaea24de5b` (`dist\netspeedbar.exe.sha256`)
- `dist\NetSpeedBar-0.1.0-arm64.zip` (`165,646` bytes — `netspeedbar.exe`, `README.md`, `LICENSE`):
  `1ef7b2860fbdf1077ee689f4d312195705a2602b6ce58c6a1987eb496876c49c` (`dist\NetSpeedBar-0.1.0-arm64.zip.sha256`)

### Raw `--stats` Output (Final Hardened Binary)

```text
[stats] time_to_first_paint_ms=21.39
[stats] elapsed_s=1.0 cpu_pct=0.0000% cpu_ms=0.000 ws_kb=14708 private_kb=2748 handles=158 gdi=11 user=8
[stats] elapsed_s=2.0 cpu_pct=0.0000% cpu_ms=0.000 ws_kb=14728 private_kb=2740 handles=158 gdi=11 user=8
```

## 2. Definition of Done & Final Manual Checks (NEEDS HUMAN CHECK)

### Definition of Done (PRD 5.7)
- [x] Native ARM64 binary, pure Rust, no non-Rust code, no admin rights
- [x] Unit tests green (`29 passed`); pedantic clippy clean (`0` warnings); zero allocations per tick proven
- [x] Unsigned release zip with SHA-256 checksum, README, and LICENSE (`dist\NetSpeedBar-0.1.0-arm64.zip`)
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
