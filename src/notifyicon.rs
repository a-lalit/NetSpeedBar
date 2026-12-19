//! Minimal notification-area icon used ONLY to deliver alert balloons
//! (v2.3 threshold alerts, Pro feature). No callback message, no interaction —
//! the icon exists so `Shell_NotifyIcon` has a valid `hWnd`/`uID` pair to
//! attach `NIF_INFO` balloons to.
//!
//! The registration is removed on drop (`NIM_DELETE`).

#![deny(unsafe_op_in_unsafe_fn)]

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_TIP, NIIF_INFO, NIIF_WARNING, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NIM_SETVERSION, NOTIFY_ICON_DATA_FLAGS, NOTIFY_ICON_INFOTIP_FLAGS, NOTIFYICON_VERSION_4,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{IDI_APPLICATION, LoadIconW};

/// Fixed icon ID within our window's notification area slot.
const ICON_ID: u32 = 1;

/// RAII wrapper around a `Shell_NotifyIcon` registration.
pub struct NotifyIcon {
    hwnd: HWND,
}

impl NotifyIcon {
    /// Registers a tray icon for `hwnd`. Returns `None` on failure — callers
    /// treat alerts as best-effort and continue without balloons.
    pub fn new(hwnd: HWND) -> Option<Self> {
        // SAFETY: Loading the standard application icon for the tray slot;
        // failure yields a null HICON which Shell_NotifyIcon tolerates.
        let icon = unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap_or_default();

        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: ICON_ID,
            uFlags: NIF_ICON | NIF_TIP,
            hIcon: icon,
            ..Default::default()
        };
        copy_wide("NetSpeedBar", &mut nid.szTip);

        // SAFETY: `nid` is fully initialized with a valid hWnd and icon.
        let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) };
        if !ok.as_bool() {
            return None;
        }

        // NOTIFYICON_VERSION_4 gives modern toast-style balloons on Win10/11.
        let mut ver = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: ICON_ID,
            uFlags: NOTIFY_ICON_DATA_FLAGS(0),
            ..Default::default()
        };
        ver.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        // SAFETY: Same valid nid identity; SETVERSION only changes callback behavior.
        let _ = unsafe { Shell_NotifyIconW(NIM_SETVERSION, &ver) };

        Some(Self { hwnd })
    }

    /// Shows an informational balloon. `title`/`text` are truncated to the
    /// NOTIFYICONDATAW limits (64 / 256 UTF-16 code units).
    pub fn balloon_info(&self, title: &str, text: &str) {
        self.balloon(title, text, NIIF_INFO);
    }

    /// Shows a warning balloon.
    pub fn balloon_warning(&self, title: &str, text: &str) {
        self.balloon(title, text, NIIF_WARNING);
    }

    fn balloon(&self, title: &str, text: &str, flags: NOTIFY_ICON_INFOTIP_FLAGS) {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: ICON_ID,
            uFlags: NIF_INFO,
            dwInfoFlags: flags,
            ..Default::default()
        };
        nid.Anonymous.uTimeout = 10_000;
        copy_wide(title, &mut nid.szInfoTitle);
        copy_wide(text, &mut nid.szInfo);
        // SAFETY: nid identifies our registered icon; buffers NUL-terminated
        // by copy_wide.
        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
    }
}

impl Drop for NotifyIcon {
    fn drop(&mut self) {
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: ICON_ID,
            ..Default::default()
        };
        // SAFETY: Removing our own registration; failure is harmless.
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
    }
}

fn copy_wide(src: &str, dst: &mut [u16]) {
    let mut it = src.encode_utf16();
    for slot in dst.iter_mut() {
        if let Some(c) = it.next() {
            *slot = c;
        } else {
            *slot = 0;
            return;
        }
    }
    // Ensure NUL termination if the source exactly filled the buffer.
    if let Some(last) = dst.last_mut() {
        *last = 0;
    }
}
