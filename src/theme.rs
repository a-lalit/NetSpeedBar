#![forbid(unsafe_code)]

/// Premultiplied-ready RGBA color in sRGB space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn with_alpha(self, a: u8) -> Self {
        Self {
            r: self.r,
            g: self.g,
            b: self.b,
            a,
        }
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let inv = 1.0 - t;
        Self {
            r: (f32::from(self.r) * inv + f32::from(other.r) * t).round() as u8,
            g: (f32::from(self.g) * inv + f32::from(other.g) * t).round() as u8,
            b: (f32::from(self.b) * inv + f32::from(other.b) * t).round() as u8,
            a: (f32::from(self.a) * inv + f32::from(other.a) * t).round() as u8,
        }
    }

    /// Converts to premultiplied 0xAARRGGBB pixel format expected by Win32 `UpdateLayeredWindow`.
    pub const fn to_premul_bgra(self) -> u32 {
        let a = self.a as u32;
        let pr = (self.r as u32 * a) / 255;
        let pg = (self.g as u32 * a) / 255;
        let pb = (self.b as u32 * a) / 255;
        (a << 24) | (pr << 16) | (pg << 8) | pb
    }
}

/// All 10 Figma "Top Bar Monitor - 10 Style Concepts" themes plus Classic v1 transparent text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StyleTheme {
    /// 01. Pulse — Rolling sparklines with traffic-light alert colors & fixed-blue network.
    #[default]
    Pulse,
    /// 02. Rings — Clockwise donut rings + concentric down/up network rings.
    Rings,
    /// 03. Gauge — Instrument-cluster 180-degree gauges with white needles & warm amber palette.
    Gauge,
    /// 04. Terminal — Monospace CRT-green/amber readouts with block-character bars.
    Terminal,
    /// 05. Liquid Glass — Rounded liquid-fill tanks with wavy surface & frosted glass card.
    LiquidGlass,
    /// 06. Heat Map — Cold-blue-to-hot-red thermal core grid & time-strip heat bars.
    HeatMap,
    /// 07. Bento — Light warm-cream bento grid with solid number tiles & Ubuntu-orange accent.
    Bento,
    /// 08. Stacked Area — Task-Manager-style 3-layer stacked area (User/System/Disk) with alert outline.
    StackedArea,
    /// 09. LED Meter — Audio-style vertical & horizontal LED segments with peak-hold markers.
    LedMeter,
    /// 10. Orbit — Single concentric 270-degree open-ring glyph (CPU/Memory/Network).
    Orbit,
    /// Classic v1 — Minimal transparent Windows 11 taskbar text.
    Classic,
}

impl StyleTheme {
    pub const ALL: [Self; 11] = [
        Self::Pulse,
        Self::Rings,
        Self::Gauge,
        Self::Terminal,
        Self::LiquidGlass,
        Self::HeatMap,
        Self::Bento,
        Self::StackedArea,
        Self::LedMeter,
        Self::Orbit,
        Self::Classic,
    ];

    pub const fn as_key(self) -> &'static str {
        match self {
            Self::Pulse => "pulse",
            Self::Rings => "rings",
            Self::Gauge => "gauge",
            Self::Terminal => "terminal",
            Self::LiquidGlass => "liquid_glass",
            Self::HeatMap => "heat_map",
            Self::Bento => "bento",
            Self::StackedArea => "stacked_area",
            Self::LedMeter => "led_meter",
            Self::Orbit => "orbit",
            Self::Classic => "classic",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Pulse => "Pulse",
            Self::Rings => "Rings",
            Self::Gauge => "Gauge",
            Self::Terminal => "Terminal",
            Self::LiquidGlass => "Liquid Glass",
            Self::HeatMap => "Heat Map",
            Self::Bento => "Bento",
            Self::StackedArea => "Stacked Area",
            Self::LedMeter => "LED Meter",
            Self::Orbit => "Orbit",
            Self::Classic => "Classic (v1)",
        }
    }

    pub fn from_key(s: &str) -> Option<Self> {
        let normalized = s.trim();
        if normalized.eq_ignore_ascii_case("pulse") {
            Some(Self::Pulse)
        } else if normalized.eq_ignore_ascii_case("rings") {
            Some(Self::Rings)
        } else if normalized.eq_ignore_ascii_case("gauge") {
            Some(Self::Gauge)
        } else if normalized.eq_ignore_ascii_case("terminal") {
            Some(Self::Terminal)
        } else if normalized.eq_ignore_ascii_case("liquid_glass")
            || normalized.eq_ignore_ascii_case("liquid-glass")
            || normalized.eq_ignore_ascii_case("liquidglass")
        {
            Some(Self::LiquidGlass)
        } else if normalized.eq_ignore_ascii_case("heat_map")
            || normalized.eq_ignore_ascii_case("heat-map")
            || normalized.eq_ignore_ascii_case("heatmap")
        {
            Some(Self::HeatMap)
        } else if normalized.eq_ignore_ascii_case("bento") {
            Some(Self::Bento)
        } else if normalized.eq_ignore_ascii_case("stacked_area")
            || normalized.eq_ignore_ascii_case("stacked-area")
            || normalized.eq_ignore_ascii_case("stackedarea")
        {
            Some(Self::StackedArea)
        } else if normalized.eq_ignore_ascii_case("led_meter")
            || normalized.eq_ignore_ascii_case("led-meter")
            || normalized.eq_ignore_ascii_case("ledmeter")
        {
            Some(Self::LedMeter)
        } else if normalized.eq_ignore_ascii_case("orbit") {
            Some(Self::Orbit)
        } else if normalized.eq_ignore_ascii_case("classic") {
            Some(Self::Classic)
        } else {
            None
        }
    }

    pub const fn uses_monospace(self) -> bool {
        matches!(self, Self::Terminal)
    }

    #[allow(dead_code)]
    pub const fn is_light(self) -> bool {
        matches!(self, Self::Bento)
    }

    /// Exact palettes sampled from the 10 Figma concept reference boards.
    pub const fn palette(self, system_light_taskbar: bool) -> ThemePalette {
        match self {
            // 01. Pulse: ok=#4ADE80, warn=#FACC15, crit=#F87171, accent=#60A5FA, card=#222429, track=#363A45
            Self::Pulse => ThemePalette {
                bar_bg: Rgba::new(0x16, 0x18, 0x1D, 232),
                flyout_bg: Rgba::new(0x1D, 0x1F, 0x24, 248),
                card_bg: Rgba::new(0x24, 0x27, 0x2E, 255),
                border: Rgba::new(0x38, 0x3D, 0x48, 220),
                track_bg: Rgba::new(0x36, 0x3A, 0x45, 255),
                text_primary: Rgba::rgb(0xF3, 0xF6, 0xFA),
                text_muted: Rgba::rgb(0x94, 0x9B, 0xA8),
                load_low: Rgba::rgb(0x4A, 0xDE, 0x80),
                load_mid: Rgba::rgb(0xFA, 0xCC, 0x15),
                load_high: Rgba::rgb(0xF8, 0x71, 0x71),
                accent_primary: Rgba::rgb(0x4A, 0xDE, 0x80),
                accent_secondary: Rgba::rgb(0x60, 0xA5, 0xFA),
                accent_tertiary: Rgba::rgb(0xFA, 0xCC, 0x15),
                accent_quaternary: Rgba::rgb(0x34, 0xD3, 0x99),
                corner_radius_dip: 6.0,
                flyout_radius_dip: 14.0,
            },
            // 02. Rings: ok=#34D399, warn=#FBBF24, crit=#FB7185, accent=#818CF8, card=#1E2232, track=#2D334A
            Self::Rings => ThemePalette {
                bar_bg: Rgba::new(0x12, 0x15, 0x21, 232),
                flyout_bg: Rgba::new(0x18, 0x1C, 0x2B, 248),
                card_bg: Rgba::new(0x1E, 0x23, 0x35, 255),
                border: Rgba::new(0x2F, 0x36, 0x50, 225),
                track_bg: Rgba::new(0x2D, 0x33, 0x4A, 255),
                text_primary: Rgba::rgb(0xF1, 0xF5, 0xF9),
                text_muted: Rgba::rgb(0x94, 0xA3, 0xB8),
                load_low: Rgba::rgb(0x34, 0xD3, 0x99),
                load_mid: Rgba::rgb(0xFB, 0xBF, 0x24),
                load_high: Rgba::rgb(0xFB, 0x71, 0x85),
                accent_primary: Rgba::rgb(0x34, 0xD3, 0x99),
                accent_secondary: Rgba::rgb(0x81, 0x8C, 0xF8),
                accent_tertiary: Rgba::rgb(0xFB, 0xBF, 0x24),
                accent_quaternary: Rgba::rgb(0x60, 0xA5, 0xFA),
                corner_radius_dip: 8.0,
                flyout_radius_dip: 16.0,
            },
            // 03. Gauge: ok=#8CE830, warn=#FB923C, crit=#F43F5E, accent=#F59E0B, card=#221F1D, track=#3A3531
            Self::Gauge => ThemePalette {
                bar_bg: Rgba::new(0x16, 0x14, 0x12, 234),
                flyout_bg: Rgba::new(0x1C, 0x19, 0x17, 248),
                card_bg: Rgba::new(0x24, 0x20, 0x1D, 255),
                border: Rgba::new(0x3D, 0x36, 0x31, 225),
                track_bg: Rgba::new(0x3A, 0x35, 0x31, 255),
                text_primary: Rgba::rgb(0xFA, 0xF5, 0xEE),
                text_muted: Rgba::rgb(0xA8, 0x9F, 0x94),
                load_low: Rgba::rgb(0x8C, 0xE8, 0x30),
                load_mid: Rgba::rgb(0xFB, 0x92, 0x3C),
                load_high: Rgba::rgb(0xF4, 0x3F, 0x5E),
                accent_primary: Rgba::rgb(0x8C, 0xE8, 0x30),
                accent_secondary: Rgba::rgb(0xF5, 0x9E, 0x0B),
                accent_tertiary: Rgba::rgb(0xFB, 0x92, 0x3C),
                accent_quaternary: Rgba::rgb(0xF4, 0x3F, 0x5E),
                corner_radius_dip: 6.0,
                flyout_radius_dip: 14.0,
            },
            // 04. Terminal: ok=#22FF44, warn=#FACC15, crit=#FF4444, accent=#22FF44, card=#101910, track=#1B2B1C
            Self::Terminal => ThemePalette {
                bar_bg: Rgba::new(0x09, 0x0F, 0x09, 240),
                flyout_bg: Rgba::new(0x0B, 0x12, 0x0B, 250),
                card_bg: Rgba::new(0x10, 0x19, 0x10, 255),
                border: Rgba::new(0x1F, 0x4A, 0x25, 240),
                track_bg: Rgba::new(0x1B, 0x2B, 0x1C, 255),
                text_primary: Rgba::rgb(0xB8, 0xF5, 0xC2),
                text_muted: Rgba::rgb(0x52, 0x96, 0x60),
                load_low: Rgba::rgb(0x22, 0xFF, 0x44),
                load_mid: Rgba::rgb(0xFA, 0xCC, 0x15),
                load_high: Rgba::rgb(0xFF, 0x44, 0x44),
                accent_primary: Rgba::rgb(0x22, 0xFF, 0x44),
                accent_secondary: Rgba::rgb(0x4A, 0xDE, 0x80),
                accent_tertiary: Rgba::rgb(0xFA, 0xCC, 0x15),
                accent_quaternary: Rgba::rgb(0xFF, 0x44, 0x44),
                corner_radius_dip: 3.0,
                flyout_radius_dip: 6.0,
            },
            // 05. Liquid Glass: ok=#5EEAD4, warn=#FCD34D, crit=#FB7185, accent=#67E8F9, card=#1A2238, track=#2F3A56
            Self::LiquidGlass => ThemePalette {
                bar_bg: Rgba::new(0x11, 0x19, 0x2E, 212),
                flyout_bg: Rgba::new(0x14, 0x1C, 0x33, 236),
                card_bg: Rgba::new(0x1E, 0x29, 0x44, 218),
                border: Rgba::new(0x7D, 0xD3, 0xFC, 115),
                track_bg: Rgba::new(0x2F, 0x3A, 0x56, 225),
                text_primary: Rgba::rgb(0xF0, 0xFD, 0xFF),
                text_muted: Rgba::rgb(0x93, 0xB4, 0xDB),
                load_low: Rgba::rgb(0x5E, 0xEA, 0xD4),
                load_mid: Rgba::rgb(0xFC, 0xD3, 0x4D),
                load_high: Rgba::rgb(0xFB, 0x71, 0x85),
                accent_primary: Rgba::rgb(0x67, 0xE8, 0xF9),
                accent_secondary: Rgba::rgb(0xA7, 0x8B, 0xFA),
                accent_tertiary: Rgba::rgb(0xFC, 0xD3, 0x4D),
                accent_quaternary: Rgba::rgb(0xFB, 0x71, 0x85),
                corner_radius_dip: 10.0,
                flyout_radius_dip: 18.0,
            },
            // 06. Heat Map: ok=#22C55E, warn=#EAB308, crit=#F87171, accent=#60A5FA, card=#181B20, track=#292E37
            Self::HeatMap => ThemePalette {
                bar_bg: Rgba::new(0x12, 0x14, 0x18, 234),
                flyout_bg: Rgba::new(0x16, 0x19, 0x1E, 248),
                card_bg: Rgba::new(0x1D, 0x21, 0x28, 255),
                border: Rgba::new(0x31, 0x37, 0x43, 225),
                track_bg: Rgba::new(0x29, 0x2E, 0x37, 255),
                text_primary: Rgba::rgb(0xF1, 0xF5, 0xF9),
                text_muted: Rgba::rgb(0x8D, 0x98, 0xA8),
                load_low: Rgba::rgb(0x22, 0xC5, 0x5E),
                load_mid: Rgba::rgb(0xEA, 0xB3, 0x08),
                load_high: Rgba::rgb(0xEF, 0x44, 0x44),
                accent_primary: Rgba::rgb(0x60, 0xA5, 0xFA),
                accent_secondary: Rgba::rgb(0x22, 0xC5, 0x5E),
                accent_tertiary: Rgba::rgb(0xF9, 0x73, 0x16),
                accent_quaternary: Rgba::rgb(0xEF, 0x44, 0x44),
                corner_radius_dip: 6.0,
                flyout_radius_dip: 14.0,
            },
            // 07. Bento: Light warm cream #EFEBE2, white cards #FFFFFF, ok=#16A34A, warn=#D97706, crit=#DC2626, accent=#E95420 (Ubuntu orange)
            Self::Bento => ThemePalette {
                bar_bg: Rgba::new(0x1A, 0x1A, 0x1D, 236),
                flyout_bg: Rgba::new(0xF1, 0xED, 0xE4, 252),
                card_bg: Rgba::new(0xFF, 0xFF, 0xFF, 255),
                border: Rgba::new(0xE2, 0xDC, 0xD1, 255),
                track_bg: Rgba::new(0xE3, 0xDE, 0xD4, 255),
                text_primary: Rgba::rgb(0x1C, 0x1B, 0x19),
                text_muted: Rgba::rgb(0x78, 0x74, 0x6C),
                load_low: Rgba::rgb(0x16, 0xA3, 0x4A),
                load_mid: Rgba::rgb(0xD9, 0x77, 0x06),
                load_high: Rgba::rgb(0xDC, 0x26, 0x26),
                accent_primary: Rgba::rgb(0x16, 0xA3, 0x4A),
                accent_secondary: Rgba::rgb(0xE9, 0x54, 0x20),
                accent_tertiary: Rgba::rgb(0xD9, 0x77, 0x06),
                accent_quaternary: Rgba::rgb(0xDC, 0x26, 0x26),
                corner_radius_dip: 8.0,
                flyout_radius_dip: 16.0,
            },
            // 08. Stacked Area: ok=#34D399, warn=#FBBF24, crit=#FB7185, accent=#A78BFA, user=#60A5FA, sys=#FB923C, io=#F472B6
            Self::StackedArea => ThemePalette {
                bar_bg: Rgba::new(0x12, 0x16, 0x24, 234),
                flyout_bg: Rgba::new(0x17, 0x1C, 0x2B, 248),
                card_bg: Rgba::new(0x1E, 0x24, 0x36, 255),
                border: Rgba::new(0x30, 0x39, 0x52, 225),
                track_bg: Rgba::new(0x2B, 0x33, 0x4A, 255),
                text_primary: Rgba::rgb(0xF1, 0xF5, 0xF9),
                text_muted: Rgba::rgb(0x94, 0xA3, 0xB8),
                load_low: Rgba::rgb(0x34, 0xD3, 0x99),
                load_mid: Rgba::rgb(0xFB, 0xBF, 0x24),
                load_high: Rgba::rgb(0xFB, 0x71, 0x85),
                accent_primary: Rgba::rgb(0x60, 0xA5, 0xFA),
                accent_secondary: Rgba::rgb(0xFB, 0x92, 0x3C),
                accent_tertiary: Rgba::rgb(0xF4, 0x72, 0xB6),
                accent_quaternary: Rgba::rgb(0x34, 0xD3, 0x99),
                corner_radius_dip: 6.0,
                flyout_radius_dip: 14.0,
            },
            // 09. LED Meter: ok=#4ADE80, warn=#FACC15, crit=#F87171, accent=#D946EF, card=#1C1726, track=#2F2742
            Self::LedMeter => ThemePalette {
                bar_bg: Rgba::new(0x12, 0x0E, 0x1B, 236),
                flyout_bg: Rgba::new(0x17, 0x12, 0x22, 248),
                card_bg: Rgba::new(0x1F, 0x19, 0x2D, 255),
                border: Rgba::new(0x38, 0x2D, 0x52, 230),
                track_bg: Rgba::new(0x2F, 0x27, 0x42, 255),
                text_primary: Rgba::rgb(0xF5, 0xF3, 0xFF),
                text_muted: Rgba::rgb(0x9E, 0x92, 0xB8),
                load_low: Rgba::rgb(0x4A, 0xDE, 0x80),
                load_mid: Rgba::rgb(0xFA, 0xCC, 0x15),
                load_high: Rgba::rgb(0xF8, 0x71, 0x71),
                accent_primary: Rgba::rgb(0x4A, 0xDE, 0x80),
                accent_secondary: Rgba::rgb(0xFA, 0xCC, 0x15),
                accent_tertiary: Rgba::rgb(0xF8, 0x71, 0x71),
                accent_quaternary: Rgba::rgb(0xD9, 0x46, 0xEF),
                corner_radius_dip: 6.0,
                flyout_radius_dip: 14.0,
            },
            // 10. Orbit: ok=#22D3EE, warn=#FACC15, crit=#FB7185, accent=#A78BFA, card=#1B1C22, track=#2D303B
            Self::Orbit => ThemePalette {
                bar_bg: Rgba::new(0x13, 0x14, 0x1A, 234),
                flyout_bg: Rgba::new(0x18, 0x1A, 0x20, 248),
                card_bg: Rgba::new(0x20, 0x22, 0x2B, 255),
                border: Rgba::new(0x33, 0x36, 0x44, 225),
                track_bg: Rgba::new(0x2D, 0x30, 0x3B, 255),
                text_primary: Rgba::rgb(0xF8, 0xFA, 0xFC),
                text_muted: Rgba::rgb(0x94, 0xA3, 0xB8),
                load_low: Rgba::rgb(0x22, 0xD3, 0xEE),
                load_mid: Rgba::rgb(0xFA, 0xCC, 0x15),
                load_high: Rgba::rgb(0xFB, 0x71, 0x85),
                accent_primary: Rgba::rgb(0x22, 0xD3, 0xEE),
                accent_secondary: Rgba::rgb(0xA7, 0x8B, 0xFA),
                accent_tertiary: Rgba::rgb(0xFA, 0xCC, 0x15),
                accent_quaternary: Rgba::rgb(0xFB, 0x71, 0x85),
                corner_radius_dip: 8.0,
                flyout_radius_dip: 14.0,
            },
            Self::Classic => {
                if system_light_taskbar {
                    ThemePalette {
                        bar_bg: Rgba::new(0x00, 0x00, 0x00, 1),
                        flyout_bg: Rgba::new(0xF3, 0xF3, 0xF3, 246),
                        card_bg: Rgba::new(0xFF, 0xFF, 0xFF, 255),
                        border: Rgba::new(0xD4, 0xD4, 0xD8, 255),
                        track_bg: Rgba::new(0xE4, 0xE4, 0xE7, 255),
                        text_primary: Rgba::rgb(0x19, 0x19, 0x19),
                        text_muted: Rgba::rgb(0x52, 0x52, 0x5B),
                        load_low: Rgba::rgb(0x00, 0x78, 0xD4),
                        load_mid: Rgba::rgb(0xD9, 0x77, 0x06),
                        load_high: Rgba::rgb(0xDC, 0x26, 0x26),
                        accent_primary: Rgba::rgb(0x00, 0x78, 0xD4),
                        accent_secondary: Rgba::rgb(0x0D, 0x94, 0x88),
                        accent_tertiary: Rgba::rgb(0xD9, 0x77, 0x06),
                        accent_quaternary: Rgba::rgb(0x7C, 0x3A, 0xED),
                        corner_radius_dip: 4.0,
                        flyout_radius_dip: 10.0,
                    }
                } else {
                    ThemePalette {
                        bar_bg: Rgba::new(0x00, 0x00, 0x00, 1),
                        flyout_bg: Rgba::new(0x20, 0x20, 0x20, 246),
                        card_bg: Rgba::new(0x2B, 0x2B, 0x2B, 255),
                        border: Rgba::new(0x3F, 0x3F, 0x46, 255),
                        track_bg: Rgba::new(0x36, 0x36, 0x3B, 255),
                        text_primary: Rgba::rgb(0xFF, 0xFF, 0xFF),
                        text_muted: Rgba::rgb(0xA1, 0xA1, 0xAA),
                        load_low: Rgba::rgb(0x60, 0xCD, 0xFF),
                        load_mid: Rgba::rgb(0xFC, 0xE1, 0x00),
                        load_high: Rgba::rgb(0xFF, 0x6B, 0x6B),
                        accent_primary: Rgba::rgb(0x60, 0xCD, 0xFF),
                        accent_secondary: Rgba::rgb(0x2D, 0xD4, 0xBF),
                        accent_tertiary: Rgba::rgb(0xFB, 0xBF, 0x24),
                        accent_quaternary: Rgba::rgb(0xA7, 0x8B, 0xFA),
                        corner_radius_dip: 4.0,
                        flyout_radius_dip: 10.0,
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemePalette {
    pub bar_bg: Rgba,
    pub flyout_bg: Rgba,
    pub card_bg: Rgba,
    pub border: Rgba,
    pub track_bg: Rgba,
    pub text_primary: Rgba,
    pub text_muted: Rgba,
    pub load_low: Rgba,
    pub load_mid: Rgba,
    pub load_high: Rgba,
    pub accent_primary: Rgba,
    pub accent_secondary: Rgba,
    pub accent_tertiary: Rgba,
    pub accent_quaternary: Rgba,
    pub corner_radius_dip: f32,
    pub flyout_radius_dip: f32,
}

impl ThemePalette {
    /// Returns the alert-state color for a percentage in `0.0..=100.0`
    /// matching Figma Normal (<65%), Warning (65–84%), Critical (>=85%).
    pub fn load_color(&self, pct: f32) -> Rgba {
        let p = pct.clamp(0.0, 100.0);
        if p < 65.0 {
            self.load_low
        } else if p < 85.0 {
            self.load_mid
        } else {
            self.load_high
        }
    }

    /// Smoothly interpolates across low -> mid -> high for LED meters and gauges.
    #[allow(dead_code)]
    pub fn thermal_color(&self, norm: f32) -> Rgba {
        let t = norm.clamp(0.0, 1.0);
        if t < 0.5 {
            self.load_low.lerp(self.load_mid, t * 2.0)
        } else {
            self.load_mid.lerp(self.load_high, (t - 0.5) * 2.0)
        }
    }

    /// Cold-blue -> teal -> green -> amber -> orange -> red ramp from Concept 06 Heat Map.
    pub fn heatmap_ramp(norm: f32) -> Rgba {
        let t = norm.clamp(0.0, 1.0);
        let c0 = Rgba::rgb(0x1E, 0x2F, 0x5C); // idle deep blue
        let c1 = Rgba::rgb(0x14, 0x7A, 0x8A); // cool teal
        let c2 = Rgba::rgb(0x22, 0xC5, 0x5E); // active green
        let c3 = Rgba::rgb(0xEA, 0xB3, 0x08); // warm amber
        let c4 = Rgba::rgb(0xF9, 0x73, 0x16); // hot orange
        let c5 = Rgba::rgb(0xEF, 0x44, 0x44); // saturated red
        if t < 0.2 {
            c0.lerp(c1, t / 0.2)
        } else if t < 0.4 {
            c1.lerp(c2, (t - 0.2) / 0.2)
        } else if t < 0.65 {
            c2.lerp(c3, (t - 0.4) / 0.25)
        } else if t < 0.85 {
            c3.lerp(c4, (t - 0.65) / 0.2)
        } else {
            c4.lerp(c5, (t - 0.85) / 0.15)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_themes_round_trip_keys() {
        assert_eq!(StyleTheme::ALL.len(), 11);
        for theme in StyleTheme::ALL {
            let key = theme.as_key();
            assert_eq!(StyleTheme::from_key(key), Some(theme));
            assert_ne!(theme.display_name(), "");
        }
    }

    #[test]
    fn alias_keys_parse_flexibly() {
        assert_eq!(
            StyleTheme::from_key("liquid-glass"),
            Some(StyleTheme::LiquidGlass)
        );
        assert_eq!(StyleTheme::from_key("HeatMap"), Some(StyleTheme::HeatMap));
        assert_eq!(
            StyleTheme::from_key("stacked-area"),
            Some(StyleTheme::StackedArea)
        );
        assert_eq!(
            StyleTheme::from_key("led-meter"),
            Some(StyleTheme::LedMeter)
        );
        assert_eq!(StyleTheme::from_key("unknown_style"), None);
    }

    #[test]
    fn load_and_heatmap_ramps_follow_thresholds() {
        let pal = StyleTheme::Pulse.palette(false);
        assert_eq!(pal.load_color(25.0), pal.load_low);
        assert_eq!(pal.load_color(75.0), pal.load_mid);
        assert_eq!(pal.load_color(95.0), pal.load_high);
        let cold = ThemePalette::heatmap_ramp(0.0);
        let hot = ThemePalette::heatmap_ramp(1.0);
        assert!(cold.b > cold.r);
        assert!(hot.r > hot.b);
    }
}
