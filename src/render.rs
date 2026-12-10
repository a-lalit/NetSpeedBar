#![deny(unsafe_op_in_unsafe_fn)]

use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::ptr::NonNull;

use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory,
    ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS, DWriteCreateFactory, IDWriteFactory,
    IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER,
    BLENDFUNCTION, CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateDIBSection, CreateFontW,
    DEFAULT_CHARSET, DIB_RGB_COLORS, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DeleteDC,
    DeleteObject, DrawTextW, GetTextExtentPoint32W, HBITMAP, HDC, HFONT, HGDIOBJ,
    OUT_DEFAULT_PRECIS, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_DWORD, RegCloseKey, RegGetValueW, RegOpenKeyExW,
};
use windows::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow};
use windows::core::{PCWSTR, w};

use crate::error::{AppError, Result};
use crate::format::UnitMode;
use crate::layout::{LayoutMetrics, LayoutMode};

const fn widest_sample_str(mode: LayoutMode, units: UnitMode) -> &'static str {
    match (mode, units) {
        (LayoutMode::TwoLine, UnitMode::Bytes) => "↑ 999.9 MB/s",
        (LayoutMode::TwoLine, UnitMode::Bits) => "↑ 999.9 Mbps",
        (LayoutMode::SingleLine, UnitMode::Bytes) => "↑ 999.9 MB/s  ↓ 999.9 MB/s",
        (LayoutMode::SingleLine, UnitMode::Bits) => "↑ 999.9 Mbps  ↓ 999.9 Mbps",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskbarTheme {
    Dark,
    Light,
}

impl TaskbarTheme {
    pub fn text_rgb(self) -> (u8, u8, u8) {
        match self {
            // Match Windows 11 taskbar text colors on dark vs light taskbars.
            Self::Dark => (0xFF, 0xFF, 0xFF),
            Self::Light => (0x19, 0x19, 0x19),
        }
    }

    pub fn preview_backdrop_rgb(self) -> (u8, u8, u8) {
        match self {
            Self::Dark => (0x20, 0x20, 0x20),
            Self::Light => (0xEE, 0xEE, 0xEE),
        }
    }
}

struct RegKeyGuard(HKEY);

impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` was opened via RegOpenKeyExW and has not been closed yet.
            let _ = unsafe { RegCloseKey(self.0) };
        }
    }
}

pub fn read_taskbar_theme() -> TaskbarTheme {
    let mut key = HKEY::default();
    // SAFETY: Opening standard Personalize HKCU key with read-only access; closed by RegKeyGuard.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            Some(0),
            KEY_READ,
            &mut key,
        )
    };
    if status.0 != 0 || key.is_invalid() {
        return TaskbarTheme::Dark;
    }
    let _guard = RegKeyGuard(key);

    for value_name in [w!("SystemUsesLightTheme"), w!("AppsUseLightTheme")] {
        let mut data: u32 = 0;
        let mut size: u32 = std::mem::size_of::<u32>() as u32;
        // SAFETY: Reading DWORD value into aligned `data` buffer from open `key`.
        let err = unsafe {
            RegGetValueW(
                key,
                PCWSTR::null(),
                value_name,
                RRF_RT_REG_DWORD,
                None,
                Some(std::ptr::from_mut::<u32>(&mut data).cast()),
                Some(&mut size),
            )
        };
        if err.0 == 0 {
            return if data != 0 {
                TaskbarTheme::Light
            } else {
                TaskbarTheme::Dark
            };
        }
    }
    TaskbarTheme::Dark
}

pub struct DibSurface {
    hdc: HDC,
    bitmap: HBITMAP,
    prev_bmp: HGDIOBJ,
    bits: NonNull<u32>,
    pub width: i32,
    pub height: i32,
}

impl DibSurface {
    pub fn new(width: i32, height: i32) -> Result<Self> {
        let width = width.max(1);
        let height = height.max(1);

        // SAFETY: Creating a memory DC compatible with the screen DC.
        let hdc = unsafe { CreateCompatibleDC(None) };
        if hdc.is_invalid() {
            return Err(AppError::Win32("CreateCompatibleDC", 0));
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

        let mut raw_bits: *mut std::ffi::c_void = std::ptr::null_mut();
        // SAFETY: Creating a 32-bit BGRA top-down DIB section; cleaned up in Drop.
        let Ok(bitmap) =
            (unsafe { CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut raw_bits, None, 0) })
        else {
            // SAFETY: Releasing `hdc` on DIB creation failure.
            let _ = unsafe { DeleteDC(hdc) };
            return Err(AppError::Win32("CreateDIBSection", 0));
        };

        let Some(bits) = NonNull::new(raw_bits.cast::<u32>()) else {
            // SAFETY: Cleaning up GDI handles when DIB bits pointer is null.
            let _ = unsafe { DeleteObject(HGDIOBJ(bitmap.0)) };
            // SAFETY: Same.
            let _ = unsafe { DeleteDC(hdc) };
            return Err(AppError::Win32("CreateDIBSection(null bits)", 0));
        };

        // SAFETY: Selecting `bitmap` into `hdc`; restored in Drop before deleting objects.
        let prev_bmp = unsafe { SelectObject(hdc, HGDIOBJ(bitmap.0)) };
        Ok(Self {
            hdc,
            bitmap,
            prev_bmp,
            bits,
            width,
            height,
        })
    }

    pub fn pixels(&self) -> &[u32] {
        let count = (self.width as usize) * (self.height as usize);
        // SAFETY: `self.bits` points to `count` 32-bit pixels owned by `self.bitmap`.
        unsafe { std::slice::from_raw_parts(self.bits.as_ptr(), count) }
    }

    pub fn pixels_mut(&mut self) -> &mut [u32] {
        let count = (self.width as usize) * (self.height as usize);
        // SAFETY: `self.bits` points to `count` 32-bit pixels owned exclusively by `&mut self`.
        unsafe { std::slice::from_raw_parts_mut(self.bits.as_ptr(), count) }
    }

    pub fn hdc(&self) -> HDC {
        self.hdc
    }
}

impl Drop for DibSurface {
    fn drop(&mut self) {
        if !self.hdc.is_invalid() {
            if !self.prev_bmp.is_invalid() {
                // SAFETY: Restoring original bitmap before deleting our DIB and DC.
                let _ = unsafe { SelectObject(self.hdc, self.prev_bmp) };
            }
            if !self.bitmap.is_invalid() {
                // SAFETY: `self.bitmap` is no longer selected into `self.hdc`.
                let _ = unsafe { DeleteObject(HGDIOBJ(self.bitmap.0)) };
            }
            // SAFETY: `self.hdc` was created via CreateCompatibleDC.
            let _ = unsafe { DeleteDC(self.hdc) };
        }
    }
}

pub trait Renderer {
    fn name(&self) -> &'static str;
    fn measure_size(&mut self, metrics: LayoutMetrics, units: UnitMode) -> Result<(i32, i32)>;
    fn render(
        &mut self,
        up: &str,
        down: &str,
        metrics: LayoutMetrics,
        theme: TaskbarTheme,
        units: UnitMode,
    ) -> Result<&DibSurface>;
}

pub fn present_dib(hwnd: HWND, pos: POINT, surface: &DibSurface) -> Result<()> {
    let size = SIZE {
        cx: surface.width,
        cy: surface.height,
    };
    let src_pt = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    // SAFETY: Updating layered window `hwnd` from valid `surface.hdc()` with premultiplied ARGB.
    unsafe {
        UpdateLayeredWindow(
            hwnd,
            None,
            Some(&pos),
            Some(&size),
            Some(surface.hdc()),
            Some(&src_pt),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
    }
    .map_err(|e| AppError::Win32("UpdateLayeredWindow", e.code().0 as u32))
}

fn encode_utf16_into(s: &str, buf: &mut [u16]) -> usize {
    let mut i = 0;
    for ch in s.encode_utf16() {
        if i + 1 >= buf.len() {
            break;
        }
        buf[i] = ch;
        i += 1;
    }
    if !buf.is_empty() {
        buf[i] = 0;
    }
    i
}

fn format_single_line_utf16(up: &str, down: &str, buf: &mut [u16]) -> usize {
    let mut i = 0;
    for part in [up, "  ", down] {
        for ch in part.encode_utf16() {
            if i + 1 >= buf.len() {
                break;
            }
            buf[i] = ch;
            i += 1;
        }
    }
    if !buf.is_empty() {
        buf[i] = 0;
    }
    i
}

// ============================================================================
// Direct2D + DirectWrite backend
// ============================================================================

struct ComGuard {
    should_uninit: bool,
}

impl ComGuard {
    fn init() -> Self {
        // SAFETY: Initializing single-threaded apartment COM for DirectWrite/Direct2D on UI thread.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self {
            should_uninit: hr.is_ok(),
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            // SAFETY: Paired with successful CoInitializeEx in ComGuard::init.
            unsafe { CoUninitialize() };
        }
    }
}

pub struct D2dRenderer {
    _com: ComGuard,
    _d2d_factory: ID2D1Factory,
    dwrite_factory: IDWriteFactory,
    target: ID2D1DCRenderTarget,
    brush: Option<(TaskbarTheme, ID2D1SolidColorBrush)>,
    text_format: Option<(i32, IDWriteTextFormat)>,
    surface: Option<DibSurface>,
    wide_up: [u16; 64],
    wide_down: [u16; 64],
    wide_single: [u16; 96],
}

impl D2dRenderer {
    pub fn new() -> Result<Self> {
        let com = ComGuard::init();
        // SAFETY: Creating single-threaded Direct2D factory.
        let d2d_factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }
                .map_err(|e| AppError::Win32("D2D1CreateFactory", e.code().0 as u32))?;

        // SAFETY: Creating shared DirectWrite factory.
        let dwrite_factory: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
                .map_err(|e| AppError::Win32("DWriteCreateFactory", e.code().0 as u32))?;

        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL::default(),
        };
        // SAFETY: Creating DC render target for premultiplied BGRA DIB rendering.
        let target = unsafe { d2d_factory.CreateDCRenderTarget(&props) }
            .map_err(|e| AppError::Win32("CreateDCRenderTarget", e.code().0 as u32))?;
        // SAFETY: Setting grayscale text antialiasing required for transparent layered windows.
        unsafe { target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE) };

        Ok(Self {
            _com: com,
            _d2d_factory: d2d_factory,
            dwrite_factory,
            target,
            brush: None,
            text_format: None,
            surface: None,
            wide_up: [0; 64],
            wide_down: [0; 64],
            wide_single: [0; 96],
        })
    }

    fn ensure_text_format(&mut self, font_size_px: i32) -> Result<IDWriteTextFormat> {
        if let Some((cached_px, fmt)) = &self.text_format
            && *cached_px == font_size_px
        {
            return Ok(fmt.clone());
        }

        // SAFETY: Creating DirectWrite text format for Segoe UI Variable Text (with system fallback to Segoe UI).
        let fmt = unsafe {
            self.dwrite_factory.CreateTextFormat(
                w!("Segoe UI Variable Text"),
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                font_size_px as f32,
                w!("en-us"),
            )
        }
        .map_err(|e| AppError::Win32("CreateTextFormat", e.code().0 as u32))?;

        // SAFETY: Setting right-aligned horizontal & vertically centered text alignment.
        unsafe {
            fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING)
                .map_err(|e| AppError::Win32("SetTextAlignment", e.code().0 as u32))?;
            fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)
                .map_err(|e| AppError::Win32("SetParagraphAlignment", e.code().0 as u32))?;
        }

        self.text_format = Some((font_size_px, fmt.clone()));
        Ok(fmt)
    }

    fn ensure_surface(&mut self, width: i32, height: i32) -> Result<()> {
        let needs_new = match &self.surface {
            Some(s) => s.width != width || s.height != height,
            None => true,
        };
        if needs_new {
            self.surface = Some(DibSurface::new(width, height)?);
        }
        Ok(())
    }

    fn ensure_brush(&mut self, theme: TaskbarTheme) -> Result<ID2D1SolidColorBrush> {
        if let Some((cached_theme, brush)) = &self.brush
            && *cached_theme == theme
        {
            return Ok(brush.clone());
        }
        let (r, g, b) = theme.text_rgb();
        let color = D2D1_COLOR_F {
            r: f32::from(r) / 255.0,
            g: f32::from(g) / 255.0,
            b: f32::from(b) / 255.0,
            a: 1.0,
        };
        // SAFETY: Creating solid color brush on `self.target`.
        let brush = unsafe { self.target.CreateSolidColorBrush(&color, None) }
            .map_err(|e| AppError::Win32("CreateSolidColorBrush", e.code().0 as u32))?;
        self.brush = Some((theme, brush.clone()));
        Ok(brush)
    }
}

impl Renderer for D2dRenderer {
    fn name(&self) -> &'static str {
        "d2d"
    }

    fn measure_size(&mut self, metrics: LayoutMetrics, units: UnitMode) -> Result<(i32, i32)> {
        let fmt = self.ensure_text_format(metrics.font_size_px)?;
        let sample = widest_sample_str(metrics.mode, units);
        let len = encode_utf16_into(sample, &mut self.wide_single);
        // SAFETY: Measuring widest reference text with DirectWrite layout.
        let layout = unsafe {
            self.dwrite_factory
                .CreateTextLayout(&self.wide_single[..len], &fmt, 1000.0, 200.0)
        }
        .map_err(|e| AppError::Win32("CreateTextLayout", e.code().0 as u32))?;

        let mut tm = DWRITE_TEXT_METRICS::default();
        // SAFETY: Querying computed layout metrics into valid DWRITE_TEXT_METRICS struct.
        unsafe { layout.GetMetrics(&mut tm) }
            .map_err(|e| AppError::Win32("GetMetrics", e.code().0 as u32))?;

        let text_w = tm.widthIncludingTrailingWhitespace.max(tm.width).ceil() as i32;
        let width = text_w + metrics.h_padding_px * 2;
        Ok((width.max(40), metrics.widget_height_px))
    }

    fn render(
        &mut self,
        up: &str,
        down: &str,
        metrics: LayoutMetrics,
        theme: TaskbarTheme,
        units: UnitMode,
    ) -> Result<&DibSurface> {
        let (width, height) = self.measure_size(metrics, units)?;
        self.ensure_surface(width, height)?;
        let fmt = self.ensure_text_format(metrics.font_size_px)?;
        let brush = self.ensure_brush(theme)?;

        let surface_hdc = self
            .surface
            .as_ref()
            .ok_or(AppError::Win32("missing surface", 0))?
            .hdc();

        let bind_rect = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };

        // SAFETY: Binding memory DIB DC to D2D DC render target.
        unsafe { self.target.BindDC(surface_hdc, &bind_rect) }
            .map_err(|e| AppError::Win32("BindDC", e.code().0 as u32))?;

        // SAFETY: BeginDraw -> Clear(1/255 alpha) -> DrawText -> EndDraw sequence on bound DIB.
        unsafe {
            self.target.BeginDraw();
            // 1/255 alpha keeps transparent background hit-testable for right-click & hover.
            let clear = D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 1.0 / 255.0,
            };
            self.target.Clear(Some(&clear));

            let left = metrics.h_padding_px as f32;
            let right = (width - metrics.h_padding_px) as f32;

            match metrics.mode {
                LayoutMode::TwoLine => {
                    let top_pad = metrics.v_padding_px as f32;
                    let mid = (height as f32) * 0.5;
                    let bottom_pad = (height - metrics.v_padding_px) as f32;

                    let up_len = encode_utf16_into(up, &mut self.wide_up);
                    let down_len = encode_utf16_into(down, &mut self.wide_down);

                    let up_rect = D2D_RECT_F {
                        left,
                        top: top_pad,
                        right,
                        bottom: mid,
                    };
                    let down_rect = D2D_RECT_F {
                        left,
                        top: mid,
                        right,
                        bottom: bottom_pad,
                    };
                    self.target.DrawText(
                        &self.wide_up[..up_len],
                        &fmt,
                        &up_rect,
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                    self.target.DrawText(
                        &self.wide_down[..down_len],
                        &fmt,
                        &down_rect,
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
                LayoutMode::SingleLine => {
                    let single_len = format_single_line_utf16(up, down, &mut self.wide_single);
                    let rect = D2D_RECT_F {
                        left,
                        top: 0.0,
                        right,
                        bottom: height as f32,
                    };
                    self.target.DrawText(
                        &self.wide_single[..single_len],
                        &fmt,
                        &rect,
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            self.target
                .EndDraw(None, None)
                .map_err(|e| AppError::Win32("EndDraw", e.code().0 as u32))?;
        }

        self.surface
            .as_ref()
            .ok_or(AppError::Win32("missing surface", 0))
    }
}

// ============================================================================
// GDI backend
// ============================================================================

struct FontGuard {
    font: HFONT,
    size_px: i32,
}

impl Drop for FontGuard {
    fn drop(&mut self) {
        if !self.font.is_invalid() {
            // SAFETY: `self.font` was created by CreateFontW and is owned by FontGuard.
            let _ = unsafe { DeleteObject(HGDIOBJ(self.font.0)) };
        }
    }
}

pub struct GdiRenderer {
    font: Option<FontGuard>,
    surface: Option<DibSurface>,
    wide_up: [u16; 64],
    wide_down: [u16; 64],
    wide_single: [u16; 96],
}

impl GdiRenderer {
    pub fn new() -> Self {
        Self {
            font: None,
            surface: None,
            wide_up: [0; 64],
            wide_down: [0; 64],
            wide_single: [0; 96],
        }
    }

    fn ensure_font(&mut self, font_size_px: i32) -> Result<HFONT> {
        if let Some(guard) = &self.font
            && guard.size_px == font_size_px
        {
            return Ok(guard.font);
        }
        // SAFETY: Creating Segoe UI Variable Text GDI font with grayscale AA (`ANTIALIASED_QUALITY`).
        let font = unsafe {
            CreateFontW(
                -font_size_px,
                0,
                0,
                0,
                400,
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
        if font.is_invalid() {
            return Err(AppError::Win32("CreateFontW", 0));
        }
        self.font = Some(FontGuard {
            font,
            size_px: font_size_px,
        });
        Ok(font)
    }

    fn ensure_surface(&mut self, width: i32, height: i32) -> Result<()> {
        let needs_new = match &self.surface {
            Some(s) => s.width != width || s.height != height,
            None => true,
        };
        if needs_new {
            self.surface = Some(DibSurface::new(width, height)?);
        }
        Ok(())
    }
}

impl Renderer for GdiRenderer {
    fn name(&self) -> &'static str {
        "gdi"
    }

    fn measure_size(&mut self, metrics: LayoutMetrics, units: UnitMode) -> Result<(i32, i32)> {
        self.ensure_surface(1, 1)?;
        let font = self.ensure_font(metrics.font_size_px)?;
        let hdc = self
            .surface
            .as_ref()
            .ok_or(AppError::Win32("missing surface", 0))?
            .hdc();

        // SAFETY: Selecting cached HFONT into memory DC to measure text extents; restored immediately.
        let prev = unsafe { SelectObject(hdc, HGDIOBJ(font.0)) };
        let sample = widest_sample_str(metrics.mode, units);
        let len = encode_utf16_into(sample, &mut self.wide_single);
        let mut sz = SIZE::default();
        // SAFETY: Measuring UTF-16 slice length with valid HDC and SIZE pointer.
        let ok = unsafe { GetTextExtentPoint32W(hdc, &self.wide_single[..len], &mut sz) }.as_bool();
        // SAFETY: Restoring previous font object.
        let _ = unsafe { SelectObject(hdc, prev) };
        if !ok {
            return Err(AppError::Win32("GetTextExtentPoint32W", 0));
        }
        let width = sz.cx + metrics.h_padding_px * 2 + 4;
        Ok((width.max(40), metrics.widget_height_px))
    }

    fn render(
        &mut self,
        up: &str,
        down: &str,
        metrics: LayoutMetrics,
        theme: TaskbarTheme,
        units: UnitMode,
    ) -> Result<&DibSurface> {
        let (width, height) = self.measure_size(metrics, units)?;
        self.ensure_surface(width, height)?;
        let font = self.ensure_font(metrics.font_size_px)?;

        let up_len = encode_utf16_into(up, &mut self.wide_up);
        let down_len = encode_utf16_into(down, &mut self.wide_down);
        let single_len = if metrics.mode == LayoutMode::SingleLine {
            format_single_line_utf16(up, down, &mut self.wide_single)
        } else {
            0
        };

        let surface = self
            .surface
            .as_mut()
            .ok_or(AppError::Win32("missing surface", 0))?;
        surface.pixels_mut().fill(0x0000_0000);
        let hdc = surface.hdc();

        // SAFETY: Selecting cached HFONT and setting white text over zeroed DIB so coverage = luminance.
        let prev = unsafe { SelectObject(hdc, HGDIOBJ(font.0)) };
        // SAFETY: Setting transparent text background and white foreground for coverage mask.
        unsafe {
            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(hdc, COLORREF(0x00FF_FFFF));
        }

        let left = metrics.h_padding_px;
        let right = width - metrics.h_padding_px;
        let flags = DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;

        match metrics.mode {
            LayoutMode::TwoLine => {
                let mid = height / 2;
                let mut up_rect = RECT {
                    left,
                    top: metrics.v_padding_px,
                    right,
                    bottom: mid,
                };
                let mut down_rect = RECT {
                    left,
                    top: mid,
                    right,
                    bottom: height - metrics.v_padding_px,
                };
                // SAFETY: Drawing UTF-16 slices into `hdc` with valid RECTs.
                unsafe {
                    DrawTextW(hdc, &mut self.wide_up[..up_len], &mut up_rect, flags);
                    DrawTextW(hdc, &mut self.wide_down[..down_len], &mut down_rect, flags);
                }
            }
            LayoutMode::SingleLine => {
                let mut rect = RECT {
                    left,
                    top: 0,
                    right,
                    bottom: height,
                };
                // SAFETY: Drawing UTF-16 slice into `hdc` with valid RECT.
                unsafe {
                    DrawTextW(hdc, &mut self.wide_single[..single_len], &mut rect, flags);
                }
            }
        }

        // SAFETY: Restoring previous HFONT before modifying DIB pixels directly.
        let _ = unsafe { SelectObject(hdc, prev) };

        let (tr, tg, tb) = theme.text_rgb();
        let tr = u32::from(tr);
        let tg = u32::from(tg);
        let tb = u32::from(tb);

        for px in surface.pixels_mut().iter_mut() {
            let b = *px & 0xFF;
            let g = (*px >> 8) & 0xFF;
            let r = (*px >> 16) & 0xFF;
            let cov = r.max(g).max(b);
            if cov == 0 {
                // Alpha = 1/255 keeps transparent widget hit-testable for right-click & hover.
                *px = 0x0100_0000;
            } else {
                let a = cov.max(1);
                let pr = (tr * a) / 255;
                let pg = (tg * a) / 255;
                let pb = (tb * a) / 255;
                *px = (a << 24) | (pr << 16) | (pg << 8) | pb;
            }
        }

        Ok(surface)
    }
}

/// Writes a 24-bit BMP preview of `surface` composited over the Windows 11 taskbar theme backdrop.
pub fn write_preview_bmp(path: &Path, surface: &DibSurface, theme: TaskbarTheme) -> Result<()> {
    let w = surface.width as usize;
    let h = surface.height as usize;
    let row_stride = (w * 3 + 3) & !3;
    let image_size = row_stride * h;
    let file_size = 54 + image_size;

    let mut out = Vec::with_capacity(file_size);
    // BITMAPFILEHEADER (14 bytes)
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(file_size as u32).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());

    // BITMAPINFOHEADER (40 bytes)
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(h as i32).to_le_bytes()); // positive height = bottom-up BMP
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&(image_size as u32).to_le_bytes());
    out.extend_from_slice(&2835u32.to_le_bytes());
    out.extend_from_slice(&2835u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    let (bg_r, bg_g, bg_b) = theme.preview_backdrop_rgb();
    let pixels = surface.pixels();

    for y in (0..h).rev() {
        let row_start = y * w;
        for x in 0..w {
            let px = pixels[row_start + x];
            let a = (px >> 24) & 0xFF;
            let pr = (px >> 16) & 0xFF;
            let pg = (px >> 8) & 0xFF;
            let pb = px & 0xFF;
            let inv_a = 255 - a;

            let out_b = (pb + (u32::from(bg_b) * inv_a) / 255).min(255) as u8;
            let out_g = (pg + (u32::from(bg_g) * inv_a) / 255).min(255) as u8;
            let out_r = (pr + (u32::from(bg_r) * inv_a) / 255).min(255) as u8;
            out.push(out_b);
            out.push(out_g);
            out.push(out_r);
        }
        while (out.len() - 54) % row_stride != 0 {
            out.push(0);
        }
    }

    let mut file = File::create(path)?;
    file.write_all(&out)?;
    Ok(())
}
