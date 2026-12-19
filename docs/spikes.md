# Phase 0 Taskbar Placement Spikes

## 1. Environment & Build Verification

- **OS / Build**: Windows 11 24H2 (`10.0.26100.9711`, `ARM64`)
- **Rust Toolchain**: `rustc 1.100.1` (`host: aarch64-pc-windows-msvc`, `stable-aarch64-pc-windows-msvc`)
- **MSVC & SDK**: Visual Studio Build Tools 2022 (`17.14.46`), MSVC `14.44.35207` (`Hostarm64\arm64\link.exe`), Windows 11 SDK `10.0.26100.0`
- **Static & Release Checks**:
  - `cargo fmt --check`: passed
  - `cargo clippy --all-targets -- -D warnings`: passed (0 warnings)
  - `cargo test`: passed (0 tests in Phase 0 scaffold)
  - `cargo build --release`: passed (`opt-level = "s"`, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, `strip = true`)
- **Release Binaries (`dumpbin /headers` machine check)**:
  - `target\release\netspeedbar.exe`: `100,864` bytes — `AA64 machine (ARM64)`
  - `target\release\spike_a.exe`: `112,640` bytes — `AA64 machine (ARM64)`
  - `target\release\spike_b.exe`: `113,664` bytes — `AA64 machine (ARM64)`

> Note: Automated probing from inside the sandbox cannot inspect the interactive desktop's `TrayNotifyWnd` (`FindWindow("Shell_TrayWnd")` returns rect `(0,0,0,0)` in the isolated window station). The taskbar tests below require manual execution on your live Windows 11 desktop.

## 2. How to Run the Spikes

Run each binary one at a time from PowerShell or Command Prompt in `c:\dev\netspeed`:

```powershell
.\target\release\spike_a.exe
# Observe behavior, then right-click the widget on the taskbar (or Ctrl+C in terminal) to exit.

.\target\release\spike_b.exe
# Observe behavior, then right-click the widget on the taskbar (or Ctrl+C in terminal) to exit.
```

Each spike prints the detected `dpi`, `Shell_TrayWnd` rect, `TrayNotifyWnd` rect, and target coordinates to stdout.

## 3. Manual Observation Matrix (NEEDS HUMAN CHECK)

| Check | Spike A (`SetParent` child of `Shell_TrayWnd`) | Spike B (Layered `WS_EX_TOPMOST` tool window) |
| --- | --- | --- |
| Windows build / display scale tested | `26100.9711` | `26100.9711` |
| Live taskbar result | **Did not work** | **Worked** |
| Styling & theme fit | — | Placeholder dark pill does not match Windows 11 taskbar theme/styling; Phase 2 must use transparent (`1/255` alpha) background, `SystemUsesLightTheme` text colour, and `Segoe UI Variable Text`. |

## 4. Decision

- **Chosen approach**: `[ ] Option A (SetParent)` / `[Y] Option B (Layered Topmost)`
- **Evidence & rationale**: Verified on Windows 11 24H2 (`10.0.26100.9711`, ARM64). Spike A (`SetParent` onto `Shell_TrayWnd`) failed to work on this build, while Spike B (`WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST` with `UpdateLayeredWindow` and `SetWinEventHook`) worked on the taskbar.
- **Notes / caveats for Phase 2 (`render.rs`) & Phase 3 (`taskbar.rs`)**:
  - Replace Spike B's placeholder dark background with a transparent (`1/255` alpha for hit-testing) surface.
  - Detect Windows 11 taskbar theme (`SystemUsesLightTheme` in `HKCU`) and refresh on `WM_SETTINGCHANGE` (`ImmersiveColorSet`).
  - Render with `Segoe UI Variable Text` (two-line layout, 11–12 px at 100% scale on normal 48 DIP taskbar) and evaluate Direct2D/DirectWrite vs GDI in Phase 2.
  - **Small taskbar scaling**: Scale widget height, font size, line spacing, and measured width proportionally to the actual `Shell_TrayWnd` height and DPI so it fits cleanly on Windows 11 small taskbars (e.g. 32–36 DIP) as well as standard 48 DIP taskbars.

## 5. Phase 2 Renderer Spike (`D2dRenderer` vs `GdiRenderer`)

Measured with `netspeedbar.exe --measure-memory --backend <d2d|gdi>` (`GetProcessMemoryInfo` after creating the layered window and rendering the first frame) and inspected visually via `--render-test` BMPs across 100%/150%/200% DPI, Dark/Light themes, and `48 DIP` normal / `32 DIP` small taskbar heights:

| Backend | Working Set (`WorkingSetSize`) | Private Commit (`PrivateUsage`) | Budget Gate (PRD 1.6) | Visual Quality (`--render-test`) |
| --- | --- | --- | --- | --- |
| `d2d` (Direct2D + DirectWrite) | `37,224 KB` (`36.35 MB`) | `17,296 KB` (`16.89 MB`) | Over 15 MB budget | Crisp grayscale AA, zero clipping |
| `gdi` (GDI + premultiplied alpha fix-up) | `11,468 KB` (`11.20 MB`) | `2,088 KB` (`2.04 MB`) | **Well under 6 MB budget** | Crisp grayscale AA, zero clipping, matches D2D on both light & dark |

- **Chosen default renderer**: **`GdiRenderer` (`gdi`)** (with `D2dRenderer` retained behind the `Renderer` trait for comparison via `--backend d2d`).
- **Rationale**: `GdiRenderer` achieves identical visual legibility across light/dark themes, 100%–200% DPI, and 32/48 DIP taskbars while using **~8× less private memory (`2.04 MB` vs `16.89 MB`)**.

## 6. v2.3 Phase 0 Spikes (2025 — licensing & latency)

### Spike CNG: ECDSA P-256 license verification (`src/bin/spike_cng.rs`)

- `BCryptOpenAlgorithmProvider("ECDSA_P256")` → `BCryptGenerateKeyPair(256)` →
  `BCryptFinalizeKeyPair` → `BCryptExportKey("ECCPUBLICBLOB")` (72 bytes) →
  `BCryptImportKeyPair` (public-only, as a shipped binary would) →
  `BCryptSignHash`/`BCryptVerifySignature` (ECDSA uses NULL padding info,
  `BCRYPT_FLAGS(0)`).
- **Result**: PASS. `VERIFY OK`, signature 64 bytes (P1363 r||s), tampered
  digest rejected with `NTSTATUS 0xC000A000`.
- **Decision**: license verification via Windows CNG, zero new crates.
  All BCrypt entry points return `NTSTATUS` (check `.is_ok()`/`.ok()`), not
  `Result`. `windows` crate feature `Win32_Security_Cryptography` added.
- SHA-256 for the signed payload can use the same CNG hash API
  (`BCryptCreateHash`/`BCryptHashData`/`BCryptFinishHash`, "SHA256").

### Spike LAT: non-blocking TCP connect latency (`src/bin/spike_latency.rs`)

- `socket` → `ioctlsocket(FIONBIO)` → `connect` (expect `WSAEWOULDBLOCK`) →
  `select` on writability with `TIMEVAL` cap → `getsockopt(SO_ERROR)`.
- **Result**: PASS. 5 probes to `1.1.1.1:443`: 27.8 / 28.3 / 24.6 / 35.2 /
  36.6 ms with 500 ms hard cap. No blocking, safe on UI thread.
- **Decision**: latency probe ships in v2.3. Sample once per refresh
  interval, cap 250–500 ms, store last N samples in fixed ring buffer.
