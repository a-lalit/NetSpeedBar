//! Deterministic render and property regression tests for `NetSpeedBar` v2.1.
//! These tests intentionally avoid Windows-only renderer types and run against the
//! pure-Rust drawing/layout/config/rate logic exported by the library crate.

use std::time::Duration;

use netspeedbar::config::AppConfig;
use netspeedbar::draw::{
    FLYOUT_HEIGHT_DIP, FLYOUT_WIDTH_DIP, FlyoutView, TextCmdList, render_resource_flyout,
    render_taskbar_strip, taskbar_widget_size,
};
use netspeedbar::format::{UnitMode, format_speed};
use netspeedbar::history::{HISTORY_LEN, ResourceHistory, RingHistory};
use netspeedbar::layout::{
    PlacementInput, RectPx, compute_layout_metrics, compute_taskbar_placement,
};
use netspeedbar::rate::{InterfaceSample, RateTracker};
use netspeedbar::resources::{
    DiskSnapshot, DisplayMode, MemorySnapshot, ResourceSnapshot, SessionStats,
};
use netspeedbar::theme::{StyleOptions, StyleTheme};

fn sample_state() -> (ResourceSnapshot, ResourceHistory) {
    let snap = ResourceSnapshot {
        cpu_pct: 42.0,
        cpu_user_pct: 28.0,
        cpu_system_pct: 14.0,
        memory: MemorySnapshot::from_totals(16 * 1024 * 1024 * 1024, 6 * 1024 * 1024 * 1024),
        disk: DiskSnapshot {
            activity_pct: 24.0,
            read_bps: 12_000_000.0,
            write_bps: 4_500_000.0,
            volume_used_bytes: 240 * 1024 * 1024 * 1024,
            volume_total_bytes: 512 * 1024 * 1024 * 1024,
            volume_used_pct: 46.8,
        },
        net_up_bps: 2_400_000.0,
        net_down_bps: 18_500_000.0,
        net_total_in_bytes: 1_250_000_000,
        net_total_out_bytes: 340_000_000,
        net_link_up: true,
    };
    let mut hist = ResourceHistory::new();
    for i in 0..HISTORY_LEN {
        let wave = ((i as f32 * 0.4).sin() * 20.0 + 45.0).clamp(5.0, 95.0);
        hist.push_sample(
            wave,
            wave * 0.65,
            wave * 0.35,
            60.0 + (i % 5) as f32,
            18.0 + (i % 9) as f32,
            10_000_000.0,
            2_000_000.0,
        );
    }
    (snap, hist)
}

fn assert_cmds_inside(cmds: &TextCmdList, width: i32, height: i32, label: &str) {
    assert!(
        !cmds.as_slice().is_empty(),
        "{label} emitted no text commands"
    );
    for cmd in cmds.as_slice() {
        let r = cmd.rect;
        assert!(
            r.left >= 0 && r.top >= 0 && r.right <= width && r.bottom <= height,
            "{label} command rect {:?} outside {width}x{height}: {:?}",
            cmd.text.as_str(),
            r,
        );
        assert!(
            r.right > r.left && r.bottom > r.top,
            "{label} command rect {:?} is empty: {:?}",
            cmd.text.as_str(),
            r,
        );
    }
}

#[test]
fn strip_render_is_deterministic_bounded_and_opaque_for_hit_testing() {
    let (snap, hist) = sample_state();
    let modes = [
        DisplayMode::ResourceMonitor,
        DisplayMode::NetSpeedOnly,
        DisplayMode::CompactPill,
        DisplayMode::CompactCard,
    ];
    let mut cmds = TextCmdList::new();
    let options = StyleOptions::default();
    let mut renders = 0usize;

    for style in StyleTheme::ALL {
        for mode in modes {
            for dpi in [96u32, 144] {
                for taskbar_dip in [48i32, 32] {
                    for two_line in [true, false] {
                        for light in [false, true] {
                            let taskbar_px = (taskbar_dip * dpi as i32 + 48) / 96;
                            let metrics = compute_layout_metrics(taskbar_px, dpi, two_line);
                            let (w, h) = taskbar_widget_size(metrics, style, mode);
                            let mut first = vec![0u32; (w * h) as usize];
                            let mut second = vec![0u32; (w * h) as usize];
                            for units in [UnitMode::Bytes, UnitMode::Bits] {
                                render_taskbar_strip(
                                    &mut first, w, h, metrics, style, mode, light, units, &snap,
                                    &hist, options, &mut cmds,
                                );
                                render_taskbar_strip(
                                    &mut second,
                                    w,
                                    h,
                                    metrics,
                                    style,
                                    mode,
                                    light,
                                    units,
                                    &snap,
                                    &hist,
                                    options,
                                    &mut cmds,
                                );
                                assert_eq!(
                                    first, second,
                                    "non-deterministic strip render style={style:?} mode={mode:?} dpi={dpi} tb={taskbar_dip} two_line={two_line} light={light} units={units:?}"
                                );
                                assert_cmds_inside(&cmds, w, h, "strip");
                                assert!(
                                    first.iter().all(|p| (p >> 24) != 0),
                                    "strip has fully transparent hit-test hole style={style:?} mode={mode:?} dpi={dpi} tb={taskbar_dip} two_line={two_line} light={light} units={units:?}"
                                );
                                renders += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(
        renders > 500,
        "regression matrix unexpectedly small: {renders}"
    );
}

#[test]
fn flyout_render_is_deterministic_bounded_and_has_visible_surface() {
    let (snap, hist) = sample_state();
    let mut cmds = TextCmdList::new();
    let options = StyleOptions::default();
    let view = FlyoutView {
        snap: &snap,
        history: &hist,
        session: SessionStats::default(),
        adapters: &[],
        rates: &[],
        options,
        usage: None,
        latency: None,
    };
    let mut renders = 0usize;

    for style in StyleTheme::ALL {
        for dpi in [96u32, 144] {
            for light in [false, true] {
                let w = (FLYOUT_WIDTH_DIP * dpi as i32 + 48) / 96;
                let h = (FLYOUT_HEIGHT_DIP * dpi as i32 + 48) / 96;
                let mut first = vec![0u32; (w * h) as usize];
                let mut second = vec![0u32; (w * h) as usize];
                for units in [UnitMode::Bytes, UnitMode::Bits] {
                    render_resource_flyout(
                        &mut first, w, h, dpi, style, light, units, &view, &mut cmds,
                    );
                    render_resource_flyout(
                        &mut second,
                        w,
                        h,
                        dpi,
                        style,
                        light,
                        units,
                        &view,
                        &mut cmds,
                    );
                    assert_eq!(
                        first, second,
                        "non-deterministic flyout render style={style:?} dpi={dpi} light={light} units={units:?}"
                    );
                    assert_cmds_inside(&cmds, w, h, "flyout");
                    assert!(
                        first.iter().any(|p| (p >> 24) > 200),
                        "flyout has no visible surface style={style:?} dpi={dpi} light={light} units={units:?}"
                    );
                    renders += 1;
                }
            }
        }
    }
    assert!(
        renders > 40,
        "flyout regression matrix unexpectedly small: {renders}"
    );
}

#[test]
fn format_speed_handles_extremes_without_panic_or_overflow() {
    let values = [
        -1.0,
        0.0,
        1.0,
        999.0,
        1000.0,
        1024.0,
        1_048_576.0,
        1e12,
        f64::MAX,
        f64::MIN_POSITIVE,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ];
    for mode in [UnitMode::Bytes, UnitMode::Bits] {
        for value in values {
            let s = format_speed(value, mode);
            assert!(s.as_str().len() <= 32, "formatted speed too long: {s:?}");
        }
    }
}

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 11
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

#[test]
fn config_parse_is_robust_for_arbitrary_generated_text() {
    let alphabet: &[u8] = b"abcXYZ019=#.\"'\n\t_-+NaNinftruefalse ";
    let mut rng = Lcg(0x5eed_cafe_1234_5678);
    for _ in 0..600 {
        let len = rng.below(220) as usize;
        let mut text = String::with_capacity(len);
        for _ in 0..len {
            text.push(alphabet[rng.below(alphabet.len() as u64) as usize] as char);
        }
        let cfg = AppConfig::parse(&text);
        assert!((0..=200).contains(&cfg.offset_dip));
        assert!(cfg.smoothing.is_finite() && (0.0..=0.90).contains(&cfg.smoothing));
    }
}

#[test]
fn rate_tracker_survives_random_adapter_churn_and_counter_resets() {
    let mut rng = Lcg(0x9e37_79b9_7f4a_7c15);
    let mut tracker = RateTracker::new(0.0);
    let mut samples = Vec::with_capacity(6);
    let mut counters = [[0u64; 2]; 6];

    for tick in 0..240u64 {
        samples.clear();
        let active = 1 + rng.below(4) as usize;
        for (idx, counter) in counters.iter_mut().take(active).enumerate() {
            let luid = idx as u64 + 1;
            counter[0] = counter[0].wrapping_add(rng.below(2_000_000));
            counter[1] = counter[1].wrapping_add(rng.below(500_000));
            if tick % 37 == 0 && idx == 0 {
                *counter = [rng.below(1_000), rng.below(1_000)];
            }
            samples.push(InterfaceSample {
                luid,
                in_octets: counter[0],
                out_octets: counter[1],
            });
        }
        let elapsed = if tick % 53 == 0 {
            3600.0
        } else {
            0.8 + (rng.below(400) as f64 / 1000.0)
        };
        let snap = tracker.update(&samples, Duration::from_secs_f64(elapsed));
        assert!(snap.up_bps.is_finite() && snap.up_bps >= 0.0);
        assert!(snap.down_bps.is_finite() && snap.down_bps >= 0.0);
    }
}

#[test]
fn history_ring_and_resource_history_remain_bounded_and_normalized() {
    let mut ring = RingHistory::<8>::new();
    for i in 0..100 {
        ring.push(match i % 11 {
            0 => f32::NAN,
            1 => f32::INFINITY,
            _ => i as f32,
        });
    }
    assert_eq!(ring.len(), 8);
    assert_eq!(ring.get(0), 92.0);
    assert_eq!(ring.get(6), 98.0);
    assert_eq!(ring.get(7), 0.0); // i=99 was NaN and sanitized to 0

    let mut hist = ResourceHistory::new();
    for i in 0..120u32 {
        hist.push_sample(
            (i % 101) as f32,
            (i % 53) as f32,
            (i % 29) as f32,
            (i % 71) as f32,
            (i % 37) as f32,
            f64::from(i) * 10_000.0,
            f64::from(i) * 1_000.0,
        );
    }
    assert_eq!(hist.cpu_pct.len(), HISTORY_LEN);
    assert_eq!(hist.net_down_bps.len(), HISTORY_LEN);
    for idx in 0..HISTORY_LEN {
        let dn = hist.net_down_norm(idx);
        let up = hist.net_up_norm(idx);
        assert!((0.0..=1.0).contains(&dn));
        assert!((0.0..=1.0).contains(&up));
    }
}

#[test]
fn taskbar_placement_never_panics_and_respects_visibility_rules() {
    let mut rng = Lcg(0xdead_beef_cafe_f00d);
    for _ in 0..300 {
        let taskbar = RectPx {
            left: rng.below(200) as i32,
            top: rng.below(200) as i32,
            right: 0,
            bottom: 0,
        };
        let taskbar = RectPx {
            right: taskbar.left + rng.below(2_000) as i32,
            bottom: taskbar.top + rng.below(120) as i32,
            ..taskbar
        };
        let monitor = RectPx {
            left: 0,
            top: 0,
            right: 1_920,
            bottom: 1_080,
        };
        let tray = if rng.below(4) == 0 {
            None
        } else {
            Some(RectPx {
                left: taskbar.left + rng.below(taskbar.width().max(1) as u64) as i32,
                top: taskbar.top,
                right: taskbar.right,
                bottom: taskbar.bottom,
            })
        };
        let res = compute_taskbar_placement(PlacementInput {
            taskbar,
            tray,
            monitor,
            dpi: [96, 120, 144, 192][rng.below(4) as usize],
            widget_width: 40 + rng.below(240) as i32,
            widget_height: 18 + rng.below(80) as i32,
            offset_dip: rng.below(240) as i32,
            auto_hide: rng.below(5) == 0,
            fullscreen_active: rng.below(7) == 0,
        });
        if res.visible {
            assert!(
                (-100_000..=100_000).contains(&res.x) && (-100_000..=100_000).contains(&res.y),
                "implausible visible placement: {res:?}"
            );
        }
    }
}
