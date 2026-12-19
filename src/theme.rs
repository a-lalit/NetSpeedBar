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

    /// Parses `#RRGGBB` or `RRGGBB` into an opaque sRGB color.
    pub fn from_hex(s: &str) -> Option<Self> {
        let hex = s.trim().strip_prefix('#').unwrap_or(s.trim());
        if hex.len() != 6 {
            return None;
        }
        let value = u32::from_str_radix(hex, 16).ok()?;
        Some(Self::rgb(
            ((value >> 16) & 0xFF) as u8,
            ((value >> 8) & 0xFF) as u8,
            (value & 0xFF) as u8,
        ))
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

/// Curated v2.2 style roster: 14 themed concepts plus Classic v1 transparent text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StyleTheme {
    /// 01. Neon — Dark charcoal glass pill with cyan/violet accents and layered glow arcs.
    #[default]
    Neon,
    /// 02. Spark — Minimalist Fluent capsule with dual sparkline micro-strip & status dot.
    Spark,
    /// 03. Wave — Fluid sine-wave ribbon flowing with net up/down throughput.
    Wave,
    /// 04. Tile — Two rounded sub-pills (Upload pill + Download pill) with fill levels.
    Tile,
    /// 05. Pulse — Rolling sparklines with traffic-light alert colors & fixed-blue network.
    Pulse,
    /// 06. Rings — Clockwise donut rings + concentric down/up network rings.
    Rings,
    /// 07. Gauge — Instrument-cluster 180-degree gauges with white needles & warm amber palette.
    Gauge,
    /// 08. Terminal — Monospace CRT-green/amber readouts with block-character bars.
    Terminal,
    /// 09. Liquid Glass — Rounded liquid-fill tanks with wavy surface & frosted glass card.
    LiquidGlass,
    /// 10. Heat Map — Cold-blue-to-hot-red thermal core grid & time-strip heat bars.
    HeatMap,
    /// 11. Stacked Area — Task-Manager-style 3-layer stacked area (User/System/Disk) with alert outline.
    StackedArea,
    /// 12. LED Meter — Audio-style vertical & horizontal LED segments with peak-hold markers.
    LedMeter,
    /// 13. Orbit — Single concentric 270-degree open-ring glyph (CPU/Memory/Network).
    Orbit,
    /// 14. Spectrum — Frequency-band utilization bars for CPU/RAM/Disk/Net.
    Spectrum,
    /// Classic v1 — Minimal transparent Windows 11 taskbar text.
    Classic,
}

impl StyleTheme {
    pub const ALL: [Self; 15] = [
        Self::Neon,
        Self::Spark,
        Self::Wave,
        Self::Tile,
        Self::Pulse,
        Self::Rings,
        Self::Gauge,
        Self::Terminal,
        Self::LiquidGlass,
        Self::HeatMap,
        Self::StackedArea,
        Self::LedMeter,
        Self::Orbit,
        Self::Spectrum,
        Self::Classic,
    ];

    /// Whether this style is available on the Free tier.
    pub const fn is_free(self) -> bool {
        matches!(
            self,
            Self::Neon | Self::Spark | Self::Wave | Self::Tile | Self::Classic
        )
    }

    /// Returns `self` when free, otherwise the Free-tier default (`Neon`).
    pub const fn free_fallback(self) -> Self {
        if self.is_free() { self } else { Self::Neon }
    }

    pub const fn as_key(self) -> &'static str {
        match self {
            Self::Neon => "neon",
            Self::Spark => "spark",
            Self::Wave => "wave",
            Self::Tile => "tile",
            Self::Pulse => "pulse",
            Self::Rings => "rings",
            Self::Gauge => "gauge",
            Self::Terminal => "terminal",
            Self::LiquidGlass => "liquid_glass",
            Self::HeatMap => "heat_map",
            Self::StackedArea => "stacked_area",
            Self::LedMeter => "led_meter",
            Self::Orbit => "orbit",
            Self::Spectrum => "spectrum",
            Self::Classic => "classic",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Neon => "Neon",
            Self::Spark => "Spark",
            Self::Wave => "Wave",
            Self::Tile => "Tile",
            Self::Pulse => "Pulse",
            Self::Rings => "Rings",
            Self::Gauge => "Gauge",
            Self::Terminal => "Terminal",
            Self::LiquidGlass => "Liquid Glass",
            Self::HeatMap => "Heat Map",
            Self::StackedArea => "Stacked Area",
            Self::LedMeter => "LED Meter",
            Self::Orbit => "Orbit",
            Self::Spectrum => "Spectrum",
            Self::Classic => "Classic (v1)",
        }
    }

    pub fn from_key(s: &str) -> Option<Self> {
        let normalized = s.trim();
        if normalized.eq_ignore_ascii_case("neon") {
            Some(Self::Neon)
        } else if normalized.eq_ignore_ascii_case("spark") {
            Some(Self::Spark)
        } else if normalized.eq_ignore_ascii_case("wave") {
            Some(Self::Wave)
        } else if normalized.eq_ignore_ascii_case("tile") {
            Some(Self::Tile)
        } else if normalized.eq_ignore_ascii_case("pulse") {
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
        } else if normalized.eq_ignore_ascii_case("spectrum") {
            Some(Self::Spectrum)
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
        matches!(self, Self::Spark)
    }

    /// Exact palettes sampled from the Figma concept reference boards.
    pub const fn palette(self, system_light_taskbar: bool) -> ThemePalette {
        match self {
            // 01. Neon: dark charcoal glass, cyan #22D3EE + violet #A78BFA accents.
            Self::Neon => ThemePalette {
                bar_bg: Rgba::new(0x12, 0x14, 0x1C, 230),
                flyout_bg: Rgba::new(0x16, 0x1A, 0x26, 248),
                card_bg: Rgba::new(0x1C, 0x22, 0x30, 255),
                border: Rgba::new(0x38, 0x46, 0x68, 215),
                track_bg: Rgba::new(0x26, 0x2E, 0x44, 255),
                text_primary: Rgba::rgb(0xF0, 0xF6, 0xFF),
                text_muted: Rgba::rgb(0x93, 0xA3, 0xBF),
                load_low: Rgba::rgb(0x22, 0xD3, 0xEE),
                load_mid: Rgba::rgb(0xFB, 0xBF, 0x24),
                load_high: Rgba::rgb(0xFB, 0x71, 0x85),
                accent_primary: Rgba::rgb(0x22, 0xD3, 0xEE),
                accent_secondary: Rgba::rgb(0xA7, 0x8B, 0xFA),
                accent_tertiary: Rgba::rgb(0xF0, 0xAB, 0xFC),
                accent_quaternary: Rgba::rgb(0x34, 0xD3, 0x99),
                corner_radius_dip: 10.0,
                flyout_radius_dip: 18.0,
            },
            // 02. Spark: light Fluent capsule, near-black text, Microsoft accent colors.
            Self::Spark => ThemePalette {
                bar_bg: Rgba::new(0xF4, 0xF4, 0xF8, 218),
                flyout_bg: Rgba::new(0xF7, 0xF7, 0xFA, 248),
                card_bg: Rgba::rgb(0xFF, 0xFF, 0xFF),
                border: Rgba::new(0xD6, 0xD6, 0xDE, 230),
                track_bg: Rgba::new(0xE2, 0xE2, 0xEA, 255),
                text_primary: Rgba::rgb(0x1C, 0x1C, 0x1E),
                text_muted: Rgba::rgb(0x6B, 0x6B, 0x72),
                load_low: Rgba::rgb(0x28, 0xA7, 0x45),
                load_mid: Rgba::rgb(0xFF, 0x9F, 0x0A),
                load_high: Rgba::rgb(0xD7, 0x00, 0x15),
                accent_primary: Rgba::rgb(0x00, 0x78, 0xD4),
                accent_secondary: Rgba::rgb(0xAF, 0x52, 0xDE),
                accent_tertiary: Rgba::rgb(0x0A, 0x84, 0xFF),
                accent_quaternary: Rgba::rgb(0x30, 0xD1, 0x58),
                corner_radius_dip: 14.0,
                flyout_radius_dip: 18.0,
            },
            // 03. Wave: deep teal-navy fluid ribbon, cyan/violet flow accents.
            Self::Wave => ThemePalette {
                bar_bg: Rgba::new(0x0A, 0x12, 0x18, 236),
                flyout_bg: Rgba::new(0x0D, 0x18, 0x20, 248),
                card_bg: Rgba::new(0x12, 0x20, 0x2A, 255),
                border: Rgba::new(0x1E, 0x4A, 0x5C, 215),
                track_bg: Rgba::new(0x16, 0x33, 0x42, 255),
                text_primary: Rgba::rgb(0xF0, 0xFD, 0xFA),
                text_muted: Rgba::rgb(0x7F, 0xA8, 0xB0),
                load_low: Rgba::rgb(0x2D, 0xD4, 0xBF),
                load_mid: Rgba::rgb(0xFB, 0xBF, 0x24),
                load_high: Rgba::rgb(0xF8, 0x71, 0x71),
                accent_primary: Rgba::rgb(0x22, 0xD3, 0xEE),
                accent_secondary: Rgba::rgb(0xA7, 0x8B, 0xFA),
                accent_tertiary: Rgba::rgb(0x34, 0xD3, 0x99),
                accent_quaternary: Rgba::rgb(0xF4, 0x72, 0xB6),
                corner_radius_dip: 10.0,
                flyout_radius_dip: 16.0,
            },
            // 04. Tile: Windows 11 Mica/Fluent segmented tile, cool slate with blue/violet pills.
            Self::Tile => ThemePalette {
                bar_bg: Rgba::new(0x1C, 0x1E, 0x24, 232),
                flyout_bg: Rgba::new(0x22, 0x24, 0x2B, 246),
                card_bg: Rgba::new(0x2A, 0x2D, 0x35, 255),
                border: Rgba::new(0x40, 0x45, 0x52, 215),
                track_bg: Rgba::new(0x36, 0x3A, 0x44, 255),
                text_primary: Rgba::rgb(0xF2, 0xF4, 0xF8),
                text_muted: Rgba::rgb(0x9A, 0xA2, 0xB0),
                load_low: Rgba::rgb(0x4C, 0xC2, 0xFF),
                load_mid: Rgba::rgb(0xFB, 0xBF, 0x24),
                load_high: Rgba::rgb(0xFB, 0x71, 0x85),
                accent_primary: Rgba::rgb(0x60, 0xCD, 0xFF),
                accent_secondary: Rgba::rgb(0x9D, 0x8C, 0xFF),
                accent_tertiary: Rgba::rgb(0x22, 0xD3, 0xEE),
                accent_quaternary: Rgba::rgb(0x34, 0xD3, 0x99),
                corner_radius_dip: 8.0,
                flyout_radius_dip: 14.0,
            },
            // 05. Pulse: ok=#4ADE80, warn=#FACC15, crit=#F87171, accent=#60A5FA, card=#222429, track=#363A45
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
            // 11. Stacked Area: ok=#34D399, warn=#FBBF24, crit=#FB7185, accent=#A78BFA, user=#60A5FA, sys=#FB923C, io=#F472B6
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
            // 14. Spectrum: dark indigo analyzer with rainbow-ish band accents.
            Self::Spectrum => ThemePalette {
                bar_bg: Rgba::new(0x12, 0x0F, 0x24, 236),
                flyout_bg: Rgba::new(0x17, 0x13, 0x2E, 248),
                card_bg: Rgba::new(0x20, 0x1B, 0x3A, 255),
                border: Rgba::new(0x56, 0x4A, 0x8C, 215),
                track_bg: Rgba::new(0x2B, 0x24, 0x4D, 255),
                text_primary: Rgba::rgb(0xF5, 0xF3, 0xFF),
                text_muted: Rgba::rgb(0xA5, 0x9B, 0xD0),
                load_low: Rgba::rgb(0x34, 0xD3, 0x99),
                load_mid: Rgba::rgb(0xFB, 0xBF, 0x24),
                load_high: Rgba::rgb(0xFB, 0x71, 0x85),
                accent_primary: Rgba::rgb(0xA7, 0x8B, 0xFA),
                accent_secondary: Rgba::rgb(0x22, 0xD3, 0xEE),
                accent_tertiary: Rgba::rgb(0xF0, 0xAB, 0xFC),
                accent_quaternary: Rgba::rgb(0x34, 0xD3, 0x99),
                corner_radius_dip: 7.0,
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

/// User-facing visual overrides applied after a preset palette is selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StyleOptions {
    pub accent: Option<Rgba>,
    pub opacity_pct: u32,
    pub show_cpu: bool,
    pub show_ram: bool,
    pub show_disk: bool,
    /// v2.3: draw the adapter link-status dot on the strip (Pro feature,
    /// gated upstream — this flag is only set when licensed + configured).
    pub show_link: bool,
}

impl Default for StyleOptions {
    fn default() -> Self {
        Self {
            accent: None,
            opacity_pct: 100,
            show_cpu: true,
            show_ram: true,
            show_disk: true,
            show_link: false,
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
    /// Applies user accent/opacity overrides without mutating preset definitions.
    pub fn with_options(mut self, options: StyleOptions) -> Self {
        if let Some(accent) = options.accent {
            self.accent_primary = accent;
            self.accent_secondary = accent.lerp(self.accent_secondary, 0.35);
            self.accent_tertiary = accent.lerp(self.accent_tertiary, 0.35);
            self.accent_quaternary = accent.lerp(self.accent_quaternary, 0.35);
        }

        let opacity = options.opacity_pct.clamp(20, 100) * 255 / 100;
        if opacity < 255 {
            let scale =
                |color: Rgba| color.with_alpha(((u32::from(color.a) * opacity) / 255) as u8);
            self.bar_bg = scale(self.bar_bg);
            self.flyout_bg = scale(self.flyout_bg);
            self.card_bg = scale(self.card_bg);
            self.border = scale(self.border);
            self.track_bg = scale(self.track_bg);
        }
        self
    }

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
        assert_eq!(StyleTheme::ALL.len(), 15);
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
