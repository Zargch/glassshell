// Iconos: se cargan en un hilo aparte (pixeles en memoria), se normaliza su alfa, se analizan
// (forma y color) y se dibujan dentro de un "squircle" con filtrado cubico de alta calidad.
// El hilo de trabajo solo produce pixeles; el mapa de bits de Direct2D se crea en el hilo de interfaz.
use crate::config::cfg;
use crate::gfx::*;
use crate::util::*;
use std::collections::{HashMap, VecDeque};
use std::sync::{Condvar, Mutex, OnceLock};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::core::HSTRING;

#[derive(Clone)]
struct Loaded {
    px: Vec<u8>, // PBGRA
    size: u32,
    custom: bool,
    full_bleed: bool,
    dom: Color,
}
struct Job {
    key: String,
    path: String,
    name: String,
    px: i32,
}
#[derive(Default)]
struct Shared {
    jobs: VecDeque<Job>,
    done: HashMap<String, Option<Loaded>>,
    started: bool,
}
fn shared() -> &'static (Mutex<Shared>, Condvar) {
    static S: OnceLock<(Mutex<Shared>, Condvar)> = OnceLock::new();
    S.get_or_init(|| (Mutex::new(Shared::default()), Condvar::new()))
}

struct Entry {
    bmp: Option<ID2D1Bitmap>,
    custom: bool,
    full_bleed: bool,
    dom: Color,
    ready: bool,
}
static CACHE: Ui<Option<HashMap<String, Entry>>> = Ui::new(None);
fn cache() -> &'static mut HashMap<String, Entry> {
    CACHE.get().get_or_insert_with(HashMap::new)
}

// ---------------------------------------------------------------- hilo de carga
fn wic_scale(wic: &IWICImagingFactory, src: &IWICBitmapSource, px: u32) -> Option<Vec<u8>> {
    unsafe {
        let sc = wic.CreateBitmapScaler().ok()?;
        sc.Initialize(src, px, px, WICBitmapInterpolationModeHighQualityCubic).ok()?;
        let cv = wic.CreateFormatConverter().ok()?;
        cv.Initialize(&sc, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let mut out = vec![0u8; (px * px * 4) as usize];
        cv.CopyPixels(std::ptr::null(), px * 4, &mut out).ok()?;
        Some(out)
    }
}

fn load_png(wic: &IWICImagingFactory, file: &str, px: u32) -> Option<Vec<u8>> {
    unsafe {
        let dec = wic.CreateDecoderFromFilename(&HSTRING::from(file), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
        let fr = dec.GetFrame(0).ok()?;
        let cv = wic.CreateFormatConverter().ok()?;
        cv.Initialize(&fr, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        wic_scale(wic, &cv.cast().ok()?, px)
    }
}
use windows::core::Interface;

/// Pixeles de un HBITMAP. Algunos iconos del shell traen alfa "directo" y otros premultiplicado;
/// tratar uno como el otro deja un halo blanco: se detecta y se normaliza.
fn hbitmap_pixels(hb: HBITMAP) -> Option<(Vec<u8>, u32, u32)> {
    unsafe {
        let mut bm = BITMAP::default();
        if GetObjectW(hb.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as _)) == 0 {
            return None;
        }
        let (w, h) = (bm.bmWidth, bm.bmHeight);
        let mut px = vec![0u8; (w * h * 4) as usize];
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = GetDC(None);
        let ok = GetDIBits(dc, hb, 0, h as u32, Some(px.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        if ok == 0 {
            return None;
        }
        let any_alpha = px.chunks(4).any(|p| p[3] != 0);
        let straight = px.chunks(4).any(|p| p[0] > p[3] || p[1] > p[3] || p[2] > p[3]);
        for p in px.chunks_mut(4) {
            if !any_alpha {
                p[3] = 255; // icono antiguo sin canal alfa
            } else if straight {
                let a = p[3] as u32;
                for c in &mut p[..3] {
                    *c = (*c as u32 * a / 255) as u8;
                }
            }
        }
        Some((px, w as u32, h as u32))
    }
}

/// Muchas apps Win32 solo traen iconos de 32/48 px: el shell los devuelve pequenos en un lienzo
/// grande y transparente. Se recorta al contenido y se reescala para que llenen el espacio.
fn fit_content(wic: &IWICImagingFactory, px: &[u8], w: u32, h: u32, out: u32) -> Option<Vec<u8>> {
    let (mut x0, mut y0, mut x1, mut y1) = (w as i32, h as i32, -1i32, -1i32);
    for y in 0..h {
        for x in 0..w {
            if px[((y * w + x) * 4 + 3) as usize] > 8 {
                x0 = x0.min(x as i32);
                y0 = y0.min(y as i32);
                x1 = x1.max(x as i32);
                y1 = y1.max(y as i32);
            }
        }
    }
    if x1 < 0 {
        return None;
    }
    unsafe {
        let mem = wic.CreateBitmapFromMemory(w, h, &GUID_WICPixelFormat32bppPBGRA, w * 4, px).ok()?;
        let (cw, ch) = (x1 - x0 + 1, y1 - y0 + 1);
        if cw.max(ch) as f32 >= w as f32 * 0.7 {
            return wic_scale(wic, &mem.cast().ok()?, out);
        }
        let side = cw.max(ch);
        let cx = (x0 + cw / 2 - side / 2).clamp(0, (w as i32 - side).max(0));
        let cy = (y0 + ch / 2 - side / 2).clamp(0, (h as i32 - side).max(0));
        let clip = wic.CreateBitmapClipper().ok()?;
        let rc = WICRect { X: cx, Y: cy, Width: side, Height: side };
        clip.Initialize(&mem, &rc).ok()?;
        wic_scale(wic, &clip.cast().ok()?, out)
    }
}

fn load_shell_icon(wic: &IWICImagingFactory, path: &str, px: i32, thumb: bool) -> Option<Vec<u8>> {
    unsafe {
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let fl = if thumb { SIIGBF_RESIZETOFIT | SIIGBF_BIGGERSIZEOK } else { SIIGBF_ICONONLY };
        let hb = f.GetImage(SIZE { cx: px, cy: px }, fl).ok()?;
        let r = hbitmap_pixels(hb);
        delete_gdi(hb);
        let (p, w, h) = r?;
        if thumb {
            let mem = wic.CreateBitmapFromMemory(w, h, &GUID_WICPixelFormat32bppPBGRA, w * 4, &p).ok()?;
            return wic_scale(wic, &mem.cast().ok()?, px as u32);
        }
        fit_content(wic, &p, w, h, px as u32)
    }
}

/// ¿Ya es un cuadrado lleno (se recorta como squircle)? ¿Cual es su color dominante?
fn analyze(p: &[u8], s: u32) -> (bool, Color) {
    let a = |fx: f32, fy: f32| p[(((fy * (s - 1) as f32) as u32 * s + (fx * (s - 1) as f32) as u32) * 4 + 3) as usize];
    let corners = a(0.1, 0.1) > 220 && a(0.9, 0.1) > 220 && a(0.1, 0.9) > 220 && a(0.9, 0.9) > 220;
    let (mut opaque, mut r, mut g, mut b, mut ws) = (0usize, 0f64, 0f64, 0f64, 0f64);
    for q in p.chunks(4) {
        let al = q[3];
        if al < 200 {
            continue;
        }
        opaque += 1;
        let k = 255.0 / al as f64;
        let (bb, gg, rr_) = (q[0] as f64 * k, q[1] as f64 * k, q[2] as f64 * k);
        let mx = rr_.max(gg).max(bb);
        let mn = rr_.min(gg).min(bb);
        let sat = if mx > 0.0 { (mx - mn) / mx } else { 0.0 };
        let wt = sat * sat * (mx / 255.0) + 0.01;
        r += rr_ * wt;
        g += gg * wt;
        b += bb * wt;
        ws += wt;
    }
    let full = corners && opaque as f64 > (p.len() / 4) as f64 * 0.86;
    let dom = if ws > 0.0 {
        color_f((r / ws / 255.0) as f32, (g / ws / 255.0) as f32, (b / ws / 255.0) as f32, 1.0)
    } else {
        color_f(0.5, 0.5, 0.5, 1.0)
    };
    (full, dom)
}

fn safe_name(s: &str) -> String {
    s.chars().map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c }).collect()
}

fn worker() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let wic: IWICImagingFactory = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap() };
    let icons_dir = format!("{}\\icons", data_dir());
    loop {
        let job = {
            let (m, cv) = shared();
            let mut s = m.lock().unwrap();
            while s.jobs.is_empty() {
                s = cv.wait(s).unwrap();
            }
            s.jobs.pop_front().unwrap()
        };
        let thumb = job.path.starts_with("thumb:");
        let path = if thumb { &job.path[6..] } else { &job.path[..] };
        let mut custom = false;
        let mut pxs: Option<Vec<u8>> = None;
        if !thumb {
            // icono propio: icons\<Nombre de la app>.png o icons\<exe>.png en la carpeta de datos
            let mut cands = vec![format!("{icons_dir}\\{}.png", safe_name(&job.name))];
            let base = file_name(path);
            if !base.is_empty() && base != path {
                let stem = if ends_with_ci(base, ".exe") { &base[..base.len() - 4] } else { base };
                cands.push(format!("{icons_dir}\\{}.png", safe_name(stem)));
            }
            for c in cands {
                if std::path::Path::new(&c).exists() {
                    if let Some(p) = load_png(&wic, &c, job.px as u32) {
                        pxs = Some(p);
                        custom = true;
                        break;
                    }
                }
            }
        }
        if pxs.is_none() {
            pxs = load_shell_icon(&wic, path, job.px, thumb);
        }
        let loaded = pxs.map(|p| {
            let (full_bleed, dom) = if !custom && !thumb { analyze(&p, job.px as u32) } else { (false, color_f(0.5, 0.5, 0.5, 1.0)) };
            Loaded { px: p, size: job.px as u32, custom: custom || thumb, full_bleed, dom }
        });
        shared().0.lock().unwrap().done.insert(job.key, loaded);
        crate::shell::post(crate::surface::WM_APP_ICONREADY, 0, 0);
    }
}

// ---------------------------------------------------------------- hilo de interfaz
fn entry(path: &str, name: &str, px: i32) -> Option<&'static mut Entry> {
    let key = format!("{path}|{px}");
    let c = cache();
    if !c.contains_key(&key) {
        c.insert(key.clone(), Entry { bmp: None, custom: false, full_bleed: false, dom: color_f(0.5, 0.5, 0.5, 1.0), ready: false });
        let (m, cv) = shared();
        let mut s = m.lock().unwrap();
        s.jobs.push_back(Job { key: key.clone(), path: path.into(), name: name.into(), px });
        if !s.started {
            s.started = true;
            std::thread::spawn(worker);
        }
        cv.notify_one();
        return None;
    }
    let e = c.get_mut(&key).unwrap();
    if !e.ready {
        let done = shared().0.lock().unwrap().done.remove(&key);
        let Some(done) = done else { return None };
        e.ready = true;
        if let Some(l) = done {
            e.custom = l.custom;
            e.full_bleed = l.full_bleed;
            e.dom = l.dom;
            let props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            e.bmp = unsafe {
                rt().CreateBitmap(D2D_SIZE_U { width: l.size, height: l.size }, Some(l.px.as_ptr() as _), l.size * 4, &props).ok()
            };
        }
    }
    if e.bmp.is_some() { Some(e) } else { None }
}

/// Icono de una app o archivo; `None` mientras se carga en segundo plano.
pub fn get_icon(path: &str, name: &str, px: i32, custom: Option<&mut bool>) -> Option<ID2D1Bitmap> {
    let e = entry(path, name, px)?;
    if let Some(c) = custom {
        *c = e.custom;
    }
    e.bmp.clone()
}

/// Libera los iconos de un tamano (p. ej. al cerrar la cuadricula de apps).
pub fn release_icons(px: i32) {
    let suf = format!("|{px}");
    cache().retain(|k, _| !k.ends_with(&suf));
    let (m, _) = shared();
    let mut s = m.lock().unwrap();
    s.jobs.retain(|j| j.px != px);
    s.done.retain(|k, _| !k.ends_with(&suf));
}

fn mix(a: Color, b: Color, t: f32, alpha: f32) -> Color {
    color_f(lerp(a.r, b.r, t), lerp(a.g, b.g, t), lerp(a.b, b.b, t), alpha)
}

pub fn draw_app_icon(rt: &Rt, path: &str, name: &str, r: RectF, load_px: i32, alpha: f32, pressed: bool) {
    let sz = r.right - r.left;
    let rad = sz * 0.225;
    let Some(e) = entry(path, name, load_px) else {
        fill_round(rt, r, rad, with_a(th().hover, alpha));
        return;
    };
    let bmp = e.bmp.as_ref().unwrap();
    let shadow = rect(r.left + sz * 0.02, r.top + sz * 0.04, r.right - sz * 0.02, r.bottom + sz * 0.03);
    let edge = rect(r.left + 0.4, r.top + 0.4, r.right - 0.4, r.bottom - 0.4);
    if e.custom {
        draw_bitmap_hq(bmp, r, alpha, None);
    } else if e.full_bleed {
        // icono cuadrado "a sangre": se recorta con la forma squircle
        fill_round(rt, shadow, rad, rgba(0, 0, 0, 0.14 * alpha));
        push_round_clip(rt, r, rad);
        let o = sz * 0.03;
        draw_bitmap_hq(bmp, rect(r.left - o, r.top - o, r.right + o, r.bottom + o), alpha, None);
        pop_clip(rt);
        stroke_round(rt, edge, rad, rgba(255, 255, 255, 0.22 * alpha), 0.8);
    } else if cfg().squircle {
        // fondo squircle tenido con el color de la propia app
        let dark = th().dark;
        let (top, bot) = if dark {
            (mix(e.dom, rgba(58, 58, 64, 1.0), 0.72, alpha), mix(e.dom, rgba(30, 30, 34, 1.0), 0.80, alpha))
        } else {
            (mix(e.dom, rgba(255, 255, 255, 1.0), 0.90, alpha), mix(e.dom, rgba(255, 255, 255, 1.0), 0.74, alpha))
        };
        fill_round(rt, shadow, rad, rgba(0, 0, 0, 0.14 * alpha));
        if let Some(lg) = linear_brush(rt, pt(0.0, r.top), pt(0.0, r.bottom), &[(0.0, top), (1.0, bot)]) {
            unsafe { rt.FillRoundedRectangle(&rr(r, rad), &lg) };
        }
        stroke_round(rt, edge, rad, rgba(255, 255, 255, (if dark { 0.14 } else { 0.6 }) * alpha), 0.8);
        let inn = sz * 0.17;
        draw_bitmap_hq(bmp, rect(r.left + inn, r.top + inn, r.right - inn, r.bottom - inn), alpha, None);
    } else {
        draw_bitmap_hq(bmp, r, alpha, None);
    }
    if pressed {
        fill_round(rt, r, rad, rgba(0, 0, 0, 0.3 * alpha));
    }
}
