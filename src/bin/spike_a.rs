#![deny(unsafe_op_in_unsafe_fn)]

use std::cell::Cell;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, CreateSolidBrush,
    DEFAULT_CHARSET, DT_CENTER, DT_SINGLELINE, DT_VCENTER, DeleteObject, DrawTextW, EndPaint,
    FillRect, HFONT, HGDIOBJ, MapWindowPoints, OUT_DEFAULT_PRECIS, PAINTSTRUCT, SelectObject,
    SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    FindWindowExW, FindWindowW, GWLP_USERDATA, GetMessageW, GetWindowLongPtrW, GetWindowRect,
    HCURSOR, HICON, IDC_ARROW, LoadCursorW, MSG, PostQuitMessage, RegisterClassExW,
    RegisterWindowMessageW, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOZORDER, SetParent,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, WM_CREATE, WM_DESTROY,
    WM_KEYDOWN, WM_NCDESTROY, WM_PAINT, WM_RBUTTONUP, WNDCLASSEXW, WS_CHILD, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_VISIBLE,
};
use windows::core::{PCWSTR, w};

struct SpikeState {
    font: HFONT,
}

impl Drop for SpikeState {
    fn drop(&mut self) {
        if !self.font.is_invalid() {
            // SAFETY: `self.font` was created by CreateFontW and is owned exclusively by SpikeState.
            let _ = unsafe { DeleteObject(HGDIOBJ(self.font.0)) };
        }
    }
}

thread_local! {
    static TASKBAR_CREATED_ID: Cell<u32> = const { Cell::new(0) };
}

fn scale_px(px: i32, dpi: u32) -> i32 {
    (px * dpi as i32 + 48) / 96
}

fn compute_target_rect(shell_tray: HWND, tray_notify: HWND) -> Option<(i32, i32, i32, i32)> {
    let mut taskbar_rect = RECT::default();
    let mut tray_rect = RECT::default();
    // SAFETY: Valid window handles returned by FindWindowW / FindWindowExW and valid RECT pointers.
    let ok_taskbar = unsafe { GetWindowRect(shell_tray, &mut taskbar_rect) }.is_ok();
    // SAFETY: Same as above.
    let ok_tray = unsafe { GetWindowRect(tray_notify, &mut tray_rect) }.is_ok();
    if !ok_taskbar || !ok_tray {
        return None;
    }

    // SAFETY: `shell_tray` is a valid HWND.
    let dpi = unsafe { GetDpiForWindow(shell_tray) }.max(96);
    let width = scale_px(110, dpi);
    let height = scale_px(32, dpi);
    let gap = scale_px(8, dpi);

    let screen_x = tray_rect.left - gap - width;
    let screen_y = taskbar_rect.top + ((taskbar_rect.bottom - taskbar_rect.top - height) / 2);

    let mut pt = [POINT {
        x: screen_x,
        y: screen_y,
    }];
    // SAFETY: Converting 1 POINT from desktop coordinates (None) to `shell_tray` client coordinates.
    let mapped = unsafe { MapWindowPoints(None, Some(shell_tray), &mut pt) };
    if mapped == 0 && screen_x != 0 && screen_y != 0 {
        // MapWindowPoints returns 0 only if dx=0 and dy=0 or on failure; check last error only if needed.
    }

    println!(
        "[spike_a] dpi={} Shell_TrayWnd=({}, {}, {}, {}) TrayNotifyWnd=({}, {}, {}, {}) -> client=({}, {}, {}x{})",
        dpi,
        taskbar_rect.left,
        taskbar_rect.top,
        taskbar_rect.right,
        taskbar_rect.bottom,
        tray_rect.left,
        tray_rect.top,
        tray_rect.right,
        tray_rect.bottom,
        pt[0].x,
        pt[0].y,
        width,
        height
    );

    Some((pt[0].x, pt[0].y, width, height))
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let created_msg = TASKBAR_CREATED_ID.get();
    if created_msg != 0 && msg == created_msg {
        println!("[spike_a] Received TaskbarCreated message; attempting re-parent...");
        // SAFETY: Querying desktop windows on UI thread.
        if let Ok(shell_tray) = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) }
            && let Ok(tray_notify) = unsafe {
                FindWindowExW(Some(shell_tray), None, w!("TrayNotifyWnd"), PCWSTR::null())
            }
            && let Some((x, y, w, h)) = compute_target_rect(shell_tray, tray_notify)
        {
            // SAFETY: Re-parenting our own window to the newly created Shell_TrayWnd.
            let _ = unsafe { SetParent(hwnd, Some(shell_tray)) };
            // SAFETY: Repositioning our own window inside Shell_TrayWnd.
            let _ = unsafe { SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE) };
        }
        return LRESULT(0);
    }

    match msg {
        WM_CREATE => {
            // SAFETY: Creating a standard Segoe UI Variable Text font for the spike label.
            let font = unsafe {
                CreateFontW(
                    -16,
                    0,
                    0,
                    0,
                    600,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    0,
                    w!("Segoe UI Variable Text"),
                )
            };
            let state = Box::new(SpikeState { font });
            let ptr = Box::into_raw(state);
            // SAFETY: Storing owned Box<SpikeState> pointer in GWLP_USERDATA.
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize) };
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: Valid hwnd and PAINTSTRUCT; paired with EndPaint below.
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            if !hdc.is_invalid() {
                // SAFETY: Creating solid brush for high-contrast background test.
                let brush = unsafe { CreateSolidBrush(COLORREF(0x0028_2828)) };
                // SAFETY: Valid hdc, rect, and brush.
                unsafe { FillRect(hdc, &ps.rcPaint, brush) };
                // SAFETY: Deleting temporary GDI brush immediately after use.
                let _ = unsafe { DeleteObject(HGDIOBJ(brush.0)) };

                // SAFETY: Setting transparent text background and white foreground.
                unsafe {
                    SetBkMode(hdc, TRANSPARENT);
                    SetTextColor(hdc, COLORREF(0x00FF_FFFF));
                }

                // SAFETY: Reading GWLP_USERDATA pointer stored in WM_CREATE.
                let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const SpikeState;
                let prev_font = if ptr.is_null() {
                    None
                } else {
                    // SAFETY: `ptr` is valid for the lifetime of the window until WM_NCDESTROY.
                    let state = unsafe { &*ptr };
                    if state.font.is_invalid() {
                        None
                    } else {
                        // SAFETY: Selecting cached HFONT into paint DC; restored below.
                        Some(unsafe { SelectObject(hdc, HGDIOBJ(state.font.0)) })
                    }
                };

                let mut label: [u16; 16] = [
                    u16::from(b'S'),
                    u16::from(b'p'),
                    u16::from(b'i'),
                    u16::from(b'k'),
                    u16::from(b'e'),
                    u16::from(b' '),
                    u16::from(b'A'),
                    u16::from(b':'),
                    u16::from(b' '),
                    u16::from(b'1'),
                    u16::from(b'2'),
                    u16::from(b'.'),
                    u16::from(b'3'),
                    u16::from(b' '),
                    u16::from(b'M'),
                    0,
                ];
                let mut rect = ps.rcPaint;
                // SAFETY: Valid hdc, mutable UTF-16 slice, and RECT.
                unsafe {
                    DrawTextW(
                        hdc,
                        &mut label[..15],
                        &mut rect,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                }

                if let Some(old) = prev_font {
                    // SAFETY: Restoring previous GDI font object before EndPaint.
                    let _ = unsafe { SelectObject(hdc, old) };
                }
                // SAFETY: Paired with BeginPaint.
                let _ = unsafe { EndPaint(hwnd, &ps) };
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            println!("[spike_a] Right-click received; exiting.");
            // SAFETY: Destroying own window.
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 == VK_ESCAPE.0 as usize {
                println!("[spike_a] Escape pressed; exiting.");
                // SAFETY: Destroying own window.
                let _ = unsafe { DestroyWindow(hwnd) };
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            println!("[spike_a] WM_DESTROY received.");
            // SAFETY: Posting quit message on UI thread.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        WM_NCDESTROY => {
            // SAFETY: Reading and clearing GWLP_USERDATA before freeing SpikeState.
            let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut SpikeState;
            if !ptr.is_null() {
                // SAFETY: `ptr` came from Box::into_raw in WM_CREATE and is freed once here.
                drop(unsafe { Box::from_raw(ptr) });
            }
            // SAFETY: Forwarding WM_NCDESTROY to DefWindowProcW.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => {
            // SAFETY: Default window message handling.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

fn main() {
    // SAFETY: Called before creating any windows to opt into Per-Monitor DPI Awareness v2.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

    // SAFETY: Querying current module HMODULE for RegisterClassExW / CreateWindowExW.
    let Ok(module) = (unsafe { GetModuleHandleW(None) }) else {
        eprintln!("[spike_a] GetModuleHandleW failed");
        return;
    };

    // SAFETY: Registering standard Windows TaskbarCreated broadcast message.
    let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    TASKBAR_CREATED_ID.set(taskbar_created);

    // SAFETY: Finding primary Windows taskbar window.
    let Ok(shell_tray) = (unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) }) else {
        eprintln!("[spike_a] Shell_TrayWnd not found");
        return;
    };
    // SAFETY: Finding notification area inside Shell_TrayWnd.
    let Ok(tray_notify) =
        (unsafe { FindWindowExW(Some(shell_tray), None, w!("TrayNotifyWnd"), PCWSTR::null()) })
    else {
        eprintln!("[spike_a] TrayNotifyWnd not found");
        return;
    };

    let Some((x, y, width, height)) = compute_target_rect(shell_tray, tray_notify) else {
        eprintln!("[spike_a] Failed to read Shell_TrayWnd / TrayNotifyWnd rects");
        return;
    };

    // SAFETY: Loading standard arrow cursor.
    let cursor = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or(HCURSOR(std::ptr::null_mut()));
    let class_name = w!("NetSpeedBarSpikeA");
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wndproc),
        hInstance: module.into(),
        hIcon: HICON(std::ptr::null_mut()),
        hCursor: cursor,
        lpszClassName: class_name,
        ..Default::default()
    };

    // SAFETY: Registering window class with valid WNDCLASSEXW.
    if unsafe { RegisterClassExW(&wc) } == 0 {
        eprintln!("[spike_a] RegisterClassExW failed");
        return;
    }

    // SAFETY: Creating child window with Shell_TrayWnd as parent, then confirming SetParent.
    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name,
            w!("NetSpeedBar Spike A"),
            WS_CHILD | WS_VISIBLE,
            x,
            y,
            width,
            height,
            Some(shell_tray),
            None,
            Some(module.into()),
            None,
        )
    }) else {
        eprintln!("[spike_a] CreateWindowExW failed");
        return;
    };

    // SAFETY: Explicitly calling SetParent(hwnd, Shell_TrayWnd) for Spike A verification.
    if unsafe { SetParent(hwnd, Some(shell_tray)) }.is_err() {
        eprintln!("[spike_a] SetParent failed");
    }
    // SAFETY: Ensuring window is visible without activating.
    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };

    println!("[spike_a] Running on taskbar. Right-click widget or press Esc (focused) to exit.");
    let mut msg = MSG::default();
    // SAFETY: Standard Win32 message loop on UI thread.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
        // SAFETY: Translating and dispatching retrieved message.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
