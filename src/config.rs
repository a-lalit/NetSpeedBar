#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use crate::error::Result;
use crate::format::UnitMode;
use crate::resources::DisplayMode;
use crate::theme::StyleTheme;

pub const DEFAULT_OFFSET_DIP: i32 = 8;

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
    pub adapter: ConfigAdapter,
    pub offset_dip: i32,
    pub smoothing: f64,
    pub style: StyleTheme,
    pub display_mode: DisplayMode,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            units: UnitMode::Bytes,
            two_lines: true,
            adapter: ConfigAdapter::Auto,
            offset_dip: DEFAULT_OFFSET_DIP,
            smoothing: 0.0,
            style: StyleTheme::Pulse,
            display_mode: DisplayMode::ResourceMonitor,
        }
    }
}

impl AppConfig {
    pub fn parse(text: &str) -> Self {
        let mut cfg = Self::default();
        for raw_line in text.lines() {
            let line = raw_line.split('#').next().unwrap_or("").trim();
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
        format!(
            "# NetSpeedBar v2 configuration\nunits = \"{units_str}\"\nlayout = \"{layout_str}\"\nadapter = \"{adapter_line}\"\noffset_dip = {}\nsmoothing = {:.2}\nstyle = \"{style_str}\"\ndisplay_mode = \"{mode_str}\"\n",
            self.offset_dip.clamp(0, 200),
            self.smoothing.clamp(0.0, 0.90),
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
        assert_eq!(def.adapter, ConfigAdapter::Auto);
        assert_eq!(def.offset_dip, 8);
        assert_eq!(def.smoothing, 0.0);
        assert_eq!(def.style, StyleTheme::Pulse);
        assert_eq!(def.display_mode, DisplayMode::ResourceMonitor);

        let parsed = AppConfig::parse(
            r#"
# NetSpeedBar config
units = "bits"
layout = "single_line"
adapter = "index:5"
offset_dip = 16
smoothing = 0.25
style = "liquid_glass"
display_mode = "compact_pill"
"#,
        );
        assert_eq!(parsed.units, UnitMode::Bits);
        assert!(!parsed.two_lines);
        assert_eq!(parsed.adapter, ConfigAdapter::Index(5));
        assert_eq!(parsed.offset_dip, 16);
        assert!((parsed.smoothing - 0.25).abs() < 1e-9);
        assert_eq!(parsed.style, StyleTheme::LiquidGlass);
        assert_eq!(parsed.display_mode, DisplayMode::CompactPill);
    }

    #[test]
    fn round_trip_preserves_values() {
        let cfg = AppConfig {
            units: UnitMode::Bits,
            two_lines: false,
            adapter: ConfigAdapter::Index(12),
            offset_dip: 24,
            smoothing: 0.35,
            style: StyleTheme::Orbit,
            display_mode: DisplayMode::NetSpeedOnly,
        };
        let serialized = cfg.to_toml_string();
        let reparsed = AppConfig::parse(&serialized);
        assert_eq!(reparsed.units, cfg.units);
        assert_eq!(reparsed.two_lines, cfg.two_lines);
        assert_eq!(reparsed.adapter, cfg.adapter);
        assert_eq!(reparsed.offset_dip, cfg.offset_dip);
        assert!((reparsed.smoothing - cfg.smoothing).abs() < 1e-6);
        assert_eq!(reparsed.style, cfg.style);
        assert_eq!(reparsed.display_mode, cfg.display_mode);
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
        assert_eq!(partial.style, StyleTheme::Pulse);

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
            adapter: ConfigAdapter::Index(7),
            offset_dip: 14,
            smoothing: 0.2,
            style: StyleTheme::Bento,
            display_mode: DisplayMode::ResourceMonitor,
        };
        assert!(cfg.save_atomic_to_path(&path).is_ok());
        let loaded = AppConfig::load_from_path(&path);
        assert_eq!(loaded, cfg);

        let cfg2 = AppConfig {
            units: UnitMode::Bytes,
            two_lines: true,
            adapter: ConfigAdapter::Luid(0x0006_0000_0100_0000),
            offset_dip: 10,
            smoothing: 0.0,
            style: StyleTheme::Terminal,
            display_mode: DisplayMode::CompactPill,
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
}
