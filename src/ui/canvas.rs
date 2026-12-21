//! A small drawing layer over Direct2D and DirectWrite. Units are device-independent pixels.

use std::cell::RefCell;
use std::collections::HashMap;

use windows::core::{w, Result};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows_numerics::Vector2;

include!(concat!(env!("OUT_DIR"), "/flags.rs"));

#[derive(Clone, Copy, Debug, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w: w.max(0.0), h: h.max(0.0) }
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn inset(&self, d: f32) -> Self {
        Self::new(self.x + d, self.y + d, self.w - 2.0 * d, self.h - 2.0 * d)
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    /// The overlap of two rectangles.
    pub fn clip(&self, to: Rect) -> Self {
        let (x, y) = (self.x.max(to.x), self.y.max(to.y));
        Self::new(x, y, self.right().min(to.right()) - x, self.bottom().min(to.bottom()) - y)
    }
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.right(), bottom: self.bottom() }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy)]
pub struct Font {
    pub size: f32,
    pub bold: bool,
}

pub struct Canvas {
    d2d: ID2D1Factory,
    write: IDWriteFactory,
    imaging: IWICImagingFactory,
    target: Option<ID2D1HwndRenderTarget>,
    formats: RefCell<HashMap<(u32, bool), IDWriteTextFormat>>,
    flags: RefCell<HashMap<&'static str, ID2D1Bitmap>>,
}

fn colour(rgb: u32) -> D2D1_COLOR_F {
    let part = |shift: u32| ((rgb >> shift) & 255) as f32 / 255.0;
    D2D1_COLOR_F { r: part(16), g: part(8), b: part(0), a: 1.0 }
}

impl Canvas {
    pub fn new() -> Result<Self> {
        unsafe {
            Ok(Self {
                d2d: D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
                write: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                imaging: CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?,
                target: None,
                formats: RefCell::default(),
                flags: RefCell::default(),
            })
        }
    }

    pub fn resize(&self, width: u32, height: u32) {
        if let Some(target) = &self.target {
            // On failure the next EndDraw reports it and the target is rebuilt.
            unsafe {
                let _ = target.Resize(&D2D_SIZE_U { width, height });
            }
        }
    }

    /// Forgets the render target, for a lost device or a DPI change.
    pub fn discard(&mut self) {
        self.target = None;
        self.flags.borrow_mut().clear();
    }

    pub fn begin(&mut self, window: HWND, width: u32, height: u32, dpi: f32, background: u32) -> Result<()> {
        if self.target.is_none() {
            let properties = D2D1_RENDER_TARGET_PROPERTIES { dpiX: dpi, dpiY: dpi, ..Default::default() };
            let window_properties = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd: window,
                pixelSize: D2D_SIZE_U { width, height },
                ..Default::default()
            };
            self.target = Some(unsafe { self.d2d.CreateHwndRenderTarget(&properties, &window_properties)? });
        }
        if let Some(target) = &self.target {
            unsafe {
                target.BeginDraw();
                target.Clear(Some(&colour(background)));
            }
        }
        Ok(())
    }

    pub fn end(&mut self) {
        let lost = self.target.as_ref().is_some_and(|t| unsafe { t.EndDraw(None, None) }.is_err());
        if lost {
            self.discard();
        }
    }

    fn brush(&self, rgb: u32) -> Option<(&ID2D1HwndRenderTarget, ID2D1SolidColorBrush)> {
        let target = self.target.as_ref()?;
        let brush = unsafe { target.CreateSolidColorBrush(&colour(rgb), None) }.ok()?;
        Some((target, brush))
    }

    pub fn fill(&self, r: Rect, rgb: u32, radius: f32) {
        if let Some((target, brush)) = self.brush(rgb) {
            let rounded = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
            unsafe { target.FillRoundedRectangle(&rounded, &brush) };
        }
    }

    pub fn stroke(&self, r: Rect, rgb: u32, radius: f32) {
        if let Some((target, brush)) = self.brush(rgb) {
            let rounded = D2D1_ROUNDED_RECT { rect: r.inset(0.5).d2d(), radiusX: radius, radiusY: radius };
            unsafe { target.DrawRoundedRectangle(&rounded, &brush, 1.0, None) };
        }
    }

    pub fn push_clip(&self, r: Rect) {
        if let Some(target) = &self.target {
            unsafe { target.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_ALIASED) };
        }
    }

    pub fn pop_clip(&self) {
        if let Some(target) = &self.target {
            unsafe { target.PopAxisAlignedClip() };
        }
    }

    fn format(&self, font: Font) -> Option<IDWriteTextFormat> {
        let key = ((font.size * 10.0) as u32, font.bold);
        if let Some(f) = self.formats.borrow().get(&key) {
            return Some(f.clone());
        }
        let weight = if font.bold { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
        let format = unsafe {
            self.write.CreateTextFormat(
                w!("Segoe UI"),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                font.size,
                w!("en-us"),
            )
        }
        .ok()?;
        self.formats.borrow_mut().insert(key, format.clone());
        Some(format)
    }

    fn layout(&self, text: &str, font: Font, width: f32, wrap: bool) -> Option<IDWriteTextLayout> {
        let format = self.format(font)?;
        let units: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let layout = self.write.CreateTextLayout(&units, &format, width.max(1.0), 100_000.0).ok()?;
            if !wrap {
                let trimming = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
                let ellipsis = self.write.CreateEllipsisTrimmingSign(&format).ok()?;
                layout.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP).ok()?;
                layout.SetTrimming(&trimming, &ellipsis).ok()?;
            }
            Some(layout)
        }
    }

    /// Width and height the text needs when wrapped to `width`.
    pub fn measure(&self, text: &str, font: Font, width: f32) -> (f32, f32) {
        let mut metrics = DWRITE_TEXT_METRICS::default();
        let measured = self
            .layout(text, font, width, true)
            .is_some_and(|l| unsafe { l.GetMetrics(&mut metrics) }.is_ok());
        if measured {
            (metrics.widthIncludingTrailingWhitespace.ceil(), metrics.height.ceil())
        } else {
            (0.0, font.size * 1.4)
        }
    }

    fn draw(&self, layout: IDWriteTextLayout, x: f32, y: f32, rgb: u32) {
        if let Some((target, brush)) = self.brush(rgb) {
            unsafe {
                target.DrawTextLayout(Vector2 { X: x, Y: y }, &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT)
            };
        }
    }

    /// One line, centred vertically, with an ellipsis when too long.
    pub fn line(&self, text: &str, r: Rect, font: Font, rgb: u32, align: Align) {
        // Previews may contain line breaks.
        let text = text.replace(['\r', '\n'], " ");
        let Some(layout) = self.layout(&text, font, r.w, false) else { return };
        let alignment = match align {
            Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
            Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
        };
        let mut metrics = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = layout.SetTextAlignment(alignment);
            let _ = layout.GetMetrics(&mut metrics);
        }
        self.draw(layout, r.x, r.y + (r.h - metrics.height) / 2.0, rgb);
    }

    /// Wrapped text from the top of `r`.
    pub fn text(&self, text: &str, r: Rect, font: Font, rgb: u32) {
        if let Some(layout) = self.layout(text, font, r.w, true) {
            self.draw(layout, r.x, r.y, rgb);
        }
    }

    fn load_flag(&self, png: &[u8]) -> Result<ID2D1Bitmap> {
        let target = self.target.as_ref().ok_or_else(windows::core::Error::empty)?;
        unsafe {
            let stream = self.imaging.CreateStream()?;
            stream.InitializeFromMemory(png)?;
            let decoder = self.imaging.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)?;
            let converter = self.imaging.CreateFormatConverter()?;
            converter.Initialize(
                &decoder.GetFrame(0)?,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeMedianCut,
            )?;
            target.CreateBitmapFromWicBitmap(&converter, None)
        }
    }

    /// Draws the flag of a two-letter country; false when there is none.
    pub fn flag(&self, iso: &str, r: Rect) -> bool {
        let Ok(at) = FLAGS.binary_search_by(|(code, _)| (*code).cmp(iso)) else { return false };
        let (code, png) = FLAGS[at];
        let cached = self.flags.borrow().get(code).cloned();
        let Some(bitmap) = cached.or_else(|| {
            let loaded = self.load_flag(png).ok()?;
            self.flags.borrow_mut().insert(code, loaded.clone());
            Some(loaded)
        }) else {
            return false;
        };
        if let Some(target) = &self.target {
            unsafe {
                target.DrawBitmap(&bitmap, Some(&r.d2d()), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None)
            };
        }
        true
    }

}
