// Apps: cuadricula de apps a pantalla completa sobre el escritorio desenfocado, con buscador.
use crate::apps::{self, AppInfo};
use crate::gfx::*;
use crate::i18n::t;
use crate::icons;
use crate::menu::{self, MenuItem as M};
use crate::surface::{self, Surface, View};
use crate::textinput::TextInput;
use crate::util::*;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_numerics::{Matrix3x2, Vector2};

const COLS: usize = 7;
const ROWS: usize = 5;
const PER: usize = COLS * ROWS;

#[derive(Default)]
struct Grid {
    s: Surface,
    input: TextInput,
    list: Vec<&'static AppInfo>,
    page: usize,
    sel: i32,
    hover: i32,
    press: i32,
    shown: f32, // pagina animada (interpola hacia "page")
    open_tick: u32,
    wheel: i32,
    icon_px: i32,
}

static LP: Ui<Option<&'static mut Grid>> = Ui::new(None);
fn lp() -> Option<&'static mut Grid> {
    LP.get().as_deref_mut().map(|d| unsafe { &mut *(d as *mut Grid) })
}

impl Grid {
    fn pages(&self) -> usize {
        self.list.len().div_ceil(PER).max(1)
    }
    fn top(&self) -> f32 {
        120.0
    }
    fn side(&self) -> f32 {
        self.s.wd() * 0.12
    }
    fn cell_w(&self) -> f32 {
        (self.s.wd() - self.side() * 2.0) / COLS as f32
    }
    fn cell_h(&self) -> f32 {
        (self.s.hd() - self.top() - 110.0) / ROWS as f32
    }
    fn icon_s(&self) -> f32 {
        (self.cell_w() * 0.56).min(self.cell_h() * 0.62).min(100.0)
    }

    fn filter(&mut self) {
        self.list = if self.input.text.is_empty() { apps::apps().iter().collect() } else { apps::search(&self.input.text) };
        self.page = 0;
        self.shown = 0.0;
        self.sel = if self.input.text.is_empty() || self.list.is_empty() { -1 } else { 0 };
    }

    fn cell(&self, idx: usize, page_off: f32) -> RectF {
        let (p, k) = (idx / PER, idx % PER);
        let x = self.side() + (k % COLS) as f32 * self.cell_w() + (p as f32 - page_off) * self.s.wd();
        let y = self.top() + (k / COLS) as f32 * self.cell_h();
        rect(x, y, x + self.cell_w(), y + self.cell_h())
    }

    fn hit(&self, mx: f32, my: f32) -> i32 {
        let s = self.icon_s();
        for k in 0..PER {
            let idx = self.page * PER + k;
            if idx >= self.list.len() {
                break;
            }
            let c = self.cell(idx, self.page as f32);
            let cx = (c.left + c.right) / 2.0;
            if inside(&rect(cx - s / 2.0 - 10.0, c.top, cx + s / 2.0 + 10.0, c.top + s + 34.0), mx, my) {
                return idx as i32;
            }
        }
        -1
    }

    fn open(&mut self) {
        if !*apps::READY.get() {
            return;
        }
        menu::close();
        self.input.text.clear();
        self.filter();
        self.open_tick = tick();
        let m = monitor_rect();
        surface::set_bounds(self, m.left, m.top, m.right - m.left, m.bottom - m.top, Some(HWND_TOPMOST));
        self.icon_px = px(self.icon_s());
        surface::show(self, true, true);
        unsafe {
            SetTimer(Some(self.s.hwnd), 1, 15, None); // animacion
            SetTimer(Some(self.s.hwnd), 2, 530, None); // cursor
        }
    }

    fn close(&mut self) {
        if !self.s.visible() {
            return;
        }
        menu::close();
        unsafe {
            let _ = KillTimer(Some(self.s.hwnd), 1);
            let _ = KillTimer(Some(self.s.hwnd), 2);
        }
        surface::show(self, false, false);
        icons::release_icons(self.icon_px); // los iconos grandes solo viven mientras esta abierto
        surface::trim_memory();
    }

    fn launch(&mut self, idx: i32) {
        let Some(&a) = self.list.get(idx.max(0) as usize).filter(|_| idx >= 0) else { return };
        self.close();
        apps::launch(a, false);
    }

    fn go_page(&mut self, p: i32) {
        let p = p.clamp(0, self.pages() as i32 - 1) as usize;
        if p != self.page {
            self.page = p;
            unsafe {
                SetTimer(Some(self.s.hwnd), 1, 15, None);
            }
        }
    }

    fn changed(&mut self) {
        self.filter();
        self.s.invalidate();
    }

    fn dots_y(&self) -> f32 {
        self.s.hd() - 62.0
    }
}

impl View for Grid {
    fn surf(&mut self) -> &mut Surface {
        &mut self.s
    }
    fn paint(&mut self, rt: &Rt) {
        let (wd, hd) = (self.s.wd(), self.s.hd());
        let t_ = clamp(tick().wrapping_sub(self.open_tick) as f32 / 220.0, 0.0, 1.0);
        let ease = 1.0 - (1.0 - t_).powi(3);
        fill_rect(rt, rect(0.0, 0.0, wd, hd), rgba(0, 0, 0, if th().dark { 0.38 } else { 0.22 } * ease));
        let white = rgba(255, 255, 255, ease);

        // buscador
        let (sw, sx) = (260.0, wd / 2.0 - 130.0);
        let sr = rect(sx, 44.0, sx + sw, 76.0);
        fill_round(rt, sr, 9.0, rgba(255, 255, 255, 0.16 * ease));
        stroke_round(rt, sr, 9.0, rgba(255, 255, 255, 0.22 * ease), 0.8);
        draw_symbol(rt, "\u{E721}", rect(sx + 6.0, 44.0, sx + 30.0, 76.0), 13.0, rgba(255, 255, 255, 0.7 * ease));
        self.input.draw(rt, rect(sx + 32.0, 44.0, sx + sw - 10.0, 76.0), &font(15.0, W_NORMAL), t("Buscar", "Search"), white, rgba(255, 255, 255, 0.55 * ease), Align::Left);

        // cuadricula con zoom de entrada
        let z = 1.06 - 0.06 * ease;
        let m = Matrix3x2::scale_around(z, z, Vector2 { x: wd / 2.0, y: hd / 2.0 });
        let me = self as *mut Grid;
        with_transform(rt, m, || {
            let g = unsafe { &mut *me };
            let f = font(13.0, W_NORMAL);
            let first = (g.shown.floor().max(0.0) as usize) * PER;
            let last = g.list.len().min((g.shown.ceil() as usize + 1) * PER);
            let s = g.icon_s();
            if g.list.is_empty() && !g.input.text.is_empty() {
                draw_text(rt, t("Sin resultados", "No results"), &font(20.0, W_NORMAL), rect(0.0, hd / 2.0 - 40.0, wd, hd / 2.0), rgba(255, 255, 255, 0.6 * ease), Align::Center);
            }
            for i in first..last {
                let c = g.cell(i, g.shown);
                if c.right < 0.0 || c.left > wd {
                    continue;
                }
                let cx = (c.left + c.right) / 2.0;
                let ir = rect(cx - s / 2.0, c.top, cx + s / 2.0, c.top + s);
                if i as i32 == g.sel {
                    fill_round(rt, rect(ir.left - 10.0, ir.top - 8.0, ir.right + 10.0, ir.bottom + 32.0), 14.0, rgba(255, 255, 255, 0.2 * ease));
                }
                let mut dr = ir;
                if i as i32 == g.hover && i as i32 != g.press {
                    let gg = s * 0.04;
                    dr = rect(ir.left - gg, ir.top - gg, ir.right + gg, ir.bottom + gg);
                }
                let a = g.list[i];
                icons::draw_app_icon(rt, &a.shell_path(), &a.name, dr, g.icon_px, ease, i as i32 == g.press);
                let lr = rect(c.left + 4.0, ir.bottom + 6.0, c.right - 4.0, ir.bottom + 26.0);
                draw_text(rt, &a.name, &f, rect(lr.left + 0.7, lr.top + 1.0, lr.right + 0.7, lr.bottom + 1.0), rgba(0, 0, 0, 0.35 * ease), Align::Center);
                draw_text(rt, &a.name, &f, lr, white, Align::Center);
            }
        });

        // puntos de pagina
        let n = self.pages();
        if n > 1 {
            let (dx, dy) = (18.0, self.dots_y());
            let x0 = wd / 2.0 - (n - 1) as f32 * dx / 2.0;
            for p in 0..n {
                fill_ellipse(rt, x0 + p as f32 * dx, dy, 4.0, 4.0, rgba(255, 255, 255, if p == self.page { 0.9 } else { 0.35 } * ease));
            }
        }
    }

    fn handle(&mut self, m: u32, wp: WPARAM, lp_: LPARAM) -> Option<LRESULT> {
        match m {
            WM_ACTIVATE => {
                if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE && !menu::open() {
                    self.close();
                }
                Some(LRESULT(0))
            }
            WM_TIMER => {
                if wp.0 == 1 {
                    let d = self.page as f32 - self.shown;
                    self.shown = if d.abs() < 0.002 { self.page as f32 } else { self.shown + d * 0.25 };
                    if tick().wrapping_sub(self.open_tick) >= 260 && self.shown == self.page as f32 {
                        unsafe {
                            let _ = KillTimer(Some(self.s.hwnd), 1);
                        }
                    }
                } else {
                    self.input.caret = !self.input.caret;
                }
                self.s.invalidate();
                Some(LRESULT(0))
            }
            WM_CHAR => {
                let c = wp.0 as u32;
                if c == 27 {
                    return Some(LRESULT(0));
                }
                if c == 22 {
                    // Ctrl+V
                    if self.input.paste(self.s.hwnd) {
                        self.changed();
                    }
                    return Some(LRESULT(0));
                }
                if c == 13 {
                    let i = if self.sel >= 0 { self.sel } else if self.input.text.is_empty() { -1 } else { 0 };
                    self.launch(i);
                    return Some(LRESULT(0));
                }
                if self.input.on_char(c) {
                    self.changed();
                }
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                let n = self.list.len() as i32;
                let k = VIRTUAL_KEY(wp.0 as u16);
                match k {
                    VK_ESCAPE => {
                        if !self.input.text.is_empty() {
                            self.input.text.clear();
                            self.changed();
                        } else {
                            self.close();
                        }
                    }
                    VK_RIGHT if self.sel < 0 => self.go_page(self.page as i32 + 1),
                    VK_LEFT if self.sel < 0 => self.go_page(self.page as i32 - 1),
                    VK_RIGHT | VK_LEFT | VK_DOWN | VK_UP if n > 0 => {
                        self.sel = match k {
                            VK_RIGHT => (self.sel + 1).min(n - 1),
                            VK_LEFT => (self.sel - 1).max(0),
                            VK_DOWN => (self.sel.max(0) + if self.sel < 0 { 0 } else { COLS as i32 }).min(n - 1),
                            _ => {
                                if self.sel >= COLS as i32 { self.sel - COLS as i32 } else { self.sel.max(0) }
                            }
                        };
                        self.go_page(self.sel / PER as i32);
                    }
                    VK_NEXT => self.go_page(self.page as i32 + 1),
                    VK_PRIOR => self.go_page(self.page as i32 - 1),
                    _ => return None,
                }
                self.s.invalidate();
                Some(LRESULT(0))
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as i32 * if m == WM_MOUSEHWHEEL { -1 } else { 1 };
                self.wheel += delta;
                if self.wheel <= -120 {
                    self.go_page(self.page as i32 + 1);
                    self.wheel = 0;
                } else if self.wheel >= 120 {
                    self.go_page(self.page as i32 - 1);
                    self.wheel = 0;
                }
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                let h = self.hit(dip(x_lparam(lp_)), dip(y_lparam(lp_)));
                if h != self.hover {
                    self.hover = h;
                    self.s.invalidate();
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                self.press = self.hit(dip(x_lparam(lp_)), dip(y_lparam(lp_)));
                self.s.invalidate();
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                self.press = -1;
                let (mx, my) = (dip(x_lparam(lp_)), dip(y_lparam(lp_)));
                let n = self.pages();
                if n > 1 && (my - self.dots_y()).abs() < 12.0 {
                    let x0 = self.s.wd() / 2.0 - (n - 1) as f32 * 9.0;
                    let p = ((mx - x0) / 18.0).round() as i32;
                    if p >= 0 && (p as usize) < n {
                        self.go_page(p);
                        return Some(LRESULT(0));
                    }
                }
                if my < 90.0 {
                    return Some(LRESULT(0)); // zona del buscador
                }
                let i = self.hit(mx, my);
                if i >= 0 { self.launch(i) } else { self.close() }
                Some(LRESULT(0))
            }
            WM_RBUTTONUP => {
                let i = self.hit(dip(x_lparam(lp_)), dip(y_lparam(lp_)));
                if i < 0 {
                    return Some(LRESULT(0));
                }
                let a = self.list[i as usize];
                let mut v = vec![M::act(t("Abrir", "Open"), move || {
                    if let Some(g) = lp() {
                        g.close();
                    }
                    apps::launch(a, false);
                })];
                if !a.exe.is_empty() {
                    v.push(M::act(t("Ejecutar como administrador", "Run as administrator"), move || {
                        if let Some(g) = lp() {
                            g.close();
                        }
                        apps::launch(a, true);
                    }));
                }
                v.push(M::sep());
                let id = a.id.clone();
                if crate::dock::is_pinned(&id) {
                    v.push(M::act(t("Quitar del Dock", "Remove from Dock"), move || crate::dock::pin(&id, false)));
                } else {
                    v.push(M::act(t("Añadir al Dock", "Add to Dock"), move || crate::dock::pin(&id, true)));
                }
                if !a.exe.is_empty() {
                    let exe = a.exe.clone();
                    v.push(M::act(t("Mostrar en el Explorador", "Show in File Explorer"), move || {
                        if let Some(g) = lp() {
                            g.close();
                        }
                        run_shell("explorer.exe", &format!("/select,\"{exe}\""));
                    }));
                }
                let mut p = POINT::default();
                unsafe {
                    let _ = GetCursorPos(&mut p);
                }
                menu::show(v, p.x, p.y, false, None);
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

pub fn toggle() {
    if lp().is_none() {
        let g: &'static mut Grid = Box::leak(Box::new(Grid { sel: -1, hover: -1, press: -1, ..Default::default() }));
        let p = g as *mut Grid;
        surface::create(unsafe { &mut *p }, WS_EX_TOPMOST, false, true);
        *LP.get() = Some(g);
    }
    let g = lp().unwrap();
    if g.s.visible() { g.close() } else { g.open() }
}

pub fn invalidate() {
    if let Some(g) = lp() {
        if g.s.visible() {
            g.s.invalidate();
        }
    }
}
