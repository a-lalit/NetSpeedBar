//! Latency probe: periodic TCP connect latency to a configurable
//! `IPv4:port` target, bounded so it never stalls the UI thread.
//!
//! Adapted from `src/bin/spike_latency.rs`: non-blocking `connect()` +
//! `select()` on writability + `SO_ERROR` check, with a hard timeout cap
//! (default 300 ms) instead of the full TCP connect timeout.
//!
//! # Blocking cost — READ BEFORE WIRING
//!
//! [`LatencyProbe::sample`] performs a REAL blocking `select()` on the UI
//! thread for up to `timeout` (default **300 ms**) when the target is
//! unreachable. On the happy path (host up) it returns in ~1 RTT (sub-ms
//! to a few ms). **Do NOT call `sample()` every tick.** Recommended
//! cadence: gate with [`LatencyProbe::should_sample`] at ~1 probe per
//! 2–5 s, or every Nth sampler tick. The probe itself never allocates in
//! its hot path; DNS is not performed (IPv4 literal only).
//!
//! # Scope
//!
//! - IPv4 literals only (`std::net::Ipv4Addr`). DNS names / IPv6 are
//!   explicitly out of scope for v2.3 — `parse_target` rejects them.
//!
//! # Wiring notes for the parent agent
//! - Construct once from config: `LatencyProbe::new(target, interval)`.
//! - Each UI tick: `if probe.should_sample(Instant::now()) { probe.sample(); }`
//! - Read `probe.last_rtt()` / `probe.latest_ms()` for display;
//!   `probe.history_len()`/`probe.history_ms(i)` feed a sparkline.

#![deny(unsafe_op_in_unsafe_fn)]

use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

use windows::Win32::Networking::WinSock::{
    AF_INET, FD_SET, FIONBIO, INVALID_SOCKET, IPPROTO_TCP, SO_ERROR, SOCK_STREAM, SOCKADDR,
    SOCKADDR_IN, SOCKET, SOL_SOCKET, TIMEVAL, WSACleanup, WSADATA, WSAEWOULDBLOCK, WSAGetLastError,
    WSAStartup, closesocket, connect, getsockopt, ioctlsocket, select, socket,
};
use windows::core::PSTR;

use crate::history::RingHistory;

/// Number of RTT samples retained for the sparkline (60 s at 1 Hz cadence).
pub const LATENCY_HISTORY_LEN: usize = 60;

/// Default per-probe timeout. Hard cap on how long `sample()` can block.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_millis(300);

/// Default interval between probes when the target is healthy.
/// (Currently unused — the interval comes from `latency_interval_ms` config.)
#[allow(dead_code)]
pub const DEFAULT_INTERVAL: Duration = Duration::from_secs(2);

/// Error returned by [`parse_target`] for malformed or unsupported targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeConfigError {
    /// String did not contain exactly one `:` separator.
    MissingPort,
    /// Port portion was not a valid `u16` (0 or > 65535 also rejected).
    BadPort,
    /// Host portion was not an IPv4 literal (DNS names are out of scope).
    NotIpv4,
    /// Trailing/leading garbage around the `host:port` pair.
    BadFormat,
}

impl std::fmt::Display for ProbeConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingPort => write!(f, "expected \"IPv4:port\""),
            Self::BadPort => write!(f, "port must be 1..=65535"),
            Self::NotIpv4 => write!(f, "host must be an IPv4 literal (DNS names unsupported)"),
            Self::BadFormat => write!(f, "malformed probe target"),
        }
    }
}

impl std::error::Error for ProbeConfigError {}

/// Parsed `IPv4:port` probe target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProbeTarget {
    /// IPv4 literal to connect to.
    pub host: Ipv4Addr,
    /// TCP port to connect to.
    pub port: u16,
}

impl ProbeTarget {
    /// Parses `"a.b.c.d:port"`. Rejects DNS names, IPv6, empty fields,
    /// port 0, and surrounding whitespace.
    pub fn parse(s: &str) -> Result<Self, ProbeConfigError> {
        let s = s.trim();
        if s.is_empty() || s.contains(char::is_whitespace) {
            return Err(ProbeConfigError::BadFormat);
        }
        let (host_s, port_s) = s.rsplit_once(':').ok_or(ProbeConfigError::MissingPort)?;
        if host_s.is_empty() || port_s.is_empty() || host_s.contains(':') {
            // host_s containing ':' means IPv6 literal like [::1]:443 — out of scope.
            return Err(ProbeConfigError::BadFormat);
        }
        let host: Ipv4Addr = host_s.parse().map_err(|_| ProbeConfigError::NotIpv4)?;
        let port: u16 = port_s.parse().map_err(|_| ProbeConfigError::BadPort)?;
        if port == 0 {
            return Err(ProbeConfigError::BadPort);
        }
        Ok(Self { host, port })
    }
}

/// RAII guard for a `WinSock` socket; closes on drop.
struct SockGuard(SOCKET);
impl Drop for SockGuard {
    fn drop(&mut self) {
        if self.0 != INVALID_SOCKET {
            // SAFETY: `self.0` is a valid open socket owned by this guard.
            unsafe { closesocket(self.0) };
        }
    }
}

/// Performs one bounded TCP connect to `host:port` and returns the
/// elapsed connect time. Returns `Err(())` on ANY failure (socket,
/// connect refused, timeout, `SO_ERROR` != 0).
///
/// Blocks at most `timeout` via `select()` on writability — the hard cap
/// documented in the module docs. Calls `WSAStartup`/`WSACleanup` per
/// invocation (matches `spike_latency.rs`; cost is trivial at probe cadence).
fn probe_connect(host: Ipv4Addr, port: u16, timeout: Duration) -> Result<Duration, ()> {
    // SAFETY: WSAStartup initializes the Winsock DLL for this thread; the
    // returned WSADATA is only used to satisfy the API contract.
    unsafe {
        let mut wsa = WSADATA::default();
        if WSAStartup(0x0202, &mut wsa) != 0 {
            return Err(());
        }
    }

    let result = unsafe { probe_connect_inner(host, port, timeout) };

    // SAFETY: Balances the WSAStartup above; no sockets remain open because
    // SockGuard closed them inside probe_connect_inner.
    unsafe { WSACleanup() };
    result
}

/// Inner probe body; assumes `WSAStartup` already succeeded.
/// Every exit path closes the socket via `SockGuard`.
unsafe fn probe_connect_inner(
    host: Ipv4Addr,
    port: u16,
    timeout: Duration,
) -> Result<Duration, ()> {
    // SAFETY: called only from probe_connect after successful WSAStartup.
    unsafe {
        let s = socket(i32::from(AF_INET.0), SOCK_STREAM, IPPROTO_TCP.0).map_err(|_| ())?;
        if s == INVALID_SOCKET {
            return Err(());
        }
        let _sock = SockGuard(s);

        // Non-blocking mode so connect() returns WSAEWOULDBLOCK immediately.
        let mut nb = 1u32;
        ioctlsocket(s, FIONBIO, &mut nb);

        let mut addr = SOCKADDR_IN {
            sin_family: AF_INET,
            sin_port: port.to_be(),
            ..Default::default()
        };
        // S_addr is stored in network byte order; ip.octets() is already
        // network order, and from_ne_bytes preserves the byte layout.
        addr.sin_addr.S_un.S_addr = u32::from_ne_bytes(host.octets());

        let start = Instant::now();
        let rc = connect(
            s,
            std::ptr::from_ref::<SOCKADDR_IN>(&addr).cast::<SOCKADDR>(),
            std::mem::size_of::<SOCKADDR_IN>() as i32,
        );

        if rc == 0 {
            // Connected immediately (localhost / same-subnet fast path).
            return Ok(start.elapsed());
        }

        let err = WSAGetLastError();
        if err != WSAEWOULDBLOCK {
            return Err(());
        }

        // Wait for writability = connect completion, bounded by `timeout`.
        let mut wfds = FD_SET::default();
        wfds.fd_array[0] = s;
        wfds.fd_count = 1;
        let tv = TIMEVAL {
            tv_sec: timeout.as_secs() as i32,
            tv_usec: timeout.subsec_micros() as i32,
        };
        let sel = select(0, None, Some(&mut wfds), None, Some(&tv));
        let elapsed = start.elapsed();
        if sel <= 0 {
            return Err(()); // timeout or select error
        }

        // SO_ERROR == 0 means the non-blocking connect succeeded.
        let mut soerr: i32 = -1;
        let mut len = std::mem::size_of::<i32>() as i32;
        let gr = getsockopt(
            s,
            SOL_SOCKET,
            SO_ERROR,
            PSTR(std::ptr::from_mut::<i32>(&mut soerr).cast::<u8>()),
            &mut len,
        );
        if gr != 0 || soerr != 0 {
            return Err(());
        }
        Ok(elapsed)
    }
}

/// Pure gating predicate: `true` when no sample has run yet or `now` is at
/// least `interval` after `last`. `now` earlier than `last` (clock
/// adjustments) counts as not-due via saturating subtraction.
fn sample_due(last: Option<Instant>, now: Instant, interval: Duration) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= interval)
}

/// Periodic latency probe with fixed-capacity RTT history.
///
/// NOT `Send`/`Sync`-restricted beyond normal rules — intended to live on
/// the single UI thread like the rest of the app.
pub struct LatencyProbe {
    host: Ipv4Addr,
    port: u16,
    interval: Duration,
    timeout: Duration,
    last_rtt: Option<Duration>,
    last_sample_at: Option<Instant>,
    /// Ring of RTT samples in **milliseconds** (f32), oldest→newest via
    /// [`RingHistory::get`].
    history: RingHistory<LATENCY_HISTORY_LEN>,
}

impl LatencyProbe {
    /// Creates a probe for `target` sampling at most once per `interval`,
    /// with `DEFAULT_TIMEOUT` (300 ms) as the per-probe block cap.
    pub fn new(target: ProbeTarget, interval: Duration) -> Self {
        Self::with_timeout(target, interval, DEFAULT_TIMEOUT)
    }

    /// Like [`LatencyProbe::new`] but with an explicit per-probe timeout.
    /// `timeout` should stay ≤ ~1 s to keep UI stalls bounded.
    pub fn with_timeout(target: ProbeTarget, interval: Duration, timeout: Duration) -> Self {
        Self {
            host: target.host,
            port: target.port,
            interval,
            timeout,
            last_rtt: None,
            last_sample_at: None,
            history: RingHistory::new(),
        }
    }

    /// Returns `true` when `now` is at least `interval` after the last
    /// sample (or no sample has run yet). Pure check — does NOT mutate;
    /// the actual timestamp is recorded inside [`LatencyProbe::sample`].
    ///
    /// ```text
    /// if probe.should_sample(Instant::now()) { probe.sample(); }
    /// ```
    pub fn should_sample(&self, now: Instant) -> bool {
        sample_due(self.last_sample_at, now, self.interval)
    }

    /// Performs one bounded probe. `last_sample_at` is stamped on EVERY
    /// attempt (success or failure) so [`LatencyProbe::should_sample`]
    /// enforces the interval between attempts — a dead target cannot cause
    /// a retry storm of 300 ms-blocking probes every tick.
    ///
    /// On success updates `last_rtt`, pushes the RTT (ms) into the history
    /// ring, and returns `Some(rtt)`. On ANY failure returns `None` and
    /// leaves `last_rtt`/history untouched (gaps stay visible as missing
    /// samples rather than fake zeros).
    ///
    /// **May block up to `timeout` (default 300 ms)** — see module docs.
    pub fn sample(&mut self) -> Option<Duration> {
        self.last_sample_at = Some(Instant::now());
        match probe_connect(self.host, self.port, self.timeout) {
            Ok(d) => {
                self.last_rtt = Some(d);
                self.history.push(d.as_secs_f32() * 1000.0);
                Some(d)
            }
            Err(()) => None,
        }
    }

    /// Last successful RTT, if any.
    #[allow(dead_code)] // used by tests; `latest_ms` is the UI-facing accessor
    pub fn last_rtt(&self) -> Option<Duration> {
        self.last_rtt
    }

    /// Last successful RTT in milliseconds (0.0 if never sampled).
    /// Convenience for UI formatting.
    pub fn latest_ms(&self) -> f32 {
        self.last_rtt.map_or(0.0, |d| d.as_secs_f32() * 1000.0)
    }

    /// Number of stored history samples (≤ [`LATENCY_HISTORY_LEN`]).
    pub fn history_len(&self) -> usize {
        self.history.len()
    }

    /// i-th oldest history sample in **milliseconds** (`0` = oldest).
    /// Returns 0.0 for out-of-range indices (matches `RingHistory::get`).
    pub fn history_ms(&self, idx: usize) -> f32 {
        self.history.get(idx)
    }

    /// The configured target.
    #[allow(dead_code)] // retained for a future flyout target label
    pub fn target(&self) -> ProbeTarget {
        ProbeTarget {
            host: self.host,
            port: self.port,
        }
    }

    /// Configured sampling interval.
    #[allow(dead_code)] // `should_sample` owns the cadence; accessor for tests/tools
    pub fn interval(&self) -> Duration {
        self.interval
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_target_accepts_ipv4_port() {
        let t = ProbeTarget::parse("1.1.1.1:443").unwrap();
        assert_eq!(t.host, Ipv4Addr::new(1, 1, 1, 1));
        assert_eq!(t.port, 443);
        let t2 = ProbeTarget::parse("192.168.0.1:8080").unwrap();
        assert_eq!(t2.port, 8080);
        let t3 = ProbeTarget::parse("  10.0.0.2:80  ").unwrap();
        assert_eq!(t3.port, 80);
    }

    #[test]
    fn parse_target_rejects_bad_input() {
        assert_eq!(ProbeTarget::parse(""), Err(ProbeConfigError::BadFormat));
        assert_eq!(
            ProbeTarget::parse("1.1.1.1"),
            Err(ProbeConfigError::MissingPort)
        );
        assert_eq!(
            ProbeTarget::parse("1.1.1.1:"),
            Err(ProbeConfigError::BadFormat)
        );
        assert_eq!(ProbeTarget::parse(":443"), Err(ProbeConfigError::BadFormat));
        assert_eq!(
            ProbeTarget::parse("1.1.1.1:0"),
            Err(ProbeConfigError::BadPort)
        );
        assert_eq!(
            ProbeTarget::parse("1.1.1.1:65536"),
            Err(ProbeConfigError::BadPort)
        );
        assert_eq!(
            ProbeTarget::parse("1.1.1.1:abc"),
            Err(ProbeConfigError::BadPort)
        );
        assert_eq!(
            ProbeTarget::parse("1.1.1.1:80:90"),
            Err(ProbeConfigError::BadFormat)
        );
        // DNS names and IPv6 are out of scope for v2.3.
        assert_eq!(
            ProbeTarget::parse("example.com:443"),
            Err(ProbeConfigError::NotIpv4)
        );
        assert_eq!(
            ProbeTarget::parse("[::1]:443"),
            Err(ProbeConfigError::BadFormat)
        );
        assert_eq!(
            ProbeTarget::parse("::1:443"),
            Err(ProbeConfigError::BadFormat)
        );
        assert_eq!(
            ProbeTarget::parse("1.1.1.1 :443"),
            Err(ProbeConfigError::BadFormat)
        );
    }

    #[test]
    fn sample_due_gates_by_interval() {
        let interval = Duration::from_secs(2);
        let t0 = Instant::now();
        // Never sampled -> always due.
        assert!(sample_due(None, t0, interval));
        // Sampled just now -> not due.
        assert!(!sample_due(Some(t0), t0, interval));
        // Half interval elapsed -> not due.
        assert!(!sample_due(Some(t0), t0 + Duration::from_secs(1), interval));
        // Exactly at interval -> due.
        assert!(sample_due(Some(t0), t0 + interval, interval));
        // Past interval -> due.
        assert!(sample_due(Some(t0), t0 + Duration::from_secs(5), interval));
        // `now` before `last` (shouldn't happen, but saturates safely) -> due
        // only if the negative duration saturates to zero... zero < interval,
        // so NOT due — a backwards clock cannot trigger a probe storm.
        assert!(!sample_due(
            Some(t0),
            t0.checked_sub(Duration::from_secs(1)).unwrap(),
            interval
        ));
    }

    #[test]
    fn should_sample_delegates_to_gating() {
        let target = ProbeTarget::parse("127.0.0.1:9").unwrap();
        let probe = LatencyProbe::new(target, Duration::from_secs(2));
        assert!(probe.should_sample(Instant::now()));
    }

    #[test]
    fn failed_sample_leaves_state_clean() {
        // Port 9 (discard) on loopback with nothing listening -> fast RST,
        // returns None quickly. This exercises the real Winsock path.
        let target = ProbeTarget {
            host: Ipv4Addr::LOCALHOST,
            port: 9,
        };
        let mut probe =
            LatencyProbe::with_timeout(target, Duration::from_secs(60), Duration::from_millis(200));
        // sample() may return Some or None depending on whether anything
        // listens on port 9 — either way it must not panic and history must
        // stay consistent.
        let r = probe.sample();
        if r.is_some() {
            assert_eq!(probe.history_len(), 1);
            assert!(probe.last_rtt().is_some());
        } else {
            assert_eq!(probe.history_len(), 0);
            assert!(probe.last_rtt().is_none());
        }
    }

    #[test]
    fn history_ring_overwrites_oldest() {
        // Exercise RingHistory through the probe's public API by simulating
        // pushes indirectly is not possible without network; instead verify
        // RingHistory contract directly (same type used by LatencyProbe).
        let mut h = RingHistory::<4>::new();
        for i in 0..6 {
            h.push(i as f32);
        }
        assert_eq!(h.len(), 4);
        assert_eq!(h.get(0), 2.0);
        assert_eq!(h.get(3), 5.0);
    }
}
