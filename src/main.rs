#![windows_subsystem = "windows"]
#![deny(unsafe_op_in_unsafe_fn)]

mod alerts;
mod autostart;
mod config;
mod draw;
mod error;
mod flyout;
mod format;
mod history;
mod layout;
mod license;
mod menu;
mod notifyicon;
mod power;
mod probe;
mod quota;
mod rate;
mod render;
mod resources;
mod sampler;
mod sys_sampler;
mod taskbar;
mod theme;
mod window;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcess};
use windows::core::w;

use config::AppConfig;
use draw::{FLYOUT_HEIGHT_DIP, FLYOUT_WIDTH_DIP, FlyoutView, TextCmdList, render_resource_flyout};
use error::{AppError, Result};
use format::{UnitMode, format_speed};
use history::ResourceHistory;
use layout::{LayoutMetrics, compute_layout_metrics};
use rate::{AdapterInfo, AdapterRate, RateTracker, is_auto_eligible};
use render::{
    D2dRenderer, DibSurface, GdiRenderer, GdiTextOverlay, Renderer, TaskbarTheme, write_preview_bmp,
};
use resources::{DiskSnapshot, DisplayMode, MemorySnapshot, ResourceSnapshot, SessionStats};
use sampler::{AdapterSampler, AdapterSelection, IpHelperSampler};
use sys_sampler::SystemSampler;
use sys_sampler::Win32SystemSampler;
use theme::{StyleOptions, StyleTheme};
use window::{StatsConfig, selection_from_config};

#[derive(Clone, Copy)]
enum BackendChoice {
    D2d,
    Gdi,
}

struct MutexGuard(HANDLE);

impl Drop for MutexGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` was created via CreateMutexW and is owned by MutexGuard.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

fn acquire_single_instance() -> Option<MutexGuard> {
    // SAFETY: Creating named single-instance mutex in session namespace.
    let Ok(handle) = (unsafe { CreateMutexW(None, false, w!("Local\\NetSpeedBarSingleInstance")) })
    else {
        return None;
    };
    // SAFETY: Checking GetLastError immediately after CreateMutexW.
    let err = unsafe { GetLastError() };
    if err == ERROR_ALREADY_EXISTS {
        // SAFETY: Closing duplicate mutex handle before quiet exit.
        let _ = unsafe { CloseHandle(handle) };
        return None;
    }
    Some(MutexGuard(handle))
}

fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        if let Some(dir) = std::env::var_os("APPDATA") {
            let log_dir = PathBuf::from(dir).join("NetSpeedBar");
            let _ = std::fs::create_dir_all(&log_dir);
            let msg = format!("panic: {info}\n");
            let _ = std::fs::write(log_dir.join("crash.log"), msg.as_bytes());
        }
    }));
}

struct CliOptions {
    list_adapters: bool,
    cli: bool,
    bits: bool,
    adapter_index: Option<u32>,
    count: Option<u32>,
    render_test: Option<PathBuf>,
    flyout_test: Option<PathBuf>,
    bench_render: bool,
    backend: BackendChoice,
    theme: Option<TaskbarTheme>,
    style: Option<StyleTheme>,
    display_mode: Option<DisplayMode>,
    dpi: u32,
    taskbar_dip: i32,
    two_line: bool,
    measure_memory: bool,
    stats: bool,
    stats_interval: u32,
    stats_count: Option<u32>,
    help: bool,
}

fn attach_parent_console_if_needed() {
    // SAFETY: Attaching to parent console when invoked with CLI diagnostic flags so stdout/stderr appear.
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

fn parse_args() -> Result<CliOptions> {
    let mut opts = CliOptions {
        list_adapters: false,
        cli: false,
        bits: false,
        adapter_index: None,
        count: None,
        render_test: None,
        flyout_test: None,
        bench_render: false,
        backend: BackendChoice::Gdi,
        theme: None,
        style: None,
        display_mode: None,
        dpi: 96,
        taskbar_dip: 48,
        two_line: true,
        measure_memory: false,
        stats: false,
        stats_interval: 60,
        stats_count: None,
        help: false,
    };

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--list-adapters" => opts.list_adapters = true,
            "--cli" => opts.cli = true,
            "--bits" => opts.bits = true,
            "--measure-memory" => opts.measure_memory = true,
            "--single-line" => opts.two_line = false,
            "--stats" => opts.stats = true,
            "--stats-interval" => {
                let val = args
                    .next()
                    .ok_or(AppError::InvalidArg("--stats-interval requires seconds"))?;
                opts.stats_interval = val
                    .parse::<u32>()
                    .map_err(|_| AppError::InvalidArg("--stats-interval must be u32"))?;
            }
            "--stats-count" => {
                let val = args
                    .next()
                    .ok_or(AppError::InvalidArg("--stats-count requires an integer"))?;
                let n = val
                    .parse::<u32>()
                    .map_err(|_| AppError::InvalidArg("--stats-count must be u32"))?;
                opts.stats_count = Some(n);
            }
            "--adapter" => {
                let val = args
                    .next()
                    .ok_or(AppError::InvalidArg("--adapter requires an index"))?;
                let idx = val
                    .parse::<u32>()
                    .map_err(|_| AppError::InvalidArg("--adapter index must be u32"))?;
                opts.adapter_index = Some(idx);
            }
            "--count" => {
                let val = args
                    .next()
                    .ok_or(AppError::InvalidArg("--count requires an integer"))?;
                let n = val
                    .parse::<u32>()
                    .map_err(|_| AppError::InvalidArg("--count must be u32"))?;
                opts.count = Some(n);
            }
            "--render-test" => {
                let val = args
                    .next()
                    .ok_or(AppError::InvalidArg("--render-test requires a BMP path"))?;
                opts.render_test = Some(PathBuf::from(val));
            }
            "--flyout-test" => {
                let val = args
                    .next()
                    .ok_or(AppError::InvalidArg("--flyout-test requires a BMP path"))?;
                opts.flyout_test = Some(PathBuf::from(val));
            }
            "--bench-render" => opts.bench_render = true,
            "--style" => {
                let val = args
                    .next()
                    .ok_or(AppError::InvalidArg("--style requires a style key"))?;
                let parsed = StyleTheme::from_key(&val).ok_or(AppError::InvalidArg(
                    "--style must be neon|spark|wave|tile|pulse|rings|gauge|terminal|liquid_glass|heat_map|stacked_area|led_meter|orbit|spectrum|classic",
                ))?;
                opts.style = Some(parsed);
            }
            "--mode" => {
                let val = args
                    .next()
                    .ok_or(AppError::InvalidArg("--mode requires a display mode"))?;
                let parsed = DisplayMode::from_key(&val).ok_or(AppError::InvalidArg(
                    "--mode must be resource_monitor|net_speed|compact_pill|compact_card",
                ))?;
                opts.display_mode = Some(parsed);
            }
            "--backend" => {
                let val = args
                    .next()
                    .ok_or(AppError::InvalidArg("--backend requires d2d or gdi"))?;
                opts.backend = match val.as_str() {
                    "d2d" => BackendChoice::D2d,
                    "gdi" => BackendChoice::Gdi,
                    _ => return Err(AppError::InvalidArg("--backend must be d2d or gdi")),
                };
            }
            "--theme" => {
                let val = args
                    .next()
                    .ok_or(AppError::InvalidArg("--theme requires dark or light"))?;
                opts.theme = match val.as_str() {
                    "dark" => Some(TaskbarTheme::Dark),
                    "light" => Some(TaskbarTheme::Light),
                    _ => return Err(AppError::InvalidArg("--theme must be dark or light")),
                };
            }
            "--dpi" => {
                let val = args
                    .next()
                    .ok_or(AppError::InvalidArg("--dpi requires an integer"))?;
                opts.dpi = val
                    .parse::<u32>()
                    .map_err(|_| AppError::InvalidArg("--dpi must be u32"))?;
            }
            "--taskbar-dip" => {
                let val = args
                    .next()
                    .ok_or(AppError::InvalidArg("--taskbar-dip requires an integer"))?;
                opts.taskbar_dip = val
                    .parse::<i32>()
                    .map_err(|_| AppError::InvalidArg("--taskbar-dip must be i32"))?;
            }
            "--help" | "-h" => opts.help = true,
            _ => return Err(AppError::InvalidArg("unknown CLI flag (try --help)")),
        }
    }

    Ok(opts)
}

fn make_renderer(choice: BackendChoice) -> Result<Box<dyn Renderer>> {
    match choice {
        BackendChoice::D2d => Ok(Box::new(D2dRenderer::new()?)),
        BackendChoice::Gdi => Ok(Box::new(GdiRenderer::new())),
    }
}

fn demo_snapshot_and_history() -> (ResourceSnapshot, ResourceHistory) {
    let snap = ResourceSnapshot {
        cpu_pct: 42.0,
        cpu_user_pct: 28.0,
        cpu_system_pct: 14.0,
        memory: MemorySnapshot::from_totals(16 * 1024 * 1024 * 1024, 6 * 1024 * 1024 * 1024),
        disk: DiskSnapshot {
            activity_pct: 18.0,
            read_bps: 12_400_000.0,
            write_bps: 3_200_000.0,
            volume_used_bytes: 215 * 1024 * 1024 * 1024,
            volume_total_bytes: 512 * 1024 * 1024 * 1024,
            volume_used_pct: 42.0,
        },
        net_up_bps: 1_450_000.0,
        net_down_bps: 12_400_000.0,
        net_total_in_bytes: 1_850_000_000,
        net_total_out_bytes: 420_000_000,
        net_link_up: true,
    };
    let mut hist = ResourceHistory::new();
    for i in 0..40 {
        let wave = ((i as f32 * 0.35).sin() * 22.0 + 44.0).clamp(6.0, 94.0);
        hist.push_sample(
            wave,
            wave * 0.68,
            wave * 0.32,
            58.0 + ((i as f32 * 0.15).cos() * 6.0),
            16.0 + ((i % 7) as f32 * 3.0),
            (6_000_000.0 + ((f64::from(i) * 0.4).sin() * 4_500_000.0)).max(250_000.0),
            (900_000.0 + ((f64::from(i) * 0.3).cos() * 500_000.0)).max(80_000.0),
        );
    }
    (snap, hist)
}

fn demo_session_stats() -> SessionStats {
    SessionStats {
        elapsed_secs: 754.0,
        avg_down_bps: 8_200_000.0,
        avg_up_bps: 1_100_000.0,
        peak_down_bps: 84_000_000.0,
        peak_up_bps: 12_000_000.0,
        peak_total_bps: 92_000_000.0,
        total_in_bytes: 6_180_000_000,
        total_out_bytes: 828_000_000,
    }
}

fn demo_adapters() -> Vec<AdapterInfo> {
    vec![
        AdapterInfo {
            luid: 0x11,
            index: 7,
            name: String::from("Wi-Fi"),
            description: String::from("Demo Wi-Fi"),
            if_type: 71,
            oper_status_up: true,
            is_loopback: false,
            is_tunnel: false,
            is_hardware: true,
        },
        AdapterInfo {
            luid: 0x22,
            index: 12,
            name: String::from("Ethernet"),
            description: String::from("Demo Ethernet"),
            if_type: 6,
            oper_status_up: true,
            is_loopback: false,
            is_tunnel: false,
            is_hardware: true,
        },
    ]
}

fn demo_adapter_rates() -> Vec<AdapterRate> {
    vec![
        AdapterRate {
            luid: 0x11,
            down_bps: 10_400_000.0,
            up_bps: 1_250_000.0,
            total_in_bytes: 5_900_000_000,
            total_out_bytes: 790_000_000,
            peak_total_bps: 88_000_000.0,
        },
        AdapterRate {
            luid: 0x22,
            down_bps: 2_000_000.0,
            up_bps: 200_000.0,
            total_in_bytes: 280_000_000,
            total_out_bytes: 38_000_000,
            peak_total_bps: 12_000_000.0,
        },
    ]
}

fn run_list_adapters() -> Result<()> {
    let mut sampler = IpHelperSampler::new(AdapterSelection::Auto)?;
    let mut adapters = sampler.list_all_adapters()?;
    adapters.sort_by_key(|a| a.index);

    println!(
        "{:<8} {:<6} {:<6} {:<4} {:<4} {:<4} {:<4} {:<24} Description",
        "Verdict", "Index", "Type", "Up", "HW", "Lo", "Tun", "Alias"
    );
    for a in &adapters {
        let verdict = if is_auto_eligible(a) {
            "INCLUDE"
        } else {
            "exclude"
        };
        println!(
            "{:<8} {:<6} {:<6} {:<4} {:<4} {:<4} {:<4} {:<24} {}",
            verdict,
            a.index,
            a.if_type,
            if a.oper_status_up { "Y" } else { "-" },
            if a.is_hardware { "Y" } else { "-" },
            if a.is_loopback { "Y" } else { "-" },
            if a.is_tunnel { "Y" } else { "-" },
            a.name,
            a.description
        );
    }
    Ok(())
}

fn run_cli(opts: &CliOptions) -> Result<()> {
    let selection = match opts.adapter_index {
        Some(idx) => AdapterSelection::InterfaceIndex(idx),
        None => AdapterSelection::Auto,
    };
    let mut sampler = IpHelperSampler::new(selection)?;
    let mut sys_sampler = Win32SystemSampler::new();
    let unit = if opts.bits {
        UnitMode::Bits
    } else {
        UnitMode::Bytes
    };

    println!(
        "Monitoring {} adapter(s) + CPU/RAM/Disk:",
        sampler.selected_adapters().len()
    );
    for a in sampler.selected_adapters() {
        println!("  [{}] {} ({})", a.index, a.name, a.description);
    }

    let mut tracker = RateTracker::new(0.0);
    let mut cpu_tracker = resources::CpuTracker::new();
    let mut disk_tracker = resources::DiskTracker::new();
    let mut samples = Vec::with_capacity(16);
    let mut prev_tick = Instant::now();
    let mut ticks_done = 0u32;
    let mut stdout = std::io::stdout().lock();

    loop {
        sampler.sample(&mut samples)?;
        let now = Instant::now();
        let elapsed = now.duration_since(prev_tick);
        prev_tick = now;

        let snap = tracker.update(&samples, elapsed);
        let cpu = cpu_tracker.update(sys_sampler.sample_cpu());
        let mem = sys_sampler.sample_memory();
        let disk = disk_tracker.update(sys_sampler.sample_disk(), elapsed.as_secs_f64());

        let up = format_speed(snap.up_bps, unit);
        let down = format_speed(snap.down_bps, unit);
        writeln!(
            stdout,
            "CPU {:>4.0}%  RAM {:>4.0}%  DSK {:>4.0}%  ↑ {:<12}  ↓ {:<12}",
            cpu.total_pct,
            mem.used_pct,
            disk.activity_pct,
            up.as_str(),
            down.as_str()
        )?;
        stdout.flush()?;

        ticks_done += 1;
        if let Some(limit) = opts.count
            && ticks_done >= limit
        {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
    }

    Ok(())
}

fn run_render_test(path: &Path, opts: &CliOptions) -> Result<()> {
    let mut renderer = make_renderer(opts.backend)?;
    let backend_name = renderer.name();
    let theme = opts.theme.unwrap_or_else(render::read_taskbar_theme);
    let style = opts.style.unwrap_or(StyleTheme::Neon);
    let mode = opts.display_mode.unwrap_or(DisplayMode::ResourceMonitor);
    let taskbar_px = (opts.taskbar_dip * opts.dpi as i32 + 48) / 96;
    let metrics = compute_layout_metrics(taskbar_px, opts.dpi, opts.two_line);
    let units = if opts.bits {
        UnitMode::Bits
    } else {
        UnitMode::Bytes
    };
    let (snap, hist) = demo_snapshot_and_history();
    let surface = renderer.render(
        metrics,
        theme,
        style,
        mode,
        units,
        StyleOptions::default(),
        &snap,
        &hist,
    )?;
    write_preview_bmp(path, surface, theme)?;
    println!(
        "Rendered {} ({}x{}, style={}, mode={}, dpi={}, theme={:?}) -> {}",
        backend_name,
        surface.width,
        surface.height,
        style.as_key(),
        mode.as_key(),
        metrics.dpi,
        theme,
        path.display()
    );
    Ok(())
}

fn run_flyout_test(path: &Path, opts: &CliOptions) -> Result<()> {
    let dpi = opts.dpi.max(96);
    let w = (FLYOUT_WIDTH_DIP * dpi as i32 + 48) / 96;
    let h = (FLYOUT_HEIGHT_DIP * dpi as i32 + 48) / 96;
    let theme = opts.theme.unwrap_or_else(render::read_taskbar_theme);
    let style = opts.style.unwrap_or(StyleTheme::Neon);
    let units = if opts.bits {
        UnitMode::Bits
    } else {
        UnitMode::Bytes
    };
    let (snap, hist) = demo_snapshot_and_history();
    let session = demo_session_stats();
    let adapters = demo_adapters();
    let rates = demo_adapter_rates();
    let view = FlyoutView {
        snap: &snap,
        history: &hist,
        session,
        adapters: &adapters,
        rates: &rates,
        options: StyleOptions::default(),
        usage: None,
        latency: None,
    };
    let mut surface = DibSurface::new(w, h)?;
    let mut cmds = TextCmdList::new();
    let mut overlay = GdiTextOverlay::new();
    render_resource_flyout(
        surface.pixels_mut(),
        w,
        h,
        dpi,
        style,
        theme.is_light(),
        units,
        &view,
        &mut cmds,
    );
    overlay.composite_cmds(&mut surface, cmds.as_slice())?;
    write_preview_bmp(path, &surface, theme)?;
    println!(
        "Rendered flyout ({}x{}, style={}, dpi={}) -> {}",
        w,
        h,
        style.as_key(),
        dpi,
        path.display()
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn bench_style_render(
    renderer: &mut dyn Renderer,
    style: StyleTheme,
    metrics: LayoutMetrics,
    theme: TaskbarTheme,
    mode: DisplayMode,
    units: UnitMode,
    snap: &ResourceSnapshot,
    hist: &ResourceHistory,
    iterations: u32,
) -> Result<(f64, f64)> {
    let options = StyleOptions::default();
    let session = demo_session_stats();
    let adapters = demo_adapters();
    let rates = demo_adapter_rates();
    let flyout_view = FlyoutView {
        snap,
        history: hist,
        session,
        adapters: &adapters,
        rates: &rates,
        options,
        usage: None,
        latency: None,
    };

    // Warm up renderer caches, fonts, and surfaces outside the timed region.
    let _ = renderer.render(metrics, theme, style, mode, units, options, snap, hist)?;
    let strip_start = Instant::now();
    for _ in 0..iterations {
        let _ = renderer.render(metrics, theme, style, mode, units, options, snap, hist)?;
    }
    let strip_us = strip_start.elapsed().as_secs_f64() * 1_000_000.0 / f64::from(iterations);

    let dpi = metrics.dpi.max(96);
    let w = (FLYOUT_WIDTH_DIP * dpi as i32 + 48) / 96;
    let h = (FLYOUT_HEIGHT_DIP * dpi as i32 + 48) / 96;
    let mut surface = DibSurface::new(w, h)?;
    let mut cmds = TextCmdList::new();
    let mut overlay = GdiTextOverlay::new();

    render_resource_flyout(
        surface.pixels_mut(),
        w,
        h,
        dpi,
        style,
        theme.is_light(),
        units,
        &flyout_view,
        &mut cmds,
    );
    overlay.composite_cmds(&mut surface, cmds.as_slice())?;

    let fly_start = Instant::now();
    for _ in 0..iterations {
        render_resource_flyout(
            surface.pixels_mut(),
            w,
            h,
            dpi,
            style,
            theme.is_light(),
            units,
            &flyout_view,
            &mut cmds,
        );
        overlay.composite_cmds(&mut surface, cmds.as_slice())?;
    }
    let fly_us = fly_start.elapsed().as_secs_f64() * 1_000_000.0 / f64::from(iterations);

    Ok((strip_us, fly_us))
}

fn run_bench_render(opts: &CliOptions) -> Result<()> {
    let iterations = opts.count.unwrap_or(20).max(1);
    let mut renderer = make_renderer(opts.backend)?;
    let backend_name = match opts.backend {
        BackendChoice::D2d => "d2d",
        BackendChoice::Gdi => "gdi",
    };
    let theme = opts.theme.unwrap_or_else(render::read_taskbar_theme);
    let mode = opts.display_mode.unwrap_or(DisplayMode::ResourceMonitor);
    let units = if opts.bits {
        UnitMode::Bits
    } else {
        UnitMode::Bytes
    };
    let taskbar_px = (opts.taskbar_dip * opts.dpi as i32 + 48) / 96;
    let metrics = compute_layout_metrics(taskbar_px, opts.dpi, opts.two_line);
    let (snap, hist) = demo_snapshot_and_history();

    if let Some(style) = opts.style {
        let (strip_us, fly_us) = bench_style_render(
            renderer.as_mut(),
            style,
            metrics,
            theme,
            mode,
            units,
            &snap,
            &hist,
            iterations,
        )?;
        println!(
            "bench_render style={} backend={} iterations={} mode={} dpi={} taskbar_dip={} two_line={} strip_us={:.1} flyout_us={:.1}",
            style.as_key(),
            backend_name,
            iterations,
            mode.as_key(),
            metrics.dpi,
            opts.taskbar_dip,
            opts.two_line,
            strip_us,
            fly_us,
        );
        return Ok(());
    }

    let mut strip_total = 0.0;
    let mut fly_total = 0.0;
    for style in StyleTheme::ALL {
        let (strip_us, fly_us) = bench_style_render(
            renderer.as_mut(),
            style,
            metrics,
            theme,
            mode,
            units,
            &snap,
            &hist,
            iterations,
        )?;
        strip_total += strip_us;
        fly_total += fly_us;
        println!(
            "bench_render style={} backend={} iterations={} mode={} dpi={} taskbar_dip={} two_line={} strip_us={:.1} flyout_us={:.1}",
            style.as_key(),
            backend_name,
            iterations,
            mode.as_key(),
            metrics.dpi,
            opts.taskbar_dip,
            opts.two_line,
            strip_us,
            fly_us,
        );
    }
    let styles = StyleTheme::ALL.len() as f64;
    println!(
        "bench_render_done backend={} styles={} iterations={} strip_avg_us={:.1} flyout_avg_us={:.1}",
        backend_name,
        StyleTheme::ALL.len(),
        iterations,
        strip_total / styles,
        fly_total / styles,
    );
    Ok(())
}

fn run_measure_memory(start_wall: Instant, opts: &CliOptions) -> Result<()> {
    power::enable_eco_qos();
    let renderer = make_renderer(opts.backend)?;
    let name = renderer.name();
    let selection = match opts.adapter_index {
        Some(idx) => AdapterSelection::InterfaceIndex(idx),
        None => AdapterSelection::Auto,
    };
    let sampler = IpHelperSampler::new(selection)?;
    let sys_sampler = Win32SystemSampler::new();
    let mut cfg = AppConfig::default();
    if opts.bits {
        cfg.units = UnitMode::Bits;
    }
    if let Some(style) = opts.style {
        cfg.style = style;
    }
    if let Some(mode) = opts.display_mode {
        cfg.display_mode = mode;
    }
    let stats_cfg = StatsConfig {
        enabled: false,
        interval_secs: 60,
        max_reports: None,
    };
    let _hwnd = window::create_and_start_live_window(
        renderer,
        sampler,
        sys_sampler,
        cfg,
        None,
        start_wall,
        &stats_cfg,
    )?;

    let mut pmc = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    // SAFETY: Querying memory counters of the current process into properly sized PROCESS_MEMORY_COUNTERS_EX.
    let ok = unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            std::ptr::from_mut::<PROCESS_MEMORY_COUNTERS_EX>(&mut pmc)
                .cast::<PROCESS_MEMORY_COUNTERS>(),
            size,
        )
    }
    .is_ok();
    if !ok {
        return Err(AppError::Win32("GetProcessMemoryInfo", 0));
    }

    println!(
        "backend={} working_set_kb={} private_bytes_kb={} working_set_mb={:.2} private_mb={:.2}",
        name,
        pmc.WorkingSetSize / 1024,
        pmc.PrivateUsage / 1024,
        pmc.WorkingSetSize as f64 / (1024.0 * 1024.0),
        pmc.PrivateUsage as f64 / (1024.0 * 1024.0),
    );
    Ok(())
}

fn run() -> Result<()> {
    install_panic_hook();
    let start_wall = Instant::now();
    let has_args = std::env::args_os().nth(1).is_some();
    if has_args {
        attach_parent_console_if_needed();
    }

    let opts = parse_args()?;
    if opts.help {
        println!(
            "netspeedbar v2.3.0 (ARM64 & x86_64)\n  --list-adapters\n  --cli [--bits] [--adapter <idx>] [--count <n>]\n  --render-test <out.bmp> [--style <neon|spark|wave|tile|pulse|rings|gauge|terminal|liquid_glass|heat_map|stacked_area|led_meter|orbit|spectrum|classic>] [--mode <resource_monitor|net_speed|compact_pill|compact_card>] [--backend d2d|gdi] [--theme dark|light] [--dpi <96|144|192>] [--taskbar-dip <32|48>] [--single-line]\n  --flyout-test <out.bmp> [--style <...>] [--theme dark|light] [--dpi <96|144|192>]\n  --bench-render [--count <n>] [--style <...>] [--mode <...>] [--backend d2d|gdi] [--theme dark|light] [--dpi <96|144|192>] [--taskbar-dip <32|48>] [--single-line] [--bits]\n  --measure-memory [--backend d2d|gdi] [--style <...>]\n  --stats [--stats-interval <sec>] [--stats-count <n>] [--bits] [--adapter <idx>]"
        );
        return Ok(());
    }
    if opts.list_adapters {
        return run_list_adapters();
    }
    if opts.cli {
        return run_cli(&opts);
    }
    if let Some(ref bmp_path) = opts.render_test {
        return run_render_test(bmp_path, &opts);
    }
    if let Some(ref bmp_path) = opts.flyout_test {
        return run_flyout_test(bmp_path, &opts);
    }
    if opts.bench_render {
        return run_bench_render(&opts);
    }
    if opts.measure_memory {
        return run_measure_memory(start_wall, &opts);
    }

    let Some(_instance_guard) = acquire_single_instance() else {
        return Ok(());
    };

    power::enable_eco_qos();
    let config_path = AppConfig::default_path();
    let mut cfg = config_path
        .as_deref()
        .map_or_default(AppConfig::load_from_path);

    if opts.bits {
        cfg.units = UnitMode::Bits;
    }
    if !opts.two_line {
        cfg.two_lines = false;
    }
    if let Some(style) = opts.style {
        cfg.style = style;
    }
    if let Some(mode) = opts.display_mode {
        cfg.display_mode = mode;
    }
    if let Some(idx) = opts.adapter_index {
        cfg.adapter = config::ConfigAdapter::Index(idx);
    }

    let renderer = make_renderer(opts.backend)?;
    let sampler = IpHelperSampler::new(selection_from_config(&cfg.adapter))?;
    let sys_sampler = Win32SystemSampler::new();
    let stats_cfg = StatsConfig {
        enabled: opts.stats,
        interval_secs: opts.stats_interval,
        max_reports: opts.stats_count,
    };
    let _hwnd = window::create_and_start_live_window(
        renderer,
        sampler,
        sys_sampler,
        cfg,
        config_path,
        start_wall,
        &stats_cfg,
    )?;
    window::run_message_loop();
    Ok(())
}

fn main() {
    if let Err(err) = run() {
        eprintln!("Error: {err}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod zero_alloc_tests {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;
    use std::time::Duration;

    use crate::error::Result;
    use crate::format::UnitMode;
    use crate::rate::{AdapterInfo, IF_TYPE_IEEE80211, InterfaceSample};
    use crate::resources::{CpuTimesRaw, DiskCountersRaw, MemorySnapshot};
    use crate::sampler::AdapterSampler;
    use crate::sys_sampler::SystemSampler;
    use crate::window::MeterCore;

    thread_local! {
        static COUNTING_ACTIVE: Cell<bool> = const { Cell::new(false) };
        static ALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
    }

    struct CountingAllocator;

    // SAFETY: Delegates directly to std::alloc::System while incrementing thread-local counter when enabled.
    unsafe impl GlobalAlloc for CountingAllocator {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let _ = COUNTING_ACTIVE.try_with(|active| {
                if active.get() {
                    let _ = ALLOC_COUNT.try_with(|c| c.set(c.get() + 1));
                }
            });
            // SAFETY: Delegating allocation to System allocator with identical layout.
            unsafe { System.alloc(layout) }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            // SAFETY: Delegating deallocation to System allocator with matching pointer and layout.
            unsafe { System.dealloc(ptr, layout) }
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            let _ = COUNTING_ACTIVE.try_with(|active| {
                if active.get() {
                    let _ = ALLOC_COUNT.try_with(|c| c.set(c.get() + 1));
                }
            });
            // SAFETY: Delegating reallocation to System allocator.
            unsafe { System.realloc(ptr, layout, new_size) }
        }
    }

    #[global_allocator]
    static GLOBAL: CountingAllocator = CountingAllocator;

    struct SteadyFakeSampler {
        adapters: Vec<AdapterInfo>,
        tick: u64,
    }

    impl AdapterSampler for SteadyFakeSampler {
        fn list_all_adapters(&mut self) -> Result<Vec<AdapterInfo>> {
            Ok(self.adapters.clone())
        }

        fn selected_adapters(&self) -> &[AdapterInfo] {
            &self.adapters
        }

        fn refresh_if_needed(&mut self, _force: bool) -> Result<bool> {
            Ok(false)
        }

        fn sample(&mut self, out: &mut Vec<InterfaceSample>) -> Result<()> {
            self.tick += 1;
            out.clear();
            out.push(InterfaceSample {
                luid: 1,
                in_octets: self.tick * 1_500_000,
                out_octets: self.tick * 250_000,
            });
            Ok(())
        }
    }

    struct SteadyFakeSysSampler {
        tick: u64,
    }

    impl SystemSampler for SteadyFakeSysSampler {
        fn sample_cpu(&mut self) -> CpuTimesRaw {
            self.tick += 1;
            CpuTimesRaw {
                idle_100ns: self.tick * 6_000_000,
                kernel_100ns: self.tick * 7_500_000,
                user_100ns: self.tick * 2_500_000,
            }
        }

        fn sample_memory(&mut self) -> MemorySnapshot {
            MemorySnapshot::from_totals(16 * 1024 * 1024 * 1024, 6 * 1024 * 1024 * 1024)
        }

        fn sample_disk(&mut self) -> DiskCountersRaw {
            DiskCountersRaw {
                bytes_read: self.tick * 2_000_000,
                bytes_written: self.tick * 500_000,
                busy_time_100ns: self.tick * 1_500_000,
                has_io_counters: true,
                volume_used_bytes: 200 * 1024 * 1024 * 1024,
                volume_total_bytes: 512 * 1024 * 1024 * 1024,
            }
        }
    }

    #[test]
    fn zero_heap_allocations_across_1000_steady_ticks() {
        let mut sampler = SteadyFakeSampler {
            adapters: vec![AdapterInfo {
                luid: 1,
                index: 5,
                name: String::from("Wi-Fi"),
                description: String::from("Fake Wi-Fi"),
                if_type: IF_TYPE_IEEE80211,
                oper_status_up: true,
                is_loopback: false,
                is_tunnel: false,
                is_hardware: true,
            }],
            tick: 0,
        };
        let mut sys_sampler = SteadyFakeSysSampler { tick: 0 };
        let mut core = MeterCore::new(UnitMode::Bytes, 0.0);

        assert!(
            core.tick(&mut sampler, &mut sys_sampler, Duration::from_secs(1))
                .is_ok()
        );

        ALLOC_COUNT.with(|c| c.set(0));
        COUNTING_ACTIVE.with(|a| a.set(true));

        let mut wide_up = [0u16; 32];
        let mut wide_down = [0u16; 32];
        for _ in 0..1000 {
            assert!(
                core.tick(&mut sampler, &mut sys_sampler, Duration::from_secs(1))
                    .is_ok()
            );
            for (n, ch) in core.up_str().encode_utf16().enumerate() {
                wide_up[n] = ch;
            }
            for (m, ch) in core.down_str().encode_utf16().enumerate() {
                wide_down[m] = ch;
            }
        }

        COUNTING_ACTIVE.with(|a| a.set(false));
        let allocs = ALLOC_COUNT.with(std::cell::Cell::get);
        assert_eq!(
            allocs, 0,
            "expected 0 heap allocations in 1000 steady ticks, got {allocs}"
        );
    }
}
