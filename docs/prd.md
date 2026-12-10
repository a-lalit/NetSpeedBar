# NetSpeedBar: Windows 11 Taskbar Network Speed Meter

Pure Rust · Windows 11 on Snapdragon (aarch64-pc-windows-msvc) · Built with Google Antigravity

## 0. How to use this document

- Sections 1 to 3 are the PRD, architecture and Rust usage rules.
- Section 4 is the phased implementation plan. Each phase has a ready-to-paste Antigravity prompt and exit criteria.
- Section 5 is the verification plan. Section 6 is the AGENTS.md to put in the repo root. Section 7 lists risks.
- Do not start a phase until the previous phase's exit criteria pass. Review the agent's plan artifact before it writes code.

## 1. Product Requirements (PRD)

### 1.1 Problem

Windows 11 removed deskbands, so the classic taskbar speed meters stopped working. There is no built-in live upload/download readout on the taskbar. The goal is a tiny always-visible readout that costs almost nothing in CPU and battery on a Snapdragon laptop.

### 1.2 Goals

- G1: Show live upload and download speed on the taskbar, refreshed every 1 s.
- G2: Near-zero resource cost (budgets in 1.6).
- G3: Native ARM64, pure Rust, one small .exe. No installer, no runtime, no admin rights.
- G4: Looks native: per-monitor DPI aware, dark/light aware, Segoe UI Variable, survives explorer.exe restarts.
- G5: Correct numbers and correct adapter selection across Wi-Fi, 5G (WWAN), Ethernet dongles, VPN, sleep/resume.

### 1.3 Non-goals (v1)

- Not an ISP speed test. It reports network-interface throughput, which includes LAN traffic.
- No per-process breakdown (needs ETW and admin rights).
- No Windows Widgets board / MSIX widget provider (that is not the taskbar).
- No telemetry, no network access by the app itself, no auto-update.
- No Windows 10, no cross-platform, no settings window (context menu only).

### 1.4 User stories

- I glance at the taskbar and see upload and download speed.
- Right-click gives: units (bytes or bits), adapter (Auto or a specific one), start with Windows, reload config, exit.
- Hover shows a tooltip with the active adapter name and session totals.
- It hides itself when a fullscreen game or video is in the foreground.
- After I switch Wi-Fi to 5G to Ethernet, it keeps working without a restart.

### 1.5 Functional requirements

- FR1: Two readouts, upload (↑) and download (↓), as two stacked lines or one line (config).
- FR2: Rate = byte delta divided by the real elapsed time between samples (monotonic clock), not a nominal 1 s.
- FR3: Auto adapter mode sums all physical, operational adapters; excludes loopback, tunnels, Hyper-V/WSL virtual switches and other virtual adapters. VPN traffic is already counted on the physical NIC.
- FR4: Counter reset or wrap on an adapter yields 0 for that tick, never a huge spike.
- FR5: Unit formatting: B/s, KB/s, MB/s, GB/s (1024 steps) or Kbps/Mbps/Gbps (decimal bits). Switch to the next unit at 1000. Precision: value below 10 shows 2 decimals, below 100 shows 1, else 0.
- FR6: Fixed-width layout sized for the widest string (for example 999.9 MB/s) so the text never jitters.
- FR7: Placement in the free area of the primary taskbar, next to the system tray, adjustable offset.
- FR8: Reacts to: DPI change, theme change, taskbar restart, display/resolution change, taskbar auto-hide, fullscreen apps.
- FR9: Single instance (named mutex). Config at %APPDATA%/NetSpeedBar/config.toml, written by the context menu.
- FR10: Autostart through HKCU Run key (no scheduled task, no service).

### 1.6 Performance budgets (hard acceptance gates)

| Metric | Budget | How measured |
| --- | --- | --- |
| Average CPU, idle network | at most 0.1% of one core over 10 min | GetProcessTimes self-stats (--stats) and Task Manager Details |
| Average CPU, heavy transfer | at most 0.3% of one core | same, during a big download |
| Wakeups | 1 timer per second, plus OS events only | WPA context-switch count or Process Explorer delta |
| Private working set | at most 6 MB (GDI renderer) or 15 MB (Direct2D renderer) | Task Manager / Process Explorer |
| Heap allocations per tick | 0 in steady state | counting global allocator in a debug test |
| Binary size | at most 1.5 MB, stripped, ARM64 | file size |
| Time to first paint | at most 150 ms | --stats timestamp |
| Handles and GDI objects | flat over a 24 h soak | Process Explorer / Task Manager columns |
| Hidden or display off | timer killed, about 0 wakeups | WPA |

### 1.7 Open questions (defaults chosen, change if you disagree)

- Default units: bytes/s (KB/s, MB/s). Bits optional.
- Default layout: two lines, 11 to 12 px text at 100% scale, no background (transparent), text colour follows system theme.
- Default placement: left of the notification area. Multi-monitor secondary taskbars: v2.

## 2. Architecture

### 2.1 Decision: how a widget lives on the Windows 11 taskbar

| Option | Verdict |
| --- | --- |
| A. Child window of Shell\_TrayWnd via SetParent | Used by open-source tools such as TrafficMonitor on Win11. Clips and moves with the taskbar, but undocumented and can break with Windows updates. |
| B. Borderless top-most layered tool window drawn over the taskbar's free area | Uses documented APIs only. Needs z-order re-assertion because the taskbar also claims top-most. Default choice. |
| C. Windows 11 Widgets board | Rejected: not on the taskbar, needs MSIX and WinRT. |
| D. Deskband / toolbar | Rejected: removed in Windows 11. |
| E. Tray icon rendering the speed as a 16x16 icon | Fallback only: tiny, hidden in overflow, re-renders an icon every second. |

Phase 0 builds tiny prototypes of A and B on your actual Windows build and picks one in docs/spikes.md. The code keeps placement behind a trait so the choice is swappable.

### 2.2 Threads and loop

- One UI thread only: Win32 message loop, no async runtime, no worker threads.
- Sampling takes microseconds, so it runs inside the timer handler.
- Network change callbacks (NotifyIpInterfaceChange) arrive on an OS thread. They only call PostMessage to the window. All state is touched on the UI thread.

### 2.3 Data flow

WM\_TIMER (1 s) then sampler.tick() then rates then format into a stack buffer then compare with the previous text then, only if changed, render and UpdateLayeredWindow. If the text did not change, nothing is drawn.

### 2.4 Sampler (the core)

- Source: IP Helper API in iphlpapi: GetIfEntry2 / GetIfTable2 returning MIB\_IF\_ROW2 with 64-bit InOctets and OutOctets. No PDH, no WMI, no ETW, no admin.
- Cache the list of selected interface indexes. Re-enumerate with GetIfTable2 only when NotifyIpInterfaceChange fires (and as a slow safety rescan, for example every 60 s). Per tick, call GetIfEntry2 for the cached interfaces only.
- Auto filter on each row: OperStatus is up, not loopback, not tunnel, InterfaceAndOperStatusFlags.HardwareInterface is set, type is Wi-Fi (IF\_TYPE\_IEEE80211), Ethernet, or WWAN. Never count the same bytes twice.
- Pure logic lives in rate.rs with no Windows calls, so it is unit-testable: previous counters, current counters, elapsed time, then rates, with reset/wrap handling and optional smoothing (off by default).
- Time source: QueryPerformanceCounter (Instant::now in Rust).

### 2.5 Placement and taskbar awareness (taskbar.rs)

- Find Shell\_TrayWnd; read its rect and the notification area rect (TrayNotifyWnd) to compute the free rectangle. Verify in the spike that these windows still exist and have sane rects on your Windows build.
- Taskbar centred icons: avoid overlapping them. Default: anchor to the tray's left edge with a user offset. Stretch goal: read icon extents with UI Automation only when layout changes (never per tick).
- Re-assert position and z-order on events, not polling: SetWinEventHook for EVENT\_SYSTEM\_FOREGROUND and EVENT\_OBJECT\_LOCATIONCHANGE on the taskbar, WM\_DISPLAYCHANGE, WM\_DPICHANGED, WM\_SETTINGCHANGE.
- Register the TaskbarCreated message (RegisterWindowMessage) and re-create or re-attach when explorer restarts.
- Hide when the foreground window covers its whole monitor (fullscreen) or SHQueryUserNotificationState reports a fullscreen or presentation state. Handle auto-hide taskbar.

### 2.6 Rendering (render.rs)

- Layered window (WS\_EX\_LAYERED | WS\_EX\_TOOLWINDOW | WS\_EX\_NOACTIVATE | WS\_EX\_TOPMOST), updated with UpdateLayeredWindow and a premultiplied 32-bit DIB.
- Transparent background must still be hit-testable for the context menu and tooltip: use alpha 1/255 on background pixels instead of 0.
- Renderer trait with two implementations, chosen by a Phase 2 spike on memory, CPU and text quality:
  - Direct2D DC render target + DirectWrite (grayscale antialiasing, correct alpha). Recommended default.
  - Plain GDI text with an alpha fix-up. Lowest memory, slightly worse text on transparency.
- Text colour from the system theme (AppsUseLightTheme / SystemUsesLightTheme in HKCU), refreshed on WM\_SETTINGCHANGE (ImmersiveColorSet). Font: Segoe UI Variable Text, falling back to Segoe UI.
- Cache the renderer resources. Recreate only on DPI or theme change.

### 2.7 CPU and battery strategy (the main requirement)

- One 1 s timer. Prefer SetCoalescableTimer (with a tolerance such as 100 ms) so Windows can batch wakeups. Evaluate against plain SetTimer in the Phase 4 measurements.
- Opt into EcoQoS: SetProcessInformation(ProcessPowerThrottling) with PROCESS\_POWER\_THROTTLING\_EXECUTION\_SPEED, so a Snapdragon schedules it on the efficiency cores. Also set the priority class to BELOW\_NORMAL or IDLE.
- Pause rules, all event-driven: kill the timer when hidden (fullscreen), when the session is locked (WTSRegisterSessionNotification), when the display is off (RegisterPowerSettingNotification with GUID\_CONSOLE\_DISPLAY\_STATE), and during sleep. Reset baselines on resume so there is no spike.
- No animation, no per-frame rendering, no hover effects that redraw continuously.
- Zero allocations per tick: format into a fixed stack buffer, reuse the UTF-16 buffer, no String in the hot path.
- Small statics, no logging in release by default, no dependency that spawns threads.

## 3. Rust usage

### 3.1 What pure Rust means here

- All application code is Rust. No C, C++, C#, JavaScript, WebView, Electron or Tauri.
- The only non-Rust code is the Windows OS itself, called through the official windows crate bindings (generated from Microsoft metadata). This is the standard way to use Win32 from Rust.
- No GUI frameworks (egui, iced, winit, tauri). They add memory, threads and control loss over extended window styles.

### 3.2 Toolchain

- Install rustup for Windows ARM64 and the host triple aarch64-pc-windows-msvc. Check with: rustc -vV (the host line must say aarch64-pc-windows-msvc). If Antigravity runs under x64 emulation, make sure its terminal still uses the native ARM64 toolchain, or it will silently build x64.
- Install Visual Studio Build Tools (free) with the MSVC ARM64 build tools and the Windows 11 SDK. Later option: link with rust-lld to drop the Visual Studio dependency.
- Dev checks: cargo fmt, cargo clippy -D warnings, cargo test, cargo build --release.

### 3.3 Dependencies (keep it tiny)

- windows (official crate): enable only the features needed. Expect Win32\_Foundation, Win32\_Graphics\_Gdi, Win32\_Graphics\_Direct2D (+Common), Win32\_Graphics\_DirectWrite, Win32\_Graphics\_Dxgi\_Common, Win32\_UI\_WindowsAndMessaging, Win32\_UI\_HiDpi, Win32\_UI\_Shell, Win32\_UI\_Accessibility (only if UIA is used), Win32\_NetworkManagement\_IpHelper, Win32\_NetworkManagement\_Ndis, Win32\_System\_Threading, Win32\_System\_Registry, Win32\_System\_Power, Win32\_System\_RemoteDesktop, Win32\_System\_LibraryLoader, Win32\_System\_Com. Let compiler errors guide the exact feature list.
- Config: serde + toml, or a hand-written key=value parser if you want zero dependencies.
- Nothing else. No tokio, no async-std, no logging framework, no regex.

### 3.4 Release profile

```toml
[profile.release]
opt-level = "s"
lto = "fat"
codegen-units = 1
panic = "abort"
strip = true
```

Also: #\!\[windows\_subsystem = "windows"\] so no console window appears. Embed a manifest (per-monitor DPI v2, UTF-8 code page) using a build.rs linker argument such as /MANIFEST:EMBED with /MANIFESTINPUT, or call SetProcessDpiAwarenessContext at the very start of main.

### 3.5 Module layout

```
netspeedbar/
  Cargo.toml  build.rs  AGENTS.md  rust-toolchain.toml
  docs/  (prd.md, spikes.md, verification.md)
  src/
    main.rs       entry, single-instance mutex, message loop, CLI flags
    app.rs        App state and wiring (owned by the window, via GWLP_USERDATA)
    rate.rs       PURE: counters to rates, reset/wrap, smoothing   (unit tests)
    format.rs     PURE: human-readable speeds into a stack buffer  (unit tests)
    sampler.rs    IP Helper: enumeration, filtering, GetIfEntry2, change events
    window.rs     window class, styles, wndproc
    taskbar.rs    discovery, placement, z-order, fullscreen, restart handling
    render.rs     Renderer trait + Direct2D/DirectWrite and GDI backends
    menu.rs       context menu and tooltip
    config.rs     load/save, defaults, validation
    power.rs      EcoQoS, session and display notifications, timer policy
    autostart.rs  HKCU Run key
    util.rs       wide strings, RAII wrappers, error helpers
```

CLI flags for testability (no UI needed): --cli (print speeds to console once per second), --stats (log own CPU time and working set every minute), --render-test out.bmp (render the widget text off-screen into a BMP so the agent can inspect the image), --list-adapters.

### 3.6 Unsafe, errors and style

- \#\!\[deny(unsafe\_op\_in\_unsafe\_fn)\]. All unsafe is confined to window.rs, taskbar.rs, sampler.rs, render.rs, power.rs and util.rs, each block with a SAFETY comment.
- RAII wrappers for HANDLE, HDC, HBITMAP, HFONT, hooks and notification registrations, so every exit path cleans up.
- Pure logic (rate.rs, format.rs, config.rs, filter predicates) has no Windows types, so it is tested on any machine.
- Errors: a small error enum plus Result everywhere; no unwrap or expect outside tests. panic = abort, with a panic hook that writes a one-line crash file to %APPDATA%.
- The wndproc must never panic or unwind across the FFI boundary.

## 4. Implementation plan (phases)

Each prompt below is meant to be pasted into the Antigravity Agent Manager in Planning mode. Review the plan artifact first, then let it implement.

### Phase 0: Environment, scaffold and feasibility spikes

Tasks:

- Verify the toolchain (rustc -vV host is ARM64), create the cargo project, rust-toolchain.toml, release profile, AGENTS.md (section 6), docs/prd.md (this document).
- Spike A: tiny program that creates a window and SetParent-s it to Shell\_TrayWnd.
- Spike B: tiny program that creates a layered top-most tool window over the taskbar's free area.
- Record in docs/spikes.md: your Windows version/build number, whether TrayNotifyWnd exists with a sane rect, z-order behaviour when clicking the taskbar, Start menu and search flyouts, behaviour after killing explorer.exe. Decide A or B.

Exit criteria: cargo build --release produces an ARM64 binary (verified in Task Manager Details, Architecture column shows ARM64); spikes.md has a clear decision with evidence.

Prompt: 'Read AGENTS.md and docs/prd.md. Phase 0 only. Create the Cargo project and the two taskbar spikes as separate binaries under src/bin/. Do not write production code yet. Produce a plan artifact first. After building, write docs/spikes.md with a table of observations I will fill in manually after running them.'

### Phase 1: Core logic and console proof (no UI)

Tasks:

- rate.rs and format.rs with full unit tests (reset, wrap, first sample, long gap after sleep, unit boundaries 999/1000/1023/1024, rounding, bits vs bytes).
- sampler.rs: enumerate adapters with GetIfTable2, apply the Auto filter, poll with GetIfEntry2, subscribe to NotifyIpInterfaceChange (post a message or set a flag).
- main.rs flags: --cli and --list-adapters.

Exit criteria: cargo test passes; --cli shows values within 5% of Task Manager's Wi-Fi/Ethernet throughput during a large download; loopback traffic is ignored; toggling Wi-Fi off/on does not crash or spike.

Prompt: 'Phase 1 only. Implement rate.rs, format.rs, sampler.rs with a trait so the sampler can be faked in tests. Write unit tests first. Add --cli and --list-adapters. No windowing code. Run cargo test and clippy and show the output.'

### Phase 2: Window shell and renderer

Tasks:

- window.rs: layered, no-activate tool window, wndproc, RAII, DPI awareness.
- render.rs: Renderer trait, Direct2D+DirectWrite backend first, GDI backend second; theme colour detection; fixed-width layout from the widest string.
- --render-test out.bmp renders sample strings off-screen (for agent self-check).
- Show the window at a fixed test position with static text.

Exit criteria: crisp text at 100%, 150%, 200% scale; light and dark theme both legible; spike result recorded: working set and CPU for D2D vs GDI, choose one in docs/spikes.md.

Prompt: 'Phase 2 only. Implement window.rs and render.rs behind a Renderer trait with Direct2D/DirectWrite and GDI backends. Add --render-test that writes a BMP, then view the BMP and confirm the text is correct and anti-aliased on a transparent background. Report private working set of each backend.'

### Phase 3: Taskbar integration

Tasks:

- taskbar.rs using the Phase 0 decision: compute free rect, place, offset config, trait-based so A or B can be swapped.
- Event-driven re-assertion (WinEvent hooks), TaskbarCreated handling, WM\_DPICHANGED, WM\_DISPLAYCHANGE, fullscreen hide, auto-hide taskbar support.
- No timers or polling for placement.

Exit criteria: manual matrix in section 5.4 rows P1 to P12 pass; killing and restarting explorer.exe brings the widget back by itself.

Prompt: 'Phase 3 only. Implement taskbar.rs per docs/spikes.md decision. Placement must be event-driven with no polling. List every window message and hook you use and why. Build, run cargo clippy, then give me a manual test checklist for me to run on the taskbar.'

### Phase 4: Live data and low-power engineering

Tasks:

- Wire sampler to the 1 s timer and the render path with change-only redraw.
- power.rs: EcoQoS, priority class, SetCoalescableTimer evaluation, pause on hide, lock, display off and sleep; reset baselines on resume.
- --stats mode (CPU time, working set, wakeups, handle count, every minute).
- Zero-allocation tick, proven by a counting-allocator test.

Exit criteria: all budgets in 1.6 pass on your laptop with evidence recorded in docs/verification.md.

Prompt: 'Phase 4 only. Connect sampler to the UI with change-only redraw. Add power.rs with EcoQoS and event-driven pause/resume. Add a counting global allocator behind a test cfg that asserts zero allocations per tick. Add --stats. Report numbers; do not claim a budget is met without a measurement.'

### Phase 5: UX and settings

Tasks:

- menu.rs: context menu (units, layout, adapter Auto/specific, autostart, reload config, exit). Tooltip with adapter name and session totals.
- config.rs with validation and safe defaults; atomic save (write temp then rename); never crash on a corrupt file.
- autostart.rs (HKCU Run), single-instance mutex.

Exit criteria: all menu items work and persist; a corrupted config falls back to defaults; second launch exits quietly.

Prompt: 'Phase 5 only. Implement menu.rs, config.rs, autostart.rs and single-instance handling. Add unit tests for config parsing including corrupt and partial files.'

### Phase 6: Hardening and release

Tasks:

- Run the full verification plan (section 5), fix defects, 24 h soak.
- cargo clippy pedantic pass, cargo audit if you use external crates, deny warnings.
- Release build, zip with exe + README + LICENSE, SHA-256 checksum. Code signing optional (unsigned exe triggers SmartScreen on first run).
- Optional CI: a GitHub Actions Windows ARM64 runner if available for your repo type, running fmt, clippy, test, build.

Exit criteria: Definition of Done in 5.7 is fully ticked.

### Phase 7 (optional, after v1)

Sparkline on hover, per-adapter view, secondary-monitor taskbars, threshold colours, daily totals.

## 5. Verification plan

The agent can run cargo commands and inspect BMP output, but it cannot see your taskbar. So: automate everything that is pure logic or off-screen, and make UI and power checks a short manual checklist that you run after each phase.

### 5.1 Static checks (agent runs every phase)

- cargo fmt --check, cargo clippy --all-targets -- -D warnings, cargo test.
- cargo build --release and confirm it is ARM64: Task Manager Details (Architecture column) or dumpbin /headers (machine line AA64).
- Grep gate: no unwrap/expect outside tests, every unsafe block has a SAFETY comment.

### 5.2 Unit tests (pure logic)

- rate.rs: first sample gives 0; steady rate; counter decreases (reset) gives 0; 64-bit wrap; elapsed time of 0 or negative; long gap after sleep gives no spike; adapter appears or disappears between ticks.
- format.rs: 0, 1, 999, 1000, 1023, 1024, 1,048,575, 1,048,576, very large values, bits mode; no string allocation.
- filter predicate: table-driven fake adapters (Wi-Fi, Ethernet, WWAN up; loopback, tunnel, Hyper-V, down, virtual excluded).
- config.rs: defaults, partial file, corrupt file, unknown keys, out-of-range values.
- Allocation test: counting allocator reports 0 allocations across 1000 ticks with fake counters.

### 5.3 Accuracy tests (you run, about 10 minutes)

- A1: Compare --cli against Task Manager > Performance > Wi-Fi (or Ethernet) during a large download; within 5%.
- A2: Compare totals against Get-NetAdapterStatistics byte deltas over a 60 s window; within 1%.
- A3: Run iperf3 (or any local transfer to another machine on your LAN) and confirm the upload number.
- A4: Heavy loopback traffic (local server on 127.0.0.1) must not move the meter.
- A5: VPN connected: no double counting.
- A6: Wi-Fi off then on, airplane mode, Ethernet dongle plug and unplug, 5G on and off: no crash, no spike, correct adapter picked.
- A7: Sleep and resume, lock and unlock: first reading after resume is sane.

### 5.4 Manual UI and taskbar matrix

| ID | Scenario | Expected |
| --- | --- | --- |
| P1 | Scale 100, 125, 150, 200 percent | Crisp text, correct size, no clipping |
| P2 | Change scale while running | Re-layout without restart |
| P3 | Taskbar icons centred and left-aligned | No overlap with icons or tray |
| P4 | Dark and light theme, switch while running | Text colour follows |
| P5 | Click taskbar, open Start, Search, Quick Settings, Notification Center | Widget stays visible or correctly hidden behind flyouts, no flicker |
| P6 | Taskbar auto-hide on | Widget hides and shows with the taskbar |
| P7 | taskkill /f /im explorer.exe, then explorer returns | Widget recovers by itself |
| P8 | Fullscreen video and game | Widget hides, timer paused; returns on exit |
| P9 | Display resolution change, monitor plug/unplug | Re-placed correctly |
| P10 | Remote Desktop session | No crash, sane behaviour |
| P11 | Right-click menu and hover tooltip | Work in every state above |
| P12 | Windows build matrix: your current build, and one Insider or newer build if available | Same results, or documented differences |

### 5.5 Performance and power verification

- Build with --stats and run 10 min idle and 10 min under a large download. Record CPU time delta divided by wall time, private working set, handle count.
- Task Manager Details: add columns CPU, Memory (private working set), Handles, GDI objects, Power usage, Architecture. The process must show 0 percent CPU and Very low power usage.
- Windows Performance Recorder and Analyzer (WPR/WPA, ARM64 supported): record 60 s, check context switches/wakeups for the process (target about 1 per second) and that it runs on efficiency cores (EcoQoS).
- Compare battery drain: 30 min with the widget versus 30 min without, same workload; report the difference (expect indistinguishable).
- Pause check: when hidden by fullscreen, display off or locked, wakeups drop to about 0.

### 5.6 Soak and robustness

- 24 h run: handles, GDI objects and working set must be flat (no leak).
- 50 cycles of sleep/resume and 50 Wi-Fi toggles: no growth, no crash.
- Fuzz the config file by hand: empty, binary garbage, huge file, wrong types.
- Run with a standard (non-admin) user account.

### 5.7 Definition of Done (v1)

- [ ] Native ARM64 binary, pure Rust, no non-Rust code, no admin rights
- [ ] All budgets in 1.6 met with recorded evidence in docs/verification.md
- [ ] Unit tests green; clippy clean; zero allocations per tick proven
- [ ] Accuracy tests A1 to A7 pass
- [ ] Matrix P1 to P12 pass or have documented, accepted exceptions
- [ ] 24 h soak flat
- [ ] Unsigned release zip with checksum and README

### 5.8 Evidence rule for the agent

The agent must not state that a budget or test passes unless it pasted the measurement or command output that proves it. Anything that needs your eyes on the taskbar is marked 'NEEDS HUMAN CHECK' and handed to you as a checklist.

## 6. AGENTS.md (put in the repo root)

If your Antigravity version reads a different rules file location, copy the same content there (check its settings).

```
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
```

## 7. Risks and mitigations

| Risk | Impact | Mitigation |
| --- | --- | --- |
| Windows 11 taskbar internals change (undocumented windows and layout) | Widget misplaced or hidden after an update | Placement behind a trait, Phase 0 spike per build, fallback option E (tray icon), version note in README |
| Overlay loses the z-order fight with the taskbar | Flicker or hidden widget | Event-driven re-assertion, test flyouts in P5, option A as alternative |
| Wrong adapter counted (virtual, VPN, WSL) | Inflated numbers | HardwareInterface filter, A4 to A6 tests, adapter override in the menu |
| Direct2D memory over budget | Misses 6 MB goal | GDI backend behind the same trait, measured choice in Phase 2 |
| Agent builds x64 by mistake under emulation | Not native, slower, worse battery | AGENTS.md toolchain check, Architecture column check each phase |
| Agent cannot see the screen | Unverified UI claims | --render-test BMP, NEEDS HUMAN CHECK rule, manual matrix |
| Unsigned exe SmartScreen warning | Friction on first run | Documented; optional signing later |
| UI Automation for icon avoidance adds cost | CPU creep | Use only on layout-change events, never per tick; skip in v1 if not needed |
