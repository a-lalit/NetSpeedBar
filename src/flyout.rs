#![deny(unsafe_op_in_unsafe_fn)]

use std::sync::OnceLock;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowRect, HCURSOR, HWND_TOPMOST,
    IDC_ARROW, LoadCursorW, RegisterClassExW, SW_HIDE, SW_SHOW, SWP_NOACTIVATE,
    SetForegroundWindow, SetWindowPos, ShowWindow, WA_INACTIVE, WM_ACTIVATE, WM_KEYDOWN,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::w;

use crate::draw::{
    FLYOUT_WIDTH_DIP, FlyoutView, TextCmdList, flyout_height_dip, render_resource_flyout,
};
use crate::error::{AppError, Result};
use crate::format::UnitMode;
use crate::history::HistorySignature;
use crate::layout::{RectPx, compute_flyout_placement};
use crate::render::{DibSurface, GdiTextOverlay, TaskbarTheme, present_dib};
use crate::resources::{LatencyView, ResourceSnapshot, SessionStats, UsageView};
use crate::theme::{StyleOptions, StyleTheme};

static FLYOUT_CLASS_REGISTERED: OnceLock<bool> = OnceLock::new();

unsafe extern "system" fn flyout_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                // SAFETY: Auto-dismissing flyout when user clicks outside.
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 == VK_ESCAPE.0 as usize {
                // SAFETY: Dismissing flyout on Escape key.
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            LRESULT(0)
        }
        _ => {
            // SAFETY: Default window procedure for flyout popup.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

fn adapter_signature(
    adapters: &[crate::rate::AdapterInfo],
    rates: &[crate::rate::AdapterRate],
) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut mix = |value: u64| {
        hash ^= value;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    };
    for adapter in adapters {
        mix(adapter.luid);
        for byte in adapter.name.as_bytes() {
            mix(u64::from(*byte));
        }
    }
    for rate in rates {
        mix(rate.luid);
        mix(rate.down_bps.to_bits());
        mix(rate.up_bps.to_bits());
        mix(rate.total_in_bytes);
        mix(rate.total_out_bytes);
        mix(rate.peak_total_bps.to_bits());
    }
    hash
}

/// Allocation-free fingerprint of every input that can change flyout pixels.
#[derive(Clone, Copy, PartialEq)]
struct FlyoutFrameKey {
    dpi: u32,
    light: bool,
    style: StyleTheme,
    units: UnitMode,
    options: StyleOptions,
    snap: ResourceSnapshot,
    session: SessionStats,
    adapter_sig: u64,
    history: HistorySignature,
    /// v2.3 Pro: usage/latency views are `Copy` + `PartialEq`, so they fingerprint
    /// directly — the flyout repaints when quota counters or RTT samples move.
    usage: Option<UsageView>,
    latency: Option<LatencyView>,
}

impl FlyoutFrameKey {
    fn current(
        dpi: u32,
        theme: TaskbarTheme,
        style: StyleTheme,
        units: UnitMode,
        view: &FlyoutView<'_>,
    ) -> Self {
        Self {
            dpi,
            light: theme.is_light(),
            style,
            units,
            options: view.options,
            snap: *view.snap,
            session: view.session,
            adapter_sig: adapter_signature(view.adapters, view.rates),
            history: view.history.signature(),
            usage: view.usage.copied(),
            latency: view.latency.copied(),
        }
    }
}

/// Click-to-open Resource Monitor flyout popover rendered in the active Figma style concept.
pub struct FlyoutWindow {
    hwnd: HWND,
    surface: Option<DibSurface>,
    text_overlay: GdiTextOverlay,
    text_cmds: TextCmdList,
    visible: bool,
    last_origin: POINT,
    last_key: Option<FlyoutFrameKey>,
}

impl FlyoutWindow {
    pub fn new(owner_hwnd: HWND) -> Result<Self> {
        // SAFETY: Getting current module handle for flyout class registration.
        let module = unsafe { GetModuleHandleW(None) }
            .map_err(|e| AppError::Win32("GetModuleHandleW(flyout)", e.code().0 as u32))?;
        let class_name = w!("NetSpeedBarFlyout");

        let _ = FLYOUT_CLASS_REGISTERED.get_or_init(|| {
            // SAFETY: Loading standard arrow cursor.
            let cursor =
                unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or(HCURSOR(std::ptr::null_mut()));
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(flyout_wndproc),
                hInstance: module.into(),
                hCursor: cursor,
                lpszClassName: class_name,
                ..Default::default()
            };
            // SAFETY: Registering flyout popup window class once per process.
            unsafe { RegisterClassExW(&wc) != 0 }
        });

        // SAFETY: Creating layered topmost tool popup window owned by the taskbar widget.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                class_name,
                w!("NetSpeedBar Resource Monitor"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                Some(owner_hwnd),
                None,
                Some(module.into()),
                None,
            )
        }
        .map_err(|e| AppError::Win32("CreateWindowExW(flyout)", e.code().0 as u32))?;

        Ok(Self {
            hwnd,
            surface: None,
            text_overlay: GdiTextOverlay::new(),
            text_cmds: TextCmdList::new(),
            visible: false,
            last_origin: POINT { x: 0, y: 0 },
            last_key: None,
        })
    }

    pub fn is_visible(&self) -> bool {
        // SAFETY: Checking actual Win32 window visibility so click-outside auto-hide is tracked accurately.
        unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(self.hwnd) }.as_bool()
    }

    pub fn hide(&mut self) {
        if self.is_visible() {
            // SAFETY: Hiding owned flyout popup.
            let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        }
        self.visible = false;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn toggle(
        &mut self,
        anchor_hwnd: HWND,
        dpi: u32,
        theme: TaskbarTheme,
        style: StyleTheme,
        units: UnitMode,
        view: &FlyoutView<'_>,
    ) -> Result<()> {
        if self.is_visible() {
            self.hide();
            return Ok(());
        }
        self.show_and_render(anchor_hwnd, dpi, theme, style, units, view)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show_and_render(
        &mut self,
        anchor_hwnd: HWND,
        dpi: u32,
        theme: TaskbarTheme,
        style: StyleTheme,
        units: UnitMode,
        view: &FlyoutView<'_>,
    ) -> Result<()> {
        let dpi = dpi.max(96);
        let w = (FLYOUT_WIDTH_DIP * dpi as i32 + 48) / 96;
        let h = (flyout_height_dip(view) * dpi as i32 + 48) / 96;

        let mut anchor_rc = RECT::default();
        // SAFETY: Reading screen bounds of the taskbar anchor widget.
        let _ = unsafe { GetWindowRect(anchor_hwnd, &mut anchor_rc) };
        // SAFETY: Querying monitor work area for the anchor window.
        let mon = unsafe { MonitorFromWindow(anchor_hwnd, MONITOR_DEFAULTTONEAREST) };
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: Valid monitor handle and properly sized MONITORINFO.
        let mon_rect = if unsafe { GetMonitorInfoW(mon, &mut mi) }.as_bool() {
            RectPx {
                left: mi.rcMonitor.left,
                top: mi.rcMonitor.top,
                right: mi.rcMonitor.right,
                bottom: mi.rcMonitor.bottom,
            }
        } else {
            RectPx {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }
        };

        let anchor = RectPx {
            left: anchor_rc.left,
            top: anchor_rc.top,
            right: anchor_rc.right,
            bottom: anchor_rc.bottom,
        };
        let (x, y) = compute_flyout_placement(anchor, mon_rect, w, h, dpi);
        self.last_origin = POINT { x, y };

        self.render_internal(w, h, dpi, theme, style, units, view)?;
        self.last_key = Some(FlyoutFrameKey::current(dpi, theme, style, units, view));

        // SAFETY: Positioning, showing, and activating the flyout so click-outside dismisses cleanly.
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE);
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            let _ = SetForegroundWindow(self.hwnd);
        }
        self.visible = true;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn refresh_if_visible(
        &mut self,
        dpi: u32,
        theme: TaskbarTheme,
        style: StyleTheme,
        units: UnitMode,
        view: &FlyoutView<'_>,
    ) -> Result<()> {
        if !self.is_visible() {
            self.visible = false;
            return Ok(());
        }
        let dpi = dpi.max(96);
        let w = (FLYOUT_WIDTH_DIP * dpi as i32 + 48) / 96;
        let h = (flyout_height_dip(view) * dpi as i32 + 48) / 96;
        let key = FlyoutFrameKey::current(dpi, theme, style, units, view);
        if self.last_key == Some(key) {
            return Ok(());
        }
        self.render_internal(w, h, dpi, theme, style, units, view)?;
        self.last_key = Some(key);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn render_internal(
        &mut self,
        w: i32,
        h: i32,
        dpi: u32,
        theme: TaskbarTheme,
        style: StyleTheme,
        units: UnitMode,
        view: &FlyoutView<'_>,
    ) -> Result<()> {
        let need = match &self.surface {
            Some(s) => s.width != w || s.height != h,
            None => true,
        };
        if need {
            self.surface = Some(DibSurface::new(w, h)?);
        }
        let surface = self
            .surface
            .as_mut()
            .ok_or(AppError::Win32("missing flyout surface", 0))?;

        render_resource_flyout(
            surface.pixels_mut(),
            w,
            h,
            dpi,
            style,
            theme.is_light(),
            units,
            view,
            &mut self.text_cmds,
        );
        self.text_overlay
            .composite_cmds(surface, self.text_cmds.as_slice())?;
        present_dib(self.hwnd, self.last_origin, surface)
    }
}

impl Drop for FlyoutWindow {
    fn drop(&mut self) {
        if !self.hwnd.0.is_null() {
            // SAFETY: Destroying owned flyout HWND on teardown.
            let _ = unsafe { DestroyWindow(self.hwnd) };
        }
    }
}
