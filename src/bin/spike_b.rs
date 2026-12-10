#![deny(unsafe_op_in_unsafe_fn)]

use std::cell::Cell;
use std::ptr::NonNull;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER,
    BLENDFUNCTION, CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateDIBSection, CreateFontW,
    DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CENTER, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject,
    DrawTextW, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS, SelectObject, SetBkMode, SetTextColor,
    TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EVENT_OBJECT_LOCATIONCHANGE,
    EVENT_SYSTEM_FOREGROUND, FindWindowExW, FindWindowW, GWLP_USERDATA, GetMessageW,
    GetWindowLongPtrW, GetWindowRect, HCURSOR, HICON, HWND_TOPMOST, IDC_ARROW, LoadCursorW, MSG,
    PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
    ULW_ALPHA, UpdateLayeredWindow, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_CREATE,
    WM_DESTROY, WM_KEYDOWN, WM_NCDESTROY, WM_RBUTTONUP, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};
use windows::core::{PCWSTR, w};

struct WinEventGuard(HWINEVENTHOOK);

impl Drop for WinEventGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` was returned by SetWinEventHook and has not been unhooked yet.
            let _ = unsafe { UnhookWinEvent(self.0) };
        }
    }
}

struct SpikeBState {
    font: HFONT,
    _fg_hook: Option<WinEventGuard>,
    _loc_hook: Option<WinEventGuard>,
}

impl Drop for SpikeBState {
    fn drop(&mut self) {
        if !self.font.is_invalid() {
            // SAFETY: `self.font` was created by CreateFontW and is owned by SpikeBState.
            let _ = unsafe { DeleteObject(HGDIOBJ(self.font.0)) };
        }
    }
}

thread_local! {
    static TASKBAR_CREATED_ID: Cell<u32> = const { Cell::new(0) };
    static MAIN_HWND: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
}

fn scale_px(px: i32, dpi: u32) -> i32 {
    (px * dpi as i32 + 48) / 96
}

fn compute_screen_rect() -> Option<(i32, i32, i32, i32, u32)> {
    // SAFETY: Finding primary taskbar windows.
    let shell_tray = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) }.ok()?;
    // SAFETY: Finding TrayNotifyWnd inside Shell_TrayWnd.
    let tray_notify =
        unsafe { FindWindowExW(Some(shell_tray), None, w!("TrayNotifyWnd"), PCWSTR::null()) }
            .ok()?;

    let mut taskbar_rect = RECT::default();
    let mut tray_rect = RECT::default();
    // SAFETY: Valid HWNDs and RECT output pointers.
    unsafe {
        GetWindowRect(shell_tray, &mut taskbar_rect).ok()?;
        GetWindowRect(tray_notify, &mut tray_rect).ok()?;
    }

    // SAFETY: `shell_tray` is a valid HWND.
    let dpi = unsafe { GetDpiForWindow(shell_tray) }.max(96);
    let width = scale_px(110, dpi);
    let height = scale_px(32, dpi);
    let gap = scale_px(8, dpi);

    let x = tray_rect.left - gap - width;
    let y = taskbar_rect.top + ((taskbar_rect.bottom - taskbar_rect.top - height) / 2);

    println!(
        "[spike_b] dpi={} Shell_TrayWnd=({}, {}, {}, {}) TrayNotifyWnd=({}, {}, {}, {}) -> screen=({}, {}, {}x{})",
        dpi,
        taskbar_rect.left,
        taskbar_rect.top,
        taskbar_rect.right,
        taskbar_rect.bottom,
        tray_rect.left,
        tray_rect.top,
        tray_rect.right,
        tray_rect.bottom,
        x,
        y,
        width,
        height
    );

    Some((x, y, width, height, dpi))
}

fn reassert_position_and_zorder(hwnd: HWND, reposition: bool) {
    if reposition && let Some((x, y, w, h, _)) = compute_screen_rect() {
        // SAFETY: Repositioning our own topmost layered window without activation.
        let _ = unsafe { SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE) };
    } else {
        // SAFETY: Re-asserting HWND_TOPMOST z-order without moving or activating.
        let _ = unsafe {
            SetWindowPos(
                hwnd,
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

fn render_layered(hwnd: HWND, x: i32, y: i32, width: i32, height: i32, font: HFONT) {
    // SAFETY: Creating memory DC compatible with desktop screen DC.
    let mem_dc = unsafe { CreateCompatibleDC(None) };
    if mem_dc.is_invalid() {
        return;
    }

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height, // top-down DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    // SAFETY: Creating 32-bit DIB section for premultiplied ARGB UpdateLayeredWindow.
    let Ok(bitmap) =
        (unsafe { CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) })
    else {
        // SAFETY: Cleaning up memory DC on error.
        let _ = unsafe { DeleteDC(mem_dc) };
        return;
    };

    // SAFETY: Selecting DIB into memory DC; restored before DeleteObject/DeleteDC.
    let prev_bmp = unsafe { SelectObject(mem_dc, HGDIOBJ(bitmap.0)) };
    let prev_font = if font.is_invalid() {
        None
    } else {
        // SAFETY: Selecting font into memory DC; restored before DeleteDC.
        Some(unsafe { SelectObject(mem_dc, HGDIOBJ(font.0)) })
    };

    let pixel_count = (width as usize) * (height as usize);
    if let Some(ptr) = NonNull::new(bits.cast::<u32>()) {
        // SAFETY: `bits` points to `pixel_count` 32-bit BGRA pixels owned by `bitmap`.
        let pixels = unsafe { std::slice::from_raw_parts_mut(ptr.as_ptr(), pixel_count) };
        // Clear to alpha = 0 so GDI text alpha fix-up below can distinguish drawn text pixels.
        pixels.fill(0x0000_0000);

        // SAFETY: Drawing white text onto zeroed DIB so any non-zero RGB channel identifies text pixels.
        unsafe {
            SetBkMode(mem_dc, TRANSPARENT);
            SetTextColor(mem_dc, COLORREF(0x00FF_FFFF));
        }

        let mut label: [u16; 16] = [
            u16::from(b'S'),
            u16::from(b'p'),
            u16::from(b'i'),
            u16::from(b'k'),
            u16::from(b'e'),
            u16::from(b' '),
            u16::from(b'B'),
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
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        // SAFETY: Drawing centered label into the DIB memory DC.
        unsafe {
            DrawTextW(
                mem_dc,
                &mut label[..15],
                &mut rect,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }

        // Premultiplied alpha fix-up:
        // - Background pixels get alpha=1 (0x01000000) so the transparent widget remains hit-testable.
        // - Text pixels rendered by GDI have alpha=0 and non-zero RGB; convert luminance to premultiplied alpha.
        for px in pixels.iter_mut() {
            let b = *px & 0xFF;
            let g = (*px >> 8) & 0xFF;
            let r = (*px >> 16) & 0xFF;
            let coverage = r.max(g).max(b);
            if coverage == 0 {
                // Dark translucent pill (alpha ~160) OR hit-testable 1/255 alpha.
                // Use translucent dark pill (0xA0_18_18_18 premultiplied -> 0xA00F0F0F) so Spike B is clearly visible over light or dark taskbar.
                *px = 0xA014_1414;
            } else {
                let a = coverage.max(1);
                let pr = (r * a) / 255;
                let pg = (g * a) / 255;
                let pb = (b * a) / 255;
                *px = (a << 24) | (pr << 16) | (pg << 8) | pb;
            }
        }
    }

    let dst_pt = POINT { x, y };
    let size = SIZE {
        cx: width,
        cy: height,
    };
    let src_pt = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };

    // SAFETY: Updating layered window with premultiplied 32-bit DIB and valid structs.
    let _ = unsafe {
        UpdateLayeredWindow(
            hwnd,
            None,
            Some(&dst_pt),
            Some(&size),
            Some(mem_dc),
            Some(&src_pt),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
    };

    if let Some(old_font) = prev_font {
        // SAFETY: Restoring font before deleting DC.
        let _ = unsafe { SelectObject(mem_dc, old_font) };
    }
    // SAFETY: Restoring bitmap before DeleteObject/DeleteDC.
    let _ = unsafe { SelectObject(mem_dc, prev_bmp) };
    // SAFETY: Deleting DIB bitmap and memory DC.
    let _ = unsafe { DeleteObject(HGDIOBJ(bitmap.0)) };
    // SAFETY: Deleting memory DC.
    let _ = unsafe { DeleteDC(mem_dc) };
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    let target = MAIN_HWND.get();
    if target.0.is_null() {
        return;
    }

    if event == EVENT_SYSTEM_FOREGROUND {
        reassert_position_and_zorder(target, false);
    } else if event == EVENT_OBJECT_LOCATIONCHANGE {
        // Only reposition if the taskbar or notification area moved/resized.
        // SAFETY: Querying Shell_TrayWnd handle on UI thread.
        let is_taskbar = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) }
            .is_ok_and(|tray| tray == hwnd);
        if is_taskbar {
            reassert_position_and_zorder(target, true);
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let created_msg = TASKBAR_CREATED_ID.get();
    if created_msg != 0 && msg == created_msg {
        println!("[spike_b] Received TaskbarCreated; re-positioning and re-asserting topmost.");
        reassert_position_and_zorder(hwnd, true);
        return LRESULT(0);
    }

    match msg {
        WM_CREATE => {
            MAIN_HWND.set(hwnd);
            // SAFETY: Creating Segoe UI Variable Text font for layered label.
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
                    ANTIALIASED_QUALITY,
                    0,
                    w!("Segoe UI Variable Text"),
                )
            };
            // SAFETY: Installing out-of-context WinEvent hooks on UI thread; unhooked on drop.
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
            // SAFETY: Installing out-of-context WinEvent hook for location changes.
            let loc_hook = unsafe {
                SetWinEventHook(
                    EVENT_OBJECT_LOCATIONCHANGE,
                    EVENT_OBJECT_LOCATIONCHANGE,
                    None,
                    Some(win_event_proc),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                )
            };
            let state = Box::new(SpikeBState {
                font,
                _fg_hook: (!fg_hook.is_invalid()).then_some(WinEventGuard(fg_hook)),
                _loc_hook: (!loc_hook.is_invalid()).then_some(WinEventGuard(loc_hook)),
            });
            let ptr = Box::into_raw(state);
            // SAFETY: Storing SpikeBState pointer in GWLP_USERDATA.
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize) };
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            println!("[spike_b] Right-click received; exiting.");
            // SAFETY: Destroying own window.
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 == VK_ESCAPE.0 as usize {
                println!("[spike_b] Escape pressed; exiting.");
                // SAFETY: Destroying own window.
                let _ = unsafe { DestroyWindow(hwnd) };
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            println!("[spike_b] WM_DESTROY received.");
            // SAFETY: Posting quit message on UI thread.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        WM_NCDESTROY => {
            MAIN_HWND.set(HWND(std::ptr::null_mut()));
            // SAFETY: Taking ownership of SpikeBState back from GWLP_USERDATA to drop cleanly.
            let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut SpikeBState;
            if !ptr.is_null() {
                // SAFETY: `ptr` was allocated via Box::into_raw in WM_CREATE.
                drop(unsafe { Box::from_raw(ptr) });
            }
            // SAFETY: Default handling for WM_NCDESTROY.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => {
            // SAFETY: Default window message handling.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

fn main() {
    // SAFETY: Opting into Per-Monitor DPI Awareness v2 before creating windows.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

    // SAFETY: Getting module handle for class registration.
    let Ok(module) = (unsafe { GetModuleHandleW(None) }) else {
        eprintln!("[spike_b] GetModuleHandleW failed");
        return;
    };

    // SAFETY: Registering TaskbarCreated window message.
    let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    TASKBAR_CREATED_ID.set(taskbar_created);

    let Some((x, y, width, height, _dpi)) = compute_screen_rect() else {
        eprintln!("[spike_b] Failed to find Shell_TrayWnd / TrayNotifyWnd");
        return;
    };

    // SAFETY: Loading standard arrow cursor.
    let cursor = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or(HCURSOR(std::ptr::null_mut()));
    let class_name = w!("NetSpeedBarSpikeB");
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(wndproc),
        hInstance: module.into(),
        hIcon: HICON(std::ptr::null_mut()),
        hCursor: cursor,
        lpszClassName: class_name,
        ..Default::default()
    };

    // SAFETY: Registering Spike B window class.
    if unsafe { RegisterClassExW(&wc) } == 0 {
        eprintln!("[spike_b] RegisterClassExW failed");
        return;
    }

    // SAFETY: Creating borderless layered topmost no-activate tool window.
    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            class_name,
            w!("NetSpeedBar Spike B"),
            WS_POPUP | WS_VISIBLE,
            x,
            y,
            width,
            height,
            None,
            None,
            Some(module.into()),
            None,
        )
    }) else {
        eprintln!("[spike_b] CreateWindowExW failed");
        return;
    };

    // SAFETY: Reading GWLP_USERDATA to retrieve the cached HFONT created during WM_CREATE.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const SpikeBState;
    let font = if ptr.is_null() {
        HFONT(std::ptr::null_mut())
    } else {
        // SAFETY: `ptr` is valid until WM_NCDESTROY.
        unsafe { (*ptr).font }
    };
    render_layered(hwnd, x, y, width, height, font);

    // SAFETY: Showing without activating and enforcing topmost placement.
    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
    reassert_position_and_zorder(hwnd, false);

    println!("[spike_b] Running over taskbar. Right-click widget or press Esc (focused) to exit.");
    let mut msg = MSG::default();
    // SAFETY: Standard Win32 UI message loop.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
        // SAFETY: Translating and dispatching retrieved message.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
