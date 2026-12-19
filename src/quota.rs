//! Usage ledger: cumulative per-adapter network byte counters with
//! day / rolling-week / rolling-month rollover, plus dependency-free
//! binary persistence to `%APPDATA%\NetSpeedBar\usage.dat`.
//!
//! This module is part of the BINARY crate (declared via `mod quota;` in
//! `main.rs`). It is intentionally free of Win32 types so it can be unit
//! tested without a message loop. All clock inputs are injected: the caller
//! computes a [`UsagePeriod`] once per tick (see [`period_from_unix`]) and
//! passes it to [`UsageLedger::rollover_check`] before calling
//! [`UsageLedger::record`].
//!
//! # Wiring notes for the parent agent
//! - Call `UsageLedger::load_or_new(&quota_path())` once at startup.
//! - Once per sampler tick: `ledger.rollover_check(period_from_unix(now))`
//!   then, for each sampled adapter, `ledger.record(if_index, rx_delta, tx_delta, period)`
//!   where `rx_delta`/`tx_delta` are the per-tick byte deltas the sampler
//!   already computes (in-octets delta / out-octets delta).
//! - Persist with `ledger.save(&path)` on graceful exit and optionally on a
//!   slow timer (e.g. every 60 s). All I/O happens off the per-tick path.
//! - [`UsageLedger::snapshot`] allocates (Vec + totals); call it when the
//!   flyout opens or at most once per second — never per tick.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::Path;

/// On-disk magic identifying a `NetSpeedBar` usage file.
const FILE_MAGIC: &[u8; 4] = b"NSBU";
/// On-disk format version. Bump when the record layout changes.
const FILE_VERSION: u8 = 1;

/// Day / week / month rollover markers for one instant in time.
///
/// All fields are opaque packed integers produced by
/// [`period_from_unix`]; they only need to compare equal/unequal, so the
/// exact packing is an implementation detail. They are persisted so a
/// ledger loaded from disk keeps rolling correctly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UsagePeriod {
    /// Packed day marker (days since Unix epoch, u32 — valid until 2106).
    pub day: u32,
    /// Packed ISO-week marker: `iso_year * 100 + iso_week` (1..=53).
    pub week: u32,
    /// Packed month marker: `year * 12 + (month - 1)`.
    pub month: u32,
}

/// Per-adapter accumulated counters.
///
/// `last_*` fields hold the [`UsagePeriod`] markers that were current when
/// the corresponding bucket was last reset. On [`UsageLedger::rollover_check`]
/// any bucket whose marker differs from the current period is zeroed and its
/// marker updated — a cheap three-way compare per adapter per tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AdapterUsage {
    /// Bytes received since local midnight.
    pub today: u64,
    /// Bytes received in the current ISO week (Mon–Sun).
    pub week: u64,
    /// Bytes received in the current calendar month.
    pub month: u64,
    /// Day marker the `today` bucket belongs to.
    pub last_day: u32,
    /// Week marker the `week` bucket belongs to.
    pub last_week: u32,
    /// Month marker the `month` bucket belongs to.
    pub last_month: u32,
}

/// Owned, allocation-allowed snapshot for UI display.
///
/// Produced by [`UsageLedger::snapshot`]; test-only — the UI path uses
/// [`UsageLedger::fill_usage_view`] which writes a fixed-capacity view with
/// no heap allocation.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UsageSnapshot {
    /// Sum of `today` across all tracked adapters.
    pub total_today: u64,
    /// Sum of `week` across all tracked adapters.
    pub total_week: u64,
    /// Sum of `month` across all tracked adapters.
    pub total_month: u64,
    /// Per-adapter rows, sorted by `if_index` (`BTreeMap` order).
    pub adapters: Vec<AdapterUsageRow>,
}

/// One row of [`UsageSnapshot::adapters`].
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdapterUsageRow {
    /// Interface index (`MIB_IF_ROW2::InterfaceIndex`).
    pub if_index: u32,
    /// Bytes received today on this adapter.
    pub today: u64,
    /// Bytes received this ISO week on this adapter.
    pub week: u64,
    /// Bytes received this month on this adapter.
    pub month: u64,
}

/// Cumulative usage counters per interface index.
///
/// `BTreeMap` keeps lookup/insert O(log n) with n = number of adapters seen
/// (typically < 16), which is comfortably within the per-tick budget and
/// avoids any heap churn once entries exist. New adapters allocate one map
/// node on first sight — that is a rare event, not a per-tick allocation.
#[derive(Debug, Default)]
pub struct UsageLedger {
    adapters: BTreeMap<u32, AdapterUsage>,
}

impl UsageLedger {
    /// Creates an empty ledger (no persisted state).
    pub fn new() -> Self {
        Self::default()
    }

    /// Loads a ledger from `path`, or returns a fresh empty ledger on any
    /// error (missing file, corrupt data, I/O failure). Never panics.
    pub fn load_or_new(path: &Path) -> Self {
        match Self::load(path) {
            Ok(ledger) => ledger,
            Err(_) => Self::new(),
        }
    }

    /// Parses a ledger from `path`. Returns `Err` on missing file, short
    /// reads, bad magic/version, or truncated records. Callers that need
    /// "fresh on any failure" should use [`UsageLedger::load_or_new`].
    pub fn load(path: &Path) -> io::Result<Self> {
        let bytes = std::fs::read(path)?;
        Self::parse(&bytes)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "malformed usage.dat"))
    }

    /// Accumulates one tick of byte deltas for `if_index`.
    ///
    /// Call [`UsageLedger::rollover_check`] first each tick so buckets reset
    /// on period boundaries. `rx_delta`/`tx_delta` are raw byte deltas
    /// (already unwrapped/saturating from the sampler); counters saturate at
    /// `u64::MAX` instead of wrapping. `period` must be the same
    /// [`UsagePeriod`] passed to `rollover_check` this tick — it stamps the
    /// period markers on newly created entries so a save/load round trip
    /// never persists marker-less counters that would survive a rollover.
    pub fn record(&mut self, if_index: u32, rx_delta: u64, tx_delta: u64, period: UsagePeriod) {
        let entry = self.adapters.entry(if_index).or_default();
        if entry.last_day == 0 && entry.last_week == 0 && entry.last_month == 0 {
            entry.last_day = period.day;
            entry.last_week = period.week;
            entry.last_month = period.month;
        }
        let delta = rx_delta.saturating_add(tx_delta);
        entry.today = entry.today.saturating_add(delta);
        entry.week = entry.week.saturating_add(delta);
        entry.month = entry.month.saturating_add(delta);
    }

    /// Resets `today`/`week`/`month` buckets whose stored period markers no
    /// longer match `period`. Call once per tick before `record` calls.
    ///
    /// Cost: one pass over the adapter map (typically < 16 entries), three
    /// integer compares each — no allocation, no I/O.
    pub fn rollover_check(&mut self, period: UsagePeriod) {
        for usage in self.adapters.values_mut() {
            // All-zero markers mean "never initialized" (fresh entry from
            // `record` before the first rollover). Adopt the current period
            // WITHOUT resetting so bytes recorded on the very first tick are
            // not discarded. Real day markers are days-since-epoch-derived
            // and never all-zero simultaneously in practice.
            if usage.last_day == 0 && usage.last_week == 0 && usage.last_month == 0 {
                usage.last_day = period.day;
                usage.last_week = period.week;
                usage.last_month = period.month;
                continue;
            }
            if usage.last_day != period.day {
                usage.today = 0;
                usage.last_day = period.day;
            }
            if usage.last_week != period.week {
                usage.week = 0;
                usage.last_week = period.week;
            }
            if usage.last_month != period.month {
                usage.month = 0;
                usage.last_month = period.month;
            }
        }
    }

    /// Returns an owned snapshot of all counters. Test-only — production UI
    /// uses [`UsageLedger::fill_usage_view`] (zero-alloc).
    #[cfg(test)]
    pub fn snapshot(&self) -> UsageSnapshot {
        let mut snap = UsageSnapshot {
            adapters: Vec::with_capacity(self.adapters.len()),
            ..UsageSnapshot::default()
        };
        for (&if_index, usage) in &self.adapters {
            snap.total_today = snap.total_today.saturating_add(usage.today);
            snap.total_week = snap.total_week.saturating_add(usage.week);
            snap.total_month = snap.total_month.saturating_add(usage.month);
            snap.adapters.push(AdapterUsageRow {
                if_index,
                today: usage.today,
                week: usage.week,
                month: usage.month,
            });
        }
        snap
    }

    /// Serializes the ledger and writes it atomically: bytes go to
    /// `path.with_extension("tmp")` (actually `usage.dat.tmp`) then are
    /// renamed over `path`. Returns `Err` on any I/O failure; the previous
    /// file is left intact if the temp write fails.
    ///
    /// The temp name appends `.tmp` to the full file name so `usage.dat`
    /// becomes `usage.dat.tmp` — rename within the same directory is atomic
    /// on Windows for same-volume moves.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let bytes = self.serialize();
        let tmp = tmp_path_for(path);
        {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(&bytes)?;
            f.sync_all()?;
        }
        // Atomic-ish replace: std::fs::rename on Windows uses MoveFileExW
        // with REPLACE_EXISTING via the std implementation.
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Fills a fixed-capacity [`crate::resources::UsageView`] directly from
    /// internal counters — NO heap allocation. Intended for the ~1 Hz UI
    /// refresh; safe to call every tick if needed (`BTreeMap` walk, <16 rows).
    pub fn fill_usage_view(&self, out: &mut crate::resources::UsageView) {
        use crate::resources::{MAX_USAGE_ROWS, UsageRow};
        out.total_today = 0;
        out.total_week = 0;
        out.total_month = 0;
        out.row_count = 0;
        for (&if_index, usage) in &self.adapters {
            out.total_today = out.total_today.saturating_add(usage.today);
            out.total_week = out.total_week.saturating_add(usage.week);
            out.total_month = out.total_month.saturating_add(usage.month);
            if out.row_count < MAX_USAGE_ROWS {
                out.rows[out.row_count] = UsageRow {
                    if_index,
                    today: usage.today,
                    week: usage.week,
                    month: usage.month,
                };
                out.row_count += 1;
            }
        }
    }

    /// Returns the number of tracked adapters (tests only).
    #[cfg(test)]
    pub fn adapter_count(&self) -> usize {
        self.adapters.len()
    }

    /// Test/diagnostic accessor for one adapter's counters.
    #[cfg(test)]
    fn get(&self, if_index: u32) -> Option<&AdapterUsage> {
        self.adapters.get(&if_index)
    }

    /// Serializes to the on-disk format. Layout (all little-endian):
    ///
    /// ```text
    /// [0..4]   magic "NSBU"
    /// [4]      version u8 (=1)
    /// [5..9]   record count u32
    /// per record (40 bytes):
    ///   if_index   u32
    ///   today      u64
    ///   week       u64
    ///   month      u64
    ///   last_day   u32
    ///   last_week  u32
    ///   last_month u32
    /// ```
    fn serialize(&self) -> Vec<u8> {
        let count = self.adapters.len() as u32;
        let mut out = Vec::with_capacity(9 + self.adapters.len() * 40);
        out.extend_from_slice(FILE_MAGIC);
        out.push(FILE_VERSION);
        out.extend_from_slice(&count.to_le_bytes());
        for (&if_index, u) in &self.adapters {
            out.extend_from_slice(&if_index.to_le_bytes());
            out.extend_from_slice(&u.today.to_le_bytes());
            out.extend_from_slice(&u.week.to_le_bytes());
            out.extend_from_slice(&u.month.to_le_bytes());
            out.extend_from_slice(&u.last_day.to_le_bytes());
            out.extend_from_slice(&u.last_week.to_le_bytes());
            out.extend_from_slice(&u.last_month.to_le_bytes());
        }
        out
    }

    /// Parses serialized bytes. Returns `None` on any structural problem
    /// (bad magic, bad version, truncated record, trailing garbage is
    /// tolerated only if it is zero bytes — strict length check instead).
    fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 9 || &bytes[0..4] != FILE_MAGIC || bytes[4] != FILE_VERSION {
            return None;
        }
        let count = u32::from_le_bytes(bytes[5..9].try_into().ok()?) as usize;
        let expected = 9usize.checked_add(count.checked_mul(40)?)?;
        if bytes.len() != expected {
            return None;
        }
        let mut adapters = BTreeMap::new();
        let mut off = 9usize;
        for _ in 0..count {
            let rec = bytes.get(off..off + 40)?;
            let if_index = u32::from_le_bytes(rec[0..4].try_into().ok()?);
            let today = u64::from_le_bytes(rec[4..12].try_into().ok()?);
            let week = u64::from_le_bytes(rec[12..20].try_into().ok()?);
            let month = u64::from_le_bytes(rec[20..28].try_into().ok()?);
            let last_day = u32::from_le_bytes(rec[28..32].try_into().ok()?);
            let last_week = u32::from_le_bytes(rec[32..36].try_into().ok()?);
            let last_month = u32::from_le_bytes(rec[36..40].try_into().ok()?);
            adapters.insert(
                if_index,
                AdapterUsage {
                    today,
                    week,
                    month,
                    last_day,
                    last_week,
                    last_month,
                },
            );
            off += 40;
        }
        Some(Self { adapters })
    }
}

/// Computes the `path` for the atomic temp file: appends `.tmp` to the full
/// file name (`usage.dat` -> `usage.dat.tmp`) so the rename stays on the
/// same volume/directory.
fn tmp_path_for(path: &Path) -> std::path::PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".tmp");
    std::path::PathBuf::from(name)
}

// ---------------------------------------------------------------------------
// Calendar helpers (pure; no Windows types, no std::time dependency)
// ---------------------------------------------------------------------------

/// Days-from-civil algorithm (Howard Hinnant, public domain). Returns the
/// number of days since 1970-01-01 for the given proleptic-Gregorian date.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400; // [0, 399]
    let mp = (i64::from(m) + 9) % 12; // Mar=0..Feb=11
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Inverse of [`days_from_civil`]: returns (year, month, day) for a
/// days-since-epoch value.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32; // [1, 12]
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// ISO-8601 week number (1..=53) and ISO week-numbering year for a date.
fn iso_week(y: i64, m: u32, d: u32) -> (i64, u32) {
    // Weekday: 0 = Monday .. 6 = Sunday for the given date.
    let days = days_from_civil(y, m, d);
    // 1970-01-01 was a Thursday. weekday Mon=0: (days + 3) mod 7 gives Mon=0? Check:
    // days=0 -> Thursday. Thursday should be 3 (Mon=0,Tue=1,Wed=2,Thu=3). Yes.
    let weekday = (days + 3).rem_euclid(7); // 0=Mon .. 6=Sun
    // Thursday of this week determines the ISO year.
    let thursday = days + (3 - weekday);
    let (iso_y, _, _) = civil_from_days(thursday);
    let jan4 = days_from_civil(iso_y, 1, 4);
    let jan4_weekday = (jan4 + 3).rem_euclid(7);
    let week1_monday = jan4 - jan4_weekday;
    let week = ((thursday - week1_monday) / 7 + 1) as u32;
    (iso_y, week)
}

/// Converts Unix seconds to a [`UsagePeriod`]. Pure function — unit tested
/// against known calendar dates. Caller passes `SystemTime::now()` secs once
/// per tick; cost is a few dozen integer ops.
pub fn period_from_unix(unix_secs: u64) -> UsagePeriod {
    let days = (unix_secs / 86_400) as i64;
    let (y, m, d) = civil_from_days(days);
    let (iso_y, iso_w) = iso_week(y, m, d);
    UsagePeriod {
        day: days.rem_euclid(1_000_000) as u32, // low bits of days-since-epoch
        week: (iso_y as u32) * 100 + iso_w,
        month: (y as u32) * 12 + (m - 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn period(y: i64, m: u32, d: u32) -> UsagePeriod {
        let days = days_from_civil(y, m, d);
        let secs = (days * 86_400) as u64; // noon would also work; midnight is fine
        period_from_unix(secs)
    }

    #[test]
    fn period_markers_are_stable_within_a_day() {
        let midnight = period(2025, 1, 15);
        let noon = period_from_unix(days_from_civil(2025, 1, 15) as u64 * 86_400 + 43_200);
        assert_eq!(midnight, noon);
    }

    #[test]
    fn day_marker_changes_across_midnight() {
        let d1 = period(2025, 1, 15);
        let d2 = period(2025, 1, 16);
        assert_ne!(d1.day, d2.day);
        assert_eq!(d1.week, d2.week);
        assert_eq!(d1.month, d2.month);
    }

    #[test]
    fn week_marker_changes_on_iso_week_boundary() {
        // 2025-01-05 is Sunday (ISO week 1 of 2025); 2025-01-06 Monday starts week 2.
        let sun = period(2025, 1, 5);
        let mon = period(2025, 1, 6);
        assert_ne!(sun.week, mon.week);
        assert_eq!(sun.month, mon.month);
        assert_ne!(sun.day, mon.day);
    }

    #[test]
    fn iso_week_year_boundary_uses_thursday_rule() {
        // 2021-01-01 is Friday -> belongs to ISO week 53 of 2020.
        // 2020-12-31 Thursday -> ISO week 53 of 2020.
        // 2021-01-04 Monday -> ISO week 1 of 2021.
        let a = period(2020, 12, 31);
        let b = period(2021, 1, 1);
        let c = period(2021, 1, 4);
        assert_eq!(a.week, b.week); // same ISO week despite different calendar years
        assert_ne!(a.week, c.week);
        // Sanity: week markers embed iso_year*100+week; check via civil helper.
        let (y, w) = iso_week(2021, 1, 1);
        assert_eq!((y, w), (2020, 53));
        let (y2, w2) = iso_week(2021, 1, 4);
        assert_eq!((y2, w2), (2021, 1));
    }

    #[test]
    fn month_marker_changes_across_month_boundary() {
        let jan = period(2025, 1, 31);
        let feb = period(2025, 2, 1);
        assert_ne!(jan.month, feb.month);
    }

    #[test]
    fn record_accumulates_rx_and_tx() {
        let mut l = UsageLedger::new();
        let p = period(2025, 6, 10);
        l.rollover_check(p);
        l.record(7, 100, 40, p);
        l.record(7, 60, 10, p);
        let u = l.get(7).unwrap();
        assert_eq!(u.today, 210);
        assert_eq!(u.week, 210);
        assert_eq!(u.month, 210);
    }

    #[test]
    fn rollover_resets_only_changed_buckets() {
        let mut l = UsageLedger::new();
        let d1 = period(2025, 6, 10); // Tuesday
        l.rollover_check(d1);
        l.record(7, 100, 0, d1);

        // Same day, later tick: nothing resets.
        l.rollover_check(d1);
        l.record(7, 50, 0, d1);
        assert_eq!(l.get(7).unwrap().today, 150);

        // Next day: today resets, week/month keep accumulating.
        let d2 = period(2025, 6, 11);
        l.rollover_check(d2);
        l.record(7, 25, 0, d2);
        let u = l.get(7).unwrap();
        assert_eq!(u.today, 25);
        assert_eq!(u.week, 175);
        assert_eq!(u.month, 175);

        // Next ISO week (Mon 2025-06-16): week resets too.
        let w2 = period(2025, 6, 16);
        l.rollover_check(w2);
        l.record(7, 5, 0, w2);
        let u = l.get(7).unwrap();
        assert_eq!(u.today, 5);
        assert_eq!(u.week, 5);
        assert_eq!(u.month, 180);

        // Next month (2025-07-01): month resets.
        let m2 = period(2025, 7, 1);
        l.rollover_check(m2);
        l.record(7, 1, 0, m2);
        let u = l.get(7).unwrap();
        assert_eq!(u.today, 1);
        assert_eq!(u.week, 1);
        assert_eq!(u.month, 1);
    }

    #[test]
    fn first_tick_bytes_survive_until_markers_initialized() {
        // record() stamps the period markers itself, so bytes recorded on
        // the very first tick are never discarded by a later rollover.
        let mut l = UsageLedger::new();
        let p = period(2025, 6, 10);
        l.record(9, 10, 0, p);
        l.rollover_check(p);
        l.record(9, 10, 0, p);
        assert_eq!(l.get(9).unwrap().today, 20);
        assert_eq!(l.get(9).unwrap().last_day, period(2025, 6, 10).day);
    }

    #[test]
    fn snapshot_totals_and_rows() {
        let mut l = UsageLedger::new();
        let p = period(2025, 6, 10);
        l.rollover_check(p);
        l.record(2, 100, 50, p);
        l.record(7, 200, 100, p);
        l.record(2, 10, 5, p);
        let snap = l.snapshot();
        assert_eq!(snap.total_today, 465);
        assert_eq!(snap.total_week, 465);
        assert_eq!(snap.total_month, 465);
        assert_eq!(snap.adapters.len(), 2);
        assert_eq!(snap.adapters[0].if_index, 2);
        assert_eq!(snap.adapters[0].today, 165);
        assert_eq!(snap.adapters[1].if_index, 7);
        assert_eq!(snap.adapters[1].today, 300);
    }

    #[test]
    fn save_load_round_trip() {
        let dir = std::env::temp_dir().join(format!(
            "netspeedbar_quota_test_{}_{:?}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("usage.dat");

        let mut l = UsageLedger::new();
        let p = period(2025, 6, 10);
        l.rollover_check(p);
        l.record(7, 1_000, 500, p);
        l.record(12, 2_000, 0, p);
        l.save(&path).unwrap();

        let loaded = UsageLedger::load(&path).unwrap();
        assert_eq!(loaded.adapter_count(), 2);
        assert_eq!(loaded.get(7).unwrap().today, 1_500);
        assert_eq!(loaded.get(12).unwrap().month, 2_000);
        // Markers survive the round trip so rollover still works.
        let mut loaded = loaded;
        loaded.rollover_check(period(2025, 6, 11));
        assert_eq!(loaded.get(7).unwrap().today, 0);
        assert_eq!(loaded.get(7).unwrap().week, 1_500);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_or_new_on_garbage_is_fresh_and_never_panics() {
        let dir = std::env::temp_dir().join(format!(
            "netspeedbar_quota_garbage_{}_{:?}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("usage.dat");
        std::fs::write(&path, b"\xDE\xAD\xBE\xEF not a usage file at all").unwrap();
        let l = UsageLedger::load_or_new(&path);
        assert_eq!(l.adapter_count(), 0);

        // Truncated-but-valid-magic file.
        std::fs::write(&path, b"NSBU\x01\x02\x00").unwrap();
        assert_eq!(UsageLedger::load_or_new(&path).adapter_count(), 0);

        // Missing file entirely.
        let missing = dir.join("nope.dat");
        assert_eq!(UsageLedger::load_or_new(&missing).adapter_count(), 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn adapters_are_isolated() {
        let mut l = UsageLedger::new();
        l.rollover_check(period(2025, 6, 10));
        l.record(1, 100, 0, period(2025, 6, 10));
        l.record(2, 200, 0, period(2025, 6, 10));
        assert_eq!(l.get(1).unwrap().today, 100);
        assert_eq!(l.get(2).unwrap().today, 200);
    }

    #[test]
    fn counters_saturate_instead_of_wrapping() {
        let mut l = UsageLedger::new();
        l.rollover_check(period(2025, 6, 10));
        l.record(1, u64::MAX, u64::MAX, period(2025, 6, 10));
        assert_eq!(l.get(1).unwrap().today, u64::MAX);
    }
}
