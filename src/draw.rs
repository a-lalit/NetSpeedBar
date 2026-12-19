#![forbid(unsafe_code)]

use std::f32::consts::PI;

use crate::format::{
    StackStr, UnitMode, format_arrow_speed, format_elapsed_secs, format_speed, format_total_bytes,
};
use crate::history::ResourceHistory;
use crate::layout::{LayoutMetrics, LayoutMode, RectPx};
use crate::rate::{AdapterInfo, AdapterRate};
use crate::resources::{
    DisplayMode, LATENCY_HISTORY_LEN, LatencyView, ResourceSnapshot, SessionStats, UsageView,
    format_gb_pair, format_int, format_net_compact, format_pct,
};
use crate::theme::{Rgba, StyleOptions, StyleTheme, ThemePalette};

pub const MAX_TEXT_CMDS: usize = 56;
pub const FLYOUT_WIDTH_DIP: i32 = 348;
pub const FLYOUT_HEIGHT_DIP: i32 = 460;

/// Borrowed inputs for the resource flyout, including session and adapter detail.
pub struct FlyoutView<'a> {
    pub snap: &'a ResourceSnapshot,
    pub history: &'a ResourceHistory,
    pub session: SessionStats,
    pub adapters: &'a [AdapterInfo],
    pub rates: &'a [AdapterRate],
    pub options: StyleOptions,
    /// v2.3 Pro: data-quota totals, present only when enabled + licensed.
    pub usage: Option<&'a UsageView>,
    /// v2.3 Pro: latency probe history, present only when enabled + licensed.
    pub latency: Option<&'a LatencyView>,
}

/// DIP height of the v2.3 Pro usage/latency band inside the shared flyout
/// footer (0 when neither section is present, keeping the free-tier layout
/// pixel-identical to v2.2).
fn pro_band_dip(view: &FlyoutView<'_>) -> i32 {
    match (view.usage.is_some(), view.latency.is_some()) {
        (true, _) => 76,
        (false, true) => 56,
        (false, false) => 0,
    }
}

/// Total flyout height in DIP for the given view: base height plus the Pro
/// band when usage and/or latency sections are present.
pub fn flyout_height_dip(view: &FlyoutView<'_>) -> i32 {
    FLYOUT_HEIGHT_DIP + pro_band_dip(view)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy)]
pub struct TextDrawCmd {
    pub text: StackStr<48>,
    pub rect: RectPx,
    pub font_px: i32,
    pub bold: bool,
    pub mono: bool,
    pub align: TextAlign,
    pub color: Rgba,
}

impl Default for TextDrawCmd {
    fn default() -> Self {
        Self {
            text: StackStr::empty(),
            rect: RectPx {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            font_px: 12,
            bold: false,
            mono: false,
            align: TextAlign::Left,
            color: Rgba::rgb(255, 255, 255),
        }
    }
}

/// Fixed-capacity stack buffer of text draw commands (zero heap allocations per tick).
pub struct TextCmdList {
    cmds: [TextDrawCmd; MAX_TEXT_CMDS],
    len: usize,
}

impl Default for TextCmdList {
    fn default() -> Self {
        Self::new()
    }
}

impl TextCmdList {
    pub fn new() -> Self {
        Self {
            cmds: [TextDrawCmd::default(); MAX_TEXT_CMDS],
            len: 0,
        }
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn push(
        &mut self,
        text: &str,
        rect: RectPx,
        font_px: i32,
        bold: bool,
        mono: bool,
        align: TextAlign,
        color: Rgba,
    ) {
        if self.len >= MAX_TEXT_CMDS {
            return;
        }
        let mut s = StackStr::<48>::empty();
        s.push_bytes(text.as_bytes());
        self.cmds[self.len] = TextDrawCmd {
            text: s,
            rect,
            font_px: font_px.max(8),
            bold,
            mono,
            align,
            color,
        };
        self.len += 1;
    }

    pub fn as_slice(&self) -> &[TextDrawCmd] {
        &self.cmds[..self.len]
    }
}

/// Premultiplied BGRA 2D canvas operating directly on a `DibSurface` pixel slice.
pub struct Canvas<'a> {
    pixels: &'a mut [u32],
    width: i32,
    height: i32,
}

impl<'a> Canvas<'a> {
    pub fn new(pixels: &'a mut [u32], width: i32, height: i32) -> Self {
        Self {
            pixels,
            width: width.max(0),
            height: height.max(0),
        }
    }

    pub fn clear(&mut self, color: Rgba) {
        self.pixels.fill(color.to_premul_bgra());
    }

    #[inline]
    pub fn blend_pixel(&mut self, x: i32, y: i32, color: Rgba, coverage: f32) {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return;
        }
        if color.a == 0 {
            return;
        }
        let cov = (coverage.clamp(0.0, 1.0) * 255.0).round() as u32;
        if cov == 0 {
            return;
        }
        // Integer approximation of the previous f32 source-over blend:
        // sa = a*cov/255, out = src_premul + dst_premul*(1-sa).
        let sa = (u32::from(color.a) * cov + 127) / 255;
        if sa == 0 {
            return;
        }
        let inv = 255 - sa;
        let sr = (u32::from(color.r) * sa + 127) / 255;
        let sg = (u32::from(color.g) * sa + 127) / 255;
        let sb = (u32::from(color.b) * sa + 127) / 255;

        let idx = (y as usize) * (self.width as usize) + (x as usize);
        let d = self.pixels[idx];
        let da = (d >> 24) & 0xFF;
        let dr = (d >> 16) & 0xFF;
        let dg = (d >> 8) & 0xFF;
        let db = d & 0xFF;

        let oa = (sa + (da * inv + 127) / 255).min(255);
        let or = (sr + (dr * inv + 127) / 255).min(255);
        let og = (sg + (dg * inv + 127) / 255).min(255);
        let ob = (sb + (db * inv + 127) / 255).min(255);
        self.pixels[idx] = (oa << 24) | (or << 16) | (og << 8) | ob;
    }

    pub fn fill_rounded_rect(&mut self, rect: RectPx, radius: f32, color: Rgba) {
        let w = rect.width() as f32;
        let h = rect.height() as f32;
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let r = radius.clamp(0.0, (w * 0.5).min(h * 0.5));
        let cx = rect.left as f32 + w * 0.5;
        let cy = rect.top as f32 + h * 0.5;
        let half_w = w * 0.5 - r;
        let half_h = h * 0.5 - r;

        let x0 = (rect.left - 1).max(0);
        let y0 = (rect.top - 1).max(0);
        let x1 = (rect.right + 1).min(self.width);
        let y1 = (rect.bottom + 1).min(self.height);

        for y in y0..y1 {
            let py = y as f32 + 0.5 - cy;
            let dy = py.abs() - half_h;
            for x in x0..x1 {
                let px = x as f32 + 0.5 - cx;
                let dx = px.abs() - half_w;
                let dist = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r;
                if dist < 0.75 {
                    let cov = (0.5 - dist).clamp(0.0, 1.0);
                    self.blend_pixel(x, y, color, cov);
                }
            }
        }
    }

    pub fn stroke_rounded_rect(&mut self, rect: RectPx, radius: f32, thickness: f32, color: Rgba) {
        let w = rect.width() as f32;
        let h = rect.height() as f32;
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let r = radius.clamp(0.0, (w * 0.5).min(h * 0.5));
        let cx = rect.left as f32 + w * 0.5;
        let cy = rect.top as f32 + h * 0.5;
        let half_w = w * 0.5 - r;
        let half_h = h * 0.5 - r;
        let half_t = (thickness * 0.5).max(0.5);

        let x0 = (rect.left - 2).max(0);
        let y0 = (rect.top - 2).max(0);
        let x1 = (rect.right + 2).min(self.width);
        let y1 = (rect.bottom + 2).min(self.height);

        for y in y0..y1 {
            let py = y as f32 + 0.5 - cy;
            let dy = py.abs() - half_h;
            for x in x0..x1 {
                let px = x as f32 + 0.5 - cx;
                let dx = px.abs() - half_w;
                let dist = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r;
                let band = dist.abs() - half_t;
                if band < 0.75 {
                    let cov = (0.5 - band).clamp(0.0, 1.0);
                    self.blend_pixel(x, y, color, cov);
                }
            }
        }
    }

    pub fn fill_circle(&mut self, cx: f32, cy: f32, radius: f32, color: Rgba) {
        let x0 = ((cx - radius - 1.5).floor() as i32).max(0);
        let y0 = ((cy - radius - 1.5).floor() as i32).max(0);
        let x1 = ((cx + radius + 1.5).ceil() as i32).min(self.width);
        let y1 = ((cy + radius + 1.5).ceil() as i32).min(self.height);
        for y in y0..y1 {
            let dy = y as f32 + 0.5 - cy;
            for x in x0..x1 {
                let dx = x as f32 + 0.5 - cx;
                let dist = dx.hypot(dy) - radius;
                if dist < 0.75 {
                    let cov = (0.5 - dist).clamp(0.0, 1.0);
                    self.blend_pixel(x, y, color, cov);
                }
            }
        }
    }

    /// Draws an anti-aliased circular arc from `start_deg` sweeping `sweep_deg` clockwise (0 deg = 12 o'clock).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_arc(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        thickness: f32,
        start_deg: f32,
        sweep_deg: f32,
        color: Rgba,
    ) {
        if sweep_deg.abs() <= 0.1 || radius <= 0.5 {
            return;
        }
        let half_t = (thickness * 0.5).max(0.6);
        let outer = radius + half_t + 1.5;
        let x0 = ((cx - outer).floor() as i32).max(0);
        let y0 = ((cy - outer).floor() as i32).max(0);
        let x1 = ((cx + outer).ceil() as i32).min(self.width);
        let y1 = ((cy + outer).ceil() as i32).min(self.height);

        let full = sweep_deg.abs() >= 359.5;
        let start_norm = start_deg.rem_euclid(360.0);
        let sweep = sweep_deg.clamp(0.0, 360.0);

        for y in y0..y1 {
            let dy = y as f32 + 0.5 - cy;
            for x in x0..x1 {
                let dx = x as f32 + 0.5 - cx;
                let r = dx.hypot(dy);
                let ring_d = (r - radius).abs() - half_t;
                if ring_d >= 0.75 {
                    continue;
                }
                let radial_cov = (0.5 - ring_d).clamp(0.0, 1.0);
                if full {
                    self.blend_pixel(x, y, color, radial_cov);
                } else {
                    let deg = (dx.atan2(-dy) * (180.0 / PI)).rem_euclid(360.0);
                    let rel = (deg - start_norm).rem_euclid(360.0);
                    if rel <= sweep {
                        self.blend_pixel(x, y, color, radial_cov);
                    }
                }
            }
        }
        if !full {
            let s_rad = (start_norm - 90.0).to_radians();
            let e_rad = (start_norm + sweep - 90.0).to_radians();
            self.fill_circle(
                cx + radius * s_rad.cos(),
                cy + radius * s_rad.sin(),
                half_t,
                color,
            );
            self.fill_circle(
                cx + radius * e_rad.cos(),
                cy + radius * e_rad.sin(),
                half_t,
                color,
            );
        }
    }

    pub fn draw_line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, thickness: f32, color: Rgba) {
        let half_t = (thickness * 0.5).max(0.5);
        let min_x = ((x0.min(x1) - half_t - 1.5).floor() as i32).max(0);
        let max_x = ((x0.max(x1) + half_t + 1.5).ceil() as i32).min(self.width);
        let min_y = ((y0.min(y1) - half_t - 1.5).floor() as i32).max(0);
        let max_y = ((y0.max(y1) + half_t + 1.5).ceil() as i32).min(self.height);

        let vx = x1 - x0;
        let vy = y1 - y0;
        let len_sq = vx * vx + vy * vy;
        if len_sq < 1e-6 {
            self.fill_circle(x0, y0, half_t, color);
            return;
        }

        for y in min_y..max_y {
            let py = y as f32 + 0.5;
            for x in min_x..max_x {
                let px = x as f32 + 0.5;
                let t = (((px - x0) * vx + (py - y0) * vy) / len_sq).clamp(0.0, 1.0);
                let cx = x0 + vx * t;
                let cy = y0 + vy * t;
                let d = (px - cx).hypot(py - cy) - half_t;
                if d < 0.75 {
                    let cov = (0.5 - d).clamp(0.0, 1.0);
                    self.blend_pixel(x, y, color, cov);
                }
            }
        }
    }

    pub fn draw_dashed_hline(&mut self, left: i32, right: i32, y: i32, color: Rgba) {
        for x in left..right {
            if ((x - left) / 4) % 2 == 0 {
                self.blend_pixel(x, y, color, 1.0);
            }
        }
    }

    /// Renders a smooth filled sparkline area + crisp stroke from a slice of `0.0..=1.0` values.
    pub fn draw_sparkline(&mut self, rect: RectPx, values: &[f32], stroke: Rgba, fill_alpha: u8) {
        let w = rect.width();
        let h = rect.height();
        if w <= 2 || h <= 2 || values.is_empty() {
            return;
        }
        let n = values.len();
        let x_start = rect.left;
        let y_bottom = rect.bottom as f32 - 1.0;
        let y_span = (h as f32 - 3.0).max(1.0);

        for px in 0..w {
            let frac = if w > 1 {
                px as f32 / (w - 1) as f32
            } else {
                0.0
            };
            let v = sample_series(values, frac);
            let top_y = y_bottom - v * y_span;
            let yi_start = (top_y.ceil() as i32).max(rect.top);
            for y in yi_start..rect.bottom {
                let depth = ((y as f32 - top_y) / y_span.max(1.0)).clamp(0.0, 1.0);
                let a = (f32::from(fill_alpha) * (1.0 - depth * 0.65)).round() as u8;
                self.blend_pixel(x_start + px, y, stroke.with_alpha(a), 1.0);
            }
        }

        let segs = n.max(2) - 1;
        let mut prev_x = rect.left as f32 + 0.5;
        let mut prev_y = y_bottom - values[0].clamp(0.0, 1.0) * y_span;
        for i in 1..=segs {
            let frac = i as f32 / segs as f32;
            let x = rect.left as f32 + 0.5 + frac * (w as f32 - 1.0);
            let y = y_bottom - sample_series(values, frac) * y_span;
            self.draw_line(prev_x, prev_y, x, y, 1.6, stroke);
            prev_x = x;
            prev_y = y;
        }
    }

    /// Renders a true 3-layer stacked area chart (User bottom, System middle, Disk/IO top).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_stacked_3layer(
        &mut self,
        rect: RectPx,
        s1: &[f32],
        s2: &[f32],
        s3: &[f32],
        c1: Rgba,
        c2: Rgba,
        c3: Rgba,
    ) {
        let w = rect.width();
        let h = rect.height();
        if w <= 2 || h <= 2 {
            return;
        }
        let y_bot = rect.bottom as f32 - 1.0;
        let y_span = (h as f32 - 2.0).max(1.0);

        for px in 0..w {
            let frac = if w > 1 {
                px as f32 / (w - 1) as f32
            } else {
                0.0
            };
            let v1 = sample_series(s1, frac);
            let v2 = (v1 + sample_series(s2, frac)).clamp(0.0, 1.0);
            let v3 = (v2 + sample_series(s3, frac)).clamp(0.0, 1.0);

            let y1 = (y_bot - v1 * y_span).round() as i32;
            let y2 = (y_bot - v2 * y_span).round() as i32;
            let y3 = (y_bot - v3 * y_span).round() as i32;
            let x = rect.left + px;

            for y in y3.max(rect.top)..y2.clamp(rect.top, rect.bottom) {
                self.blend_pixel(x, y, c3.with_alpha(230), 1.0);
            }
            for y in y2.max(rect.top)..y1.clamp(rect.top, rect.bottom) {
                self.blend_pixel(x, y, c2.with_alpha(235), 1.0);
            }
            for y in y1.max(rect.top)..rect.bottom {
                self.blend_pixel(x, y, c1.with_alpha(240), 1.0);
            }
        }
    }

    /// Renders a liquid-fill rounded tank with sinusoidal wave crest & frosted glass border.
    pub fn draw_liquid_tank(
        &mut self,
        rect: RectPx,
        level: f32,
        fill_color: Rgba,
        border_color: Rgba,
        phase: f32,
    ) {
        let w = rect.width();
        let h = rect.height();
        if w <= 4 || h <= 4 {
            return;
        }
        let radius = (w.min(h) as f32 * 0.28).clamp(4.0, 14.0);
        self.fill_rounded_rect(rect, radius, Rgba::new(0x0F, 0x17, 0x2A, 185));

        let lv = level.clamp(0.08, 0.96);
        let fill_top_base = rect.bottom as f32 - lv * (h as f32 - 3.0);
        let wave_amp = (h as f32 * 0.04).clamp(1.2, 3.2);

        let cx = rect.left as f32 + w as f32 * 0.5;
        let cy = rect.top as f32 + h as f32 * 0.5;
        let half_w = w as f32 * 0.5 - radius;
        let half_h = h as f32 * 0.5 - radius;

        for y in rect.top..rect.bottom {
            let py = y as f32 + 0.5 - cy;
            let dy = py.abs() - half_h;
            for x in rect.left..rect.right {
                let px = x as f32 + 0.5 - cx;
                let dx = px.abs() - half_w;
                let dist = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius;
                if dist >= 0.5 {
                    continue;
                }
                let t = (x - rect.left) as f32 / w.max(1) as f32;
                let wave_y = fill_top_base + (t * PI * 2.0 + phase).sin() * wave_amp;
                if (y as f32) >= wave_y {
                    let clip_cov = (0.5 - dist).clamp(0.0, 1.0);
                    let crest = if (y as f32 - wave_y) < 1.8 {
                        fill_color.lerp(Rgba::rgb(255, 255, 255), 0.30)
                    } else {
                        fill_color
                    };
                    self.blend_pixel(x, y, crest.with_alpha(225), clip_cov);
                }
            }
        }

        self.stroke_rounded_rect(rect, radius, 1.6, border_color);
    }

    /// Renders a fluid sine-wave ribbon: soft fill under a sinusoidal crest line.
    /// `amp_frac` scales the crest amplitude (0.0 = flat baseline, 1.0 = full height).
    /// `phase` shifts the wave horizontally; `cycles` sets wave count across `rect`.
    /// Allocation-free: iterates pixels directly on the canvas slice.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_sine_ribbon(
        &mut self,
        rect: RectPx,
        cycles: f32,
        phase: f32,
        amp_frac: f32,
        color: Rgba,
        fill_alpha: u8,
    ) {
        let w = rect.width();
        let h = rect.height();
        if w <= 2 || h <= 3 {
            return;
        }
        let baseline = rect.bottom as f32 - 1.5;
        let crest_top = rect.top as f32 + 1.0;
        let span = (baseline - crest_top).max(2.0);
        let tau = 2.0 * PI;

        let mut prev: Option<(f32, f32)> = None;
        for px in 0..w {
            let frac = if w > 1 {
                px as f32 / (w - 1) as f32
            } else {
                0.0
            };
            let wave = (tau * cycles * frac + phase).sin();
            // Crest rides between baseline - span*amp_frac and baseline.
            let crest_y = baseline - span * (0.5 + 0.5 * wave) * amp_frac.clamp(0.05, 1.0);
            let x = rect.left as f32 + px as f32 + 0.5;
            // Soft fill from crest down to the baseline.
            let yi0 = (crest_y.ceil() as i32).max(rect.top);
            for y in yi0..rect.bottom {
                let depth = ((y as f32 - crest_y) / span.max(1.0)).clamp(0.0, 1.0);
                let a = (f32::from(fill_alpha) * (1.0 - depth * 0.7)).round() as u8;
                self.blend_pixel(rect.left + px, y, color.with_alpha(a), 1.0);
            }
            if let Some((px0, py0)) = prev {
                self.draw_line(px0, py0, x, crest_y, 1.6, color);
            }
            prev = Some((x, crest_y));
        }
        // Bright crest dot at the right edge for a polished tip.
        if let Some((x, y)) = prev {
            self.fill_circle(x, y, 1.2, color);
        }
    }

    /// Renders a horizontal segmented LED bar meter.
    pub fn draw_led_bar_horizontal(
        &mut self,
        rect: RectPx,
        level: f32,
        segments: usize,
        pal: &ThemePalette,
    ) {
        let segs = segments.max(4);
        let gap = 2;
        let total_gap = gap * (segs as i32 - 1);
        let seg_w = ((rect.width() - total_gap) / segs as i32).max(2);
        let lit = ((level.clamp(0.0, 1.0) * segs as f32).round() as usize).min(segs);

        for i in 0..segs {
            let x = rect.left + i as i32 * (seg_w + gap);
            let r = RectPx {
                left: x,
                top: rect.top,
                right: (x + seg_w).min(rect.right),
                bottom: rect.bottom,
            };
            let frac = i as f32 / (segs - 1).max(1) as f32;
            let color = if i < lit {
                led_band_color(frac, pal)
            } else {
                pal.track_bg
            };
            self.fill_rounded_rect(r, 1.5, color);
        }
    }

    /// Renders a vertical audio-style LED column with optional peak-hold segment.
    pub fn draw_led_bar_vertical(
        &mut self,
        rect: RectPx,
        level: f32,
        peak: f32,
        segments: usize,
        pal: &ThemePalette,
    ) {
        let segs = segments.max(4);
        let gap = 2;
        let total_gap = gap * (segs as i32 - 1);
        let seg_h = ((rect.height() - total_gap) / segs as i32).max(2);
        let lit = ((level.clamp(0.0, 1.0) * segs as f32).round() as usize).min(segs);
        let peak_idx = ((peak.clamp(0.0, 1.0) * (segs - 1) as f32).round() as usize).min(segs - 1);

        for i in 0..segs {
            let y_bottom = rect.bottom - i as i32 * (seg_h + gap);
            let y_top = (y_bottom - seg_h).max(rect.top);
            let r = RectPx {
                left: rect.left,
                top: y_top,
                right: rect.right,
                bottom: y_bottom,
            };
            let frac = i as f32 / (segs - 1).max(1) as f32;
            let color = if i < lit {
                led_band_color(frac, pal)
            } else if peak > level + 0.05 && i == peak_idx {
                led_band_color(frac, pal).with_alpha(150)
            } else {
                pal.track_bg
            };
            self.fill_rounded_rect(r, 1.4, color);
        }
    }
}

fn led_band_color(frac: f32, pal: &ThemePalette) -> Rgba {
    if frac < 0.62 {
        pal.load_low
    } else if frac < 0.85 {
        pal.load_mid
    } else {
        pal.load_high
    }
}

fn sample_series(values: &[f32], frac: f32) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    if values.len() == 1 {
        return values[0].clamp(0.0, 1.0);
    }
    let pos = frac.clamp(0.0, 1.0) * (values.len() - 1) as f32;
    let i0 = (pos.floor() as usize).min(values.len() - 1);
    let i1 = (i0 + 1).min(values.len() - 1);
    let t = pos - i0 as f32;
    (values[i0] * (1.0 - t) + values[i1] * t).clamp(0.0, 1.0)
}

fn fill_series(ring: &crate::history::RingHistory<48>, div: f32, out: &mut [f32; 48]) -> usize {
    let n = ring.len().min(48);
    for (i, slot) in out.iter_mut().enumerate().take(n) {
        *slot = (ring.get(i) / div).clamp(0.0, 1.0);
    }
    n
}

fn fill_net_down_series(history: &ResourceHistory, out: &mut [f32; 48]) -> usize {
    let n = history.net_down_bps.len().min(48);
    for (i, slot) in out.iter_mut().enumerate().take(n) {
        *slot = history.net_down_norm(i);
    }
    n
}

fn fill_net_up_series(history: &ResourceHistory, out: &mut [f32; 48]) -> usize {
    let n = history.net_up_bps.len().min(48);
    for (i, slot) in out.iter_mut().enumerate().take(n) {
        *slot = history.net_up_norm(i);
    }
    n
}

/// Writes a u32 as decimal digits into a `StackStr` (zero heap allocations).
fn push_u32_str<const N: usize>(out: &mut StackStr<N>, mut v: u32) {
    let mut tmp = [0u8; 10];
    let mut i = tmp.len();
    loop {
        i -= 1;
        tmp[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    out.push_bytes(&tmp[i..]);
}

fn scale_px(dip: i32, dpi: u32) -> i32 {
    (dip * dpi.max(96) as i32 + 48) / 96
}

/// Returns true when the taskbar strip visual consumes rolling history samples.
/// Used by the UI thread to skip history-signature work for text-only styles/modes.
pub const fn style_uses_history_visual(style: StyleTheme, mode: DisplayMode) -> bool {
    style_visual_width_dip(style, mode) > 0
}

const fn style_visual_width_dip(style: StyleTheme, mode: DisplayMode) -> i32 {
    if matches!(style, StyleTheme::Classic)
        || matches!(mode, DisplayMode::NetSpeedOnly | DisplayMode::CompactCard)
        || (matches!(style, StyleTheme::Terminal) && matches!(mode, DisplayMode::ResourceMonitor))
    {
        return 0;
    }
    match style {
        StyleTheme::Orbit => 32,
        // Tile renders its sub-pills as the full strip layout (no side visual).
        StyleTheme::Tile => 0,
        StyleTheme::Neon | StyleTheme::Wave => 64,
        _ => 56,
    }
}

/// Computes the taskbar widget pixel dimensions for the selected style and display mode.
pub fn taskbar_widget_size(
    metrics: LayoutMetrics,
    style: StyleTheme,
    mode: DisplayMode,
) -> (i32, i32) {
    let h = metrics.widget_height_px;
    let vis_w_dip = style_visual_width_dip(style, mode);
    let chrome_dip = if vis_w_dip > 0 {
        5 + vis_w_dip + 6 + 7
    } else {
        7 + 7
    };

    let text_area_dip = match (style, mode, metrics.mode) {
        (StyleTheme::Classic, DisplayMode::NetSpeedOnly, LayoutMode::TwoLine) => 84,
        (StyleTheme::Classic, DisplayMode::NetSpeedOnly, LayoutMode::SingleLine) => 164,
        (_, DisplayMode::NetSpeedOnly, LayoutMode::TwoLine) => 98,
        (_, DisplayMode::NetSpeedOnly, LayoutMode::SingleLine) => 178,
        (_, DisplayMode::CompactPill, LayoutMode::TwoLine) => 140,
        (_, DisplayMode::CompactPill, LayoutMode::SingleLine) => 242,
        (_, DisplayMode::CompactCard, LayoutMode::TwoLine) => 168,
        (_, DisplayMode::CompactCard, LayoutMode::SingleLine) => 252,
        (StyleTheme::Terminal, DisplayMode::ResourceMonitor, LayoutMode::TwoLine) => 228,
        (StyleTheme::Terminal, DisplayMode::ResourceMonitor, LayoutMode::SingleLine) => 372,
        (_, DisplayMode::ResourceMonitor, LayoutMode::TwoLine) => 226,
        (_, DisplayMode::ResourceMonitor, LayoutMode::SingleLine) => 388,
    };

    (scale_px(chrome_dip + text_area_dip, metrics.dpi).max(64), h)
}

fn format_cpu_ram_filtered(snap: &ResourceSnapshot, options: StyleOptions) -> StackStr<48> {
    let mut out = StackStr::<48>::empty();
    if options.show_cpu {
        out.push_bytes(b"CPU ");
        let pct = format_pct(snap.cpu_pct);
        out.push_bytes(pct.as_str().as_bytes());
    }
    if options.show_ram {
        if !out.as_str().is_empty() {
            out.push_bytes(b"  ");
        }
        out.push_bytes(b"RAM ");
        let pct = format_pct(snap.memory.used_pct);
        out.push_bytes(pct.as_str().as_bytes());
    }
    out
}

fn format_disk_filtered(snap: &ResourceSnapshot, options: StyleOptions) -> StackStr<24> {
    let mut out = StackStr::<24>::empty();
    if options.show_disk {
        out.push_bytes(b"DSK ");
        let pct = format_pct(snap.disk.activity_pct);
        out.push_bytes(pct.as_str().as_bytes());
    }
    out
}

fn resource_load_pct(snap: &ResourceSnapshot, options: StyleOptions) -> f32 {
    if options.show_cpu {
        snap.cpu_pct
    } else if options.show_ram {
        snap.memory.used_pct
    } else if options.show_disk {
        snap.disk.activity_pct
    } else {
        0.0
    }
}

/// Renders the compact Windows 11 taskbar strip in the active Figma style concept.
/// Thin wrapper: runs the style pass, then paints the v2.3 Pro link-status dot
/// once on top so every style/mode (including the early-return Terminal/Tile
/// layouts and transparent Classic) gets it from a single injection point.
#[allow(clippy::too_many_arguments)]
pub fn render_taskbar_strip(
    pixels: &mut [u32],
    width: i32,
    height: i32,
    metrics: LayoutMetrics,
    style: StyleTheme,
    display_mode: DisplayMode,
    system_light_taskbar: bool,
    units: UnitMode,
    snap: &ResourceSnapshot,
    history: &ResourceHistory,
    options: StyleOptions,
    text_cmds: &mut TextCmdList,
) {
    render_taskbar_strip_inner(
        pixels,
        width,
        height,
        metrics,
        style,
        display_mode,
        system_light_taskbar,
        units,
        snap,
        history,
        options,
        text_cmds,
    );
    if options.show_link {
        let pal = style.palette(system_light_taskbar).with_options(options);
        let mut canvas = Canvas::new(pixels, width, height);
        draw_link_status_dot(
            &mut canvas,
            width,
            height,
            metrics.dpi,
            style,
            &pal,
            snap.net_link_up,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn render_taskbar_strip_inner(
    pixels: &mut [u32],
    width: i32,
    height: i32,
    metrics: LayoutMetrics,
    style: StyleTheme,
    display_mode: DisplayMode,
    system_light_taskbar: bool,
    units: UnitMode,
    snap: &ResourceSnapshot,
    history: &ResourceHistory,
    options: StyleOptions,
    text_cmds: &mut TextCmdList,
) {
    text_cmds.clear();
    let pal = style.palette(system_light_taskbar).with_options(options);
    let mut canvas = Canvas::new(pixels, width, height);
    canvas.clear(Rgba::new(0, 0, 0, 1));

    let pad = scale_px(5, metrics.dpi).max(3);
    let mono = style.uses_monospace();
    let radius = pal.corner_radius_dip * (metrics.dpi as f32 / 96.0);

    if style != StyleTheme::Classic {
        let outer = RectPx {
            left: 1,
            top: 1,
            right: width - 1,
            bottom: height - 1,
        };
        canvas.fill_rounded_rect(outer, radius, pal.bar_bg);
        canvas.stroke_rounded_rect(outer, radius, 1.0, pal.border);
    }

    // Special Concept 04 Terminal inline monospace bar when in ResourceMonitor mode
    if style == StyleTheme::Terminal && display_mode == DisplayMode::ResourceMonitor {
        let f_px = (metrics.font_size_px - 1).max(9);
        let mid_y = height / 2;
        let cpu_ram = format_cpu_ram_filtered(snap, options);
        let resource_color = pal.load_color(resource_load_pct(snap, options));
        let dn = format_arrow_speed("↓", snap.net_down_bps, units);
        let up = format_arrow_speed("↑", snap.net_up_bps, units);
        let mut net_line = StackStr::<48>::empty();
        net_line.push_bytes(dn.as_str().as_bytes());
        net_line.push_bytes(b"  ");
        net_line.push_bytes(up.as_str().as_bytes());

        if metrics.mode == LayoutMode::SingleLine {
            let split = (pad + 2 + scale_px(150, metrics.dpi)).min(width - pad - 2);
            text_cmds.push(
                cpu_ram.as_str(),
                RectPx {
                    left: pad + 2,
                    top: 1,
                    right: split,
                    bottom: height - 1,
                },
                f_px,
                true,
                true,
                TextAlign::Left,
                resource_color,
            );
            text_cmds.push(
                net_line.as_str(),
                RectPx {
                    left: split + scale_px(6, metrics.dpi),
                    top: 1,
                    right: width - pad - 2,
                    bottom: height - 1,
                },
                f_px,
                false,
                true,
                TextAlign::Right,
                pal.accent_secondary,
            );
        } else {
            text_cmds.push(
                cpu_ram.as_str(),
                RectPx {
                    left: pad + 2,
                    top: 1,
                    right: width - pad - 2,
                    bottom: mid_y,
                },
                f_px,
                true,
                true,
                TextAlign::Left,
                resource_color,
            );
            text_cmds.push(
                net_line.as_str(),
                RectPx {
                    left: pad + 2,
                    top: mid_y,
                    right: width - pad - 2,
                    bottom: height - 1,
                },
                f_px,
                false,
                true,
                TextAlign::Left,
                pal.accent_secondary,
            );
        }
        return;
    }

    // Concept 04 Tile: full-width dual sub-pills (Upload pill + Download pill) with fill levels.
    // Tile IS the strip layout, so it replaces the generic visual+text composition entirely.
    if style == StyleTheme::Tile && display_mode == DisplayMode::ResourceMonitor {
        let pill_gap = scale_px(5, metrics.dpi).max(3);
        let pill_top = pad + scale_px(1, metrics.dpi);
        let pill_bottom = height - pad - scale_px(1, metrics.dpi);
        let pill_w = ((width - pad * 2 - pill_gap) / 2).max(24);
        let pills = [
            (
                RectPx {
                    left: pad,
                    top: pill_top,
                    right: (pad + pill_w).min(width - pad),
                    bottom: pill_bottom,
                },
                "↑",
                snap.net_up_bps,
                history.net_up_norm(history.net_up_bps.len().saturating_sub(1)),
                pal.accent_secondary,
            ),
            (
                RectPx {
                    left: pad + pill_w + pill_gap,
                    top: pill_top,
                    right: (pad + pill_w * 2 + pill_gap).min(width - pad),
                    bottom: pill_bottom,
                },
                "↓",
                snap.net_down_bps,
                history.net_down_norm(history.net_down_bps.len().saturating_sub(1)),
                pal.accent_primary,
            ),
        ];
        let f_px = (metrics.font_size_px - 1).max(9);
        for (pill, arrow, bps, fill_frac, accent) in pills {
            let pr = pill;
            canvas.fill_rounded_rect(pr, pr.height() as f32 * 0.5, pal.card_bg);
            canvas.stroke_rounded_rect(pr, pr.height() as f32 * 0.5, 1.0, pal.border);
            // Accent-tinted fill level strip along the pill bottom.
            let bar_h = scale_px(3, metrics.dpi).max(2);
            let track = RectPx {
                left: pr.left + scale_px(4, metrics.dpi),
                top: pr.bottom - bar_h - scale_px(2, metrics.dpi),
                right: pr.right - scale_px(4, metrics.dpi),
                bottom: pr.bottom - scale_px(2, metrics.dpi),
            };
            canvas.fill_rounded_rect(track, bar_h as f32 * 0.5, pal.track_bg);
            let fw = ((track.width() as f32 * fill_frac.clamp(0.02, 1.0)).round() as i32).max(3);
            canvas.fill_rounded_rect(
                RectPx {
                    left: track.left,
                    top: track.top,
                    right: (track.left + fw).min(track.right),
                    bottom: track.bottom,
                },
                bar_h as f32 * 0.5,
                accent,
            );
            let speed = format_arrow_speed(arrow, bps, units);
            text_cmds.push(
                speed.as_str(),
                RectPx {
                    left: pr.left + scale_px(3, metrics.dpi),
                    top: pr.top,
                    right: pr.right - scale_px(3, metrics.dpi),
                    bottom: track.top - scale_px(1, metrics.dpi),
                },
                f_px,
                true,
                false,
                TextAlign::Center,
                accent,
            );
        }
        return;
    }

    let vis_w_dip = style_visual_width_dip(style, display_mode);
    let show_visual = vis_w_dip > 0;
    let vis_w = if show_visual {
        scale_px(vis_w_dip, metrics.dpi).min(width / 2)
    } else {
        0
    };

    if show_visual {
        let vis_rect = RectPx {
            left: pad,
            top: pad,
            right: pad + vis_w,
            bottom: height - pad,
        };
        draw_taskbar_style_visual(
            &mut canvas,
            vis_rect,
            metrics.dpi,
            style,
            &pal,
            snap,
            history,
            text_cmds,
        );
    }

    let text_left = if show_visual {
        pad + vis_w + scale_px(6, metrics.dpi)
    } else {
        pad + 2
    };
    let text_right = width - pad - 2;
    let mid_y = height / 2;
    let bar_text_primary = pal.text_primary;
    let bar_text_muted = pal.text_muted;

    match display_mode {
        DisplayMode::NetSpeedOnly => {
            let up = format_arrow_speed("↑", snap.net_up_bps, units);
            let down = format_arrow_speed("↓", snap.net_down_bps, units);
            if metrics.mode == LayoutMode::TwoLine {
                text_cmds.push(
                    up.as_str(),
                    RectPx {
                        left: text_left,
                        top: 1,
                        right: text_right,
                        bottom: mid_y,
                    },
                    metrics.font_size_px,
                    false,
                    mono,
                    TextAlign::Right,
                    if style == StyleTheme::Classic {
                        bar_text_primary
                    } else {
                        pal.accent_secondary
                    },
                );
                text_cmds.push(
                    down.as_str(),
                    RectPx {
                        left: text_left,
                        top: mid_y,
                        right: text_right,
                        bottom: height - 1,
                    },
                    metrics.font_size_px,
                    false,
                    mono,
                    TextAlign::Right,
                    bar_text_primary,
                );
            } else {
                let mut combined = StackStr::<48>::empty();
                combined.push_bytes(up.as_str().as_bytes());
                combined.push_bytes(b"  ");
                combined.push_bytes(down.as_str().as_bytes());
                text_cmds.push(
                    combined.as_str(),
                    RectPx {
                        left: text_left,
                        top: 0,
                        right: text_right,
                        bottom: height,
                    },
                    metrics.font_size_px,
                    false,
                    mono,
                    TextAlign::Right,
                    bar_text_primary,
                );
            }
        }
        DisplayMode::CompactPill => {
            let cpu_ram = format_cpu_ram_filtered(snap, options);
            let resource_color = pal.load_color(resource_load_pct(snap, options));
            let net = format_net_compact(snap.net_down_bps, snap.net_up_bps, units);
            let f_px = (metrics.font_size_px - 1).max(9);
            if metrics.mode == LayoutMode::SingleLine {
                let split = (text_left + scale_px(148, metrics.dpi))
                    .min(text_right - scale_px(82, metrics.dpi))
                    .max(text_left + 1);
                text_cmds.push(
                    cpu_ram.as_str(),
                    RectPx {
                        left: text_left,
                        top: 1,
                        right: split,
                        bottom: height - 1,
                    },
                    f_px,
                    true,
                    mono,
                    TextAlign::Left,
                    resource_color,
                );
                text_cmds.push(
                    net.as_str(),
                    RectPx {
                        left: (split + scale_px(4, metrics.dpi)).min(text_right),
                        top: 1,
                        right: text_right,
                        bottom: height - 1,
                    },
                    f_px,
                    false,
                    mono,
                    TextAlign::Right,
                    bar_text_primary,
                );
            } else {
                text_cmds.push(
                    cpu_ram.as_str(),
                    RectPx {
                        left: text_left,
                        top: 1,
                        right: text_right,
                        bottom: mid_y,
                    },
                    f_px,
                    true,
                    mono,
                    TextAlign::Left,
                    resource_color,
                );
                text_cmds.push(
                    net.as_str(),
                    RectPx {
                        left: text_left,
                        top: mid_y,
                        right: text_right,
                        bottom: height - 1,
                    },
                    f_px,
                    false,
                    mono,
                    TextAlign::Left,
                    bar_text_primary,
                );
            }
        }
        DisplayMode::ResourceMonitor => {
            let f_px = (metrics.font_size_px - 1).max(9);
            let cpu_ram = format_cpu_ram_filtered(snap, options);
            let dsk = format_disk_filtered(snap, options);
            let resource_color = pal.load_color(resource_load_pct(snap, options));

            let up = format_arrow_speed("↑", snap.net_up_bps, units);
            let down = format_arrow_speed("↓", snap.net_down_bps, units);

            if metrics.mode == LayoutMode::SingleLine {
                let mut left_all = StackStr::<48>::empty();
                let has_cpu_ram = !cpu_ram.as_str().is_empty();
                let has_disk = !dsk.as_str().is_empty();
                left_all.push_bytes(cpu_ram.as_str().as_bytes());
                if has_cpu_ram && has_disk {
                    left_all.push_bytes(b"  ");
                }
                left_all.push_bytes(dsk.as_str().as_bytes());

                let mut net_all = StackStr::<48>::empty();
                net_all.push_bytes(up.as_str().as_bytes());
                net_all.push_bytes(b"  ");
                net_all.push_bytes(down.as_str().as_bytes());

                let split = (text_left + scale_px(204, metrics.dpi))
                    .min(text_right - scale_px(150, metrics.dpi))
                    .max(text_left + 1);
                text_cmds.push(
                    left_all.as_str(),
                    RectPx {
                        left: text_left,
                        top: 1,
                        right: split,
                        bottom: height - 1,
                    },
                    f_px,
                    true,
                    mono,
                    TextAlign::Left,
                    resource_color,
                );
                text_cmds.push(
                    net_all.as_str(),
                    RectPx {
                        left: (split + scale_px(8, metrics.dpi)).min(text_right),
                        top: 1,
                        right: text_right,
                        bottom: height - 1,
                    },
                    f_px,
                    false,
                    mono,
                    TextAlign::Right,
                    bar_text_primary,
                );
            } else {
                // Allocate explicit horizontal budget so "CPU 100%  RAM 100%" never clips.
                let left_col_right = (text_left + scale_px(132, metrics.dpi))
                    .min(text_right - scale_px(82, metrics.dpi))
                    .max(text_left + 1);
                let right_col_left = (left_col_right + scale_px(8, metrics.dpi)).min(text_right);

                text_cmds.push(
                    cpu_ram.as_str(),
                    RectPx {
                        left: text_left,
                        top: 1,
                        right: left_col_right,
                        bottom: mid_y,
                    },
                    f_px,
                    true,
                    mono,
                    TextAlign::Left,
                    resource_color,
                );
                text_cmds.push(
                    dsk.as_str(),
                    RectPx {
                        left: text_left,
                        top: mid_y,
                        right: left_col_right,
                        bottom: height - 1,
                    },
                    f_px,
                    false,
                    mono,
                    TextAlign::Left,
                    bar_text_muted,
                );
                text_cmds.push(
                    up.as_str(),
                    RectPx {
                        left: right_col_left,
                        top: 1,
                        right: text_right,
                        bottom: mid_y,
                    },
                    f_px,
                    false,
                    mono,
                    TextAlign::Right,
                    pal.accent_secondary,
                );
                text_cmds.push(
                    down.as_str(),
                    RectPx {
                        left: right_col_left,
                        top: mid_y,
                        right: text_right,
                        bottom: height - 1,
                    },
                    f_px,
                    true,
                    mono,
                    TextAlign::Right,
                    bar_text_primary,
                );
            }
        }
        DisplayMode::CompactCard => {
            // Unified floating card: ↓/↑ speeds on the left, mini utilization ring on the right.
            let f_px = (metrics.font_size_px - 1).max(9);
            let card = RectPx {
                left: text_left,
                top: pad + scale_px(1, metrics.dpi),
                right: text_right,
                bottom: height - pad - scale_px(1, metrics.dpi),
            };
            let card_r = (card.height() as f32 * 0.5).clamp(6.0, 16.0);
            canvas.fill_rounded_rect(card, card_r, pal.card_bg);
            canvas.stroke_rounded_rect(card, card_r, 1.0, pal.border);

            // Mini utilization ring fed by normalized net throughput (down+up average).
            let ring_r = (card.height() as f32 * 0.30).clamp(5.0, 11.0);
            let rcx = card.right as f32 - ring_r - scale_px(7, metrics.dpi) as f32;
            let rcy = (card.top + card.bottom) as f32 * 0.5;
            let dn_n = history.net_down_norm(history.net_down_bps.len().saturating_sub(1));
            let up_n = history.net_up_norm(history.net_up_bps.len().saturating_sub(1));
            let util = f32::midpoint(dn_n, up_n).clamp(0.0, 1.0);
            canvas.draw_arc(rcx, rcy, ring_r, 2.0, 0.0, 360.0, pal.track_bg);
            canvas.draw_arc(rcx, rcy, ring_r, 2.0, 0.0, util * 360.0, pal.accent_primary);

            let speeds_right = (rcx as i32 - scale_px(6, metrics.dpi)).max(card.left + 1);
            let speeds_rect = RectPx {
                left: card.left + scale_px(4, metrics.dpi),
                top: card.top,
                right: speeds_right.min(card.right - scale_px(2, metrics.dpi)),
                bottom: card.bottom,
            };
            let up = format_arrow_speed("↑", snap.net_up_bps, units);
            let down = format_arrow_speed("↓", snap.net_down_bps, units);
            if metrics.mode == LayoutMode::TwoLine {
                let mid_y = i32::midpoint(card.top, card.bottom);
                text_cmds.push(
                    up.as_str(),
                    RectPx {
                        left: speeds_rect.left,
                        top: card.top,
                        right: speeds_rect.right,
                        bottom: mid_y,
                    },
                    f_px,
                    false,
                    mono,
                    TextAlign::Left,
                    pal.accent_secondary,
                );
                text_cmds.push(
                    down.as_str(),
                    RectPx {
                        left: speeds_rect.left,
                        top: mid_y,
                        right: speeds_rect.right,
                        bottom: card.bottom,
                    },
                    f_px,
                    false,
                    mono,
                    TextAlign::Left,
                    bar_text_primary,
                );
            } else {
                let mut combined = StackStr::<48>::empty();
                combined.push_bytes(up.as_str().as_bytes());
                combined.push_bytes(b"  ");
                combined.push_bytes(down.as_str().as_bytes());
                text_cmds.push(
                    combined.as_str(),
                    speeds_rect,
                    f_px,
                    false,
                    mono,
                    TextAlign::Left,
                    bar_text_primary,
                );
            }
        }
    }
}

/// Semantic link-status colors (match the Heat Map ramp endpoints so they read
/// consistently on every theme and on light/dark taskbars).
const LINK_UP_COLOR: Rgba = Rgba::rgb(0x22, 0xC5, 0x5E);
const LINK_DOWN_COLOR: Rgba = Rgba::rgb(0xEF, 0x44, 0x44);

/// v2.3 Pro: ~6 px link-status dot pinned to the vertical center of the right
/// padding gutter (`text_right = width - pad - 2`, so the dot's left edge at
/// `width - 1 - 2r` never overlaps right-aligned strip text). A thin palette
/// ring keeps it visible on Classic's transparent strip and over cards.
fn draw_link_status_dot(
    canvas: &mut Canvas<'_>,
    width: i32,
    height: i32,
    dpi: u32,
    style: StyleTheme,
    pal: &ThemePalette,
    link_up: bool,
) {
    let s = |dip: i32| scale_px(dip, dpi);
    // Right padding gutter is `pad + 2` px wide (`text_right = width - pad - 2`);
    // cap the radius so the dot always fits inside it at any DPI.
    let pad = s(5).max(3);
    let r = s(3).max(2).min((pad + 1) / 2);
    if width < s(24) || height < s(16) || r * 2 + s(4) > width {
        return;
    }
    let cx = width - 1 - r;
    let cy = height / 2;
    let ring = if style == StyleTheme::Classic {
        pal.text_muted
    } else {
        pal.border
    };
    let fill = if link_up {
        LINK_UP_COLOR
    } else {
        LINK_DOWN_COLOR
    };
    canvas.fill_circle(cx as f32, cy as f32, (r + s(1).max(1)) as f32, ring);
    canvas.fill_circle(cx as f32, cy as f32, r as f32, fill);
}

#[allow(clippy::too_many_arguments)]
fn draw_taskbar_style_visual(
    canvas: &mut Canvas<'_>,
    rect: RectPx,
    dpi: u32,
    style: StyleTheme,
    pal: &ThemePalette,
    snap: &ResourceSnapshot,
    history: &ResourceHistory,
    _text_cmds: &mut TextCmdList,
) {
    match style {
        // 01. Pulse: 3 mini rolling sparklines (CPU traffic-light, MEM green, NET fixed blue)
        StyleTheme::Pulse => {
            let mut cpu_buf = [0.0f32; 48];
            let mut ram_buf = [0.0f32; 48];
            let mut dn_buf = [0.0f32; 48];
            let cpu_n = fill_series(&history.cpu_pct, 100.0, &mut cpu_buf);
            let ram_n = fill_series(&history.ram_pct, 100.0, &mut ram_buf);
            let dn_n = fill_net_down_series(history, &mut dn_buf);
            let cpu_s: &[f32] = if cpu_n > 0 {
                &cpu_buf[..cpu_n]
            } else {
                &[snap.cpu_pct / 100.0]
            };
            let ram_s: &[f32] = if ram_n > 0 {
                &ram_buf[..ram_n]
            } else {
                &[snap.memory.used_pct / 100.0]
            };
            let dn_s: &[f32] = if dn_n > 0 { &dn_buf[..dn_n] } else { &[0.1] };

            let gap = 3;
            let sw = ((rect.width() - gap * 2) / 3).max(8);
            let boxes = [
                (cpu_s, pal.load_color(snap.cpu_pct)),
                (ram_s, pal.load_color(snap.memory.used_pct)),
                (dn_s, pal.accent_secondary),
            ];
            for (i, (ser, col)) in boxes.iter().enumerate() {
                let x = rect.left + i as i32 * (sw + gap);
                let r = RectPx {
                    left: x,
                    top: rect.top + 1,
                    right: (x + sw).min(rect.right),
                    bottom: rect.bottom - 1,
                };
                canvas.fill_rounded_rect(r, 2.0, pal.card_bg);
                canvas.draw_sparkline(r, ser, *col, 95);
            }
        }
        // 02. Rings: 3 donut rings — CPU, MEM, and concentric Down/Up Network rings
        StyleTheme::Rings => {
            let cy = (rect.top + rect.bottom) as f32 * 0.5;
            let step = rect.width() as f32 / 3.0;
            let r = (step * 0.40)
                .min(rect.height() as f32 * 0.40)
                .clamp(5.0, 10.0);
            let cx1 = rect.left as f32 + step * 0.5;
            let cx2 = rect.left as f32 + step * 1.5;
            let cx3 = rect.left as f32 + step * 2.5;

            canvas.draw_arc(cx1, cy, r, 2.2, 0.0, 360.0, pal.track_bg);
            canvas.draw_arc(
                cx1,
                cy,
                r,
                2.2,
                0.0,
                (snap.cpu_pct / 100.0) * 360.0,
                pal.load_color(snap.cpu_pct),
            );
            canvas.draw_arc(cx2, cy, r, 2.2, 0.0, 360.0, pal.track_bg);
            canvas.draw_arc(
                cx2,
                cy,
                r,
                2.2,
                0.0,
                (snap.memory.used_pct / 100.0) * 360.0,
                pal.load_color(snap.memory.used_pct),
            );
            // Concentric network ring: outer = down, inner = up
            let dn_frac = history.net_down_norm(history.net_down_bps.len().saturating_sub(1));
            let up_frac = history.net_up_norm(history.net_up_bps.len().saturating_sub(1));
            canvas.draw_arc(cx3, cy, r, 2.0, 0.0, 360.0, pal.track_bg);
            canvas.draw_arc(
                cx3,
                cy,
                r,
                2.0,
                0.0,
                dn_frac.max(0.12) * 360.0,
                pal.accent_secondary,
            );
            canvas.draw_arc(
                cx3,
                cy,
                (r - 3.2).max(2.0),
                1.8,
                0.0,
                up_frac.max(0.10) * 360.0,
                pal.accent_primary,
            );
        }
        // 03. Gauge: 3 instrument-cluster 180-deg semicircle gauges with white needles
        StyleTheme::Gauge => {
            let step = rect.width() as f32 / 3.0;
            let cy = rect.bottom as f32 - 3.0;
            let r = (step * 0.44)
                .min(rect.height() as f32 * 0.72)
                .clamp(5.0, 11.0);
            let vals = [
                (snap.cpu_pct, pal.load_color(snap.cpu_pct)),
                (snap.memory.used_pct, pal.load_color(snap.memory.used_pct)),
                (snap.disk.activity_pct, pal.accent_secondary),
            ];
            for (i, (pct, col)) in vals.iter().enumerate() {
                let cx = rect.left as f32 + step * (i as f32 + 0.5);
                canvas.draw_arc(cx, cy, r, 2.4, 270.0, 180.0, pal.track_bg);
                let sweep = (*pct / 100.0) * 180.0;
                canvas.draw_arc(cx, cy, r, 2.4, 270.0, sweep, *col);
                let rad = (180.0 + sweep).to_radians();
                canvas.draw_line(
                    cx,
                    cy,
                    cx + (r - 1.5) * rad.cos(),
                    cy + (r - 1.5) * rad.sin(),
                    1.3,
                    Rgba::rgb(255, 255, 255),
                );
                canvas.fill_circle(cx, cy, 1.5, Rgba::rgb(255, 255, 255));
            }
        }
        // 04. Terminal: 3 horizontal block-bar strips
        StyleTheme::Terminal => {
            let row_h = ((rect.height() - 4) / 3).max(3);
            let vals = [
                snap.cpu_pct / 100.0,
                snap.memory.used_pct / 100.0,
                snap.disk.activity_pct / 100.0,
            ];
            for (i, v) in vals.iter().enumerate() {
                let top = rect.top + i as i32 * (row_h + 2);
                let r = RectPx {
                    left: rect.left,
                    top,
                    right: rect.right,
                    bottom: (top + row_h).min(rect.bottom),
                };
                canvas.draw_led_bar_horizontal(r, *v, 6, pal);
            }
        }
        // 05. Liquid Glass: 3 rounded square wavy-liquid tanks (CPU, MEM, NET)
        StyleTheme::LiquidGlass => {
            let gap = 3;
            let tw = ((rect.width() - gap * 2) / 3).max(8);
            let dn_frac = history.net_down_norm(history.net_down_bps.len().saturating_sub(1));
            let tanks = [
                (snap.cpu_pct / 100.0, pal.load_color(snap.cpu_pct), 0.4f32),
                (
                    snap.memory.used_pct / 100.0,
                    pal.load_color(snap.memory.used_pct),
                    1.7f32,
                ),
                (dn_frac.max(0.18), pal.accent_primary, 3.0f32),
            ];
            for (i, (lv, col, phase)) in tanks.iter().enumerate() {
                let x = rect.left + i as i32 * (tw + gap);
                let r = RectPx {
                    left: x,
                    top: rect.top + 1,
                    right: (x + tw).min(rect.right),
                    bottom: rect.bottom - 1,
                };
                canvas.draw_liquid_tank(r, *lv, *col, col.with_alpha(180), *phase);
            }
        }
        // 06. Heat Map: 4x4 cold-blue-to-hot-red mini grid + 2 vertical time strips
        StyleTheme::HeatMap => {
            let mut cpu_buf = [0.0f32; 48];
            let mut ram_buf = [0.0f32; 48];
            let mut dn_buf = [0.0f32; 48];
            let cpu_n = fill_series(&history.cpu_pct, 100.0, &mut cpu_buf);
            let ram_n = fill_series(&history.ram_pct, 100.0, &mut ram_buf);
            let dn_n = fill_net_down_series(history, &mut dn_buf);
            let cpu_s: &[f32] = if cpu_n > 0 {
                &cpu_buf[..cpu_n]
            } else {
                &[snap.cpu_pct / 100.0]
            };
            let ram_s: &[f32] = if ram_n > 0 {
                &ram_buf[..ram_n]
            } else {
                &[snap.memory.used_pct / 100.0]
            };
            let dn_s: &[f32] = if dn_n > 0 { &dn_buf[..dn_n] } else { &[0.1] };

            let grid_w = rect.height().min(rect.width() / 2);
            let g_gap = 1;
            let cell = ((grid_w - g_gap * 3) / 4).max(2);
            for idx in 0..16usize {
                let c = (idx % 4) as i32;
                let r = (idx / 4) as i32;
                let v = sample_series(cpu_s, idx as f32 / 15.0);
                let cr = RectPx {
                    left: rect.left + c * (cell + g_gap),
                    top: rect.top + r * (cell + g_gap),
                    right: rect.left + c * (cell + g_gap) + cell,
                    bottom: rect.top + r * (cell + g_gap) + cell,
                };
                canvas.fill_rounded_rect(cr, 1.0, ThemePalette::heatmap_ramp(v));
            }
            // Right half: 2 compact time-strip bars (MEM top, NET bottom)
            let strip_l = rect.left + grid_w + 4;
            let strip_r = rect.right;
            let mid_y = i32::midpoint(rect.top, rect.bottom);
            let cols = 7;
            let cw = ((strip_r - strip_l - (cols - 1)) / cols).max(2);
            for c in 0..cols {
                let f = c as f32 / (cols - 1).max(1) as f32;
                let x = strip_l + c * (cw + 1);
                canvas.fill_rounded_rect(
                    RectPx {
                        left: x,
                        top: rect.top + 2,
                        right: (x + cw).min(strip_r),
                        bottom: mid_y - 1,
                    },
                    0.8,
                    ThemePalette::heatmap_ramp(sample_series(ram_s, f)),
                );
                canvas.fill_rounded_rect(
                    RectPx {
                        left: x,
                        top: mid_y + 2,
                        right: (x + cw).min(strip_r),
                        bottom: rect.bottom - 2,
                    },
                    0.8,
                    ThemePalette::heatmap_ramp(sample_series(dn_s, f)),
                );
            }
        }
        // 08. Stacked Area: 3 outlined square mini stacked-area charts (alert = border outline!)
        StyleTheme::StackedArea => {
            let mut u_buf = [0.0f32; 48];
            let mut s_buf = [0.0f32; 48];
            let mut d_buf = [0.0f32; 48];
            let mut ram_buf = [0.0f32; 48];
            let mut dn_buf = [0.0f32; 48];
            let un = fill_series(&history.cpu_user_pct, 100.0, &mut u_buf);
            let sn = fill_series(&history.cpu_sys_pct, 100.0, &mut s_buf);
            let disk_n = fill_series(&history.disk_pct, 100.0, &mut d_buf);
            let ram_n = fill_series(&history.ram_pct, 100.0, &mut ram_buf);
            let dn_n = fill_net_down_series(history, &mut dn_buf);
            let us: &[f32] = if un > 0 { &u_buf[..un] } else { &[0.2] };
            let ss: &[f32] = if sn > 0 { &s_buf[..sn] } else { &[0.1] };
            let ds: &[f32] = if disk_n > 0 {
                &d_buf[..disk_n]
            } else {
                &[0.05]
            };
            let ram_s: &[f32] = if ram_n > 0 {
                &ram_buf[..ram_n]
            } else {
                &[snap.memory.used_pct / 100.0]
            };
            let dn_s: &[f32] = if dn_n > 0 { &dn_buf[..dn_n] } else { &[0.1] };

            let gap = 3;
            let sw = ((rect.width() - gap * 2) / 3).max(10);
            let r0 = RectPx {
                left: rect.left,
                top: rect.top + 1,
                right: rect.left + sw,
                bottom: rect.bottom - 1,
            };
            canvas.fill_rounded_rect(r0, 3.0, pal.card_bg);
            canvas.draw_stacked_3layer(
                r0,
                us,
                ss,
                ds,
                pal.accent_primary,
                pal.accent_secondary,
                pal.accent_tertiary,
            );
            canvas.stroke_rounded_rect(r0, 3.0, 1.3, pal.load_color(snap.cpu_pct));

            let r1 = RectPx {
                left: rect.left + sw + gap,
                top: rect.top + 1,
                right: rect.left + sw * 2 + gap,
                bottom: rect.bottom - 1,
            };
            canvas.fill_rounded_rect(r1, 3.0, pal.card_bg);
            canvas.draw_sparkline(r1, ram_s, pal.accent_quaternary, 150);
            canvas.stroke_rounded_rect(r1, 3.0, 1.3, pal.load_color(snap.memory.used_pct));

            let r2 = RectPx {
                left: rect.left + (sw + gap) * 2,
                top: rect.top + 1,
                right: rect.right,
                bottom: rect.bottom - 1,
            };
            canvas.fill_rounded_rect(r2, 3.0, pal.card_bg);
            canvas.draw_sparkline(r2, dn_s, pal.accent_primary, 150);
            canvas.stroke_rounded_rect(r2, 3.0, 1.3, pal.accent_quaternary);
        }
        // 09. LED Meter: 3 vertical segmented stereo LED columns climbing green -> amber -> red
        StyleTheme::LedMeter => {
            let cols = 4;
            let gap = 2;
            let cw = ((rect.width() - gap * (cols - 1)) / cols).max(4);
            let levels = [
                (snap.cpu_pct / 100.0, history.cpu_pct.max_value() / 100.0),
                (
                    snap.memory.used_pct / 100.0,
                    history.ram_pct.max_value() / 100.0,
                ),
                (
                    snap.disk.activity_pct / 100.0,
                    history.disk_pct.max_value() / 100.0,
                ),
                (
                    history.net_down_norm(history.net_down_bps.len().saturating_sub(1)),
                    1.0,
                ),
            ];
            for (i, (lv, pk)) in levels.iter().enumerate() {
                let x = rect.left + i as i32 * (cw + gap);
                let col_rect = RectPx {
                    left: x,
                    top: rect.top,
                    right: (x + cw).min(rect.right),
                    bottom: rect.bottom,
                };
                canvas.draw_led_bar_vertical(col_rect, *lv, *pk, 6, pal);
            }
        }
        // 10. Orbit: Single combined concentric 270-deg open-ring glyph (CPU outer, MEM mid, NET inner)
        StyleTheme::Orbit => {
            let cx = (rect.left + rect.right) as f32 * 0.5;
            let cy = (rect.top + rect.bottom) as f32 * 0.5;
            let r_outer = (rect.width().min(rect.height()) as f32 * 0.46).clamp(7.0, 14.0);
            let r_mid = (r_outer - 3.6).max(4.0);
            let r_in = (r_mid - 3.6).max(2.0);
            let dn_frac = history.net_down_norm(history.net_down_bps.len().saturating_sub(1));

            // 270-deg open rings starting at 225 deg (bottom-left) sweeping clockwise to 135 deg
            canvas.draw_arc(cx, cy, r_outer, 2.3, 225.0, 270.0, pal.track_bg);
            canvas.draw_arc(
                cx,
                cy,
                r_outer,
                2.3,
                225.0,
                (snap.cpu_pct / 100.0) * 270.0,
                pal.load_color(snap.cpu_pct),
            );
            canvas.draw_arc(cx, cy, r_mid, 2.3, 225.0, 270.0, pal.track_bg);
            canvas.draw_arc(
                cx,
                cy,
                r_mid,
                2.3,
                225.0,
                (snap.memory.used_pct / 100.0) * 270.0,
                pal.accent_secondary,
            );
            canvas.draw_arc(cx, cy, r_in, 2.1, 225.0, 270.0, pal.track_bg);
            canvas.draw_arc(
                cx,
                cy,
                r_in,
                2.1,
                225.0,
                dn_frac.max(0.12) * 270.0,
                pal.accent_tertiary,
            );
        }
        // 01. Neon: concentric glow rings + dual net arcs (outer = download cyan, inner = upload violet)
        StyleTheme::Neon => {
            let cx = (rect.left + rect.right) as f32 * 0.5;
            let cy = (rect.top + rect.bottom) as f32 * 0.5;
            let r = (rect.width().min(rect.height()) as f32 * 0.40).clamp(6.0, 13.0);
            let dn_frac = history.net_down_norm(history.net_down_bps.len().saturating_sub(1));
            let up_frac = history.net_up_norm(history.net_up_bps.len().saturating_sub(1));
            // Layered glow: soft violet halo + cyan mid-ring + dark track base.
            canvas.draw_arc(
                cx,
                cy,
                r + 3.2,
                3.6,
                0.0,
                360.0,
                pal.accent_secondary.with_alpha(46),
            );
            canvas.draw_arc(
                cx,
                cy,
                r + 1.4,
                2.6,
                0.0,
                360.0,
                pal.accent_primary.with_alpha(64),
            );
            canvas.draw_arc(cx, cy, r, 2.2, 0.0, 360.0, pal.track_bg);
            // Dual net arcs.
            canvas.draw_arc(
                cx,
                cy,
                r,
                2.2,
                0.0,
                dn_frac.max(0.10) * 360.0,
                pal.accent_primary,
            );
            canvas.draw_arc(
                cx,
                cy,
                (r - 3.4).max(2.0),
                1.9,
                0.0,
                up_frac.max(0.08) * 360.0,
                pal.accent_secondary,
            );
            canvas.fill_circle(cx, cy, 1.6, pal.text_primary);
        }
        // 02. Spark: dual sparkline micro-strip (down top, up bottom) + traffic-light status dot.
        StyleTheme::Spark => {
            let mut dn_buf = [0.0f32; 48];
            let mut up_buf = [0.0f32; 48];
            let dn_n = fill_net_down_series(history, &mut dn_buf);
            let up_n = fill_net_up_series(history, &mut up_buf);
            let dn_s: &[f32] = if dn_n > 0 { &dn_buf[..dn_n] } else { &[0.0] };
            let up_s: &[f32] = if up_n > 0 { &up_buf[..up_n] } else { &[0.0] };

            let dot_w = rect.height().min(scale_px(16, dpi)).max(10);
            let spark_r = RectPx {
                left: rect.left,
                top: rect.top + 1,
                right: rect.right - dot_w - 2,
                bottom: rect.bottom - 1,
            };
            let mid_y = i32::midpoint(spark_r.top, spark_r.bottom);
            canvas.draw_sparkline(
                RectPx {
                    left: spark_r.left,
                    top: spark_r.top,
                    right: spark_r.right,
                    bottom: mid_y,
                },
                dn_s,
                pal.accent_primary,
                80,
            );
            canvas.draw_sparkline(
                RectPx {
                    left: spark_r.left,
                    top: mid_y,
                    right: spark_r.right,
                    bottom: spark_r.bottom,
                },
                up_s,
                pal.accent_secondary,
                80,
            );

            // Traffic-light status dot driven by the hotter of CPU / RAM.
            let dcx = rect.right as f32 - dot_w as f32 * 0.5 - 1.0;
            let dcy = (rect.top + rect.bottom) as f32 * 0.5;
            let dr = (dot_w as f32 * 0.30).clamp(3.0, 6.0);
            let load = snap.cpu_pct.max(snap.memory.used_pct);
            canvas.fill_circle(dcx, dcy, dr + 1.6, pal.track_bg);
            canvas.fill_circle(dcx, dcy, dr, pal.load_color(load));
        }
        // 03. Wave: dual fluid sine ribbons — download (cyan) over upload (violet).
        StyleTheme::Wave => {
            let mid = i32::midpoint(rect.top, rect.bottom);
            let dn_frac = history.net_down_norm(history.net_down_bps.len().saturating_sub(1));
            let up_frac = history.net_up_norm(history.net_up_bps.len().saturating_sub(1));
            canvas.draw_sine_ribbon(
                RectPx {
                    left: rect.left,
                    top: rect.top + 1,
                    right: rect.right,
                    bottom: mid,
                },
                1.7,
                0.0,
                0.30 + 0.70 * dn_frac,
                pal.accent_primary,
                85,
            );
            canvas.draw_sine_ribbon(
                RectPx {
                    left: rect.left,
                    top: mid,
                    right: rect.right,
                    bottom: rect.bottom - 1,
                },
                1.7,
                PI,
                0.30 + 0.70 * up_frac,
                pal.accent_secondary,
                85,
            );
        }
        // 04. Tile renders its two sub-pills as the full strip layout in
        // `render_taskbar_strip`; no side visual is used (vis width = 0).
        // 15. Classic is pure text; no visual.
        StyleTheme::Tile | StyleTheme::Classic => {}
        // 14. Spectrum: five compact analyzer bands for CPU/RAM/Disk/Down/Up.
        StyleTheme::Spectrum => {
            let bands = [
                (snap.cpu_pct / 100.0, pal.load_color(snap.cpu_pct)),
                (snap.memory.used_pct / 100.0, pal.accent_quaternary),
                (snap.disk.activity_pct / 100.0, pal.accent_tertiary),
                (
                    history.net_down_norm(history.net_down_bps.len().saturating_sub(1)),
                    pal.accent_primary,
                ),
                (
                    history.net_up_norm(history.net_up_bps.len().saturating_sub(1)),
                    pal.accent_secondary,
                ),
            ];
            let gap = 2;
            let bw = ((rect.width() - gap * (bands.len() as i32 - 1)) / bands.len() as i32).max(3);
            for (i, (level, color)) in bands.iter().enumerate() {
                let x = rect.left + i as i32 * (bw + gap);
                let track = RectPx {
                    left: x,
                    top: rect.top,
                    right: (x + bw).min(rect.right),
                    bottom: rect.bottom,
                };
                canvas.fill_rounded_rect(track, 1.5, pal.track_bg);
                let fill_h = ((rect.height() - 2) as f32 * level.clamp(0.04, 1.0)) as i32;
                if fill_h > 0 {
                    canvas.fill_rounded_rect(
                        RectPx {
                            left: track.left,
                            top: track.bottom - fill_h,
                            right: track.right,
                            bottom: track.bottom,
                        },
                        1.5,
                        *color,
                    );
                }
            }
        }
    }
}

/// Renders the click-to-open Resource Monitor Flyout Panel in the exact active Figma style.
#[allow(clippy::too_many_arguments)]
pub fn render_resource_flyout(
    pixels: &mut [u32],
    width: i32,
    height: i32,
    dpi: u32,
    style: StyleTheme,
    system_light_taskbar: bool,
    units: UnitMode,
    view: &FlyoutView<'_>,
    text_cmds: &mut TextCmdList,
) {
    text_cmds.clear();
    let snap = view.snap;
    let history = view.history;
    let pal = style
        .palette(system_light_taskbar)
        .with_options(view.options);
    let mut canvas = Canvas::new(pixels, width, height);
    canvas.clear(Rgba::new(0, 0, 0, 0));

    let s = |dip: i32| scale_px(dip, dpi);
    let mono = style.uses_monospace();
    let radius = pal.flyout_radius_dip * (dpi as f32 / 96.0);

    let outer = RectPx {
        left: 1,
        top: 1,
        right: width - 1,
        bottom: height - 1,
    };
    canvas.fill_rounded_rect(outer, radius, pal.flyout_bg);
    canvas.stroke_rounded_rect(outer, radius, 1.2, pal.border);

    let pad = s(14);
    let header_title = match style {
        StyleTheme::Neon => "Neon Link",
        StyleTheme::Spark => "Spark",
        StyleTheme::Wave => "Wave Flow",
        StyleTheme::Tile => "Tile Grid",
        StyleTheme::Rings => "System",
        StyleTheme::Gauge => "Performance",
        StyleTheme::Terminal => "$ netspeedbar --details",
        StyleTheme::LiquidGlass => "Resources",
        StyleTheme::HeatMap => "Heat map",
        StyleTheme::StackedArea => "CPU usage",
        StyleTheme::LedMeter => "Levels",
        StyleTheme::Orbit => "Overview",
        StyleTheme::Spectrum => "Spectrum",
        StyleTheme::Pulse | StyleTheme::Classic => "Resource Monitor",
    };
    let header_sub = match style {
        StyleTheme::Neon => "glow telemetry",
        StyleTheme::Spark => "live strip",
        StyleTheme::Wave => "sine flow",
        StyleTheme::Tile => "up / down",
        StyleTheme::Rings => "Updated every 1 s",
        StyleTheme::StackedArea => "last 48 s",
        StyleTheme::LedMeter => "peak hold",
        _ => style.display_name(),
    };

    text_cmds.push(
        header_title,
        RectPx {
            left: pad,
            top: s(10),
            right: width - s(112),
            bottom: s(34),
        },
        s(13),
        true,
        mono,
        TextAlign::Left,
        if style == StyleTheme::Terminal {
            pal.accent_primary
        } else {
            pal.text_primary
        },
    );

    if style != StyleTheme::Terminal {
        text_cmds.push(
            header_sub,
            RectPx {
                left: width - pad - s(106),
                top: s(12),
                right: width - pad,
                bottom: s(32),
            },
            s(10),
            false,
            mono,
            TextAlign::Right,
            pal.text_muted,
        );
    }

    // The v2.3 Pro band grows the footer upward; shrink the body by the same
    // amount so every style's content area stays pixel-identical to v2.2.
    let body = RectPx {
        left: pad,
        top: s(40),
        right: width - pad,
        bottom: height - pad - s(78) - s(pro_band_dip(view)),
    };

    let mut cpu_buf = [0.0f32; 48];
    let mut cpu_u_buf = [0.0f32; 48];
    let mut cpu_s_buf = [0.0f32; 48];
    let mut ram_buf = [0.0f32; 48];
    let mut dsk_buf = [0.0f32; 48];
    let mut dn_buf = [0.0f32; 48];
    let mut up_buf = [0.0f32; 48];
    let cpu_n = fill_series(&history.cpu_pct, 100.0, &mut cpu_buf);
    let cpu_un = fill_series(&history.cpu_user_pct, 100.0, &mut cpu_u_buf);
    let cpu_sn = fill_series(&history.cpu_sys_pct, 100.0, &mut cpu_s_buf);
    let ram_n = fill_series(&history.ram_pct, 100.0, &mut ram_buf);
    let dsk_n = fill_series(&history.disk_pct, 100.0, &mut dsk_buf);
    let dn_n = fill_net_down_series(history, &mut dn_buf);
    let up_n = fill_net_up_series(history, &mut up_buf);

    let cpu_s = if cpu_n > 0 {
        &cpu_buf[..cpu_n]
    } else {
        &[snap.cpu_pct / 100.0]
    };
    let cpu_us = if cpu_un > 0 {
        &cpu_u_buf[..cpu_un]
    } else {
        &[snap.cpu_user_pct / 100.0]
    };
    let cpu_ss = if cpu_sn > 0 {
        &cpu_s_buf[..cpu_sn]
    } else {
        &[snap.cpu_system_pct / 100.0]
    };
    let ram_s = if ram_n > 0 {
        &ram_buf[..ram_n]
    } else {
        &[snap.memory.used_pct / 100.0]
    };
    let dsk_s = if dsk_n > 0 {
        &dsk_buf[..dsk_n]
    } else {
        &[snap.disk.activity_pct / 100.0]
    };
    let dn_s = if dn_n > 0 { &dn_buf[..dn_n] } else { &[0.0] };
    let up_s = if up_n > 0 { &up_buf[..up_n] } else { &[0.0] };

    match style {
        StyleTheme::Rings => {
            draw_flyout_rings(&mut canvas, body, dpi, &pal, units, snap, text_cmds);
        }
        StyleTheme::Gauge => {
            draw_flyout_gauge(&mut canvas, body, dpi, &pal, units, snap, text_cmds);
        }
        StyleTheme::Terminal => {
            draw_flyout_terminal(&mut canvas, body, dpi, &pal, units, snap, text_cmds);
        }
        StyleTheme::LiquidGlass => draw_flyout_liquid_glass(
            &mut canvas,
            body,
            dpi,
            &pal,
            units,
            snap,
            dn_s,
            up_s,
            text_cmds,
        ),
        StyleTheme::HeatMap => draw_flyout_heatmap(
            &mut canvas,
            body,
            dpi,
            &pal,
            snap,
            cpu_s,
            ram_s,
            dn_s,
            dsk_s,
            text_cmds,
        ),
        StyleTheme::Neon => draw_flyout_neon(
            &mut canvas,
            body,
            dpi,
            &pal,
            units,
            snap,
            cpu_s,
            ram_s,
            dn_s,
            up_s,
            dsk_s,
            text_cmds,
        ),
        StyleTheme::Wave => draw_flyout_wave(
            &mut canvas,
            body,
            dpi,
            &pal,
            units,
            snap,
            dn_s,
            up_s,
            cpu_s,
            ram_s,
            dsk_s,
            text_cmds,
        ),
        StyleTheme::Tile => draw_flyout_tile(
            &mut canvas,
            body,
            dpi,
            &pal,
            units,
            snap,
            cpu_s,
            ram_s,
            dn_s,
            up_s,
            dsk_s,
            text_cmds,
        ),
        StyleTheme::StackedArea => draw_flyout_stacked_area(
            &mut canvas,
            body,
            dpi,
            &pal,
            units,
            snap,
            cpu_us,
            cpu_ss,
            ram_s,
            dn_s,
            dsk_s,
            text_cmds,
        ),
        StyleTheme::LedMeter => draw_flyout_led_meter(
            &mut canvas,
            body,
            dpi,
            &pal,
            units,
            snap,
            cpu_s,
            history,
            text_cmds,
        ),
        StyleTheme::Orbit => draw_flyout_orbit(
            &mut canvas,
            body,
            dpi,
            &pal,
            units,
            snap,
            cpu_s,
            ram_s,
            dn_s,
            text_cmds,
        ),
        StyleTheme::Spark | StyleTheme::Pulse | StyleTheme::Spectrum | StyleTheme::Classic => {
            draw_flyout_pulse(
                &mut canvas,
                body,
                dpi,
                &pal,
                units,
                snap,
                cpu_s,
                ram_s,
                dn_s,
                dsk_s,
                text_cmds,
            );
        }
    }

    draw_flyout_footer(&mut canvas, width, height, dpi, pad, &pal, view, text_cmds);
}

#[allow(clippy::too_many_arguments)]
fn draw_flyout_footer(
    canvas: &mut Canvas<'_>,
    width: i32,
    height: i32,
    dpi: u32,
    pad: i32,
    pal: &ThemePalette,
    view: &FlyoutView<'_>,
    text: &mut TextCmdList,
) {
    let s = |dip: i32| scale_px(dip, dpi);
    // v2.3 Pro: the usage/latency band extends the footer upward between the
    // session stats and the ranked adapter rows.
    let pro_extra = s(pro_band_dip(view));
    let footer_h = s(76) + pro_extra;
    let top = height - pad - footer_h;
    canvas.draw_line(
        pad as f32,
        top as f32,
        (width - pad) as f32,
        top as f32,
        1.0,
        pal.border,
    );

    let mut elapsed = StackStr::<24>::empty();
    elapsed.push_bytes(b"Session ");
    let elapsed_s = format_elapsed_secs(view.session.elapsed_secs);
    elapsed.push_bytes(elapsed_s.as_str().as_bytes());
    text.push(
        elapsed.as_str(),
        RectPx {
            left: pad,
            top: top + s(5),
            right: width - pad,
            bottom: top + s(17),
        },
        s(8),
        true,
        false,
        TextAlign::Left,
        pal.text_primary,
    );

    let mut totals = StackStr::<48>::empty();
    totals.push_bytes("Total ↓ ".as_bytes());
    let total_in = format_total_bytes(view.session.total_in_bytes);
    totals.push_bytes(total_in.as_str().as_bytes());
    totals.push_bytes("   ↑ ".as_bytes());
    let total_out = format_total_bytes(view.session.total_out_bytes);
    totals.push_bytes(total_out.as_str().as_bytes());
    text.push(
        totals.as_str(),
        RectPx {
            left: pad,
            top: top + s(18),
            right: width - pad,
            bottom: top + s(30),
        },
        s(8),
        false,
        false,
        TextAlign::Left,
        pal.text_muted,
    );

    let mut avg = StackStr::<48>::empty();
    avg.push_bytes("Avg ↓ ".as_bytes());
    let avg_dn = format_speed(view.session.avg_down_bps, UnitMode::Bytes);
    avg.push_bytes(avg_dn.as_str().as_bytes());
    avg.push_bytes("  ↑ ".as_bytes());
    let avg_up = format_speed(view.session.avg_up_bps, UnitMode::Bytes);
    avg.push_bytes(avg_up.as_str().as_bytes());
    text.push(
        avg.as_str(),
        RectPx {
            left: pad,
            top: top + s(31),
            right: width - pad,
            bottom: top + s(43),
        },
        s(8),
        false,
        false,
        TextAlign::Left,
        pal.text_muted,
    );

    let mut peak = StackStr::<48>::empty();
    peak.push_bytes("Peak ↓ ".as_bytes());
    let peak_dn = format_speed(view.session.peak_down_bps, UnitMode::Bytes);
    peak.push_bytes(peak_dn.as_str().as_bytes());
    peak.push_bytes("  ↑ ".as_bytes());
    let peak_up = format_speed(view.session.peak_up_bps, UnitMode::Bytes);
    peak.push_bytes(peak_up.as_str().as_bytes());
    text.push(
        peak.as_str(),
        RectPx {
            left: pad,
            top: top + s(44),
            right: width - pad,
            bottom: top + s(56),
        },
        s(8),
        false,
        false,
        TextAlign::Left,
        pal.accent_secondary,
    );

    // v2.3 Pro sections sit after the session stats and before the per-adapter
    // breakdown; drawn first so they win the TextCmdList budget over the
    // ranked adapter speed rows if the cap is ever reached.
    if pro_extra > 0 {
        let band = RectPx {
            left: pad,
            top: top + s(58),
            right: width - pad,
            bottom: top + s(58) + pro_extra,
        };
        draw_flyout_pro_band(canvas, band, dpi, pal, view, text);
    }

    let mut ranked = [usize::MAX; 2];
    for slot in 0..ranked.len() {
        let mut best = usize::MAX;
        let mut best_score = -1.0f64;
        for (idx, rate) in view.rates.iter().enumerate() {
            if ranked[..slot].contains(&idx) {
                continue;
            }
            let score = rate.down_bps + rate.up_bps;
            if score > best_score {
                best = idx;
                best_score = score;
            }
        }
        if best == usize::MAX {
            break;
        }
        ranked[slot] = best;
    }

    for (line, idx) in ranked.iter().enumerate() {
        if *idx == usize::MAX {
            break;
        }
        let rate = view.rates[*idx];
        let name = view
            .adapters
            .iter()
            .find(|a| a.luid == rate.luid)
            .map_or("Adapter", |a| a.name.as_str());
        let mut speeds = StackStr::<40>::empty();
        speeds.push_bytes("↓ ".as_bytes());
        let dn = format_speed(rate.down_bps, UnitMode::Bytes);
        speeds.push_bytes(dn.as_str().as_bytes());
        speeds.push_bytes("  ↑ ".as_bytes());
        let up = format_speed(rate.up_bps, UnitMode::Bytes);
        speeds.push_bytes(up.as_str().as_bytes());
        // Keep the free-tier row position pixel-identical when no Pro band is shown.
        let row_gap = if pro_extra > 0 { s(2) } else { 0 };
        let y = top + s(58) + pro_extra + row_gap + line as i32 * s(11);
        text.push(
            name,
            RectPx {
                left: pad,
                top: y,
                right: width - pad - s(120),
                bottom: y + s(10),
            },
            s(8),
            true,
            false,
            TextAlign::Left,
            pal.text_primary,
        );
        text.push(
            speeds.as_str(),
            RectPx {
                left: width - pad - s(118),
                top: y,
                right: width - pad,
                bottom: y + s(10),
            },
            s(8),
            false,
            false,
            TextAlign::Right,
            pal.accent_primary,
        );
    }
}

/// v2.3 Pro band inside the shared flyout footer: DATA USAGE totals +
/// per-adapter today bytes, and/or LATENCY probe readout + RTT sparkline.
/// Drawn as one card so it matches the existing footer/net-footer styling.
fn draw_flyout_pro_band(
    canvas: &mut Canvas<'_>,
    band: RectPx,
    dpi: u32,
    pal: &ThemePalette,
    view: &FlyoutView<'_>,
    text: &mut TextCmdList,
) {
    let s = |dip: i32| scale_px(dip, dpi);
    if band.width() < s(120) || band.height() < s(30) {
        return;
    }
    canvas.fill_rounded_rect(band, s(8) as f32, pal.card_bg);
    canvas.stroke_rounded_rect(band, s(8) as f32, 1.0, pal.border);

    let inner = s(8);
    let content = RectPx {
        left: band.left + inner,
        top: band.top + inner,
        right: band.right - inner,
        bottom: band.bottom - inner,
    };

    match (view.usage, view.latency) {
        (Some(usage), Some(latency)) => {
            // Side-by-side: usage gets the wider share (adapter names + totals),
            // latency gets a compact readout + sparkline column.
            let gap = s(10);
            let lat_w = (band.width() * 33 / 100).max(s(92)).min(s(118));
            let split = content.right - lat_w - gap;
            draw_usage_section(
                RectPx {
                    left: content.left,
                    top: content.top,
                    right: split,
                    bottom: content.bottom,
                },
                dpi,
                pal,
                usage,
                view.adapters,
                text,
            );
            draw_latency_section(
                canvas,
                RectPx {
                    left: split + gap,
                    top: content.top,
                    right: content.right,
                    bottom: content.bottom,
                },
                dpi,
                pal,
                latency,
                text,
            );
        }
        (Some(usage), None) => {
            draw_usage_section(content, dpi, pal, usage, view.adapters, text);
        }
        (None, Some(latency)) => {
            draw_latency_section(canvas, content, dpi, pal, latency, text);
        }
        (None, None) => {}
    }
}

/// "DATA USAGE" header, `Today X · 7d Y · 30d Z` totals row, then up to 4
/// per-adapter rows (name + today's bytes) matched by `UsageRow.if_index`.
#[allow(clippy::too_many_arguments)]
fn draw_usage_section(
    rect: RectPx,
    dpi: u32,
    pal: &ThemePalette,
    usage: &UsageView,
    adapters: &[crate::rate::AdapterInfo],
    text: &mut TextCmdList,
) {
    let s = |dip: i32| scale_px(dip, dpi);
    text.push(
        "DATA USAGE",
        RectPx {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.top + s(11),
        },
        s(8),
        true,
        false,
        TextAlign::Left,
        pal.text_muted,
    );

    let mut totals = StackStr::<48>::empty();
    totals.push_bytes("Today ".as_bytes());
    let today = format_total_bytes(usage.total_today);
    totals.push_bytes(today.as_str().as_bytes());
    totals.push_bytes("  ·  7d ".as_bytes());
    let week = format_total_bytes(usage.total_week);
    totals.push_bytes(week.as_str().as_bytes());
    totals.push_bytes("  ·  30d ".as_bytes());
    let month = format_total_bytes(usage.total_month);
    totals.push_bytes(month.as_str().as_bytes());
    text.push(
        totals.as_str(),
        RectPx {
            left: rect.left,
            top: rect.top + s(12),
            right: rect.right,
            bottom: rect.top + s(24),
        },
        s(8),
        false,
        false,
        TextAlign::Left,
        pal.text_primary,
    );

    // Per-adapter rows: collapse first when space or the text-command budget
    // runs out; the totals line above is always emitted. Metrics are tuned so
    // up to 4 rows fit inside the 76 dip band (offsets 24/33/42/51 + 8 px).
    let rows_top = rect.top + s(24);
    let pitch = s(9);
    let row_h = s(8);
    let mut shown = 0usize;
    let row_count = usage.row_count.min(usage.rows.len());
    for row in usage.rows.iter().take(row_count) {
        if shown >= 4 {
            break;
        }
        let y = rows_top + shown as i32 * pitch;
        if y + row_h > rect.bottom - s(1) {
            break;
        }
        if text.as_slice().len() + 2 > MAX_TEXT_CMDS {
            break;
        }
        let Some(adapter) = adapters.iter().find(|a| a.index == row.if_index) else {
            continue;
        };
        let mut bytes = StackStr::<16>::empty();
        let tb = format_total_bytes(row.today);
        bytes.push_bytes(tb.as_str().as_bytes());
        let mid = i32::midpoint(rect.left, rect.right);
        text.push(
            adapter.name.as_str(),
            RectPx {
                left: rect.left,
                top: y,
                right: mid,
                bottom: y + row_h,
            },
            s(8),
            true,
            false,
            TextAlign::Left,
            pal.text_primary,
        );
        text.push(
            bytes.as_str(),
            RectPx {
                left: mid,
                top: y,
                right: rect.right,
                bottom: y + row_h,
            },
            s(8),
            false,
            true,
            TextAlign::Right,
            pal.accent_primary,
        );
        shown += 1;
    }
}

/// "LATENCY" header, `Ping N ms` readout (or `Ping —` placeholder), and a
/// normalized sparkline of the probe RTT history (oldest -> newest).
fn draw_latency_section(
    canvas: &mut Canvas<'_>,
    rect: RectPx,
    dpi: u32,
    pal: &ThemePalette,
    latency: &LatencyView,
    text: &mut TextCmdList,
) {
    let s = |dip: i32| scale_px(dip, dpi);
    text.push(
        "LATENCY",
        RectPx {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.top + s(11),
        },
        s(8),
        true,
        false,
        TextAlign::Left,
        pal.text_muted,
    );

    let mut val = StackStr::<16>::empty();
    if latency.len > 0 && latency.rtt_ms > 0.0 {
        val.push_bytes("Ping ".as_bytes());
        push_u32_str(&mut val, latency.rtt_ms.round().clamp(0.0, 9999.0) as u32);
        val.push_bytes(" ms".as_bytes());
    } else {
        val.push_bytes("Ping —".as_bytes());
    }
    text.push(
        val.as_str(),
        RectPx {
            left: rect.left,
            top: rect.top + s(12),
            right: rect.right,
            bottom: rect.top + s(27),
        },
        s(11),
        true,
        false,
        TextAlign::Left,
        pal.text_primary,
    );

    let n = latency.len.min(LATENCY_HISTORY_LEN);
    if n > 1 {
        let mut norm = [0.0f32; LATENCY_HISTORY_LEN];
        let mut max = 0.0f32;
        for &v in &latency.history[..n] {
            max = max.max(v);
        }
        let scale = if max > 0.0 { max } else { 1.0 };
        for (i, &v) in latency.history[..n].iter().enumerate() {
            norm[i] = (v / scale).clamp(0.0, 1.0);
        }
        let spark = RectPx {
            left: rect.left,
            top: rect.top + s(30),
            right: rect.right,
            bottom: rect.bottom - s(2),
        };
        canvas.draw_sparkline(spark, &norm[..n], pal.accent_secondary, 120);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_flyout_pulse(
    canvas: &mut Canvas<'_>,
    body: RectPx,
    dpi: u32,
    pal: &ThemePalette,
    units: UnitMode,
    snap: &ResourceSnapshot,
    cpu_s: &[f32],
    ram_s: &[f32],
    dn_s: &[f32],
    dsk_s: &[f32],
    text: &mut TextCmdList,
) {
    let s = |dip: i32| scale_px(dip, dpi);
    let hero_h = s(134);
    let hero = RectPx {
        left: body.left,
        top: body.top,
        right: body.right,
        bottom: body.top + hero_h,
    };
    canvas.fill_rounded_rect(hero, s(10) as f32, pal.card_bg);
    canvas.stroke_rounded_rect(hero, s(10) as f32, 1.0, pal.border);

    text.push(
        "CPU",
        RectPx {
            left: hero.left + s(12),
            top: hero.top + s(6),
            right: hero.left + s(80),
            bottom: hero.top + s(20),
        },
        s(9),
        true,
        false,
        TextAlign::Left,
        pal.text_muted,
    );
    let cpu_pct_s = format_pct(snap.cpu_pct);
    text.push(
        cpu_pct_s.as_str(),
        RectPx {
            left: hero.left + s(12),
            top: hero.top + s(18),
            right: hero.left + s(120),
            bottom: hero.top + s(50),
        },
        s(26),
        true,
        false,
        TextAlign::Left,
        pal.text_primary,
    );

    let chart_r = RectPx {
        left: hero.left + s(10),
        top: hero.top + s(56),
        right: hero.right - s(10),
        bottom: hero.bottom - s(10),
    };
    canvas.draw_dashed_hline(chart_r.left, chart_r.right, chart_r.top + 1, pal.border);
    canvas.draw_dashed_hline(
        chart_r.left,
        chart_r.right,
        i32::midpoint(chart_r.top, chart_r.bottom),
        pal.border,
    );
    canvas.draw_sparkline(chart_r, cpu_s, pal.load_color(snap.cpu_pct), 110);

    let row_gap = s(8);
    let rows_top = hero.bottom + s(10);
    let row_h = ((body.bottom - rows_top - row_gap * 2) / 3).max(s(50));

    let ram_sub = format_gb_pair(snap.memory.used_bytes, snap.memory.total_bytes);
    let ram_val = format_pct(snap.memory.used_pct);
    draw_spark_row(
        canvas,
        RectPx {
            left: body.left,
            top: rows_top,
            right: body.right,
            bottom: rows_top + row_h,
        },
        dpi,
        pal,
        "MEMORY",
        ram_sub.as_str(),
        ram_val.as_str(),
        ram_s,
        pal.load_color(snap.memory.used_pct),
        text,
    );

    let dn = format_arrow_speed("↓", snap.net_down_bps, units);
    let up = format_arrow_speed("↑", snap.net_up_bps, units);
    draw_spark_row(
        canvas,
        RectPx {
            left: body.left,
            top: rows_top + row_h + row_gap,
            right: body.right,
            bottom: rows_top + row_h * 2 + row_gap,
        },
        dpi,
        pal,
        "NETWORK",
        dn.as_str(),
        up.as_str(),
        dn_s,
        pal.accent_secondary, // Fixed blue so Net never reads as alert
        text,
    );

    let dsk_val = format_pct(snap.disk.activity_pct);
    let dsk_sub = format_gb_pair(snap.disk.volume_used_bytes, snap.disk.volume_total_bytes);
    draw_spark_row(
        canvas,
        RectPx {
            left: body.left,
            top: rows_top + (row_h + row_gap) * 2,
            right: body.right,
            bottom: body.bottom,
        },
        dpi,
        pal,
        "DISK",
        dsk_val.as_str(),
        dsk_sub.as_str(),
        dsk_s,
        pal.load_color(snap.disk.activity_pct),
        text,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_spark_row(
    canvas: &mut Canvas<'_>,
    rect: RectPx,
    dpi: u32,
    pal: &ThemePalette,
    label: &str,
    primary: &str,
    secondary: &str,
    series: &[f32],
    accent: Rgba,
    text: &mut TextCmdList,
) {
    let s = |dip: i32| scale_px(dip, dpi);
    canvas.fill_rounded_rect(rect, s(8) as f32, pal.card_bg);
    canvas.stroke_rounded_rect(rect, s(8) as f32, 1.0, pal.border);

    let mid_x = rect.left + (rect.width() * 56) / 100;
    text.push(
        label,
        RectPx {
            left: rect.left + s(10),
            top: rect.top + s(4),
            right: mid_x,
            bottom: rect.top + s(18),
        },
        s(9),
        true,
        false,
        TextAlign::Left,
        pal.text_muted,
    );
    text.push(
        primary,
        RectPx {
            left: rect.left + s(10),
            top: rect.top + s(18),
            right: mid_x,
            bottom: rect.top + s(36),
        },
        s(12),
        true,
        false,
        TextAlign::Left,
        pal.text_primary,
    );
    text.push(
        secondary,
        RectPx {
            left: rect.left + s(10),
            top: rect.top + s(35),
            right: mid_x,
            bottom: rect.bottom - s(3),
        },
        s(10),
        false,
        false,
        TextAlign::Left,
        pal.text_muted,
    );

    let spark = RectPx {
        left: mid_x + s(6),
        top: rect.top + s(12),
        right: rect.right - s(10),
        bottom: rect.bottom - s(10),
    };
    canvas.draw_sparkline(spark, series, accent, 85);
}

fn draw_flyout_rings(
    canvas: &mut Canvas<'_>,
    body: RectPx,
    dpi: u32,
    pal: &ThemePalette,
    units: UnitMode,
    snap: &ResourceSnapshot,
    text: &mut TextCmdList,
) {
    let s = |dip: i32| scale_px(dip, dpi);
    let gap = s(10);
    let cw = (body.width() - gap) / 2;
    let ch = (body.height() - gap - s(42)) / 2;

    let net_pct = ((snap.net_down_bps / 12_500_000.0) * 100.0).clamp(0.0, 100.0) as f32;
    let items = [
        ("CPU", snap.cpu_pct, pal.load_color(snap.cpu_pct)),
        (
            "MEMORY",
            snap.memory.used_pct,
            pal.load_color(snap.memory.used_pct),
        ),
        (
            "DISK",
            snap.disk.activity_pct,
            pal.load_color(snap.disk.activity_pct),
        ),
        ("NETWORK", net_pct, pal.accent_secondary),
    ];

    for (idx, (label, pct, col)) in items.iter().enumerate() {
        let col_i = (idx % 2) as i32;
        let row_i = (idx / 2) as i32;
        let card = RectPx {
            left: body.left + col_i * (cw + gap),
            top: body.top + row_i * (ch + gap),
            right: body.left + col_i * (cw + gap) + cw,
            bottom: body.top + row_i * (ch + gap) + ch,
        };
        canvas.fill_rounded_rect(card, s(12) as f32, pal.card_bg);
        canvas.stroke_rounded_rect(card, s(12) as f32, 1.0, pal.border);

        let cx = (card.left + card.right) as f32 * 0.5;
        let cy = card.top as f32 + ch as f32 * 0.44;
        let r = (cw.min(ch) as f32 * 0.31).max(18.0);
        let thick = (r * 0.24).clamp(5.0, 9.0);
        canvas.draw_arc(cx, cy, r, thick, 0.0, 360.0, pal.track_bg);
        canvas.draw_arc(cx, cy, r, thick, 0.0, (*pct / 100.0) * 360.0, *col);

        let p_str = format_pct(*pct);
        text.push(
            p_str.as_str(),
            RectPx {
                left: card.left,
                top: (cy - s(11) as f32) as i32,
                right: card.right,
                bottom: (cy + s(12) as f32) as i32,
            },
            s(16),
            true,
            false,
            TextAlign::Center,
            pal.text_primary,
        );
        text.push(
            label,
            RectPx {
                left: card.left,
                top: card.bottom - s(24),
                right: card.right,
                bottom: card.bottom - s(6),
            },
            s(10),
            true,
            false,
            TextAlign::Center,
            pal.text_muted,
        );
    }

    draw_net_footer(canvas, body, dpi, pal, units, snap, text, false);
}

fn draw_flyout_gauge(
    canvas: &mut Canvas<'_>,
    body: RectPx,
    dpi: u32,
    pal: &ThemePalette,
    units: UnitMode,
    snap: &ResourceSnapshot,
    text: &mut TextCmdList,
) {
    let s = |dip: i32| scale_px(dip, dpi);
    let top_h = s(128);
    let top_card = RectPx {
        left: body.left,
        top: body.top,
        right: body.right,
        bottom: body.top + top_h,
    };
    canvas.fill_rounded_rect(top_card, s(10) as f32, pal.card_bg);
    canvas.stroke_rounded_rect(top_card, s(10) as f32, 1.0, pal.border);

    let gw = top_card.width() / 3;
    let gauges = [
        ("CPU", snap.cpu_pct, pal.load_color(snap.cpu_pct)),
        (
            "RAM",
            snap.memory.used_pct,
            pal.load_color(snap.memory.used_pct),
        ),
        (
            "DISK",
            snap.disk.activity_pct,
            pal.load_color(snap.disk.activity_pct),
        ),
    ];

    for (i, (label, pct, col)) in gauges.iter().enumerate() {
        let gx0 = top_card.left + i as i32 * gw;
        let cx = gx0 as f32 + gw as f32 * 0.5;
        let cy = top_card.top as f32 + s(68) as f32;
        let r = (gw as f32 * 0.36).clamp(18.0, 36.0);
        canvas.draw_arc(cx, cy, r, 7.0, 270.0, 180.0, pal.track_bg);
        let sweep = (*pct / 100.0) * 180.0;
        canvas.draw_arc(cx, cy, r, 7.0, 270.0, sweep, *col);

        let rad = (180.0 + sweep).to_radians();
        canvas.draw_line(
            cx,
            cy,
            cx + (r - 4.0) * rad.cos(),
            cy + (r - 4.0) * rad.sin(),
            2.4,
            Rgba::rgb(255, 255, 255),
        );
        canvas.fill_circle(cx, cy, 4.0, Rgba::rgb(255, 255, 255));

        let p_str = format_pct(*pct);
        text.push(
            p_str.as_str(),
            RectPx {
                left: gx0,
                top: top_card.top + s(78),
                right: gx0 + gw,
                bottom: top_card.top + s(98),
            },
            s(14),
            true,
            false,
            TextAlign::Center,
            pal.text_primary,
        );
        text.push(
            label,
            RectPx {
                left: gx0,
                top: top_card.top + s(98),
                right: gx0 + gw,
                bottom: top_card.bottom - s(6),
            },
            s(10),
            true,
            false,
            TextAlign::Center,
            pal.text_muted,
        );
    }

    let bars_card = RectPx {
        left: body.left,
        top: top_card.bottom + s(10),
        right: body.right,
        bottom: body.bottom,
    };
    canvas.fill_rounded_rect(bars_card, s(10) as f32, pal.card_bg);
    canvas.stroke_rounded_rect(bars_card, s(10) as f32, 1.0, pal.border);

    let ram_lbl = format_gb_pair(snap.memory.used_bytes, snap.memory.total_bytes);
    let vol_lbl = format_gb_pair(snap.disk.volume_used_bytes, snap.disk.volume_total_bytes);
    let dsk_lbl = format_pct(snap.disk.activity_pct);
    let dn_lbl = format_arrow_speed("↓", snap.net_down_bps, units);
    let rows = [
        (
            "MEMORY",
            ram_lbl.as_str(),
            snap.memory.used_pct / 100.0,
            pal.load_color(snap.memory.used_pct),
        ),
        (
            "VOLUME C:",
            vol_lbl.as_str(),
            snap.disk.volume_used_pct / 100.0,
            pal.accent_primary,
        ),
        (
            "DISK BUSY",
            dsk_lbl.as_str(),
            snap.disk.activity_pct / 100.0,
            pal.load_color(snap.disk.activity_pct),
        ),
        (
            "NETWORK",
            dn_lbl.as_str(),
            (snap.net_down_bps / 12_500_000.0).clamp(0.0, 1.0) as f32,
            pal.accent_secondary,
        ),
    ];
    let rh = (bars_card.height() - s(16)) / 4;
    for (i, (name, val, frac, col)) in rows.iter().enumerate() {
        let ry = bars_card.top + s(8) + i as i32 * rh;
        text.push(
            name,
            RectPx {
                left: bars_card.left + s(12),
                top: ry,
                right: bars_card.left + s(120),
                bottom: ry + s(16),
            },
            s(10),
            true,
            false,
            TextAlign::Left,
            pal.text_muted,
        );
        text.push(
            val,
            RectPx {
                left: bars_card.left + s(120),
                top: ry,
                right: bars_card.right - s(12),
                bottom: ry + s(16),
            },
            s(10),
            true,
            false,
            TextAlign::Right,
            pal.text_primary,
        );
        let track = RectPx {
            left: bars_card.left + s(12),
            top: ry + s(20),
            right: bars_card.right - s(12),
            bottom: ry + s(27),
        };
        canvas.fill_rounded_rect(track, 3.5, pal.track_bg);
        let fw = ((track.width() as f32 * frac.clamp(0.03, 1.0)).round() as i32).max(5);
        canvas.fill_rounded_rect(
            RectPx {
                left: track.left,
                top: track.top,
                right: (track.left + fw).min(track.right),
                bottom: track.bottom,
            },
            3.5,
            *col,
        );
    }
}

fn draw_flyout_terminal(
    canvas: &mut Canvas<'_>,
    body: RectPx,
    dpi: u32,
    pal: &ThemePalette,
    units: UnitMode,
    snap: &ResourceSnapshot,
    text: &mut TextCmdList,
) {
    let s = |dip: i32| scale_px(dip, dpi);
    canvas.fill_rounded_rect(body, s(3) as f32, pal.card_bg);
    canvas.stroke_rounded_rect(body, s(3) as f32, 1.0, pal.border);

    let rows = [
        ("cpu ", snap.cpu_pct / 100.0, format_pct(snap.cpu_pct)),
        (
            "user",
            snap.cpu_user_pct / 100.0,
            format_pct(snap.cpu_user_pct),
        ),
        (
            "sys ",
            snap.cpu_system_pct / 100.0,
            format_pct(snap.cpu_system_pct),
        ),
        (
            "mem ",
            snap.memory.used_pct / 100.0,
            format_pct(snap.memory.used_pct),
        ),
        (
            "disk",
            snap.disk.activity_pct / 100.0,
            format_pct(snap.disk.activity_pct),
        ),
    ];

    let row_h = s(34);
    for (i, (lbl, frac, pct_s)) in rows.iter().enumerate() {
        let y = body.top + s(10) + i as i32 * row_h;
        text.push(
            lbl,
            RectPx {
                left: body.left + s(12),
                top: y,
                right: body.left + s(56),
                bottom: y + s(18),
            },
            s(11),
            false,
            true,
            TextAlign::Left,
            pal.text_muted,
        );
        let bar_r = RectPx {
            left: body.left + s(58),
            top: y + s(2),
            right: body.right - s(56),
            bottom: y + s(16),
        };
        canvas.fill_rounded_rect(bar_r, 1.0, pal.track_bg);
        let fill_w = ((bar_r.width() as f32 * frac.clamp(0.02, 1.0)).round() as i32).max(4);
        canvas.fill_rounded_rect(
            RectPx {
                left: bar_r.left,
                top: bar_r.top,
                right: (bar_r.left + fill_w).min(bar_r.right),
                bottom: bar_r.bottom,
            },
            1.0,
            pal.load_color(*frac * 100.0),
        );
        text.push(
            pct_s.as_str(),
            RectPx {
                left: body.right - s(52),
                top: y,
                right: body.right - s(10),
                bottom: y + s(18),
            },
            s(11),
            true,
            true,
            TextAlign::Right,
            pal.text_primary,
        );
    }

    let foot_y = body.top + s(190);
    let dn = format_arrow_speed("↓", snap.net_down_bps, units);
    let up = format_arrow_speed("↑", snap.net_up_bps, units);
    let ram_s = format_gb_pair(snap.memory.used_bytes, snap.memory.total_bytes);
    let dsk_s = format_gb_pair(snap.disk.volume_used_bytes, snap.disk.volume_total_bytes);
    let tot_in = format_total_bytes(snap.net_total_in_bytes);
    let tot_out = format_total_bytes(snap.net_total_out_bytes);

    let mut l1 = StackStr::<48>::empty();
    l1.push_bytes(b"net  ");
    l1.push_bytes(dn.as_str().as_bytes());
    l1.push_bytes(b"  ");
    l1.push_bytes(up.as_str().as_bytes());
    let mut l2 = StackStr::<48>::empty();
    l2.push_bytes(b"mem  ");
    l2.push_bytes(ram_s.as_str().as_bytes());
    let mut l3 = StackStr::<48>::empty();
    l3.push_bytes(b"vol  ");
    l3.push_bytes(dsk_s.as_str().as_bytes());
    let mut l4 = StackStr::<48>::empty();
    l4.push_bytes(b"tot  in ");
    l4.push_bytes(tot_in.as_str().as_bytes());
    l4.push_bytes(b" / out ");
    l4.push_bytes(tot_out.as_str().as_bytes());

    for (i, line) in [l1.as_str(), l2.as_str(), l3.as_str(), l4.as_str()]
        .iter()
        .enumerate()
    {
        let ly = foot_y + i as i32 * s(26);
        text.push(
            line,
            RectPx {
                left: body.left + s(12),
                top: ly,
                right: body.right - s(12),
                bottom: ly + s(20),
            },
            s(11),
            i == 0,
            true,
            TextAlign::Left,
            if i == 0 {
                pal.accent_primary
            } else {
                pal.text_primary
            },
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_flyout_liquid_glass(
    canvas: &mut Canvas<'_>,
    body: RectPx,
    dpi: u32,
    pal: &ThemePalette,
    units: UnitMode,
    snap: &ResourceSnapshot,
    dn_s: &[f32],
    up_s: &[f32],
    text: &mut TextCmdList,
) {
    let s = |dip: i32| scale_px(dip, dpi);
    let gap = s(10);
    let tank_h = s(148);
    let tank_w = (body.width() - gap * 2) / 3;

    let tanks = [
        ("CPU", snap.cpu_pct, pal.load_color(snap.cpu_pct), 0.5f32),
        (
            "MEMORY",
            snap.memory.used_pct,
            pal.load_color(snap.memory.used_pct),
            1.8f32,
        ),
        ("DISK", snap.disk.activity_pct, pal.accent_tertiary, 3.1f32),
    ];

    for (i, (label, pct, col, phase)) in tanks.iter().enumerate() {
        let x = body.left + i as i32 * (tank_w + gap);
        let r = RectPx {
            left: x,
            top: body.top,
            right: x + tank_w,
            bottom: body.top + tank_h,
        };
        canvas.draw_liquid_tank(r, *pct / 100.0, *col, col.with_alpha(190), *phase);
        let p_str = format_pct(*pct);
        text.push(
            p_str.as_str(),
            RectPx {
                left: r.left,
                top: r.top + s(50),
                right: r.right,
                bottom: r.top + s(78),
            },
            s(19),
            true,
            false,
            TextAlign::Center,
            pal.text_primary,
        );
        text.push(
            label,
            RectPx {
                left: r.left,
                top: r.bottom + s(4),
                right: r.right,
                bottom: r.bottom + s(20),
            },
            s(10),
            true,
            false,
            TextAlign::Center,
            pal.text_muted,
        );
    }

    let wave_card = RectPx {
        left: body.left,
        top: body.top + tank_h + s(26),
        right: body.right,
        bottom: body.bottom - s(42),
    };
    canvas.fill_rounded_rect(wave_card, s(12) as f32, pal.card_bg);
    canvas.stroke_rounded_rect(wave_card, s(12) as f32, 1.0, pal.border);
    let spark_r = RectPx {
        left: wave_card.left + s(10),
        top: wave_card.top + s(10),
        right: wave_card.right - s(10),
        bottom: wave_card.bottom - s(8),
    };
    canvas.draw_sparkline(spark_r, dn_s, pal.accent_primary, 110);
    canvas.draw_sparkline(spark_r, up_s, pal.accent_secondary, 70);

    draw_net_footer(canvas, body, dpi, pal, units, snap, text, false);
}

#[allow(clippy::too_many_arguments)]
fn draw_flyout_heatmap(
    canvas: &mut Canvas<'_>,
    body: RectPx,
    dpi: u32,
    pal: &ThemePalette,
    snap: &ResourceSnapshot,
    cpu_s: &[f32],
    ram_s: &[f32],
    dn_s: &[f32],
    dsk_s: &[f32],
    text: &mut TextCmdList,
) {
    let s = |dip: i32| scale_px(dip, dpi);
    text.push(
        "LOAD MATRIX (RECENT WINDOWS)",
        RectPx {
            left: body.left,
            top: body.top,
            right: body.right,
            bottom: body.top + s(16),
        },
        s(9),
        true,
        false,
        TextAlign::Left,
        pal.text_muted,
    );

    let cols = 8;
    let rows = 2;
    let gap = s(5);
    let grid_top = body.top + s(18);
    let cw = (body.width() - gap * (cols - 1)) / cols;
    let ch = s(32);
    for r in 0..rows {
        for c in 0..cols {
            let idx = (r * cols + c) as usize;
            let frac = idx as f32 / (cols * rows - 1).max(1) as f32;
            let val = sample_series(cpu_s, frac);
            let tile = RectPx {
                left: body.left + c * (cw + gap),
                top: grid_top + r * (ch + gap),
                right: body.left + c * (cw + gap) + cw,
                bottom: grid_top + r * (ch + gap) + ch,
            };
            canvas.fill_rounded_rect(tile, 5.0, ThemePalette::heatmap_ramp(val));
            let num = format_int(val * 100.0);
            text.push(
                num.as_str(),
                tile,
                s(10),
                true,
                false,
                TextAlign::Center,
                if val > 0.45 && val < 0.78 {
                    Rgba::rgb(0x14, 0x16, 0x1A)
                } else {
                    Rgba::rgb(0xF8, 0xFA, 0xFC)
                },
            );
        }
    }

    let strips_top = grid_top + rows * (ch + gap) + s(12);
    text.push(
        "LAST 48 SECONDS",
        RectPx {
            left: body.left,
            top: strips_top,
            right: body.right,
            bottom: strips_top + s(16),
        },
        s(9),
        true,
        false,
        TextAlign::Left,
        pal.text_muted,
    );

    let streams = [
        ("CPU", cpu_s, snap.cpu_pct),
        ("MEM", ram_s, snap.memory.used_pct),
        ("NET", dn_s, dn_s.last().copied().unwrap_or(0.0) * 100.0),
        ("DISK", dsk_s, snap.disk.activity_pct),
    ];
    let row_h = s(30);
    let cells = 28;
    for (i, (label, ser, _cur)) in streams.iter().enumerate() {
        let ry = strips_top + s(20) + i as i32 * row_h;
        text.push(
            label,
            RectPx {
                left: body.left,
                top: ry,
                right: body.left + s(40),
                bottom: ry + s(20),
            },
            s(10),
            true,
            false,
            TextAlign::Left,
            pal.text_muted,
        );
        let strip_l = body.left + s(44);
        let strip_r = body.right;
        let cell_w = ((strip_r - strip_l - (cells - 1)) / cells).max(2);
        for c in 0..cells {
            let f = c as f32 / (cells - 1).max(1) as f32;
            let v = sample_series(ser, f);
            let x = strip_l + c * (cell_w + 1);
            let cr = RectPx {
                left: x,
                top: ry + s(2),
                right: (x + cell_w).min(strip_r),
                bottom: ry + s(18),
            };
            canvas.fill_rounded_rect(cr, 1.0, ThemePalette::heatmap_ramp(v));
        }
    }

    // Smooth cold-blue-to-hot-red legend bar at bottom ("idle ... saturated")
    let leg_y = body.bottom - s(24);
    let leg_h = s(7);
    let leg_w = body.width().max(1);
    for px in 0..leg_w {
        let frac = px as f32 / (leg_w - 1).max(1) as f32;
        let col = ThemePalette::heatmap_ramp(frac);
        for y in leg_y..(leg_y + leg_h) {
            canvas.blend_pixel(body.left + px, y, col, 1.0);
        }
    }
    text.push(
        "idle",
        RectPx {
            left: body.left,
            top: leg_y + leg_h + 2,
            right: body.left + s(60),
            bottom: body.bottom,
        },
        s(9),
        false,
        false,
        TextAlign::Left,
        pal.text_muted,
    );
    text.push(
        "saturated",
        RectPx {
            left: body.right - s(80),
            top: leg_y + leg_h + 2,
            right: body.right,
            bottom: body.bottom,
        },
        s(9),
        false,
        false,
        TextAlign::Right,
        pal.text_muted,
    );
}

/// Neon flyout: NETWORK hero card with dual sparkline bands (down cyan / up violet),
/// CPU+RAM readout strip, then MEMORY / DISK spark rows.
#[allow(clippy::too_many_arguments)]
fn draw_flyout_neon(
    canvas: &mut Canvas<'_>,
    body: RectPx,
    dpi: u32,
    pal: &ThemePalette,
    units: UnitMode,
    snap: &ResourceSnapshot,
    cpu_s: &[f32],
    ram_s: &[f32],
    dn_s: &[f32],
    up_s: &[f32],
    dsk_s: &[f32],
    text: &mut TextCmdList,
) {
    let s = |dip: i32| scale_px(dip, dpi);
    let hero_h = s(128);
    let hero = RectPx {
        left: body.left,
        top: body.top,
        right: body.right,
        bottom: body.top + hero_h,
    };
    canvas.fill_rounded_rect(hero, s(12) as f32, pal.card_bg);
    canvas.stroke_rounded_rect(hero, s(12) as f32, 1.0, pal.border);

    text.push(
        "NETWORK THROUGHPUT",
        RectPx {
            left: hero.left + s(12),
            top: hero.top + s(8),
            right: hero.right - s(10),
            bottom: hero.top + s(22),
        },
        s(9),
        true,
        false,
        TextAlign::Left,
        pal.text_muted,
    );
    let dn = format_arrow_speed("↓", snap.net_down_bps, units);
    let up = format_arrow_speed("↑", snap.net_up_bps, units);
    text.push(
        dn.as_str(),
        RectPx {
            left: hero.left + s(12),
            top: hero.top + s(22),
            right: hero.left + (hero.width() / 2) - s(6),
            bottom: hero.top + s(46),
        },
        s(17),
        true,
        false,
        TextAlign::Left,
        pal.accent_primary,
    );
    text.push(
        up.as_str(),
        RectPx {
            left: hero.left + (hero.width() / 2) + s(6),
            top: hero.top + s(22),
            right: hero.right - s(12),
            bottom: hero.top + s(46),
        },
        s(17),
        true,
        false,
        TextAlign::Right,
        pal.accent_secondary,
    );

    // Dual sparkline bands: download (cyan) top, upload (violet) bottom.
    let chart = RectPx {
        left: hero.left + s(10),
        top: hero.top + s(52),
        right: hero.right - s(10),
        bottom: hero.bottom - s(10),
    };
    let mid_y = i32::midpoint(chart.top, chart.bottom);
    canvas.draw_sparkline(
        RectPx {
            left: chart.left,
            top: chart.top,
            right: chart.right,
            bottom: mid_y,
        },
        dn_s,
        pal.accent_primary,
        95,
    );
    canvas.draw_sparkline(
        RectPx {
            left: chart.left,
            top: mid_y,
            right: chart.right,
            bottom: chart.bottom,
        },
        up_s,
        pal.accent_secondary,
        95,
    );

    // Compact CPU / RAM readout strip under the hero.
    let strip_top = hero.bottom + s(8);
    let strip = RectPx {
        left: body.left,
        top: strip_top,
        right: body.right,
        bottom: strip_top + s(30),
    };
    canvas.fill_rounded_rect(strip, s(8) as f32, pal.card_bg);
    canvas.stroke_rounded_rect(strip, s(8) as f32, 1.0, pal.border);
    let cpu_lbl = format_pct(snap.cpu_pct);
    let ram_lbl = format_pct(snap.memory.used_pct);
    let dsk_lbl = format_pct(snap.disk.activity_pct);
    let mut res_line = StackStr::<48>::empty();
    res_line.push_bytes(b"CPU ");
    res_line.push_bytes(cpu_lbl.as_str().as_bytes());
    res_line.push_bytes(b"   RAM ");
    res_line.push_bytes(ram_lbl.as_str().as_bytes());
    res_line.push_bytes(b"   DISK ");
    res_line.push_bytes(dsk_lbl.as_str().as_bytes());
    text.push(
        res_line.as_str(),
        RectPx {
            left: strip.left + s(10),
            top: strip.top,
            right: strip.right - s(10),
            bottom: strip.bottom,
        },
        s(11),
        true,
        false,
        TextAlign::Left,
        pal.text_primary,
    );

    // Trend rows for CPU / MEMORY / DISK.
    let rows_top = strip.bottom + s(8);
    let row_gap = s(8);
    let row_h = ((body.bottom - rows_top - row_gap * 2) / 3).max(s(46));
    let ram_sub = format_gb_pair(snap.memory.used_bytes, snap.memory.total_bytes);
    let ram_val = format_pct(snap.memory.used_pct);
    draw_spark_row(
        canvas,
        RectPx {
            left: body.left,
            top: rows_top,
            right: body.right,
            bottom: rows_top + row_h,
        },
        dpi,
        pal,
        "CPU",
        cpu_lbl.as_str(),
        "processor",
        cpu_s,
        pal.load_color(snap.cpu_pct),
        text,
    );
    draw_spark_row(
        canvas,
        RectPx {
            left: body.left,
            top: rows_top + row_h + row_gap,
            right: body.right,
            bottom: rows_top + row_h * 2 + row_gap,
        },
        dpi,
        pal,
        "MEMORY",
        ram_val.as_str(),
        ram_sub.as_str(),
        ram_s,
        pal.load_color(snap.memory.used_pct),
        text,
    );
    let dsk_sub = format_gb_pair(snap.disk.volume_used_bytes, snap.disk.volume_total_bytes);
    draw_spark_row(
        canvas,
        RectPx {
            left: body.left,
            top: rows_top + (row_h + row_gap) * 2,
            right: body.right,
            bottom: body.bottom,
        },
        dpi,
        pal,
        "DISK",
        dsk_lbl.as_str(),
        dsk_sub.as_str(),
        dsk_s,
        pal.load_color(snap.disk.activity_pct),
        text,
    );
}

/// Wave flyout: large dual sine-ribbon flow canvas (download over upload) with
/// live speed readouts, then CPU / MEMORY / DISK spark rows.
#[allow(clippy::too_many_arguments)]
fn draw_flyout_wave(
    canvas: &mut Canvas<'_>,
    body: RectPx,
    dpi: u32,
    pal: &ThemePalette,
    units: UnitMode,
    snap: &ResourceSnapshot,
    dn_s: &[f32],
    up_s: &[f32],
    cpu_s: &[f32],
    ram_s: &[f32],
    dsk_s: &[f32],
    text: &mut TextCmdList,
) {
    let s = |dip: i32| scale_px(dip, dpi);
    let hero_h = s(150);
    let hero = RectPx {
        left: body.left,
        top: body.top,
        right: body.right,
        bottom: body.top + hero_h,
    };
    canvas.fill_rounded_rect(hero, s(12) as f32, pal.card_bg);
    canvas.stroke_rounded_rect(hero, s(12) as f32, 1.0, pal.border);

    let dn = format_arrow_speed("↓", snap.net_down_bps, units);
    let up = format_arrow_speed("↑", snap.net_up_bps, units);
    let dn_n = dn_s.last().copied().unwrap_or(0.0);
    let up_n = up_s.last().copied().unwrap_or(0.0);
    text.push(
        dn.as_str(),
        RectPx {
            left: hero.left + s(12),
            top: hero.top + s(8),
            right: hero.left + (hero.width() / 2) - s(6),
            bottom: hero.top + s(34),
        },
        s(16),
        true,
        false,
        TextAlign::Left,
        pal.accent_primary,
    );
    text.push(
        up.as_str(),
        RectPx {
            left: hero.left + (hero.width() / 2) + s(6),
            top: hero.top + s(8),
            right: hero.right - s(12),
            bottom: hero.top + s(34),
        },
        s(16),
        true,
        false,
        TextAlign::Right,
        pal.accent_secondary,
    );

    // Fluid dual sine ribbons driven by live throughput norms.
    let wave = RectPx {
        left: hero.left + s(10),
        top: hero.top + s(40),
        right: hero.right - s(10),
        bottom: hero.bottom - s(10),
    };
    let mid_y = i32::midpoint(wave.top, wave.bottom);
    canvas.draw_sine_ribbon(
        RectPx {
            left: wave.left,
            top: wave.top,
            right: wave.right,
            bottom: mid_y,
        },
        2.2,
        0.0,
        0.35 + 0.65 * dn_n,
        pal.accent_primary,
        90,
    );
    canvas.draw_sine_ribbon(
        RectPx {
            left: wave.left,
            top: mid_y,
            right: wave.right,
            bottom: wave.bottom,
        },
        2.2,
        PI,
        0.35 + 0.65 * up_n,
        pal.accent_secondary,
        90,
    );

    let rows_top = hero.bottom + s(10);
    let row_gap = s(8);
    let row_h = ((body.bottom - rows_top - row_gap * 2) / 3).max(s(46));
    let cpu_lbl = format_pct(snap.cpu_pct);
    let ram_lbl = format_pct(snap.memory.used_pct);
    let dsk_lbl = format_pct(snap.disk.activity_pct);
    let ram_sub = format_gb_pair(snap.memory.used_bytes, snap.memory.total_bytes);
    let dsk_sub = format_gb_pair(snap.disk.volume_used_bytes, snap.disk.volume_total_bytes);

    let rows = [
        (
            "CPU",
            cpu_lbl.as_str(),
            "processor",
            cpu_s,
            pal.load_color(snap.cpu_pct),
        ),
        (
            "MEMORY",
            ram_lbl.as_str(),
            ram_sub.as_str(),
            ram_s,
            pal.load_color(snap.memory.used_pct),
        ),
        (
            "DISK",
            dsk_lbl.as_str(),
            dsk_sub.as_str(),
            dsk_s,
            pal.load_color(snap.disk.activity_pct),
        ),
    ];
    for (i, (lbl, val, sub, ser, col)) in rows.iter().enumerate() {
        draw_spark_row(
            canvas,
            RectPx {
                left: body.left,
                top: rows_top + i as i32 * (row_h + row_gap),
                right: body.right,
                bottom: rows_top + i as i32 * (row_h + row_gap) + row_h,
            },
            dpi,
            pal,
            lbl,
            val,
            sub,
            ser,
            *col,
            text,
        );
    }
}

/// Tile flyout: two large direction tiles (UPLOAD / DOWNLOAD) with live speeds,
/// sparkline trends and fill levels, plus a CPU / MEMORY / DISK mini-tile row.
#[allow(clippy::too_many_arguments)]
fn draw_flyout_tile(
    canvas: &mut Canvas<'_>,
    body: RectPx,
    dpi: u32,
    pal: &ThemePalette,
    units: UnitMode,
    snap: &ResourceSnapshot,
    cpu_s: &[f32],
    ram_s: &[f32],
    dn_s: &[f32],
    up_s: &[f32],
    dsk_s: &[f32],
    text: &mut TextCmdList,
) {
    let s = |dip: i32| scale_px(dip, dpi);
    let gap = s(8);
    let tile_h = s(132);
    let tile_w = (body.width() - gap) / 2;
    let dn = format_arrow_speed("↓", snap.net_down_bps, units);
    let up = format_arrow_speed("↑", snap.net_up_bps, units);

    // UPLOAD tile (left) + DOWNLOAD tile (right).
    let dirs = [
        (
            "UPLOAD",
            up.as_str(),
            up_s,
            pal.accent_secondary,
            snap.net_up_bps,
        ),
        (
            "DOWNLOAD",
            dn.as_str(),
            dn_s,
            pal.accent_primary,
            snap.net_down_bps,
        ),
    ];
    for (i, (lbl, speed, ser, accent, bps)) in dirs.iter().enumerate() {
        let x = body.left + i as i32 * (tile_w + gap);
        let tile = RectPx {
            left: x,
            top: body.top,
            right: (x + tile_w).min(body.right),
            bottom: body.top + tile_h,
        };
        canvas.fill_rounded_rect(tile, s(12) as f32, pal.card_bg);
        canvas.stroke_rounded_rect(tile, s(12) as f32, 1.2, *accent);
        text.push(
            lbl,
            RectPx {
                left: tile.left + s(10),
                top: tile.top + s(8),
                right: tile.right - s(8),
                bottom: tile.top + s(22),
            },
            s(9),
            true,
            false,
            TextAlign::Left,
            pal.text_muted,
        );
        text.push(
            speed,
            RectPx {
                left: tile.left + s(10),
                top: tile.top + s(24),
                right: tile.right - s(8),
                bottom: tile.top + s(52),
            },
            s(16),
            true,
            false,
            TextAlign::Left,
            *accent,
        );
        // Fill level strip: normalized vs session-style floor of 100 MB/s down / 10 MB/s up.
        let floor = if *bps >= 10_000_000.0 {
            100_000_000.0
        } else {
            10_000_000.0
        };
        let frac = (*bps / floor).clamp(0.02, 1.0) as f32;
        let track = RectPx {
            left: tile.left + s(10),
            top: tile.top + s(60),
            right: tile.right - s(10),
            bottom: tile.top + s(67),
        };
        canvas.fill_rounded_rect(track, 3.5, pal.track_bg);
        let fw = ((track.width() as f32 * frac).round() as i32).max(4);
        canvas.fill_rounded_rect(
            RectPx {
                left: track.left,
                top: track.top,
                right: (track.left + fw).min(track.right),
                bottom: track.bottom,
            },
            3.5,
            *accent,
        );
        canvas.draw_sparkline(
            RectPx {
                left: tile.left + s(8),
                top: tile.top + s(76),
                right: tile.right - s(8),
                bottom: tile.bottom - s(10),
            },
            ser,
            *accent,
            90,
        );
    }

    // Mini resource tiles: CPU / MEMORY / DISK.
    let mini_top = body.top + tile_h + gap;
    let mini_gap = s(8);
    let mini_w = (body.width() - mini_gap * 2) / 3;
    let cpu_p = format_pct(snap.cpu_pct);
    let ram_p = format_pct(snap.memory.used_pct);
    let dsk_p = format_pct(snap.disk.activity_pct);
    let minis = [
        ("CPU", cpu_p.as_str(), cpu_s, pal.load_color(snap.cpu_pct)),
        ("MEMORY", ram_p.as_str(), ram_s, pal.accent_quaternary),
        (
            "DISK",
            dsk_p.as_str(),
            dsk_s,
            pal.load_color(snap.disk.activity_pct),
        ),
    ];
    for (i, (lbl, val, ser, col)) in minis.iter().enumerate() {
        let x = body.left + i as i32 * (mini_w + mini_gap);
        let tile = RectPx {
            left: x,
            top: mini_top,
            right: (x + mini_w).min(body.right),
            bottom: body.bottom,
        };
        canvas.fill_rounded_rect(tile, s(10) as f32, pal.card_bg);
        canvas.stroke_rounded_rect(tile, s(10) as f32, 1.0, pal.border);
        text.push(
            lbl,
            RectPx {
                left: tile.left + s(8),
                top: tile.top + s(6),
                right: tile.right - s(6),
                bottom: tile.top + s(20),
            },
            s(9),
            true,
            false,
            TextAlign::Left,
            pal.text_muted,
        );
        text.push(
            val,
            RectPx {
                left: tile.left + s(8),
                top: tile.top + s(20),
                right: tile.right - s(6),
                bottom: tile.top + s(46),
            },
            s(15),
            true,
            false,
            TextAlign::Left,
            pal.text_primary,
        );
        canvas.draw_sparkline(
            RectPx {
                left: tile.left + s(6),
                top: tile.top + s(52),
                right: tile.right - s(6),
                bottom: tile.bottom - s(8),
            },
            ser,
            *col,
            85,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_flyout_stacked_area(
    canvas: &mut Canvas<'_>,
    body: RectPx,
    dpi: u32,
    pal: &ThemePalette,
    units: UnitMode,
    snap: &ResourceSnapshot,
    cpu_us: &[f32],
    cpu_ss: &[f32],
    ram_s: &[f32],
    dn_s: &[f32],
    dsk_s: &[f32],
    text: &mut TextCmdList,
) {
    let s = |dip: i32| scale_px(dip, dpi);
    let main_card = RectPx {
        left: body.left,
        top: body.top,
        right: body.right,
        bottom: body.top + s(144),
    };
    canvas.fill_rounded_rect(main_card, s(10) as f32, pal.card_bg);
    canvas.stroke_rounded_rect(main_card, s(10) as f32, 1.0, pal.border);

    let chart = RectPx {
        left: main_card.left + s(8),
        top: main_card.top + s(10),
        right: main_card.right - s(8),
        bottom: main_card.bottom - s(10),
    };
    canvas.draw_dashed_hline(
        chart.left,
        chart.right,
        chart.top + chart.height() / 3,
        pal.border,
    );
    canvas.draw_dashed_hline(
        chart.left,
        chart.right,
        chart.top + (chart.height() * 2) / 3,
        pal.border,
    );
    canvas.draw_stacked_3layer(
        chart,
        cpu_us,
        cpu_ss,
        dsk_s,
        pal.accent_primary,
        pal.accent_secondary,
        pal.accent_tertiary,
    );

    // 3-column series legend (User, System, Disk I/O)
    let leg_y = main_card.bottom + s(8);
    let lw = body.width() / 3;
    let u_p = format_pct(snap.cpu_user_pct);
    let sy_p = format_pct(snap.cpu_system_pct);
    let io_p = format_pct(snap.disk.activity_pct);
    let leg = [
        ("User", u_p.as_str(), pal.accent_primary),
        ("System", sy_p.as_str(), pal.accent_secondary),
        ("Disk I/O", io_p.as_str(), pal.accent_tertiary),
    ];
    for (i, (lbl, val, col)) in leg.iter().enumerate() {
        let lx = body.left + i as i32 * lw;
        canvas.fill_circle(lx as f32 + 4.0, leg_y as f32 + s(7) as f32, 3.5, *col);
        text.push(
            lbl,
            RectPx {
                left: lx + s(12),
                top: leg_y,
                right: lx + lw,
                bottom: leg_y + s(14),
            },
            s(10),
            false,
            false,
            TextAlign::Left,
            pal.text_muted,
        );
        text.push(
            val,
            RectPx {
                left: lx + s(12),
                top: leg_y + s(15),
                right: lx + lw,
                bottom: leg_y + s(32),
            },
            s(13),
            true,
            false,
            TextAlign::Left,
            pal.text_primary,
        );
    }

    // BREAKDOWN 3 mini area cards
    let bd_top = leg_y + s(40);
    text.push(
        "BREAKDOWN",
        RectPx {
            left: body.left,
            top: bd_top,
            right: body.right,
            bottom: bd_top + s(14),
        },
        s(9),
        true,
        false,
        TextAlign::Left,
        pal.text_muted,
    );

    let gap = s(8);
    let mw = (body.width() - gap * 2) / 3;
    let mini_top = bd_top + s(18);
    let ram_p = format_pct(snap.memory.used_pct);
    let dn_lbl = format_speed(snap.net_down_bps, units);
    let dsk_p = format_pct(snap.disk.activity_pct);

    let minis = [
        ("MEMORY", ram_p.as_str(), ram_s, pal.accent_quaternary),
        ("NETWORK", dn_lbl.as_str(), dn_s, pal.accent_primary),
        ("DISK", dsk_p.as_str(), dsk_s, pal.accent_secondary),
    ];
    for (i, (lbl, val, ser, col)) in minis.iter().enumerate() {
        let x = body.left + i as i32 * (mw + gap);
        let card = RectPx {
            left: x,
            top: mini_top,
            right: (x + mw).min(body.right),
            bottom: body.bottom,
        };
        canvas.fill_rounded_rect(card, s(8) as f32, pal.card_bg);
        canvas.stroke_rounded_rect(card, s(8) as f32, 1.0, pal.border);
        canvas.draw_sparkline(
            RectPx {
                left: card.left + s(5),
                top: card.top + s(6),
                right: card.right - s(5),
                bottom: card.bottom - s(36),
            },
            ser,
            *col,
            135,
        );
        text.push(
            lbl,
            RectPx {
                left: card.left + s(6),
                top: card.bottom - s(32),
                right: card.right - s(6),
                bottom: card.bottom - s(18),
            },
            s(9),
            true,
            false,
            TextAlign::Left,
            pal.text_muted,
        );
        text.push(
            val,
            RectPx {
                left: card.left + s(6),
                top: card.bottom - s(18),
                right: card.right - s(6),
                bottom: card.bottom - s(4),
            },
            s(11),
            true,
            false,
            TextAlign::Left,
            pal.text_primary,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_flyout_led_meter(
    canvas: &mut Canvas<'_>,
    body: RectPx,
    dpi: u32,
    pal: &ThemePalette,
    units: UnitMode,
    snap: &ResourceSnapshot,
    cpu_s: &[f32],
    history: &ResourceHistory,
    text: &mut TextCmdList,
) {
    let s = |dip: i32| scale_px(dip, dpi);
    let eq_card = RectPx {
        left: body.left,
        top: body.top,
        right: body.right,
        bottom: body.top + s(168),
    };
    canvas.fill_rounded_rect(eq_card, s(10) as f32, pal.card_bg);
    canvas.stroke_rounded_rect(eq_card, s(10) as f32, 1.0, pal.border);

    let cols = 8;
    let gap = s(6);
    let inner_l = eq_card.left + s(14);
    let inner_r = eq_card.right - s(14);
    let col_w = ((inner_r - inner_l - gap * (cols - 1)) / cols).max(8);
    let peak = (history.cpu_pct.max_value() / 100.0).clamp(0.0, 1.0);

    for c in 0..cols {
        let frac = c as f32 / (cols - 1).max(1) as f32;
        let lv = sample_series(cpu_s, frac);
        let col_peak = (lv + 0.14).min(peak.max(lv));
        let r = RectPx {
            left: inner_l + c * (col_w + gap),
            top: eq_card.top + s(14),
            right: inner_l + c * (col_w + gap) + col_w,
            bottom: eq_card.bottom - s(24),
        };
        canvas.draw_led_bar_vertical(r, lv, col_peak, 11, pal);

        let mut lbl = StackStr::<8>::empty();
        lbl.push_byte(b't');
        lbl.push_byte(b'0' + c as u8);
        text.push(
            lbl.as_str(),
            RectPx {
                left: r.left,
                top: eq_card.bottom - s(20),
                right: r.right,
                bottom: eq_card.bottom - s(4),
            },
            s(9),
            false,
            false,
            TextAlign::Center,
            pal.text_muted,
        );
    }

    // 3 horizontal segmented LED bars: MEM, DISK, NET
    let strip_card = RectPx {
        left: body.left,
        top: eq_card.bottom + s(10),
        right: body.right,
        bottom: body.bottom,
    };
    canvas.fill_rounded_rect(strip_card, s(10) as f32, pal.card_bg);
    canvas.stroke_rounded_rect(strip_card, s(10) as f32, 1.0, pal.border);

    let ram_s = format_pct(snap.memory.used_pct);
    let dsk_s = format_pct(snap.disk.activity_pct);
    let net_s = format_speed(snap.net_down_bps, units);
    let rows = [
        ("MEM", snap.memory.used_pct / 100.0, ram_s.as_str()),
        ("DISK", snap.disk.activity_pct / 100.0, dsk_s.as_str()),
        (
            "NET",
            (snap.net_down_bps / 12_500_000.0).clamp(0.0, 1.0) as f32,
            net_s.as_str(),
        ),
    ];
    let rh = (strip_card.height() - s(18)) / 3;
    for (i, (lbl, lv, val)) in rows.iter().enumerate() {
        let ry = strip_card.top + s(9) + i as i32 * rh;
        text.push(
            lbl,
            RectPx {
                left: strip_card.left + s(12),
                top: ry,
                right: strip_card.left + s(50),
                bottom: ry + rh - s(4),
            },
            s(10),
            true,
            false,
            TextAlign::Left,
            pal.text_muted,
        );
        canvas.draw_led_bar_horizontal(
            RectPx {
                left: strip_card.left + s(54),
                top: ry + s(6),
                right: strip_card.right - s(66),
                bottom: ry + rh - s(10),
            },
            *lv,
            16,
            pal,
        );
        text.push(
            val,
            RectPx {
                left: strip_card.right - s(64),
                top: ry,
                right: strip_card.right - s(10),
                bottom: ry + rh - s(4),
            },
            s(10),
            true,
            false,
            TextAlign::Right,
            pal.text_primary,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_flyout_orbit(
    canvas: &mut Canvas<'_>,
    body: RectPx,
    dpi: u32,
    pal: &ThemePalette,
    units: UnitMode,
    snap: &ResourceSnapshot,
    cpu_s: &[f32],
    ram_s: &[f32],
    dn_s: &[f32],
    text: &mut TextCmdList,
) {
    let s = |dip: i32| scale_px(dip, dpi);
    let top_card = RectPx {
        left: body.left,
        top: body.top,
        right: body.right,
        bottom: body.top + s(156),
    };
    canvas.fill_rounded_rect(top_card, s(10) as f32, pal.card_bg);
    canvas.stroke_rounded_rect(top_card, s(10) as f32, 1.0, pal.border);

    let cx = top_card.left as f32 + s(80) as f32;
    let cy = (top_card.top + top_card.bottom) as f32 * 0.5 + s(4) as f32;
    let r1 = s(54) as f32;
    let r2 = s(40) as f32;
    let r3 = s(26) as f32;
    let net_frac = (snap.net_down_bps / 12_500_000.0).clamp(0.08, 1.0) as f32;

    // 270-degree open concentric rings matching Concept 10 Orbit
    canvas.draw_arc(cx, cy, r1, 8.0, 225.0, 270.0, pal.track_bg);
    canvas.draw_arc(
        cx,
        cy,
        r1,
        8.0,
        225.0,
        (snap.cpu_pct / 100.0) * 270.0,
        pal.load_color(snap.cpu_pct),
    );
    canvas.draw_arc(cx, cy, r2, 8.0, 225.0, 270.0, pal.track_bg);
    canvas.draw_arc(
        cx,
        cy,
        r2,
        8.0,
        225.0,
        (snap.memory.used_pct / 100.0) * 270.0,
        pal.accent_secondary,
    );
    canvas.draw_arc(cx, cy, r3, 8.0, 225.0, 270.0, pal.track_bg);
    canvas.draw_arc(
        cx,
        cy,
        r3,
        8.0,
        225.0,
        net_frac * 270.0,
        pal.accent_tertiary,
    );

    let legend_x = top_card.left + s(158);
    let cpu_p = format_pct(snap.cpu_pct);
    let ram_p = format_pct(snap.memory.used_pct);
    let net_v = format_speed(snap.net_down_bps, units);
    let legend = [
        ("CPU", cpu_p.as_str(), pal.load_color(snap.cpu_pct)),
        ("MEMORY", ram_p.as_str(), pal.accent_secondary),
        ("NETWORK", net_v.as_str(), pal.accent_tertiary),
    ];
    for (i, (lbl, val, col)) in legend.iter().enumerate() {
        let ly = top_card.top + s(18) + i as i32 * s(42);
        canvas.fill_circle(legend_x as f32 + 4.0, ly as f32 + s(7) as f32, 3.8, *col);
        text.push(
            lbl,
            RectPx {
                left: legend_x + s(14),
                top: ly,
                right: top_card.right - s(10),
                bottom: ly + s(14),
            },
            s(9),
            true,
            false,
            TextAlign::Left,
            pal.text_muted,
        );
        text.push(
            val,
            RectPx {
                left: legend_x + s(14),
                top: ly + s(14),
                right: top_card.right - s(10),
                bottom: ly + s(34),
            },
            s(15),
            true,
            false,
            TextAlign::Left,
            pal.text_primary,
        );
    }

    // LAST 48 S: 3 separate colored sparkline rows (CPU cyan, MEM lavender, NET amber)
    let bot_card = RectPx {
        left: body.left,
        top: top_card.bottom + s(10),
        right: body.right,
        bottom: body.bottom,
    };
    canvas.fill_rounded_rect(bot_card, s(10) as f32, pal.card_bg);
    canvas.stroke_rounded_rect(bot_card, s(10) as f32, 1.0, pal.border);

    text.push(
        "LAST 48 S",
        RectPx {
            left: bot_card.left + s(12),
            top: bot_card.top + s(8),
            right: bot_card.right - s(12),
            bottom: bot_card.top + s(22),
        },
        s(9),
        true,
        false,
        TextAlign::Left,
        pal.text_muted,
    );

    let streams = [
        ("CPU", cpu_s, pal.accent_primary),
        ("MEM", ram_s, pal.accent_secondary),
        ("NET", dn_s, pal.accent_tertiary),
    ];
    let rh = (bot_card.height() - s(48)) / 3;
    for (i, (lbl, ser, col)) in streams.iter().enumerate() {
        let ry = bot_card.top + s(26) + i as i32 * rh;
        text.push(
            lbl,
            RectPx {
                left: bot_card.left + s(12),
                top: ry,
                right: bot_card.left + s(50),
                bottom: ry + rh - s(4),
            },
            s(10),
            true,
            false,
            TextAlign::Left,
            pal.text_muted,
        );
        canvas.draw_sparkline(
            RectPx {
                left: bot_card.left + s(54),
                top: ry + s(3),
                right: bot_card.right - s(12),
                bottom: ry + rh - s(6),
            },
            ser,
            *col,
            85,
        );
    }

    let mut foot = StackStr::<48>::empty();
    foot.push_bytes(b"Disk ");
    let dp = format_pct(snap.disk.activity_pct);
    foot.push_bytes(dp.as_str().as_bytes());
    foot.push_bytes(b"  |  Vol C: ");
    let vp = format_pct(snap.disk.volume_used_pct);
    foot.push_bytes(vp.as_str().as_bytes());
    text.push(
        foot.as_str(),
        RectPx {
            left: bot_card.left + s(12),
            top: bot_card.bottom - s(20),
            right: bot_card.right - s(12),
            bottom: bot_card.bottom - s(4),
        },
        s(9),
        false,
        false,
        TextAlign::Left,
        pal.text_muted,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_net_footer(
    canvas: &mut Canvas<'_>,
    body: RectPx,
    dpi: u32,
    pal: &ThemePalette,
    units: UnitMode,
    snap: &ResourceSnapshot,
    text: &mut TextCmdList,
    mono: bool,
) {
    let s = |dip: i32| scale_px(dip, dpi);
    let foot = RectPx {
        left: body.left,
        top: body.bottom - s(34),
        right: body.right,
        bottom: body.bottom,
    };
    canvas.fill_rounded_rect(foot, s(8) as f32, pal.card_bg);
    canvas.stroke_rounded_rect(foot, s(8) as f32, 1.0, pal.border);

    let dn = format_arrow_speed("↓", snap.net_down_bps, units);
    let up = format_arrow_speed("↑", snap.net_up_bps, units);
    let mid_x = i32::midpoint(foot.left, foot.right);
    text.push(
        dn.as_str(),
        RectPx {
            left: foot.left + s(10),
            top: foot.top,
            right: mid_x,
            bottom: foot.bottom,
        },
        s(11),
        true,
        mono,
        TextAlign::Left,
        pal.accent_primary,
    );
    text.push(
        up.as_str(),
        RectPx {
            left: mid_x,
            top: foot.top,
            right: foot.right - s(10),
            bottom: foot.bottom,
        },
        s(11),
        true,
        mono,
        TextAlign::Right,
        pal.accent_secondary,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::compute_layout_metrics;
    use crate::resources::{DiskSnapshot, MemorySnapshot};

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
        for i in 0..36 {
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

    #[test]
    fn all_styles_render_taskbar_and_flyout_cleanly() {
        let (snap, hist) = sample_state();
        let metrics = compute_layout_metrics(48, 96, true);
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

        for style in StyleTheme::ALL {
            let (w, h) = taskbar_widget_size(metrics, style, DisplayMode::ResourceMonitor);
            let mut buf = vec![0u32; (w * h) as usize];
            render_taskbar_strip(
                &mut buf,
                w,
                h,
                metrics,
                style,
                DisplayMode::ResourceMonitor,
                false,
                UnitMode::Bytes,
                &snap,
                &hist,
                options,
                &mut cmds,
            );
            assert!(
                !cmds.as_slice().is_empty(),
                "style {style:?} emitted no text"
            );
            assert!(
                buf.iter().any(|&p| (p >> 24) > 0),
                "style {style:?} drew empty taskbar"
            );

            let mut fbuf = vec![0u32; (FLYOUT_WIDTH_DIP * FLYOUT_HEIGHT_DIP) as usize];
            render_resource_flyout(
                &mut fbuf,
                FLYOUT_WIDTH_DIP,
                FLYOUT_HEIGHT_DIP,
                96,
                style,
                false,
                UnitMode::Bytes,
                &view,
                &mut cmds,
            );
            assert!(
                !cmds.as_slice().is_empty(),
                "style {style:?} flyout emitted no text"
            );
            assert!(
                fbuf.iter().any(|&p| (p >> 24) > 200),
                "style {style:?} drew empty flyout"
            );
        }
    }

    #[test]
    fn flyout_renders_pro_usage_latency_and_link_dot() {
        let (snap, hist) = sample_state();
        let metrics = compute_layout_metrics(48, 96, true);
        let mut cmds = TextCmdList::new();

        let adapters = [
            crate::rate::AdapterInfo {
                luid: 1,
                index: 7,
                name: "Ethernet".to_string(),
                description: String::new(),
                if_type: 6,
                oper_status_up: true,
                is_loopback: false,
                is_tunnel: false,
                is_hardware: true,
            },
            crate::rate::AdapterInfo {
                luid: 2,
                index: 9,
                name: "Wi-Fi".to_string(),
                description: String::new(),
                if_type: 71,
                oper_status_up: true,
                is_loopback: false,
                is_tunnel: false,
                is_hardware: true,
            },
        ];

        let mut usage = UsageView {
            total_today: 1_500_000_000,
            total_week: 8_400_000_000,
            total_month: 30_100_000_000,
            row_count: 3,
            ..Default::default()
        };
        usage.rows[0] = crate::resources::UsageRow {
            if_index: 7,
            today: 900_000_000,
            week: 5_000_000_000,
            month: 18_000_000_000,
        };
        usage.rows[1] = crate::resources::UsageRow {
            if_index: 9,
            today: 600_000_000,
            week: 3_400_000_000,
            month: 12_100_000_000,
        };
        usage.rows[2] = crate::resources::UsageRow {
            if_index: 99, // unmatched on purpose: must be skipped
            today: 1,
            week: 1,
            month: 1,
        };

        let mut latency = LatencyView {
            rtt_ms: 23.0,
            len: LATENCY_HISTORY_LEN,
            ..Default::default()
        };
        for (i, slot) in latency.history.iter_mut().enumerate() {
            *slot = 8.0 + (i % 17) as f32;
        }

        let view = FlyoutView {
            snap: &snap,
            history: &hist,
            session: SessionStats::default(),
            adapters: &adapters,
            rates: &[],
            options: StyleOptions::default(),
            usage: Some(&usage),
            latency: Some(&latency),
        };
        let fly_h = flyout_height_dip(&view);
        assert!(fly_h > FLYOUT_HEIGHT_DIP);

        for style in StyleTheme::ALL {
            let mut fbuf = vec![0u32; (FLYOUT_WIDTH_DIP * fly_h) as usize];
            render_resource_flyout(
                &mut fbuf,
                FLYOUT_WIDTH_DIP,
                fly_h,
                96,
                style,
                false,
                UnitMode::Bytes,
                &view,
                &mut cmds,
            );
            assert!(
                cmds.as_slice().len() <= MAX_TEXT_CMDS,
                "style {style:?} exceeded text budget"
            );
            assert!(
                cmds.as_slice()
                    .iter()
                    .any(|c| c.text.as_str().contains("Today")),
                "style {style:?} missing usage totals"
            );
            assert!(
                cmds.as_slice()
                    .iter()
                    .any(|c| c.text.as_str().contains("Ping 23 ms")),
                "style {style:?} missing latency readout"
            );
            assert!(
                fbuf.iter().any(|&p| (p >> 24) > 200),
                "style {style:?} drew empty pro flyout"
            );
        }

        // Empty latency history falls back to the "Ping —" placeholder.
        let latency_empty = LatencyView::default();
        let view_empty = FlyoutView {
            usage: None,
            latency: Some(&latency_empty),
            ..view
        };
        let mut fbuf = vec![0u32; (FLYOUT_WIDTH_DIP * flyout_height_dip(&view_empty)) as usize];
        render_resource_flyout(
            &mut fbuf,
            FLYOUT_WIDTH_DIP,
            flyout_height_dip(&view_empty),
            96,
            StyleTheme::Classic,
            false,
            UnitMode::Bytes,
            &view_empty,
            &mut cmds,
        );
        assert!(
            cmds.as_slice()
                .iter()
                .any(|c| c.text.as_str().contains("Ping —")),
            "empty latency did not render placeholder"
        );

        // Link-status dot renders on the strip for every style when enabled.
        let link_options = StyleOptions {
            show_link: true,
            ..Default::default()
        };
        let (w, h) =
            taskbar_widget_size(metrics, StyleTheme::Classic, DisplayMode::ResourceMonitor);
        let mut buf = vec![0u32; (w * h) as usize];
        render_taskbar_strip(
            &mut buf,
            w,
            h,
            metrics,
            StyleTheme::Classic,
            DisplayMode::ResourceMonitor,
            false,
            UnitMode::Bytes,
            &snap,
            &hist,
            link_options,
            &mut cmds,
        );
        assert!(
            buf.iter().any(|&p| (p >> 24) > 200),
            "link dot strip drew empty"
        );
    }
}
