# NetSpeedBar v2.3.0 Plan — Features + Monetization ("Pro")

Status: IMPLEMENTED — all phases complete; see docs/verification.md §0.4 for gate results.

v2.2.0 shipped taskbar anchors, 4 new styles, and Compact Card mode. v2.3.0 adds
genuinely useful data/quota/alert features and lays the groundwork for a paid
"Pro" tier — all within the existing constraints: pure Rust, single UI thread,
zero per-tick allocations, no admin, no new crates without approval.

---

## Part A — Feature Set for v2.3.0

### A1. Data Quota / Usage Counter (headline feature)

Track cumulative bytes transferred per adapter; persist rolling totals so the
user sees "today / this week / this month" usage.

- **Data model** (`src/quota.rs`, pure logic, no Win32 types):
  - `UsageLedger`: per-adapter `{ today, week, month }` byte counters with
    rollover on day/week/month boundary (checked once per tick, cheap).
  - Counters derive from `iphlpapi` byte deltas already computed for rate —
    accumulation is `u64` adds, zero alloc.
  - Persist to `%APPDATA%\NetSpeedBar\usage.json` (serde_json or hand-rolled —
    decide in spike; JSON via existing serde+toml stack preferred, file write
    is off hot path so allocation is fine there).
  - Write on graceful exit + every 60 s + on rollover. Atomic write
    (tmp + rename) to survive crashes.
- **UI**:
  - Flyout gets a "Usage" section: Today / 7d / 30d totals + per-adapter split.
  - Config keys: `quota_enabled`, `quota_warn_gb` (per month),
    `quota_reset_day` optional.
  - Optional strip indicator: when monthly usage > `quota_warn_gb`, style accent
    shifts to warning color (config-gated, default off to keep strip clean).
- **Tests first**: rollover math, persistence round-trip, multi-adapter split,
  counter wraparound (u64, effectively never but test anyway).

### A2. Adapter Link Status Indicator

- Strip gains an optional tiny status dot/glyph (config `show_link_status`,
  default on only for styles with room — decide per style in implementation).
- States: up / down / media-disconnected; color from theme accent (green/amber/red
  or theme-tinted). Data already available via `oper_status_up` / `IfOperStatus`.
- Pure: maps `AdapterOperStatus` → enum; zero cost (field already polled).

### A3. Threshold Alerts (speed + link)

- Config: `alert_speed_down_mbps`, `alert_speed_up_mbps`,
  `alert_link_down_secs` (debounce), `alert_enabled`.
- Delivery: `Shell_NotifyIcon` balloon tip on the tray icon (we already have a
  tray icon for the flyout) — no new windows, no polling.
- Cooldown: min 60 s between identical alerts (state in `AlertState`, pure logic).
- Tests: threshold crossing, debounce, cooldown.

### A4. Multi-Monitor Taskbar Placement (completes PRD v2 promise)

- Enumerate `Shell_SecondaryTrayWnd` instances; config `monitor_index` (0 =
  primary/auto, 1..n = secondary taskbars).
- `taskbar.rs`: `find_taskbars()` returns Vec of taskbar roots instead of single;
  `compute_taskbar_placement_v2` already takes a work-area rect — feed it the
  chosen monitor's work area. Minimal layout.rs changes.
- Events already cover `WM_DISPLAYCHANGE` / `EVENT_OBJECT_LOCATIONCHANGE`;
  taskbar recreation handled by existing `TaskbarCreated` broadcast listener —
  extend to re-scan all taskbars.
- NEEDS HUMAN CHECK: two-monitor setups only — can't verify here.

### A5. Latency Probe (spike-gated — may slip to v2.4)

- TCP connect timing to user-configured `host:port` (default `1.1.1.1:443`),
  sampled once per refresh interval on the UI thread.
- **Risk**: blocking `connect()` can stall the UI thread up to the TCP timeout.
  Mitigation options: non-blocking socket + `select` with 250 ms cap, or
  `ConnectEx`/`WSAConnectByName` — all doable in pure `windows` crate but needs
  a spike in Phase 0 before committing.
- If spike fails or proves flaky: defer to v2.4, ship everything else.
- Display: ms value in flyout + optional sparkline history (ring buffer, fixed
  size, no alloc).

### A6. Persisted Session/Day History (small)

- Rolling in-memory ring (e.g. 24 h × 1/min) + daily totals folded into
  `usage.json` on rollover — powers "today" graph in flyout without CSV files.
- Optional: append-only `history.csv` in `%APPDATA%` (user-toggleable
  `history_log = true`), written off hot path.

### Explicitly out of scope (unchanged non-goals)

Per-app attribution (ETW+admin), speed test, cloud sync, subscriptions UI,
installer/MSIX packaging (still portable single exe).

---

## Part B — Monetization Design ("Pro")

### B1. Honest market assessment (unchanged from analysis)

Niche is commoditized by free tools (TrafficMonitor etc.). Expect low-single-digit
% conversion. Therefore: **free tier must stay genuinely useful**; Pro must add
real value, not just remove nag screens.

### B2. Tier split (proposal)

| Feature | Free | Pro |
|---|---|---|
| Net speed strip, Classic + ~5 core styles | ✓ | ✓ |
| All 15 styles (neon/spark/wave/tile etc.) | — | ✓ |
| All 7 taskbar anchors | — | ✓ (free: near_tray only? or all anchors free, styles gated) |
| Compact Pill mode | ✓ | ✓ |
| Resource Monitor + Compact Card modes | — | ✓ |
| Data quota + alerts + link status | — | ✓ |
| Multi-monitor placement | — | ✓ |
| Latency probe | — | ✓ |

**Recommendation**: gate *depth* (styles, modes, quota/alerts, multi-monitor),
keep the core speedometer free. Anchors: keep all free — they're a headline v2.2
feature and gating them feels hostile; revisit if conversion data says otherwise.

Price: **$7–10 one-time** via Lemon Squeezy or Gumroad (merchant of record —
they handle VAT/sales tax). No subscription.

### B3. License enforcement — dependency-free design

Constraint: pure Rust + `windows` crate only; prefer no new crypto crate.

**Chosen approach: offline signed license file verified via Windows CNG.**

- License file (`license.key`, placed next to exe or `%APPDATA%`) contains:
  `{ "email": "...", "tier": "pro", "issued": "...", "sig": "<base64>" }`.
- Signing: we hold an **ECDSA P-256** keypair (private key stays offline with
  the developer; public key compiled into the binary as bytes).
- Verification: Windows CNG (`BCrypt*` APIs via `windows` crate — already a
  dependency) verifies the signature over the canonical payload.
  - P-256/ECDSA is universally supported by CNG on Windows 11 — no Ed25519 risk.
  - Fallback if CNG path proves awkward: HMAC-SHA256 with embedded key
    (trivially bypassable but adequate deterrent for a $7 tool — decide after
    spike).
- **Spike required (Phase 0)**: confirm `windows` crate exposes the needed
  `BCryptOpenAlgorithmProvider`/`BCryptVerifySignature`/`BCryptImportKeyPair`
  surface for ECDSA P-256 on `aarch64-pc-windows-msvc`. ~half day of work.
- No phone-home, no account system, no expiry clock tricks (keep it simple:
  perpetual license; "issued" is informational only).

### B4. Storefront & delivery (manual, zero infra)

- Sell on **Lemon Squeezy** (or Gumroad): checkout → webhook/email delivers
  `license.key` + download link for the same portable exe (single binary works
  for both tiers; license file unlocks Pro).
- Repo stays public with free build; README gets "Get Pro" section.
- Optional: GitHub Sponsors link for donations.

### B5. What changes in code for licensing

- `src/license.rs`: load `license.key`, verify signature via CNG, expose
  `LicenseState { Free, Pro }` — pure decision logic unit-tested with a test
  keypair (test-only key compiled under `#[cfg(test)]`).
- `config.rs`: nothing new needed — license is a file, not config.
- `theme.rs`/`draw.rs`/`menu.rs`/`resources.rs`: Pro-gated style/mode lists
  consult `LicenseState`; gated items show "Pro" badge in menu (menu already
  supports suffixes).
- Menu: new top-level **"Unlock Pro…"** item → opens license file location /
  shows instructions (ShellExecute on folder; no URL guessing — use the
  storefront URL from config or docs only).

---

## Proposed phases

| Phase | Contents | Gate |
|---|---|---|
| 0 | Spike: CNG ECDSA P-256 verify via `windows` crate; spike: latency probe non-blocking connect | Go/no-go on licensing + latency |
| 1 | `quota.rs` + `usage.json` persistence (pure, tested) | unit tests green |
| 2 | Flyout usage section + link status dot + threshold alerts | human check on taskbar |
| 3 | Multi-monitor taskbar scan + `monitor_index` config | human check (2nd monitor) |
| 4 | `license.rs` + Pro gating across styles/modes/anchors + menu badge | unit tests + manual license file test |
| 5 | Latency probe (only if Phase 0 spike passed) | bench: no UI-thread stalls |
| 6 | Version bump 2.3.0, README, verification.md, release | full gate suite |

Verification gates unchanged: fmt, clippy -D warnings, cargo test, release
build, `--bench-render` before/after.

## Open questions for you

1. **Tier split**: OK gating styles/modes/quota/alerts/multi-monitor behind Pro
   while keeping all anchors + Classic + Compact Pill free?
2. **Price**: $7, $9, or $10 one-time?
3. **Storefront**: Lemon Squeezy vs Gumroad (both handle tax)? Or do you already
   have a preferred platform / existing account?
4. **License crypto**: OK with ECDSA P-256 via Windows CNG (zero new crates)?
   Fallback HMAC if spike fails?
5. **Latency probe**: attempt in v2.3 if spike passes, else defer?
