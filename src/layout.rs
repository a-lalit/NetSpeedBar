#![forbid(unsafe_code)]

use std::cmp::Ordering;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutMode {
    TwoLine,
    SingleLine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RectPx {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl RectPx {
    pub const fn width(self) -> i32 {
        self.right - self.left
    }

    pub const fn height(self) -> i32 {
        self.bottom - self.top
    }
}

/// User-selectable position of the speed widget relative to the taskbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TaskbarAnchor {
    /// Immediately to the left of `TrayNotifyWnd` (current v2.1 behavior).
    #[default]
    NearTray,
    /// Far left edge of the taskbar, next to the Start/Search/Widgets cluster.
    TaskbarLeft,
    /// Geometric center of the taskbar free area (between left edge and tray).
    TaskbarCenter,
    /// Far right edge of the taskbar, before the Show Desktop sliver.
    TaskbarRight,
    /// Bottom end of a vertical (sidebar) taskbar.
    TaskbarBottom,
    /// Top end of a vertical (sidebar) taskbar.
    TaskbarTop,
    /// Floats on the desktop just off the taskbar edge, centered on the monitor.
    FloatingDesktop,
}

impl TaskbarAnchor {
    pub const ALL: [TaskbarAnchor; 7] = [
        TaskbarAnchor::NearTray,
        TaskbarAnchor::TaskbarLeft,
        TaskbarAnchor::TaskbarCenter,
        TaskbarAnchor::TaskbarRight,
        TaskbarAnchor::TaskbarBottom,
        TaskbarAnchor::TaskbarTop,
        TaskbarAnchor::FloatingDesktop,
    ];

    /// Stable TOML/menu key for this anchor.
    pub const fn as_key(self) -> &'static str {
        match self {
            TaskbarAnchor::NearTray => "near_tray",
            TaskbarAnchor::TaskbarLeft => "left",
            TaskbarAnchor::TaskbarCenter => "center",
            TaskbarAnchor::TaskbarRight => "right",
            TaskbarAnchor::TaskbarBottom => "bottom",
            TaskbarAnchor::TaskbarTop => "top",
            TaskbarAnchor::FloatingDesktop => "floating",
        }
    }

    /// Parses a config/menu key. Accepts canonical keys plus `taskbar_*` and
    /// `floating_desktop` aliases, case-insensitively. Returns `None` on unknown input.
    pub fn from_key(key: &str) -> Option<Self> {
        let k = key.trim();
        for anchor in Self::ALL {
            if k.eq_ignore_ascii_case(anchor.as_key()) {
                return Some(anchor);
            }
        }
        if k.eq_ignore_ascii_case("taskbar_left") {
            return Some(TaskbarAnchor::TaskbarLeft);
        }
        if k.eq_ignore_ascii_case("taskbar_center") {
            return Some(TaskbarAnchor::TaskbarCenter);
        }
        if k.eq_ignore_ascii_case("taskbar_right") {
            return Some(TaskbarAnchor::TaskbarRight);
        }
        if k.eq_ignore_ascii_case("taskbar_bottom") {
            return Some(TaskbarAnchor::TaskbarBottom);
        }
        if k.eq_ignore_ascii_case("taskbar_top") {
            return Some(TaskbarAnchor::TaskbarTop);
        }
        if k.eq_ignore_ascii_case("floating_desktop") {
            return Some(TaskbarAnchor::FloatingDesktop);
        }
        if k.eq_ignore_ascii_case("tray") || k.eq_ignore_ascii_case("taskbar") {
            return Some(TaskbarAnchor::NearTray);
        }
        None
    }

    /// Human-readable label for menus and tooltips.
    pub const fn display_name(self) -> &'static str {
        match self {
            TaskbarAnchor::NearTray => "Near Tray (default)",
            TaskbarAnchor::TaskbarLeft => "Taskbar Left",
            TaskbarAnchor::TaskbarCenter => "Taskbar Center",
            TaskbarAnchor::TaskbarRight => "Taskbar Right",
            TaskbarAnchor::TaskbarBottom => "Taskbar Bottom",
            TaskbarAnchor::TaskbarTop => "Taskbar Top",
            TaskbarAnchor::FloatingDesktop => "Floating Desktop",
        }
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlacementInput {
    pub taskbar: RectPx,
    pub tray: Option<RectPx>,
    pub monitor: RectPx,
    pub dpi: u32,
    pub widget_width: i32,
    pub widget_height: i32,
    pub offset_dip: i32,
    pub auto_hide: bool,
    pub fullscreen_active: bool,
}

/// Extended placement input for the v2.2 [`TaskbarAnchor`] engine.
///
/// `taskbar_icons` is the bounding rect of the task icon cluster
/// (`TaskListThumbnailWnd` / `MSTaskListWClass`) and may be `None` when the
/// shell does not expose it. `taskbar_icons_centered` mirrors the Explorer
/// `TaskbarAl` registry value (1 = centered icons) and is informational only:
/// `NearTray` always hugs `tray.left` regardless of alignment, and
/// `TaskbarLeft` always anchors at `taskbar.left + offset`. `show_desktop_sliver`
/// reserves a few px at the far end of the bar for the Show Desktop strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlacementInputV2 {
    pub taskbar: RectPx,
    pub tray: Option<RectPx>,
    pub taskbar_icons: Option<RectPx>,
    pub monitor: RectPx,
    pub dpi: u32,
    pub widget_width: i32,
    pub widget_height: i32,
    pub offset_dip: i32,
    pub auto_hide: bool,
    pub fullscreen_active: bool,
    pub anchor: TaskbarAnchor,
    pub taskbar_icons_centered: bool,
    pub show_desktop_sliver: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlacementResult {
    pub x: i32,
    pub y: i32,
    pub visible: bool,
}

/// Pure ordering key for a discovered taskbar root window.
///
/// `is_primary` marks the `Shell_TrayWnd` taskbar (the one on the primary
/// display); `monitor` is that taskbar's monitor bounds (`MONITORINFO.rcMonitor`)
/// in physical pixels, used only to order secondaries deterministically.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskbarOrderKey {
    pub is_primary: bool,
    pub monitor: RectPx,
}

/// Orders taskbar roots for `monitor_index` selection: the primary taskbar
/// (`Shell_TrayWnd`) always comes first, then every `Shell_SecondaryTrayWnd`
/// sorted by monitor position — left-to-right, then top-to-bottom — so the
/// enumeration order is stable across runs and display reconfiguration.
pub fn compare_taskbar_order(a: &TaskbarOrderKey, b: &TaskbarOrderKey) -> Ordering {
    b.is_primary.cmp(&a.is_primary).then_with(|| {
        (
            a.monitor.left,
            a.monitor.top,
            a.monitor.right,
            a.monitor.bottom,
        )
            .cmp(&(
                b.monitor.left,
                b.monitor.top,
                b.monitor.right,
                b.monitor.bottom,
            ))
    })
}

/// Resolves a configured `monitor_index` against the number of discovered
/// taskbar roots. `count == 0` (Explorer not ready / no taskbars) and any
/// out-of-range index fall back to the primary taskbar (`0`).
pub const fn resolve_monitor_index(index: usize, count: usize) -> usize {
    if count == 0 || index >= count {
        0
    } else {
        index
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutMetrics {
    pub dpi: u32,
    pub mode: LayoutMode,
    pub taskbar_height_px: i32,
    pub widget_height_px: i32,
    pub font_size_dip: f32,
    pub font_size_px: i32,
    pub h_padding_px: i32,
    pub v_padding_px: i32,
}

pub fn compute_layout_metrics(
    taskbar_height_px: i32,
    dpi: u32,
    prefer_two_lines: bool,
) -> LayoutMetrics {
    let dpi = dpi.max(96);
    let scale = dpi as f32 / 96.0;
    let clamped_taskbar_px = taskbar_height_px.max(20);
    let taskbar_dip = clamped_taskbar_px as f32 / scale;

    let mode = if !prefer_two_lines || taskbar_dip < 26.0 {
        LayoutMode::SingleLine
    } else {
        LayoutMode::TwoLine
    };

    let margin_dip = (taskbar_dip * 0.08).clamp(2.0, 4.0);
    let widget_height_px =
        (((taskbar_dip - margin_dip) * scale).round() as i32).clamp(18, clamped_taskbar_px);
    let widget_height_dip = widget_height_px as f32 / scale;

    let font_size_dip = match mode {
        LayoutMode::TwoLine => (widget_height_dip * 0.31).clamp(8.5, 12.0),
        LayoutMode::SingleLine => (widget_height_dip * 0.45).clamp(9.0, 12.5),
    };

    let font_size_px = (font_size_dip * scale).round().max(8.0) as i32;
    let v_padding_px = (2.0 * scale).round().max(1.0) as i32;
    let h_padding_px = (6.0 * scale).round().max(4.0) as i32;

    LayoutMetrics {
        dpi,
        mode,
        taskbar_height_px: clamped_taskbar_px,
        widget_height_px,
        font_size_dip,
        font_size_px,
        h_padding_px,
        v_padding_px,
    }
}

/// v2.1-compatible wrapper: always anchors `NearTray` with no icon-cluster or
/// sliver information. Kept for `tests/regression.rs` and any legacy callers.
#[allow(dead_code)]
pub fn compute_taskbar_placement(input: PlacementInput) -> PlacementResult {
    compute_taskbar_placement_v2(PlacementInputV2 {
        taskbar: input.taskbar,
        tray: input.tray,
        taskbar_icons: None,
        monitor: input.monitor,
        dpi: input.dpi,
        widget_width: input.widget_width,
        widget_height: input.widget_height,
        offset_dip: input.offset_dip,
        auto_hide: input.auto_hide,
        fullscreen_active: input.fullscreen_active,
        anchor: TaskbarAnchor::NearTray,
        taskbar_icons_centered: false,
        show_desktop_sliver: false,
    })
}

/// Maps an anchor to the one meaningful along a given taskbar orientation.
///
/// `Left`/`Right` only make sense on a horizontal bar and `Top`/`Bottom` only
/// on a vertical one. Cross-orientation edge anchors are rotated onto the bar's
/// long axis the way the corresponding screen edge maps when the bar is turned
/// sideways: on a horizontal bar `Top` -> `TaskbarLeft` and `Bottom` ->
/// `TaskbarRight`; on a vertical bar `Left` -> `TaskbarTop` and
/// `Right` -> `TaskbarBottom`. `NearTray`, `TaskbarCenter` and
/// `FloatingDesktop` are orientation-agnostic.
const fn normalize_anchor(anchor: TaskbarAnchor, is_horizontal: bool) -> TaskbarAnchor {
    match (anchor, is_horizontal) {
        (TaskbarAnchor::TaskbarTop, true) => TaskbarAnchor::TaskbarLeft,
        (TaskbarAnchor::TaskbarBottom, true) => TaskbarAnchor::TaskbarRight,
        (TaskbarAnchor::TaskbarLeft, false) => TaskbarAnchor::TaskbarTop,
        (TaskbarAnchor::TaskbarRight, false) => TaskbarAnchor::TaskbarBottom,
        _ => anchor,
    }
}

/// Right/bottom edge (exclusive) that `NearTray` anchors against when the tray
/// window is missing: right of the task icon cluster when it hugs the left/top
/// end of the bar, otherwise the historical ~180 DIP reserve from the far edge.
fn near_tray_fallback_edge(input: &PlacementInputV2, is_horizontal: bool, dpi: i32) -> i32 {
    if let Some(icons) = input.taskbar_icons
        && !input.taskbar_icons_centered
        && icons.width() > 0
        && icons.height() > 0
    {
        let hugs_start = if is_horizontal {
            icons.left <= input.taskbar.left + input.taskbar.width() / 4
        } else {
            icons.top <= input.taskbar.top + input.taskbar.height() / 4
        };
        if hugs_start {
            return if is_horizontal {
                icons.right + 4
            } else {
                icons.bottom + 4
            };
        }
    }
    if is_horizontal {
        input.taskbar.right - (180 * dpi + 48) / 96
    } else {
        input.taskbar.bottom - (180 * dpi + 48) / 96
    }
}

/// Clamps `value` into `[lo, hi]`, tolerating an inverted range (widget larger
/// than the taskbar) by pinning to `lo`.
fn clamp_axis(value: i32, lo: i32, hi: i32) -> i32 {
    value.clamp(lo, hi.max(lo))
}

/// Computes the screen-space origin for [`TaskbarAnchor::FloatingDesktop`]: the
/// widget floats just off the taskbar edge, centered on the monitor along the
/// free axis, and is clamped inside the monitor bounds.
const FLOAT_EDGE_MARGIN: i32 = 4;

fn compute_floating_placement(input: &PlacementInputV2, gap_px: i32) -> PlacementResult {
    let is_horizontal = input.taskbar.width() >= input.taskbar.height();
    let w = input.widget_width;
    let h = input.widget_height;

    let (x, y) = if is_horizontal {
        // Taskbar hugs top or bottom of the monitor: float above/below it.
        // `near_bottom` is true when the bar's bottom edge is closer to the
        // monitor bottom than its top edge is to the monitor top.
        let near_bottom =
            input.monitor.bottom - input.taskbar.bottom < input.taskbar.top - input.monitor.top;
        let y = if near_bottom {
            input.taskbar.top - gap_px - h
        } else {
            input.taskbar.bottom + gap_px
        };
        let x = input.monitor.left + (input.monitor.width() - w) / 2;
        (x, y)
    } else {
        // Vertical sidebar: float to its right (left edge) or left (right edge).
        let near_right =
            input.monitor.right - input.taskbar.right < input.taskbar.left - input.monitor.left;
        let x = if near_right {
            input.taskbar.left - gap_px - w
        } else {
            input.taskbar.right + gap_px
        };
        let y = input.monitor.top + (input.monitor.height() - h) / 2;
        (x, y)
    };

    let x = clamp_axis(
        x,
        input.monitor.left + FLOAT_EDGE_MARGIN,
        input.monitor.right - w - FLOAT_EDGE_MARGIN,
    );
    let y = clamp_axis(
        y,
        input.monitor.top + FLOAT_EDGE_MARGIN,
        input.monitor.bottom - h - FLOAT_EDGE_MARGIN,
    );
    PlacementResult {
        x,
        y,
        visible: true,
    }
}

/// v2.2 placement engine supporting all [`TaskbarAnchor`] positions.
///
/// Geometry rules (all coordinates in physical pixels):
/// - Horizontal bar: `NearTray` anchors left of `tray.left - offset` (or the
///   icon-cluster/reserve fallback when the tray is missing); `TaskbarLeft` at
///   `taskbar.left + offset`; `TaskbarCenter` centers the widget inside the free
///   area `[taskbar.left, tray.left)` (or the full bar without a tray);
///   `TaskbarRight` at `taskbar.right - offset - widget_width - sliver`.
/// - Vertical bar: `NearTray` above `tray.top - offset`; `TaskbarTop` at
///   `taskbar.top + offset`; `TaskbarBottom` at
///   `taskbar.bottom - offset - widget_height - sliver`; `TaskbarCenter`
///   vertically centered in the free area above the tray.
/// - `FloatingDesktop` floats off the taskbar edge, centered on the monitor.
/// - Cross-orientation edge anchors are normalized by `normalize_anchor`.
/// - The result is always clamped inside the taskbar (or monitor for floating).
pub fn compute_taskbar_placement_v2(input: PlacementInputV2) -> PlacementResult {
    if input.fullscreen_active
        || input.taskbar.width() <= 0
        || input.taskbar.height() <= 0
        || input.widget_width <= 0
        || input.widget_height <= 0
    {
        return PlacementResult {
            x: 0,
            y: 0,
            visible: false,
        };
    }

    if input.auto_hide {
        let visible_w = input.taskbar.right.min(input.monitor.right)
            - input.taskbar.left.max(input.monitor.left);
        let visible_h = input.taskbar.bottom.min(input.monitor.bottom)
            - input.taskbar.top.max(input.monitor.top);
        if visible_w < 6 || visible_h < 6 {
            return PlacementResult {
                x: 0,
                y: 0,
                visible: false,
            };
        }
    }

    let dpi = input.dpi.max(96) as i32;
    let offset_px = (input.offset_dip * dpi + 48) / 96;
    let gap_px = (8 * dpi + 48) / 96;
    let sliver_px = if input.show_desktop_sliver {
        (8 * dpi + 48) / 96
    } else {
        0
    };
    let is_horizontal = input.taskbar.width() >= input.taskbar.height();

    if input.anchor == TaskbarAnchor::FloatingDesktop {
        return compute_floating_placement(&input, gap_px);
    }

    let anchor = normalize_anchor(input.anchor, is_horizontal);
    let (x, y) = if is_horizontal {
        // Valid tray must sit strictly inside the bar's left/right extent.
        let tray_left = input
            .tray
            .filter(|t| t.width() > 0 && t.left > input.taskbar.left)
            .map(|t| t.left);
        let free_right = tray_left.unwrap_or(input.taskbar.right);
        let fallback_edge = near_tray_fallback_edge(&input, true, dpi);
        let x = match anchor {
            TaskbarAnchor::NearTray => {
                let edge = tray_left.unwrap_or(fallback_edge);
                edge - offset_px - input.widget_width
            }
            // TaskbarLeft is the reachable left-edge anchor; TaskbarTop/Bottom
            // were normalized away above and FloatingDesktop returned early.
            TaskbarAnchor::TaskbarLeft
            | TaskbarAnchor::TaskbarTop
            | TaskbarAnchor::TaskbarBottom
            | TaskbarAnchor::FloatingDesktop => input.taskbar.left + offset_px,
            TaskbarAnchor::TaskbarCenter => {
                input.taskbar.left + (free_right - input.taskbar.left - input.widget_width) / 2
            }
            TaskbarAnchor::TaskbarRight => {
                input.taskbar.right - offset_px - input.widget_width - sliver_px
            }
        };
        let y = input.taskbar.top + (input.taskbar.height() - input.widget_height) / 2;
        (x, y)
    } else {
        let tray_top = input
            .tray
            .filter(|t| t.height() > 0 && t.top > input.taskbar.top)
            .map(|t| t.top);
        let fallback_edge = near_tray_fallback_edge(&input, false, dpi);
        let y = match anchor {
            TaskbarAnchor::NearTray => {
                let edge = tray_top.unwrap_or(fallback_edge);
                edge - offset_px - input.widget_height
            }
            // TaskbarTop is the reachable top-edge anchor; TaskbarLeft/Right
            // were normalized away above and FloatingDesktop returned early.
            TaskbarAnchor::TaskbarTop
            | TaskbarAnchor::TaskbarLeft
            | TaskbarAnchor::TaskbarRight
            | TaskbarAnchor::FloatingDesktop => input.taskbar.top + offset_px,
            TaskbarAnchor::TaskbarCenter => {
                input.taskbar.top
                    + (tray_top.unwrap_or(input.taskbar.bottom)
                        - input.taskbar.top
                        - input.widget_height)
                        / 2
            }
            TaskbarAnchor::TaskbarBottom => {
                input.taskbar.bottom - offset_px - input.widget_height - sliver_px
            }
        };
        let x = input.taskbar.left + (input.taskbar.width() - input.widget_width) / 2;
        (x, y)
    };

    // Clamp strictly inside the taskbar bounds; pin to the start edge when the
    // widget is larger than the bar so the result stays deterministic.
    let x = clamp_axis(
        x,
        input.taskbar.left + 2,
        input.taskbar.right - input.widget_width - 2,
    );
    let y = clamp_axis(
        y,
        input.taskbar.top + 2,
        input.taskbar.bottom - input.widget_height - 2,
    );
    PlacementResult {
        x,
        y,
        visible: true,
    }
}

/// Computes the screen-space `(x, y)` origin for the click-to-open Resource Monitor flyout,
/// anchored centered above the taskbar widget (or below if the taskbar is at the top) and
/// clamped safely inside the monitor bounds with a DPI-scaled margin.
pub fn compute_flyout_placement(
    anchor: RectPx,
    monitor: RectPx,
    flyout_w: i32,
    flyout_h: i32,
    dpi: u32,
) -> (i32, i32) {
    let dpi = dpi.max(96) as i32;
    let gap = (10 * dpi + 48) / 96;
    let margin = (10 * dpi + 48) / 96;

    let desired_x = anchor.left + (anchor.width() - flyout_w) / 2;
    let min_x = monitor.left + margin;
    let max_x = (monitor.right - margin - flyout_w).max(min_x);
    let x = desired_x.clamp(min_x, max_x);

    let above_y = anchor.top - gap - flyout_h;
    let below_y = anchor.bottom + gap;
    let y = if above_y >= monitor.top + margin {
        above_y
    } else {
        let max_y = (monitor.bottom - margin - flyout_h).max(monitor.top + margin);
        below_y.clamp(monitor.top + margin, max_y)
    };

    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_taskbar_scales_with_dpi() {
        let m100 = compute_layout_metrics(48, 96, true);
        assert_eq!(m100.mode, LayoutMode::TwoLine);
        assert!(m100.widget_height_px <= 48 && m100.widget_height_px >= 40);
        assert!((m100.font_size_dip - 12.0).abs() < 0.1);
        assert_eq!(m100.font_size_px, 12);

        let m150 = compute_layout_metrics(72, 144, true);
        assert_eq!(m150.mode, LayoutMode::TwoLine);
        assert!(m150.widget_height_px <= 72 && m150.widget_height_px >= 60);
        assert!((m150.font_size_dip - 12.0).abs() < 0.1);
        assert_eq!(m150.font_size_px, 18);

        let m200 = compute_layout_metrics(96, 192, true);
        assert_eq!(m200.mode, LayoutMode::TwoLine);
        assert!(m200.widget_height_px <= 96 && m200.widget_height_px >= 80);
        assert!((m200.font_size_dip - 12.0).abs() < 0.1);
        assert_eq!(m200.font_size_px, 24);
    }

    #[test]
    fn small_taskbar_scales_down_proportionally() {
        let normal = compute_layout_metrics(48, 96, true);
        let small32 = compute_layout_metrics(32, 96, true);
        assert_eq!(small32.mode, LayoutMode::TwoLine);
        assert!(small32.widget_height_px < normal.widget_height_px);
        assert!(small32.widget_height_px <= 32 && small32.widget_height_px >= 26);
        assert!(small32.font_size_dip < normal.font_size_dip);
        assert!(small32.font_size_dip >= 8.5);
        let avail_h = small32.widget_height_px - 2 * small32.v_padding_px;
        assert!(avail_h >= small32.font_size_px * 2);

        let small32_150 = compute_layout_metrics(48, 144, true);
        assert!((small32_150.font_size_dip - small32.font_size_dip).abs() < 0.2);
        assert!(small32_150.font_size_px > small32.font_size_px);
    }

    #[test]
    fn ultra_short_bar_falls_back_to_single_line() {
        let tiny = compute_layout_metrics(24, 96, true);
        assert_eq!(tiny.mode, LayoutMode::SingleLine);
        assert!(tiny.widget_height_px <= 24);
    }

    #[test]
    fn explicit_single_line_preference_respected() {
        let single = compute_layout_metrics(48, 96, false);
        assert_eq!(single.mode, LayoutMode::SingleLine);
    }

    #[test]
    fn placement_anchors_left_of_tray_on_normal_and_small_taskbars() {
        let monitor = RectPx {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let normal = compute_taskbar_placement(PlacementInput {
            taskbar: RectPx {
                left: 0,
                top: 1032,
                right: 1920,
                bottom: 1080,
            },
            tray: Some(RectPx {
                left: 1620,
                top: 1032,
                right: 1920,
                bottom: 1080,
            }),
            monitor,
            dpi: 96,
            widget_width: 84,
            widget_height: 44,
            offset_dip: 8,
            auto_hide: false,
            fullscreen_active: false,
        });
        assert!(normal.visible);
        assert_eq!(normal.x, 1620 - 8 - 84);
        assert_eq!(normal.y, 1032 + (48 - 44) / 2);

        let small = compute_taskbar_placement(PlacementInput {
            taskbar: RectPx {
                left: 0,
                top: 1048,
                right: 1920,
                bottom: 1080,
            },
            tray: Some(RectPx {
                left: 1700,
                top: 1048,
                right: 1920,
                bottom: 1080,
            }),
            monitor,
            dpi: 96,
            widget_width: 68,
            widget_height: 29,
            offset_dip: 8,
            auto_hide: false,
            fullscreen_active: false,
        });
        assert!(small.visible);
        assert_eq!(small.x, 1700 - 8 - 68);
        // v2.2 clamps with a 2px taskbar inset; a 29px widget in a 32px bar
        // pins to top+2 rather than the exact center (1049 -> 1050).
        assert_eq!(small.y, 1048 + 2);
    }

    #[test]
    fn placement_hides_when_fullscreen_or_autohidden_offscreen() {
        let monitor = RectPx {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let fullscreen = compute_taskbar_placement(PlacementInput {
            taskbar: RectPx {
                left: 0,
                top: 1032,
                right: 1920,
                bottom: 1080,
            },
            tray: Some(RectPx {
                left: 1620,
                top: 1032,
                right: 1920,
                bottom: 1080,
            }),
            monitor,
            dpi: 96,
            widget_width: 84,
            widget_height: 44,
            offset_dip: 8,
            auto_hide: false,
            fullscreen_active: true,
        });
        assert!(!fullscreen.visible);

        let hidden_bar = compute_taskbar_placement(PlacementInput {
            taskbar: RectPx {
                left: 0,
                top: 1078,
                right: 1920,
                bottom: 1126,
            },
            tray: Some(RectPx {
                left: 1620,
                top: 1078,
                right: 1920,
                bottom: 1126,
            }),
            monitor,
            dpi: 96,
            widget_width: 84,
            widget_height: 44,
            offset_dip: 8,
            auto_hide: true,
            fullscreen_active: false,
        });
        assert!(!hidden_bar.visible);
    }

    fn v2_input(anchor: TaskbarAnchor, taskbar: RectPx, tray: Option<RectPx>) -> PlacementInputV2 {
        PlacementInputV2 {
            taskbar,
            tray,
            taskbar_icons: None,
            monitor: RectPx {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
            dpi: 96,
            widget_width: 84,
            widget_height: 44,
            offset_dip: 8,
            auto_hide: false,
            fullscreen_active: false,
            anchor,
            taskbar_icons_centered: false,
            show_desktop_sliver: false,
        }
    }

    const BOTTOM_BAR: RectPx = RectPx {
        left: 0,
        top: 1032,
        right: 1920,
        bottom: 1080,
    };
    const TRAY_RIGHT: RectPx = RectPx {
        left: 1620,
        top: 1032,
        right: 1920,
        bottom: 1080,
    };
    const TOP_BAR: RectPx = RectPx {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 48,
    };
    const TRAY_TOP_BAR: RectPx = RectPx {
        left: 1620,
        top: 0,
        right: 1920,
        bottom: 48,
    };
    const LEFT_BAR: RectPx = RectPx {
        left: 0,
        top: 0,
        right: 48,
        bottom: 1080,
    };
    const TRAY_LEFT_BAR: RectPx = RectPx {
        left: 0,
        top: 900,
        right: 48,
        bottom: 1080,
    };
    const RIGHT_BAR: RectPx = RectPx {
        left: 1872,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    const TRAY_RIGHT_BAR: RectPx = RectPx {
        left: 1872,
        top: 900,
        right: 1920,
        bottom: 1080,
    };

    #[test]
    fn anchor_keys_round_trip_and_aliases() {
        for anchor in TaskbarAnchor::ALL {
            assert_eq!(TaskbarAnchor::from_key(anchor.as_key()), Some(anchor));
        }
        assert_eq!(
            TaskbarAnchor::from_key("NEAR_TRAY"),
            Some(TaskbarAnchor::NearTray)
        );
        assert_eq!(
            TaskbarAnchor::from_key("taskbar_left"),
            Some(TaskbarAnchor::TaskbarLeft)
        );
        assert_eq!(
            TaskbarAnchor::from_key("Taskbar_Center"),
            Some(TaskbarAnchor::TaskbarCenter)
        );
        assert_eq!(
            TaskbarAnchor::from_key("taskbar_right"),
            Some(TaskbarAnchor::TaskbarRight)
        );
        assert_eq!(
            TaskbarAnchor::from_key("taskbar_bottom"),
            Some(TaskbarAnchor::TaskbarBottom)
        );
        assert_eq!(
            TaskbarAnchor::from_key("taskbar_top"),
            Some(TaskbarAnchor::TaskbarTop)
        );
        assert_eq!(
            TaskbarAnchor::from_key("floating_desktop"),
            Some(TaskbarAnchor::FloatingDesktop)
        );
        assert_eq!(TaskbarAnchor::from_key("bogus"), None);
        assert_eq!(TaskbarAnchor::default(), TaskbarAnchor::NearTray);
    }

    #[test]
    fn horizontal_bottom_taskbar_all_anchors() {
        // NearTray: left of tray (1620) minus 8px offset minus 84px widget.
        let r = compute_taskbar_placement_v2(v2_input(
            TaskbarAnchor::NearTray,
            BOTTOM_BAR,
            Some(TRAY_RIGHT),
        ));
        assert!(r.visible);
        assert_eq!(r.x, 1620 - 8 - 84);
        assert_eq!(r.y, 1032 + (48 - 44) / 2);

        // TaskbarLeft: taskbar.left + offset.
        let r = compute_taskbar_placement_v2(v2_input(
            TaskbarAnchor::TaskbarLeft,
            BOTTOM_BAR,
            Some(TRAY_RIGHT),
        ));
        assert_eq!(r.x, 8);

        // TaskbarCenter: center of free area [0, 1620).
        let r = compute_taskbar_placement_v2(v2_input(
            TaskbarAnchor::TaskbarCenter,
            BOTTOM_BAR,
            Some(TRAY_RIGHT),
        ));
        assert_eq!(r.x, (1620 - 84) / 2);

        // TaskbarRight: far edge minus offset and widget (no sliver reserved).
        let r = compute_taskbar_placement_v2(v2_input(
            TaskbarAnchor::TaskbarRight,
            BOTTOM_BAR,
            Some(TRAY_RIGHT),
        ));
        assert_eq!(r.x, 1920 - 8 - 84);

        // With sliver: extra ~8px reserve at 96 DPI.
        let mut input = v2_input(TaskbarAnchor::TaskbarRight, BOTTOM_BAR, Some(TRAY_RIGHT));
        input.show_desktop_sliver = true;
        let r = compute_taskbar_placement_v2(input);
        assert_eq!(r.x, 1920 - 8 - 84 - 8);

        // FloatingDesktop: centered on monitor, 8px above the bar.
        let r = compute_taskbar_placement_v2(v2_input(
            TaskbarAnchor::FloatingDesktop,
            BOTTOM_BAR,
            Some(TRAY_RIGHT),
        ));
        assert_eq!(r.x, (1920 - 84) / 2);
        assert_eq!(r.y, 1032 - 8 - 44);
    }

    #[test]
    fn horizontal_top_taskbar_all_anchors() {
        let r = compute_taskbar_placement_v2(v2_input(
            TaskbarAnchor::NearTray,
            TOP_BAR,
            Some(TRAY_TOP_BAR),
        ));
        assert_eq!(r.x, 1620 - 8 - 84);
        assert_eq!(r.y, (48 - 44) / 2);

        let r = compute_taskbar_placement_v2(v2_input(
            TaskbarAnchor::TaskbarCenter,
            TOP_BAR,
            Some(TRAY_TOP_BAR),
        ));
        assert_eq!(r.x, (1620 - 84) / 2);

        // FloatingDesktop mirrors below the top bar.
        let r = compute_taskbar_placement_v2(v2_input(
            TaskbarAnchor::FloatingDesktop,
            TOP_BAR,
            Some(TRAY_TOP_BAR),
        ));
        assert_eq!(r.y, 48 + 8);
        assert_eq!(r.x, (1920 - 84) / 2);
    }

    #[test]
    fn vertical_left_taskbar_all_anchors() {
        // Widget is 84 wide x 44 high in the shared helper; NearTray anchors above tray.top.
        // The 84px widget is wider than the 48px bar, so x clamps to the left edge.
        let r = compute_taskbar_placement_v2(v2_input(
            TaskbarAnchor::NearTray,
            LEFT_BAR,
            Some(TRAY_LEFT_BAR),
        ));
        assert!(r.visible);
        assert_eq!(r.y, 900 - 8 - 44);
        assert_eq!(r.x, LEFT_BAR.left + 2);

        let r = compute_taskbar_placement_v2(v2_input(
            TaskbarAnchor::TaskbarTop,
            LEFT_BAR,
            Some(TRAY_LEFT_BAR),
        ));
        assert_eq!(r.y, 8);

        // Free area above tray is [0, 900): centered vertically.
        let r = compute_taskbar_placement_v2(v2_input(
            TaskbarAnchor::TaskbarCenter,
            LEFT_BAR,
            Some(TRAY_LEFT_BAR),
        ));
        assert_eq!(r.y, (900 - 44) / 2);

        let r = compute_taskbar_placement_v2(v2_input(
            TaskbarAnchor::TaskbarBottom,
            LEFT_BAR,
            Some(TRAY_LEFT_BAR),
        ));
        assert_eq!(r.y, 1080 - 8 - 44);

        // FloatingDesktop sits to the right of the left-edge sidebar.
        let r = compute_taskbar_placement_v2(v2_input(
            TaskbarAnchor::FloatingDesktop,
            LEFT_BAR,
            Some(TRAY_LEFT_BAR),
        ));
        assert_eq!(r.x, 48 + 8);
        assert_eq!(r.y, (1080 - 44) / 2);
    }

    #[test]
    fn vertical_right_taskbar_all_anchors() {
        let r = compute_taskbar_placement_v2(v2_input(
            TaskbarAnchor::NearTray,
            RIGHT_BAR,
            Some(TRAY_RIGHT_BAR),
        ));
        assert_eq!(r.y, 900 - 8 - 44);

        let r = compute_taskbar_placement_v2(v2_input(
            TaskbarAnchor::TaskbarBottom,
            RIGHT_BAR,
            Some(TRAY_RIGHT_BAR),
        ));
        assert_eq!(r.y, 1080 - 8 - 44);

        // FloatingDesktop sits to the left of the right-edge sidebar.
        let r = compute_taskbar_placement_v2(v2_input(
            TaskbarAnchor::FloatingDesktop,
            RIGHT_BAR,
            Some(TRAY_RIGHT_BAR),
        ));
        assert_eq!(r.x, 1872 - 8 - 84);
        assert_eq!(r.y, (1080 - 44) / 2);
    }

    #[test]
    fn cross_orientation_anchors_normalize() {
        // TaskbarTop/Bottom on a horizontal bar map to Left/Right ends.
        let r = compute_taskbar_placement_v2(v2_input(
            TaskbarAnchor::TaskbarTop,
            BOTTOM_BAR,
            Some(TRAY_RIGHT),
        ));
        assert_eq!(r.x, 8);
        let r = compute_taskbar_placement_v2(v2_input(
            TaskbarAnchor::TaskbarBottom,
            BOTTOM_BAR,
            Some(TRAY_RIGHT),
        ));
        assert_eq!(r.x, 1920 - 8 - 84);

        // TaskbarLeft/Right on a vertical bar map to Top/Bottom ends.
        let r = compute_taskbar_placement_v2(v2_input(
            TaskbarAnchor::TaskbarLeft,
            LEFT_BAR,
            Some(TRAY_LEFT_BAR),
        ));
        assert_eq!(r.y, 8);
        let r = compute_taskbar_placement_v2(v2_input(
            TaskbarAnchor::TaskbarRight,
            LEFT_BAR,
            Some(TRAY_LEFT_BAR),
        ));
        assert_eq!(r.y, 1080 - 8 - 44);
    }

    #[test]
    fn placement_clamps_oversized_widget_inside_taskbar() {
        let mut input = v2_input(TaskbarAnchor::TaskbarCenter, BOTTOM_BAR, Some(TRAY_RIGHT));
        input.widget_width = 5000;
        let r = compute_taskbar_placement_v2(input);
        assert!(r.visible);
        assert_eq!(r.x, BOTTOM_BAR.left + 2);
        assert!(r.x + input.widget_width > BOTTOM_BAR.right); // overflows but pinned deterministically

        let mut input = v2_input(TaskbarAnchor::FloatingDesktop, BOTTOM_BAR, Some(TRAY_RIGHT));
        input.widget_width = 5000;
        let r = compute_taskbar_placement_v2(input);
        assert_eq!(r.x, 4);
    }

    #[test]
    fn near_tray_falls_back_to_icon_cluster_or_reserve() {
        // No tray, no icons: historical ~180px reserve from the right edge.
        let r = compute_taskbar_placement_v2(v2_input(TaskbarAnchor::NearTray, BOTTOM_BAR, None));
        assert_eq!(r.x, 1920 - 180 - 8 - 84);

        // No tray, left-hugging icon cluster: anchors right of the cluster.
        let mut input = v2_input(TaskbarAnchor::NearTray, BOTTOM_BAR, None);
        input.taskbar_icons = Some(RectPx {
            left: 40,
            top: 1040,
            right: 600,
            bottom: 1072,
        });
        let r = compute_taskbar_placement_v2(input);
        assert_eq!(r.x, 600 + 4 - 8 - 84);

        // Centered icon cluster is ignored for the NearTray fallback.
        let mut input = v2_input(TaskbarAnchor::NearTray, BOTTOM_BAR, None);
        input.taskbar_icons = Some(RectPx {
            left: 800,
            top: 1040,
            right: 1120,
            bottom: 1072,
        });
        input.taskbar_icons_centered = true;
        let r = compute_taskbar_placement_v2(input);
        assert_eq!(r.x, 1920 - 180 - 8 - 84);
    }

    #[test]
    fn v2_respects_fullscreen_and_autohide() {
        let mut input = v2_input(TaskbarAnchor::TaskbarCenter, BOTTOM_BAR, Some(TRAY_RIGHT));
        input.fullscreen_active = true;
        assert!(!compute_taskbar_placement_v2(input).visible);

        let mut input = v2_input(TaskbarAnchor::TaskbarLeft, BOTTOM_BAR, Some(TRAY_RIGHT));
        input.auto_hide = true;
        input.taskbar = RectPx {
            left: 0,
            top: 1078,
            right: 1920,
            bottom: 1126,
        };
        assert!(!compute_taskbar_placement_v2(input).visible);
    }

    #[test]
    fn flyout_placement_anchors_above_and_clamps_to_monitor() {
        let monitor = RectPx {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let anchor = RectPx {
            left: 1750,
            top: 1034,
            right: 1910,
            bottom: 1078,
        };
        let (x, y) = compute_flyout_placement(anchor, monitor, 340, 360, 96);
        assert!(x + 340 <= monitor.right - 10);
        assert!(x >= monitor.left + 10);
        assert_eq!(y, anchor.top - 10 - 360);
    }

    #[test]
    fn monitor_index_resolution_falls_back_to_primary() {
        // No taskbars discovered (Explorer restarting) -> primary.
        assert_eq!(resolve_monitor_index(0, 0), 0);
        assert_eq!(resolve_monitor_index(3, 0), 0);
        // In-range indices pass through unchanged.
        assert_eq!(resolve_monitor_index(0, 1), 0);
        assert_eq!(resolve_monitor_index(1, 3), 1);
        assert_eq!(resolve_monitor_index(2, 3), 2);
        // Out-of-range -> primary (0), not clamped to the last secondary.
        assert_eq!(resolve_monitor_index(3, 3), 0);
        assert_eq!(resolve_monitor_index(99, 2), 0);
    }

    #[test]
    fn taskbar_ordering_primary_first_then_left_to_right() {
        let mon_left = RectPx {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        let mon_right = RectPx {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let mon_above = RectPx {
            left: 0,
            top: -1080,
            right: 1920,
            bottom: 0,
        };

        let primary = TaskbarOrderKey {
            is_primary: true,
            monitor: mon_right,
        };
        let secondary_left = TaskbarOrderKey {
            is_primary: false,
            monitor: mon_left,
        };
        let secondary_above = TaskbarOrderKey {
            is_primary: false,
            monitor: mon_above,
        };

        // Primary always sorts before every secondary, regardless of position.
        assert_eq!(
            compare_taskbar_order(&primary, &secondary_left),
            Ordering::Less
        );
        assert_eq!(
            compare_taskbar_order(&secondary_left, &primary),
            Ordering::Greater
        );
        // Among secondaries: left-to-right first, then top-to-bottom.
        assert_eq!(
            compare_taskbar_order(&secondary_left, &secondary_above),
            Ordering::Less
        );
        assert_eq!(
            compare_taskbar_order(&secondary_above, &secondary_left),
            Ordering::Greater
        );
        assert_eq!(compare_taskbar_order(&primary, &primary), Ordering::Equal);
    }

    #[test]
    fn placement_on_secondary_monitor_negative_coordinates() {
        // Secondary monitor to the LEFT of the primary: monitor rect has
        // negative X. The engine is coordinate-agnostic; NearTray must anchor
        // left of the tray inside that monitor's own taskbar rect.
        let mut input = v2_input(TaskbarAnchor::NearTray, BOTTOM_BAR, Some(TRAY_RIGHT));
        input.monitor = RectPx {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        input.taskbar = RectPx {
            left: -1920,
            top: 1032,
            right: 0,
            bottom: 1080,
        };
        input.tray = Some(RectPx {
            left: -300,
            top: 1032,
            right: 0,
            bottom: 1080,
        });
        let r = compute_taskbar_placement_v2(input);
        assert!(r.visible);
        assert_eq!(r.x, -300 - 8 - 84);
        assert_eq!(r.y, 1032 + (48 - 44) / 2);

        // FloatingDesktop clamps inside the secondary monitor bounds.
        let mut input = v2_input(TaskbarAnchor::FloatingDesktop, BOTTOM_BAR, Some(TRAY_RIGHT));
        input.monitor = RectPx {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        input.taskbar = RectPx {
            left: -1920,
            top: 1032,
            right: 0,
            bottom: 1080,
        };
        let r = compute_taskbar_placement_v2(input);
        assert!(r.visible);
        assert_eq!(r.x, -1920 + (1920 - 84) / 2);
        assert_eq!(r.y, 1032 - 8 - 44);
    }
}
