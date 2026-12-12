#![forbid(unsafe_code)]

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlacementResult {
    pub x: i32,
    pub y: i32,
    pub visible: bool,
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

pub fn compute_taskbar_placement(input: PlacementInput) -> PlacementResult {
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
    let is_horizontal = input.taskbar.width() >= input.taskbar.height();

    if is_horizontal {
        let fallback_right = input.taskbar.right - (180 * dpi + 48) / 96;
        let anchor_right = input
            .tray
            .filter(|t| t.width() > 0 && t.left > input.taskbar.left)
            .map_or(fallback_right, |t| t.left);

        let x = (anchor_right - offset_px - input.widget_width).max(input.taskbar.left + 4);
        let y = input.taskbar.top + ((input.taskbar.height() - input.widget_height) / 2);
        PlacementResult {
            x,
            y,
            visible: true,
        }
    } else {
        let anchor_bottom = input
            .tray
            .filter(|t| t.height() > 0 && t.top > input.taskbar.top)
            .map_or(input.taskbar.bottom - (180 * dpi + 48) / 96, |t| t.top);

        let x = input.taskbar.left + ((input.taskbar.width() - input.widget_width) / 2);
        let y = (anchor_bottom - offset_px - input.widget_height).max(input.taskbar.top + 4);
        PlacementResult {
            x,
            y,
            visible: true,
        }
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
        assert_eq!(small.y, 1048 + (32 - 29) / 2);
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
}
