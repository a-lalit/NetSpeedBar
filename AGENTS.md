# NetSpeedBar agent rules
Project: Windows 11 taskbar network speed meter. Pure Rust, native ARM64 (aarch64-pc-windows-msvc). Read docs/prd.md first.

Hard rules
- Pure Rust only. The only FFI is the official `windows` crate. No C/C++/C#/JS/WebView/Electron/Tauri/egui/iced/winit.
- Dependencies: windows, serde+toml (optional). Ask before adding any other crate.
- Single UI thread, Win32 message loop, no async runtime, no worker threads. OS callbacks only PostMessage.
- Zero heap allocations per tick. No String/format! in the hot path.
- No polling for placement or z-order: events and hooks only.
- Pure logic (rate, format, config, filters) must not use Windows types, and must have unit tests written first.
- #![deny(unsafe_op_in_unsafe_fn)]; every unsafe block has a SAFETY comment; RAII for all handles.
- No unwrap/expect outside tests. panic = abort.
- Do not claim a budget or test passes without pasting the measurement or output.

Workflow
- Work one phase at a time from docs/prd.md section 4. Write a plan artifact first and wait for approval.
- After each change: cargo fmt, cargo clippy --all-targets -- -D warnings, cargo test, cargo build --release.
- Confirm `rustc -vV` host is aarch64-pc-windows-msvc before building.
- Anything that needs the real taskbar: output a NEEDS HUMAN CHECK checklist instead of guessing.
- Keep docs/spikes.md and docs/verification.md updated with real numbers.
