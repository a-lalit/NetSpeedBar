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
    DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CENTER, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE,
    DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, HBITMAP, HDC, HFONT, HGDIOBJ,
    OUT_DEFAULT_PRECIS, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_DWORD, RegCloseKey, RegGetValueW, RegOpenKeyExW,
};
use windows::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow};
use windows::core::{PCWSTR, w};

use crate::draw::{TextAlign, TextCmdList, TextDrawCmd, render_taskbar_strip, taskbar_widget_size};
use crate::error::{AppError, Result};
use crate::format::UnitMode;
use crate::history::ResourceHistory;
use crate::layout::{LayoutMetrics, LayoutMode};
use crate::resources::{DisplayMode, ResourceSnapshot};
use crate::theme::{Rgba, StyleOptions, StyleTheme};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskbarTheme {
    Dark,
    Light,
}

impl TaskbarTheme {
    pub fn text_rgb(self) -> (u8, u8, u8) {
        match self {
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

    pub const fn is_light(self) -> bool {
        matches!(self, Self::Light)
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
    fn measure_size(
        &mut self,
        metrics: LayoutMetrics,
        style: StyleTheme,
        display_mode: DisplayMode,
    ) -> Result<(i32, i32)>;
    #[allow(clippy::too_many_arguments)]
    fn render(
        &mut self,
        metrics: LayoutMetrics,
        theme: TaskbarTheme,
        style: StyleTheme,
        display_mode: DisplayMode,
        units: UnitMode,
        options: StyleOptions,
        snap: &ResourceSnapshot,
        history: &ResourceHistory,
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

// ============================================================================
// Reusable GDI crisp alpha-composited text overlay for styled DIB surfaces
// ============================================================================

struct FontCacheEntry {
    size_px: i32,
    bold: bool,
    mono: bool,
    font: HFONT,
}

impl Drop for FontCacheEntry {
    fn drop(&mut self) {
        if !self.font.is_invalid() {
            // SAFETY: `self.font` was created via CreateFontW and is owned by FontCacheEntry.
            let _ = unsafe { DeleteObject(HGDIOBJ(self.font.0)) };
        }
    }
}

/// Caches GDI fonts + a scratch coverage DIB to composite crisp colored text onto any `DibSurface`
/// without heap allocations per tick.
pub struct GdiTextOverlay {
    fonts: Vec<FontCacheEntry>,
    mask: Option<DibSurface>,
    wide_buf: [u16; 96],
}

impl Default for GdiTextOverlay {
    fn default() -> Self {
        Self::new()
    }
}

impl GdiTextOverlay {
    pub fn new() -> Self {
        Self {
            fonts: Vec::with_capacity(12),
            mask: None,
            wide_buf: [0; 96],
        }
    }

    fn get_or_create_font(&mut self, size_px: i32, bold: bool, mono: bool) -> Result<HFONT> {
        let size_px = size_px.clamp(8, 48);
        if let Some(entry) = self
            .fonts
            .iter()
            .find(|e| e.size_px == size_px && e.bold == bold && e.mono == mono)
        {
            return Ok(entry.font);
        }
        let weight = if bold { 600 } else { 400 };
        let face = if mono {
            w!("Consolas")
        } else {
            w!("Segoe UI Variable Text")
        };
        // SAFETY: Creating antialiased GDI font; owned by FontCacheEntry.
        let font = unsafe {
            CreateFontW(
                -size_px,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                0,
                face,
            )
        };
        if font.is_invalid() {
            return Err(AppError::Win32("CreateFontW", 0));
        }
        self.fonts.push(FontCacheEntry {
            size_px,
            bold,
            mono,
            font,
        });
        Ok(font)
    }

    fn ensure_mask(&mut self, width: i32, height: i32) -> Result<()> {
        let need = match &self.mask {
            Some(m) => m.width != width || m.height != height,
            None => true,
        };
        if need {
            self.mask = Some(DibSurface::new(width, height)?);
        }
        Ok(())
    }

    /// Composites all `TextDrawCmd` entries onto `target` with proper premultiplied alpha blending.
    pub fn composite_cmds(&mut self, target: &mut DibSurface, cmds: &[TextDrawCmd]) -> Result<()> {
        if cmds.is_empty() {
            return Ok(());
        }
        let w = target.width;
        let h = target.height;
        self.ensure_mask(w, h)?;

        for cmd in cmds {
            let len = encode_utf16_into(cmd.text.as_str(), &mut self.wide_buf);
            if len == 0 {
                continue;
            }
            let font = self.get_or_create_font(cmd.font_px, cmd.bold, cmd.mono)?;
            let mask = self
                .mask
                .as_mut()
                .ok_or(AppError::Win32("missing text mask", 0))?;

            let x0 = cmd.rect.left.clamp(0, w);
            let y0 = cmd.rect.top.clamp(0, h);
            let x1 = cmd.rect.right.clamp(0, w);
            let y1 = cmd.rect.bottom.clamp(0, h);
            if x1 <= x0 || y1 <= y0 {
                continue;
            }

            // Clear only the bounding box in the mask DIB.
            let m_pixels = mask.pixels_mut();
            let stride = w as usize;
            for y in y0..y1 {
                let row = y as usize * stride;
                m_pixels[row + x0 as usize..row + x1 as usize].fill(0);
            }

            let hdc = mask.hdc();
            // SAFETY: Selecting cached HFONT and drawing white coverage mask into `mask`.
            let prev = unsafe { SelectObject(hdc, HGDIOBJ(font.0)) };
            // SAFETY: Setting transparent background and white ink for alpha coverage extraction.
            unsafe {
                SetBkMode(hdc, TRANSPARENT);
                SetTextColor(hdc, COLORREF(0x00FF_FFFF));
            }
            let align_flag = match cmd.align {
                TextAlign::Left => DT_LEFT,
                TextAlign::Center => DT_CENTER,
                TextAlign::Right => DT_RIGHT,
            };
            let mut rc = RECT {
                left: x0,
                top: y0,
                right: x1,
                bottom: y1,
            };
            // SAFETY: Drawing UTF-16 text slice into `hdc` inside valid `rc`.
            unsafe {
                DrawTextW(
                    hdc,
                    &mut self.wide_buf[..len],
                    &mut rc,
                    align_flag | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
            }
            // SAFETY: Restoring previous HFONT before reading mask pixels.
            let _ = unsafe { SelectObject(hdc, prev) };

            let src_pixels = mask.pixels();
            let dst_pixels = target.pixels_mut();
            blend_text_mask(src_pixels, dst_pixels, stride, x0, y0, x1, y1, cmd.color);
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn measure_cmd_size(&mut self, cmd: &TextDrawCmd) -> Result<(i32, i32)> {
        let len = encode_utf16_into(cmd.text.as_str(), &mut self.wide_buf);
        if len == 0 {
            return Ok((0, 0));
        }
        self.ensure_mask(16, 16)?;
        let font = self.get_or_create_font(cmd.font_px, cmd.bold, cmd.mono)?;
        let mask = self
            .mask
            .as_ref()
            .ok_or(AppError::Win32("missing text mask", 0))?;
        let hdc = mask.hdc();
        // SAFETY: Selecting cached HFONT to measure UTF-16 text extent with DT_CALCRECT.
        let prev = unsafe { SelectObject(hdc, HGDIOBJ(font.0)) };
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: Measuring valid UTF-16 slice in owned `hdc`.
        unsafe {
            DrawTextW(
                hdc,
                &mut self.wide_buf[..len],
                &mut rc,
                windows::Win32::Graphics::Gdi::DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
            );
        }
        // SAFETY: Restoring previous HFONT.
        let _ = unsafe { SelectObject(hdc, prev) };
        Ok((rc.right - rc.left, rc.bottom - rc.top))
    }
}

#[allow(clippy::too_many_arguments)]
fn blend_text_mask(
    mask: &[u32],
    dst: &mut [u32],
    stride: usize,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    color: Rgba,
) {
    let cr = u32::from(color.r);
    let cg = u32::from(color.g);
    let cb = u32::from(color.b);
    let ca = u32::from(color.a);

    for y in y0..y1 {
        let row = y as usize * stride;
        for x in x0..x1 {
            let idx = row + x as usize;
            let px = mask[idx];
            let cov = (px & 0xFF).max((px >> 8) & 0xFF).max((px >> 16) & 0xFF);
            if cov == 0 {
                continue;
            }
            let sa = (cov * ca) / 255;
            if sa == 0 {
                continue;
            }
            let sr = (cr * sa) / 255;
            let sg = (cg * sa) / 255;
            let sb = (cb * sa) / 255;

            let d = dst[idx];
            let da = (d >> 24) & 0xFF;
            let dr = (d >> 16) & 0xFF;
            let dg = (d >> 8) & 0xFF;
            let db = d & 0xFF;
            let inv = 255 - sa;

            let oa = (sa + (da * inv) / 255).min(255);
            let or = (sr + (dr * inv) / 255).min(255);
            let og = (sg + (dg * inv) / 255).min(255);
            let ob = (sb + (db * inv) / 255).min(255);
            dst[idx] = (oa << 24) | (or << 16) | (og << 8) | ob;
        }
    }
}

// ============================================================================
// GDI + Vector Canvas Renderer (default lightweight v2 renderer)
// ============================================================================

pub struct GdiRenderer {
    surface: Option<DibSurface>,
    text_overlay: GdiTextOverlay,
    text_cmds: TextCmdList,
}

impl Default for GdiRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl GdiRenderer {
    pub fn new() -> Self {
        Self {
            surface: None,
            text_overlay: GdiTextOverlay::new(),
            text_cmds: TextCmdList::new(),
        }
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

    fn measure_size(
        &mut self,
        metrics: LayoutMetrics,
        style: StyleTheme,
        display_mode: DisplayMode,
    ) -> Result<(i32, i32)> {
        Ok(taskbar_widget_size(metrics, style, display_mode))
    }

    fn render(
        &mut self,
        metrics: LayoutMetrics,
        theme: TaskbarTheme,
        style: StyleTheme,
        display_mode: DisplayMode,
        units: UnitMode,
        options: StyleOptions,
        snap: &ResourceSnapshot,
        history: &ResourceHistory,
    ) -> Result<&DibSurface> {
        let (width, height) = self.measure_size(metrics, style, display_mode)?;
        self.ensure_surface(width, height)?;

        let surface = self
            .surface
            .as_mut()
            .ok_or(AppError::Win32("missing surface", 0))?;

        render_taskbar_strip(
            surface.pixels_mut(),
            width,
            height,
            metrics,
            style,
            display_mode,
            theme.is_light(),
            units,
            snap,
            history,
            options,
            &mut self.text_cmds,
        );

        self.text_overlay
            .composite_cmds(surface, self.text_cmds.as_slice())?;

        Ok(surface)
    }
}

// ============================================================================
// Direct2D + DirectWrite Renderer (optional --backend d2d)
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
    text_overlay: GdiTextOverlay,
    text_cmds: TextCmdList,
    wide_buf: [u16; 96],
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
            text_overlay: GdiTextOverlay::new(),
            text_cmds: TextCmdList::new(),
            wide_buf: [0; 96],
        })
    }

    fn ensure_text_format(&mut self, font_size_px: i32) -> Result<IDWriteTextFormat> {
        if let Some((cached_px, fmt)) = &self.text_format
            && *cached_px == font_size_px
        {
            return Ok(fmt.clone());
        }
        // SAFETY: Creating DirectWrite text format for Segoe UI Variable Text.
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
        // SAFETY: Setting trailing/center alignment on DirectWrite text format.
        unsafe {
            fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING)
                .map_err(|e| AppError::Win32("SetTextAlignment", e.code().0 as u32))?;
            fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)
                .map_err(|e| AppError::Win32("SetParagraphAlignment", e.code().0 as u32))?;
        }
        self.text_format = Some((font_size_px, fmt.clone()));
        Ok(fmt)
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

impl Renderer for D2dRenderer {
    fn name(&self) -> &'static str {
        "d2d"
    }

    fn measure_size(
        &mut self,
        metrics: LayoutMetrics,
        style: StyleTheme,
        display_mode: DisplayMode,
    ) -> Result<(i32, i32)> {
        if style == StyleTheme::Classic && display_mode == DisplayMode::NetSpeedOnly {
            let fmt = self.ensure_text_format(metrics.font_size_px)?;
            let sample = if metrics.mode == LayoutMode::TwoLine {
                "↑ 999.9 MB/s"
            } else {
                "↑ 999.9 MB/s  ↓ 999.9 MB/s"
            };
            let len = encode_utf16_into(sample, &mut self.wide_buf);
            // SAFETY: Measuring reference text layout via DirectWrite.
            let layout = unsafe {
                self.dwrite_factory
                    .CreateTextLayout(&self.wide_buf[..len], &fmt, 1000.0, 200.0)
            }
            .map_err(|e| AppError::Win32("CreateTextLayout", e.code().0 as u32))?;
            let mut tm = DWRITE_TEXT_METRICS::default();
            // SAFETY: Reading DirectWrite layout metrics.
            unsafe { layout.GetMetrics(&mut tm) }
                .map_err(|e| AppError::Win32("GetMetrics", e.code().0 as u32))?;
            let w = tm.widthIncludingTrailingWhitespace.max(tm.width).ceil() as i32
                + metrics.h_padding_px * 2;
            return Ok((w.max(40), metrics.widget_height_px));
        }
        Ok(taskbar_widget_size(metrics, style, display_mode))
    }

    fn render(
        &mut self,
        metrics: LayoutMetrics,
        theme: TaskbarTheme,
        style: StyleTheme,
        display_mode: DisplayMode,
        units: UnitMode,
        options: StyleOptions,
        snap: &ResourceSnapshot,
        history: &ResourceHistory,
    ) -> Result<&DibSurface> {
        let (width, height) = self.measure_size(metrics, style, display_mode)?;
        self.ensure_surface(width, height)?;

        if style == StyleTheme::Classic && display_mode == DisplayMode::NetSpeedOnly {
            let fmt = self.ensure_text_format(metrics.font_size_px)?;
            let brush = self.ensure_brush(theme)?;
            let surface = self
                .surface
                .as_mut()
                .ok_or(AppError::Win32("missing surface", 0))?;
            render_taskbar_strip(
                surface.pixels_mut(),
                width,
                height,
                metrics,
                style,
                display_mode,
                theme.is_light(),
                units,
                snap,
                history,
                options,
                &mut self.text_cmds,
            );
            let bind_rect = RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            };
            // SAFETY: Binding memory DIB DC to D2D DC render target.
            unsafe { self.target.BindDC(surface.hdc(), &bind_rect) }
                .map_err(|e| AppError::Win32("BindDC", e.code().0 as u32))?;
            // SAFETY: BeginDraw -> DrawText for each emitted command -> EndDraw.
            unsafe {
                self.target.BeginDraw();
                for cmd in self.text_cmds.as_slice() {
                    let len = encode_utf16_into(cmd.text.as_str(), &mut self.wide_buf);
                    let r = D2D_RECT_F {
                        left: cmd.rect.left as f32,
                        top: cmd.rect.top as f32,
                        right: cmd.rect.right as f32,
                        bottom: cmd.rect.bottom as f32,
                    };
                    self.target.DrawText(
                        &self.wide_buf[..len],
                        &fmt,
                        &r,
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
                self.target
                    .EndDraw(None, None)
                    .map_err(|e| AppError::Win32("EndDraw", e.code().0 as u32))?;
            }
            return Ok(surface);
        }

        let surface = self
            .surface
            .as_mut()
            .ok_or(AppError::Win32("missing surface", 0))?;
        render_taskbar_strip(
            surface.pixels_mut(),
            width,
            height,
            metrics,
            style,
            display_mode,
            theme.is_light(),
            units,
            snap,
            history,
            options,
            &mut self.text_cmds,
        );
        self.text_overlay
            .composite_cmds(surface, self.text_cmds.as_slice())?;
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
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(file_size as u32).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());

    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(h as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::{FLYOUT_HEIGHT_DIP, FLYOUT_WIDTH_DIP, FlyoutView, render_resource_flyout};
    use crate::layout::compute_layout_metrics;
    use crate::resources::{DiskSnapshot, MemorySnapshot, SessionStats};
    use crate::theme::StyleOptions;

    #[test]
    fn all_styles_modes_dpis_fit_without_clipping() {
        let mut overlay = GdiTextOverlay::new();
        let mut cmds = TextCmdList::new();
        let snap = ResourceSnapshot {
            cpu_pct: 100.0,
            cpu_user_pct: 68.0,
            cpu_system_pct: 32.0,
            memory: MemorySnapshot::from_totals(16 * 1024 * 1024 * 1024, 0),
            disk: DiskSnapshot {
                activity_pct: 100.0,
                read_bps: 120_000_000.0,
                write_bps: 45_000_000.0,
                volume_used_bytes: 256 * 1024 * 1024 * 1024,
                volume_total_bytes: 512 * 1024 * 1024 * 1024,
                volume_used_pct: 50.0,
            },
            net_up_bps: 12.4 * 1024.0 * 1024.0,
            net_down_bps: 148.0 * 1024.0 * 1024.0,
            net_total_in_bytes: 9_850_000_000,
            net_total_out_bytes: 1_420_000_000,
            net_link_up: true,
        };
        let mut hist = ResourceHistory::new();
        hist.push_sample(80.0, 50.0, 30.0, 100.0, 100.0, 148_000_000.0, 12_400_000.0);
        let options = StyleOptions::default();
        let session = SessionStats::default();
        let flyout_view = FlyoutView {
            snap: &snap,
            history: &hist,
            session,
            adapters: &[],
            rates: &[],
            options,
            usage: None,
            latency: None,
        };

        for style in StyleTheme::ALL {
            for mode in [
                DisplayMode::ResourceMonitor,
                DisplayMode::CompactPill,
                DisplayMode::NetSpeedOnly,
            ] {
                for &dpi in &[96u32, 144, 192] {
                    for &tb_dip in &[48i32, 32] {
                        let tb_px = ((tb_dip * dpi as i32) + 48) / 96;
                        for &prefer_two in &[true, false] {
                            let metrics = compute_layout_metrics(tb_px, dpi, prefer_two);
                            let (w, h) = taskbar_widget_size(metrics, style, mode);
                            let mut pixels = vec![0u32; (w * h) as usize];
                            for &units in &[UnitMode::Bytes, UnitMode::Bits] {
                                render_taskbar_strip(
                                    &mut pixels,
                                    w,
                                    h,
                                    metrics,
                                    style,
                                    mode,
                                    false,
                                    units,
                                    &snap,
                                    &hist,
                                    options,
                                    &mut cmds,
                                );
                                for cmd in cmds.as_slice() {
                                    let (tw, _th) =
                                        overlay.measure_cmd_size(cmd).expect("measure_cmd_size");
                                    assert!(
                                        tw <= cmd.rect.width(),
                                        "CLIPPED strip text {:?} (tw={} > rect_w={}) style={:?} mode={:?} layout={:?} dpi={} tb_dip={} units={:?}",
                                        cmd.text.as_str(),
                                        tw,
                                        cmd.rect.width(),
                                        style,
                                        mode,
                                        metrics.mode,
                                        dpi,
                                        tb_dip,
                                        units,
                                    );
                                }
                            }
                        }
                    }
                }
            }

            // Also verify flyout text widths across all styles at 96 & 144 DPI.
            for &dpi in &[96u32, 144] {
                let scale = dpi as i32;
                let fw = (FLYOUT_WIDTH_DIP * scale + 48) / 96;
                let fh = (FLYOUT_HEIGHT_DIP * scale + 48) / 96;
                let mut fbuf = vec![0u32; (fw * fh) as usize];
                render_resource_flyout(
                    &mut fbuf,
                    fw,
                    fh,
                    dpi,
                    style,
                    false,
                    UnitMode::Bytes,
                    &flyout_view,
                    &mut cmds,
                );
                for cmd in cmds.as_slice() {
                    let (tw, _th) = overlay
                        .measure_cmd_size(cmd)
                        .expect("measure_cmd_size flyout");
                    assert!(
                        tw <= cmd.rect.width(),
                        "CLIPPED flyout text {:?} (tw={} > rect_w={}) style={:?} dpi={}",
                        cmd.text.as_str(),
                        tw,
                        cmd.rect.width(),
                        style,
                        dpi,
                    );
                }
            }
        }
    }
}
