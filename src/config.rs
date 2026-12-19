#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use crate::error::Result;
use crate::format::UnitMode;
use crate::layout::TaskbarAnchor;
use crate::resources::DisplayMode;
use crate::theme::{Rgba, StyleOptions, StyleTheme};

pub const DEFAULT_OFFSET_DIP: i32 = 8;

fn parse_bool(val: &str) -> bool {
    matches!(
        val.to_ascii_lowercase().as_str(),
        "1" | "true" | "on" | "yes" | "enabled"
    )
}

fn strip_comment(line: &str) -> &str {
    let mut quote = None;
    for (idx, ch) in line.char_indices() {
        match (quote, ch) {
            (None, '"' | '\'') => quote = Some(ch),
            (Some(q), c) if c == q => quote = None,
            (None, '#') => return &line[..idx],
            _ => {}
        }
    }
    line
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigAdapter {
    Auto,
    Index(u32),
    Luid(u64),
    Name(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct AppConfig {
    pub units: UnitMode,
    pub two_lines: bool,
    pub position: TaskbarAnchor,
    pub adapter: ConfigAdapter,
    pub offset_dip: i32,
    pub smoothing: f64,
    pub style: StyleTheme,
    pub display_mode: DisplayMode,
    pub refresh_ms: u32,
    pub animate: bool,
    pub accent: Option<Rgba>,
    pub opacity_pct: u32,
    pub show_cpu: bool,
    pub show_ram: bool,
    pub show_disk: bool,
    pub monitor_index: u32,
    pub quota_enabled: bool,
    pub quota_warn_gb: f64,
    pub show_link_status: bool,
    pub alert_enabled: bool,
    pub alert_down_mbps: f64,
    pub alert_up_mbps: f64,
    pub alert_link_down_secs: u32,
    pub latency_enabled: bool,
    pub latency_target: String,
    pub latency_interval_ms: u32,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            units: UnitMode::Bytes,
            two_lines: true,
            position: TaskbarAnchor::NearTray,
            adapter: ConfigAdapter::Auto,
            offset_dip: DEFAULT_OFFSET_DIP,
            smoothing: 0.0,
            style: StyleTheme::Neon,
            display_mode: DisplayMode::ResourceMonitor,
            refresh_ms: 1000,
            animate: true,
            accent: None,
            opacity_pct: 100,
            show_cpu: true,
            show_ram: true,
            show_disk: true,
            monitor_index: 0,
            quota_enabled: false,
            quota_warn_gb: 0.0,
            show_link_status: true,
            alert_enabled: false,
            alert_down_mbps: 0.0,
            alert_up_mbps: 0.0,
            alert_link_down_secs: 30,
            latency_enabled: false,
            latency_target: String::from("1.1.1.1:443"),
            latency_interval_ms: 5000,
        }
    }
}

impl AppConfig {
    pub fn style_options(&self) -> StyleOptions {
        StyleOptions {
            accent: self.accent,
            opacity_pct: self.opacity_pct,
            show_cpu: self.show_cpu,
            show_ram: self.show_ram,
            show_disk: self.show_disk,
            show_link: self.show_link_status,
        }
    }

    pub fn parse(text: &str) -> Self {
        let mut cfg = Self::default();
        for raw_line in text.lines() {
            let line = strip_comment(raw_line).trim();
            if line.is_empty() {
                continue;
            }
            let Some((raw_key, raw_val)) = line.split_once('=') else {
                continue;
            };
            let key = raw_key.trim();
            let val = raw_val.trim().trim_matches('"').trim_matches('\'').trim();

            match key {
                "units" => {
                    if val.eq_ignore_ascii_case("bytes") {
                        cfg.units = UnitMode::Bytes;
                    } else if val.eq_ignore_ascii_case("bits") {
                        cfg.units = UnitMode::Bits;
                    }
                }
                "layout" => {
                    if val.eq_ignore_ascii_case("two_line") {
                        cfg.two_lines = true;
                    } else if val.eq_ignore_ascii_case("single_line") {
                        cfg.two_lines = false;
                    }
                }
                "position" | "taskbar_position" | "anchor" => {
                    if let Some(anchor) = TaskbarAnchor::from_key(val) {
                        cfg.position = anchor;
                    }
                }
                "adapter" => {
                    if val.eq_ignore_ascii_case("auto") {
                        cfg.adapter = ConfigAdapter::Auto;
                    } else if let Some(rest) = val.strip_prefix("luid:") {
                        let trimmed = rest.trim();
                        let parsed = if let Some(hex) = trimmed
                            .strip_prefix("0x")
                            .or_else(|| trimmed.strip_prefix("0X"))
                        {
                            u64::from_str_radix(hex, 16)
                        } else {
                            trimmed.parse::<u64>()
                        };
                        if let Ok(luid) = parsed {
                            cfg.adapter = ConfigAdapter::Luid(luid);
                        }
                    } else if let Some(rest) = val.strip_prefix("name:") {
                        let trimmed = rest.trim();
                        if !trimmed.is_empty() {
                            cfg.adapter = ConfigAdapter::Name(String::from(trimmed));
                        }
                    } else if let Some(rest) = val.strip_prefix("index:")
                        && let Ok(idx) = rest.trim().parse::<u32>()
                    {
                        cfg.adapter = ConfigAdapter::Index(idx);
                    }
                }
                "offset_dip" => {
                    if let Ok(offset) = val.parse::<i32>() {
                        cfg.offset_dip = offset.clamp(0, 200);
                    }
                }
                "smoothing" => {
                    if let Ok(alpha) = val.parse::<f64>()
                        && alpha.is_finite()
                    {
                        cfg.smoothing = alpha.clamp(0.0, 0.90);
                    }
                }
                "style" | "theme" => {
                    if let Some(style) = StyleTheme::from_key(val) {
                        cfg.style = style;
                    }
                }
                "display_mode" | "mode" => {
                    if let Some(mode) = DisplayMode::from_key(val) {
                        cfg.display_mode = mode;
                    }
                }
                "refresh_ms" | "refresh" => {
                    if let Ok(ms) = val.parse::<u32>() {
                        cfg.refresh_ms = ms.clamp(250, 10_000);
                    }
                }
                "animate" | "animation" => {
                    cfg.animate = parse_bool(val);
                }
                "accent" | "accent_color" => {
                    cfg.accent =
                        if val.eq_ignore_ascii_case("none") || val.eq_ignore_ascii_case("auto") {
                            None
                        } else {
                            Rgba::from_hex(val)
                        };
                }
                "opacity" | "opacity_pct" => {
                    if let Ok(pct) = val.parse::<u32>() {
                        cfg.opacity_pct = pct.clamp(20, 100);
                    }
                }
                "show_cpu" | "show_processor" => {
                    cfg.show_cpu = parse_bool(val);
                }
                "show_ram" | "show_memory" => {
                    cfg.show_ram = parse_bool(val);
                }
                "show_disk" => {
                    cfg.show_disk = parse_bool(val);
                }
                "monitor_index" | "monitor" | "taskbar_index" => {
                    if let Ok(idx) = val.parse::<u32>() {
                        cfg.monitor_index = idx.min(15);
                    }
                }
                "quota_enabled" | "quota" => {
                    cfg.quota_enabled = parse_bool(val);
                }
                "quota_warn_gb" | "quota_warn" => {
                    if let Ok(gb) = val.parse::<f64>()
                        && gb.is_finite()
                    {
                        cfg.quota_warn_gb = gb.clamp(0.0, 1_000_000.0);
                    }
                }
                "show_link_status" | "link_status" => {
                    cfg.show_link_status = parse_bool(val);
                }
                "alert_enabled" | "alerts" => {
                    cfg.alert_enabled = parse_bool(val);
                }
                "alert_down_mbps" | "alert_down" => {
                    if let Ok(mbps) = val.parse::<f64>()
                        && mbps.is_finite()
                    {
                        cfg.alert_down_mbps = mbps.clamp(0.0, 1_000_000.0);
                    }
                }
                "alert_up_mbps" | "alert_up" => {
                    if let Ok(mbps) = val.parse::<f64>()
                        && mbps.is_finite()
                    {
                        cfg.alert_up_mbps = mbps.clamp(0.0, 1_000_000.0);
                    }
                }
                "alert_link_down_secs" | "link_down_secs" => {
                    if let Ok(secs) = val.parse::<u32>() {
                        cfg.alert_link_down_secs = secs.clamp(5, 3600);
                    }
                }
                "latency_enabled" | "latency" => {
                    cfg.latency_enabled = parse_bool(val);
                }
                "latency_target" | "latency_host" => {
                    if !val.is_empty() && val.len() <= 64 {
                        cfg.latency_target = String::from(val);
                    }
                }
                "latency_interval_ms" | "latency_interval" => {
                    if let Ok(ms) = val.parse::<u32>() {
                        cfg.latency_interval_ms = ms.clamp(1000, 60_000);
                    }
                }
                _ => {}
            }
        }
        cfg
    }

    pub fn to_toml_string(&self) -> String {
        let units_str = match self.units {
            UnitMode::Bytes => "bytes",
            UnitMode::Bits => "bits",
        };
        let layout_str = if self.two_lines {
            "two_line"
        } else {
            "single_line"
        };
        let adapter_line = match &self.adapter {
            ConfigAdapter::Auto => String::from("auto"),
            ConfigAdapter::Index(idx) => format!("index:{idx}"),
            ConfigAdapter::Luid(luid) => format!("luid:0x{luid:016x}"),
            ConfigAdapter::Name(name) => format!("name:{name}"),
        };
        let style_str = self.style.as_key();
        let mode_str = self.display_mode.as_key();
        let position_str = self.position.as_key();
        let animate_str = if self.animate { "true" } else { "false" };
        let accent_str = self.accent.map_or_else(
            || String::from("none"),
            |c| format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b),
        );
        let show_cpu_str = if self.show_cpu { "true" } else { "false" };
        let show_ram_str = if self.show_ram { "true" } else { "false" };
        let show_disk_str = if self.show_disk { "true" } else { "false" };
        let quota_str = if self.quota_enabled { "true" } else { "false" };
        let link_str = if self.show_link_status {
            "true"
        } else {
            "false"
        };
        let alert_str = if self.alert_enabled { "true" } else { "false" };
        let latency_str = if self.latency_enabled {
            "true"
        } else {
            "false"
        };
        format!(
            "# NetSpeedBar v2 configuration\nunits = \"{units_str}\"\nlayout = \"{layout_str}\"\nposition = \"{position_str}\"\nadapter = \"{adapter_line}\"\noffset_dip = {}\nsmoothing = {:.2}\nstyle = \"{style_str}\"\ndisplay_mode = \"{mode_str}\"\nrefresh_ms = {}\nanimate = {animate_str}\naccent = \"{accent_str}\"\nopacity = {}\nshow_cpu = {show_cpu_str}\nshow_ram = {show_ram_str}\nshow_disk = {show_disk_str}\nmonitor_index = {}\nquota_enabled = {quota_str}\nquota_warn_gb = {:.1}\nshow_link_status = {link_str}\nalert_enabled = {alert_str}\nalert_down_mbps = {:.1}\nalert_up_mbps = {:.1}\nalert_link_down_secs = {}\nlatency_enabled = {latency_str}\nlatency_target = \"{}\"\nlatency_interval_ms = {}\n",
            self.offset_dip.clamp(0, 200),
            self.smoothing.clamp(0.0, 0.90),
            self.refresh_ms.clamp(250, 10_000),
            self.opacity_pct.clamp(20, 100),
            self.monitor_index.min(15),
            self.quota_warn_gb.clamp(0.0, 1_000_000.0),
            self.alert_down_mbps.clamp(0.0, 1_000_000.0),
            self.alert_up_mbps.clamp(0.0, 1_000_000.0),
            self.alert_link_down_secs.clamp(5, 3600),
            self.latency_target,
            self.latency_interval_ms.clamp(1000, 60_000),
        )
    }

    pub fn load_from_path(path: &Path) -> Self {
        let Ok(meta) = std::fs::metadata(path) else {
            return Self::default();
        };
        // Reject abnormally large files (> 64 KiB) to avoid unexpected memory spikes.
        if meta.len() > 65_536 {
            return Self::default();
        }
        let Ok(bytes) = std::fs::read(path) else {
            return Self::default();
        };
        let text = String::from_utf8_lossy(&bytes);
        Self::parse(&text)
    }

    pub fn save_atomic_to_path(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let tmp_path = path.with_extension("toml.tmp");
        let content = self.to_toml_string();
        std::fs::write(&tmp_path, content.as_bytes())?;
        // On Windows, std::fs::rename replaces an existing target atomically via MoveFileExW.
        std::fs::rename(&tmp_path, path)?;
        Ok(())
    }

    pub fn default_path() -> Option<PathBuf> {
        std::env::var_os("APPDATA")
            .map(|dir| PathBuf::from(dir).join("NetSpeedBar").join("config.toml"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_defaults_and_full_config() {
        let def = AppConfig::default();
        assert_eq!(def.units, UnitMode::Bytes);
        assert!(def.two_lines);
        assert_eq!(def.position, TaskbarAnchor::NearTray);
        assert_eq!(def.adapter, ConfigAdapter::Auto);
        assert_eq!(def.offset_dip, 8);
        assert_eq!(def.smoothing, 0.0);
        assert_eq!(def.style, StyleTheme::Neon);
        assert_eq!(def.display_mode, DisplayMode::ResourceMonitor);
        assert_eq!(def.refresh_ms, 1000);
        assert!(def.animate);
        assert_eq!(def.accent, None);
        assert_eq!(def.opacity_pct, 100);
        assert!(def.show_cpu);
        assert!(def.show_ram);
        assert!(def.show_disk);

        let parsed = AppConfig::parse(
            r##"
# NetSpeedBar config
units = "bits"
layout = "single_line"
position = "taskbar_center"
adapter = "index:5"
offset_dip = 16
smoothing = 0.25
style = "liquid_glass"
display_mode = "compact_pill"
refresh_ms = 2000
animate = false
accent = "#22D3EE"
opacity = 82
show_cpu = false
show_ram = true
show_disk = false
"##,
        );
        assert_eq!(parsed.units, UnitMode::Bits);
        assert!(!parsed.two_lines);
        assert_eq!(parsed.position, TaskbarAnchor::TaskbarCenter);
        assert_eq!(parsed.adapter, ConfigAdapter::Index(5));
        assert_eq!(parsed.offset_dip, 16);
        assert!((parsed.smoothing - 0.25).abs() < 1e-9);
        assert_eq!(parsed.style, StyleTheme::LiquidGlass);
        assert_eq!(parsed.display_mode, DisplayMode::CompactPill);
        assert_eq!(parsed.refresh_ms, 2000);
        assert!(!parsed.animate);
        assert_eq!(parsed.accent, Some(Rgba::rgb(0x22, 0xD3, 0xEE)));
        assert_eq!(parsed.opacity_pct, 82);
        assert!(!parsed.show_cpu);
        assert!(parsed.show_ram);
        assert!(!parsed.show_disk);
    }

    #[test]
    fn round_trip_preserves_values() {
        let cfg = AppConfig {
            units: UnitMode::Bits,
            two_lines: false,
            position: TaskbarAnchor::FloatingDesktop,
            adapter: ConfigAdapter::Index(12),
            offset_dip: 24,
            smoothing: 0.35,
            style: StyleTheme::Orbit,
            display_mode: DisplayMode::NetSpeedOnly,
            refresh_ms: 2000,
            animate: false,
            accent: Some(Rgba::rgb(0xA7, 0xF3, 0xD0)),
            opacity_pct: 76,
            show_cpu: false,
            show_ram: true,
            show_disk: false,
            ..AppConfig::default()
        };
        let serialized = cfg.to_toml_string();
        let reparsed = AppConfig::parse(&serialized);
        assert_eq!(reparsed.units, cfg.units);
        assert_eq!(reparsed.two_lines, cfg.two_lines);
        assert_eq!(reparsed.position, cfg.position);
        assert_eq!(reparsed.adapter, cfg.adapter);
        assert_eq!(reparsed.offset_dip, cfg.offset_dip);
        assert!((reparsed.smoothing - cfg.smoothing).abs() < 1e-6);
        assert_eq!(reparsed.style, cfg.style);
        assert_eq!(reparsed.display_mode, cfg.display_mode);
        assert_eq!(reparsed.refresh_ms, cfg.refresh_ms);
        assert_eq!(reparsed.animate, cfg.animate);
        assert_eq!(reparsed.accent, cfg.accent);
        assert_eq!(reparsed.opacity_pct, cfg.opacity_pct);
        assert_eq!(reparsed.show_cpu, cfg.show_cpu);
        assert_eq!(reparsed.show_ram, cfg.show_ram);
        assert_eq!(reparsed.show_disk, cfg.show_disk);
    }

    #[test]
    fn partial_unknown_and_out_of_range_clamped_safely() {
        let partial = AppConfig::parse(
            r#"
unknown_key = "hello"
units = "bits"
offset_dip = 9999
smoothing = 5.5
style = "invalid_theme"
"#,
        );
        assert_eq!(partial.units, UnitMode::Bits);
        assert!(partial.two_lines);
        assert_eq!(partial.adapter, ConfigAdapter::Auto);
        assert_eq!(partial.offset_dip, 200);
        assert!((partial.smoothing - 0.90).abs() < 1e-9);
        assert_eq!(partial.style, StyleTheme::Neon);

        let negative = AppConfig::parse("offset_dip = -50\nsmoothing = NaN\n");
        assert_eq!(negative.offset_dip, 0);
        assert_eq!(negative.smoothing, 0.0);
    }

    #[test]
    fn corrupt_and_binary_files_fall_back_to_defaults() {
        let tmp = std::env::temp_dir().join("netspeedbar_corrupt_cfg_test.toml");
        let _ = std::fs::write(&tmp, [0xFFu8, 0x00, 0xFE, 0x13, 0x37, b'\n']);
        let loaded = AppConfig::load_from_path(&tmp);
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(loaded, AppConfig::default());

        let missing = std::env::temp_dir().join("netspeedbar_nonexistent_cfg_12345.toml");
        assert_eq!(AppConfig::load_from_path(&missing), AppConfig::default());
    }

    #[test]
    fn atomic_save_writes_and_reloads() {
        let dir = std::env::temp_dir().join("netspeedbar_cfg_save_test");
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("config.toml");

        let cfg = AppConfig {
            units: UnitMode::Bits,
            two_lines: false,
            position: TaskbarAnchor::TaskbarRight,
            adapter: ConfigAdapter::Index(7),
            offset_dip: 14,
            smoothing: 0.2,
            style: StyleTheme::Neon,
            display_mode: DisplayMode::ResourceMonitor,
            refresh_ms: 1000,
            animate: true,
            accent: None,
            opacity_pct: 100,
            show_cpu: true,
            show_ram: true,
            show_disk: true,
            ..AppConfig::default()
        };
        assert!(cfg.save_atomic_to_path(&path).is_ok());
        let loaded = AppConfig::load_from_path(&path);
        assert_eq!(loaded, cfg);

        let cfg2 = AppConfig {
            units: UnitMode::Bytes,
            two_lines: true,
            position: TaskbarAnchor::TaskbarTop,
            adapter: ConfigAdapter::Luid(0x0006_0000_0100_0000),
            offset_dip: 10,
            smoothing: 0.0,
            style: StyleTheme::Terminal,
            display_mode: DisplayMode::CompactPill,
            refresh_ms: 5000,
            animate: false,
            accent: Some(Rgba::rgb(0x60, 0xA5, 0xFA)),
            opacity_pct: 64,
            show_cpu: false,
            show_ram: false,
            show_disk: true,
            ..AppConfig::default()
        };
        assert!(cfg2.save_atomic_to_path(&path).is_ok());
        let loaded2 = AppConfig::load_from_path(&path);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(loaded2, cfg2);
    }

    #[test]
    fn parse_luid_and_name_adapters() {
        let by_luid = AppConfig::parse("adapter = \"luid:0x0006000001000000\"\n");
        assert_eq!(by_luid.adapter, ConfigAdapter::Luid(0x0006_0000_0100_0000));

        let by_name = AppConfig::parse("adapter = \"name:Wi-Fi\"\n");
        assert_eq!(by_name.adapter, ConfigAdapter::Name(String::from("Wi-Fi")));
    }

    #[test]
    fn position_parses_all_anchors_and_unknown_falls_back() {
        for anchor in TaskbarAnchor::ALL {
            let text = format!("position = \"{}\"\n", anchor.as_key());
            assert_eq!(AppConfig::parse(&text).position, anchor);
        }
        // Aliases and case-insensitivity.
        assert_eq!(
            AppConfig::parse("position = \"Taskbar_Right\"\n").position,
            TaskbarAnchor::TaskbarRight
        );
        assert_eq!(
            AppConfig::parse("taskbar_position = \"floating_desktop\"\n").position,
            TaskbarAnchor::FloatingDesktop
        );
        // Unknown values keep the default.
        assert_eq!(
            AppConfig::parse("position = \"sideways\"\n").position,
            TaskbarAnchor::NearTray
        );
        // Legacy configs without the key keep the default.
        assert_eq!(AppConfig::parse("").position, TaskbarAnchor::NearTray);
    }

    #[test]
    fn v23_keys_parse_and_round_trip() {
        let cfg = AppConfig::parse(
            r#"
monitor_index = 2
quota_enabled = true
quota_warn_gb = 150.5
show_link_status = false
alert_enabled = true
alert_down_mbps = 10.5
alert_up_mbps = 5.25
alert_link_down_secs = 45
latency_enabled = true
latency_target = "192.168.1.1:80"
latency_interval_ms = 3000
"#,
        );
        assert_eq!(cfg.monitor_index, 2);
        assert!(cfg.quota_enabled);
        assert!((cfg.quota_warn_gb - 150.5).abs() < 1e-6);
        assert!(!cfg.show_link_status);
        assert!(cfg.alert_enabled);
        assert!((cfg.alert_down_mbps - 10.5).abs() < 1e-6);
        assert!((cfg.alert_up_mbps - 5.25).abs() < 1e-6);
        assert_eq!(cfg.alert_link_down_secs, 45);
        assert!(cfg.latency_enabled);
        assert_eq!(cfg.latency_target, "192.168.1.1:80");
        assert_eq!(cfg.latency_interval_ms, 3000);

        let reparsed = AppConfig::parse(&cfg.to_toml_string());
        assert_eq!(reparsed.monitor_index, cfg.monitor_index);
        assert_eq!(reparsed.quota_enabled, cfg.quota_enabled);
        assert_eq!(reparsed.show_link_status, cfg.show_link_status);
        assert_eq!(reparsed.alert_enabled, cfg.alert_enabled);
        assert_eq!(reparsed.latency_enabled, cfg.latency_enabled);
        assert_eq!(reparsed.latency_target, cfg.latency_target);

        // Out-of-range values clamp; unknown target lengths rejected.
        let clamped = AppConfig::parse(
            "monitor_index = 99\nalert_link_down_secs = 1\nlatency_interval_ms = 10\n",
        );
        assert_eq!(clamped.monitor_index, 15);
        assert_eq!(clamped.alert_link_down_secs, 5);
        assert_eq!(clamped.latency_interval_ms, 1000);
    }

    #[test]
    fn position_serializes_in_toml_output() {
        let cfg = AppConfig {
            position: TaskbarAnchor::TaskbarLeft,
            ..AppConfig::default()
        };
        let toml = cfg.to_toml_string();
        assert!(toml.contains("position = \"left\""), "{toml}");
        assert_eq!(AppConfig::parse(&toml).position, TaskbarAnchor::TaskbarLeft);
    }
}
