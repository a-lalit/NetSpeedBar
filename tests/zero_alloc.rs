//! Verifies zero heap allocations per steady-state 1 Hz tick across all 15 theme
//! styles (taskbar strip + flyout) and measures steady-state compute cost.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::time::Instant;

use netspeedbar::draw::{
    FLYOUT_HEIGHT_DIP, FLYOUT_WIDTH_DIP, FlyoutView, TextCmdList, render_resource_flyout,
    render_taskbar_strip, taskbar_widget_size,
};
use netspeedbar::format::UnitMode;
use netspeedbar::history::ResourceHistory;
use netspeedbar::layout::compute_layout_metrics;
use netspeedbar::resources::{
    CpuTimesRaw, CpuTracker, DiskCountersRaw, DiskTracker, DisplayMode, MemorySnapshot,
    ResourceSnapshot, SessionStats,
};
use netspeedbar::theme::{StyleOptions, StyleTheme};

struct CountingAlloc;

thread_local! {
    static TRACKING: Cell<bool> = const { Cell::new(false) };
    static ALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

// SAFETY: Delegates directly to the system allocator and increments a thread-local counter
// only when tracking is active on the current thread (excluding libtest harness threads).
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = TRACKING.try_with(|t| {
            if t.get() {
                let _ = ALLOC_COUNT.try_with(|c| c.set(c.get() + 1));
            }
        });
        // SAFETY: Forwarding to `std::alloc::System` with identical layout.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Forwarding to `std::alloc::System` with identical ptr/layout.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[test]
fn zero_heap_allocations_across_all_styles_steady_state() {
    let mut cpu_tracker = CpuTracker::new();
    let mut disk_tracker = DiskTracker::new();
    let mut history = ResourceHistory::new();
    let mut cmds = TextCmdList::new();
    let options = StyleOptions::default();
    let metrics = compute_layout_metrics(48, 96, true);

    // Pre-allocate persistent pixel buffers (mirroring the single persistent DIB in Win32).
    let mut bar_buf = vec![0u32; 512 * 64];
    let mut fly_buf = vec![0u32; (FLYOUT_WIDTH_DIP * FLYOUT_HEIGHT_DIP) as usize];

    // Warm up trackers & history before enabling the allocation counter.
    let mut idle = 10_000_000u64;
    let mut kernel = 20_000_000u64;
    let mut user = 10_000_000u64;
    let mut disk_r = 100_000u64;
    let mut disk_w = 50_000u64;
    let mut disk_busy = 1_000_000u64;

    for i in 0..48u64 {
        idle += 5_500_000;
        kernel += 6_800_000;
        user += 3_200_000;
        disk_r += 400_000 + i * 10_000;
        disk_w += 150_000;
        disk_busy += 1_500_000;
        let cpu = cpu_tracker.update(CpuTimesRaw {
            idle_100ns: idle,
            kernel_100ns: kernel,
            user_100ns: user,
        });
        let disk = disk_tracker.update(
            DiskCountersRaw {
                has_io_counters: true,
                bytes_read: disk_r,
                bytes_written: disk_w,
                busy_time_100ns: disk_busy,
                volume_total_bytes: 512 * 1024 * 1024 * 1024,
                volume_used_bytes: 240 * 1024 * 1024 * 1024,
            },
            1.0,
        );
        history.push_sample(
            cpu.total_pct,
            cpu.user_pct,
            cpu.system_pct,
            61.0,
            disk.activity_pct,
            1_250_000.0,
            48_000.0,
        );
    }

    let mem = MemorySnapshot::from_totals(16 * 1024 * 1024 * 1024, 6_400_000_000);

    // Touch thread-locals once before enabling tracking.
    ALLOC_COUNT.with(|c| c.set(0));
    TRACKING.with(|t| t.set(true));

    let t_bar = Instant::now();
    for tick in 0..110usize {
        let style = StyleTheme::ALL[tick % StyleTheme::ALL.len()];
        idle += 5_800_000;
        kernel += 7_000_000;
        user += 3_000_000;
        disk_r += 512_000;
        disk_w += 256_000;
        disk_busy += 1_200_000;

        let cpu = cpu_tracker.update(CpuTimesRaw {
            idle_100ns: idle,
            kernel_100ns: kernel,
            user_100ns: user,
        });
        let disk = disk_tracker.update(
            DiskCountersRaw {
                has_io_counters: true,
                bytes_read: disk_r,
                bytes_written: disk_w,
                busy_time_100ns: disk_busy,
                volume_total_bytes: 512 * 1024 * 1024 * 1024,
                volume_used_bytes: 240 * 1024 * 1024 * 1024,
            },
            1.0,
        );
        let down = 1_250_000.0;
        let up = 48_000.0;
        history.push_sample(
            cpu.total_pct,
            cpu.user_pct,
            cpu.system_pct,
            mem.used_pct,
            disk.activity_pct,
            down,
            up,
        );

        let snap = ResourceSnapshot {
            cpu_pct: cpu.total_pct,
            cpu_user_pct: cpu.user_pct,
            cpu_system_pct: cpu.system_pct,
            memory: mem,
            disk,
            net_up_bps: up,
            net_down_bps: down,
            net_total_in_bytes: 420_000_000,
            net_total_out_bytes: 54_000_000,
            net_link_up: true,
        };

        let (w, h) = taskbar_widget_size(metrics, style, DisplayMode::ResourceMonitor);
        render_taskbar_strip(
            &mut bar_buf[..(w * h) as usize],
            w,
            h,
            metrics,
            style,
            DisplayMode::ResourceMonitor,
            false,
            UnitMode::Bytes,
            &snap,
            &history,
            options,
            &mut cmds,
        );
    }
    let bar_elapsed = t_bar.elapsed();

    let snap = ResourceSnapshot {
        cpu_pct: 42.0,
        cpu_user_pct: 28.0,
        cpu_system_pct: 14.0,
        memory: mem,
        disk: disk_tracker.update(
            DiskCountersRaw {
                has_io_counters: true,
                bytes_read: disk_r + 512_000,
                bytes_written: disk_w + 256_000,
                busy_time_100ns: disk_busy + 1_200_000,
                volume_total_bytes: 512 * 1024 * 1024 * 1024,
                volume_used_bytes: 240 * 1024 * 1024 * 1024,
            },
            1.0,
        ),
        net_up_bps: 48_000.0,
        net_down_bps: 1_250_000.0,
        net_total_in_bytes: 420_000_000,
        net_total_out_bytes: 54_000_000,
        net_link_up: true,
    };

    let session = SessionStats {
        elapsed_secs: 120.0,
        avg_down_bps: snap.net_down_bps,
        avg_up_bps: snap.net_up_bps,
        peak_down_bps: snap.net_down_bps * 2.0,
        peak_up_bps: snap.net_up_bps * 2.0,
        peak_total_bps: (snap.net_down_bps + snap.net_up_bps) * 2.0,
        total_in_bytes: snap.net_total_in_bytes,
        total_out_bytes: snap.net_total_out_bytes,
    };
    let flyout_view = FlyoutView {
        snap: &snap,
        history: &history,
        session,
        adapters: &[],
        rates: &[],
        options,
        usage: None,
        latency: None,
    };

    let t_fly = Instant::now();
    for tick in 0..110usize {
        let style = StyleTheme::ALL[tick % StyleTheme::ALL.len()];
        render_resource_flyout(
            &mut fly_buf,
            FLYOUT_WIDTH_DIP,
            FLYOUT_HEIGHT_DIP,
            96,
            style,
            false,
            UnitMode::Bytes,
            &flyout_view,
            &mut cmds,
        );
    }
    let fly_elapsed = t_fly.elapsed();

    TRACKING.with(|t| t.set(false));
    let allocs = ALLOC_COUNT.with(Cell::get);

    assert_eq!(
        allocs, 0,
        "Expected 0 heap allocations across 110 steady-state ticks (10x all styles), got {allocs}"
    );
    eprintln!(
        "Taskbar steady-state (110 ticks, all styles): {:?} total ({:.3} ms/tick) | Flyout (110 renders): {:?} total ({:.3} ms/render) | 0 heap allocations",
        bar_elapsed,
        bar_elapsed.as_secs_f64() * 1000.0 / 110.0,
        fly_elapsed,
        fly_elapsed.as_secs_f64() * 1000.0 / 110.0,
    );
}
