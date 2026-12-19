//! Threshold alert engine (v2.3): fires when network speeds cross user-configured
//! thresholds or the selected adapter stays link-down past a debounce period.
//!
//! Pure logic — no Windows types. The caller (window tick) supplies rates,
//! link state, and `Instant`; the UI layer delivers the resulting
//! `AlertEvent` via a tray balloon.

use std::time::{Duration, Instant};

/// Minimum spacing between two alerts of the same kind.
pub const ALERT_COOLDOWN: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertKind {
    /// Download rate exceeded `alert_down_mbps`.
    SpeedDown,
    /// Upload rate exceeded `alert_up_mbps`.
    SpeedUp,
    /// Selected adapter reported link-down continuously for `alert_link_down_secs`.
    LinkDown,
    /// Selected adapter recovered after a link-down alert.
    LinkRestored,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AlertConfig {
    pub enabled: bool,
    /// Mbps threshold; 0.0 disables the download alert.
    pub down_mbps: f64,
    /// Mbps threshold; 0.0 disables the upload alert.
    pub up_mbps: f64,
    /// Seconds of continuous link-down before alerting; clamped >= 5.
    pub link_down_secs: u32,
}

impl Default for AlertConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            down_mbps: 0.0,
            up_mbps: 0.0,
            link_down_secs: 30,
        }
    }
}

#[derive(Debug, Default)]
pub struct AlertEngine {
    cfg: AlertConfig,
    /// When the current link-down streak started (None = link is up).
    link_down_since: Option<Instant>,
    /// Whether we already fired `LinkDown` for the current streak.
    link_down_alerted: bool,
    last_fired: [Option<Instant>; 4],
}

impl AlertEngine {
    pub fn new(cfg: AlertConfig) -> Self {
        Self {
            cfg,
            ..Self::default()
        }
    }

    pub fn set_config(&mut self, cfg: AlertConfig) {
        // Reset streak state when thresholds change so stale debounce
        // timers don't carry across config edits.
        self.link_down_since = None;
        self.link_down_alerted = false;
        self.cfg = AlertConfig {
            link_down_secs: cfg.link_down_secs.clamp(5, 3600),
            ..cfg
        };
    }

    /// Evaluate one tick. Returns at most one `AlertKind` per call
    /// (priority: speed alerts, then link alerts).
    pub fn tick(
        &mut self,
        down_bps: f64,
        up_bps: f64,
        link_up: bool,
        now: Instant,
    ) -> Option<AlertKind> {
        if !self.cfg.enabled {
            self.link_down_since = None;
            self.link_down_alerted = false;
            return None;
        }

        // --- Link state tracking (independent of cooldown) ---
        if link_up {
            let was_alerted = self.link_down_alerted;
            self.link_down_since = None;
            self.link_down_alerted = false;
            if was_alerted {
                self.last_fired[3] = Some(now);
                return Some(AlertKind::LinkRestored);
            }
        } else if self.link_down_since.is_none() {
            self.link_down_since = Some(now);
        }

        // --- Speed alerts (threshold = exceed) ---
        let down_mbps = self.cfg.down_mbps;
        if down_mbps > 0.0
            && down_bps.is_finite()
            && down_bps / 1_000_000.0 > down_mbps
            && self.cooldown_ok(AlertKind::SpeedDown, now)
        {
            self.last_fired[0] = Some(now);
            return Some(AlertKind::SpeedDown);
        }
        let up_mbps = self.cfg.up_mbps;
        if up_mbps > 0.0
            && up_bps.is_finite()
            && up_bps / 1_000_000.0 > up_mbps
            && self.cooldown_ok(AlertKind::SpeedUp, now)
        {
            self.last_fired[1] = Some(now);
            return Some(AlertKind::SpeedUp);
        }

        // --- Link-down alert (debounced + one-shot per streak) ---
        if !link_up
            && !self.link_down_alerted
            && let Some(since) = self.link_down_since
            && now.duration_since(since) >= Duration::from_secs(u64::from(self.cfg.link_down_secs))
            && self.cooldown_ok(AlertKind::LinkDown, now)
        {
            self.link_down_alerted = true;
            self.last_fired[2] = Some(now);
            return Some(AlertKind::LinkDown);
        }

        None
    }

    fn cooldown_ok(&self, kind: AlertKind, now: Instant) -> bool {
        let idx = match kind {
            AlertKind::SpeedDown => 0,
            AlertKind::SpeedUp => 1,
            AlertKind::LinkDown => 2,
            AlertKind::LinkRestored => 3,
        };
        match self.last_fired[idx] {
            Some(t) => now.duration_since(t) >= ALERT_COOLDOWN,
            None => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> AlertConfig {
        AlertConfig {
            enabled: true,
            down_mbps: 100.0,
            up_mbps: 50.0,
            link_down_secs: 10,
        }
    }

    #[test]
    fn disabled_engine_never_fires() {
        let mut e = AlertEngine::new(AlertConfig {
            enabled: false,
            ..cfg()
        });
        let t0 = Instant::now();
        assert_eq!(e.tick(500e6, 500e6, false, t0), None);
        assert_eq!(
            e.tick(500e6, 500e6, false, t0 + Duration::from_secs(60)),
            None
        );
    }

    #[test]
    fn speed_threshold_exceed_fires_once_then_cooldown() {
        let mut e = AlertEngine::new(cfg());
        let t0 = Instant::now();
        // Below threshold: nothing.
        assert_eq!(e.tick(50e6, 10e6, true, t0), None);
        // Above down threshold: fires.
        assert_eq!(e.tick(150e6, 10e6, true, t0), Some(AlertKind::SpeedDown));
        // Still above but inside cooldown: nothing.
        assert_eq!(
            e.tick(200e6, 10e6, true, t0 + Duration::from_secs(10)),
            None
        );
        // After cooldown: fires again.
        assert_eq!(
            e.tick(200e6, 10e6, true, t0 + Duration::from_secs(61)),
            Some(AlertKind::SpeedDown)
        );
    }

    #[test]
    fn upload_threshold_independent() {
        let mut e = AlertEngine::new(cfg());
        let t0 = Instant::now();
        assert_eq!(e.tick(0.0, 60e6, true, t0), Some(AlertKind::SpeedUp));
        // Down threshold also exceeded same tick? Only one alert per tick;
        // next tick down still above but SpeedDown has own cooldown slot.
        assert_eq!(
            e.tick(500e6, 0.0, true, t0 + Duration::from_secs(1)),
            Some(AlertKind::SpeedDown)
        );
    }

    #[test]
    fn link_down_debounced_and_one_shot() {
        let mut e = AlertEngine::new(cfg());
        let t0 = Instant::now();
        // Link drops; before debounce: nothing.
        assert_eq!(e.tick(0.0, 0.0, false, t0), None);
        assert_eq!(e.tick(0.0, 0.0, false, t0 + Duration::from_secs(5)), None);
        // Past 10s debounce: fires once.
        assert_eq!(
            e.tick(0.0, 0.0, false, t0 + Duration::from_secs(11)),
            Some(AlertKind::LinkDown)
        );
        // Still down: does not re-fire.
        assert_eq!(e.tick(0.0, 0.0, false, t0 + Duration::from_secs(30)), None);
        // Recovery fires LinkRestored.
        assert_eq!(
            e.tick(0.0, 0.0, true, t0 + Duration::from_secs(31)),
            Some(AlertKind::LinkRestored)
        );
        // Brief flap below debounce then recovery: no alerts at all.
        let mut e2 = AlertEngine::new(cfg());
        let t1 = Instant::now();
        assert_eq!(e2.tick(0.0, 0.0, false, t1), None);
        assert_eq!(e2.tick(0.0, 0.0, true, t1 + Duration::from_secs(3)), None);
    }

    #[test]
    fn non_finite_rates_ignored() {
        let mut e = AlertEngine::new(cfg());
        let t0 = Instant::now();
        assert_eq!(e.tick(f64::NAN, f64::INFINITY, true, t0), None);
    }
}
