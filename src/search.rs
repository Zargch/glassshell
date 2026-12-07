// Buscar: ventana de busqueda flotante (apps, calculadora, comandos del sistema, archivos y web).
use crate::apps;
use crate::gfx::*;
use crate::i18n::t;
use crate::icons;
use crate::menu;
use crate::surface::{self, Surface, View};
use crate::textinput::{TextInput, copy_text};
use crate::util::*;
use std::rc::Rc;
use windows::Win32::Foundation::*;
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

// ---------------------------------------------------------------- calculadora (descenso recursivo)
struct Calc<'a> {
    s: &'a [char],
    i: usize,
    ok: bool,
    ops: i32,
}
impl Calc<'_> {
    fn peek(&self) -> char {
        self.s.get(self.i).copied().unwrap_or('\0')
    }
    fn ws(&mut self) {
        while self.peek() == ' ' {
            self.i += 1;
        }
    }
    fn num(&mut self) -> f64 {
        self.ws();
        match self.peek() {
            '(' => {
                self.i += 1;
                let v = self.expr();
                self.ws();
                if self.peek() == ')' { self.i += 1 } else { self.ok = false }
                return v;
            }
            '-' => {
                self.i += 1;
                self.ops += 1;
                return -self.pow();
            }
            '+' => {
                self.i += 1;
                return self.pow();
            }
            _ => {}
        }
        let mut s = String::new();
        while self.peek().is_ascii_digit() || self.peek() == '.' || self.peek() == ',' {
            s.push(if self.peek() == ',' { '.' } else { self.peek() });
            self.i += 1;
        }
        let Ok(mut v) = s.parse::<f64>() else {
            self.ok = false;
            return 0.0;
        };
        self.ws();
        if self.peek() == '%' {
            self.i += 1;
            v /= 100.0;
            self.ops += 1;
        }
        v
    }
    fn pow(&mut self) -> f64 {
        let b = self.num();
        self.ws();
        if self.peek() == '^' {
            self.i += 1;
            self.ops += 1;
            return b.powf(self.pow());
        }
        b
    }
    fn term(&mut self) -> f64 {
        let mut v = self.pow();
        loop {
            self.ws();
            match self.peek() {
                '*' | 'x' | '×' => {
                    self.i += 1;
                    self.ops += 1;
                    v *= self.pow();
                }
                '/' | '÷' => {
                    self.i += 1;
                    self.ops += 1;
                    let d = self.pow();
                    if d == 0.0 { self.ok = false } else { v /= d }
                }
                _ => return v,
            }
        }
    }
    fn expr(&mut self) -> f64 {
        let mut v = self.term();
        loop {
            self.ws();
            match self.peek() {
                '+' => {
                    self.i += 1;
                    self.ops += 1;
                    v += self.term();
                }
                '-' => {
                    self.i += 1;
                    self.ops += 1;
                    v -= self.term();
                }
                _ => return v,
            }
        }
    }
}
fn calc(s: &str) -> Option<f64> {
    let chars: Vec<char> = s.chars().collect();
    let mut c = Calc { s: &chars, i: 0, ok: true, ops: 0 };
    let v = c.expr();
    c.ws();
    (c.ok && c.i == chars.len() && c.ops > 0 && v.is_finite()).then_some(v)
}
fn format_num(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 && v.abs() < 1e15 {
        format!("{}", v.round() as i64)
    } else {
        let s = format!("{:.10}", v);
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

// ---------------------------------------------------------------- ventana
struct Res {
    title: String,
    sub: String,
    glyph: &'static str,
    icon: String,
    run: Rc<dyn Fn()>,
}

const W: f32 = 680.0;
const BAR_H: f32 = 56.0;
const ROW_H: f32 = 46.0;
const PAD: f32 = 8.0;

#[derive(Default)]
struct Search {
    s: Surface,
    input: TextInput,
    res: Vec<Res>,
    sel: usize,
}
static SP: Ui<Option<&'static mut Search>> = Ui::new(None);
fn sp() -> Option<&'static mut Search> {
    SP.get().as_deref_mut().map(|d| unsafe { &mut *(d as *mut Search) })
}

fn commands() -> Vec<(&'static str, &'static str, Rc<dyn Fn()>)> {
    vec![
        (t("Bloquear pantalla", "Lock screen"), "\u{E72E}", Rc::new(|| unsafe {
            let _ = LockWorkStation();
        })),
        (t("Suspender", "Sleep"), "\u{E708}", Rc::new(|| unsafe {
            let _ = SetSuspendState(0, 0, 0);
        })),
        (t("Reiniciar", "Restart"), "\u{E777}", Rc::new(|| {
            if confirm(t("¿Reiniciar ahora?", "Restart now?")) {
                run_shell("shutdown.exe", "/r /t 0");
            }
        })),
        (t("Apagar", "Shut down"), "\u{E7E8}", Rc::new(|| {
            if confirm(t("¿Apagar el equipo ahora?", "Shut down now?")) {
                run_shell("shutdown.exe", "/s /t 0");
            }
        })),
        (t("Configuración", "Settings"), "\u{E713}", Rc::new(|| run_shell("ms-settings:", ""))),
        (t("Ajustes de GlassShell", "GlassShell settings"), "\u{E771}", Rc::new(crate::settings::open)),
        (t("Administrador de tareas", "Task Manager"), "\u{E9D9}", Rc::new(|| run_shell("taskmgr.exe", ""))),
        (t("Papelera de reciclaje", "Recycle Bin"), "\u{E74D}", Rc::new(|| run_shell("shell:RecycleBinFolder", ""))),
        (t("Explorador de archivos", "File Explorer"), "\u{E8B7}", Rc::new(|| run_shell("explorer.exe", ""))),
        (t("Descargas", "Downloads"), "\u{E896}", Rc::new(|| run_shell(&known_path(&FOLDERID_Downloads), ""))),
        (t("Documentos", "Documents"), "\u{E8A5}", Rc::new(|| run_shell(&known_path(&FOLDERID_Documents), ""))),
        (t("Escritorio", "Desktop"), "\u{E7F4}", Rc::new(|| run_shell(&known_path(&FOLDERID_Desktop), ""))),
        (t("Panel de control", "Control Panel"), "\u{E80F}", Rc::new(|| run_shell("control.exe", ""))),
        (t("Apps", "Apps"), "\u{E8A9}", Rc::new(crate::launchpad::toggle)),
    ]
}

impl Search {
    fn compute(&mut self) {
        self.res.clear();
        self.sel = 0;
        let q = self.input.text.trim().to_string();
        if q.is_empty() {
            return;
        }
        if let Some(v) = calc(&q) {
            let s = format_num(v);
            let s2 = s.clone();
            self.res.push(Res {
                title: format!("= {s}"),
                sub: t("Calculadora · Enter copia", "Calculator · Enter copies").into(),
                glyph: "\u{E8EF}",
                icon: String::new(),
                run: Rc::new(move || copy_text(crate::shell::msg_wnd(), &s2)),
            });
        }
        for a in apps::search(&q).into_iter().take(6) {
            self.res.push(Res { title: a.name.clone(), sub: t("Aplicación", "App").into(), glyph: "", icon: a.shell_path(), run: Rc::new(move || apps::launch(a, false)) });
        }
        for (name, g, f) in commands() {
            if self.res.len() < 9 && icontains(name, &q) {
                self.res.push(Res { title: name.into(), sub: t("Sistema", "System").into(), glyph: g, icon: String::new(), run: f });
            }
        }
        let enc = url_encode(&q);
        let e2 = enc.clone();
        self.res.push(Res {
            title: format!("{} «{q}»", t("Buscar archivos", "Search files for")),
            sub: t("Explorador", "File Explorer").into(),
            glyph: "\u{E8B7}",
            icon: String::new(),
            run: Rc::new(move || run_shell(&format!("search-ms:query={enc}"), "")),
        });
        self.res.push(Res {
            title: format!("{} «{q}»", t("Buscar en la web", "Search the web for")),
            sub: t("Navegador", "Browser").into(),
            glyph: "\u{E774}",
            icon: String::new(),
            run: Rc::new(move || run_shell(&format!("https://www.bing.com/search?q={e2}"), "")),
        });
    }

    fn resize(&mut self) {
        let h = BAR_H + if self.res.is_empty() { 0.0 } else { PAD * 2.0 + ROW_H * self.res.len() as f32 };
        let m = monitor_rect();
        let (ww, hh) = (px(W), px(h));
        surface::set_bounds(self, (m.left + m.right - ww) / 2, m.top + ((m.bottom - m.top) as f32 * 0.2) as i32, ww, hh, Some(HWND_TOPMOST));
    }

    fn changed(&mut self) {
        self.compute();
        self.resize();
        self.s.invalidate();
    }

    fn run(&mut self, i: usize) {
        let Some(r) = self.res.get(i) else { return };
        let f = r.run.clone();
        self.close();
        f();
    }

    fn open(&mut self) {
        menu::close();
        self.input.text.clear();
        self.res.clear();
        self.resize();
        surface::show(self, true, true);
        unsafe {
            SetTimer(Some(self.s.hwnd), 2, 530, None);
        }
    }

    fn close(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.s.hwnd), 2);
        }
        surface::show(self, false, false);
        icons::release_icons(px(32.0));
        surface::trim_memory();
    }

    fn row_at(&self, my: f32) -> Option<usize> {
        if my <= BAR_H + PAD {
            return None;
        }
        let i = ((my - BAR_H - PAD) / ROW_H).floor() as usize;
        (i < self.res.len()).then_some(i)
    }
}

impl View for Search {
    fn surf(&mut self) -> &mut Surface {
        &mut self.s
    }
    fn paint(&mut self, rt: &Rt) {
        let (wd, hd) = (self.s.wd(), self.s.hd());
        let t_ = th();
        draw_glass(rt, rect(0.0, 0.0, wd, hd), self.s.radius, 0.12);
        draw_symbol(rt, "\u{E721}", rect(14.0, 0.0, 50.0, BAR_H), 20.0, t_.text_dim);
        self.input.draw(rt, rect(54.0, 0.0, wd - 20.0, BAR_H), &font(22.0, W_NORMAL), t("Buscar apps, archivos y más", "Search apps, files and more"), t_.text, t_.text_dim, Align::Left);
        if self.res.is_empty() {
            return;
        }
        fill_rect(rt, rect(0.0, BAR_H, wd, BAR_H + 0.7), t_.sep);
        let mut y = BAR_H + PAD;
        let ft = font(15.0, W_NORMAL);
        let fs = font(12.0, W_NORMAL);
        for (i, r) in self.res.iter().enumerate() {
            let on = i == self.sel;
            if on {
                fill_round(rt, rect(PAD, y, wd - PAD, y + ROW_H), 10.0, t_.accent);
            }
            let ir = rect(20.0, y + 7.0, 52.0, y + 39.0);
            if !r.icon.is_empty() {
                icons::draw_app_icon(rt, &r.icon, &r.title, ir, px(32.0), 1.0, false);
            } else {
                fill_round(rt, ir, 8.0, if on { rgba(255, 255, 255, 0.22) } else { t_.hover });
                draw_symbol(rt, r.glyph, ir, 16.0, if on { rgba(255, 255, 255, 1.0) } else { t_.text });
            }
            let tc = if on { rgba(255, 255, 255, 1.0) } else { t_.text };
            let sc = if on { rgba(255, 255, 255, 0.75) } else { t_.text_dim };
            draw_text(rt, &r.title, &ft, rect(64.0, y, wd - 180.0, y + ROW_H), tc, Align::Left);
            draw_text(rt, &r.sub, &fs, rect(wd - 200.0, y, wd - 22.0, y + ROW_H), sc, Align::Right);
            y += ROW_H;
        }
    }

    fn handle(&mut self, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match m {
            WM_ACTIVATE => {
                if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE {
                    self.close();
                }
                Some(LRESULT(0))
            }
            WM_TIMER => {
                self.input.caret = !self.input.caret;
                self.s.invalidate();
                Some(LRESULT(0))
            }
            WM_CHAR => {
                let c = wp.0 as u32;
                if c == 27 || c == 13 {
                    return Some(LRESULT(0));
                }
                if c == 22 {
                    if self.input.paste(self.s.hwnd) {
                        self.changed();
                    }
                    return Some(LRESULT(0));
                }
                if self.input.on_char(c) {
                    self.changed();
                }
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                let n = self.res.len();
                match VIRTUAL_KEY(wp.0 as u16) {
                    VK_ESCAPE => {
                        if self.input.text.is_empty() {
                            self.close();
                        } else {
                            self.input.text.clear();
                            self.changed();
                        }
                    }
                    VK_RETURN => self.run(self.sel),
                    VK_DOWN if n > 0 => self.sel = (self.sel + 1) % n,
                    VK_UP if n > 0 => self.sel = (self.sel + n - 1) % n,
                    _ => return None,
                }
                self.s.invalidate();
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                if let Some(i) = self.row_at(dip(y_lparam(lp))) {
                    if i != self.sel {
                        self.sel = i;
                        self.s.invalidate();
                    }
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                if let Some(i) = self.row_at(dip(y_lparam(lp))) {
                    self.run(i);
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

pub fn toggle() {
    if !*apps::READY.get() {
        return;
    }
    if sp().is_none() {
        let s: &'static mut Search = Box::leak(Box::default());
        s.s.dwm_round = true;
        s.s.radius = 8.0;
        let p = s as *mut Search;
        surface::create(unsafe { &mut *p }, WS_EX_TOPMOST, false, true);
        *SP.get() = Some(s);
    }
    let s = sp().unwrap();
    if s.s.visible() { s.close() } else { s.open() }
}

pub fn invalidate() {
    if let Some(s) = sp() {
        if s.s.visible() {
            s.s.invalidate();
        }
    }
}
