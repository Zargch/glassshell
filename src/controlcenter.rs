// Centro de control: volumen, modo oscuro, musica y accesos rapidos.
use crate::gfx::*;
use crate::i18n::t;
use crate::menu;
use crate::surface::{self, Surface, View};
use crate::util::*;
use crate::volume;
use std::rc::Rc;
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

fn set_dark_mode(dark: bool) {
    let v: u32 = if dark { 0 } else { 1 };
    unsafe {
        let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        for name in [w!("AppsUseLightTheme"), w!("SystemUsesLightTheme")] {
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_DWORD.0, Some(&v as *const _ as _), 4);
        }
        let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(w!("ImmersiveColorSet").as_ptr() as isize), SMTO_ABORTIFHUNG, 200, None);
    }
}

struct Btn {
    r: RectF,
    f: Rc<dyn Fn()>,
    keep: bool,
}

const W: f32 = 330.0;
const P: f32 = 12.0;
const G: f32 = 10.0;

#[derive(Default)]
struct Cc {
    s: Surface,
    btns: Vec<Btn>,
    slider: RectF,
    dragging: bool,
    hot: i32,
}
static CC: Ui<Option<&'static mut Cc>> = Ui::new(None);
fn cc() -> Option<&'static mut Cc> {
    CC.get().as_deref_mut().map(|d| unsafe { &mut *(d as *mut Cc) })
}

fn tile() -> Color {
    if th().dark { rgba(255, 255, 255, 0.1) } else { rgba(255, 255, 255, 0.55) }
}

impl Cc {
    fn toggle(&mut self, rt: &Rt, x: f32, y: f32, glyph: &str, title: &str, sub: &str, on: bool, keep: bool, f: impl Fn() + 'static) {
        let t_ = th();
        fill_ellipse(rt, x + 15.0, y + 15.0, 15.0, 15.0, if on { t_.accent } else { with_a(t_.text, 0.12) });
        draw_symbol(rt, glyph, rect(x, y, x + 30.0, y + 30.0), 14.0, if on { rgba(255, 255, 255, 1.0) } else { t_.text });
        draw_text(rt, title, &font(12.5, W_SEMI), rect(x + 38.0, y - 1.0, x + 140.0, y + 15.0), t_.text, Align::Left);
        draw_text(rt, sub, &font(11.0, W_NORMAL), rect(x + 38.0, y + 14.0, x + 140.0, y + 30.0), t_.text_dim, Align::Left);
        self.btns.push(Btn { r: rect(x, y, x + 130.0, y + 30.0), f: Rc::new(f), keep });
    }

    fn height() -> f32 {
        P * 2.0 + 130.0 + 62.0 + 58.0 + 64.0 + 3.0 * G
    }

    fn set_vol_from_x(&mut self, mx: f32) {
        let s = self.slider;
        volume::set_master(clamp((mx - s.left) / (s.right - s.left), 0.0, 1.0));
        self.s.invalidate();
    }

    fn open(&mut self, anchor_x: i32) {
        menu::close();
        volume::hook();
        let m = monitor_rect();
        let (ww, hh) = (px(W), px(Self::height()));
        let x = (m.right - ww - px(8.0)).min(anchor_x - ww / 2);
        let top = m.top + crate::menubar::height() + px(6.0);
        surface::set_bounds(self, x, top, ww, hh, Some(HWND_TOPMOST));
        surface::show(self, true, true);
    }

    fn close(&mut self) {
        surface::show(self, false, false);
    }
}

impl View for Cc {
    fn surf(&mut self) -> &mut Surface {
        &mut self.s
    }
    fn paint(&mut self, rt: &Rt) {
        self.btns.clear();
        let t_ = th();
        draw_glass(rt, rect(0.0, 0.0, self.s.wd(), self.s.hd()), self.s.radius, 0.15);
        let (x, mut y) = (P, P);
        let full = self.s.wd() - 2.0 * P;
        let half = (full - G) / 2.0;
        // conectividad
        fill_round(rt, rect(x, y, x + half, y + 130.0), 18.0, tile());
        let set = t("Ajustes", "Settings");
        self.toggle(rt, x + 10.0, y + 12.0, "\u{E701}", "Wi-Fi", set, true, false, || run_shell("ms-settings:network-wifi", ""));
        self.toggle(rt, x + 10.0, y + 50.0, "\u{E702}", "Bluetooth", set, true, false, || run_shell("ms-settings:bluetooth", ""));
        self.toggle(rt, x + 10.0, y + 88.0, "\u{E7F4}", t("Proyectar", "Project"), "Win+K", false, false, || send_keys(&[VK_LWIN, VK_K]));
        // modo oscuro / no molestar
        let bx = x + half + G;
        fill_round(rt, rect(bx, y, bx + half, y + 60.0), 18.0, tile());
        let dark = t_.dark;
        self.toggle(rt, bx + 10.0, y + 15.0, "\u{E708}", t("Modo oscuro", "Dark mode"), if dark { t("Activado", "On") } else { t("Desactivado", "Off") }, dark, true, move || set_dark_mode(!dark));
        fill_round(rt, rect(bx, y + 70.0, bx + half, y + 130.0), 18.0, tile());
        self.toggle(rt, bx + 10.0, y + 85.0, "\u{E708}", t("No molestar", "Do not disturb"), set, false, false, || run_shell("ms-settings:notifications", ""));
        y += 130.0 + G;
        // sonido
        fill_round(rt, rect(x, y, x + full, y + 62.0), 18.0, tile());
        draw_text(rt, t("Sonido", "Sound"), &font(12.5, W_SEMI), rect(x + 14.0, y + 8.0, x + full, y + 24.0), t_.text, Align::Left);
        let (v, muted) = volume::master();
        self.slider = rect(x + 14.0, y + 32.0, x + full - 14.0, y + 52.0);
        let sl = self.slider;
        fill_round(rt, sl, 10.0, with_a(t_.text, 0.12));
        let fw = ((sl.right - sl.left) * v).max(20.0);
        fill_round(rt, rect(sl.left, sl.top, sl.left + fw, sl.bottom), 10.0, if t_.dark { rgba(255, 255, 255, 0.9) } else { rgba(255, 255, 255, 1.0) });
        draw_symbol(rt, if muted { "\u{E74F}" } else { "\u{E767}" }, rect(sl.left, sl.top, sl.left + 22.0, sl.bottom), 11.0, rgba(80, 80, 86, 1.0));
        self.btns.push(Btn { r: rect(sl.left, sl.top, sl.left + 22.0, sl.bottom), f: Rc::new(move || volume::set_master_mute(!muted)), keep: true });
        y += 62.0 + G;
        // musica
        fill_round(rt, rect(x, y, x + full, y + 58.0), 18.0, tile());
        let np = crate::media::now_playing();
        let tr = x + full - 128.0;
        match &np {
            Some((title, artist, _)) if !title.is_empty() => {
                draw_text(rt, title, &font(12.5, W_SEMI), rect(x + 14.0, y + 10.0, tr, y + 30.0), t_.text, Align::Left);
                let sub = if artist.is_empty() { t("Reproduciendo", "Playing") } else { artist.as_str() };
                draw_text(rt, sub, &font(11.0, W_NORMAL), rect(x + 14.0, y + 29.0, tr, y + 47.0), with_a(t_.text, 0.6), Align::Left);
            }
            _ => draw_text(rt, t("Música", "Music"), &font(12.5, W_SEMI), rect(x + 14.0, y, tr, y + 58.0), t_.text, Align::Left),
        }
        let playing = np.as_ref().is_some_and(|n| n.2);
        let mg = ["\u{E892}", if playing { "\u{E769}" } else { "\u{E768}" }, "\u{E893}"];
        let mk = [VK_MEDIA_PREV_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_NEXT_TRACK];
        for i in 0..3 {
            let cx = x + full - 120.0 + i as f32 * 40.0;
            let r = rect(cx, y + 13.0, cx + 32.0, y + 45.0);
            if self.hot == self.btns.len() as i32 {
                fill_round(rt, r, 16.0, with_a(t_.text, 0.1));
            }
            draw_symbol(rt, mg[i], r, if i == 1 { 18.0 } else { 15.0 }, t_.text);
            let k = mk[i];
            self.btns.push(Btn { r, f: Rc::new(move || send_keys(&[k])), keep: true });
        }
        y += 58.0 + G;
        // accesos rapidos
        let q: [(&str, &str, Rc<dyn Fn()>); 4] = [
            ("\u{E722}", t("Captura", "Screenshot"), Rc::new(|| send_keys(&[VK_LWIN, VK_SHIFT, VK_S]))),
            ("\u{E72E}", t("Bloquear", "Lock"), Rc::new(|| unsafe {
                let _ = LockWorkStation();
            })),
            ("\u{E8EF}", t("Calculadora", "Calculator"), Rc::new(|| run_shell("calc.exe", ""))),
            ("\u{E713}", set, Rc::new(|| run_shell("ms-settings:", ""))),
        ];
        let qw = (full - 3.0 * G) / 4.0;
        for (i, (g, label, f)) in q.into_iter().enumerate() {
            let qx = x + i as f32 * (qw + G);
            let r = rect(qx, y, qx + qw, y + 64.0);
            fill_round(rt, r, 18.0, if self.hot == self.btns.len() as i32 { with_a(t_.text, 0.16) } else { tile() });
            draw_symbol(rt, g, rect(qx, y + 6.0, qx + qw, y + 38.0), 17.0, t_.text);
            draw_text(rt, label, &font(10.5, W_NORMAL), rect(qx, y + 38.0, qx + qw, y + 56.0), t_.text_dim, Align::Center);
            self.btns.push(Btn { r, f, keep: false });
        }
    }

    fn handle(&mut self, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let (mx, my) = (dip(x_lparam(lp)), dip(y_lparam(lp)));
        match m {
            WM_ACTIVATE => {
                if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE {
                    self.close();
                }
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                if wp.0 as u16 == VK_ESCAPE.0 {
                    self.close();
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                let s = self.slider;
                if mx >= s.left + 22.0 && mx <= s.right && my >= s.top - 4.0 && my <= s.bottom + 4.0 {
                    self.dragging = true;
                    unsafe {
                        SetCapture(self.s.hwnd);
                    }
                    self.set_vol_from_x(mx);
                }
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                if self.dragging {
                    self.set_vol_from_x(mx);
                    return Some(LRESULT(0));
                }
                let h = self.btns.iter().position(|b| inside(&b.r, mx, my)).map(|i| i as i32).unwrap_or(-1);
                if h != self.hot {
                    self.hot = h;
                    self.s.invalidate();
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                if self.dragging {
                    self.dragging = false;
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    return Some(LRESULT(0));
                }
                if let Some(b) = self.btns.iter().find(|b| inside(&b.r, mx, my)) {
                    let (f, keep) = (b.f.clone(), b.keep);
                    if !keep {
                        self.close();
                    }
                    f();
                    if keep {
                        self.s.invalidate();
                    }
                }
                Some(LRESULT(0))
            }
            WM_MOUSEWHEEL => {
                let d = ((wp.0 >> 16) & 0xFFFF) as i16;
                let (v, _) = volume::master();
                volume::set_master(v + if d > 0 { 0.04 } else { -0.04 });
                self.s.invalidate();
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

pub fn toggle(anchor_x: i32) {
    if cc().is_none() {
        let c: &'static mut Cc = Box::leak(Box::new(Cc { hot: -1, ..Default::default() }));
        c.s.radius = 8.0;
        c.s.dwm_round = true;
        let p = c as *mut Cc;
        surface::create(unsafe { &mut *p }, WS_EX_TOPMOST, false, true);
        *CC.get() = Some(c);
    }
    let c = cc().unwrap();
    if c.s.visible() { c.close() } else { c.open(anchor_x) }
}
