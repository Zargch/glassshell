// Ajustes (y bienvenida la primera vez): interruptores, deslizadores, ciudad del clima, atajos y
// actualizaciones. Lo que cambia ventanas enteras (barra, dock, isla...) pide reiniciar GlassShell.
use crate::config::{self, cfg};
use crate::gfx::*;
use crate::i18n::t;
use crate::surface::{self, Surface, View};
use crate::util::*;
use crate::{shell, updater, weather};
use std::rc::Rc;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};

struct Btn {
    r: RectF,
    f: Rc<dyn Fn()>,
}
struct Slider {
    r: RectF,
    min: f32,
    max: f32,
    set: Rc<dyn Fn(f32)>,
}

#[derive(Default)]
struct Settings {
    s: Surface,
    welcome: bool,
    needs_restart: bool,
    btns: Vec<Btn>,
    sliders: Vec<Slider>,
    drag: i32,
    hot: i32,
}
static SET: Ui<Option<&'static mut Settings>> = Ui::new(None);
fn st() -> Option<&'static mut Settings> {
    SET.get().as_deref_mut().map(|d| unsafe { &mut *(d as *mut Settings) })
}

const WW: f32 = 720.0;
const WH: f32 = 600.0;

/// Interruptor: (texto, valor, aplicar). `restart` = hace falta reiniciar para verlo.
struct Toggle {
    label: &'static str,
    on: bool,
    restart: bool,
    flip: fn(),
}

fn toggles() -> Vec<Toggle> {
    let c = cfg();
    vec![
        Toggle { label: t("Barra superior", "Top bar"), on: c.menubar, restart: true, flip: || cfg().menubar ^= true },
        Toggle { label: t("Ocultar la barra al usar apps", "Hide the bar while using apps"), on: c.menubar_autohide, restart: true, flip: || cfg().menubar_autohide ^= true },
        Toggle { label: "Dock", on: c.dock, restart: true, flip: || cfg().dock ^= true },
        Toggle { label: t("Ocultar el dock al usar apps", "Hide the dock while using apps"), on: c.dock_hide_with_apps, restart: true, flip: || cfg().dock_hide_with_apps ^= true },
        Toggle { label: t("Ocultar el dock siempre", "Always hide the dock"), on: c.dock_autohide, restart: true, flip: || cfg().dock_autohide ^= true },
        Toggle { label: t("Fondo de vidrio en el dock", "Glass background on the dock"), on: c.dock_background, restart: true, flip: || cfg().dock_background ^= true },
        Toggle {
            label: t("Ampliar iconos del dock", "Magnify dock icons"),
            on: c.dock_magnify > 1.01,
            restart: true,
            flip: || cfg().dock_magnify = if cfg().dock_magnify > 1.01 { 1.0 } else { 1.7 },
        },
        Toggle { label: t("Isla flotante", "Floating island"), on: c.island, restart: true, flip: || cfg().island ^= true },
        Toggle { label: t("Ocultar la barra de tareas", "Hide the Windows taskbar"), on: c.hide_taskbar, restart: true, flip: || cfg().hide_taskbar ^= true },
        Toggle { label: t("Ocultar todo en pantalla completa", "Hide everything in full screen"), on: c.hide_on_fullscreen, restart: false, flip: || cfg().hide_on_fullscreen ^= true },
        Toggle { label: t("Iconos con forma redondeada", "Rounded icon shapes"), on: c.squircle, restart: false, flip: || cfg().squircle ^= true },
        Toggle {
            label: t("Temperatura en °F", "Temperature in °F"),
            on: c.fahrenheit,
            restart: false,
            flip: || {
                cfg().fahrenheit ^= true;
                weather::fetch();
            },
        },
        Toggle {
            label: t("Iniciar con Windows", "Start with Windows"),
            on: shell::startup_enabled(),
            restart: false,
            flip: || shell::set_startup(!shell::startup_enabled()),
        },
        Toggle { label: t("Buscar actualizaciones solo", "Check for updates automatically"), on: c.check_updates, restart: false, flip: || cfg().check_updates ^= true },
    ]
}

impl Settings {
    fn button(&mut self, rt: &Rt, r: RectF, text: &str, primary: bool, f: impl Fn() + 'static) {
        let t_ = th();
        let hot = self.hot == self.btns.len() as i32;
        let bg = if primary { with_a(t_.accent, if hot { 0.85 } else { 1.0 }) } else { with_a(t_.text, if hot { 0.14 } else { 0.08 }) };
        fill_round(rt, r, 8.0, bg);
        draw_text(rt, text, &font(12.5, W_SEMI), r, if primary { rgba(255, 255, 255, 1.0) } else { t_.text }, Align::Center);
        self.btns.push(Btn { r, f: Rc::new(f) });
    }

    fn switch(&self, rt: &Rt, x: f32, cy: f32, on: bool) {
        let t_ = th();
        let r = rect(x, cy - 10.0, x + 36.0, cy + 10.0);
        fill_round(rt, r, 10.0, if on { t_.accent } else { with_a(t_.text, 0.18) });
        let kx = if on { x + 26.0 } else { x + 10.0 };
        fill_ellipse(rt, kx, cy, 7.5, 7.5, rgba(255, 255, 255, 1.0));
    }

    fn slider(&mut self, rt: &Rt, r: RectF, v: f32, min: f32, max: f32, label: &str, set: impl Fn(f32) + 'static) {
        let t_ = th();
        draw_text(rt, label, &font(12.5, W_NORMAL), rect(r.left, r.top - 22.0, r.right, r.top - 2.0), t_.text, Align::Left);
        let cy = (r.top + r.bottom) / 2.0;
        let f = clamp((v - min) / (max - min), 0.0, 1.0);
        let x = r.left + (r.right - r.left) * f;
        fill_round(rt, rect(r.left, cy - 2.5, r.right, cy + 2.5), 2.5, with_a(t_.text, 0.15));
        fill_round(rt, rect(r.left, cy - 2.5, x, cy + 2.5), 2.5, t_.accent);
        fill_ellipse(rt, x, cy, 8.0, 8.0, rgba(0, 0, 0, 0.15));
        fill_ellipse(rt, x, cy, 7.0, 7.0, rgba(255, 255, 255, 1.0));
        self.sliders.push(Slider { r: rect(r.left - 8.0, r.top - 6.0, r.right + 8.0, r.bottom + 6.0), min, max, set: Rc::new(set) });
    }

    fn set_slider(&mut self, i: usize, mx: f32) {
        let Some(s) = self.sliders.get(i) else { return };
        let f = clamp((mx - (s.r.left + 8.0)) / (s.r.right - s.r.left - 16.0), 0.0, 1.0);
        let set = s.set.clone();
        set(s.min + (s.max - s.min) * f);
        self.s.invalidate();
    }

    fn close(&mut self) {
        if self.welcome {
            cfg().welcomed = true;
            config::save();
            self.welcome = false;
        }
        surface::show(self, false, false);
    }
}

fn edit_hotkey(which: u8) {
    let cur = if which == 0 { cfg().hk_search.clone() } else { cfg().hk_apps.clone() };
    let prompt = t("Escribe el atajo (por ejemplo: Alt+Space, Ctrl+Shift+F, Win+A):", "Type the shortcut (e.g. Alt+Space, Ctrl+Shift+F, Win+A):");
    if let Some(v) = crate::textinput::input_box(t("Atajo de teclado", "Keyboard shortcut"), prompt, &cur) {
        let v = v.trim().to_string();
        if !v.is_empty() && v != cur {
            if which == 0 { cfg().hk_search = v } else { cfg().hk_apps = v }
            config::save();
            if let Some(s) = st() {
                s.needs_restart = true;
                s.s.invalidate();
            }
        }
    }
}

impl View for Settings {
    fn surf(&mut self) -> &mut Surface {
        &mut self.s
    }
    fn paint(&mut self, rt: &Rt) {
        self.btns.clear();
        self.sliders.clear();
        let t_ = th();
        let (wd, hd) = (self.s.wd(), self.s.hd());
        draw_glass(rt, rect(0.0, 0.0, wd, hd), self.s.radius, 0.3);

        // cabecera
        draw_logo(rt, rect(24.0, 20.0, 60.0, 56.0), t_.accent);
        let title = if self.welcome { t("Bienvenido a GlassShell", "Welcome to GlassShell") } else { t("Ajustes de GlassShell", "GlassShell settings") };
        draw_text(rt, title, &font(19.0, W_SEMI), rect(74.0, 16.0, wd - 200.0, 42.0), t_.text, Align::Left);
        let sub = if self.welcome {
            t(
                "Alt+Espacio busca · Alt+F1 abre las apps · clic en la isla abre el panel",
                "Alt+Space searches · Alt+F1 opens apps · click the island to open the panel",
            )
            .to_string()
        } else {
            format!("{} {}", t("Versión", "Version"), updater::VERSION)
        };
        draw_text(rt, &sub, &font(12.5, W_NORMAL), rect(74.0, 42.0, wd - 200.0, 62.0), t_.text_dim, Align::Left);
        self.button(rt, rect(wd - 184.0, 24.0, wd - 24.0, 54.0), t("Buscar actualizaciones", "Check for updates"), false, || updater::check(true));
        fill_rect(rt, rect(24.0, 78.0, wd - 24.0, 78.7), t_.sep);

        // interruptores en dos columnas
        let tg = toggles();
        let (col_w, row_h, top) = ((wd - 48.0 - 24.0) / 2.0, 34.0, 92.0);
        let ft = font(12.5, W_NORMAL);
        let rows = tg.len().div_ceil(2);
        for (i, tog) in tg.into_iter().enumerate() {
            let (col, row) = (i / rows, i % rows);
            let x = 24.0 + col as f32 * (col_w + 24.0);
            let y = top + row as f32 * row_h;
            let r = rect(x, y, x + col_w, y + row_h);
            if self.hot == self.btns.len() as i32 {
                fill_round(rt, rect(r.left - 8.0, r.top + 2.0, r.right + 8.0, r.bottom - 2.0), 8.0, with_a(t_.text, 0.06));
            }
            draw_text(rt, tog.label, &ft, rect(x, y, x + col_w - 48.0, y + row_h), t_.text, Align::Left);
            self.switch(rt, x + col_w - 38.0, y + row_h / 2.0, tog.on);
            let (flip, restart) = (tog.flip, tog.restart);
            self.btns.push(Btn {
                r,
                f: Rc::new(move || {
                    flip();
                    config::save();
                    gfx::load_theme();
                    shell::invalidate_all();
                    if let Some(s) = st() {
                        s.needs_restart |= restart;
                        s.s.invalidate();
                    }
                }),
            });
        }
        let mut y = top + rows as f32 * row_h + 34.0;

        // deslizadores
        let half = (wd - 48.0 - 40.0) / 2.0;
        let op = cfg().glass_opacity as f32;
        self.slider(rt, rect(24.0, y, 24.0 + half, y + 16.0), op, 0.0, 100.0, &format!("{} · {}%", t("Opacidad del vidrio", "Glass opacity"), op as i32), |v| {
            cfg().glass_opacity = v.round() as i32;
            config::save();
            gfx::load_theme();
            shell::invalidate_all();
        });
        let ds = cfg().dock_icon as f32;
        let x2 = 24.0 + half + 40.0;
        self.slider(rt, rect(x2, y, x2 + half, y + 16.0), ds, 32.0, 80.0, &format!("{} · {} px", t("Tamaño de los iconos del dock", "Dock icon size"), ds as i32), |v| {
            cfg().dock_icon = v.round() as i32;
            config::save();
            if let Some(s) = st() {
                s.needs_restart = true;
            }
        });
        y += 40.0;
        fill_rect(rt, rect(24.0, y, wd - 24.0, y + 0.7), t_.sep);
        y += 14.0;

        // clima y atajos
        let city = if cfg().weather_city.is_empty() { t("Sin elegir", "Not set").to_string() } else { cfg().weather_city.clone() };
        draw_text(rt, &format!("{}: {city}", t("Ciudad del clima", "Weather city")), &ft, rect(24.0, y, wd - 180.0, y + 30.0), t_.text, Align::Left);
        self.button(rt, rect(wd - 164.0, y, wd - 24.0, y + 30.0), t("Cambiar…", "Change…"), false, || {
            weather::ask_city();
            if let Some(s) = st() {
                s.s.invalidate();
            }
        });
        y += 40.0;
        draw_text(rt, &format!("{}: {}", t("Atajo de Buscar", "Search shortcut"), cfg().hk_search), &ft, rect(24.0, y, 24.0 + half - 90.0, y + 30.0), t_.text, Align::Left);
        self.button(rt, rect(24.0 + half - 80.0, y, 24.0 + half, y + 30.0), t("Cambiar", "Change"), false, || edit_hotkey(0));
        draw_text(rt, &format!("{}: {}", t("Atajo de Apps", "Apps shortcut"), cfg().hk_apps), &ft, rect(x2, y, x2 + half - 90.0, y + 30.0), t_.text, Align::Left);
        self.button(rt, rect(x2 + half - 80.0, y, x2 + half, y + 30.0), t("Cambiar", "Change"), false, || edit_hotkey(1));
        draw_text(
            rt,
            t("Datos del clima: Open-Meteo.com (CC BY 4.0) · Ctrl+Alt+Shift+Q cierra GlassShell", "Weather data: Open-Meteo.com (CC BY 4.0) · Ctrl+Alt+Shift+Q quits GlassShell"),
            &font(11.0, W_NORMAL),
            rect(24.0, hd - 86.0, wd - 24.0, hd - 66.0),
            t_.text_dim,
            Align::Left,
        );

        // pie
        let by = hd - 54.0;
        self.button(rt, rect(24.0, by, 214.0, by + 34.0), t("Abrir archivo de configuración", "Open config file"), false, || run_shell("notepad.exe", &format!("\"{}\"", config::ini_path())));
        if self.needs_restart {
            self.button(rt, rect(wd - 334.0, by, wd - 134.0, by + 34.0), t("Reiniciar para aplicar", "Restart to apply"), true, || {
                if let Some(s) = st() {
                    s.close();
                }
                shell::restart();
            });
        }
        let done = if self.welcome { t("Empezar", "Get started") } else { t("Cerrar", "Close") };
        self.button(rt, rect(wd - 124.0, by, wd - 24.0, by + 34.0), done, !self.needs_restart, || {
            if let Some(s) = st() {
                s.close();
            }
        });
    }

    fn handle(&mut self, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let (mx, my) = (dip(x_lparam(lp)), dip(y_lparam(lp)));
        match m {
            WM_MOUSEMOVE => {
                if self.drag >= 0 {
                    self.set_slider(self.drag as usize, mx);
                    return Some(LRESULT(0));
                }
                let h = self.btns.iter().position(|b| inside(&b.r, mx, my)).map(|i| i as i32).unwrap_or(-1);
                if h != self.hot {
                    self.hot = h;
                    self.s.invalidate();
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                if let Some(i) = self.sliders.iter().position(|s| inside(&s.r, mx, my)) {
                    self.drag = i as i32;
                    unsafe {
                        SetCapture(self.s.hwnd);
                    }
                    self.set_slider(i, mx);
                } else if my < 76.0 && !self.btns.iter().any(|b| inside(&b.r, mx, my)) {
                    // arrastrar la ventana desde la cabecera
                    unsafe {
                        let _ = ReleaseCapture();
                        SendMessageW(self.s.hwnd, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(LPARAM(0)));
                    }
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                if self.drag >= 0 {
                    self.drag = -1;
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    return Some(LRESULT(0));
                }
                if let Some(b) = self.btns.iter().find(|b| inside(&b.r, mx, my)) {
                    let f = b.f.clone();
                    f();
                }
                Some(LRESULT(0))
            }
            WM_KEYDOWN if wp.0 as u16 == VK_ESCAPE.0 => {
                self.close();
                Some(LRESULT(0))
            }
            WM_WINDOWPOSCHANGED => {
                let mut r = RECT::default();
                unsafe {
                    let _ = GetWindowRect(self.s.hwnd, &mut r);
                }
                self.s.x = r.left;
                self.s.y = r.top;
                None
            }
            _ => None,
        }
    }
}

use crate::gfx;

fn show_window(welcome: bool) {
    if st().is_none() {
        let s: &'static mut Settings = Box::leak(Box::new(Settings { hot: -1, drag: -1, ..Default::default() }));
        s.s.radius = 8.0;
        s.s.dwm_round = true;
        let p = s as *mut Settings;
        surface::create(unsafe { &mut *p }, WS_EX_TOPMOST, false, true);
        *SET.get() = Some(s);
    }
    let s = st().unwrap();
    s.welcome = welcome;
    let m = monitor_rect();
    let (ww, hh) = (px(WW), px(WH));
    surface::set_bounds(s, (m.left + m.right - ww) / 2, (m.top + m.bottom - hh) / 2, ww, hh, Some(HWND_TOPMOST));
    surface::show(s, true, true);
}

pub fn open() {
    show_window(false);
}

pub fn open_welcome() {
    show_window(true);
}
