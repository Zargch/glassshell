// Isla flotante arriba al centro. Se transforma (animacion de resorte) entre reposo, musica,
// avisos (volumen, Bloq Mayus, cancion nueva) y un panel expandido con dos pestanas: "Panel"
// (musica, clima, calendario, sistema, energia) y "Volumen" (salida y apps que suenan).
use crate::config::{self, cfg};
use crate::gfx::*;
use crate::i18n::t;
use crate::media::{self, Snap};
use crate::menu::{self, MenuItem as M};
use crate::surface::{self, Surface, View};
use crate::util::*;
use crate::{volume, weather};
use std::rc::Rc;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::System::SystemInformation::*;
use windows::Win32::System::Threading::GetSystemTimes;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Input::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::core::w;
use windows_numerics::Matrix3x2;

const T: f32 = 8.0; // franja oculta sobre el borde (esconde el redondeo superior)

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Idle,
    Play,
    Peek,
    Act,
    Exp,
}
#[derive(Clone, Copy, PartialEq)]
enum Act {
    None,
    Track,
    Volume,
    Caps,
    Num,
    Note,
}

struct Btn {
    r: RectF,
    f: Rc<dyn Fn()>,
    keep: bool,
}
struct Slider {
    r: RectF,
    set: Rc<dyn Fn(f32)>,
}

struct Island {
    s: Surface,
    cw: f32,
    ch: f32,
    vw: f32,
    vh: f32,
    tw: f32,
    th: f32,
    hover: bool,
    expanded: bool,
    animating: bool,
    tab: i32,
    act: Act,
    act_value: i32,
    act_flag: bool,
    act_until: u32,
    act_text: String,
    media: Snap,
    art: Option<ID2D1Bitmap>,
    art_version: u32,
    btns: Vec<Btn>,
    sliders: Vec<Slider>,
    drag_slider: i32,
    hot: i32,
    caps_on: bool,
    num_on: bool,
    caps_down: bool,
    num_down: bool,
    apps: Vec<volume::AudioApp>,
    cpu: f32,
    last_idle: u64,
    last_total: u64,
    last_in: u64,
    last_out: u64,
    last_net: u32,
    net_in: f64,
    net_out: f64,
    slide: f32,
    slide_from: f32,
    hiding: bool,
    slide_start: u32,
}

static ISL: Ui<Option<&'static mut Island>> = Ui::new(None);
fn isl() -> Option<&'static mut Island> {
    ISL.get().as_deref_mut().map(|d| unsafe { &mut *(d as *mut Island) })
}

fn wc(a: f32, k: f32) -> Color {
    rgba(255, 255, 255, a * k)
}


fn ring(rt: &Rt, cx: f32, cy: f32, r: f32, w: f32, frac: f32, c: Color) {
    stroke_ellipse(rt, cx, cy, r, r, with_a(c, 0.22), w);
    let frac = clamp(frac, 0.0, 1.0);
    if frac <= 0.001 {
        return;
    }
    if frac >= 0.999 {
        return stroke_ellipse(rt, cx, cy, r, r, c, w);
    }
    let a = frac * std::f32::consts::TAU;
    if let Some(p) = make_path(|s| unsafe {
        s.BeginFigure(pt(cx, cy - r), D2D1_FIGURE_BEGIN_HOLLOW);
        s.AddArc(&D2D1_ARC_SEGMENT {
            point: pt(cx + r * a.sin(), cy - r * a.cos()),
            size: D2D_SIZE_F { width: r, height: r },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: if frac > 0.5 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
        });
        s.EndFigure(D2D1_FIGURE_END_OPEN);
    }) {
        let st = crate::gfx::round_caps();
        unsafe { rt.DrawGeometry(&p, &brush(c), w, st.as_ref()) };
    }
}

fn clock(s: f64) -> String {
    let t = s.max(0.0) as i64;
    if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60) } else { format!("{}:{:02}", t / 60, t % 60) }
}
fn speed(bps: f64) -> String {
    if bps >= 1048576.0 {
        format!("{:.1} MB/s", bps / 1048576.0)
    } else if bps >= 1024.0 {
        format!("{:.0} KB/s", bps / 1024.0)
    } else {
        format!("{:.0} B/s", bps)
    }
}
fn vol_glyph(v: f32, mute: bool) -> &'static str {
    if mute || v <= 0.0 {
        "\u{E74F}"
    } else if v < 0.34 {
        "\u{E993}"
    } else if v < 0.67 {
        "\u{E994}"
    } else {
        "\u{E995}"
    }
}
fn upper_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

impl Island {
    fn mode(&self) -> Mode {
        if self.expanded {
            Mode::Exp
        } else if self.act != Act::None && tick() < self.act_until {
            Mode::Act
        } else if self.hover {
            Mode::Peek
        } else if self.media.has && self.media.playing {
            Mode::Play
        } else {
            Mode::Idle
        }
    }

    fn target_size(&mut self) {
        (self.tw, self.th) = match self.mode() {
            Mode::Exp => (720.0, 268.0),
            Mode::Peek => (460.0, 70.0),
            Mode::Play => (310.0, 32.0),
            Mode::Act => match self.act {
                Act::Track => (460.0, 70.0),
                Act::Volume => (360.0, 38.0),
                Act::Note => (420.0, 38.0),
                _ => (340.0, 38.0),
            },
            Mode::Idle => (230.0, 32.0),
        };
    }

    fn place(&mut self) {
        let mon = monitor_rect();
        let (ww, hh) = (px(self.cw), px(self.ch + T));
        let off = (self.slide * px(self.ch + 10.0) as f32).round() as i32;
        surface::set_bounds(self, (mon.left + mon.right - ww) / 2, mon.top - px(T) - off, ww, hh, None);
    }

    fn slide_to(&mut self, hide: bool) {
        if hide == self.hiding {
            return;
        }
        self.hiding = hide;
        let h = self.s.hwnd;
        unsafe {
            if hide {
                let _ = KillTimer(Some(h), 2);
            } else if self.mode() == Mode::Play {
                SetTimer(Some(h), 2, 80, None);
            }
        }
        self.slide_from = self.slide;
        self.slide_start = tick();
        if !hide && !self.s.visible() {
            self.place();
            unsafe {
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
        unsafe {
            SetTimer(Some(h), 7, 15, None);
        }
    }

    fn slide_step(&mut self) {
        let t = clamp(tick().wrapping_sub(self.slide_start) as f32 / if self.hiding { 180.0 } else { 260.0 }, 0.0, 1.0);
        let e = if self.hiding { t * t * t } else { 1.0 - (1.0 - t).powi(3) };
        self.slide = lerp(self.slide_from, if self.hiding { 1.0 } else { 0.0 }, e);
        self.place();
        if t >= 1.0 {
            unsafe {
                let _ = KillTimer(Some(self.s.hwnd), 7);
                if self.hiding {
                    let _ = ShowWindow(self.s.hwnd, SW_HIDE);
                }
            }
        }
    }

    fn retarget(&mut self) {
        self.target_size();
        let m = self.mode();
        let h = Some(self.s.hwnd);
        unsafe {
            // ecualizador animado solo si se ve: escondida (app en uso, juego) no despierta al programa
            if m == Mode::Play && !self.hiding {
                SetTimer(h, 2, 80, None);
            } else {
                let _ = KillTimer(h, 2);
            }
            if m == Mode::Exp || m == Mode::Peek {
                self.stats();
                SetTimer(h, 3, 1000, None);
            } else {
                SetTimer(h, 3, 60000, None);
            }
            if !self.animating {
                self.animating = true;
                SetTimer(h, 1, 15, None);
            }
        }
        self.s.invalidate();
    }

    fn step(&mut self) {
        const K: f32 = 0.2;
        const DAMP: f32 = 0.62;
        self.vw = (self.vw + (self.tw - self.cw) * K) * DAMP;
        self.cw += self.vw;
        self.vh = (self.vh + (self.th - self.ch) * K) * DAMP;
        self.ch += self.vh;
        if (self.tw - self.cw).abs() < 0.3 && self.vw.abs() < 0.3 && (self.th - self.ch).abs() < 0.3 && self.vh.abs() < 0.3 {
            self.cw = self.tw;
            self.ch = self.th;
            self.vw = 0.0;
            self.vh = 0.0;
            self.animating = false;
            unsafe {
                let _ = KillTimer(Some(self.s.hwnd), 1);
            }
        }
        self.place();
    }

    fn content_alpha(&self) -> f32 {
        clamp(1.0 - (self.tw - self.cw).abs() / 70.0 - (self.th - self.ch).abs() / 30.0, 0.0, 1.0)
    }

    // ------------------------------------------------------------ piezas
    fn draw_art(&self, rt: &Rt, r: RectF, rad: f32, a: f32) {
        if let Some(b) = &self.art {
            push_round_clip(rt, r, rad);
            draw_bitmap_hq(b, r, a, None);
            pop_clip(rt);
        } else {
            fill_round(rt, r, rad, wc(a, 0.12));
            draw_symbol(rt, "\u{E8D6}", r, (r.right - r.left) * 0.42, wc(a, 0.7));
        }
    }

    /// Los rectangulos de botones se guardan en coordenadas de ventana (con la franja T).
    fn add_btn(&mut self, r: RectF, f: impl Fn() + 'static, keep: bool) {
        self.btns.push(Btn { r: rect(r.left, r.top + T, r.right, r.bottom + T), f: Rc::new(f), keep });
    }

    fn btn(&mut self, rt: &Rt, r: RectF, glyph: &str, size: f32, a: f32, f: impl Fn() + 'static, keep: bool, circle: bool) {
        let hot = self.hot == self.btns.len() as i32;
        if circle {
            fill_ellipse(rt, (r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0, (r.right - r.left) / 2.0, (r.bottom - r.top) / 2.0, wc(a, if hot { 0.24 } else { 0.12 }));
        } else if hot {
            fill_round(rt, r, (r.bottom - r.top) / 2.0, wc(a, 0.14));
        }
        draw_symbol(rt, glyph, r, size, wc(a, 1.0));
        self.add_btn(r, f, keep);
    }

    fn pill(&mut self, rt: &Rt, r: RectF, glyph: &str, text: &str, a: f32, f: impl Fn() + 'static, keep: bool, on: bool) {
        let hot = self.hot == self.btns.len() as i32;
        fill_round(rt, r, (r.bottom - r.top) / 2.0, if on { with_a(th().accent, a) } else { wc(a, if hot { 0.2 } else { 0.1 }) });
        let c = wc(a, 1.0);
        draw_symbol(rt, glyph, rect(r.left + 6.0, r.top, r.left + 28.0, r.bottom), 12.0, c);
        draw_text(rt, text, &font(12.0, W_SEMI), rect(r.left + 28.0, r.top, r.right - 8.0, r.bottom), c, Align::Left);
        self.add_btn(r, f, keep);
    }

    fn card(&self, rt: &Rt, r: RectF, a: f32) {
        fill_round(rt, r, 18.0, wc(a, 0.075));
    }

    fn slider(&mut self, rt: &Rt, r: RectF, v: f32, mute: bool, a: f32, set: impl Fn(f32) + 'static) {
        let cy = (r.top + r.bottom) / 2.0;
        let x = r.left + (r.right - r.left) * clamp(v, 0.0, 1.0);
        fill_round(rt, rect(r.left, cy - 3.0, r.right, cy + 3.0), 3.0, wc(a, 0.2));
        fill_round(rt, rect(r.left, cy - 3.0, x.max(r.left + 6.0), cy + 3.0), 3.0, if mute { wc(a, 0.35) } else { with_a(th().accent, a) });
        fill_ellipse(rt, x, cy, 8.0, 8.0, rgba(0, 0, 0, 0.18 * a));
        fill_ellipse(rt, x, cy, 7.0, 7.0, rgba(255, 255, 255, a));
        self.sliders.push(Slider { r: rect(r.left - 8.0, r.top + T - 6.0, r.right + 8.0, r.bottom + T + 6.0), set: Rc::new(set) });
    }

    fn set_slider(&mut self, i: usize, mx: f32) {
        let Some(s) = self.sliders.get(i) else { return };
        let v = clamp((mx - (s.r.left + 8.0)) / (s.r.right - s.r.left - 16.0), 0.0, 1.0);
        let f = s.set.clone();
        f((v * 100.0).round() / 100.0);
        self.s.invalidate();
    }

    fn draw_bars(&self, rt: &Rt, x: f32, cy: f32, a: f32, scale: f32) {
        let (r, g, b) = self.media.color;
        let c = color_f(lerp(r, 1.0, 0.35), lerp(g, 1.0, 0.35), lerp(b, 1.0, 0.35), a);
        let t = tick() as f32 / 1000.0;
        let ph = [0.0, 1.7, 0.6, 2.4, 1.1];
        let sp = [7.3, 9.1, 6.2, 8.4, 10.2];
        let st = crate::gfx::round_caps();
        for i in 0..5 {
            let mut h = (3.0 + 9.0 * (t * sp[i] * 0.5 + ph[i]).sin().abs()) * scale;
            if !self.media.playing {
                h = 3.0 * scale;
            }
            let xx = x + i as f32 * 5.0 * scale;
            unsafe { rt.DrawLine(pt(xx, cy - h / 2.0), pt(xx, cy + h / 2.0), &brush(c), 2.6 * scale, st.as_ref()) };
        }
    }

    // ------------------------------------------------------------ modos
    fn draw_idle(&mut self, rt: &Rt, a: f32) {
        let ch = self.ch;
        let w = weather::info();
        if w.ok {
            weather::icon(rt, w.code, w.day, 24.0, ch / 2.0, 17.0);
            draw_text(rt, &format!("{:.0}{}", w.temp, weather::unit()), &font(13.0, W_SEMI), rect(38.0, 0.0, 100.0, ch), wc(a, 1.0), Align::Left);
        } else {
            draw_symbol(rt, "\u{E706}", rect(12.0, 0.0, 36.0, ch), 13.0, wc(a, 0.8));
        }
        let d = format_date("ddd d MMM", &local_time()).replace('.', "");
        draw_text(rt, &d, &font(13.0, W_SEMI), rect(90.0, 0.0, self.cw - 14.0, ch), wc(a, 1.0), Align::Right);
    }

    fn draw_play(&mut self, rt: &Rt, a: f32) {
        self.draw_art(rt, rect(10.0, 5.0, 32.0, 27.0), 6.0, a);
        self.draw_bars(rt, self.cw - 38.0, self.ch / 2.0, a, 1.0);
    }

    fn focus_media(&self) -> impl Fn() + 'static {
        let (au, ti) = (self.media.aumid.clone(), self.media.title.clone());
        move || media::focus_source(&au, &ti)
    }

    fn draw_track(&mut self, rt: &Rt, a: f32) {
        let cw = self.cw;
        self.draw_art(rt, rect(12.0, 10.0, 62.0, 60.0), 12.0, a);
        let f = self.focus_media();
        self.add_btn(rect(12.0, 10.0, 62.0, 60.0), f, false); // caratula: ir a la app que suena (el resto abre el panel)
        let title = if self.media.title.is_empty() { t("Sin título", "Untitled").to_string() } else { self.media.title.clone() };
        let sub = if self.media.artist.is_empty() { self.media.app.clone() } else { self.media.artist.clone() };
        draw_text(rt, &title, &font(14.0, W_SEMI), rect(74.0, 12.0, cw - 110.0, 34.0), wc(a, 1.0), Align::Left);
        draw_text(rt, &sub, &font(12.5, W_NORMAL), rect(74.0, 34.0, cw - 110.0, 54.0), wc(a, 0.6), Align::Left);
        self.btn(rt, rect(cw - 98.0, 19.0, cw - 66.0, 51.0), "\u{E892}", 13.0, a, || send_keys(&[VK_MEDIA_PREV_TRACK]), true, false);
        let g = if self.media.playing { "\u{E769}" } else { "\u{E768}" };
        self.btn(rt, rect(cw - 66.0, 17.0, cw - 30.0, 53.0), g, 17.0, a, || send_keys(&[VK_MEDIA_PLAY_PAUSE]), true, false);
        if self.media.playing {
            self.draw_bars(rt, cw - 22.0, 35.0, a, 0.7);
        }
    }

    fn draw_day(&mut self, rt: &Rt, a: f32) {
        let (cw, ch) = (self.cw, self.ch);
        let d = upper_first(&format_date(if crate::i18n::spanish() { "dddd, d 'de' MMMM" } else { "dddd, MMMM d" }, &local_time()));
        draw_text(rt, &d, &font(15.0, W_SEMI), rect(18.0, 12.0, cw - 150.0, 36.0), wc(a, 1.0), Align::Left);
        let w = weather::info();
        let sub = if w.ok {
            format!("{} · {:.0}{} · {}", w.city, w.temp, weather::unit(), weather::text(w.code))
        } else {
            t("Haz clic para abrir el panel", "Click to open the panel").to_string()
        };
        draw_text(rt, &sub, &font(12.5, W_NORMAL), rect(18.0, 36.0, cw - 150.0, 56.0), wc(a, 0.6), Align::Left);
        let mem = mem_load();
        ring(rt, cw - 110.0, ch / 2.0, 14.0, 4.0, self.cpu, rgba(48, 199, 89, a));
        draw_text(rt, "CPU", &font(9.5, W_SEMI), rect(cw - 130.0, ch / 2.0 - 8.0, cw - 90.0, ch / 2.0 + 8.0), wc(a, 0.8), Align::Center);
        ring(rt, cw - 50.0, ch / 2.0, 14.0, 4.0, mem, with_a(th().accent, a));
        draw_text(rt, "RAM", &font(9.5, W_SEMI), rect(cw - 70.0, ch / 2.0 - 8.0, cw - 30.0, ch / 2.0 + 8.0), wc(a, 0.8), Align::Center);
    }

    fn draw_activity(&mut self, rt: &Rt, a: f32) {
        let (cw, ch) = (self.cw, self.ch);
        match self.act {
            Act::Track => self.draw_track(rt, a),
            Act::Volume => {
                let v = self.act_value;
                draw_symbol(rt, vol_glyph(v as f32 / 100.0, self.act_flag), rect(12.0, 0.0, 40.0, ch), 15.0, wc(a, 1.0));
                let (x0, x1, cy) = (50.0, cw - 58.0, ch / 2.0);
                fill_round(rt, rect(x0, cy - 3.0, x1, cy + 3.0), 3.0, wc(a, 0.22));
                if !self.act_flag {
                    fill_round(rt, rect(x0, cy - 3.0, x0 + (x1 - x0) * v as f32 / 100.0, cy + 3.0), 3.0, wc(a, 1.0));
                }
                let txt = if self.act_flag { "—".to_string() } else { v.to_string() };
                draw_text(rt, &txt, &font(13.0, W_SEMI), rect(x1 + 6.0, 0.0, cw - 14.0, ch), wc(a, 1.0), Align::Right);
            }
            Act::Caps | Act::Num => {
                let caps = self.act == Act::Caps;
                let on = self.act_flag;
                draw_text(rt, if caps { "\u{21EA}" } else { "\u{2460}" }, &font(16.0, W_SEMI), rect(14.0, 0.0, 40.0, ch), wc(a, 1.0), Align::Left);
                draw_text(rt, if caps { t("Bloq Mayús", "Caps Lock") } else { t("Bloq Num", "Num Lock") }, &font(13.0, W_SEMI), rect(42.0, 0.0, cw - 100.0, ch), wc(a, 1.0), Align::Left);
                draw_text(
                    rt,
                    if on { t("Activado", "On") } else { t("Desactivado", "Off") },
                    &font(13.0, W_SEMI),
                    rect(cw - 140.0, 0.0, cw - 14.0, ch),
                    if on { rgba(48, 199, 89, a) } else { wc(a, 0.55) },
                    Align::Right,
                );
            }
            Act::Note => {
                draw_symbol(rt, "\u{E995}", rect(12.0, 0.0, 40.0, ch), 15.0, wc(a, 1.0));
                draw_text(rt, &self.act_text, &font(13.0, W_SEMI), rect(46.0, 0.0, cw - 14.0, ch), wc(a, 1.0), Align::Left);
            }
            Act::None => {}
        }
    }

    fn draw_expanded(&mut self, rt: &Rt, a: f32) {
        let c = self.cw / 2.0;
        let tab = self.tab;
        self.pill(rt, rect(c - 120.0, 8.0, c - 4.0, 32.0), "\u{E80A}", t("Panel", "Panel"), a, || set_tab(0), true, tab == 0);
        self.pill(rt, rect(c + 4.0, 8.0, c + 120.0, 32.0), "\u{E995}", t("Volumen", "Volume"), a, || set_tab(1), true, tab == 1);
        if tab == 1 { self.draw_volume(rt, a) } else { self.draw_panel(rt, a) }
    }

    fn draw_panel(&mut self, rt: &Rt, a: f32) {
        // ---- musica
        let mc = rect(16.0, 44.0, 356.0, 176.0);
        self.card(rt, mc, a);
        let ar = rect(mc.left + 14.0, mc.top + 14.0, mc.left + 118.0, mc.top + 118.0);
        self.draw_art(rt, ar, 14.0, a);
        let (tx, tr) = (ar.right + 14.0, mc.right - 14.0);
        let m = self.media.clone();
        if m.has {
            let f = self.focus_media();
            self.add_btn(rect(ar.left, ar.top, tr, mc.top + 70.0), f, false);
            let title = if m.title.is_empty() { t("Sin título", "Untitled").to_string() } else { m.title.clone() };
            draw_text(rt, &title, &font(15.0, W_SEMI), rect(tx, mc.top + 14.0, tr, mc.top + 36.0), wc(a, 1.0), Align::Left);
            draw_text(rt, &m.artist, &font(13.0, W_NORMAL), rect(tx, mc.top + 36.0, tr, mc.top + 54.0), wc(a, 0.65), Align::Left);
            draw_text(rt, &m.app, &font(11.0, W_NORMAL), rect(tx, mc.top + 54.0, tr, mc.top + 70.0), wc(a, 0.4), Align::Left);
            let mut pos = m.pos + if m.playing { tick().wrapping_sub(m.pos_tick) as f64 / 1000.0 } else { 0.0 };
            if m.dur > 0.0 {
                pos = pos.min(m.dur);
            }
            let py = mc.top + 78.0;
            fill_round(rt, rect(tx, py, tr, py + 4.0), 2.0, wc(a, 0.2));
            if m.dur > 0.0 {
                fill_round(rt, rect(tx, py, tx + (tr - tx) * (pos / m.dur) as f32, py + 4.0), 2.0, wc(a, 0.9));
                draw_text(rt, &format!("-{}", clock(m.dur - pos)), &font(10.5, W_NORMAL), rect(tr - 60.0, py + 6.0, tr, py + 20.0), wc(a, 0.5), Align::Right);
            }
            draw_text(rt, &clock(pos), &font(10.5, W_NORMAL), rect(tx, py + 6.0, tx + 60.0, py + 20.0), wc(a, 0.5), Align::Left);
        } else {
            draw_text(rt, t("Nada en reproducción", "Nothing playing"), &font(15.0, W_SEMI), rect(tx, mc.top + 26.0, tr, mc.top + 48.0), wc(a, 1.0), Align::Left);
            draw_text(rt, t("Pon música o un video", "Play some music or a video"), &font(12.5, W_NORMAL), rect(tx, mc.top + 48.0, tr, mc.top + 66.0), wc(a, 0.55), Align::Left);
        }
        let (cx, by) = ((tx + tr) / 2.0, mc.top + 104.0);
        self.btn(rt, rect(cx - 56.0, by, cx - 24.0, by + 28.0), "\u{E892}", 14.0, a, || send_keys(&[VK_MEDIA_PREV_TRACK]), true, false);
        let g = if m.playing { "\u{E769}" } else { "\u{E768}" };
        self.btn(rt, rect(cx - 18.0, by - 2.0, cx + 18.0, by + 30.0), g, 20.0, a, || send_keys(&[VK_MEDIA_PLAY_PAUSE]), true, false);
        self.btn(rt, rect(cx + 24.0, by, cx + 56.0, by + 28.0), "\u{E893}", 14.0, a, || send_keys(&[VK_MEDIA_NEXT_TRACK]), true, false);

        // ---- clima
        let wr = rect(368.0, 44.0, 540.0, 176.0);
        self.card(rt, wr, a);
        let w = weather::info();
        if w.ok {
            weather::icon(rt, w.code, w.day, wr.left + 34.0, wr.top + 32.0, 34.0);
            draw_text_v(rt, &format!("{:.0}{}", w.temp, weather::unit()), &font_ex(34.0, DWRITE_LIGHT, true), rect(wr.left + 14.0, wr.top + 52.0, wr.right, wr.top + 94.0), wc(a, 1.0), Align::Left, false);
            draw_text(rt, &w.city, &font(12.5, W_SEMI), rect(wr.left + 14.0, wr.top + 94.0, wr.right - 10.0, wr.top + 110.0), wc(a, 1.0), Align::Left);
            draw_text(rt, weather::text(w.code), &font(11.5, W_NORMAL), rect(wr.left + 14.0, wr.top + 109.0, wr.right - 10.0, wr.top + 124.0), wc(a, 0.6), Align::Left);
            draw_text(rt, &format!("↑{:.0}° ↓{:.0}°", w.tmax, w.tmin), &font(11.5, W_NORMAL), rect(wr.left + 14.0, wr.top + 14.0, wr.right - 12.0, wr.top + 30.0), wc(a, 0.6), Align::Right);
        } else {
            draw_symbol(rt, "\u{E706}", rect(wr.left, wr.top + 20.0, wr.right, wr.top + 70.0), 26.0, wc(a, 0.8));
            draw_text(rt, t("Clima", "Weather"), &font(14.0, W_SEMI), rect(wr.left, wr.top + 74.0, wr.right, wr.top + 94.0), wc(a, 1.0), Align::Center);
            let sub = if !w.err.is_empty() { w.err.clone() } else { t("Cargando…", "Loading…").to_string() };
            draw_text(rt, &sub, &font(11.0, W_NORMAL), rect(wr.left + 8.0, wr.top + 94.0, wr.right - 8.0, wr.top + 112.0), wc(a, 0.55), Align::Center);
        }
        self.add_btn(wr, weather::ask_city, false);

        // ---- calendario con el progreso del ano
        let cc = rect(552.0, 44.0, 704.0, 176.0);
        self.card(rt, cc, a);
        let st = local_time();
        let wd = format_date("dddd", &st).to_uppercase();
        draw_text(rt, &wd, &font(11.5, W_SEMI), rect(cc.left + 14.0, cc.top + 12.0, cc.right - 10.0, cc.top + 28.0), rgba(255, 69, 58, a), Align::Left);
        draw_text_v(rt, &st.wDay.to_string(), &font_ex(40.0, DWRITE_LIGHT, true), rect(cc.left + 12.0, cc.top + 26.0, cc.right, cc.top + 78.0), wc(a, 1.0), Align::Left, false);
        draw_text(rt, &format_date("MMMM yyyy", &st), &font(12.0, W_NORMAL), rect(cc.left + 14.0, cc.top + 80.0, cc.right - 10.0, cc.top + 96.0), wc(a, 0.7), Align::Left);
        let (day, yp) = year_progress(&st);
        draw_text(rt, &format!("{} {} · {}%", t("Día", "Day"), day, (yp * 100.0) as i32), &font(10.5, W_NORMAL), rect(cc.left + 14.0, cc.top + 100.0, cc.right - 10.0, cc.top + 114.0), wc(a, 0.55), Align::Left);
        fill_round(rt, rect(cc.left + 14.0, cc.top + 118.0, cc.right - 14.0, cc.top + 122.0), 2.0, wc(a, 0.2));
        fill_round(rt, rect(cc.left + 14.0, cc.top + 118.0, cc.left + 14.0 + (cc.right - cc.left - 28.0) * yp, cc.top + 122.0), 2.0, rgba(255, 69, 58, a));
        self.add_btn(cc, || send_keys(&[VK_LWIN, VK_N]), false); // calendario de Windows

        // ---- sistema
        let sc = rect(16.0, 188.0, 452.0, 252.0);
        self.card(rt, sc, a);
        let mem = mem_load();
        let (free, total) = disk_c();
        let cy = (sc.top + sc.bottom) / 2.0;
        let fb = font(12.0, W_SEMI);
        let fs = font(10.5, W_NORMAL);
        ring(rt, sc.left + 30.0, cy, 13.0, 4.0, self.cpu, rgba(48, 199, 89, a));
        draw_text(rt, &format!("{}%", (self.cpu * 100.0).round() as i32), &fb, rect(sc.left + 50.0, cy - 16.0, sc.left + 104.0, cy), wc(a, 1.0), Align::Left);
        draw_text(rt, "CPU", &fs, rect(sc.left + 50.0, cy, sc.left + 104.0, cy + 14.0), wc(a, 0.5), Align::Left);
        ring(rt, sc.left + 134.0, cy, 13.0, 4.0, mem, with_a(th().accent, a));
        draw_text(rt, &format!("{}%", (mem * 100.0).round() as i32), &fb, rect(sc.left + 154.0, cy - 16.0, sc.left + 208.0, cy), wc(a, 1.0), Align::Left);
        draw_text(rt, "RAM", &fs, rect(sc.left + 154.0, cy, sc.left + 208.0, cy + 14.0), wc(a, 0.5), Align::Left);
        let du = if total > 0 { 1.0 - free as f32 / total as f32 } else { 0.0 };
        ring(rt, sc.left + 238.0, cy, 13.0, 4.0, du, rgba(255, 159, 10, a));
        draw_text(rt, &format!("{:.0} GB", free as f64 / 1073741824.0), &fb, rect(sc.left + 258.0, cy - 16.0, sc.left + 330.0, cy), wc(a, 1.0), Align::Left);
        draw_text(rt, t("libres en C:", "free on C:"), &fs, rect(sc.left + 258.0, cy, sc.left + 330.0, cy + 14.0), wc(a, 0.5), Align::Left);
        draw_text(rt, &format!("↓ {}", speed(self.net_in)), &font(11.5, W_SEMI), rect(sc.left + 338.0, cy - 16.0, sc.right - 10.0, cy), wc(a, 1.0), Align::Left);
        draw_text(rt, &format!("↑ {}", speed(self.net_out)), &font(11.5, W_NORMAL), rect(sc.left + 338.0, cy, sc.right - 10.0, cy + 14.0), wc(a, 0.6), Align::Left);
        self.add_btn(sc, || run_shell("taskmgr.exe", ""), false);

        // ---- energia
        let pc = rect(464.0, 188.0, 704.0, 252.0);
        self.card(rt, pc, a);
        let acts: [(&str, Rc<dyn Fn()>); 5] = [
            ("\u{E7F4}", Rc::new(|| send_keys(&[VK_LWIN, VK_D]))), // mostrar el escritorio
            ("\u{E72E}", Rc::new(|| unsafe {
                let _ = LockWorkStation();
            })),
            ("\u{E708}", Rc::new(|| unsafe {
                let _ = SetSuspendState(0, 0, 0);
            })),
            ("\u{E777}", Rc::new(|| {
                if confirm(t("¿Reiniciar ahora?", "Restart now?")) {
                    run_shell("shutdown.exe", "/r /t 0");
                }
            })),
            ("\u{E7E8}", Rc::new(|| {
                if confirm(t("¿Apagar el equipo ahora?", "Shut down now?")) {
                    run_shell("shutdown.exe", "/s /t 0");
                }
            })),
        ];
        for (i, (g, f)) in acts.into_iter().enumerate() {
            let (x, y) = (pc.left + 24.0 + i as f32 * 48.0, (pc.top + pc.bottom) / 2.0);
            self.btn(rt, rect(x - 18.0, y - 18.0, x + 18.0, y + 18.0), g, 14.0, a, move || f(), false, true);
        }
    }

    fn refresh_audio(&mut self) {
        if self.drag_slider >= 0 {
            return; // no cambiar la lista mientras se arrastra
        }
        volume::hook();
        self.apps = volume::sessions();
    }

    fn draw_volume(&mut self, rt: &Rt, a: f32) {
        // ---- salida principal
        // con EarTrumpet instalado, su tarjeta ocupa la columna derecha
        let et = crate::eartrumpet::installed();
        let right = if et { 448.0 } else { 704.0 };
        if et {
            self.draw_eartrumpet(rt, rect(464.0, 44.0, 704.0, 252.0), a);
        }
        let mc = rect(16.0, 44.0, right, 108.0);
        self.card(rt, mc, a);
        let cy = (mc.top + mc.bottom) / 2.0;
        let (mv, mm) = volume::master();
        self.btn(rt, rect(mc.left + 12.0, cy - 18.0, mc.left + 48.0, cy + 18.0), vol_glyph(mv, mm), 15.0, a, move || volume::set_master_mute(!mm), true, true);
        let name = volume::device_name();
        let name = if name.is_empty() { t("Salida de audio", "Audio output").to_string() } else { name };
        draw_text(rt, &name, &font(12.5, W_SEMI), rect(mc.left + 62.0, mc.top + 8.0, mc.right - 64.0, mc.top + 28.0), wc(a, 1.0), Align::Left);
        self.slider(rt, rect(mc.left + 62.0, mc.top + 34.0, mc.right - 64.0, mc.top + 50.0), mv, mm, a, volume::set_master);
        let txt = if mm { t("Silencio", "Muted").to_string() } else { format!("{}%", (mv * 100.0).round() as i32) };
        draw_text(rt, &txt, &font(13.0, W_SEMI), rect(mc.right - 62.0, mc.top, mc.right - 12.0, mc.bottom), wc(a, if mm { 0.5 } else { 1.0 }), Align::Right);

        // ---- apps que estan usando el sonido
        let ac = rect(16.0, 116.0, right, 252.0);
        self.card(rt, ac, a);
        if self.apps.is_empty() {
            draw_symbol(rt, "\u{E8D6}", rect(ac.left, ac.top + 26.0, ac.right, ac.top + 66.0), 22.0, wc(a, 0.45));
            draw_text(rt, t("Ninguna app está usando el sonido", "No app is playing sound"), &font(13.0, W_SEMI), rect(ac.left, ac.top + 70.0, ac.right, ac.top + 90.0), wc(a, 0.8), Align::Center);
            draw_text(rt, t("Pon música o un video y aparecerá aquí", "Play music or a video and it will show up here"), &font(11.5, W_NORMAL), rect(ac.left, ac.top + 90.0, ac.right, ac.top + 108.0), wc(a, 0.5), Align::Center);
        }
        let rows = self.apps.len().min(4);
        for i in 0..rows {
            let (aname, aexe, avol, amute) = {
                let p = &self.apps[i];
                (p.name.clone(), p.exe.clone(), p.vol, p.mute)
            };
            let y = ac.top + 6.0 + i as f32 * 32.0;
            let ry = y + 16.0;
            let ir = rect(ac.left + 14.0, ry - 11.0, ac.left + 36.0, ry + 11.0);
            match (!aexe.is_empty()).then(|| crate::icons::get_icon(&aexe, &aname, px(22.0), None)).flatten() {
                Some(b) => draw_bitmap_hq(&b, ir, a, None),
                None => draw_symbol(rt, if aexe.is_empty() { "\u{E7F3}" } else { "\u{E8D6}" }, ir, 13.0, wc(a, 0.7)),
            }
            draw_text(rt, &aname, &font(12.0, W_NORMAL), rect(ac.left + 44.0, y, ac.left + if et { 150.0 } else { 200.0 }, y + 32.0), wc(a, 0.9), Align::Left);
            self.slider(rt, rect(ac.left + if et { 160.0 } else { 210.0 }, ry - 8.0, ac.right - 96.0, ry + 8.0), avol, amute, a, move |v| {
                if let Some(p) = isl().and_then(|s| s.apps.get_mut(i)) {
                    p.set_volume(v);
                }
            });
            let txt = if amute { "—".to_string() } else { ((avol * 100.0).round() as i32).to_string() };
            draw_text(rt, &txt, &font(12.0, W_SEMI), rect(ac.right - 88.0, y, ac.right - 52.0, y + 32.0), wc(a, if amute { 0.5 } else { 1.0 }), Align::Right);
            self.btn(rt, rect(ac.right - 44.0, ry - 13.0, ac.right - 18.0, ry + 13.0), vol_glyph(avol, amute), 12.0, a, move || {
                if let Some(p) = isl().and_then(|s| s.apps.get_mut(i)) {
                    p.toggle_mute();
                }
            }, true, false);
        }
        let more = self.apps.len().saturating_sub(4);
        if more > 0 {
            draw_text(rt, &format!("+{more}"), &font(10.5, W_NORMAL), rect(ac.left, ac.bottom - 16.0, ac.right - 14.0, ac.bottom - 2.0), wc(a, 0.5), Align::Right);
        }
        self.btn(rt, rect(ac.right - 44.0, ac.bottom - 30.0, ac.right - 14.0, ac.bottom - 4.0), "\u{E9E9}", 12.0, a, || run_shell("ms-settings:apps-volume", ""), false, false);
    }

    fn draw_eartrumpet(&mut self, rt: &Rt, ec: RectF, a: f32) {
        self.card(rt, ec, a);
        let cx = (ec.left + ec.right) / 2.0;
        let ir = rect(cx - 22.0, ec.top + 12.0, cx + 22.0, ec.top + 56.0);
        if let Some(app) = crate::eartrumpet::app() {
            crate::icons::draw_app_icon(rt, &app.shell_path(), &app.name, ir, px(44.0), a, false);
        }
        draw_text(rt, "EarTrumpet", &font(14.0, W_SEMI), rect(ec.left, ec.top + 60.0, ec.right, ec.top + 80.0), wc(a, 1.0), Align::Center);
        draw_text(rt, t("Mezclador de volumen avanzado", "Advanced volume mixer"), &font(11.0, W_NORMAL), rect(ec.left, ec.top + 80.0, ec.right, ec.top + 96.0), wc(a, 0.55), Align::Center);
        let (x0, x1) = (ec.left + 14.0, ec.right - 14.0);
        self.pill(rt, rect(x0, ec.top + 106.0, x1, ec.top + 136.0), "\u{E9E9}", t("Abrir mezclador de EarTrumpet", "Open EarTrumpet mixer"), a, open_eartrumpet, false, true);
        self.pill(rt, rect(x0, ec.top + 142.0, x1, ec.top + 170.0), "\u{E7F3}", t("Configuración de sonido", "Sound settings"), a, || run_shell("ms-settings:sound", ""), false, false);
        self.pill(rt, rect(x0, ec.top + 176.0, x1, ec.top + 204.0), "\u{E8D6}", t("Mezclador de Windows", "Windows mixer"), a, || run_shell("ms-settings:apps-volume", ""), false, false);
    }

    fn stats(&mut self) {
        let q = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
        let (mut i, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
        unsafe {
            let _ = GetSystemTimes(Some(&mut i), Some(&mut k), Some(&mut u));
        }
        let (idle, total) = (q(i), q(k) + q(u));
        if self.last_total != 0 && total > self.last_total {
            self.cpu = 1.0 - (idle - self.last_idle) as f32 / (total - self.last_total) as f32;
        }
        self.last_idle = idle;
        self.last_total = total;
        unsafe {
            let mut tb: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
            if GetIfTable2(&mut tb).is_ok() && !tb.is_null() {
                let t2 = &*tb;
                let rows = std::slice::from_raw_parts(t2.Table.as_ptr(), t2.NumEntries as usize);
                let (mut inb, mut outb) = (0u64, 0u64);
                for r in rows {
                    // solo adaptadores de hardware conectados (sin loopback ni filtros duplicados)
                    if r.OperStatus != IfOperStatusUp || r.Type == 24 || (r.InterfaceAndOperStatusFlags._bitfield & 1) == 0 {
                        continue;
                    }
                    inb += r.InOctets;
                    outb += r.OutOctets;
                }
                FreeMibTable(tb as _);
                let now = tick();
                if self.last_net != 0 && now > self.last_net {
                    let dt = (now - self.last_net) as f64 / 1000.0;
                    self.net_in = inb.saturating_sub(self.last_in) as f64 / dt;
                    self.net_out = outb.saturating_sub(self.last_out) as f64 / dt;
                }
                self.last_in = inb;
                self.last_out = outb;
                self.last_net = now;
            }
        }
    }

    fn update_art(&mut self) {
        if self.media.version == self.art_version {
            return;
        }
        self.art_version = self.media.version;
        self.art = None;
        let n = self.media.art_px;
        if n > 0 && self.media.art.len() == (n * n * 4) as usize {
            let props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            self.art = unsafe { rt().CreateBitmap(D2D_SIZE_U { width: n, height: n }, Some(self.media.art.as_ptr() as _), n * 4, &props).ok() };
        }
        self.media.art = Vec::new();
    }

    fn note(&mut self, text: &str, ms: u32) {
        self.act_text = text.to_string();
        self.show_activity(Act::Note, 0, false, ms);
    }

    fn show_activity(&mut self, kind: Act, value: i32, flag: bool, ms: u32) {
        self.act = kind;
        self.act_value = value;
        self.act_flag = flag;
        self.act_until = tick() + ms;
        unsafe {
            SetTimer(Some(self.s.hwnd), 4, ms + 20, None);
        }
        self.retarget();
        crate::shell::top_bars_refresh(); // si la barra esta oculta, la isla aparece un momento para el aviso
    }

    fn cursor_inside(&self) -> bool {
        let mut p = POINT::default();
        let mut r = RECT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
            let _ = GetWindowRect(self.s.hwnd, &mut r);
        }
        p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom + px(4.0)
    }

    fn busy(&self) -> bool {
        self.hover || self.expanded || self.drag_slider >= 0 || (self.act != Act::None && tick() < self.act_until)
    }

    fn context_menu(&mut self) {
        let v = vec![
            M::act(t("Cambiar ciudad del clima…", "Change weather city…"), weather::ask_city),
            M::act(t("Volumen de las apps", "App volume"), || {
                if let Some(s) = isl() {
                    s.tab = 1;
                    s.refresh_audio();
                    s.expanded = true;
                    s.retarget();
                }
            }),
            M::act(t("Configuración de sonido", "Sound settings"), || run_shell("ms-settings:sound", "")),
            M::sep(),
            M::act(t("Ocultar la isla", "Hide the island"), || {
                cfg().island = false;
                config::save();
                if let Some(s) = isl() {
                    s.slide_to(true);
                }
            }),
        ];
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        menu::show(v, p.x, p.y, false, None);
    }
}

fn set_tab(i: i32) {
    if let Some(s) = isl() {
        s.tab = i;
        if i == 1 {
            s.refresh_audio();
        }
        s.s.invalidate();
    }
}

fn mem_load() -> f32 {
    let mut ms = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe {
        let _ = GlobalMemoryStatusEx(&mut ms);
    }
    ms.dwMemoryLoad as f32 / 100.0
}
fn disk_c() -> (u64, u64) {
    let (mut free, mut total) = (0u64, 0u64);
    unsafe {
        let _ = GetDiskFreeSpaceExW(w!("C:\\"), None, Some(&mut total), Some(&mut free));
    }
    (free, total)
}
fn year_progress(st: &SYSTEMTIME) -> (i32, f32) {
    let leap = (st.wYear % 4 == 0 && st.wYear % 100 != 0) || st.wYear % 400 == 0;
    let mdays = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let day: i32 = mdays[..(st.wMonth as usize - 1).min(11)].iter().sum::<i32>() + st.wDay as i32;
    (day, day as f32 / if leap { 366.0 } else { 365.0 })
}

const DWRITE_LIGHT: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT = windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_LIGHT;

impl View for Island {
    fn surf(&mut self) -> &mut Surface {
        &mut self.s
    }
    fn paint(&mut self, rt: &Rt) {
        self.btns.clear();
        self.sliders.clear();
        // fondo negro solido: sin desenfoque de DWM ni degradados por cuadro
        fill_rect(rt, rect(0.0, 0.0, self.s.wd() + 1.0, self.s.hd() + 1.0), rgba(0, 0, 0, 1.0));
        let a = self.content_alpha();
        if a <= 0.01 {
            return;
        }
        let me = self as *mut Island;
        with_transform(rt, Matrix3x2::translation(0.0, T), || {
            let s = unsafe { &mut *me };
            match s.mode() {
                Mode::Idle => s.draw_idle(rt, a),
                Mode::Play => s.draw_play(rt, a),
                Mode::Peek => {
                    if s.media.has { s.draw_track(rt, a) } else { s.draw_day(rt, a) }
                }
                Mode::Act => s.draw_activity(rt, a),
                Mode::Exp => s.draw_expanded(rt, a),
            }
        });
    }

    fn handle(&mut self, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let h = Some(self.s.hwnd);
        match m {
            WM_MOUSEACTIVATE => Some(LRESULT(MA_NOACTIVATE as isize)),
            WM_MOUSEMOVE => {
                let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.s.hwnd, dwHoverTime: 0 };
                unsafe {
                    let _ = TrackMouseEvent(&mut tme);
                    let _ = KillTimer(h, 5);
                }
                if !self.hover {
                    self.hover = true;
                    self.retarget();
                }
                let (mx, my) = (dip(x_lparam(lp)), dip(y_lparam(lp)));
                if self.drag_slider >= 0 {
                    self.set_slider(self.drag_slider as usize, mx);
                    return Some(LRESULT(0));
                }
                let hot = self.btns.iter().rposition(|b| inside(&b.r, mx, my)).map(|i| i as i32).unwrap_or(-1);
                if hot != self.hot {
                    self.hot = hot;
                    self.s.invalidate();
                }
                Some(LRESULT(0))
            }
            WM_MOUSELEAVE => {
                unsafe {
                    SetTimer(h, 5, if self.expanded { 650 } else { 220 }, None);
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                let (mx, my) = (dip(x_lparam(lp)), dip(y_lparam(lp)));
                if self.expanded && self.tab == 1 {
                    if let Some(i) = self.sliders.iter().position(|s| inside(&s.r, mx, my)) {
                        self.drag_slider = i as i32;
                        unsafe {
                            SetCapture(self.s.hwnd);
                        }
                        self.set_slider(i, mx);
                    }
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                let (mx, my) = (dip(x_lparam(lp)), dip(y_lparam(lp)));
                if self.drag_slider >= 0 {
                    self.drag_slider = -1;
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    self.refresh_audio();
                    self.s.invalidate();
                    return Some(LRESULT(0));
                }
                if let Some(b) = self.btns.iter().rev().find(|b| inside(&b.r, mx, my)) {
                    let (f, keep) = (b.f.clone(), b.keep);
                    if !keep {
                        self.expanded = false;
                        self.retarget();
                    }
                    f();
                    self.s.invalidate();
                    return Some(LRESULT(0));
                }
                if !self.expanded {
                    self.expanded = true;
                    self.retarget();
                }
                Some(LRESULT(0))
            }
            WM_RBUTTONUP => {
                self.context_menu();
                Some(LRESULT(0))
            }
            WM_INPUT => {
                // Bloq Mayus / Bloq Num
                let mut ri = RAWINPUT::default();
                let mut sz = std::mem::size_of::<RAWINPUT>() as u32;
                let n = unsafe { GetRawInputData(HRAWINPUT(lp.0 as _), RID_INPUT, Some(&mut ri as *mut _ as _), &mut sz, std::mem::size_of::<RAWINPUTHEADER>() as u32) };
                if n != u32::MAX && ri.header.dwType == RIM_TYPEKEYBOARD.0 {
                    let kb = unsafe { ri.data.keyboard };
                    let up = kb.Flags as u32 & RI_KEY_BREAK != 0;
                    if kb.VKey == VK_CAPITAL.0 {
                        if !up && !self.caps_down {
                            self.caps_on = !self.caps_on;
                            self.show_activity(Act::Caps, 0, self.caps_on, 1500);
                        }
                        self.caps_down = !up;
                    } else if kb.VKey == VK_NUMLOCK.0 {
                        if !up && !self.num_down {
                            self.num_on = !self.num_on;
                            self.show_activity(Act::Num, 0, self.num_on, 1500);
                        }
                        self.num_down = !up;
                    }
                }
                None
            }
            WM_CAPTURECHANGED => {
                if self.drag_slider >= 0 && lp.0 as *mut std::ffi::c_void != self.s.hwnd.0 {
                    self.drag_slider = -1;
                    self.s.invalidate();
                }
                Some(LRESULT(0))
            }
            WM_TIMER => {
                match wp.0 {
                    1 => self.step(),
                    2 => self.s.invalidate(),
                    3 => {
                        self.stats();
                        if self.expanded && self.tab == 1 {
                            self.refresh_audio();
                        }
                        self.s.invalidate();
                    }
                    4 => {
                        unsafe {
                            let _ = KillTimer(h, 4);
                        }
                        self.act = Act::None;
                        self.retarget();
                        crate::shell::top_bars_refresh();
                    }
                    5 => {
                        if !self.cursor_inside() && !menu::open() && self.drag_slider < 0 {
                            unsafe {
                                let _ = KillTimer(h, 5);
                            }
                            self.apps.clear();
                            self.hover = false;
                            self.expanded = false;
                            self.hot = -1;
                            self.retarget();
                            crate::shell::top_bars_refresh();
                        }
                    }
                    6 => weather::fetch(),
                    7 => self.slide_step(),
                    _ => {}
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

// ---------------------------------------------------------------- API
pub fn create() {
    if !cfg().island {
        return;
    }
    let i: &'static mut Island = Box::leak(Box::new(Island {
        s: Surface::default(),
        cw: 230.0,
        ch: 32.0,
        vw: 0.0,
        vh: 0.0,
        tw: 230.0,
        th: 32.0,
        hover: false,
        expanded: false,
        animating: false,
        tab: 0,
        act: Act::None,
        act_value: 0,
        act_flag: false,
        act_text: String::new(),
        act_until: 0,
        media: Snap::default(),
        art: None,
        art_version: 0,
        btns: Vec::new(),
        sliders: Vec::new(),
        drag_slider: -1,
        hot: -1,
        caps_on: false,
        num_on: false,
        caps_down: false,
        num_down: false,
        apps: Vec::new(),
        cpu: 0.0,
        last_idle: 0,
        last_total: 0,
        last_in: 0,
        last_out: 0,
        last_net: 0,
        net_in: 0.0,
        net_out: 0.0,
        slide: 0.0,
        slide_from: 0.0,
        hiding: false,
        slide_start: 0,
    }));
    i.s.radius = 8.0;
    i.s.dwm_round = true; // esquinas suavizadas y sombra de Windows 11
    let p = i as *mut Island;
    surface::create(unsafe { &mut *p }, WS_EX_TOPMOST | WS_EX_NOACTIVATE, false, false); // opaca
    unsafe {
        i.caps_on = GetKeyState(VK_CAPITAL.0 as i32) & 1 != 0;
        i.num_on = GetKeyState(VK_NUMLOCK.0 as i32) & 1 != 0;
        let rid = RAWINPUTDEVICE { usUsagePage: 0x01, usUsage: 0x06, dwFlags: RIDEV_INPUTSINK, hwndTarget: i.s.hwnd };
        let _ = RegisterRawInputDevices(&[rid], std::mem::size_of::<RAWINPUTDEVICE>() as u32);
    }
    i.target_size();
    i.cw = i.tw;
    i.ch = i.th;
    i.place();
    surface::show(unsafe { &mut *p }, true, false);
    unsafe {
        SetTimer(Some(i.s.hwnd), 3, 60000, None);
        SetTimer(Some(i.s.hwnd), 6, 30 * 60 * 1000, None);
    }
    volume::hook();
    *ISL.get() = Some(i);
}

pub fn show(on: bool) {
    if !cfg().island {
        return;
    }
    if let Some(i) = isl() {
        if on {
            i.slide_to(false);
        } else if !i.busy() {
            i.slide_to(true);
        }
    }
}

pub fn busy() -> bool {
    isl().is_some_and(|i| i.s.visible() && i.busy())
}

pub fn on_media() {
    let Some(i) = isl() else { return };
    let n = media::get();
    let changed = n.track_changed && n.has && !n.title.is_empty();
    let keep_art = n.version == i.art_version;
    i.media = n;
    if !keep_art {
        i.update_art();
    }
    if changed && !i.expanded && !i.hover {
        i.show_activity(Act::Track, 0, false, 2600);
    } else {
        i.retarget();
    }
}

pub fn on_volume(level: i32, muted: bool) {
    let Some(i) = isl() else { return };
    if i.expanded {
        if i.tab == 1 {
            i.s.invalidate();
        }
        return;
    }
    i.show_activity(Act::Volume, level, muted, 1600);
}

pub fn invalidate() {
    if let Some(i) = isl() {
        i.s.invalidate();
    }
}

fn open_eartrumpet() {
    if let Some(s) = isl() {
        s.note(t("Abriendo EarTrumpet…", "Opening EarTrumpet…"), 8000);
    }
    crate::eartrumpet::open(|ok| {
        if let Some(s) = isl() {
            if ok {
                s.act = Act::None;
                s.retarget();
            } else {
                s.note(t("No se pudo abrir el mezclador de EarTrumpet", "Couldn't open the EarTrumpet mixer"), 3500);
            }
        }
    });
}
