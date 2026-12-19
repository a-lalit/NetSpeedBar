#![forbid(unsafe_code)]

use crate::format::{StackStr, UnitMode, format_speed};

/// Controls what is displayed on the compact Windows taskbar strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DisplayMode {
    /// Full resource monitor strip: styled visual glyph(s) + CPU, RAM, and Net speeds.
    #[default]
    ResourceMonitor,
    /// Compact network speed meter styled with the active theme (v1 layout + v2 theming).
    NetSpeedOnly,
    /// Compact CPU + RAM + Net pill suited for narrow/small taskbars.
    CompactPill,
    /// Unified rounded card: ↓/↑ speeds on one side, mini utilization ring on the other.
    CompactCard,
}

impl DisplayMode {
    pub const fn as_key(self) -> &'static str {
        match self {
            Self::ResourceMonitor => "resource_monitor",
            Self::NetSpeedOnly => "net_speed",
            Self::CompactPill => "compact_pill",
            Self::CompactCard => "compact_card",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::ResourceMonitor => "Resource Monitor (CPU + RAM + Net)",
            Self::NetSpeedOnly => "Net Speed Only",
            Self::CompactPill => "Compact Pill",
            Self::CompactCard => "Compact Card",
        }
    }

    pub fn from_key(s: &str) -> Option<Self> {
        let k = s.trim();
        if k.eq_ignore_ascii_case("resource_monitor") || k.eq_ignore_ascii_case("resource") {
            Some(Self::ResourceMonitor)
        } else if k.eq_ignore_ascii_case("net_speed") || k.eq_ignore_ascii_case("net") {
            Some(Self::NetSpeedOnly)
        } else if k.eq_ignore_ascii_case("compact_pill") || k.eq_ignore_ascii_case("compact") {
            Some(Self::CompactPill)
        } else if k.eq_ignore_ascii_case("compact_card")
            || k.eq_ignore_ascii_case("compactcard")
            || k.eq_ignore_ascii_case("compact-card")
            || k.eq_ignore_ascii_case("card")
        {
            Some(Self::CompactCard)
        } else {
            None
        }
    }
}

/// Raw OS CPU time counters (100ns ticks from Win32 `GetSystemTimes`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[allow(clippy::struct_field_names)]
pub struct CpuTimesRaw {
    pub idle_100ns: u64,
    /// Kernel time INCLUDING idle time (Windows `GetSystemTimes` convention).
    pub kernel_100ns: u64,
    pub user_100ns: u64,
}

/// Breakdown of CPU utilization into total, user-mode, and kernel/system-mode percentages.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[allow(clippy::struct_field_names)]
pub struct CpuUsage {
    pub total_pct: f32,
    pub user_pct: f32,
    pub system_pct: f32,
}

/// Pure-Rust CPU utilization tracker with wrap and sleep protection.
#[derive(Debug, Clone, Copy, Default)]
pub struct CpuTracker {
    prev: Option<CpuTimesRaw>,
    last: CpuUsage,
}

impl CpuTracker {
    pub const fn new() -> Self {
        Self {
            prev: None,
            last: CpuUsage {
                total_pct: 0.0,
                user_pct: 0.0,
                system_pct: 0.0,
            },
        }
    }

    pub fn reset(&mut self) {
        self.prev = None;
        self.last = CpuUsage::default();
    }

    pub fn update(&mut self, cur: CpuTimesRaw) -> CpuUsage {
        let Some(prev) = self.prev else {
            self.prev = Some(cur);
            self.last = CpuUsage::default();
            return self.last;
        };
        self.prev = Some(cur);

        if cur.idle_100ns < prev.idle_100ns
            || cur.kernel_100ns < prev.kernel_100ns
            || cur.user_100ns < prev.user_100ns
        {
            self.last = CpuUsage::default();
            return self.last;
        }

        let d_idle = cur.idle_100ns - prev.idle_100ns;
        let d_kernel = cur.kernel_100ns - prev.kernel_100ns;
        let d_user = cur.user_100ns - prev.user_100ns;
        let total = d_kernel.saturating_add(d_user);

        if total == 0 {
            return self.last;
        }
        let d_sys = d_kernel.saturating_sub(d_idle);
        let busy = total.saturating_sub(d_idle);
        let denom = total as f64;
        self.last = CpuUsage {
            total_pct: ((busy as f64 / denom) * 100.0).clamp(0.0, 100.0) as f32,
            user_pct: ((d_user as f64 / denom) * 100.0).clamp(0.0, 100.0) as f32,
            system_pct: ((d_sys as f64 / denom) * 100.0).clamp(0.0, 100.0) as f32,
        };
        self.last
    }

    #[allow(dead_code)]
    pub const fn last(&self) -> CpuUsage {
        self.last
    }
}

/// Memory utilization snapshot.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MemorySnapshot {
    pub used_pct: f32,
    pub used_bytes: u64,
    pub total_bytes: u64,
}

impl MemorySnapshot {
    pub fn from_totals(total_bytes: u64, avail_bytes: u64) -> Self {
        let used_bytes = total_bytes.saturating_sub(avail_bytes);
        let used_pct = if total_bytes > 0 {
            ((used_bytes as f64 / total_bytes as f64) * 100.0).clamp(0.0, 100.0) as f32
        } else {
            0.0
        };
        Self {
            used_pct,
            used_bytes,
            total_bytes,
        }
    }
}

/// Raw disk counters from `IOCTL_DISK_PERFORMANCE` + volume space from `GetDiskFreeSpaceExW`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiskCountersRaw {
    pub bytes_read: u64,
    pub bytes_written: u64,
    /// Cumulative active time in 100ns units (`ReadTime` + `WriteTime`).
    pub busy_time_100ns: u64,
    pub has_io_counters: bool,
    pub volume_used_bytes: u64,
    pub volume_total_bytes: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DiskSnapshot {
    /// Active busy % (or volume fullness % if I/O counters are unavailable).
    pub activity_pct: f32,
    pub read_bps: f64,
    pub write_bps: f64,
    pub volume_used_bytes: u64,
    pub volume_total_bytes: u64,
    pub volume_used_pct: f32,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct DiskTracker {
    prev: Option<DiskCountersRaw>,
}

impl DiskTracker {
    pub const fn new() -> Self {
        Self { prev: None }
    }

    pub fn reset(&mut self) {
        self.prev = None;
    }

    pub fn update(&mut self, cur: DiskCountersRaw, elapsed_secs: f64) -> DiskSnapshot {
        let vol_pct = if cur.volume_total_bytes > 0 {
            ((cur.volume_used_bytes as f64 / cur.volume_total_bytes as f64) * 100.0)
                .clamp(0.0, 100.0) as f32
        } else {
            0.0
        };

        let Some(prev) = self.prev else {
            self.prev = Some(cur);
            return DiskSnapshot {
                activity_pct: if cur.has_io_counters { 0.0 } else { vol_pct },
                read_bps: 0.0,
                write_bps: 0.0,
                volume_used_bytes: cur.volume_used_bytes,
                volume_total_bytes: cur.volume_total_bytes,
                volume_used_pct: vol_pct,
            };
        };
        self.prev = Some(cur);

        let valid = cur.has_io_counters
            && prev.has_io_counters
            && elapsed_secs.is_finite()
            && elapsed_secs > 0.0
            && elapsed_secs <= 10.0;

        if !valid {
            return DiskSnapshot {
                activity_pct: if cur.has_io_counters { 0.0 } else { vol_pct },
                read_bps: 0.0,
                write_bps: 0.0,
                volume_used_bytes: cur.volume_used_bytes,
                volume_total_bytes: cur.volume_total_bytes,
                volume_used_pct: vol_pct,
            };
        }

        let d_read = cur.bytes_read.saturating_sub(prev.bytes_read);
        let d_write = cur.bytes_written.saturating_sub(prev.bytes_written);
        let d_busy = cur.busy_time_100ns.saturating_sub(prev.busy_time_100ns);

        let read_bps = d_read as f64 / elapsed_secs;
        let write_bps = d_write as f64 / elapsed_secs;
        let busy_secs = (d_busy as f64) * 1e-7;
        let activity_pct = ((busy_secs / elapsed_secs) * 100.0).clamp(0.0, 100.0) as f32;

        DiskSnapshot {
            activity_pct,
            read_bps,
            write_bps,
            volume_used_bytes: cur.volume_used_bytes,
            volume_total_bytes: cur.volume_total_bytes,
            volume_used_pct: vol_pct,
        }
    }
}

/// Session-cumulative network statistics for tooltip/menu display.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SessionStats {
    pub elapsed_secs: f64,
    pub avg_down_bps: f64,
    pub avg_up_bps: f64,
    pub peak_down_bps: f64,
    pub peak_up_bps: f64,
    pub peak_total_bps: f64,
    pub total_in_bytes: u64,
    pub total_out_bytes: u64,
}

/// Complete real-time resource snapshot passed to both taskbar strip and flyout renderers.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ResourceSnapshot {
    pub cpu_pct: f32,
    pub cpu_user_pct: f32,
    pub cpu_system_pct: f32,
    pub memory: MemorySnapshot,
    pub disk: DiskSnapshot,
    pub net_up_bps: f64,
    pub net_down_bps: f64,
    pub net_total_in_bytes: u64,
    pub net_total_out_bytes: u64,
    /// v2.3: `true` when at least one selected adapter reports link-up.
    /// Drives the optional link-status dot (Pro feature).
    pub net_link_up: bool,
}

/// Formats an integer percentage like `"42%"` into a stack buffer with zero heap allocations.
pub fn format_pct(pct: f32) -> StackStr<8> {
    let v = pct.clamp(0.0, 100.0).round() as u32;
    let mut out = StackStr::<8>::empty();
    if v >= 100 {
        out.push_bytes(b"100%");
    } else if v >= 10 {
        out.push_byte(b'0' + (v / 10) as u8);
        out.push_byte(b'0' + (v % 10) as u8);
        out.push_byte(b'%');
    } else {
        out.push_byte(b'0' + v as u8);
        out.push_byte(b'%');
    }
    out
}

/// Formats an integer number like `"42"` without `%` (used in Heat Map cells).
pub fn format_int(val: f32) -> StackStr<8> {
    let v = val.clamp(0.0, 100.0).round() as u32;
    let mut out = StackStr::<8>::empty();
    if v >= 100 {
        out.push_bytes(b"100");
    } else if v >= 10 {
        out.push_byte(b'0' + (v / 10) as u8);
        out.push_byte(b'0' + (v % 10) as u8);
    } else {
        out.push_byte(b'0' + v as u8);
    }
    out
}

/// Formats `"10.4 / 16.0 GB"` into a stack buffer with zero heap allocations.
pub fn format_gb_pair(used_bytes: u64, total_bytes: u64) -> StackStr<32> {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let mut out = StackStr::<32>::empty();
    push_one_decimal(&mut out, used_bytes as f64 / GIB);
    out.push_bytes(b" / ");
    push_one_decimal(&mut out, total_bytes as f64 / GIB);
    out.push_bytes(b" GB");
    out
}

/// Formats compact `"CPU 42%  RAM 61%"` into a stack buffer with zero heap allocations.
#[allow(dead_code)]
pub fn format_cpu_ram_line(cpu_pct: f32, ram_pct: f32) -> StackStr<32> {
    let mut out = StackStr::<32>::empty();
    out.push_bytes(b"CPU ");
    let c = format_pct(cpu_pct);
    out.push_bytes(c.as_str().as_bytes());
    out.push_bytes(b"  RAM ");
    let r = format_pct(ram_pct);
    out.push_bytes(r.as_str().as_bytes());
    out
}

/// Formats compact `"↓ 12.4 MB/s"` or `"↑ 1.20 MB/s"` without heap allocation.
pub fn format_net_compact(down_bps: f64, up_bps: f64, unit: UnitMode) -> StackStr<32> {
    let mut out = StackStr::<32>::empty();
    if down_bps >= up_bps {
        out.push_bytes("↓ ".as_bytes());
        let s = format_speed(down_bps, unit);
        out.push_bytes(s.as_str().as_bytes());
    } else {
        out.push_bytes("↑ ".as_bytes());
        let s = format_speed(up_bps, unit);
        out.push_bytes(s.as_str().as_bytes());
    }
    out
}

fn push_one_decimal<const N: usize>(out: &mut StackStr<N>, val: f64) {
    let v = if val.is_finite() && val >= 0.0 {
        val
    } else {
        0.0
    };
    let scaled = (v * 10.0).round() as u64;
    let whole = scaled / 10;
    let frac = scaled % 10;

    let mut tmp = [0u8; 20];
    let mut idx = tmp.len();
    let mut n = whole;
    if n == 0 {
        out.push_byte(b'0');
    } else {
        while n > 0 {
            idx -= 1;
            tmp[idx] = b'0' + (n % 10) as u8;
            n /= 10;
        }
        out.push_bytes(&tmp[idx..]);
    }
    out.push_byte(b'.');
    out.push_byte(b'0' + frac as u8);
}

/// Maximum number of per-adapter rows carried to the flyout usage section.
/// Fixed capacity — the flyout never allocates for this data.
pub const MAX_USAGE_ROWS: usize = 8;

/// Latency sparkline length (matches `probe::LATENCY_HISTORY_LEN`).
pub const LATENCY_HISTORY_LEN: usize = 60;

/// One adapter's usage counters for the flyout (v2.3 data quota, Pro).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UsageRow {
    /// Interface index (`MIB_IF_ROW2::InterfaceIndex`).
    pub if_index: u32,
    /// Bytes received today.
    pub today: u64,
    /// Bytes received this ISO week.
    pub week: u64,
    /// Bytes received this month.
    pub month: u64,
}

/// Fixed-capacity, allocation-free usage totals for flyout rendering.
/// Refreshed at ~1 Hz by the UI layer; never built inside the tick path.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UsageView {
    /// Sum of `today` across all tracked adapters.
    pub total_today: u64,
    /// Sum of `week` across all tracked adapters.
    pub total_week: u64,
    /// Sum of `month` across all tracked adapters.
    pub total_month: u64,
    /// Per-adapter rows (up to [`MAX_USAGE_ROWS`], sorted by `if_index`).
    pub rows: [UsageRow; MAX_USAGE_ROWS],
    /// Number of valid entries in `rows`.
    pub row_count: usize,
}

/// Fixed-capacity latency probe view for the flyout (v2.3, Pro).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LatencyView {
    /// Latest RTT in milliseconds; `0.0` = no successful sample yet.
    pub rtt_ms: f32,
    /// RTT samples in ms, oldest→newest; only first `len` entries are valid.
    pub history: [f32; LATENCY_HISTORY_LEN],
    /// Number of valid entries in `history`.
    pub len: usize,
}

impl Default for LatencyView {
    fn default() -> Self {
        Self {
            rtt_ms: 0.0,
            history: [0.0; LATENCY_HISTORY_LEN],
            len: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_tracker_computes_accurate_user_and_system_utilization() {
        let mut tracker = CpuTracker::new();
        let p0 = tracker.update(CpuTimesRaw {
            idle_100ns: 1_000,
            kernel_100ns: 2_000,
            user_100ns: 500,
        });
        assert_eq!(p0.total_pct, 0.0);

        // +600 idle, +800 kernel (so 200 system), +200 user => total = 1000, busy = 400 (20% user, 20% sys)
        let p1 = tracker.update(CpuTimesRaw {
            idle_100ns: 1_600,
            kernel_100ns: 2_800,
            user_100ns: 700,
        });
        assert!((p1.total_pct - 40.0).abs() < 0.01);
        assert!((p1.user_pct - 20.0).abs() < 0.01);
        assert!((p1.system_pct - 20.0).abs() < 0.01);
    }

    #[test]
    fn memory_snapshot_computes_used_and_pct() {
        let total = 16 * 1024 * 1024 * 1024u64;
        let avail = 6 * 1024 * 1024 * 1024u64;
        let mem = MemorySnapshot::from_totals(total, avail);
        assert_eq!(mem.used_bytes, 10 * 1024 * 1024 * 1024u64);
        assert!((mem.used_pct - 62.5).abs() < 0.01);
        assert_eq!(
            format_gb_pair(mem.used_bytes, mem.total_bytes).as_str(),
            "10.0 / 16.0 GB"
        );
    }

    #[test]
    fn disk_tracker_computes_throughput_and_busy_pct() {
        let mut dt = DiskTracker::new();
        let _ = dt.update(
            DiskCountersRaw {
                bytes_read: 1_000_000,
                bytes_written: 500_000,
                busy_time_100ns: 10_000_000,
                has_io_counters: true,
                volume_used_bytes: 200_000_000_000,
                volume_total_bytes: 500_000_000_000,
            },
            1.0,
        );
        let snap = dt.update(
            DiskCountersRaw {
                bytes_read: 6_000_000,
                bytes_written: 2_500_000,
                busy_time_100ns: 12_500_000,
                has_io_counters: true,
                volume_used_bytes: 200_000_000_000,
                volume_total_bytes: 500_000_000_000,
            },
            1.0,
        );
        assert!((snap.read_bps - 5_000_000.0).abs() < 1e-3);
        assert!((snap.write_bps - 2_000_000.0).abs() < 1e-3);
        assert!((snap.activity_pct - 25.0).abs() < 0.1);
        assert!((snap.volume_used_pct - 40.0).abs() < 0.1);
    }

    #[test]
    fn stack_formatters_work_without_allocations() {
        assert_eq!(format_pct(0.0).as_str(), "0%");
        assert_eq!(format_pct(42.4).as_str(), "42%");
        assert_eq!(format_pct(100.0).as_str(), "100%");
        assert_eq!(format_int(42.4).as_str(), "42");
        assert_eq!(format_cpu_ram_line(42.0, 61.0).as_str(), "CPU 42%  RAM 61%");
    }

    #[test]
    fn display_mode_keys_round_trip() {
        for mode in [
            DisplayMode::ResourceMonitor,
            DisplayMode::NetSpeedOnly,
            DisplayMode::CompactPill,
            DisplayMode::CompactCard,
        ] {
            assert_eq!(DisplayMode::from_key(mode.as_key()), Some(mode));
        }
    }
}
