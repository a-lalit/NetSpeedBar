#![deny(unsafe_op_in_unsafe_fn)]

use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::UI::Controls::{
    ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, NMTTDISPINFOW, TOOLTIPS_CLASSW,
    TTF_IDISHWND, TTF_SUBCLASS, TTM_ADDTOOLW, TTM_SETMAXTIPWIDTH, TTS_ALWAYSTIP, TTS_NOPREFIX,
    TTTOOLINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateMenu, CreatePopupMenu, CreateWindowExW, DestroyMenu, DestroyWindow,
    GetCursorPos, HMENU, MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED,
    PostMessageW, SendMessageW, SetForegroundWindow, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TrackPopupMenuEx, WINDOW_STYLE, WM_NULL, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, PWSTR, w};

use crate::config::{AppConfig, ConfigAdapter};
use crate::format::{UnitMode, format_speed, format_total_bytes};
use crate::layout::TaskbarAnchor;
use crate::rate::{AdapterInfo, AdapterRate};
use crate::resources::{DisplayMode, ResourceSnapshot, SessionStats, format_gb_pair, format_pct};
use crate::theme::StyleTheme;

const CMD_TOGGLE_FLYOUT: u32 = 1000;
const CMD_UNITS_BYTES: u32 = 1001;
const CMD_UNITS_BITS: u32 = 1002;
const CMD_LAYOUT_TWO_LINE: u32 = 1003;
const CMD_LAYOUT_SINGLE_LINE: u32 = 1004;
const CMD_AUTOSTART: u32 = 1005;
const CMD_RELOAD_CONFIG: u32 = 1006;
const CMD_EXIT: u32 = 1007;
const CMD_RESET_SESSION: u32 = 1008;
const CMD_ANIMATE: u32 = 1009;

const CMD_REFRESH_1S: u32 = 1300;
const CMD_REFRESH_2S: u32 = 1301;
const CMD_REFRESH_5S: u32 = 1302;

const CMD_SHOW_CPU: u32 = 1400;
const CMD_SHOW_RAM: u32 = 1401;
const CMD_SHOW_DISK: u32 = 1402;

const CMD_MODE_RESOURCE: u32 = 1050;
const CMD_MODE_NET_ONLY: u32 = 1051;
const CMD_MODE_COMPACT: u32 = 1052;
const CMD_MODE_CARD: u32 = 1053;

const CMD_OFFSET_0: u32 = 1100;
const CMD_OFFSET_8: u32 = 1101;
const CMD_OFFSET_16: u32 = 1102;
const CMD_OFFSET_24: u32 = 1103;
const CMD_OFFSET_32: u32 = 1104;

const CMD_STYLE_BASE: u32 = 1200;
const CMD_ADAPTER_AUTO: u32 = 2000;
const CMD_ADAPTER_BASE: u32 = 2001;

const CMD_ANCHOR_BASE: u32 = 1500;

// v2.3 command IDs.
const CMD_MONITOR_BASE: u32 = 2100;
const CMD_QUOTA_TOGGLE: u32 = 1700;
const CMD_LINK_TOGGLE: u32 = 1701;
const CMD_ALERT_TOGGLE: u32 = 1702;
const CMD_LATENCY_TOGGLE: u32 = 1703;
const CMD_OPEN_LICENSE_DIR: u32 = 1800;

pub enum MenuAction {
    ToggleFlyout,
    SetStyle(StyleTheme),
    SetDisplayMode(DisplayMode),
    SetAnchor(TaskbarAnchor),
    SetUnits(UnitMode),
    SetTwoLines(bool),
    SetOffset(i32),
    SetAdapter(ConfigAdapter),
    ToggleAutostart,
    ReloadConfig,
    ResetSessionStats,
    SetRefreshMs(u32),
    ToggleAnimate,
    ToggleShowCpu,
    ToggleShowRam,
    ToggleShowDisk,
    SetMonitorIndex(u32),
    ToggleQuota,
    ToggleLinkStatus,
    ToggleAlerts,
    ToggleLatency,
    OpenLicenseDir,
    Exit,
}

struct MenuGuard(HMENU);

impl Drop for MenuGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` is an owned popup/submenu HMENU not yet destroyed.
            let _ = unsafe { DestroyMenu(self.0) };
        }
    }
}

fn to_wide_z(s: &str) -> Vec<u16> {
    let mut buf: Vec<u16> = s.encode_utf16().collect();
    buf.push(0);
    buf
}

pub fn show_context_menu(
    hwnd: HWND,
    cfg: &AppConfig,
    adapters: &[AdapterInfo],
    autostart_on: bool,
    taskbar_count: usize,
    pro: bool,
) -> Option<MenuAction> {
    // SAFETY: Creating main popup menu; owned by MenuGuard unless destroyed.
    let Ok(menu_handle) = (unsafe { CreatePopupMenu() }) else {
        return None;
    };
    let main_menu = MenuGuard(menu_handle);

    // SAFETY: Creating Theme Style submenu.
    let Ok(style_handle) = (unsafe { CreateMenu() }) else {
        return None;
    };
    let style_menu = MenuGuard(style_handle);
    for (idx, theme) in StyleTheme::ALL.iter().enumerate() {
        let flag = if cfg.style == *theme {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };
        // Pro styles are badged when the license is Free.
        let label = if !pro && !theme.is_free() {
            format!("{} — Pro", theme.display_name())
        } else {
            String::from(theme.display_name())
        };
        let wide = to_wide_z(&label);
        // SAFETY: Appending style option with valid null-terminated UTF-16 label.
        let _ = unsafe {
            AppendMenuW(
                style_menu.0,
                MF_STRING | flag,
                (CMD_STYLE_BASE + idx as u32) as usize,
                PCWSTR(wide.as_ptr()),
            )
        };
    }

    // SAFETY: Creating Display Mode submenu.
    let Ok(mode_handle) = (unsafe { CreateMenu() }) else {
        return None;
    };
    let mode_menu = MenuGuard(mode_handle);
    for (cmd_id, mode) in [
        (CMD_MODE_RESOURCE, DisplayMode::ResourceMonitor),
        (CMD_MODE_NET_ONLY, DisplayMode::NetSpeedOnly),
        (CMD_MODE_COMPACT, DisplayMode::CompactPill),
        (CMD_MODE_CARD, DisplayMode::CompactCard),
    ] {
        let flag = if cfg.display_mode == mode {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };
        let wide = to_wide_z(mode.display_name());
        // SAFETY: Appending display mode radio item to owned `mode_menu`.
        let _ = unsafe {
            AppendMenuW(
                mode_menu.0,
                MF_STRING | flag,
                cmd_id as usize,
                PCWSTR(wide.as_ptr()),
            )
        };
    }

    // SAFETY: Creating Taskbar Position (anchor) submenu.
    let Ok(anchor_handle) = (unsafe { CreateMenu() }) else {
        return None;
    };
    let anchor_menu = MenuGuard(anchor_handle);
    for (idx, anchor) in TaskbarAnchor::ALL.iter().enumerate() {
        let flag = if cfg.position == *anchor {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };
        let wide = to_wide_z(anchor.display_name());
        // SAFETY: Appending anchor option with valid null-terminated UTF-16 label.
        let _ = unsafe {
            AppendMenuW(
                anchor_menu.0,
                MF_STRING | flag,
                (CMD_ANCHOR_BASE + idx as u32) as usize,
                PCWSTR(wide.as_ptr()),
            )
        };
    }

    // SAFETY: Creating Units submenu.
    let Ok(units_handle) = (unsafe { CreateMenu() }) else {
        return None;
    };
    let units_menu = MenuGuard(units_handle);

    // SAFETY: Creating Layout submenu.
    let Ok(layout_handle) = (unsafe { CreateMenu() }) else {
        return None;
    };
    let layout_menu = MenuGuard(layout_handle);

    // SAFETY: Creating Adapter submenu.
    let Ok(adapter_handle) = (unsafe { CreateMenu() }) else {
        return None;
    };
    let adapter_menu = MenuGuard(adapter_handle);

    let bytes_flag = if cfg.units == UnitMode::Bytes {
        MF_CHECKED
    } else {
        MF_UNCHECKED
    };
    let bits_flag = if cfg.units == UnitMode::Bits {
        MF_CHECKED
    } else {
        MF_UNCHECKED
    };
    // SAFETY: Appending Units radio items to owned `units_menu`.
    unsafe {
        let _ = AppendMenuW(
            units_menu.0,
            MF_STRING | bytes_flag,
            CMD_UNITS_BYTES as usize,
            w!("Bytes/s (KB/s, MB/s)"),
        );
        let _ = AppendMenuW(
            units_menu.0,
            MF_STRING | bits_flag,
            CMD_UNITS_BITS as usize,
            w!("Bits/s (Kbps, Mbps)"),
        );
    }

    let two_flag = if cfg.two_lines {
        MF_CHECKED
    } else {
        MF_UNCHECKED
    };
    let one_flag = if cfg.two_lines {
        MF_UNCHECKED
    } else {
        MF_CHECKED
    };
    // SAFETY: Appending Layout radio items to owned `layout_menu`.
    unsafe {
        let _ = AppendMenuW(
            layout_menu.0,
            MF_STRING | two_flag,
            CMD_LAYOUT_TWO_LINE as usize,
            w!("Two lines"),
        );
        let _ = AppendMenuW(
            layout_menu.0,
            MF_STRING | one_flag,
            CMD_LAYOUT_SINGLE_LINE as usize,
            w!("One line"),
        );
    }

    let auto_flag = if cfg.adapter == ConfigAdapter::Auto {
        MF_CHECKED
    } else {
        MF_UNCHECKED
    };
    // SAFETY: Appending Auto option to `adapter_menu`.
    let _ = unsafe {
        AppendMenuW(
            adapter_menu.0,
            MF_STRING | auto_flag,
            CMD_ADAPTER_AUTO as usize,
            w!("Auto (Physical)"),
        )
    };

    let mut adapter_ids: Vec<(u32, u64)> = Vec::new();
    for (i, a) in adapters.iter().enumerate() {
        if !a.is_hardware && !a.oper_status_up {
            continue;
        }
        let cmd_id = CMD_ADAPTER_BASE + i as u32;
        adapter_ids.push((cmd_id, a.luid));
        let checked = match &cfg.adapter {
            ConfigAdapter::Luid(luid) => *luid == a.luid,
            ConfigAdapter::Index(idx) => *idx == a.index,
            ConfigAdapter::Name(name) => name == &a.name,
            ConfigAdapter::Auto => false,
        };
        let checked_flag = if checked { MF_CHECKED } else { MF_UNCHECKED };
        let status_label = if a.oper_status_up { "up" } else { "down" };
        let label = format!("[{}] {} ({})", a.index, a.name, status_label);
        let wide = to_wide_z(&label);
        // SAFETY: Valid menu handle and null-terminated UTF-16 label.
        let _ = unsafe {
            AppendMenuW(
                adapter_menu.0,
                MF_STRING | checked_flag,
                cmd_id as usize,
                PCWSTR(wide.as_ptr()),
            )
        };
    }

    // SAFETY: Creating Tray Offset submenu.
    let Ok(offset_handle) = (unsafe { CreateMenu() }) else {
        return None;
    };
    let offset_menu = MenuGuard(offset_handle);

    let offset_items = [
        (CMD_OFFSET_0, 0, w!("0 px")),
        (CMD_OFFSET_8, 8, w!("8 px (Default)")),
        (CMD_OFFSET_16, 16, w!("16 px")),
        (CMD_OFFSET_24, 24, w!("24 px")),
        (CMD_OFFSET_32, 32, w!("32 px")),
    ];
    for (cmd_id, val, label) in offset_items {
        let flag = if cfg.offset_dip == val {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };
        // SAFETY: Appending Offset preset to owned `offset_menu`.
        let _ = unsafe { AppendMenuW(offset_menu.0, MF_STRING | flag, cmd_id as usize, label) };
    }

    // SAFETY: Creating Refresh Interval submenu.
    let Ok(refresh_handle) = (unsafe { CreateMenu() }) else {
        return None;
    };
    let refresh_menu = MenuGuard(refresh_handle);
    for (cmd_id, ms, label) in [
        (CMD_REFRESH_1S, 1000u32, w!("1 second")),
        (CMD_REFRESH_2S, 2000u32, w!("2 seconds (low power)")),
        (CMD_REFRESH_5S, 5000u32, w!("5 seconds (lowest power)")),
    ] {
        let flag = if cfg.refresh_ms == ms {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };
        // SAFETY: Appending refresh preset to owned `refresh_menu`.
        let _ = unsafe { AppendMenuW(refresh_menu.0, MF_STRING | flag, cmd_id as usize, label) };
    }

    // SAFETY: Creating Metrics visibility submenu.
    let Ok(metrics_handle) = (unsafe { CreateMenu() }) else {
        return None;
    };
    let metrics_menu = MenuGuard(metrics_handle);
    for (cmd_id, label, checked) in [
        (CMD_SHOW_CPU, w!("CPU"), cfg.show_cpu),
        (CMD_SHOW_RAM, w!("RAM"), cfg.show_ram),
        (CMD_SHOW_DISK, w!("Disk"), cfg.show_disk),
    ] {
        let flag = if checked { MF_CHECKED } else { MF_UNCHECKED };
        // SAFETY: Appending metric visibility toggle to owned `metrics_menu`.
        let _ = unsafe { AppendMenuW(metrics_menu.0, MF_STRING | flag, cmd_id as usize, label) };
    }

    // SAFETY: Creating Monitor (taskbar) submenu — v2.3 multi-monitor (Pro for index > 0).
    let Ok(monitor_handle) = (unsafe { CreateMenu() }) else {
        return None;
    };
    let monitor_menu = MenuGuard(monitor_handle);
    let monitor_count = taskbar_count.clamp(1, 16);
    for idx in 0..monitor_count {
        let flag = if idx == cfg.monitor_index as usize {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };
        let mut label = if idx == 0 {
            String::from("Primary (Auto)")
        } else {
            format!("Monitor {idx}")
        };
        if !pro && idx > 0 {
            label.push_str(" — Pro");
        }
        let wide = to_wide_z(&label);
        // SAFETY: Appending monitor option with valid null-terminated UTF-16 label.
        let _ = unsafe {
            AppendMenuW(
                monitor_menu.0,
                MF_STRING | flag,
                (CMD_MONITOR_BASE + idx as u32) as usize,
                PCWSTR(wide.as_ptr()),
            )
        };
    }

    // SAFETY: Creating Pro Features submenu (v2.3 gated toggles + license info).
    let Ok(pro_handle) = (unsafe { CreateMenu() }) else {
        return None;
    };
    let pro_menu = MenuGuard(pro_handle);
    for (cmd_id, label, checked) in [
        (CMD_QUOTA_TOGGLE, w!("Data usage quota"), cfg.quota_enabled),
        (
            CMD_LINK_TOGGLE,
            w!("Adapter link status"),
            cfg.show_link_status,
        ),
        (
            CMD_ALERT_TOGGLE,
            w!("Speed & link alerts"),
            cfg.alert_enabled,
        ),
        (CMD_LATENCY_TOGGLE, w!("Latency probe"), cfg.latency_enabled),
    ] {
        let flag = if checked { MF_CHECKED } else { MF_UNCHECKED };
        // SAFETY: Appending Pro feature toggle to owned `pro_menu`.
        let _ = unsafe { AppendMenuW(pro_menu.0, MF_STRING | flag, cmd_id as usize, label) };
    }
    // SAFETY: Separator + disabled license status + folder shortcut.
    unsafe {
        let _ = AppendMenuW(pro_menu.0, MF_SEPARATOR, 0, PCWSTR::null());
        let tier_label = if pro {
            w!("License: Pro")
        } else {
            w!("License: Free")
        };
        let _ = AppendMenuW(pro_menu.0, MF_STRING | MF_GRAYED, 0, tier_label);
        let _ = AppendMenuW(
            pro_menu.0,
            MF_STRING,
            CMD_OPEN_LICENSE_DIR as usize,
            w!("License folder…"),
        );
    }

    let autostart_flag = if autostart_on {
        MF_CHECKED
    } else {
        MF_UNCHECKED
    };
    let animate_flag = if cfg.animate {
        MF_CHECKED
    } else {
        MF_UNCHECKED
    };

    // SAFETY: Attaching submenus and top-level items to `main_menu`; ownership of submenus transfers on AppendMenuW.
    unsafe {
        let _ = AppendMenuW(
            main_menu.0,
            MF_STRING,
            CMD_TOGGLE_FLYOUT as usize,
            w!("Open Resource Monitor"),
        );
        let _ = AppendMenuW(main_menu.0, MF_SEPARATOR, 0, PCWSTR::null());

        let _ = AppendMenuW(
            main_menu.0,
            MF_POPUP,
            style_menu.0.0 as usize,
            w!("Theme Style"),
        );
        std::mem::forget(style_menu);

        let _ = AppendMenuW(
            main_menu.0,
            MF_POPUP,
            mode_menu.0.0 as usize,
            w!("Display Mode"),
        );
        std::mem::forget(mode_menu);

        let _ = AppendMenuW(
            main_menu.0,
            MF_POPUP,
            anchor_menu.0.0 as usize,
            w!("Taskbar Position"),
        );
        std::mem::forget(anchor_menu);

        let _ = AppendMenuW(main_menu.0, MF_POPUP, units_menu.0.0 as usize, w!("Units"));
        std::mem::forget(units_menu);

        let _ = AppendMenuW(
            main_menu.0,
            MF_POPUP,
            layout_menu.0.0 as usize,
            w!("Layout"),
        );
        std::mem::forget(layout_menu);

        let _ = AppendMenuW(
            main_menu.0,
            MF_POPUP,
            offset_menu.0.0 as usize,
            w!("Tray Offset"),
        );
        std::mem::forget(offset_menu);

        let _ = AppendMenuW(
            main_menu.0,
            MF_POPUP,
            adapter_menu.0.0 as usize,
            w!("Adapter"),
        );
        std::mem::forget(adapter_menu);

        let _ = AppendMenuW(
            main_menu.0,
            MF_POPUP,
            refresh_menu.0.0 as usize,
            w!("Refresh Interval"),
        );
        std::mem::forget(refresh_menu);

        let _ = AppendMenuW(
            main_menu.0,
            MF_POPUP,
            metrics_menu.0.0 as usize,
            w!("Metrics"),
        );
        std::mem::forget(metrics_menu);

        let _ = AppendMenuW(
            main_menu.0,
            MF_POPUP,
            monitor_menu.0.0 as usize,
            w!("Monitor"),
        );
        std::mem::forget(monitor_menu);

        let _ = AppendMenuW(
            main_menu.0,
            MF_POPUP,
            pro_menu.0.0 as usize,
            w!("Pro Features"),
        );
        std::mem::forget(pro_menu);

        let _ = AppendMenuW(main_menu.0, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(
            main_menu.0,
            MF_STRING | autostart_flag,
            CMD_AUTOSTART as usize,
            w!("Start with Windows"),
        );
        let _ = AppendMenuW(
            main_menu.0,
            MF_STRING | animate_flag,
            CMD_ANIMATE as usize,
            w!("Animate history"),
        );
        let _ = AppendMenuW(
            main_menu.0,
            MF_STRING,
            CMD_RESET_SESSION as usize,
            w!("Reset session stats"),
        );
        let _ = AppendMenuW(
            main_menu.0,
            MF_STRING,
            CMD_RELOAD_CONFIG as usize,
            w!("Reload config"),
        );
        let _ = AppendMenuW(main_menu.0, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(main_menu.0, MF_STRING, CMD_EXIT as usize, w!("Exit"));
    }

    let mut pt = POINT::default();
    // SAFETY: Reading cursor screen position for popup menu placement.
    let _ = unsafe { GetCursorPos(&mut pt) };

    // SAFETY: Required by Win32 so TrackPopupMenuEx dismisses cleanly when clicking outside.
    let _ = unsafe { SetForegroundWindow(hwnd) };
    // SAFETY: Displaying modal popup menu and returning selected command ID directly.
    let selected = unsafe {
        TrackPopupMenuEx(
            main_menu.0,
            (TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY).0,
            pt.x,
            pt.y,
            hwnd,
            None,
        )
    };
    // SAFETY: Standard Win32 post-menu WM_NULL so the window exits menu loop cleanly.
    let _ = unsafe { PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0)) };

    let cmd = selected.0 as u32;
    if cmd >= CMD_STYLE_BASE && cmd < CMD_STYLE_BASE + StyleTheme::ALL.len() as u32 {
        let idx = (cmd - CMD_STYLE_BASE) as usize;
        return Some(MenuAction::SetStyle(StyleTheme::ALL[idx]));
    }

    match cmd {
        0 => None,
        CMD_TOGGLE_FLYOUT => Some(MenuAction::ToggleFlyout),
        CMD_MODE_RESOURCE => Some(MenuAction::SetDisplayMode(DisplayMode::ResourceMonitor)),
        CMD_MODE_NET_ONLY => Some(MenuAction::SetDisplayMode(DisplayMode::NetSpeedOnly)),
        CMD_MODE_COMPACT => Some(MenuAction::SetDisplayMode(DisplayMode::CompactPill)),
        CMD_MODE_CARD => Some(MenuAction::SetDisplayMode(DisplayMode::CompactCard)),
        CMD_UNITS_BYTES => Some(MenuAction::SetUnits(UnitMode::Bytes)),
        CMD_UNITS_BITS => Some(MenuAction::SetUnits(UnitMode::Bits)),
        CMD_LAYOUT_TWO_LINE => Some(MenuAction::SetTwoLines(true)),
        CMD_LAYOUT_SINGLE_LINE => Some(MenuAction::SetTwoLines(false)),
        CMD_OFFSET_0 => Some(MenuAction::SetOffset(0)),
        CMD_OFFSET_8 => Some(MenuAction::SetOffset(8)),
        CMD_OFFSET_16 => Some(MenuAction::SetOffset(16)),
        CMD_OFFSET_24 => Some(MenuAction::SetOffset(24)),
        CMD_OFFSET_32 => Some(MenuAction::SetOffset(32)),
        CMD_REFRESH_1S => Some(MenuAction::SetRefreshMs(1000)),
        CMD_REFRESH_2S => Some(MenuAction::SetRefreshMs(2000)),
        CMD_REFRESH_5S => Some(MenuAction::SetRefreshMs(5000)),
        CMD_ANIMATE => Some(MenuAction::ToggleAnimate),
        CMD_SHOW_CPU => Some(MenuAction::ToggleShowCpu),
        CMD_SHOW_RAM => Some(MenuAction::ToggleShowRam),
        CMD_SHOW_DISK => Some(MenuAction::ToggleShowDisk),
        CMD_QUOTA_TOGGLE => Some(MenuAction::ToggleQuota),
        CMD_LINK_TOGGLE => Some(MenuAction::ToggleLinkStatus),
        CMD_ALERT_TOGGLE => Some(MenuAction::ToggleAlerts),
        CMD_LATENCY_TOGGLE => Some(MenuAction::ToggleLatency),
        CMD_OPEN_LICENSE_DIR => Some(MenuAction::OpenLicenseDir),
        CMD_RESET_SESSION => Some(MenuAction::ResetSessionStats),
        CMD_AUTOSTART => Some(MenuAction::ToggleAutostart),
        CMD_RELOAD_CONFIG => Some(MenuAction::ReloadConfig),
        CMD_EXIT => Some(MenuAction::Exit),
        CMD_ADAPTER_AUTO => Some(MenuAction::SetAdapter(ConfigAdapter::Auto)),
        other => {
            if (CMD_MONITOR_BASE..CMD_MONITOR_BASE + 16).contains(&other) {
                Some(MenuAction::SetMonitorIndex(other - CMD_MONITOR_BASE))
            } else if other >= CMD_ANCHOR_BASE
                && other < CMD_ANCHOR_BASE + TaskbarAnchor::ALL.len() as u32
            {
                let idx = (other - CMD_ANCHOR_BASE) as usize;
                Some(MenuAction::SetAnchor(TaskbarAnchor::ALL[idx]))
            } else {
                adapter_ids
                    .iter()
                    .find(|&&(id, _)| id == other)
                    .map(|&(_, luid)| MenuAction::SetAdapter(ConfigAdapter::Luid(luid)))
            }
        }
    }
}

pub struct TooltipWindow {
    hwnd: HWND,
    wide_buf: [u16; 320],
}

impl TooltipWindow {
    pub fn new(parent_hwnd: HWND) -> Option<Self> {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES,
        };
        // SAFETY: Registering standard Win32 tooltip common control class.
        let _ = unsafe { InitCommonControlsEx(&icc) };

        // SAFETY: Creating standard topmost tooltip window owned by `parent_hwnd`.
        let tt_hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST,
                TOOLTIPS_CLASSW,
                PCWSTR::null(),
                WS_POPUP | WINDOW_STYLE(TTS_ALWAYSTIP | TTS_NOPREFIX),
                0,
                0,
                0,
                0,
                Some(parent_hwnd),
                None,
                None,
                None,
            )
        }
        .ok()?;

        let mut ti = TTTOOLINFOW {
            cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
            uFlags: TTF_SUBCLASS | TTF_IDISHWND,
            hwnd: parent_hwnd,
            uId: parent_hwnd.0 as usize,
            lpszText: PWSTR((-1isize) as *mut u16),
            ..Default::default()
        };

        // SAFETY: Registering callback tooltip tool and enabling multiline width (420 px).
        unsafe {
            let _ = SendMessageW(
                tt_hwnd,
                TTM_ADDTOOLW,
                Some(WPARAM(0)),
                Some(LPARAM(
                    std::ptr::from_mut::<TTTOOLINFOW>(&mut ti).cast::<isize>() as isize,
                )),
            );
            let _ = SendMessageW(
                tt_hwnd,
                TTM_SETMAXTIPWIDTH,
                Some(WPARAM(0)),
                Some(LPARAM(420)),
            );
        }

        Some(Self {
            hwnd: tt_hwnd,
            wide_buf: [0; 320],
        })
    }

    pub fn populate_dispinfo(
        &mut self,
        disp_info: &mut NMTTDISPINFOW,
        adapters: &[AdapterInfo],
        rates: &[AdapterRate],
        snap: &ResourceSnapshot,
        session: &SessionStats,
        style: StyleTheme,
    ) {
        let up_tot = format_total_bytes(snap.net_total_out_bytes);
        let dn_tot = format_total_bytes(snap.net_total_in_bytes);
        let cpu_s = format_pct(snap.cpu_pct);
        let ram_s = format_pct(snap.memory.used_pct);
        let ram_gb = format_gb_pair(snap.memory.used_bytes, snap.memory.total_bytes);
        let dsk_s = format_pct(snap.disk.activity_pct);

        let mut text = String::with_capacity(200);
        text.push_str("NetSpeedBar v2 [");
        text.push_str(style.display_name());
        text.push_str("] — Click for Resource Monitor\r\nCPU: ");
        text.push_str(cpu_s.as_str());
        text.push_str("  |  RAM: ");
        text.push_str(ram_s.as_str());
        text.push_str(" (");
        text.push_str(ram_gb.as_str());
        text.push_str(")  |  Disk: ");
        text.push_str(dsk_s.as_str());
        text.push_str("\r\nAdapter: ");
        if adapters.is_empty() {
            text.push_str("None");
        } else {
            for (i, a) in adapters.iter().enumerate() {
                if i > 0 {
                    text.push_str(", ");
                }
                text.push_str(&a.name);
                if let Some(rate) = rates.iter().find(|r| r.luid == a.luid)
                    && (rate.down_bps > 0.0 || rate.up_bps > 0.0)
                {
                    let dn = format_speed(rate.down_bps, UnitMode::Bytes);
                    let up = format_speed(rate.up_bps, UnitMode::Bytes);
                    text.push_str(" ↓");
                    text.push_str(dn.as_str());
                    text.push_str(" ↑");
                    text.push_str(up.as_str());
                }
            }
        }
        text.push_str("\r\nSession: ↓ ");
        text.push_str(dn_tot.as_str());
        text.push_str("  ↑ ");
        text.push_str(up_tot.as_str());

        let elapsed = if session.elapsed_secs >= 60.0 {
            format!(
                "{}m {}s",
                (session.elapsed_secs / 60.0) as u64,
                (session.elapsed_secs % 60.0) as u64
            )
        } else {
            format!("{}s", session.elapsed_secs as u64)
        };
        let avg_dn = format_speed(session.avg_down_bps, UnitMode::Bytes);
        let avg_up = format_speed(session.avg_up_bps, UnitMode::Bytes);
        let peak_dn = format_speed(session.peak_down_bps, UnitMode::Bytes);
        let peak_up = format_speed(session.peak_up_bps, UnitMode::Bytes);
        text.push_str("\r\nElapsed ");
        text.push_str(&elapsed);
        text.push_str("  avg ↓");
        text.push_str(avg_dn.as_str());
        text.push_str(" ↑");
        text.push_str(avg_up.as_str());
        text.push_str("  peak ↓");
        text.push_str(peak_dn.as_str());
        text.push_str(" ↑");
        text.push_str(peak_up.as_str());

        let mut len = 0usize;
        for ch in text.encode_utf16() {
            if len + 1 >= self.wide_buf.len() {
                break;
            }
            self.wide_buf[len] = ch;
            len += 1;
        }
        self.wide_buf[len] = 0;
        disp_info.lpszText = PWSTR(self.wide_buf.as_mut_ptr());
    }
}

impl Drop for TooltipWindow {
    fn drop(&mut self) {
        if !self.hwnd.0.is_null() {
            // SAFETY: Destroying owned tooltip HWND on teardown.
            let _ = unsafe { DestroyWindow(self.hwnd) };
        }
    }
}
