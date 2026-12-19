#![deny(unsafe_op_in_unsafe_fn)]

use std::cell::Cell;

use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_VALUE_TYPE, RRF_RT_REG_DWORD, RegGetValueW,
};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::{
    ABM_GETSTATE, ABS_AUTOHIDE, APPBARDATA, QUNS_BUSY, QUNS_PRESENTATION_MODE,
    QUNS_RUNNING_D3D_FULL_SCREEN, SHAppBarMessage, SHQueryUserNotificationState,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CHILDID_SELF, EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_FOREGROUND, EnumWindows, FindWindowExW,
    GetClassNameW, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId, HWND_TOPMOST,
    IsWindowVisible, OBJID_WINDOW, PostMessageW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SetWindowPos, ShowWindow, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WM_APP,
};
use windows::core::{BOOL, PCWSTR, w};

use crate::layout::{
    LayoutMetrics, PlacementInputV2, PlacementResult, RectPx, TaskbarAnchor, TaskbarOrderKey,
    compare_taskbar_order, compute_layout_metrics, compute_taskbar_placement_v2,
    resolve_monitor_index,
};

/// Coalesced internal message sent when `WinEvent` hooks detect a taskbar move/resize or foreground change.
pub const WM_APP_TASKBAR_EVENT: u32 = WM_APP + 1;

thread_local! {
    static HOOK_TARGET_HWND: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static HOOK_SHELL_TRAY: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static HOOK_TRAY_NOTIFY: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static HOOK_PENDING: Cell<bool> = const { Cell::new(false) };
    /// User-selected taskbar index (`0` = primary `Shell_TrayWnd`, `1..` =
    /// `Shell_SecondaryTrayWnd` in monitor order). Set once from config before
    /// the widget window is created, then updated via `set_monitor_index`.
    static MONITOR_INDEX: Cell<usize> = const { Cell::new(0) };
}

/// Sets the taskbar/monitor index used for placement. `0` selects the primary
/// taskbar (current single-monitor behavior); `1..` select secondary taskbars
/// in the deterministic order defined by [`crate::layout::compare_taskbar_order`]
/// (primary first, then secondaries left-to-right/top-to-bottom by monitor).
/// Out-of-range values fall back to the primary taskbar at resolve time.
/// Call before `create_and_start_live_window`, or via
/// [`TaskbarPlacer::set_monitor_index`] after startup.
pub fn set_monitor_index(index: usize) {
    MONITOR_INDEX.set(index);
}

/// Returns the currently configured taskbar index (see [`set_monitor_index`]).
#[allow(dead_code)]
pub fn monitor_index() -> usize {
    MONITOR_INDEX.get()
}

/// Number of taskbar root windows currently known to the shell
/// (`Shell_TrayWnd` + all `Shell_SecondaryTrayWnd`). For menu population.
/// Returns `0` while Explorer is restarting.
#[allow(dead_code)]
pub fn taskbar_count() -> usize {
    enumerate_taskbars().len()
}

/// A discovered taskbar root window plus its deterministic ordering key.
struct TaskbarTarget {
    hwnd: HWND,
    order: TaskbarOrderKey,
}

/// Classifies a top-level window as a taskbar root. Returns `Some(is_primary)`
/// for `Shell_TrayWnd` / `Shell_SecondaryTrayWnd`, `None` otherwise.
fn taskbar_class_kind(hwnd: HWND) -> Option<bool> {
    let mut buf = [0u16; 64];
    // SAFETY: Reading the window class name into a stack buffer on the UI thread.
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return None;
    }
    let slice = &buf[..len as usize];
    if utf16_eq_ascii(slice, b"Shell_TrayWnd") {
        Some(true)
    } else if utf16_eq_ascii(slice, b"Shell_SecondaryTrayWnd") {
        Some(false)
    } else {
        None
    }
}

/// Builds the ordering key for a taskbar root: `is_primary` plus the monitor
/// bounds of the monitor the taskbar lives on (`MONITORINFO.rcMonitor`).
fn taskbar_order_key(hwnd: HWND, is_primary: bool) -> TaskbarOrderKey {
    let mut key = TaskbarOrderKey {
        is_primary,
        monitor: RectPx {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
    };
    // SAFETY: `hwnd` is a valid top-level window returned by EnumWindows.
    let mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: Valid monitor handle and properly sized MONITORINFO struct.
    if unsafe { GetMonitorInfoW(mon, &mut mi) }.as_bool() {
        key.monitor = to_rect_px(mi.rcMonitor);
    }
    key
}

unsafe extern "system" fn enum_taskbar_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let Some(is_primary) = taskbar_class_kind(hwnd) else {
        // Returning TRUE keeps EnumWindows iterating; `lparam` is only
        // dereferenced for recognized taskbar classes below.
        return BOOL(1);
    };
    // SAFETY: `lparam` carries a `*mut Vec<TaskbarTarget>` that stays valid for
    // the whole synchronous EnumWindows call on this thread.
    let list = unsafe { &mut *(lparam.0 as *mut Vec<TaskbarTarget>) };
    list.push(TaskbarTarget {
        hwnd,
        order: taskbar_order_key(hwnd, is_primary),
    });
    BOOL(1)
}

/// Enumerates every taskbar root window (`Shell_TrayWnd` plus all
/// `Shell_SecondaryTrayWnd` top-level windows) and returns them sorted by
/// [`compare_taskbar_order`]: index `0` is always the primary taskbar.
/// Allocation happens only on the event-driven placement path, never per tick.
fn enumerate_taskbars() -> Vec<TaskbarTarget> {
    let mut list: Vec<TaskbarTarget> = Vec::with_capacity(4);
    let lparam = LPARAM(std::ptr::from_mut::<Vec<TaskbarTarget>>(&mut list) as isize);
    // SAFETY: `enum_taskbar_proc` receives `lparam` as the `*mut Vec<TaskbarTarget>`
    // created above; the Vec outlives the synchronous EnumWindows call.
    let _ = unsafe { EnumWindows(Some(enum_taskbar_proc), lparam) };
    list.sort_by(|a, b| compare_taskbar_order(&a.order, &b.order));
    list
}

/// Resolves the currently selected taskbar root HWND for `MONITOR_INDEX`,
/// clamped to the primary taskbar when the index is out of range or no
/// taskbars exist yet.
fn selected_taskbar_hwnd() -> HWND {
    let list = enumerate_taskbars();
    let idx = resolve_monitor_index(MONITOR_INDEX.get(), list.len());
    list.get(idx).map_or(HWND(std::ptr::null_mut()), |t| t.hwnd)
}

struct WinEventGuard(HWINEVENTHOOK);

impl Drop for WinEventGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` was returned by SetWinEventHook and has not been unhooked yet.
            let _ = unsafe { UnhookWinEvent(self.0) };
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TaskbarSnapshot {
    pub metrics: LayoutMetrics,
    pub placement: PlacementResult,
    pub fullscreen_active: bool,
}

pub trait TaskbarPlacer {
    fn on_taskbar_created(&mut self, widget_hwnd: HWND);
    fn query_state(
        &mut self,
        widget_width: i32,
        prefer_two_lines: bool,
        offset_dip: i32,
        anchor: TaskbarAnchor,
    ) -> TaskbarSnapshot;
    fn apply_placement(
        &mut self,
        widget_hwnd: HWND,
        placement: PlacementResult,
        widget_width: i32,
        widget_height: i32,
        force_zorder: bool,
    );
    /// Re-targets placement at taskbar `index` (`0` = primary). Re-enumerates
    /// taskbar roots immediately; out-of-range indices fall back to primary.
    /// The next `query_state`/`apply_placement` pair re-places the widget —
    /// no polling is introduced.
    fn set_monitor_index(&mut self, index: usize);
}

fn to_rect_px(r: RECT) -> RectPx {
    RectPx {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

fn utf16_eq_ascii(slice: &[u16], ascii: &[u8]) -> bool {
    slice.len() == ascii.len()
        && slice
            .iter()
            .zip(ascii.iter())
            .all(|(&w, &b)| w == u16::from(b))
}

fn is_shell_or_desktop_class(hwnd: HWND) -> bool {
    let mut buf = [0u16; 64];
    // SAFETY: Reading class name into stack buffer on UI thread.
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return false;
    }
    let slice = &buf[..len as usize];
    utf16_eq_ascii(slice, b"Shell_TrayWnd")
        || utf16_eq_ascii(slice, b"Shell_SecondaryTrayWnd")
        || utf16_eq_ascii(slice, b"Progman")
        || utf16_eq_ascii(slice, b"WorkerW")
        || utf16_eq_ascii(slice, b"Windows.UI.Core.CoreWindow")
        || utf16_eq_ascii(slice, b"XamlExplorerHostIslandWindow")
        || utf16_eq_ascii(slice, b"Shell_InputSwitchTopLevelWindow")
}

fn is_fullscreen_active(widget_hwnd: HWND) -> bool {
    // SAFETY: Querying Shell notification state for D3D fullscreen / presentation / busy modes.
    if let Ok(state) = unsafe { SHQueryUserNotificationState() }
        && (state == QUNS_BUSY
            || state == QUNS_RUNNING_D3D_FULL_SCREEN
            || state == QUNS_PRESENTATION_MODE)
    {
        return true;
    }

    // SAFETY: Querying current foreground window handle.
    let fg = unsafe { GetForegroundWindow() };
    if fg.0.is_null() || fg == widget_hwnd || is_shell_or_desktop_class(fg) {
        return false;
    }
    // SAFETY: Checking visibility of foreground window.
    if !unsafe { IsWindowVisible(fg) }.as_bool() {
        return false;
    }

    let mut fg_rect = RECT::default();
    // SAFETY: Valid `fg` HWND and RECT pointer.
    if unsafe { GetWindowRect(fg, &mut fg_rect) }.is_err() {
        return false;
    }

    // SAFETY: Getting nearest monitor handle for `fg`.
    let mon = unsafe { MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: Valid monitor handle and sized MONITORINFO struct.
    if !unsafe { GetMonitorInfoW(mon, &mut mi) }.as_bool() {
        return false;
    }

    fg_rect.left <= mi.rcMonitor.left
        && fg_rect.top <= mi.rcMonitor.top
        && fg_rect.right >= mi.rcMonitor.right
        && fg_rect.bottom >= mi.rcMonitor.bottom
}

fn is_taskbar_auto_hide() -> bool {
    let mut abd = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    // SAFETY: Valid sized APPBARDATA struct passed to SHAppBarMessage(ABM_GETSTATE).
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut abd) };
    (state & (ABS_AUTOHIDE as usize)) != 0
}

/// Reads Explorer's taskbar icon alignment:
/// `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarAl`
/// (0 = left-aligned icons, 1 = centered icons). Returns `false` on any error
/// (missing value, older Windows, access denied) so callers can treat it as
/// "unknown / left". Read once per `query_state` — it is event-driven, not per-tick.
fn is_taskbar_icons_centered() -> bool {
    let mut value: u32 = 0;
    let mut value_type = REG_VALUE_TYPE::default();
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: `value`/`value_type`/`size` are valid out-buffers for a REG_DWORD
    // query against the current user's own hive; no handles are opened.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced"),
            w!("TaskbarAl"),
            RRF_RT_REG_DWORD,
            Some(std::ptr::from_mut(&mut value_type)),
            Some(std::ptr::from_mut(&mut value).cast()),
            Some(std::ptr::from_mut(&mut size)),
        )
    };
    status.is_ok() && value == 1
}

/// Locates the bounding rect of the taskbar icon cluster inside `shell_tray`.
/// Windows 11 exposes it as `TaskListThumbnailWnd` (newer builds) or
/// `MSTaskListWClass` (older builds); both are tried and absence is tolerated.
fn find_task_icons_rect(shell_tray: HWND) -> Option<RectPx> {
    for class in [w!("TaskListThumbnailWnd"), w!("MSTaskListWClass")] {
        // SAFETY: Searching direct children of the valid taskbar HWND for a
        // known shell class name; `class` is a static null-terminated PCWSTR.
        let Ok(child) = (unsafe { FindWindowExW(Some(shell_tray), None, class, PCWSTR::null()) })
        else {
            continue;
        };
        let mut r = RECT::default();
        // SAFETY: `child` is a valid HWND returned by FindWindowExW and `r` is
        // a properly sized RECT out-pointer.
        if unsafe { GetWindowRect(child, &mut r) }.is_ok() {
            return Some(to_rect_px(r));
        }
    }
    None
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    let target = HOOK_TARGET_HWND.get();
    if target.0.is_null() {
        return;
    }

    if event == EVENT_OBJECT_LOCATIONCHANGE {
        if id_object != OBJID_WINDOW.0 || id_child != CHILDID_SELF as i32 {
            return;
        }
        let shell_tray = HOOK_SHELL_TRAY.get();
        let tray_notify = HOOK_TRAY_NOTIFY.get();
        if hwnd != shell_tray && hwnd != tray_notify {
            return;
        }
    }

    if !HOOK_PENDING.replace(true) {
        // SAFETY: Posting coalesced event message to our own UI window.
        let _ = unsafe {
            PostMessageW(
                Some(target),
                WM_APP_TASKBAR_EVENT,
                WPARAM(event as usize),
                LPARAM(0),
            )
        };
    }
}

/// Returns true if the current foreground window is a Windows 11 shell flyout (Start, Search, Quick Settings).
pub fn is_foreground_shell_flyout() -> bool {
    // SAFETY: Querying current foreground window handle on UI thread.
    let fg = unsafe { GetForegroundWindow() };
    if fg.0.is_null() {
        return false;
    }
    let mut buf = [0u16; 64];
    // SAFETY: Reading foreground class name into stack buffer.
    let len = unsafe { GetClassNameW(fg, &mut buf) };
    if len <= 0 {
        return false;
    }
    let slice = &buf[..len as usize];
    utf16_eq_ascii(slice, b"Windows.UI.Core.CoreWindow")
        || utf16_eq_ascii(slice, b"XamlExplorerHostIslandWindow")
        || utf16_eq_ascii(slice, b"Shell_InputSwitchTopLevelWindow")
}

pub fn clear_pending_taskbar_event() {
    HOOK_PENDING.set(false);
}

pub struct LayeredTaskbarPlacer {
    widget_hwnd: HWND,
    shell_tray: HWND,
    tray_notify: HWND,
    _fg_hook: Option<WinEventGuard>,
    loc_hook: Option<WinEventGuard>,
    last_pos: Option<(i32, i32, i32, i32)>,
    last_visible: Option<bool>,
}

impl LayeredTaskbarPlacer {
    pub fn new(widget_hwnd: HWND) -> Self {
        HOOK_TARGET_HWND.set(widget_hwnd);
        HOOK_PENDING.set(false);

        // SAFETY: Installing out-of-context foreground switch hook on UI thread (low frequency).
        let fg_hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(win_event_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };

        let mut placer = Self {
            widget_hwnd,
            shell_tray: HWND(std::ptr::null_mut()),
            tray_notify: HWND(std::ptr::null_mut()),
            _fg_hook: (!fg_hook.is_invalid()).then_some(WinEventGuard(fg_hook)),
            loc_hook: None,
            last_pos: None,
            last_visible: None,
        };
        placer.rebind_taskbar_hooks();
        placer
    }

    fn rebind_taskbar_hooks(&mut self) {
        // Drop previous taskbar-scoped location hook before installing a new one.
        self.loc_hook = None;

        // Re-enumerate all taskbar roots and select by configured index.
        // SAFETY: Enumerating top-level windows on the UI thread.
        let shell_tray = selected_taskbar_hwnd();
        let tray_notify = if shell_tray.0.is_null() {
            HWND(std::ptr::null_mut())
        } else {
            // SAFETY: Finding notification area inside Shell_TrayWnd.
            unsafe { FindWindowExW(Some(shell_tray), None, w!("TrayNotifyWnd"), PCWSTR::null()) }
                .unwrap_or(HWND(std::ptr::null_mut()))
        };

        self.shell_tray = shell_tray;
        self.tray_notify = tray_notify;
        HOOK_SHELL_TRAY.set(shell_tray);
        HOOK_TRAY_NOTIFY.set(tray_notify);

        if !shell_tray.0.is_null() {
            let mut pid: u32 = 0;
            // SAFETY: Querying Shell_TrayWnd owning thread and PID so location hook receives 0 events from other apps.
            let tid = unsafe { GetWindowThreadProcessId(shell_tray, Some(&mut pid)) };
            if pid != 0 && tid != 0 {
                // SAFETY: Installing thread-scoped EVENT_OBJECT_LOCATIONCHANGE hook on Shell_TrayWnd's thread.
                let hook = unsafe {
                    SetWinEventHook(
                        EVENT_OBJECT_LOCATIONCHANGE,
                        EVENT_OBJECT_LOCATIONCHANGE,
                        None,
                        Some(win_event_proc),
                        pid,
                        tid,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    )
                };
                if !hook.is_invalid() {
                    self.loc_hook = Some(WinEventGuard(hook));
                }
            }
        }
    }

    fn refresh_handles_if_needed(&mut self) {
        // Re-enumerate all taskbar roots (primary + secondaries) and re-select
        // by configured index. This runs on the event-driven path only
        // (TaskbarCreated, WinEvent, WM_DISPLAYCHANGE), never per tick.
        let selected = selected_taskbar_hwnd();
        if selected != self.shell_tray {
            self.rebind_taskbar_hooks();
        }
    }
}

impl Drop for LayeredTaskbarPlacer {
    fn drop(&mut self) {
        HOOK_TARGET_HWND.set(HWND(std::ptr::null_mut()));
        HOOK_SHELL_TRAY.set(HWND(std::ptr::null_mut()));
        HOOK_TRAY_NOTIFY.set(HWND(std::ptr::null_mut()));
        HOOK_PENDING.set(false);
    }
}

impl TaskbarPlacer for LayeredTaskbarPlacer {
    fn on_taskbar_created(&mut self, widget_hwnd: HWND) {
        self.widget_hwnd = widget_hwnd;
        HOOK_TARGET_HWND.set(widget_hwnd);
        self.last_pos = None;
        self.last_visible = None;
        self.rebind_taskbar_hooks();
    }

    fn set_monitor_index(&mut self, index: usize) {
        MONITOR_INDEX.set(index);
        self.last_pos = None;
        self.refresh_handles_if_needed();
    }

    fn query_state(
        &mut self,
        widget_width: i32,
        prefer_two_lines: bool,
        offset_dip: i32,
        anchor: TaskbarAnchor,
    ) -> TaskbarSnapshot {
        self.refresh_handles_if_needed();

        let fullscreen_active = is_fullscreen_active(self.widget_hwnd);
        if self.shell_tray.0.is_null() {
            let metrics = compute_layout_metrics(48, 96, prefer_two_lines);
            return TaskbarSnapshot {
                metrics,
                placement: PlacementResult {
                    x: 0,
                    y: 0,
                    visible: false,
                },
                fullscreen_active,
            };
        }

        let mut tb_rect = RECT::default();
        // SAFETY: Valid `self.shell_tray` HWND and RECT pointer.
        if unsafe { GetWindowRect(self.shell_tray, &mut tb_rect) }.is_err() {
            let metrics = compute_layout_metrics(48, 96, prefer_two_lines);
            return TaskbarSnapshot {
                metrics,
                placement: PlacementResult {
                    x: 0,
                    y: 0,
                    visible: false,
                },
                fullscreen_active,
            };
        }

        // SAFETY: `self.shell_tray` is a valid taskbar HWND.
        let dpi = unsafe { GetDpiForWindow(self.shell_tray) }.max(96);
        let taskbar_h = (tb_rect.bottom - tb_rect.top).max(20);
        let metrics = compute_layout_metrics(taskbar_h, dpi, prefer_two_lines);

        let tray_rect = if self.tray_notify.0.is_null() {
            None
        } else {
            let mut r = RECT::default();
            // SAFETY: Valid `self.tray_notify` HWND and RECT pointer.
            unsafe { GetWindowRect(self.tray_notify, &mut r) }
                .ok()
                .map(|()| to_rect_px(r))
        };

        // SAFETY: Querying monitor bounds of the taskbar's monitor.
        let mon = unsafe { MonitorFromWindow(self.shell_tray, MONITOR_DEFAULTTONEAREST) };
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: Valid monitor handle and properly sized MONITORINFO struct.
        let mon_rect = if unsafe { GetMonitorInfoW(mon, &mut mi) }.as_bool() {
            to_rect_px(mi.rcMonitor)
        } else {
            to_rect_px(tb_rect)
        };

        let auto_hide = is_taskbar_auto_hide();
        let taskbar_icons = find_task_icons_rect(self.shell_tray);
        let taskbar_icons_centered = is_taskbar_icons_centered();
        // Windows 11 always renders the thin Show Desktop sliver at the far end
        // of the taskbar unless auto-hide has slid the whole bar off-screen.
        let show_desktop_sliver = !auto_hide;
        let placement = compute_taskbar_placement_v2(PlacementInputV2 {
            taskbar: to_rect_px(tb_rect),
            tray: tray_rect,
            taskbar_icons,
            monitor: mon_rect,
            dpi,
            widget_width,
            widget_height: metrics.widget_height_px,
            offset_dip,
            auto_hide,
            fullscreen_active,
            anchor,
            taskbar_icons_centered,
            show_desktop_sliver,
        });

        TaskbarSnapshot {
            metrics,
            placement,
            fullscreen_active,
        }
    }

    fn apply_placement(
        &mut self,
        widget_hwnd: HWND,
        placement: PlacementResult,
        widget_width: i32,
        widget_height: i32,
        force_zorder: bool,
    ) {
        if !placement.visible {
            if self.last_visible != Some(false) {
                // SAFETY: Hiding our own widget window when fullscreen or auto-hidden.
                let _ = unsafe { ShowWindow(widget_hwnd, SW_HIDE) };
                self.last_visible = Some(false);
            }
            return;
        }

        if self.last_visible != Some(true) {
            // SAFETY: Showing our own layered widget without activating it.
            let _ = unsafe { ShowWindow(widget_hwnd, SW_SHOWNOACTIVATE) };
            self.last_visible = Some(true);
        }

        let target_rect = (placement.x, placement.y, widget_width, widget_height);
        let rect_changed = self.last_pos != Some(target_rect);

        if rect_changed {
            // SAFETY: Moving/sizing and setting topmost z-order without activating.
            let _ = unsafe {
                SetWindowPos(
                    widget_hwnd,
                    Some(HWND_TOPMOST),
                    placement.x,
                    placement.y,
                    widget_width,
                    widget_height,
                    SWP_NOACTIVATE,
                )
            };
            self.last_pos = Some(target_rect);
        } else if force_zorder {
            // SAFETY: Re-asserting HWND_TOPMOST z-order without moving or activating.
            let _ = unsafe {
                SetWindowPos(
                    widget_hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
            };
        }
    }
}
