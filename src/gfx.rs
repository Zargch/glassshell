// Dibujo: Direct2D por software sobre un unico render target compartido (no carga el driver de la
// GPU y mantiene la RAM al minimo), tema claro/oscuro, fuentes, vidrio y figuras.
use crate::config::cfg;
use crate::util::*;
use std::collections::HashMap;
use std::mem::ManuallyDrop;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, Interface, w};
use windows_numerics::{Matrix3x2, Vector2};

pub type Rt = ID2D1RenderTarget;
pub type Color = D2D1_COLOR_F;
pub type RectF = D2D_RECT_F;

pub struct Gfx {
    pub d2d: ID2D1Factory1,
    pub dw: IDWriteFactory,
    pub wic: IWICImagingFactory,
    pub rt: ID2D1DCRenderTarget,
    pub dc: ID2D1DeviceContext,
    brush: Option<ID2D1SolidColorBrush>,
    fonts: HashMap<(i32, i32, bool), IDWriteTextFormat>,
    symbols: HashMap<i32, IDWriteTextFormat>,
    families: HashMap<String, bool>,
}
static GFX: Ui<Option<Gfx>> = Ui::new(None);
pub fn gfx() -> &'static mut Gfx {
    GFX.get().as_mut().expect("gfx")
}

pub fn init() {
    unsafe {
        let d2d: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).expect("d2d");
        let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).expect("dwrite");
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).expect("wic");
        let s = *SCALE.get();
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0 * s,
            dpiY: 96.0 * s,
            ..Default::default()
        };
        let rt = d2d.CreateDCRenderTarget(&props).expect("rt");
        rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let dc: ID2D1DeviceContext = rt.cast().expect("dc");
        *GFX.get() = Some(Gfx { d2d, dw, wic, rt, dc, brush: None, fonts: HashMap::new(), symbols: HashMap::new(), families: HashMap::new() });
    }
}

/// El render target compartido como `ID2D1RenderTarget`.
pub fn rt() -> &'static Rt {
    &gfx().rt
}

// ---------------------------------------------------------------- tema
#[derive(Clone, Copy, Default)]
pub struct Theme {
    pub dark: bool,
    pub text: Color,
    pub text_dim: Color,
    pub tint: Color,
    pub rim: Color,
    pub accent: Color,
    pub hover: Color,
    pub sep: Color,
    pub pill: Color,
}
static THEME: Ui<Theme> = Ui::new(Theme {
    dark: false,
    text: C0,
    text_dim: C0,
    tint: C0,
    rim: C0,
    accent: C0,
    hover: C0,
    sep: C0,
    pill: C0,
});
const C0: Color = Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
pub fn th() -> &'static Theme {
    THEME.get()
}

pub fn load_theme() {
    let mut v: u32 = 1;
    let mut sz = 4u32;
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut _ as _),
            Some(&mut sz),
        );
    }
    let o = clamp(cfg().glass_opacity as f32 / 100.0, 0.0, 1.0);
    let t = THEME.get();
    t.dark = v == 0;
    if t.dark {
        t.text = rgba(255, 255, 255, 0.92);
        t.text_dim = rgba(255, 255, 255, 0.55);
        t.tint = rgba(28, 28, 30, 0.18 + 0.62 * o);
        t.rim = rgba(255, 255, 255, 0.22);
        t.accent = accent_color().unwrap_or(rgba(10, 132, 255, 1.0));
        t.hover = rgba(255, 255, 255, 0.12);
        t.sep = rgba(255, 255, 255, 0.14);
        t.pill = rgba(44, 44, 46, 0.92);
    } else {
        t.text = rgba(0, 0, 0, 0.85);
        t.text_dim = rgba(0, 0, 0, 0.5);
        t.tint = rgba(255, 255, 255, 0.12 + 0.6 * o);
        t.rim = rgba(255, 255, 255, 0.65);
        t.accent = accent_color().unwrap_or(rgba(0, 122, 255, 1.0));
        t.hover = rgba(0, 0, 0, 0.07);
        t.sep = rgba(0, 0, 0, 0.11);
        t.pill = rgba(246, 246, 246, 0.94);
    }
}

/// Color de enfasis elegido en Windows (Personalizacion > Colores).
fn accent_color() -> Option<Color> {
    let mut v: u32 = 0;
    let mut sz = 4u32;
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\DWM"),
            w!("AccentColor"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut _ as _),
            Some(&mut sz),
        )
        .is_ok()
    };
    // ABGR
    ok.then(|| rgba((v & 0xFF) as u8, ((v >> 8) & 0xFF) as u8, ((v >> 16) & 0xFF) as u8, 1.0))
}

// ---------------------------------------------------------------- colores y rectangulos
pub const fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color {
    Color { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a }
}
pub fn color_f(r: f32, g: f32, b: f32, a: f32) -> Color {
    Color { r, g, b, a }
}
pub fn with_a(mut c: Color, a: f32) -> Color {
    c.a *= a;
    c
}
pub fn rect(l: f32, t: f32, r: f32, b: f32) -> RectF {
    RectF { left: l, top: t, right: r, bottom: b }
}
pub fn pt(x: f32, y: f32) -> Vector2 {
    Vector2 { x, y }
}
pub fn rr(r: RectF, rad: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: r, radiusX: rad, radiusY: rad }
}
pub fn ellipse(cx: f32, cy: f32, rx: f32, ry: f32) -> D2D1_ELLIPSE {
    D2D1_ELLIPSE { point: pt(cx, cy), radiusX: rx, radiusY: ry }
}
pub fn inside(r: &RectF, x: f32, y: f32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

// ---------------------------------------------------------------- texto
fn font_exists(fam: &str) -> bool {
    let g = gfx();
    if let Some(&b) = g.families.get(fam) {
        return b;
    }
    let mut exists = windows_core::BOOL(0);
    unsafe {
        let mut col: Option<IDWriteFontCollection> = None;
        if g.dw.GetSystemFontCollection(&mut col, false).is_ok() {
            if let Some(col) = col {
                let mut idx = 0u32;
                let _ = col.FindFamilyName(&HSTRING::from(fam), &mut idx, &mut exists);
            }
        }
    }
    g.families.insert(fam.to_string(), exists.as_bool());
    exists.as_bool()
}

pub const W_NORMAL: DWRITE_FONT_WEIGHT = DWRITE_FONT_WEIGHT_NORMAL;
pub const W_MEDIUM: DWRITE_FONT_WEIGHT = DWRITE_FONT_WEIGHT_MEDIUM;
pub const W_SEMI: DWRITE_FONT_WEIGHT = DWRITE_FONT_WEIGHT_SEMI_BOLD;
pub const W_BOLD: DWRITE_FONT_WEIGHT = DWRITE_FONT_WEIGHT_BOLD;

pub fn font(size: f32, w: DWRITE_FONT_WEIGHT) -> IDWriteTextFormat {
    font_ex(size, w, false)
}
/// Formato de texto (en cache). Usa la fuente configurada; si no esta instalada, Inter o Segoe UI.
pub fn font_ex(size: f32, w: DWRITE_FONT_WEIGHT, display: bool) -> IDWriteTextFormat {
    let key = ((size * 10.0) as i32, w.0, display);
    if let Some(f) = gfx().fonts.get(&key) {
        return f.clone();
    }
    let c = cfg();
    let fam = if display { c.font_display.clone() } else { c.font.clone() };
    let mut cands = vec![fam];
    cands.extend(["Segoe UI Variable Text".to_string(), "Inter".to_string(), "Segoe UI".to_string()]);
    let fam = cands.into_iter().find(|f| font_exists(f)).unwrap_or_else(|| "Segoe UI".into());
    unsafe {
        let g = gfx();
        let f = g
            .dw
            .CreateTextFormat(&HSTRING::from(fam), None, w, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!(""))
            .expect("font");
        let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        let tr = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
        if let Ok(ell) = g.dw.CreateEllipsisTrimmingSign(&f) {
            let _ = f.SetTrimming(&tr, &ell);
        }
        g.fonts.insert(key, f.clone());
        f
    }
}

/// Pincel solido compartido: se cambia de color en cada uso (como en el original).
pub fn brush(c: Color) -> ID2D1SolidColorBrush {
    let g = gfx();
    if g.brush.is_none() {
        g.brush = unsafe { g.rt.CreateSolidColorBrush(&c, None).ok() };
    }
    let b = g.brush.as_ref().unwrap();
    unsafe {
        b.SetColor(&c);
        b.SetOpacity(1.0);
    }
    b.clone()
}

pub fn text_width(s: &str, f: &IDWriteTextFormat) -> f32 {
    let t = w16(s);
    unsafe {
        let Ok(l) = gfx().dw.CreateTextLayout(&t, f, 10000.0, 1000.0) else { return 0.0 };
        let mut m = DWRITE_TEXT_METRICS::default();
        let _ = l.GetMetrics(&mut m);
        m.widthIncludingTrailingWhitespace
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}
pub fn draw_text(rt: &Rt, s: &str, f: &IDWriteTextFormat, r: RectF, c: Color, a: Align) {
    draw_text_v(rt, s, f, r, c, a, true);
}
pub fn draw_text_v(rt: &Rt, s: &str, f: &IDWriteTextFormat, r: RectF, c: Color, a: Align, vcenter: bool) {
    let t = w16(s);
    unsafe {
        let _ = f.SetTextAlignment(match a {
            Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
            Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
        });
        let _ = f.SetParagraphAlignment(if vcenter { DWRITE_PARAGRAPH_ALIGNMENT_CENTER } else { DWRITE_PARAGRAPH_ALIGNMENT_NEAR });
        rt.DrawText(&t, f, &r, &brush(c), D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
    }
}
/// Texto con varias lineas (ajuste de linea), alineado arriba.
pub fn draw_text_wrap(rt: &Rt, s: &str, f: &IDWriteTextFormat, r: RectF, c: Color) {
    unsafe {
        let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
    }
    draw_text_v(rt, s, f, r, c, Align::Left, false);
    unsafe {
        let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    }
}

/// Glifo de Segoe Fluent Icons (o MDL2 en Windows 10).
pub fn draw_symbol(rt: &Rt, glyph: &str, r: RectF, size: f32, c: Color) {
    let k = (size * 10.0) as i32;
    let g = gfx();
    if !g.symbols.contains_key(&k) {
        let fam = if font_exists("Segoe Fluent Icons") { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" };
        unsafe {
            if let Ok(f) = g.dw.CreateTextFormat(&HSTRING::from(fam), None, W_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("")) {
                let _ = f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                g.symbols.insert(k, f);
            }
        }
    }
    if let Some(f) = g.symbols.get(&k) {
        let t = w16(glyph);
        unsafe { rt.DrawText(&t, f, &r, &brush(c), D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL) };
    }
}

// ---------------------------------------------------------------- figuras
pub fn fill_round(rt: &Rt, r: RectF, rad: f32, c: Color) {
    unsafe {
        if rad <= 0.0 {
            rt.FillRectangle(&r, &brush(c));
        } else {
            rt.FillRoundedRectangle(&rr(r, rad), &brush(c));
        }
    }
}
pub fn stroke_round(rt: &Rt, r: RectF, rad: f32, c: Color, w: f32) {
    unsafe { rt.DrawRoundedRectangle(&rr(r, rad), &brush(c), w, None) };
}
pub fn fill_rect(rt: &Rt, r: RectF, c: Color) {
    unsafe { rt.FillRectangle(&r, &brush(c)) };
}
pub fn fill_ellipse(rt: &Rt, cx: f32, cy: f32, rx: f32, ry: f32, c: Color) {
    unsafe { rt.FillEllipse(&ellipse(cx, cy, rx, ry), &brush(c)) };
}
pub fn stroke_ellipse(rt: &Rt, cx: f32, cy: f32, rx: f32, ry: f32, c: Color, w: f32) {
    unsafe { rt.DrawEllipse(&ellipse(cx, cy, rx, ry), &brush(c), w, None) };
}
pub fn line(rt: &Rt, x0: f32, y0: f32, x1: f32, y1: f32, c: Color, w: f32) {
    unsafe { rt.DrawLine(pt(x0, y0), pt(x1, y1), &brush(c), w, None) };
}

pub fn linear_brush(rt: &Rt, p0: Vector2, p1: Vector2, stops: &[(f32, Color)]) -> Option<ID2D1LinearGradientBrush> {
    let gs: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|&(position, color)| D2D1_GRADIENT_STOP { position, color }).collect();
    unsafe {
        let col = rt.CreateGradientStopCollection(&gs, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok()?;
        rt.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: p0, endPoint: p1 }, None, &col).ok()
    }
}

/// Vidrio: tinte + brillo superior + borde de luz.
pub fn draw_glass(rt: &Rt, r: RectF, rad: f32, tint_boost: f32) {
    let t = th();
    let mut tint = t.tint;
    tint.a = clamp(tint.a + tint_boost, 0.0, 1.0);
    fill_round(rt, r, rad, tint);
    if let Some(lg) = linear_brush(
        rt,
        pt(0.0, r.top),
        pt(0.0, r.top + (r.bottom - r.top) * 0.5),
        &[(0.0, rgba(255, 255, 255, if t.dark { 0.07 } else { 0.22 })), (1.0, rgba(255, 255, 255, 0.0))],
    ) {
        unsafe { rt.FillRoundedRectangle(&rr(r, rad), &lg) };
    }
    let inr = rect(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5);
    stroke_round(rt, inr, (rad - 0.5).max(0.0), t.rim, 1.0);
}

pub fn draw_shadow(rt: &Rt, r: RectF, rad: f32, size: f32, alpha: f32) {
    let steps = size as i32;
    for i in (1..=steps).rev() {
        let t = i as f32 / steps as f32;
        let fi = i as f32;
        let s = rect(r.left - fi, r.top - fi * 0.6, r.right + fi, r.bottom + fi * 1.2);
        stroke_round(rt, s, rad + fi, rgba(0, 0, 0, alpha * (1.0 - t) * (1.0 - t) / steps as f32 * 3.0), 1.6);
    }
}

/// Construye una figura con un "sink" de geometria.
pub fn make_path(build: impl FnOnce(&ID2D1GeometrySink)) -> Option<ID2D1PathGeometry> {
    unsafe {
        let p = gfx().d2d.CreatePathGeometry().ok()?;
        let s = p.Open().ok()?;
        build(&s);
        let _ = s.Close();
        p.cast().ok()
    }
}
pub fn fill_geo(rt: &Rt, g: &ID2D1Geometry, c: Color) {
    unsafe { rt.FillGeometry(g, &brush(c), None) };
}

pub fn with_transform(rt: &Rt, m: Matrix3x2, f: impl FnOnce()) {
    unsafe {
        let mut old = Matrix3x2::default();
        rt.GetTransform(&mut old);
        let n = m * old;
        rt.SetTransform(&n);
        f();
        rt.SetTransform(&old);
    }
}

/// Mapa de bits con interpolacion cubica de alta calidad (evita el "ruido" al reducir iconos).
pub fn draw_bitmap_hq(b: &ID2D1Bitmap, dst: RectF, alpha: f32, src: Option<RectF>) {
    unsafe {
        gfx().dc.DrawBitmap(
            b,
            Some(&dst),
            alpha,
            D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
            src.as_ref().map(|s| s as *const _),
            None,
        );
    }
}

pub fn push_round_clip(rt: &Rt, r: RectF, rad: f32) {
    unsafe {
        let Ok(g) = gfx().d2d.CreateRoundedRectangleGeometry(&rr(r, rad)) else { return };
        let geo: ID2D1Geometry = g.cast().unwrap();
        let p = D2D1_LAYER_PARAMETERS {
            contentBounds: rect(-1e9, -1e9, 1e9, 1e9),
            geometricMask: ManuallyDrop::new(Some(geo)),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Matrix3x2::identity(),
            opacity: 1.0,
            opacityBrush: ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS_NONE,
        };
        rt.PushLayer(&p, None);
        drop(ManuallyDrop::into_inner(p.geometricMask));
    }
}
pub fn pop_clip(rt: &Rt) {
    unsafe { rt.PopLayer() };
}

/// Carpeta azul (Descargas en el dock, carpetas en Buscar).
pub fn draw_folder_icon(rt: &Rt, r: RectF, a: f32, glyph: Option<&str>) {
    let s = r.right - r.left;
    let (l, rr_, t, b) = (r.left + s * 0.04, r.right - s * 0.04, r.top + s * 0.14, r.bottom - s * 0.1);
    fill_round(rt, rect(l, t, l + s * 0.4, t + s * 0.2), s * 0.05, rgba(78, 160, 236, a));
    fill_round(rt, rect(l, t + s * 0.07, rr_, b), s * 0.07, rgba(78, 160, 236, a));
    if let Some(lg) = linear_brush(rt, pt(0.0, t + s * 0.16), pt(0.0, b), &[(0.0, rgba(132, 196, 255, a)), (1.0, rgba(92, 172, 248, a))]) {
        unsafe { rt.FillRoundedRectangle(&rr(rect(l, t + s * 0.16, rr_, b), s * 0.07), &lg) };
    }
    fill_rect(rt, rect(l + s * 0.02, t + s * 0.16, rr_ - s * 0.02, t + s * 0.16 + (s * 0.012).max(0.6)), rgba(255, 255, 255, 0.55 * a));
    if let Some(g) = glyph {
        draw_symbol(rt, g, rect(l, t + s * 0.2, rr_, b), s * 0.34, rgba(48, 128, 214, a));
    }
}

/// Logo propio de GlassShell: un panel de vidrio con una burbuja (sin marcas de terceros).
pub fn draw_logo(rt: &Rt, r: RectF, c: Color) {
    let s = (r.right - r.left).min(r.bottom - r.top);
    let cx = (r.left + r.right) / 2.0;
    let cy = (r.top + r.bottom) / 2.0;
    let k = s / 16.0;
    stroke_round(rt, rect(cx - 7.0 * k, cy - 6.0 * k, cx + 7.0 * k, cy + 6.0 * k), 3.2 * k, c, 1.5 * k);
    fill_round(rt, rect(cx - 3.6 * k, cy - 6.0 * k, cx + 3.6 * k, cy - 3.6 * k), 1.2 * k, c);
    fill_ellipse(rt, cx + 2.6 * k, cy + 1.6 * k, 1.6 * k, 1.6 * k, c);
}

/// Trazo con extremos redondeados (compartido).
pub fn round_caps() -> Option<ID2D1StrokeStyle> {
    static S: Ui<Option<ID2D1StrokeStyle>> = Ui::new(None);
    if S.get().is_none() {
        let p = D2D1_STROKE_STYLE_PROPERTIES1 {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            dashCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 10.0,
            dashStyle: D2D1_DASH_STYLE_SOLID,
            dashOffset: 0.0,
            transformType: D2D1_STROKE_TRANSFORM_TYPE_NORMAL,
        };
        *S.get() = unsafe { gfx().d2d.CreateStrokeStyle(&p, None).ok().and_then(|s| s.cast().ok()) };
    }
    S.get().clone()
}
