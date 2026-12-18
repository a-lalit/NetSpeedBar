#![forbid(unsafe_code)]

pub const HISTORY_LEN: usize = 48;

/// Fixed-size ring buffer storing recent normalized or percentage samples without heap allocation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RingHistory<const N: usize> {
    buf: [f32; N],
    head: usize,
    len: usize,
    max: f32,
}

impl<const N: usize> Default for RingHistory<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> RingHistory<N> {
    pub const fn new() -> Self {
        Self {
            buf: [0.0; N],
            head: 0,
            len: 0,
            max: 0.0,
        }
    }

    pub fn push(&mut self, value: f32) {
        if N == 0 {
            return;
        }
        let v = if value.is_finite() { value } else { 0.0 };
        let evicting_peak =
            self.len == N && self.max > 0.0 && self.buf[self.head].to_bits() == self.max.to_bits();
        self.buf[self.head] = v;
        self.head = (self.head + 1) % N;
        if self.len < N {
            self.len += 1;
        }
        if evicting_peak {
            let mut m = 0.0f32;
            for &sample in &self.buf {
                if sample > m {
                    m = sample;
                }
            }
            self.max = m;
        } else if v > self.max {
            self.max = v;
        }
    }

    pub const fn len(&self) -> usize {
        self.len
    }

    #[allow(dead_code)]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Returns the i-th oldest sample (`0` = oldest, `len - 1` = newest).
    pub fn get(&self, idx: usize) -> f32 {
        if idx >= self.len || N == 0 {
            return 0.0;
        }
        let start = if self.len == N { self.head } else { 0 };
        self.buf[(start + idx) % N]
    }

    #[allow(dead_code)]
    pub fn latest(&self) -> f32 {
        if self.len == 0 {
            0.0
        } else {
            self.get(self.len - 1)
        }
    }

    pub const fn max_value(&self) -> f32 {
        self.max
    }

    #[allow(dead_code)]
    pub fn clear(&mut self) {
        self.buf = [0.0; N];
        self.head = 0;
        self.len = 0;
        self.max = 0.0;
    }
}

/// Chronological snapshot of every history stream used for render dirty-checking.
/// Stored as fixed arrays so comparisons stay allocation-free and O(1) per sample.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HistorySignature {
    pub cpu_pct: [f32; HISTORY_LEN],
    pub cpu_user_pct: [f32; HISTORY_LEN],
    pub cpu_sys_pct: [f32; HISTORY_LEN],
    pub ram_pct: [f32; HISTORY_LEN],
    pub disk_pct: [f32; HISTORY_LEN],
    pub net_down_bps: [f32; HISTORY_LEN],
    pub net_up_bps: [f32; HISTORY_LEN],
}

impl HistorySignature {
    pub const fn new() -> Self {
        Self {
            cpu_pct: [0.0; HISTORY_LEN],
            cpu_user_pct: [0.0; HISTORY_LEN],
            cpu_sys_pct: [0.0; HISTORY_LEN],
            ram_pct: [0.0; HISTORY_LEN],
            disk_pct: [0.0; HISTORY_LEN],
            net_down_bps: [0.0; HISTORY_LEN],
            net_up_bps: [0.0; HISTORY_LEN],
        }
    }
}

impl Default for HistorySignature {
    fn default() -> Self {
        Self::new()
    }
}

/// Rolling history for all core resource monitor streams (zero heap allocations).
#[derive(Debug, Clone, Copy, Default)]
pub struct ResourceHistory {
    pub cpu_pct: RingHistory<HISTORY_LEN>,
    pub cpu_user_pct: RingHistory<HISTORY_LEN>,
    pub cpu_sys_pct: RingHistory<HISTORY_LEN>,
    pub ram_pct: RingHistory<HISTORY_LEN>,
    pub disk_pct: RingHistory<HISTORY_LEN>,
    pub net_down_bps: RingHistory<HISTORY_LEN>,
    pub net_up_bps: RingHistory<HISTORY_LEN>,
}

impl ResourceHistory {
    pub const fn new() -> Self {
        Self {
            cpu_pct: RingHistory::new(),
            cpu_user_pct: RingHistory::new(),
            cpu_sys_pct: RingHistory::new(),
            ram_pct: RingHistory::new(),
            disk_pct: RingHistory::new(),
            net_down_bps: RingHistory::new(),
            net_up_bps: RingHistory::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn push_sample(
        &mut self,
        cpu_pct: f32,
        cpu_user_pct: f32,
        cpu_sys_pct: f32,
        ram_pct: f32,
        disk_pct: f32,
        net_down_bps: f64,
        net_up_bps: f64,
    ) {
        self.cpu_pct.push(cpu_pct.clamp(0.0, 100.0));
        self.cpu_user_pct.push(cpu_user_pct.clamp(0.0, 100.0));
        self.cpu_sys_pct.push(cpu_sys_pct.clamp(0.0, 100.0));
        self.ram_pct.push(ram_pct.clamp(0.0, 100.0));
        self.disk_pct.push(disk_pct.clamp(0.0, 100.0));
        self.net_down_bps.push(net_down_bps.max(0.0) as f32);
        self.net_up_bps.push(net_up_bps.max(0.0) as f32);
    }

    /// Returns a 0.0..=1.0 normalized network load relative to recent peak (minimum floor 1 MB/s).
    pub fn net_down_norm(&self, idx: usize) -> f32 {
        let peak = self.net_down_bps.max_value().max(1_048_576.0);
        (self.net_down_bps.get(idx) / peak).clamp(0.0, 1.0)
    }

    pub fn net_up_norm(&self, idx: usize) -> f32 {
        let peak = self.net_up_bps.max_value().max(262_144.0);
        (self.net_up_bps.get(idx) / peak).clamp(0.0, 1.0)
    }

    /// Returns a chronological, allocation-free signature of all history streams.
    /// Two signatures compare equal only when every stored sample is identical.
    pub fn signature(&self) -> HistorySignature {
        let mut sig = HistorySignature::new();
        for i in 0..HISTORY_LEN {
            sig.cpu_pct[i] = self.cpu_pct.get(i);
            sig.cpu_user_pct[i] = self.cpu_user_pct.get(i);
            sig.cpu_sys_pct[i] = self.cpu_sys_pct.get(i);
            sig.ram_pct[i] = self.ram_pct.get(i);
            sig.disk_pct[i] = self.disk_pct.get(i);
            sig.net_down_bps[i] = self.net_down_bps.get(i);
            sig.net_up_bps[i] = self.net_up_bps.get(i);
        }
        sig
    }

    #[allow(dead_code)]
    pub fn clear(&mut self) {
        self.cpu_pct.clear();
        self.cpu_user_pct.clear();
        self.cpu_sys_pct.clear();
        self.ram_pct.clear();
        self.disk_pct.clear();
        self.net_down_bps.clear();
        self.net_up_bps.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_history_wraps_cleanly_in_chronological_order() {
        let mut h = RingHistory::<4>::new();
        assert!(h.is_empty());
        h.push(10.0);
        h.push(20.0);
        h.push(30.0);
        assert_eq!(h.len(), 3);
        assert_eq!(h.get(0), 10.0);
        assert_eq!(h.latest(), 30.0);

        h.push(40.0);
        h.push(50.0);
        assert_eq!(h.len(), 4);
        assert_eq!(h.get(0), 20.0);
        assert_eq!(h.get(1), 30.0);
        assert_eq!(h.get(2), 40.0);
        assert_eq!(h.get(3), 50.0);
        assert_eq!(h.max_value(), 50.0);
    }

    #[test]
    fn non_finite_values_sanitize_to_zero() {
        let mut h = RingHistory::<4>::new();
        h.push(f32::NAN);
        h.push(f32::INFINITY);
        assert_eq!(h.get(0), 0.0);
        assert_eq!(h.get(1), 0.0);
    }

    #[test]
    fn resource_history_normalizes_network_with_floor() {
        let mut rh = ResourceHistory::new();
        rh.push_sample(42.0, 28.0, 14.0, 61.0, 18.0, 524_288.0, 131_072.0);
        assert!((rh.net_down_norm(0) - 0.5).abs() < 1e-4);
        assert!((rh.net_up_norm(0) - 0.5).abs() < 1e-4);
    }

    #[test]
    fn ring_max_tracks_eviction_without_rescanning_every_push() {
        let mut h = RingHistory::<4>::new();
        h.push(1.0);
        h.push(9.0);
        h.push(2.0);
        h.push(3.0);
        assert_eq!(h.max_value(), 9.0);
        h.push(4.0); // evicts 1.0; peak remains
        assert_eq!(h.max_value(), 9.0);
        h.push(5.0); // evicts 9.0; peak must drop to 5.0
        assert_eq!(h.max_value(), 5.0);
        h.push(0.0); // evicts 2.0; peak remains
        assert_eq!(h.max_value(), 5.0);
        h.push(8.0); // evicts 3.0; new peak
        assert_eq!(h.max_value(), 8.0);
    }

    #[test]
    fn signature_is_chronological_and_stable_for_identical_samples() {
        let mut a = ResourceHistory::new();
        let mut b = ResourceHistory::new();
        for i in 0..HISTORY_LEN + 4 {
            let v = (i % 7) as f32;
            a.push_sample(
                v,
                v + 1.0,
                v + 2.0,
                v + 3.0,
                v + 4.0,
                f64::from(v) * 10.0,
                f64::from(v) * 20.0,
            );
            b.push_sample(
                v,
                v + 1.0,
                v + 2.0,
                v + 3.0,
                v + 4.0,
                f64::from(v) * 10.0,
                f64::from(v) * 20.0,
            );
        }
        assert_eq!(a.signature(), b.signature());
        b.push_sample(99.0, 1.0, 2.0, 3.0, 4.0, 10.0, 20.0);
        assert_ne!(a.signature(), b.signature());
    }
}
