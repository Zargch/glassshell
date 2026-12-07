// Barra superior en dos tramos simetricos a cada lado de la isla: izquierda (logo, app activa y
// menus que envian atajos reales a la app activa), derecha (estado del sistema y hora).
use crate::config::cfg;
use crate::gfx::*;
use crate::i18n::t;
use crate::menu::{self, MenuItem as M};
use crate::surface::{self, Surface, View};
use crate::util::*;
use std::rc::Rc;
use windows::Win32::Foundation::*;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::AF_UNSPEC;
use windows::Win32::System::Power::*;
use windows::Win32::System::Shutdown::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;

const BAR_H: f32 = 26.0;
const EDGE: f32 = 8.0; // cada tramo sobresale por arriba: solo se redondean las esquinas inferiores
const GAP: f32 = 760.0; // hueco central: cabe la isla expandida (720) sin tocar los tramos

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Menu,
    Logo,
    Icon,
    Clock,
}
struct BarItem {
    text: String,
    bold: bool,
    kind: Kind,
    x0: f32,
    x1: f32,
    menu: Option<Rc<dyn Fn() -> Vec<M>>>,
    click: Option<Rc<dyn Fn(i32)>>,
}
impl BarItem {
    fn new(kind: Kind, text: &str) -> Self {
        BarItem { text: text.into(), bold: false, kind, x0: 0.0, x1: 0.0, menu: None, click: None }
    }
}

fn net_state() -> i32 {
    // 0 sin red, 1 ethernet, 2 wifi
    unsafe {
        let mut sz: u32 = 16 * 1024;
        let mut buf = vec![0u8; sz as usize];
        let fl = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
        let mut r = GetAdaptersAddresses(AF_UNSPEC.0 as u32, fl, None, Some(buf.as_mut_ptr() as _), &mut sz);
        if r == ERROR_BUFFER_OVERFLOW.0 {
            buf.resize(sz as usize, 0);
            r = GetAdaptersAddresses(AF_UNSPEC.0 as u32, fl, None, Some(buf.as_mut_ptr() as _), &mut sz);
        }
        if r != 0 {
            return 0;
        }
        let mut st = 0;
        let mut a = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !a.is_null() {
            let x = &*a;
            if x.OperStatus == IfOperStatusUp && !x.FirstGatewayAddress.is_null() {
                if x.IfType == 71 {
                    return 2; // IF_TYPE_IEEE80211
                }
                st = 1;
            }
            a = x.Next;
        }
        st
    }
}

fn battery() -> Option<SYSTEM_POWER_STATUS> {
    let mut ps = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut ps).ok()? };
    (ps.BatteryFlag != 128 && ps.BatteryFlag != 255).then_some(ps)
}

#[derive(Default)]
struct Bar {
    s: Surface,
    items: Vec<BarItem>,
    hot: i32,
    open: i32,
    net: i32,
    side: i32, // 0 izquierda, 1 derecha
    slide: f32,
    slide_from: f32,
    hiding: bool,
    slide_start: u32,
    base_y: i32,
    app_name: String,
}

fn clock_text() -> String {
    let st = local_time();
    let d: String = format_date("ddd d MMM", &st).replace('.', "");
    format!("{d}  {}", format_time(&st))
}

fn logo_menu() -> Vec<M> {
    let user = std::env::var("USERNAME").unwrap_or_default();
    vec![
        M::act(t("Acerca de este equipo", "About this PC"), || run_shell("ms-settings:about", "")),
        M::sep(),
        M::act(t("Configuración de Windows…", "Windows Settings…"), || run_shell("ms-settings:", "")),
        M::act(t("Ajustes de GlassShell…", "GlassShell settings…"), crate::settings::open),
        M::act("Microsoft Store…", || run_shell("ms-windows-store:", "")),
        M::sep(),
        M::act(t("Forzar salida…", "Force quit…"), || run_shell("taskmgr.exe", "")).sc("Ctrl+Shift+Esc"),
        M::sep(),
        M::act(t("Suspender", "Sleep"), || unsafe {
            let _ = SetSuspendState(0, 0, 0);
        }),
        M::act(t("Reiniciar…", "Restart…"), || {
            if confirm(t("¿Seguro que quieres reiniciar ahora?", "Restart the PC now?")) {
                run_shell("shutdown.exe", "/r /t 0");
            }
        }),
        M::act(t("Apagar…", "Shut down…"), || {
            if confirm(t("¿Seguro que quieres apagar el equipo ahora?", "Shut down the PC now?")) {
                run_shell("shutdown.exe", "/s /t 0");
            }
        }),
        M::sep(),
        M::act(t("Bloquear pantalla", "Lock screen"), || unsafe {
            let _ = LockWorkStation();
        })
        .sc("Win+L"),
        M::act(crate::i18n::tf(format!("Cerrar sesión de {user}…"), format!("Log out {user}…")), || unsafe {
            if confirm(t("¿Cerrar la sesión? Se cerrarán todas las apps.", "Log out? All apps will be closed.")) {
                let _ = ExitWindowsEx(EWX_LOGOFF, SHUTDOWN_REASON(0));
            }
        }),
    ]
}

impl Bar {
    fn bar_h(&self) -> f32 {
        self.s.hd() - EDGE
    }

    fn slide_to(&mut self, hide: bool) {
        if hide == self.hiding {
            return;
        }
        self.hiding = hide;
        self.slide_from = self.slide;
        self.slide_start = tick();
        unsafe {
            if !hide && !self.s.visible() {
                let _ = SetWindowPos(self.s.hwnd, Some(HWND_TOPMOST), self.s.x, self.base_y - self.s.h, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
                let _ = ShowWindow(self.s.hwnd, SW_SHOWNOACTIVATE);
            }
            SetTimer(Some(self.s.hwnd), 2, 15, None);
        }
    }
    fn slide_step(&mut self) {
        let t_ = clamp(tick().wrapping_sub(self.slide_start) as f32 / if self.hiding { 180.0 } else { 240.0 }, 0.0, 1.0);
        let e = if self.hiding { t_ * t_ * t_ } else { 1.0 - (1.0 - t_).powi(3) };
        self.slide = lerp(self.slide_from, if self.hiding { 1.0 } else { 0.0 }, e);
        self.s.y = self.base_y - (self.slide * self.s.h as f32).round() as i32;
        unsafe {
            let _ = SetWindowPos(self.s.hwnd, Some(HWND_TOPMOST), self.s.x, self.s.y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
            if t_ >= 1.0 {
                let _ = KillTimer(Some(self.s.hwnd), 2);
                if self.hiding {
                    menu::close();
                    let _ = ShowWindow(self.s.hwnd, SW_HIDE);
                }
            }
        }
    }

    fn build(&mut self) {
        self.items.clear();
        if self.side == 0 {
            let mut logo = BarItem::new(Kind::Logo, "");
            logo.menu = Some(Rc::new(logo_menu));
            self.items.push(logo);

            let name = if self.app_name.is_empty() { t("Escritorio", "Desktop").to_string() } else { self.app_name.clone() };
            let mut app = BarItem::new(Kind::Menu, &name);
            app.bold = true;
            let n = name.clone();
            app.menu = Some(Rc::new(move || {
                let fg = crate::shell::fg();
                let n2 = n.clone();
                vec![
                    M::act(crate::i18n::tf(format!("Mostrar {n} en el Explorador"), format!("Show {n} in File Explorer")), move || {
                        let exe = crate::apps::exe_of_window(fg);
                        if !exe.is_empty() {
                            run_shell("explorer.exe", &format!("/select,\"{exe}\""));
                        }
                    }),
                    M::sep(),
                    M::act(crate::i18n::tf(format!("Ocultar {n}"), format!("Hide {n}")), move || unsafe {
                        if IsWindow(Some(fg)).as_bool() {
                            let _ = ShowWindow(fg, SW_MINIMIZE);
                        }
                    }),
                    M::key(t("Ocultar otras", "Hide others"), "Win+Home", &[VK_LWIN, VK_HOME]),
                    M::sep(),
                    M::act(crate::i18n::tf(format!("Salir de {n2}"), format!("Quit {n2}")), move || unsafe {
                        if IsWindow(Some(fg)).as_bool() {
                            let _ = PostMessageW(Some(fg), WM_CLOSE, WPARAM(0), LPARAM(0));
                        }
                    })
                    .sc("Alt+F4"),
                ]
            }));
            self.items.push(app);

            let mut add = |text: &str, f: fn() -> Vec<M>| {
                let mut b = BarItem::new(Kind::Menu, text);
                b.menu = Some(Rc::new(f));
                self.items.push(b);
            };
            add(t("Archivo", "File"), || {
                vec![
                    M::key(t("Nueva ventana", "New window"), "Ctrl+N", &[VK_CONTROL, VK_N]),
                    M::key(t("Nueva pestaña", "New tab"), "Ctrl+T", &[VK_CONTROL, VK_T]),
                    M::key(t("Abrir…", "Open…"), "Ctrl+O", &[VK_CONTROL, VK_O]),
                    M::sep(),
                    M::key(t("Cerrar pestaña", "Close tab"), "Ctrl+W", &[VK_CONTROL, VK_W]),
                    M::key(t("Guardar", "Save"), "Ctrl+S", &[VK_CONTROL, VK_S]),
                    M::key(t("Guardar como…", "Save as…"), "Ctrl+Shift+S", &[VK_CONTROL, VK_SHIFT, VK_S]),
                    M::sep(),
                    M::key(t("Imprimir…", "Print…"), "Ctrl+P", &[VK_CONTROL, VK_P]),
                ]
            });
            add(t("Edición", "Edit"), || {
                vec![
                    M::key(t("Deshacer", "Undo"), "Ctrl+Z", &[VK_CONTROL, VK_Z]),
                    M::key(t("Rehacer", "Redo"), "Ctrl+Y", &[VK_CONTROL, VK_Y]),
                    M::sep(),
                    M::key(t("Cortar", "Cut"), "Ctrl+X", &[VK_CONTROL, VK_X]),
                    M::key(t("Copiar", "Copy"), "Ctrl+C", &[VK_CONTROL, VK_C]),
                    M::key(t("Pegar", "Paste"), "Ctrl+V", &[VK_CONTROL, VK_V]),
                    M::key(t("Seleccionar todo", "Select all"), "Ctrl+A", &[VK_CONTROL, VK_A]),
                    M::sep(),
                    M::key(t("Buscar…", "Find…"), "Ctrl+F", &[VK_CONTROL, VK_F]),
                    M::sep(),
                    M::key(t("Historial del portapapeles", "Clipboard history"), "Win+V", &[VK_LWIN, VK_V]),
                    M::key(t("Emoji y símbolos", "Emoji & symbols"), "Win+.", &[VK_LWIN, VK_OEM_PERIOD]),
                ]
            });
            add(t("Ver", "View"), || {
                vec![
                    M::key(t("Pantalla completa", "Full screen"), "F11", &[VK_F11]),
                    M::sep(),
                    M::key(t("Acercar", "Zoom in"), "Ctrl+", &[VK_CONTROL, VK_OEM_PLUS]),
                    M::key(t("Alejar", "Zoom out"), "Ctrl-", &[VK_CONTROL, VK_OEM_MINUS]),
                    M::key(t("Tamaño real", "Actual size"), "Ctrl+0", &[VK_CONTROL, VK_0]),
                    M::sep(),
                    M::key(t("Actualizar", "Refresh"), "F5", &[VK_F5]),
                ]
            });
            add(t("Ventana", "Window"), || {
                let fg = crate::shell::fg();
                let mut v = vec![
                    M::act(t("Minimizar", "Minimize"), move || unsafe {
                        if IsWindow(Some(fg)).as_bool() {
                            let _ = ShowWindow(fg, SW_MINIMIZE);
                        }
                    }),
                    M::act(t("Maximizar / restaurar", "Maximize / restore"), move || unsafe {
                        if IsWindow(Some(fg)).as_bool() {
                            let _ = ShowWindow(fg, if IsZoomed(fg).as_bool() { SW_RESTORE } else { SW_MAXIMIZE });
                        }
                    }),
                    M::sep(),
                    M::key(t("Mover a la izquierda", "Move to the left"), "Win+←", &[VK_LWIN, VK_LEFT]),
                    M::key(t("Mover a la derecha", "Move to the right"), "Win+→", &[VK_LWIN, VK_RIGHT]),
                    M::key(t("Diseños de ajuste", "Snap layouts"), "Win+Z", &[VK_LWIN, VK_Z]),
                    M::sep(),
                    M::key(t("Vista de tareas", "Task view"), "Win+Tab", &[VK_LWIN, VK_TAB]),
                ];
                // ventanas de la misma app
                let exe = if unsafe { IsWindow(Some(fg)).as_bool() } { crate::apps::exe_of_window(fg) } else { String::new() };
                let wins: Vec<M> = crate::apps::enum_running()
                    .into_iter()
                    .filter(|r| !exe.is_empty() && r.exe == exe)
                    .map(|r| {
                        let h = r.hwnd;
                        M::act(r.title.chars().take(60).collect::<String>(), move || activate_window(h)).check(h == fg)
                    })
                    .collect();
                if !wins.is_empty() {
                    v.push(M::sep());
                    v.extend(wins);
                }
                v
            });
            add(t("Ayuda", "Help"), || {
                vec![
                    M::key(t("Ayuda de la app", "App help"), "F1", &[VK_F1]),
                    M::act(t("Atajos de GlassShell", "GlassShell shortcuts"), || run_shell("https://github.com/Zargch/glassshell#shortcuts", "")),
                ]
            });
        } else {
            // derecha (de derecha a izquierda)
            let mut clock = BarItem::new(Kind::Clock, "");
            clock.click = Some(Rc::new(|_| send_keys(&[VK_LWIN, VK_N])));
            self.items.push(clock);
            let mut cc = BarItem::new(Kind::Icon, "cc");
            cc.click = Some(Rc::new(crate::controlcenter::toggle));
            self.items.push(cc);
            let mut sp = BarItem::new(Kind::Icon, "\u{E721}");
            sp.click = Some(Rc::new(|_| crate::search::toggle()));
            self.items.push(sp);
            // apps en segundo plano (lo que antes se veia en la bandeja de la barra de tareas)
            let mut bg = BarItem::new(Kind::Icon, "bg");
            bg.menu = Some(Rc::new(crate::tray::background_apps_menu));
            self.items.push(bg);
            if battery().is_some() {
                let mut bat = BarItem::new(Kind::Icon, "bat");
                bat.click = Some(Rc::new(|_| run_shell("ms-settings:batterysaver", "")));
                self.items.push(bat);
            }
            let mut nw = BarItem::new(Kind::Icon, "net");
            nw.click = Some(Rc::new(|_| run_shell("ms-settings:network", "")));
            self.items.push(nw);
        }
        self.layout();
    }

    /// Ancho que necesita el contenido de este tramo (DIPs).
    fn needed(&self) -> f32 {
        let f = font(13.5, W_NORMAL);
        let fb = font(13.5, W_BOLD);
        let mut w = 24.0;
        for it in &self.items {
            w += match it.kind {
                Kind::Logo => 34.0,
                Kind::Menu => text_width(&it.text, if it.bold { &fb } else { &f }) + 20.0,
                Kind::Clock => text_width(&clock_text(), &f) + 20.0,
                Kind::Icon => {
                    if it.text == "bat" { 44.0 } else { 32.0 }
                }
            };
        }
        w
    }

    fn layout(&mut self) {
        let f = font(13.5, W_NORMAL);
        let fb = font(13.5, W_BOLD);
        let mut x = 12.0;
        let mut right = self.s.wd() - 12.0;
        for it in &mut self.items {
            match it.kind {
                Kind::Logo => {
                    it.x0 = x;
                    it.x1 = x + 34.0;
                    x = it.x1;
                }
                Kind::Menu => {
                    it.x0 = x;
                    it.x1 = x + text_width(&it.text, if it.bold { &fb } else { &f }) + 20.0;
                    x = it.x1;
                }
                Kind::Clock => {
                    let tw = text_width(&clock_text(), &f) + 20.0;
                    it.x1 = right;
                    it.x0 = right - tw;
                    right = it.x0;
                }
                Kind::Icon => {
                    it.x1 = right;
                    it.x0 = right - if it.text == "bat" { 44.0 } else { 32.0 };
                    right = it.x0;
                }
            }
        }
    }

    fn hit(&self, mx: f32) -> i32 {
        self.items.iter().position(|i| mx >= i.x0 && mx < i.x1).map(|i| i as i32).unwrap_or(-1)
    }

    fn open_item(&mut self, i: i32) {
        let Some(f) = self.items.get(i as usize).and_then(|it| it.menu.clone()) else { return };
        self.open = i;
        self.s.invalidate();
        let me = self as *mut Bar;
        let x = self.s.x + px(self.items[i as usize].x0);
        let y = self.s.y + self.s.h + px(2.0);
        menu::show(
            f(),
            x,
            y,
            false,
            Some(Box::new(move || {
                let b = unsafe { &mut *me };
                if b.open == i {
                    b.open = -1;
                    b.s.invalidate();
                }
            })),
        );
    }
}

fn draw_cc(rt: &Rt, cx: f32, cy: f32, c: Color) {
    // Centro de control: dos interruptores
    stroke_round(rt, rect(cx - 8.0, cy - 6.5, cx + 8.0, cy - 1.5), 2.5, c, 1.3);
    fill_ellipse(rt, cx - 5.5, cy - 4.0, 2.5, 2.5, c);
    stroke_round(rt, rect(cx - 8.0, cy + 1.5, cx + 8.0, cy + 6.5), 2.5, c, 1.3);
    fill_ellipse(rt, cx + 5.5, cy + 4.0, 2.5, 2.5, c);
}

impl View for Bar {
    fn surf(&mut self) -> &mut Surface {
        &mut self.s
    }
    fn paint(&mut self, rt: &Rt) {
        let t_ = th();
        fill_round(rt, rect(0.0, 0.0, self.s.wd(), self.s.hd()), 0.0, t_.tint);
        let h = self.bar_h();
        let f = font(13.5, W_NORMAL);
        let fb = font(13.5, W_BOLD);
        with_transform(rt, windows_numerics::Matrix3x2::translation(0.0, EDGE), || {
            for (i, it) in self.items.iter().enumerate() {
                let r = rect(it.x0, 3.0, it.x1, h - 3.0);
                if i as i32 == self.open || (i as i32 == self.hot && matches!(it.kind, Kind::Icon | Kind::Clock)) {
                    fill_round(rt, r, 6.0, if t_.dark { rgba(255, 255, 255, 0.16) } else { rgba(0, 0, 0, 0.1) });
                }
                let (cx, cy) = ((it.x0 + it.x1) / 2.0, h / 2.0);
                match it.kind {
                    Kind::Logo => draw_logo(rt, rect(cx - 8.0, cy - 8.0, cx + 8.0, cy + 8.0), t_.text),
                    Kind::Menu => draw_text(rt, &it.text, if it.bold { &fb } else { &f }, rect(it.x0, 0.0, it.x1, h), t_.text, Align::Center),
                    Kind::Clock => draw_text(rt, &clock_text(), &f, rect(it.x0, 0.0, it.x1, h), t_.text, Align::Center),
                    Kind::Icon => match it.text.as_str() {
                        "cc" => draw_cc(rt, cx, cy, t_.text),
                        "bg" => draw_symbol(rt, "\u{E70E}", r, 12.0, t_.text), // chevron (bandeja)
                        "net" => draw_symbol(rt, if self.net == 2 { "\u{E701}" } else if self.net == 1 { "\u{E839}" } else { "\u{EB55}" }, r, 15.0, t_.text),
                        "bat" => {
                            let ps = battery().unwrap_or_default();
                            let pct = ps.BatteryLifePercent.min(100) as f32;
                            stroke_round(rt, rect(cx - 13.0, cy - 5.5, cx + 9.0, cy + 5.5), 3.0, with_a(t_.text, 0.5), 1.0);
                            fill_rect(rt, rect(cx + 10.0, cy - 2.0, cx + 11.5, cy + 2.0), with_a(t_.text, 0.5));
                            fill_round(rt, rect(cx - 11.5, cy - 4.0, cx - 11.5 + 19.0 * pct / 100.0, cy + 4.0), 1.5, if pct <= 20.0 { rgba(255, 69, 58, 1.0) } else { t_.text });
                            if ps.ACLineStatus == 1 {
                                draw_symbol(rt, "\u{E945}", rect(cx - 13.0, cy - 8.0, cx + 9.0, cy + 8.0), 9.0, if t_.dark { rgba(0, 0, 0, 1.0) } else { rgba(255, 255, 255, 1.0) });
                            }
                        }
                        g => draw_symbol(rt, g, r, 14.0, t_.text),
                    },
                }
            }
        });
    }
    fn handle(&mut self, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match m {
            WM_MOUSEMOVE => {
                let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.s.hwnd, dwHoverTime: 0 };
                unsafe {
                    let _ = TrackMouseEvent(&mut tme);
                }
                let i = self.hit(dip(x_lparam(lp)));
                if i != self.hot {
                    self.hot = i;
                    self.s.invalidate();
                }
                // con un menu abierto, pasar el raton por otro titulo lo abre
                if self.open >= 0 && i >= 0 && i != self.open && self.items[i as usize].menu.is_some() {
                    self.open_item(i);
                }
                Some(LRESULT(0))
            }
            WM_MOUSELEAVE => {
                self.hot = -1;
                self.s.invalidate();
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                let i = self.hit(dip(x_lparam(lp)));
                if i < 0 {
                    menu::close();
                    return Some(LRESULT(0));
                }
                let it = &self.items[i as usize];
                if it.menu.is_some() {
                    if self.open == i { menu::close() } else { self.open_item(i) }
                } else {
                    menu::close();
                    if let Some(c) = it.click.clone() {
                        c(self.s.x + px((it.x0 + it.x1) / 2.0));
                    }
                }
                Some(LRESULT(0))
            }
            WM_MOUSEACTIVATE => Some(LRESULT(MA_NOACTIVATE as isize)),
            WM_TIMER => {
                if wp.0 == 2 {
                    self.slide_step();
                    return Some(LRESULT(0));
                }
                self.net = net_state();
                arrange(); // el ancho de la hora cambia (9:59 -> 10:00)
                let st = local_time();
                unsafe {
                    SetTimer(Some(self.s.hwnd), 1, (60 - st.wSecond as u32) * 1000 - st.wMilliseconds as u32 + 50, None);
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

static BARS: Ui<Vec<&'static mut Bar>> = Ui::new(Vec::new());
static APPBAR: Ui<bool> = Ui::new(false);

pub fn height() -> i32 {
    match BARS.get().first() {
        Some(b) if b.s.visible() => px(BAR_H),
        _ => 0,
    }
}

fn register_appbar(on: bool) {
    let Some(b) = BARS.get().first() else { return };
    let mut ab = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: b.s.hwnd, ..Default::default() };
    unsafe {
        if on && !*APPBAR.get() {
            ab.uCallbackMessage = WM_APP + 50;
            SHAppBarMessage(ABM_NEW, &mut ab);
            let mon = monitor_rect();
            ab.uEdge = ABE_TOP;
            ab.rc = RECT { left: mon.left, top: mon.top, right: mon.right, bottom: mon.top + px(BAR_H) };
            SHAppBarMessage(ABM_QUERYPOS, &mut ab);
            ab.rc.bottom = ab.rc.top + px(BAR_H);
            SHAppBarMessage(ABM_SETPOS, &mut ab);
            *APPBAR.get() = true;
        } else if !on && *APPBAR.get() {
            SHAppBarMessage(ABM_REMOVE, &mut ab);
            *APPBAR.get() = false;
        }
    }
}

pub fn create() {
    if !cfg().menubar {
        return;
    }
    let mon = monitor_rect();
    for side in 0..2 {
        let b: &'static mut Bar = Box::leak(Box::new(Bar { hot: -1, open: -1, side, ..Default::default() }));
        b.s.dwm_round = true;
        let p = b as *mut Bar;
        surface::create(unsafe { &mut *p }, WS_EX_TOPMOST | WS_EX_NOACTIVATE, false, true);
        b.base_y = mon.top - px(EDGE);
        b.s.x = mon.left;
        b.s.y = b.base_y;
        b.s.w = px(400.0);
        b.s.h = px(BAR_H + EDGE);
        b.net = net_state();
        b.build();
        BARS.get().push(b);
    }
    arrange();
    for b in BARS.get().iter_mut() {
        surface::show(*b, true, false);
    }
    register_appbar(!cfg().menubar_autohide); // si se oculta sola, las apps usan toda la altura
    unsafe {
        SetTimer(Some(BARS.get()[1].s.hwnd), 1, 1000, None); // el reloj vive en el tramo derecho
    }
}

pub fn update() {
    let bars = BARS.get();
    if bars.is_empty() {
        return;
    }
    let fg = crate::shell::fg();
    let mut n = if !fg.is_invalid() && unsafe { IsWindow(Some(fg)).as_bool() && !IsIconic(fg).as_bool() } { crate::apps::app_name_for_window(fg) } else { String::new() };
    if n.is_empty() {
        n = t("Escritorio", "Desktop").into();
    }
    if n != bars[0].app_name {
        bars[0].app_name = n;
        bars[0].build();
        arrange();
    }
    for b in bars.iter_mut() {
        b.s.invalidate();
    }
}

/// Los dos tramos tienen el mismo ancho (el del contenido mas largo) y quedan pegados al hueco de
/// la isla, simetricos respecto del centro de la pantalla.
fn arrange() {
    let bars = BARS.get();
    if bars.len() < 2 {
        return;
    }
    let mon = monitor_rect();
    let max_w = dip((mon.right - mon.left) / 2) - GAP / 2.0 - 8.0;
    let w = max_w.min(bars[0].needed().max(bars[1].needed()));
    let cx = (mon.left + mon.right) / 2;
    let (gap, ww, hh) = (px(GAP), px(w), px(BAR_H + EDGE));
    for b in bars.iter_mut() {
        let x0 = if b.side == 0 { cx - gap / 2 - ww } else { cx + gap / 2 };
        let y = b.s.y;
        surface::set_bounds(*b, x0, y, ww, hh, None);
        b.layout();
        b.s.invalidate();
    }
}

pub fn show(on: bool) {
    for b in BARS.get().iter_mut() {
        b.slide_to(!on);
    }
}

pub fn destroy() {
    register_appbar(false);
}
