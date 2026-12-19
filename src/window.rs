#![deny(unsafe_op_in_unsafe_fn)]

use std::cell::Cell;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{FILETIME, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{
    GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources, GetProcessHandleCount,
    GetProcessTimes,
};
use windows::Win32::UI::Controls::{NMHDR, NMTTDISPINFOW, TTN_GETDISPINFOW};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetMessageW,
    GetWindowLongPtrW, HCURSOR, HICON, IDC_ARROW, KillTimer, LoadCursorW, LoadIconW, MSG,
    PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND, PBT_POWERSETTINGCHANGE,
    PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetTimer, SetWindowLongPtrW,
    TranslateMessage, WM_CLOSE, WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_KEYDOWN,
    WM_LBUTTONUP, WM_NCDESTROY, WM_NOTIFY, WM_POWERBROADCAST, WM_RBUTTONUP, WM_SETTINGCHANGE,
    WM_TIMER, WM_WTSSESSION_CHANGE, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP, WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
};
use windows::core::{PCWSTR, w};

use crate::alerts::{AlertConfig, AlertEngine, AlertKind};
use crate::autostart;
use crate::config::{AppConfig, ConfigAdapter};
use crate::draw::{FlyoutView, style_uses_history_visual};
use crate::error::{AppError, Result};
use crate::flyout::FlyoutWindow;
use crate::format::{StackStr, UnitMode, format_arrow_speed};
use crate::history::{HistorySignature, ResourceHistory};
use crate::layout::LayoutMetrics;
use crate::license;
use crate::menu::{MenuAction, TooltipWindow, show_context_menu};
use crate::notifyicon::NotifyIcon;
use crate::power::{PowerWatcher, SAMPLE_TIMER_ID, parse_display_off_setting};
use crate::probe::{LatencyProbe, ProbeTarget};
use crate::quota::{self, UsageLedger};
use crate::rate::{AdapterRate, InterfaceSample, RateTracker};
use crate::render::{Renderer, TaskbarTheme, present_dib, read_taskbar_theme};
use crate::resources::{
    CpuTracker, DiskTracker, DisplayMode, LatencyView, ResourceSnapshot, SessionStats, UsageView,
};
use crate::sampler::{AdapterSampler, AdapterSelection, WM_APP_NET_CHANGE};
use crate::sys_sampler::SystemSampler;
use crate::taskbar::{
    LayeredTaskbarPlacer, TaskbarPlacer, WM_APP_TASKBAR_EVENT, clear_pending_taskbar_event,
    is_foreground_shell_flyout,
};
use crate::theme::{StyleOptions, StyleTheme};

const STATS_TIMER_ID: usize = 2;

thread_local! {
    static TASKBAR_CREATED_MSG: Cell<u32> = const { Cell::new(0) };
}

pub fn selection_from_config(adapter: &ConfigAdapter) -> AdapterSelection {
    match adapter {
        ConfigAdapter::Auto => AdapterSelection::Auto,
        ConfigAdapter::Index(idx) => AdapterSelection::InterfaceIndex(*idx),
        ConfigAdapter::Luid(luid) => AdapterSelection::Luid(*luid),
        ConfigAdapter::Name(name) => AdapterSelection::Name(name.clone()),
    }
}

pub struct MeterCore {
    tracker: RateTracker,
    cpu_tracker: CpuTracker,
    disk_tracker: DiskTracker,
    samples_buf: Vec<InterfaceSample>,
    history: ResourceHistory,
    unit: UnitMode,
    snapshot: ResourceSnapshot,
    last_up: StackStr<32>,
    last_down: StackStr<32>,
    session_start: Instant,
    peak_down_bps: f64,
    peak_up_bps: f64,
    peak_total_bps: f64,
    animate: bool,
}

impl MeterCore {
    pub fn new(unit: UnitMode, smoothing: f64) -> Self {
        Self {
            tracker: RateTracker::new(smoothing),
            cpu_tracker: CpuTracker::new(),
            disk_tracker: DiskTracker::new(),
            samples_buf: Vec::with_capacity(16),
            history: ResourceHistory::new(),
            unit,
            snapshot: ResourceSnapshot::default(),
            last_up: format_arrow_speed("↑", 0.0, unit),
            last_down: format_arrow_speed("↓", 0.0, unit),
            session_start: Instant::now(),
            peak_down_bps: 0.0,
            peak_up_bps: 0.0,
            peak_total_bps: 0.0,
            animate: true,
        }
    }

    pub fn set_unit(&mut self, unit: UnitMode) {
        self.unit = unit;
        self.last_up = format_arrow_speed("↑", self.snapshot.net_up_bps, unit);
        self.last_down = format_arrow_speed("↓", self.snapshot.net_down_bps, unit);
    }

    pub fn set_smoothing(&mut self, smoothing: f64) {
        self.tracker.set_smoothing(smoothing);
    }

    pub fn set_animate(&mut self, animate: bool) {
        self.animate = animate;
    }

    /// Resets session-cumulative network totals, peaks, and elapsed time.
    pub fn reset_session_stats(&mut self) {
        self.session_start = Instant::now();
        self.peak_down_bps = 0.0;
        self.peak_up_bps = 0.0;
        self.peak_total_bps = 0.0;
        self.tracker.reset_session_totals();
        self.snapshot.net_total_in_bytes = 0;
        self.snapshot.net_total_out_bytes = 0;
    }

    pub fn session_stats(&self) -> SessionStats {
        let elapsed = self.session_start.elapsed().as_secs_f64();
        SessionStats {
            elapsed_secs: elapsed,
            avg_down_bps: if elapsed > 0.0 {
                self.snapshot.net_total_in_bytes as f64 / elapsed
            } else {
                0.0
            },
            avg_up_bps: if elapsed > 0.0 {
                self.snapshot.net_total_out_bytes as f64 / elapsed
            } else {
                0.0
            },
            peak_down_bps: self.peak_down_bps,
            peak_up_bps: self.peak_up_bps,
            peak_total_bps: self.peak_total_bps,
            total_in_bytes: self.snapshot.net_total_in_bytes,
            total_out_bytes: self.snapshot.net_total_out_bytes,
        }
    }

    pub fn adapter_rates(&self) -> &[AdapterRate] {
        self.tracker.adapter_rates()
    }

    /// Per-adapter byte deltas `(luid, in, out)` from the last `tick` —
    /// consumed by the v2.3 quota ledger.
    pub fn adapter_deltas(&self) -> &[(u64, u64, u64)] {
        self.tracker.adapter_deltas()
    }

    pub fn reset_baselines(&mut self) {
        self.tracker.reset_baselines();
        self.cpu_tracker.reset();
        self.disk_tracker.reset();
        self.snapshot.net_up_bps = 0.0;
        self.snapshot.net_down_bps = 0.0;
    }

    #[allow(dead_code)]
    pub fn up_str(&self) -> &str {
        self.last_up.as_str()
    }

    #[allow(dead_code)]
    pub fn down_str(&self) -> &str {
        self.last_down.as_str()
    }

    pub const fn snapshot(&self) -> &ResourceSnapshot {
        &self.snapshot
    }

    pub const fn history(&self) -> &ResourceHistory {
        &self.history
    }

    /// Samples network + CPU + RAM + Disk into zero-allocation buffers and updates history.
    /// Returns `true` if any visible metric changed.
    pub fn tick<S: AdapterSampler, Y: SystemSampler>(
        &mut self,
        sampler: &mut S,
        sys_sampler: &mut Y,
        elapsed: Duration,
    ) -> Result<bool> {
        sampler.sample(&mut self.samples_buf)?;
        let net = self.tracker.update(&self.samples_buf, elapsed);
        let cpu = self.cpu_tracker.update(sys_sampler.sample_cpu());
        let mem = sys_sampler.sample_memory();
        let disk = self
            .disk_tracker
            .update(sys_sampler.sample_disk(), elapsed.as_secs_f64());

        self.peak_down_bps = self.peak_down_bps.max(net.down_bps);
        self.peak_up_bps = self.peak_up_bps.max(net.up_bps);
        self.peak_total_bps = self.peak_total_bps.max(net.down_bps + net.up_bps);

        let prev_cpu_i = self.snapshot.cpu_pct.round() as i32;
        let prev_mem_i = self.snapshot.memory.used_pct.round() as i32;
        let prev_dsk_i = self.snapshot.disk.activity_pct.round() as i32;

        let link_up = sampler.selected_adapters().iter().any(|a| a.oper_status_up);

        self.snapshot = ResourceSnapshot {
            cpu_pct: cpu.total_pct,
            cpu_user_pct: cpu.user_pct,
            cpu_system_pct: cpu.system_pct,
            memory: mem,
            disk,
            net_up_bps: net.up_bps,
            net_down_bps: net.down_bps,
            net_total_in_bytes: net.total_in_bytes,
            net_total_out_bytes: net.total_out_bytes,
            net_link_up: link_up,
        };

        if self.animate {
            self.history.push_sample(
                cpu.total_pct,
                cpu.user_pct,
                cpu.system_pct,
                mem.used_pct,
                disk.activity_pct,
                net.down_bps,
                net.up_bps,
            );
        }

        let up = format_arrow_speed("↑", net.up_bps, self.unit);
        let down = format_arrow_speed("↓", net.down_bps, self.unit);

        let text_changed = up != self.last_up || down != self.last_down;
        if text_changed {
            self.last_up = up;
            self.last_down = down;
        }
        let metrics_changed = (cpu.total_pct.round() as i32) != prev_cpu_i
            || (mem.used_pct.round() as i32) != prev_mem_i
            || (disk.activity_pct.round() as i32) != prev_dsk_i;

        Ok(text_changed || metrics_changed)
    }
}

pub struct StatsConfig {
    pub enabled: bool,
    pub interval_secs: u32,
    pub max_reports: Option<u32>,
}

struct StatsTracker {
    enabled: bool,
    start_wall: Instant,
    last_wall: Instant,
    last_cpu_100ns: u64,
    reports_emitted: u32,
    max_reports: Option<u32>,
}

fn filetime_to_u64(ft: FILETIME) -> u64 {
    (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)
}

fn read_process_cpu_100ns() -> u64 {
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: Querying process CPU times for current process into valid FILETIME pointers.
    if unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    }
    .is_ok()
    {
        filetime_to_u64(kernel).saturating_add(filetime_to_u64(user))
    } else {
        0
    }
}

impl StatsTracker {
    fn new(start_wall: Instant, cfg: &StatsConfig) -> Self {
        Self {
            enabled: cfg.enabled,
            start_wall,
            last_wall: start_wall,
            last_cpu_100ns: read_process_cpu_100ns(),
            reports_emitted: 0,
            max_reports: cfg.max_reports,
        }
    }

    fn log_first_paint(&self) {
        if self.enabled {
            let ms = self.start_wall.elapsed().as_secs_f64() * 1000.0;
            println!("[stats] time_to_first_paint_ms={ms:.2}");
        }
    }

    fn log_sample(&mut self) -> bool {
        if !self.enabled {
            return false;
        }
        let now = Instant::now();
        let wall_secs = now.duration_since(self.last_wall).as_secs_f64().max(1e-6);
        self.last_wall = now;

        let cpu_now = read_process_cpu_100ns();
        let cpu_delta_secs = (cpu_now.saturating_sub(self.last_cpu_100ns) as f64) * 1e-7;
        self.last_cpu_100ns = cpu_now;
        let cpu_pct = (cpu_delta_secs / wall_secs) * 100.0;

        let mut pmc = PROCESS_MEMORY_COUNTERS_EX::default();
        // SAFETY: Current process pseudo-handle and properly sized PROCESS_MEMORY_COUNTERS_EX.
        let _ = unsafe {
            GetProcessMemoryInfo(
                GetCurrentProcess(),
                std::ptr::from_mut::<PROCESS_MEMORY_COUNTERS_EX>(&mut pmc)
                    .cast::<PROCESS_MEMORY_COUNTERS>(),
                std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            )
        };
        let mut handles: u32 = 0;
        // SAFETY: Valid current process pseudo-handle and u32 out pointer.
        let _ = unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut handles) };
        // SAFETY: Valid current process pseudo-handle and GR_* resource flags.
        let gdi_objs = unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) };
        // SAFETY: Same as above.
        let user_objs = unsafe { GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS) };

        println!(
            "[stats] elapsed_s={:.1} cpu_pct={:.4}% cpu_ms={:.3} ws_kb={} private_kb={} handles={} gdi={} user={}",
            self.start_wall.elapsed().as_secs_f64(),
            cpu_pct,
            cpu_delta_secs * 1000.0,
            pmc.WorkingSetSize / 1024,
            pmc.PrivateUsage / 1024,
            handles,
            gdi_objs,
            user_objs
        );

        self.reports_emitted += 1;
        if let Some(limit) = self.max_reports {
            return self.reports_emitted >= limit;
        }
        false
    }
}

/// Allocation-free fingerprint of every input that can change taskbar-strip pixels.
/// History is only captured for styles/modes whose strip visual consumes it.
#[derive(Clone, Copy, PartialEq)]
struct StripFrameKey {
    metrics: LayoutMetrics,
    light: bool,
    style: StyleTheme,
    mode: DisplayMode,
    units: UnitMode,
    options: StyleOptions,
    snap: ResourceSnapshot,
    history: Option<HistorySignature>,
}

impl StripFrameKey {
    #[allow(clippy::too_many_arguments)]
    fn current(
        metrics: LayoutMetrics,
        theme: TaskbarTheme,
        style: StyleTheme,
        mode: DisplayMode,
        units: UnitMode,
        options: StyleOptions,
        animate: bool,
        snap: &ResourceSnapshot,
        history: &ResourceHistory,
    ) -> Self {
        Self {
            metrics,
            light: theme.is_light(),
            style,
            mode,
            units,
            options,
            snap: *snap,
            history: if animate && style_uses_history_visual(style, mode) {
                Some(history.signature())
            } else {
                None
            },
        }
    }
}

struct WindowState<S: AdapterSampler, Y: SystemSampler> {
    renderer: Box<dyn Renderer>,
    placer: Box<dyn TaskbarPlacer>,
    sampler: S,
    sys_sampler: Y,
    core: MeterCore,
    power: PowerWatcher,
    stats: StatsTracker,
    tooltip: Option<TooltipWindow>,
    flyout: Option<FlyoutWindow>,
    /// v2.3 Pro features (all gated by `license::current_tier()`).
    quota: UsageLedger,
    quota_path: Option<PathBuf>,
    quota_save_countdown: u32,
    alert_engine: AlertEngine,
    probe: Option<LatencyProbe>,
    probe_cfg_key: Option<(ProbeTarget, u32)>,
    usage_view: UsageView,
    usage_view_at: Instant,
    latency_view: LatencyView,
    latency_view_at: Instant,
    notify: Option<NotifyIcon>,
    cfg: AppConfig,
    config_path: Option<PathBuf>,
    theme: TaskbarTheme,
    metrics: LayoutMetrics,
    widget_width: i32,
    widget_height: i32,
    last_presented_pos: Option<POINT>,
    last_strip_key: Option<StripFrameKey>,
    last_tick: Instant,
}

impl<S: AdapterSampler, Y: SystemSampler> WindowState<S, Y> {
    fn strip_frame_key(&self) -> StripFrameKey {
        StripFrameKey::current(
            self.metrics,
            self.theme,
            self.cfg.style,
            self.cfg.display_mode,
            self.cfg.units,
            self.effective_options(),
            self.cfg.animate,
            self.core.snapshot(),
            self.core.history(),
        )
    }

    /// Whether a Pro license is active (cached `OnceLock` read — cheap).
    fn pro() -> bool {
        license::current_tier().is_pro()
    }

    /// Style options with Pro-gated flags applied.
    fn effective_options(&self) -> StyleOptions {
        let mut o = self.cfg.style_options();
        o.show_link = o.show_link && Self::pro();
        o
    }

    /// Taskbar monitor index actually used (Free tier is pinned to primary).
    fn effective_monitor_index(&self) -> usize {
        if Self::pro() {
            self.cfg.monitor_index as usize
        } else {
            0
        }
    }

    fn redraw_only(&mut self, hwnd: HWND, pos: POINT) -> Result<()> {
        let key = self.strip_frame_key();
        let surface = self.renderer.render(
            self.metrics,
            self.theme,
            self.cfg.style,
            self.cfg.display_mode,
            self.cfg.units,
            self.effective_options(),
            self.core.snapshot(),
            self.core.history(),
        )?;
        present_dib(hwnd, pos, surface)?;
        self.last_strip_key = Some(key);
        Ok(())
    }

    fn sync_and_render(
        &mut self,
        hwnd: HWND,
        force_render: bool,
        force_zorder: bool,
    ) -> Result<()> {
        let mut snap = self.placer.query_state(
            self.widget_width,
            self.cfg.two_lines,
            self.cfg.offset_dip,
            self.cfg.position,
        );

        let resumed = self.power.set_hidden(!snap.placement.visible);
        if resumed {
            self.core.reset_baselines();
            self.last_tick = Instant::now();
        }

        let metrics_changed = snap.metrics != self.metrics;
        let (measured_w, measured_h) =
            self.renderer
                .measure_size(snap.metrics, self.cfg.style, self.cfg.display_mode)?;
        let size_changed = measured_w != self.widget_width || measured_h != self.widget_height;
        if metrics_changed || size_changed {
            self.metrics = snap.metrics;
            self.widget_width = measured_w;
            self.widget_height = measured_h;
            snap = self.placer.query_state(
                self.widget_width,
                self.cfg.two_lines,
                self.cfg.offset_dip,
                self.cfg.position,
            );
        }

        if !snap.placement.visible {
            if let Some(ref mut flyout) = self.flyout {
                flyout.hide();
            }
            self.placer.apply_placement(
                hwnd,
                snap.placement,
                self.widget_width,
                self.widget_height,
                false,
            );
            return Ok(());
        }

        let target_pt = POINT {
            x: snap.placement.x,
            y: snap.placement.y,
        };
        let pos_changed = self.last_presented_pos != Some(target_pt);
        let frame_key = self.strip_frame_key();
        let frame_changed = self.last_strip_key != Some(frame_key);

        if force_render || metrics_changed || size_changed || pos_changed || frame_changed {
            let surface = self.renderer.render(
                self.metrics,
                self.theme,
                self.cfg.style,
                self.cfg.display_mode,
                self.cfg.units,
                self.effective_options(),
                self.core.snapshot(),
                self.core.history(),
            )?;
            present_dib(hwnd, target_pt, surface)?;
            self.last_presented_pos = Some(target_pt);
            self.last_strip_key = Some(frame_key);
        }

        self.placer.apply_placement(
            hwnd,
            snap.placement,
            self.widget_width,
            self.widget_height,
            force_zorder,
        );

        let flyout_view = FlyoutView {
            snap: self.core.snapshot(),
            history: self.core.history(),
            session: self.core.session_stats(),
            adapters: self.sampler.selected_adapters(),
            rates: self.core.adapter_rates(),
            options: self.effective_options(),
            usage: (Self::pro() && self.cfg.quota_enabled).then_some(&self.usage_view),
            latency: (Self::pro() && self.cfg.latency_enabled && self.probe.is_some())
                .then_some(&self.latency_view),
        };
        if let Some(ref mut flyout) = self.flyout {
            let _ = flyout.refresh_if_visible(
                self.metrics.dpi,
                self.theme,
                self.cfg.style,
                self.cfg.units,
                &flyout_view,
            );
        }
        Ok(())
    }

    fn save_config(&self) {
        if let Some(ref path) = self.config_path {
            let _ = self.cfg.save_atomic_to_path(path);
        }
    }

    fn apply_config(&mut self, hwnd: HWND, mut new_cfg: AppConfig) {
        // Free tier: clamp Pro styles to the Free fallback before anything
        // compares or renders `style`.
        if !Self::pro() {
            new_cfg.style = new_cfg.style.free_fallback();
        }
        let adapter_changed = new_cfg.adapter != self.cfg.adapter;
        let units_changed = new_cfg.units != self.cfg.units;
        let refresh_changed = new_cfg.refresh_ms != self.cfg.refresh_ms;
        let monitor_changed = new_cfg.monitor_index != self.cfg.monitor_index;
        let layout_changed = new_cfg.two_lines != self.cfg.two_lines
            || new_cfg.offset_dip != self.cfg.offset_dip
            || new_cfg.position != self.cfg.position
            || new_cfg.style != self.cfg.style
            || new_cfg.display_mode != self.cfg.display_mode;

        self.cfg = new_cfg;
        if monitor_changed {
            // Re-target placement at the selected taskbar (0 = primary).
            // Out-of-range indices fall back to primary inside the placer;
            // Free tier is always pinned to primary.
            self.placer
                .set_monitor_index(self.effective_monitor_index());
        }
        self.alert_engine.set_config(AlertConfig {
            enabled: self.cfg.alert_enabled,
            down_mbps: self.cfg.alert_down_mbps,
            up_mbps: self.cfg.alert_up_mbps,
            link_down_secs: self.cfg.alert_link_down_secs,
        });
        // Rebuild the latency probe only when its effective config changed.
        let probe_key = if self.cfg.latency_enabled {
            ProbeTarget::parse(&self.cfg.latency_target)
                .ok()
                .map(|t| (t, self.cfg.latency_interval_ms))
        } else {
            None
        };
        if probe_key != self.probe_cfg_key {
            self.probe =
                probe_key.map(|(t, ms)| LatencyProbe::new(t, Duration::from_millis(u64::from(ms))));
            self.probe_cfg_key = probe_key;
            self.latency_view = LatencyView::default();
        }
        self.core.set_smoothing(self.cfg.smoothing);
        self.core.set_animate(self.cfg.animate);
        if refresh_changed {
            self.power.set_interval_ms(self.cfg.refresh_ms);
            self.last_tick = Instant::now();
        }

        if units_changed {
            self.core.set_unit(self.cfg.units);
        }
        if adapter_changed {
            let _ = self
                .sampler
                .set_selection(selection_from_config(&self.cfg.adapter));
            self.core.reset_baselines();
            self.last_tick = Instant::now();
        }
        if layout_changed || units_changed || monitor_changed {
            self.last_presented_pos = None;
        }
        let _ = self.sync_and_render(hwnd, true, true);
    }

    fn toggle_flyout(&mut self, hwnd: HWND) {
        let view = FlyoutView {
            snap: self.core.snapshot(),
            history: self.core.history(),
            session: self.core.session_stats(),
            adapters: self.sampler.selected_adapters(),
            rates: self.core.adapter_rates(),
            options: self.effective_options(),
            usage: (Self::pro() && self.cfg.quota_enabled).then_some(&self.usage_view),
            latency: (Self::pro() && self.cfg.latency_enabled && self.probe.is_some())
                .then_some(&self.latency_view),
        };
        if let Some(ref mut flyout) = self.flyout {
            let _ = flyout.toggle(
                hwnd,
                self.metrics.dpi,
                self.theme,
                self.cfg.style,
                self.cfg.units,
                &view,
            );
        }
    }

    fn handle_context_menu(&mut self, hwnd: HWND) {
        let adapters = self.sampler.list_all_adapters().unwrap_or_default();
        let autostart_on = autostart::is_enabled();
        let taskbar_count = crate::taskbar::taskbar_count();
        let pro = Self::pro();
        let Some(action) =
            show_context_menu(hwnd, &self.cfg, &adapters, autostart_on, taskbar_count, pro)
        else {
            return;
        };

        match action {
            MenuAction::ToggleFlyout => {
                self.toggle_flyout(hwnd);
            }
            MenuAction::SetStyle(style) => {
                if !pro && !style.is_free() {
                    self.notify_pro_required();
                    return;
                }
                let mut next = self.cfg.clone();
                next.style = style;
                self.apply_config(hwnd, next);
                self.save_config();
            }
            MenuAction::SetDisplayMode(mode) => {
                let mut next = self.cfg.clone();
                next.display_mode = mode;
                self.apply_config(hwnd, next);
                self.save_config();
            }
            MenuAction::SetAnchor(anchor) => {
                let mut next = self.cfg.clone();
                next.position = anchor;
                self.apply_config(hwnd, next);
                self.save_config();
            }
            MenuAction::SetUnits(unit) => {
                let mut next = self.cfg.clone();
                next.units = unit;
                self.apply_config(hwnd, next);
                self.save_config();
            }
            MenuAction::SetTwoLines(two_lines) => {
                let mut next = self.cfg.clone();
                next.two_lines = two_lines;
                self.apply_config(hwnd, next);
                self.save_config();
            }
            MenuAction::SetOffset(offset_dip) => {
                let mut next = self.cfg.clone();
                next.offset_dip = offset_dip.clamp(0, 200);
                self.apply_config(hwnd, next);
                self.save_config();
            }
            MenuAction::SetAdapter(adapter) => {
                let mut next = self.cfg.clone();
                next.adapter = adapter;
                self.apply_config(hwnd, next);
                self.save_config();
            }
            MenuAction::ResetSessionStats => {
                self.core.reset_session_stats();
                self.last_strip_key = None;
                let _ = self.sync_and_render(hwnd, true, false);
            }
            MenuAction::SetRefreshMs(ms) => {
                let mut next = self.cfg.clone();
                next.refresh_ms = ms.clamp(250, 10_000);
                self.apply_config(hwnd, next);
                self.save_config();
            }
            MenuAction::ToggleAnimate => {
                let mut next = self.cfg.clone();
                next.animate = !next.animate;
                self.apply_config(hwnd, next);
                self.save_config();
            }
            MenuAction::ToggleShowCpu => {
                let mut next = self.cfg.clone();
                next.show_cpu = !next.show_cpu;
                self.apply_config(hwnd, next);
                self.save_config();
            }
            MenuAction::ToggleShowRam => {
                let mut next = self.cfg.clone();
                next.show_ram = !next.show_ram;
                self.apply_config(hwnd, next);
                self.save_config();
            }
            MenuAction::ToggleShowDisk => {
                let mut next = self.cfg.clone();
                next.show_disk = !next.show_disk;
                self.apply_config(hwnd, next);
                self.save_config();
            }
            MenuAction::SetMonitorIndex(idx) => {
                if !pro && idx > 0 {
                    self.notify_pro_required();
                    return;
                }
                let mut next = self.cfg.clone();
                next.monitor_index = idx.min(15);
                self.apply_config(hwnd, next);
                self.save_config();
            }
            MenuAction::ToggleQuota => {
                if !pro && !self.cfg.quota_enabled {
                    self.notify_pro_required();
                    return;
                }
                let mut next = self.cfg.clone();
                next.quota_enabled = !next.quota_enabled;
                self.apply_config(hwnd, next);
                self.save_config();
            }
            MenuAction::ToggleLinkStatus => {
                if !pro && !self.cfg.show_link_status {
                    self.notify_pro_required();
                    return;
                }
                let mut next = self.cfg.clone();
                next.show_link_status = !next.show_link_status;
                self.apply_config(hwnd, next);
                self.save_config();
            }
            MenuAction::ToggleAlerts => {
                if !pro && !self.cfg.alert_enabled {
                    self.notify_pro_required();
                    return;
                }
                let mut next = self.cfg.clone();
                next.alert_enabled = !next.alert_enabled;
                self.apply_config(hwnd, next);
                self.save_config();
            }
            MenuAction::ToggleLatency => {
                if !pro && !self.cfg.latency_enabled {
                    self.notify_pro_required();
                    return;
                }
                let mut next = self.cfg.clone();
                next.latency_enabled = !next.latency_enabled;
                self.apply_config(hwnd, next);
                self.save_config();
            }
            MenuAction::OpenLicenseDir => {
                if let Some(dir) = AppConfig::default_path()
                    .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
                {
                    let _ = std::process::Command::new("explorer.exe").arg(dir).spawn();
                }
            }
            MenuAction::ToggleAutostart => {
                let _ = autostart::set_enabled(!autostart_on);
            }
            MenuAction::ReloadConfig => {
                if let Some(ref path) = self.config_path {
                    let loaded = AppConfig::load_from_path(path);
                    self.apply_config(hwnd, loaded);
                }
            }
            MenuAction::Exit => {
                // SAFETY: Destroying own window triggers clean complete shutdown via WM_DESTROY -> PostQuitMessage(0).
                let _ = unsafe { DestroyWindow(hwnd) };
            }
        }
    }

    fn on_sample_timer(&mut self, hwnd: HWND) {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_tick);
        self.last_tick = now;

        let _changed = self
            .core
            .tick(&mut self.sampler, &mut self.sys_sampler, elapsed)
            .unwrap_or(false);
        self.tick_v23_features(now);
        let frame_key = self.strip_frame_key();

        if self.last_strip_key != Some(frame_key) {
            if let Some(pos) = self.last_presented_pos {
                let _ = self.redraw_only(hwnd, pos);
            } else {
                let _ = self.sync_and_render(hwnd, true, false);
            }
        }

        let flyout_view = FlyoutView {
            snap: self.core.snapshot(),
            history: self.core.history(),
            session: self.core.session_stats(),
            adapters: self.sampler.selected_adapters(),
            rates: self.core.adapter_rates(),
            options: self.effective_options(),
            usage: (Self::pro() && self.cfg.quota_enabled).then_some(&self.usage_view),
            latency: (Self::pro() && self.cfg.latency_enabled && self.probe.is_some())
                .then_some(&self.latency_view),
        };
        if let Some(ref mut flyout) = self.flyout {
            let _ = flyout.refresh_if_visible(
                self.metrics.dpi,
                self.theme,
                self.cfg.style,
                self.cfg.units,
                &flyout_view,
            );
        }
    }

    /// v2.3 Pro feature tick: quota accounting, threshold alerts, latency
    /// probe sampling, and ~1 Hz view refreshes. No-ops on the Free tier.
    fn tick_v23_features(&mut self, now: Instant) {
        if !Self::pro() {
            return;
        }
        let (down_bps, up_bps, link_up) = {
            let s = self.core.snapshot();
            (s.net_down_bps, s.net_up_bps, s.net_link_up)
        };

        if self.cfg.quota_enabled {
            let unix = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let period = quota::period_from_unix(unix);
            self.quota.rollover_check(period);
            for &(luid, din, dout) in self.core.adapter_deltas() {
                let idx = self
                    .sampler
                    .selected_adapters()
                    .iter()
                    .find(|a| a.luid == luid)
                    .map_or(0, |a| a.index);
                self.quota.record(idx, din, dout, period);
            }
            self.quota_save_countdown += 1;
            if self.quota_save_countdown >= 60 {
                self.quota_save_countdown = 0;
                if let Some(ref p) = self.quota_path {
                    let _ = self.quota.save(p);
                }
            }
            if now.duration_since(self.usage_view_at) >= Duration::from_secs(1) {
                self.usage_view_at = now;
                self.quota.fill_usage_view(&mut self.usage_view);
            }
        }

        if let Some(kind) = self.alert_engine.tick(down_bps, up_bps, link_up, now) {
            self.fire_alert(kind);
        }

        if self.cfg.latency_enabled && self.probe.is_some() {
            if let Some(p) = &mut self.probe
                && p.should_sample(now)
            {
                p.sample();
            }
            if now.duration_since(self.latency_view_at) >= Duration::from_millis(500) {
                self.latency_view_at = now;
                self.fill_latency_view();
            }
        }
    }

    fn fill_latency_view(&mut self) {
        let Some(p) = &self.probe else {
            self.latency_view = LatencyView::default();
            return;
        };
        let n = p.history_len().min(crate::resources::LATENCY_HISTORY_LEN);
        let mut v = LatencyView {
            rtt_ms: p.latest_ms(),
            ..Default::default()
        };
        for (i, slot) in v.history.iter_mut().enumerate().take(n) {
            *slot = p.history_ms(i);
        }
        v.len = n;
        self.latency_view = v;
    }

    fn fire_alert(&mut self, kind: AlertKind) {
        let Some(ref n) = self.notify else {
            return;
        };
        match kind {
            AlertKind::SpeedDown => {
                n.balloon_info(
                    "NetSpeedBar",
                    "Download speed exceeded your alert threshold.",
                );
            }
            AlertKind::SpeedUp => {
                n.balloon_info("NetSpeedBar", "Upload speed exceeded your alert threshold.");
            }
            AlertKind::LinkDown => {
                n.balloon_warning("NetSpeedBar", "Network adapter link is down.");
            }
            AlertKind::LinkRestored => {
                n.balloon_info("NetSpeedBar", "Network link restored.");
            }
        }
    }

    /// Balloon shown when a Free-tier user picks a Pro-gated menu item.
    fn notify_pro_required(&self) {
        if let Some(ref n) = self.notify {
            n.balloon_info(
                "NetSpeedBar Pro",
                "This feature requires a Pro license. See the Pro Features menu.",
            );
        }
    }
}

unsafe extern "system" fn wndproc<S: AdapterSampler, Y: SystemSampler>(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let created_msg = TASKBAR_CREATED_MSG.get();
    if created_msg != 0 && msg == created_msg {
        // SAFETY: Reading WindowState pointer stored via SetWindowLongPtrW on the UI thread.
        let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowState<S, Y>;
        if !ptr.is_null() {
            // SAFETY: `ptr` stays valid on the UI thread until WM_NCDESTROY.
            let state = unsafe { &mut *ptr };
            state.placer.on_taskbar_created(hwnd);
            state.last_presented_pos = None;
            let _ = state.sync_and_render(hwnd, true, true);
        }
        return LRESULT(0);
    }

    match msg {
        WM_TIMER => {
            // SAFETY: Reading WindowState pointer stored via SetWindowLongPtrW on the UI thread.
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowState<S, Y>;
            if !ptr.is_null() {
                // SAFETY: `ptr` stays valid on the UI thread until WM_NCDESTROY.
                let state = unsafe { &mut *ptr };
                if wparam.0 == SAMPLE_TIMER_ID {
                    state.on_sample_timer(hwnd);
                } else if wparam.0 == STATS_TIMER_ID && state.stats.log_sample() {
                    // SAFETY: `--stats-count` reached; destroying window cleanly.
                    let _ = unsafe { DestroyWindow(hwnd) };
                }
            }
            LRESULT(0)
        }
        WM_NOTIFY => {
            if lparam.0 != 0 {
                // SAFETY: Valid `lparam` points to NMHDR for WM_NOTIFY.
                let hdr = unsafe { &*(lparam.0 as *const NMHDR) };
                if hdr.code == TTN_GETDISPINFOW {
                    // SAFETY: Reading WindowState pointer on UI thread.
                    let ptr =
                        unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowState<S, Y>;
                    if !ptr.is_null() {
                        // SAFETY: `ptr` stays valid until WM_NCDESTROY.
                        let state = unsafe { &mut *ptr };
                        if let Some(ref mut tt) = state.tooltip {
                            // SAFETY: `lparam` is NMTTDISPINFOW when `hdr.code == TTN_GETDISPINFOW`.
                            let disp = unsafe { &mut *(lparam.0 as *mut NMTTDISPINFOW) };
                            tt.populate_dispinfo(
                                disp,
                                state.sampler.selected_adapters(),
                                state.core.adapter_rates(),
                                state.core.snapshot(),
                                &state.core.session_stats(),
                                state.cfg.style,
                            );
                        }
                    }
                    return LRESULT(0);
                }
            }
            // SAFETY: Default handling for other WM_NOTIFY notifications.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_APP_NET_CHANGE => {
            // SAFETY: Reading WindowState pointer stored via SetWindowLongPtrW on the UI thread.
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowState<S, Y>;
            if !ptr.is_null() {
                // SAFETY: `ptr` stays valid on the UI thread until WM_NCDESTROY.
                let state = unsafe { &mut *ptr };
                let _ = state.sampler.refresh_if_needed(false);
                state.core.reset_baselines();
                state.last_tick = Instant::now();
            }
            LRESULT(0)
        }
        WM_APP_TASKBAR_EVENT => {
            clear_pending_taskbar_event();
            // SAFETY: Reading WindowState pointer stored via SetWindowLongPtrW on the UI thread.
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowState<S, Y>;
            if !ptr.is_null() {
                // SAFETY: `ptr` stays valid on the UI thread until WM_NCDESTROY.
                let state = unsafe { &mut *ptr };
                let allow_zorder = !is_foreground_shell_flyout();
                let _ = state.sync_and_render(hwnd, false, allow_zorder);
            }
            LRESULT(0)
        }
        WM_WTSSESSION_CHANGE => {
            // SAFETY: Reading WindowState pointer stored via SetWindowLongPtrW on the UI thread.
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowState<S, Y>;
            if !ptr.is_null() {
                // SAFETY: `ptr` stays valid on the UI thread until WM_NCDESTROY.
                let state = unsafe { &mut *ptr };
                if wparam.0 == WTS_SESSION_LOCK as usize {
                    let _ = state.power.set_session_locked(true);
                } else if wparam.0 == WTS_SESSION_UNLOCK as usize
                    && state.power.set_session_locked(false)
                {
                    state.core.reset_baselines();
                    state.last_tick = Instant::now();
                }
            }
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            // SAFETY: Reading WindowState pointer stored via SetWindowLongPtrW on the UI thread.
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowState<S, Y>;
            if !ptr.is_null() {
                // SAFETY: `ptr` stays valid on the UI thread until WM_NCDESTROY.
                let state = unsafe { &mut *ptr };
                match wparam.0 as u32 {
                    PBT_APMSUSPEND => {
                        let _ = state.power.set_suspended(true);
                    }
                    PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => {
                        if state.power.set_suspended(false) {
                            state.core.reset_baselines();
                            state.last_tick = Instant::now();
                        }
                    }
                    PBT_POWERSETTINGCHANGE => {
                        if let Some(off) = parse_display_off_setting(lparam.0)
                            && state.power.set_display_off(off)
                        {
                            state.core.reset_baselines();
                            state.last_tick = Instant::now();
                        }
                    }
                    _ => {}
                }
            }
            LRESULT(1)
        }
        WM_SETTINGCHANGE => {
            // SAFETY: Reading WindowState pointer stored via SetWindowLongPtrW on the UI thread.
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowState<S, Y>;
            if !ptr.is_null() {
                // SAFETY: `ptr` stays valid on the UI thread until WM_NCDESTROY.
                let state = unsafe { &mut *ptr };
                let new_theme = read_taskbar_theme();
                let theme_changed = new_theme != state.theme;
                if theme_changed {
                    state.theme = new_theme;
                }
                let _ = state.sync_and_render(hwnd, theme_changed, false);
            }
            LRESULT(0)
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE => {
            // SAFETY: Reading WindowState pointer stored via SetWindowLongPtrW on the UI thread.
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowState<S, Y>;
            if !ptr.is_null() {
                // SAFETY: `ptr` stays valid on the UI thread until WM_NCDESTROY.
                let state = unsafe { &mut *ptr };
                state.last_presented_pos = None;
                let _ = state.sync_and_render(hwnd, true, true);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            // SAFETY: Reading WindowState pointer on UI thread to toggle Resource Monitor flyout.
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowState<S, Y>;
            if !ptr.is_null() {
                // SAFETY: `ptr` stays valid until WM_NCDESTROY.
                let state = unsafe { &mut *ptr };
                state.toggle_flyout(hwnd);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            // SAFETY: Reading WindowState pointer on UI thread to open popup menu.
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowState<S, Y>;
            if !ptr.is_null() {
                // SAFETY: `ptr` stays valid until WM_NCDESTROY.
                let state = unsafe { &mut *ptr };
                state.handle_context_menu(hwnd);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            // SAFETY: Destroying our window ensures complete process shutdown without lingering in background.
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 == VK_ESCAPE.0 as usize {
                // SAFETY: Destroying own window on Escape key.
                let _ = unsafe { DestroyWindow(hwnd) };
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: Reading WindowState pointer to stop timers before quitting message loop.
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowState<S, Y>;
            if !ptr.is_null() {
                // SAFETY: `ptr` stays valid until WM_NCDESTROY.
                let state = unsafe { &mut *ptr };
                state.power.stop_timer();
                if let Some(ref p) = state.quota_path {
                    let _ = state.quota.save(p);
                }
                if state.stats.enabled {
                    // SAFETY: Stopping stats timer on window destruction.
                    let _ = unsafe { KillTimer(Some(hwnd), STATS_TIMER_ID) };
                }
            }
            // SAFETY: Posting quit message on UI thread so GetMessageW exits cleanly.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        WM_NCDESTROY => {
            // SAFETY: Clearing and reclaiming Box<WindowState> before window destruction completes.
            let ptr =
                unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut WindowState<S, Y>;
            if !ptr.is_null() {
                // SAFETY: `ptr` was created by Box::into_raw and is freed once here.
                drop(unsafe { Box::from_raw(ptr) });
            }
            // SAFETY: Forwarding WM_NCDESTROY to DefWindowProcW.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => {
            // SAFETY: Default window procedure handling.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn create_and_start_live_window<S: AdapterSampler + 'static, Y: SystemSampler + 'static>(
    mut renderer: Box<dyn Renderer>,
    mut sampler: S,
    mut sys_sampler: Y,
    cfg: AppConfig,
    config_path: Option<PathBuf>,
    start_wall: Instant,
    stats_cfg: &StatsConfig,
) -> Result<HWND> {
    let mut cfg = cfg;
    // SAFETY: Opting into Per-Monitor DPI Awareness v2 before creating windows.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

    // License tier is resolved once here (and cached); Free tier clamps
    // Pro styles before the first measure/render.
    let _ = license::init();
    if !license::current_tier().is_pro() {
        cfg.style = cfg.style.free_fallback();
    }

    // SAFETY: Getting current module handle for window class registration.
    let module = unsafe { GetModuleHandleW(None) }
        .map_err(|e| AppError::Win32("GetModuleHandleW", e.code().0 as u32))?;

    // SAFETY: Registering TaskbarCreated broadcast message for Explorer restart recovery.
    let created_msg = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    TASKBAR_CREATED_MSG.set(created_msg);

    // SAFETY: Loading embedded application icon resource ID 1 if present.
    let app_icon = unsafe {
        LoadIconW(
            Some(module.into()),
            PCWSTR(std::ptr::without_provenance::<u16>(1)),
        )
    }
    .unwrap_or(HICON(std::ptr::null_mut()));
    // SAFETY: Loading standard arrow cursor.
    let cursor = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or(HCURSOR(std::ptr::null_mut()));
    let class_name = w!("NetSpeedBarWindow");
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(wndproc::<S, Y>),
        hInstance: module.into(),
        hIcon: app_icon,
        hIconSm: app_icon,
        hCursor: cursor,
        lpszClassName: class_name,
        ..Default::default()
    };

    // SAFETY: Registering window class with valid WNDCLASSEXW.
    if unsafe { RegisterClassExW(&wc) } == 0 {
        return Err(AppError::Win32("RegisterClassExW", 0));
    }

    // SAFETY: Creating borderless layered topmost no-activate tool window (initially hidden until placed).
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            class_name,
            w!("NetSpeedBar"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(module.into()),
            None,
        )
    }
    .map_err(|e| AppError::Win32("CreateWindowExW", e.code().0 as u32))?;

    // Select the configured taskbar (0 = primary) before the placer enumerates
    // taskbar roots on its first query.
    crate::taskbar::set_monitor_index(cfg.monitor_index as usize);
    let mut placer = Box::new(LayeredTaskbarPlacer::new(hwnd));
    let initial = placer.query_state(200, cfg.two_lines, cfg.offset_dip, cfg.position);
    let (widget_width, widget_height) =
        renderer.measure_size(initial.metrics, cfg.style, cfg.display_mode)?;
    let theme = read_taskbar_theme();

    let mut core = MeterCore::new(cfg.units, cfg.smoothing);
    sampler.set_notify_hwnd(hwnd);
    // Establish baseline immediately on startup so tick 1 shows real rate & CPU %.
    let _ = core.tick(&mut sampler, &mut sys_sampler, Duration::from_secs(0));

    let power = PowerWatcher::new(hwnd);
    let stats = StatsTracker::new(start_wall, stats_cfg);
    let tooltip = TooltipWindow::new(hwnd);
    let flyout = FlyoutWindow::new(hwnd).ok();
    let notify = NotifyIcon::new(hwnd);

    // v2.3 Pro feature state.
    let quota_path = AppConfig::default_path().map(|p| p.with_file_name("usage.dat"));
    let quota = match &quota_path {
        Some(p) => UsageLedger::load_or_new(p),
        None => UsageLedger::new(),
    };
    let (probe, probe_cfg_key) = if cfg.latency_enabled {
        match ProbeTarget::parse(&cfg.latency_target) {
            Ok(t) => (
                Some(LatencyProbe::new(
                    t,
                    Duration::from_millis(u64::from(cfg.latency_interval_ms)),
                )),
                Some((t, cfg.latency_interval_ms)),
            ),
            Err(_) => (None, None),
        }
    } else {
        (None, None)
    };

    let mut state = Box::new(WindowState {
        renderer,
        placer,
        sampler,
        sys_sampler,
        core,
        power,
        stats,
        tooltip,
        flyout,
        quota,
        quota_path,
        quota_save_countdown: 0,
        alert_engine: AlertEngine::new(AlertConfig {
            enabled: cfg.alert_enabled,
            down_mbps: cfg.alert_down_mbps,
            up_mbps: cfg.alert_up_mbps,
            link_down_secs: cfg.alert_link_down_secs,
        }),
        probe,
        probe_cfg_key,
        usage_view: UsageView::default(),
        usage_view_at: Instant::now(),
        latency_view: LatencyView::default(),
        latency_view_at: Instant::now(),
        notify,
        cfg,
        config_path,
        theme,
        metrics: initial.metrics,
        widget_width,
        widget_height,
        last_presented_pos: None,
        last_strip_key: None,
        last_tick: Instant::now(),
    });
    state.sync_and_render(hwnd, true, true)?;
    state.stats.log_first_paint();
    let _ = state.power.sync_timer();

    if state.stats.enabled {
        let interval_ms = stats_cfg.interval_secs.max(1) * 1000;
        // SAFETY: Starting optional diagnostic stats timer on our own UI window.
        let _ = unsafe { SetTimer(Some(hwnd), STATS_TIMER_ID, interval_ms, None) };
    }

    let ptr = Box::into_raw(state);
    // SAFETY: Storing owned Box<WindowState> pointer in GWLP_USERDATA for wndproc & WM_NCDESTROY cleanup.
    unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize) };

    Ok(hwnd)
}

pub fn run_message_loop() {
    let mut msg = MSG::default();
    // SAFETY: Standard single-threaded Win32 UI message loop.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
        // SAFETY: Translating and dispatching Win32 message.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
