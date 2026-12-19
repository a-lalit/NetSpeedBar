#![forbid(unsafe_code)]

use std::time::Duration;

pub const IF_TYPE_ETHERNET_CSMACD: u32 = 6;
pub const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
pub const IF_TYPE_IEEE80211: u32 = 71;
pub const IF_TYPE_TUNNEL: u32 = 131;
pub const IF_TYPE_WWANPP: u32 = 243;
pub const IF_TYPE_WWANPP2: u32 = 244;

/// Default threshold above which an elapsed interval is treated as sleep/resume rather than a rate tick.
pub const DEFAULT_MAX_ELAPSED_SECS: f64 = 10.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterInfo {
    pub luid: u64,
    pub index: u32,
    pub name: String,
    pub description: String,
    pub if_type: u32,
    pub oper_status_up: bool,
    pub is_loopback: bool,
    pub is_tunnel: bool,
    pub is_hardware: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InterfaceSample {
    pub luid: u64,
    pub in_octets: u64,
    pub out_octets: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RateSnapshot {
    pub up_bps: f64,
    pub down_bps: f64,
    pub total_in_bytes: u64,
    pub total_out_bytes: u64,
}

/// Per-adapter instantaneous rate plus session totals for breakdown display.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AdapterRate {
    pub luid: u64,
    pub down_bps: f64,
    pub up_bps: f64,
    pub total_in_bytes: u64,
    pub total_out_bytes: u64,
    pub peak_total_bps: f64,
}

#[derive(Debug, Clone, Copy, Default)]
struct AdapterTotal {
    luid: u64,
    total_in: u64,
    total_out: u64,
    peak_total_bps: f64,
}

#[derive(Debug, Clone)]
pub struct RateTracker {
    prev: Vec<(u64, u64, u64)>,
    next: Vec<(u64, u64, u64)>,
    adapter_totals: Vec<AdapterTotal>,
    adapter_rates: Vec<AdapterRate>,
    /// Byte deltas (luid, in, out) from the most recent `update*` call.
    /// Empty on the baseline/invalid-elapsed tick. Used by the v2.3 quota ledger.
    adapter_deltas: Vec<(u64, u64, u64)>,
    initialized: bool,
    smoothing_alpha: f64,
    max_elapsed_secs: f64,
    up_bps: f64,
    down_bps: f64,
    total_in_bytes: u64,
    total_out_bytes: u64,
}

/// Returns true if an adapter should be included in Auto aggregation mode.
pub fn is_auto_eligible(info: &AdapterInfo) -> bool {
    info.oper_status_up
        && !info.is_loopback
        && !info.is_tunnel
        && info.is_hardware
        && matches!(
            info.if_type,
            IF_TYPE_ETHERNET_CSMACD | IF_TYPE_IEEE80211 | IF_TYPE_WWANPP | IF_TYPE_WWANPP2
        )
}

impl RateTracker {
    pub fn new(smoothing_alpha: f64) -> Self {
        Self {
            prev: Vec::with_capacity(16),
            next: Vec::with_capacity(16),
            adapter_totals: Vec::with_capacity(16),
            adapter_rates: Vec::with_capacity(16),
            adapter_deltas: Vec::with_capacity(16),
            initialized: false,
            smoothing_alpha: smoothing_alpha.clamp(0.0, 0.95),
            max_elapsed_secs: DEFAULT_MAX_ELAPSED_SECS,
            up_bps: 0.0,
            down_bps: 0.0,
            total_in_bytes: 0,
            total_out_bytes: 0,
        }
    }

    pub fn reset_baselines(&mut self) {
        self.prev.clear();
        self.next.clear();
        self.adapter_rates.clear();
        self.initialized = false;
        self.up_bps = 0.0;
        self.down_bps = 0.0;
    }

    /// Clears session-cumulative byte totals and per-adapter breakdown state.
    pub fn reset_session_totals(&mut self) {
        self.total_in_bytes = 0;
        self.total_out_bytes = 0;
        self.adapter_totals.clear();
        self.adapter_rates.clear();
    }

    pub fn adapter_rates(&self) -> &[AdapterRate] {
        &self.adapter_rates
    }

    /// Per-adapter byte deltas from the last `update*` call: `(luid, in_bytes, out_bytes)`.
    /// Empty when the tick was a baseline reset or had invalid elapsed time.
    pub fn adapter_deltas(&self) -> &[(u64, u64, u64)] {
        &self.adapter_deltas
    }

    pub fn set_smoothing(&mut self, alpha: f64) {
        self.smoothing_alpha = if alpha.is_finite() {
            alpha.clamp(0.0, 0.90)
        } else {
            0.0
        };
    }

    #[allow(dead_code)]
    pub const fn total_in_bytes(&self) -> u64 {
        self.total_in_bytes
    }

    #[allow(dead_code)]
    pub const fn total_out_bytes(&self) -> u64 {
        self.total_out_bytes
    }

    pub fn update(&mut self, samples: &[InterfaceSample], elapsed: Duration) -> RateSnapshot {
        self.update_secs(samples, elapsed.as_secs_f64())
    }

    pub fn update_secs(&mut self, samples: &[InterfaceSample], elapsed_secs: f64) -> RateSnapshot {
        self.next.clear();
        for s in samples {
            self.next.push((s.luid, s.in_octets, s.out_octets));
        }
        self.adapter_deltas.clear();

        let valid_elapsed =
            elapsed_secs.is_finite() && elapsed_secs > 0.0 && elapsed_secs <= self.max_elapsed_secs;

        if !self.initialized || !valid_elapsed {
            std::mem::swap(&mut self.prev, &mut self.next);
            self.initialized = true;
            self.up_bps = 0.0;
            self.down_bps = 0.0;
            return RateSnapshot {
                up_bps: 0.0,
                down_bps: 0.0,
                total_in_bytes: self.total_in_bytes,
                total_out_bytes: self.total_out_bytes,
            };
        }

        let mut delta_in: u64 = 0;
        let mut delta_out: u64 = 0;
        self.adapter_rates.clear();

        for s in samples {
            let mut din = 0u64;
            let mut dout = 0u64;
            if let Some(&(_, prev_in, prev_out)) =
                self.prev.iter().find(|&&(luid, _, _)| luid == s.luid)
            {
                if s.in_octets >= prev_in {
                    din = s.in_octets - prev_in;
                }
                if s.out_octets >= prev_out {
                    dout = s.out_octets - prev_out;
                }
            }
            delta_in = delta_in.saturating_add(din);
            delta_out = delta_out.saturating_add(dout);
            self.adapter_deltas.push((s.luid, din, dout));

            let total_idx =
                if let Some(idx) = self.adapter_totals.iter().position(|t| t.luid == s.luid) {
                    idx
                } else {
                    self.adapter_totals.push(AdapterTotal {
                        luid: s.luid,
                        ..AdapterTotal::default()
                    });
                    self.adapter_totals.len() - 1
                };
            let total = &mut self.adapter_totals[total_idx];
            total.total_in = total.total_in.saturating_add(din);
            total.total_out = total.total_out.saturating_add(dout);
            let inst_total = din.saturating_add(dout) as f64 / elapsed_secs;
            if inst_total > total.peak_total_bps {
                total.peak_total_bps = inst_total;
            }
            self.adapter_rates.push(AdapterRate {
                luid: s.luid,
                down_bps: din as f64 / elapsed_secs,
                up_bps: dout as f64 / elapsed_secs,
                total_in_bytes: total.total_in,
                total_out_bytes: total.total_out,
                peak_total_bps: total.peak_total_bps,
            });
        }

        std::mem::swap(&mut self.prev, &mut self.next);
        self.total_in_bytes = self.total_in_bytes.saturating_add(delta_in);
        self.total_out_bytes = self.total_out_bytes.saturating_add(delta_out);

        let raw_down = delta_in as f64 / elapsed_secs;
        let raw_up = delta_out as f64 / elapsed_secs;

        if self.smoothing_alpha > 0.0 {
            let keep = self.smoothing_alpha;
            let weight = 1.0 - keep;
            self.down_bps = self.down_bps * keep + raw_down * weight;
            self.up_bps = self.up_bps * keep + raw_up * weight;
        } else {
            self.down_bps = raw_down;
            self.up_bps = raw_up;
        }

        RateSnapshot {
            up_bps: self.up_bps,
            down_bps: self.down_bps,
            total_in_bytes: self.total_in_bytes,
            total_out_bytes: self.total_out_bytes,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_adapter(
        if_type: u32,
        oper_status_up: bool,
        is_loopback: bool,
        is_tunnel: bool,
        is_hardware: bool,
    ) -> AdapterInfo {
        AdapterInfo {
            luid: 1,
            index: 1,
            name: String::from("Adapter"),
            description: String::from("Desc"),
            if_type,
            oper_status_up,
            is_loopback,
            is_tunnel,
            is_hardware,
        }
    }

    #[test]
    fn auto_filter_table() {
        let cases = [
            (
                "wifi up hardware",
                mk_adapter(IF_TYPE_IEEE80211, true, false, false, true),
                true,
            ),
            (
                "ethernet up hardware",
                mk_adapter(IF_TYPE_ETHERNET_CSMACD, true, false, false, true),
                true,
            ),
            (
                "wwanpp up hardware",
                mk_adapter(IF_TYPE_WWANPP, true, false, false, true),
                true,
            ),
            (
                "wwanpp2 up hardware",
                mk_adapter(IF_TYPE_WWANPP2, true, false, false, true),
                true,
            ),
            (
                "wifi down",
                mk_adapter(IF_TYPE_IEEE80211, false, false, false, true),
                false,
            ),
            (
                "loopback",
                mk_adapter(IF_TYPE_SOFTWARE_LOOPBACK, true, true, false, false),
                false,
            ),
            (
                "loopback flagged hardware",
                mk_adapter(IF_TYPE_ETHERNET_CSMACD, true, true, false, true),
                false,
            ),
            (
                "tunnel",
                mk_adapter(IF_TYPE_TUNNEL, true, false, true, false),
                false,
            ),
            (
                "tunnel flagged hardware",
                mk_adapter(IF_TYPE_ETHERNET_CSMACD, true, false, true, true),
                false,
            ),
            (
                "virtual switch / hyper-v (not hardware)",
                mk_adapter(IF_TYPE_ETHERNET_CSMACD, true, false, false, false),
                false,
            ),
            (
                "unknown virtual type",
                mk_adapter(1, true, false, false, true),
                false,
            ),
        ];

        for (label, info, expected) in cases {
            assert_eq!(is_auto_eligible(&info), expected, "case: {label}");
        }
    }

    #[test]
    fn first_sample_gives_zero() {
        let mut tracker = RateTracker::new(0.0);
        let snap = tracker.update(
            &[InterfaceSample {
                luid: 10,
                in_octets: 50_000,
                out_octets: 20_000,
            }],
            Duration::from_secs(1),
        );
        assert_eq!(snap.down_bps, 0.0);
        assert_eq!(snap.up_bps, 0.0);
        assert_eq!(snap.total_in_bytes, 0);
        assert_eq!(snap.total_out_bytes, 0);
    }

    #[test]
    fn steady_rate_uses_real_elapsed_time() {
        let mut tracker = RateTracker::new(0.0);
        let _ = tracker.update(
            &[InterfaceSample {
                luid: 10,
                in_octets: 1_000,
                out_octets: 500,
            }],
            Duration::from_secs(1),
        );
        // 1.25 seconds elapsed, +2500 in, +1250 out => 2000 B/s down, 1000 B/s up
        let snap = tracker.update(
            &[InterfaceSample {
                luid: 10,
                in_octets: 3_500,
                out_octets: 1_750,
            }],
            Duration::from_millis(1250),
        );
        assert!((snap.down_bps - 2000.0).abs() < 1e-6);
        assert!((snap.up_bps - 1000.0).abs() < 1e-6);
        assert_eq!(snap.total_in_bytes, 2_500);
        assert_eq!(snap.total_out_bytes, 1_250);
    }

    #[test]
    fn counter_reset_and_wrap_give_zero_without_spike() {
        let mut tracker = RateTracker::new(0.0);
        let _ = tracker.update(
            &[InterfaceSample {
                luid: 10,
                in_octets: u64::MAX - 100,
                out_octets: 10_000,
            }],
            Duration::from_secs(1),
        );
        // Both wrap (u64::MAX - 100 -> 50) and reset (10_000 -> 200) yield 0 for that tick.
        let snap = tracker.update(
            &[InterfaceSample {
                luid: 10,
                in_octets: 50,
                out_octets: 200,
            }],
            Duration::from_secs(1),
        );
        assert_eq!(snap.down_bps, 0.0);
        assert_eq!(snap.up_bps, 0.0);
        assert_eq!(snap.total_in_bytes, 0);
        assert_eq!(snap.total_out_bytes, 0);

        // Next tick resumes cleanly from updated baselines (50, 200).
        let snap2 = tracker.update(
            &[InterfaceSample {
                luid: 10,
                in_octets: 1_050,
                out_octets: 700,
            }],
            Duration::from_secs(1),
        );
        assert!((snap2.down_bps - 1000.0).abs() < 1e-6);
        assert!((snap2.up_bps - 500.0).abs() < 1e-6);
    }

    #[test]
    fn zero_or_negative_elapsed_gives_zero() {
        let mut tracker = RateTracker::new(0.0);
        let _ = tracker.update_secs(
            &[InterfaceSample {
                luid: 10,
                in_octets: 1_000,
                out_octets: 1_000,
            }],
            1.0,
        );
        let snap_zero = tracker.update_secs(
            &[InterfaceSample {
                luid: 10,
                in_octets: 5_000,
                out_octets: 5_000,
            }],
            0.0,
        );
        assert_eq!(snap_zero.down_bps, 0.0);
        assert_eq!(snap_zero.up_bps, 0.0);

        let snap_neg = tracker.update_secs(
            &[InterfaceSample {
                luid: 10,
                in_octets: 9_000,
                out_octets: 9_000,
            }],
            -0.5,
        );
        assert_eq!(snap_neg.down_bps, 0.0);
        assert_eq!(snap_neg.up_bps, 0.0);
    }

    #[test]
    fn long_gap_after_sleep_gives_no_spike() {
        let mut tracker = RateTracker::new(0.0);
        let _ = tracker.update_secs(
            &[InterfaceSample {
                luid: 10,
                in_octets: 1_000,
                out_octets: 1_000,
            }],
            1.0,
        );
        // Simulate 1-hour sleep followed by wake with large byte accumulation.
        let snap = tracker.update_secs(
            &[InterfaceSample {
                luid: 10,
                in_octets: 500_000_000,
                out_octets: 100_000_000,
            }],
            3600.0,
        );
        assert_eq!(snap.down_bps, 0.0);
        assert_eq!(snap.up_bps, 0.0);

        // Next 1s tick uses the post-sleep baseline cleanly.
        let snap2 = tracker.update_secs(
            &[InterfaceSample {
                luid: 10,
                in_octets: 500_002_000,
                out_octets: 100_001_000,
            }],
            1.0,
        );
        assert!((snap2.down_bps - 2000.0).abs() < 1e-6);
        assert!((snap2.up_bps - 1000.0).abs() < 1e-6);
    }

    #[test]
    fn adapter_deltas_exposed_per_tick() {
        let mut tracker = RateTracker::new(0.0);
        let _ = tracker.update_secs(
            &[
                InterfaceSample {
                    luid: 1,
                    in_octets: 1_000,
                    out_octets: 100,
                },
                InterfaceSample {
                    luid: 2,
                    in_octets: 5_000,
                    out_octets: 500,
                },
            ],
            1.0,
        );
        // Baseline tick: no deltas yet.
        assert_eq!(tracker.adapter_deltas(), []);

        let _ = tracker.update_secs(
            &[
                InterfaceSample {
                    luid: 1,
                    in_octets: 3_000,
                    out_octets: 900,
                },
                InterfaceSample {
                    luid: 2,
                    in_octets: 9_000,
                    out_octets: 1_500,
                },
            ],
            1.0,
        );
        let deltas = tracker.adapter_deltas();
        assert_eq!(deltas.len(), 2);
        assert!(deltas.contains(&(1, 2_000, 800)));
        assert!(deltas.contains(&(2, 4_000, 1_000)));
    }

    #[test]
    fn adapter_appears_and_disappears_between_ticks() {
        let mut tracker = RateTracker::new(0.0);
        let _ = tracker.update_secs(
            &[InterfaceSample {
                luid: 1,
                in_octets: 1_000,
                out_octets: 100,
            }],
            1.0,
        );

        // Adapter 2 appears mid-run with huge historical counter: must not spike!
        let snap1 = tracker.update_secs(
            &[
                InterfaceSample {
                    luid: 1,
                    in_octets: 2_000,
                    out_octets: 300,
                },
                InterfaceSample {
                    luid: 2,
                    in_octets: 99_000_000,
                    out_octets: 88_000_000,
                },
            ],
            1.0,
        );
        assert!((snap1.down_bps - 1000.0).abs() < 1e-6);
        assert!((snap1.up_bps - 200.0).abs() < 1e-6);

        // Adapter 1 disappears, adapter 2 continues.
        let snap2 = tracker.update_secs(
            &[InterfaceSample {
                luid: 2,
                in_octets: 99_004_000,
                out_octets: 88_001_500,
            }],
            1.0,
        );
        assert!((snap2.down_bps - 4000.0).abs() < 1e-6);
        assert!((snap2.up_bps - 1500.0).abs() < 1e-6);

        // Explicit baseline reset (e.g. on sleep/resume) makes next tick return 0.
        tracker.reset_baselines();
        let snap3 = tracker.update_secs(
            &[InterfaceSample {
                luid: 2,
                in_octets: 99_009_000,
                out_octets: 88_005_500,
            }],
            1.0,
        );
        assert_eq!(snap3.down_bps, 0.0);
        assert_eq!(snap3.up_bps, 0.0);
    }
}
