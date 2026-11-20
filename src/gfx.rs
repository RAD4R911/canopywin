// Rendering: Direct2D on a WARP (software) D3D11 device -> GDI-compatible bitmap -> UpdateLayeredWindow.
// No GPU work at all, and we only draw when something changes or is animating.
use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::ManuallyDrop;
use windows::core::*;
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::util::wide;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct C(pub f32, pub f32, pub f32, pub f32);
impl C {
    pub const fn hex(v: u32) -> C {
        C(((v >> 16) & 255) as f32 / 255.0, ((v >> 8) & 255) as f32 / 255.0, (v & 255) as f32 / 255.0, 1.0)
    }
    pub const fn hexa(v: u32, a: f32) -> C {
        let c = C::hex(v);
        C(c.0, c.1, c.2, a)
    }
    pub fn a(self, a: f32) -> C {
        C(self.0, self.1, self.2, self.3 * a)
    }
    fn d2(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F { r: self.0, g: self.1, b: self.2, a: self.3 }
    }
}
pub const WHITE: C = C(1.0, 1.0, 1.0, 1.0);
pub const BLACK: C = C(0.0, 0.0, 0.0, 1.0);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
impl R {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> R {
        R { x, y, w, h }
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
    pub fn grow(&self, d: f32) -> R {
        R::new(self.x - d, self.y - d, self.w + 2.0 * d, self.h + 2.0 * d)
    }
    fn d2(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    L,
    C,
    Rt,
}

pub struct Font {
    pub size: f32,
    pub weight: i32,
    pub mono: bool,
}
pub const fn f(size: f32, weight: i32) -> Font {
    Font { size, weight, mono: false }
}

pub struct Art {
    pub bmp: ID2D1Bitmap,
    pub small: ID2D1Bitmap,
    pub w: f32,
    pub h: f32,
    pub accent: C,
}

pub struct Surface {
    pub bmp: ID2D1Bitmap1,
    pub w: u32,
    pub h: u32,
}

fn mul(a: &Matrix3x2, b: &Matrix3x2) -> Matrix3x2 {
    Matrix3x2 {
        M11: a.M11 * b.M11 + a.M12 * b.M21,
        M12: a.M11 * b.M12 + a.M12 * b.M22,
        M21: a.M21 * b.M11 + a.M22 * b.M21,
        M22: a.M21 * b.M12 + a.M22 * b.M22,
        M31: a.M31 * b.M11 + a.M32 * b.M21 + b.M31,
        M32: a.M31 * b.M12 + a.M32 * b.M22 + b.M32,
    }
}
fn scale_m(s: f32) -> Matrix3x2 {
    Matrix3x2 { M11: s, M12: 0.0, M21: 0.0, M22: s, M31: 0.0, M32: 0.0 }
}
fn tr_m(x: f32, y: f32) -> Matrix3x2 {
    Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: x, M32: y }
}

pub struct Gfx {
    pub factory: ID2D1Factory1,
    pub dc: ID2D1DeviceContext,
    dc5: Option<ID2D1DeviceContext5>,
    dw: IDWriteFactory,
    wic: IWICImagingFactory,
    brush: ID2D1SolidColorBrush,
    family: Vec<u16>,
    formats: RefCell<HashMap<(u32, i32, bool), (IDWriteTextFormat, IDWriteInlineObject)>>,
    layouts: RefCell<HashMap<(String, u32, i32, bool, u32, u32, bool), IDWriteTextLayout>>,
    svgs: RefCell<HashMap<String, Option<ID2D1SvgDocument>>>,
    base: RefCell<Matrix3x2>,
    pub broken: RefCell<bool>,
}

impl Gfx {
    pub fn new() -> Result<Gfx> {
        unsafe {
            let mut device: Option<ID3D11Device> = None;
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_WARP, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut device), None, None)?;
            let device = device.ok_or(Error::from(E_FAIL))?;
            let dxgi: IDXGIDevice = device.cast()?;
            let opts = D2D1_FACTORY_OPTIONS::default();
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, Some(&opts))?;
            let d2dev = factory.CreateDevice(&dxgi)?;
            let dc = d2dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            dc.SetUnitMode(D2D1_UNIT_MODE_DIPS);
            dc.SetDpi(96.0, 96.0);
            let dc5: Option<ID2D1DeviceContext5> = dc.cast().ok();
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let brush = dc.CreateSolidColorBrush(&WHITE.d2(), None)?;
            // Segoe UI Variable on Windows 11, Segoe UI elsewhere
            let mut family = wide("Segoe UI");
            let mut coll: Option<IDWriteFontCollection> = None;
            if dw.GetSystemFontCollection(&mut coll, false).is_ok() {
                if let Some(c) = coll {
                    let name = wide("Segoe UI Variable Text");
                    let mut idx = 0u32;
                    let mut exists = BOOL(0);
                    if c.FindFamilyName(PCWSTR(name.as_ptr()), &mut idx, &mut exists).is_ok() && exists.as_bool() {
                        family = name;
                    }
                }
            }
            Ok(Gfx {
                factory,
                dc,
                dc5,
                dw,
                wic,
                brush,
                family,
                formats: RefCell::new(HashMap::new()),
                layouts: RefCell::new(HashMap::new()),
                svgs: RefCell::new(HashMap::new()),
                base: RefCell::new(Matrix3x2::identity()),
                broken: RefCell::new(false),
            })
        }
    }

    pub fn surface(&self, w: u32, h: u32) -> Option<Surface> {
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_GDI_COMPATIBLE,
            colorContext: ManuallyDrop::new(None),
        };
        unsafe {
            self.dc
                .CreateBitmap(D2D_SIZE_U { width: w.max(1), height: h.max(1) }, None, 0, &props)
                .ok()
                .map(|bmp| Surface { bmp, w: w.max(1), h: h.max(1) })
        }
    }

    pub fn begin(&self, s: &Surface, scale: f32) {
        unsafe {
            self.dc.SetTarget(&s.bmp);
            self.dc.BeginDraw();
            self.dc.Clear(Some(&C(0.0, 0.0, 0.0, 0.0).d2()));
        }
        *self.base.borrow_mut() = scale_m(scale);
        self.reset();
    }

    /// Copies the frame to the layered window (per-pixel alpha) and ends the frame.
    pub fn present(&self, hwnd: HWND, s: &Surface, x: i32, y: i32) {
        self.present_at(hwnd, s, Some(POINT { x, y }))
    }
    /// same, but leaves the window where it is (the widget can be dragged)
    pub fn present_keep(&self, hwnd: HWND, s: &Surface) {
        self.present_at(hwnd, s, None)
    }
    fn present_at(&self, hwnd: HWND, s: &Surface, pos: Option<POINT>) {
        unsafe {
            let mut ok = false;
            if let Ok(interop) = self.dc.cast::<ID2D1GdiInteropRenderTarget>() {
                if let Ok(hdc) = interop.GetDC(D2D1_DC_INITIALIZE_MODE_COPY) {
                    let size = SIZE { cx: s.w as i32, cy: s.h as i32 };
                    let src = POINT { x: 0, y: 0 };
                    let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
                    ok = UpdateLayeredWindow(hwnd, HDC::default(), pos.as_ref().map(|p| p as *const POINT), Some(&size), hdc, Some(&src), COLORREF(0), Some(&blend), ULW_ALPHA).is_ok();
                    let _ = interop.ReleaseDC(None);
                }
            }
            if self.dc.EndDraw(None, None).is_err() {
                *self.broken.borrow_mut() = true;
            }
            self.dc.SetTarget(None);
            if !ok {
                crate::util::logm("UpdateLayeredWindow failed");
            }
        }
    }

    // ---------- transforms ----------
    pub fn reset(&self) {
        unsafe { self.dc.SetTransform(&*self.base.borrow()) }
    }
    pub fn save(&self) -> Matrix3x2 {
        let mut m = Matrix3x2::default();
        unsafe { self.dc.GetTransform(&mut m) };
        m
    }
    pub fn restore(&self, m: Matrix3x2) {
        unsafe { self.dc.SetTransform(&m) }
    }
    /// translate on top of the current transform
    pub fn translate(&self, x: f32, y: f32) {
        let m = mul(&tr_m(x, y), &self.save());
        unsafe { self.dc.SetTransform(&m) }
    }
    /// scale around a point on top of the current transform (hover/press effects)
    pub fn scale_at(&self, s: f32, cx: f32, cy: f32) {
        let m = mul(&mul(&mul(&tr_m(-cx, -cy), &scale_m(s)), &tr_m(cx, cy)), &self.save());
        unsafe { self.dc.SetTransform(&m) }
    }

    /// rotate (degrees) around a point on top of the current transform
    pub fn rotate_at(&self, deg: f32, cx: f32, cy: f32) {
        let (s, c) = deg.to_radians().sin_cos();
        let rot = Matrix3x2 { M11: c, M12: s, M21: -s, M22: c, M31: 0.0, M32: 0.0 };
        let m = mul(&mul(&mul(&tr_m(-cx, -cy), &rot), &tr_m(cx, cy)), &self.save());
        unsafe { self.dc.SetTransform(&m) }
    }

    fn b(&self, c: C) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&c.d2()) };
        &self.brush
    }

    // ---------- shapes ----------
    pub fn rect(&self, r: R, c: C) {
        unsafe { self.dc.FillRectangle(&r.d2(), self.b(c)) }
    }
    pub fn rrect(&self, r: R, rad: f32, c: C) {
        let rr = D2D1_ROUNDED_RECT { rect: r.d2(), radiusX: rad, radiusY: rad };
        unsafe { self.dc.FillRoundedRectangle(&rr, self.b(c)) }
    }
    pub fn rrect_stroke(&self, r: R, rad: f32, c: C, w: f32) {
        let rr = D2D1_ROUNDED_RECT { rect: r.d2(), radiusX: rad, radiusY: rad };
        unsafe { self.dc.DrawRoundedRectangle(&rr, self.b(c), w, None) }
    }
    pub fn circle(&self, cx: f32, cy: f32, rad: f32, c: C) {
        let e = D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: rad, radiusY: rad };
        unsafe { self.dc.FillEllipse(&e, self.b(c)) }
    }
    pub fn circle_stroke(&self, cx: f32, cy: f32, rad: f32, c: C, w: f32) {
        let e = D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: rad, radiusY: rad };
        unsafe { self.dc.DrawEllipse(&e, self.b(c), w, None) }
    }
    /// progress ring starting at 12 o'clock
    pub fn ring(&self, cx: f32, cy: f32, rad: f32, w: f32, frac: f32, track: C, c: C) {
        self.circle_stroke(cx, cy, rad, track, w);
        let frac = frac.clamp(0.0, 1.0);
        if frac <= 0.001 {
            return;
        }
        unsafe {
            let Ok(path) = self.factory.CreatePathGeometry() else { return };
            let Ok(sink) = path.Open() else { return };
            let a1 = -std::f32::consts::FRAC_PI_2;
            let a2 = a1 + frac.min(0.9999) * std::f32::consts::TAU;
            sink.BeginFigure(D2D_POINT_2F { x: cx + rad * a1.cos(), y: cy + rad * a1.sin() }, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: D2D_POINT_2F { x: cx + rad * a2.cos(), y: cy + rad * a2.sin() },
                size: D2D_SIZE_F { width: rad, height: rad },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: if frac > 0.5 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            let _ = sink.Close();
            let props = D2D1_STROKE_STYLE_PROPERTIES1 { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, ..Default::default() };
            let style = self.factory.CreateStrokeStyle(&props, None).ok().and_then(|s| s.cast::<ID2D1StrokeStyle>().ok());
            self.dc.DrawGeometry(&path, self.b(c), w, style.as_ref());
        }
    }

    /// The island outline: top corners `rt`, bottom corners `rb`.
    pub fn pill_geom(&self, r: R, rt: f32, rb: f32) -> Option<ID2D1Geometry> {
        let rt = rt.clamp(0.0, r.h / 2.0).min(r.w / 2.0);
        let rb = rb.clamp(0.0, r.h / 2.0).min(r.w / 2.0);
        unsafe {
            let path = self.factory.CreatePathGeometry().ok()?;
            let sink = path.Open().ok()?;
            let (l, t, rr, b) = (r.x, r.y, r.x + r.w, r.y + r.h);
            let p = |x: f32, y: f32| D2D_POINT_2F { x, y };
            let arc = |x: f32, y: f32, rad: f32| D2D1_ARC_SEGMENT { point: p(x, y), size: D2D_SIZE_F { width: rad, height: rad }, rotationAngle: 0.0, sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE, arcSize: D2D1_ARC_SIZE_SMALL };
            sink.BeginFigure(p(l + rt, t), D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLine(p(rr - rt, t));
            if rt > 0.01 {
                sink.AddArc(&arc(rr, t + rt, rt));
            }
            sink.AddLine(p(rr, b - rb));
            if rb > 0.01 {
                sink.AddArc(&arc(rr - rb, b, rb));
            }
            sink.AddLine(p(l + rb, b));
            if rb > 0.01 {
                sink.AddArc(&arc(l, b - rb, rb));
            }
            sink.AddLine(p(l, t + rt));
            if rt > 0.01 {
                sink.AddArc(&arc(l + rt, t, rt));
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close().ok()?;
            path.cast().ok()
        }
    }
    pub fn rrect_geom(&self, r: R, rad: f32) -> Option<ID2D1Geometry> {
        let rr = D2D1_ROUNDED_RECT { rect: r.d2(), radiusX: rad, radiusY: rad };
        unsafe { self.factory.CreateRoundedRectangleGeometry(&rr).ok().and_then(|g| g.cast().ok()) }
    }
    pub fn fill_geom(&self, g: &ID2D1Geometry, c: C) {
        unsafe { self.dc.FillGeometry(g, self.b(c), None) }
    }
    pub fn stroke_geom(&self, g: &ID2D1Geometry, c: C, w: f32) {
        unsafe { self.dc.DrawGeometry(g, self.b(c), w, None) }
    }

    /// Clip everything until pop_layer() to a geometry, with an overall opacity.
    pub fn push_layer(&self, g: Option<&ID2D1Geometry>, opacity: f32) {
        let p = D2D1_LAYER_PARAMETERS1 {
            contentBounds: D2D_RECT_F { left: -1e6, top: -1e6, right: 1e6, bottom: 1e6 },
            geometricMask: ManuallyDrop::new(g.cloned()),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Matrix3x2::identity(),
            opacity,
            opacityBrush: ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS1_NONE,
        };
        unsafe { self.dc.PushLayer(&p, None) };
        let _ = ManuallyDrop::into_inner(p.geometricMask);
    }
    pub fn pop_layer(&self) {
        unsafe { self.dc.PopLayer() }
    }
    pub fn clip(&self, r: R) {
        unsafe { self.dc.PushAxisAlignedClip(&r.d2(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) }
    }
    pub fn unclip(&self) {
        unsafe { self.dc.PopAxisAlignedClip() }
    }

    // ---------- text ----------
    fn format(&self, size: f32, weight: i32, mono: bool) -> Option<(IDWriteTextFormat, IDWriteInlineObject)> {
        let key = ((size * 10.0) as u32, weight, mono);
        if let Some(v) = self.formats.borrow().get(&key) {
            return Some(v.clone());
        }
        unsafe {
            let fam = if mono { wide("Consolas") } else { self.family.clone() };
            let loc = wide("en-us");
            let fmt = self.dw.CreateTextFormat(PCWSTR(fam.as_ptr()), None, DWRITE_FONT_WEIGHT(weight), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, PCWSTR(loc.as_ptr())).ok()?;
            let sign = self.dw.CreateEllipsisTrimmingSign(&fmt).ok()?;
            self.formats.borrow_mut().insert(key, (fmt.clone(), sign.clone()));
            Some((fmt, sign))
        }
    }
    fn layout(&self, s: &str, ft: &Font, w: f32, h: f32, align: Align, lines: u32) -> Option<IDWriteTextLayout> {
        let key = (s.to_string(), (ft.size * 10.0) as u32, ft.weight, ft.mono, (w * 4.0) as u32, (h * 4.0) as u32 ^ ((align as u32) << 28) ^ (lines << 24), false);
        if let Some(l) = self.layouts.borrow().get(&key) {
            return Some(l.clone());
        }
        let (fmt, sign) = self.format(ft.size, ft.weight, ft.mono)?;
        let txt: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let l = self.dw.CreateTextLayout(&txt, &fmt, w.max(1.0), h.max(1.0)).ok()?;
            let rtl = crate::util::is_rtl(s);
            let _ = l.SetReadingDirection(if rtl { DWRITE_READING_DIRECTION_RIGHT_TO_LEFT } else { DWRITE_READING_DIRECTION_LEFT_TO_RIGHT });
            let a = match (align, rtl) {
                (Align::C, _) => DWRITE_TEXT_ALIGNMENT_CENTER,
                (Align::L, false) | (Align::Rt, true) => DWRITE_TEXT_ALIGNMENT_LEADING,
                _ => DWRITE_TEXT_ALIGNMENT_TRAILING,
            };
            let _ = l.SetTextAlignment(a);
            let _ = l.SetWordWrapping(if lines > 1 { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP });
            let _ = l.SetParagraphAlignment(if lines > 1 { DWRITE_PARAGRAPH_ALIGNMENT_NEAR } else { DWRITE_PARAGRAPH_ALIGNMENT_CENTER });
            let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
            let _ = l.SetTrimming(&trim, &sign);
            let mut cache = self.layouts.borrow_mut();
            if cache.len() > 400 {
                cache.clear();
            }
            cache.insert(key, l.clone());
            Some(l)
        }
    }
    /// natural width of a single line of text
    pub fn measure(&self, s: &str, ft: &Font) -> f32 {
        if s.is_empty() {
            return 0.0;
        }
        let Some(l) = self.layout(s, ft, 4000.0, ft.size * 2.0, Align::L, 1) else { return 0.0 };
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            if l.GetMetrics(&mut m).is_ok() {
                return m.widthIncludingTrailingWhitespace.ceil();
            }
        }
        0.0
    }
    /// single line, vertically centred in r, trimmed with an ellipsis
    pub fn text(&self, s: &str, r: R, ft: &Font, c: C, align: Align) {
        self.text_lines(s, r, ft, c, align, 1)
    }
    pub fn text_lines(&self, s: &str, r: R, ft: &Font, c: C, align: Align, lines: u32) {
        if s.is_empty() || r.w <= 1.0 {
            return;
        }
        let Some(l) = self.layout(s, ft, r.w, r.h, align, lines) else { return };
        unsafe {
            self.dc.DrawTextLayout(D2D_POINT_2F { x: r.x, y: r.y }, &l, self.b(c), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT | D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }
    pub fn line_count(&self, s: &str, w: f32, ft: &Font) -> u32 {
        let Some(l) = self.layout(s, ft, w, 2000.0, Align::L, 9) else { return 1 };
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            if l.GetMetrics(&mut m).is_ok() {
                return m.lineCount.max(1);
            }
        }
        1
    }

    // ---------- icons ----------
    pub fn icon(&self, svg: &str, x: f32, y: f32, size: f32) {
        let Some(dc5) = &self.dc5 else { return };
        let doc = {
            let mut cache = self.svgs.borrow_mut();
            if cache.len() > 300 {
                cache.clear();
            }
            cache
                .entry(svg.to_string())
                .or_insert_with(|| unsafe {
                    let stream = SHCreateMemStream(Some(svg.as_bytes()))?;
                    dc5.CreateSvgDocument(&stream, D2D_SIZE_F { width: 24.0, height: 24.0 }).ok()
                })
                .clone()
        };
        let Some(doc) = doc else { return };
        let s = size / 24.0;
        unsafe {
            let mut old = Matrix3x2::default();
            self.dc.GetTransform(&mut old);
            self.dc.SetTransform(&mul(&mul(&scale_m(s), &tr_m(x, y)), &old));
            dc5.DrawSvgDocument(&doc);
            self.dc.SetTransform(&old);
        }
    }

    // ---------- images ----------
    pub fn load_art(&self, bytes: &[u8]) -> Option<Art> {
        unsafe {
            let stream = self.wic.CreateStream().ok()?;
            stream.InitializeFromMemory(bytes).ok()?;
            let dec = self.wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
            let frame = dec.GetFrame(0).ok()?;
            let conv = self.wic.CreateFormatConverter().ok()?;
            conv.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut).ok()?;
            let (mut w, mut h) = (0u32, 0u32);
            conv.GetSize(&mut w, &mut h).ok()?;
            if w == 0 || h == 0 {
                return None;
            }
            let bmp = self.dc.CreateBitmapFromWicBitmap(&conv, None).ok()?;
            // tiny copy: blurred background (upscaled) + accent colour
            let n = 6u32;
            let sc = self.wic.CreateBitmapScaler().ok()?;
            // crop to the centre square first so letter-boxed video thumbnails do not tint everything black
            let side = w.min(h);
            let clip = self.wic.CreateBitmapClipper().ok()?;
            let rc = WICRect { X: ((w - side) / 2) as i32, Y: ((h - side) / 2) as i32, Width: side as i32, Height: side as i32 };
            clip.Initialize(&conv, &rc).ok()?;
            sc.Initialize(&clip, n, n, WICBitmapInterpolationModeFant).ok()?;
            let mut px = vec![0u8; (n * n * 4) as usize];
            sc.CopyPixels(std::ptr::null(), n * 4, &mut px).ok()?;
            let small = self.dc.CreateBitmapFromWicBitmap(&sc, None).ok()?;
            Some(Art { bmp: bmp.into(), small: small.into(), w: w as f32, h: h as f32, accent: accent(&px) })
        }
    }
    /// draw a bitmap scaled to cover r, clipped to rounded corners
    pub fn image_cover(&self, bmp: &ID2D1Bitmap, iw: f32, ih: f32, r: R, rad: f32, opacity: f32, smooth: bool) {
        let s = (r.w / iw).max(r.h / ih);
        let (sw, sh) = (r.w / s, r.h / s);
        let src = D2D_RECT_F { left: (iw - sw) / 2.0, top: (ih - sh) / 2.0, right: (iw + sw) / 2.0, bottom: (ih + sh) / 2.0 };
        let g = if rad > 0.0 { self.rrect_geom(r, rad) } else { None };
        if g.is_some() {
            self.push_layer(g.as_ref(), 1.0);
        }
        unsafe {
            self.dc.DrawBitmap(bmp, Some(&r.d2()), opacity, if smooth { D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC } else { D2D1_INTERPOLATION_MODE_LINEAR }, Some(&src), None);
        }
        if g.is_some() {
            self.pop_layer();
        }
    }
}

/// average colour of the art, pushed to be bright and saturated enough to read on black
fn accent(px: &[u8]) -> C {
    let (mut r, mut g, mut b, mut wsum) = (0f32, 0f32, 0f32, 0f32);
    for p in px.chunks(4) {
        let (bb, gg, rr) = (p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0);
        let mx = rr.max(gg).max(bb);
        let mn = rr.min(gg).min(bb);
        let wgt = 0.15 + (mx - mn) * 2.0 + mx * 0.3; // favour colourful pixels
        r += rr * wgt;
        g += gg * wgt;
        b += bb * wgt;
        wsum += wgt;
    }
    if wsum <= 0.0 {
        return C::hex(0x6fc3d0);
    }
    let (r, g, b) = (r / wsum, g / wsum, b / wsum);
    // to HSV, clamp S/V, back
    let mx = r.max(g).max(b);
    let mn = r.min(g).min(b);
    let d = mx - mn;
    if d < 0.06 {
        return C(0.85, 0.87, 0.9, 1.0);
    }
    let hue = if mx == r { ((g - b) / d).rem_euclid(6.0) } else if mx == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
    let s = (d / mx).clamp(0.45, 0.8);
    let v = mx.clamp(0.85, 1.0);
    let c = v * s;
    let x = c * (1.0 - ((hue % 2.0) - 1.0).abs());
    let m = v - c;
    let (r1, g1, b1) = match hue as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    C(r1 + m, g1 + m, b1 + m, 1.0)
}

pub fn cursor_hand() {
    unsafe {
        if let Ok(c) = LoadCursorW(None, IDC_HAND) {
            SetCursor(c);
        }
    }
}
pub fn cursor_arrow() {
    unsafe {
        if let Ok(c) = LoadCursorW(None, IDC_ARROW) {
            SetCursor(c);
        }
    }
}
