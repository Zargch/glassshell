// Menu emergente de vidrio. No toma el foco (WS_EX_NOACTIVATE) para que los atajos que envia
// lleguen a la app activa; los clics afuera y el teclado se detectan con hooks de bajo nivel que
// solo existen mientras el menu esta abierto.
use crate::gfx::*;
use crate::surface::{self, Surface, View, WM_APP_RENDER};
use crate::util::*;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;


#[derive(Default)]
pub struct MenuItem {
    pub text: String,
    pub shortcut: String,
    pub icon: String, // ruta de un exe/archivo: se dibuja su icono a la izquierda
    pub action: Option<std::rc::Rc<dyn Fn()>>,
    pub sep: bool,
    pub disabled: bool,
    pub checked: bool,
    pub header: bool,
}
impl MenuItem {
    pub fn sep() -> Self {
        MenuItem { sep: true, ..Default::default() }
    }
    pub fn act(text: impl Into<String>, f: impl Fn() + 'static) -> Self {
        MenuItem { text: text.into(), action: Some(std::rc::Rc::new(f)), ..Default::default() }
    }
    pub fn header(text: impl Into<String>) -> Self {
        MenuItem { text: text.into(), header: true, ..Default::default() }
    }
    pub fn sc(mut self, s: &str) -> Self {
        self.shortcut = s.into();
        self
    }
    pub fn check(mut self, on: bool) -> Self {
        self.checked = on;
        self
    }
    pub fn icon(mut self, path: &str) -> Self {
        self.icon = path.into();
        self
    }
    /// Envia un atajo de teclado a la app activa.
    pub fn key(text: &str, sc: &str, keys: &[VIRTUAL_KEY]) -> Self {
        let k = keys.to_vec();
        MenuItem::act(text, move || {
            let fg = crate::shell::fg();
            unsafe {
                if !fg.is_invalid() && IsWindow(Some(fg)).as_bool() {
                    let _ = SetForegroundWindow(fg);
                }
            }
            send_keys(&k);
        })
        .sc(sc)
    }
}

const PAD: f32 = 5.0;
const ITEM_H: f32 = 24.0;
const SEP_H: f32 = 9.0;
const HEAD_H: f32 = 22.0;
const GUTTER: f32 = 22.0;

#[derive(Default)]
struct Popup {
    s: Surface,
    items: Vec<MenuItem>,
    on_close: Option<Box<dyn FnOnce()>>,
    hover: i32,
}

fn item_h(m: &MenuItem) -> f32 {
    if m.sep { SEP_H } else if m.header { HEAD_H } else { ITEM_H }
}
fn selectable(m: &MenuItem) -> bool {
    !(m.sep || m.header || m.disabled)
}

impl Popup {
    fn hit(&self, my: f32) -> i32 {
        let mut y = PAD;
        for (i, it) in self.items.iter().enumerate() {
            let ih = item_h(it);
            if my >= y && my < y + ih {
                return if selectable(it) { i as i32 } else { -1 };
            }
            y += ih;
        }
        -1
    }
    fn activate(&mut self, i: i32) {
        if i < 0 || i as usize >= self.items.len() || !selectable(&self.items[i as usize]) {
            return;
        }
        let act = self.items[i as usize].action.clone();
        close();
        if let Some(a) = act {
            a();
        }
    }
    fn mv(&mut self, dir: i32) {
        let n = self.items.len() as i32;
        let mut i = self.hover;
        for _ in 0..n {
            i = (i + dir + n) % n;
            if selectable(&self.items[i as usize]) {
                self.hover = i;
                self.s.invalidate();
                return;
            }
        }
    }
}

impl View for Popup {
    fn surf(&mut self) -> &mut Surface {
        &mut self.s
    }
    fn paint(&mut self, rt: &Rt) {
        let t = th();
        let (wd, hd) = (self.s.wd(), self.s.hd());
        draw_glass(rt, rect(0.0, 0.0, wd, hd), self.s.radius, 0.15);
        let f = font(13.5, W_NORMAL);
        let fb = font(12.0, W_SEMI);
        let mut y = PAD;
        for (i, m) in self.items.iter().enumerate() {
            let ih = item_h(m);
            if m.sep {
                fill_rect(rt, rect(14.0, y + ih / 2.0 - 0.5, wd - 14.0, y + ih / 2.0 + 0.5), t.sep);
            } else {
                let hot = i as i32 == self.hover;
                if hot {
                    fill_round(rt, rect(PAD, y, wd - PAD, y + ih), 6.0, t.accent);
                }
                let c = if m.header || m.disabled { t.text_dim } else if hot { rgba(255, 255, 255, 1.0) } else { t.text };
                if m.checked {
                    draw_text(rt, "✓", &f, rect(PAD + 4.0, y, PAD + GUTTER, y + ih), c, Align::Left);
                }
                let mut tx = GUTTER + 4.0;
                if !m.icon.is_empty() {
                    let s = 16.0;
                    let iy = y + (ih - s) / 2.0;
                    if let Some(b) = crate::icons::get_icon(&m.icon, &m.text, px(s), None) {
                        draw_bitmap_hq(&b, rect(tx - 2.0, iy, tx - 2.0 + s, iy + s), 1.0, None);
                    }
                    tx += s + 4.0;
                }
                draw_text(rt, &m.text, if m.header { &fb } else { &f }, rect(tx, y, wd - 14.0, y + ih), c, Align::Left);
                if !m.shortcut.is_empty() {
                    draw_text(rt, &m.shortcut, &f, rect(GUTTER, y, wd - 14.0, y + ih), if hot { rgba(255, 255, 255, 0.8) } else { t.text_dim }, Align::Right);
                }
            }
            y += ih;
        }
    }
    fn handle(&mut self, m: u32, _wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match m {
            WM_MOUSEMOVE => {
                let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.s.hwnd, dwHoverTime: 0 };
                unsafe {
                    let _ = TrackMouseEvent(&mut tme);
                }
                let hv = self.hit(dip(y_lparam(lp)));
                if hv != self.hover {
                    self.hover = hv;
                    self.s.invalidate();
                }
                Some(LRESULT(0))
            }
            WM_MOUSELEAVE => {
                self.hover = -1;
                self.s.invalidate();
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                let i = self.hit(dip(y_lparam(lp)));
                self.activate(i);
                Some(LRESULT(0))
            }
            WM_MOUSEACTIVATE => Some(LRESULT(MA_NOACTIVATE as isize)),
            _ => None,
        }
    }
}

static MENU: Ui<Option<&'static mut Popup>> = Ui::new(None);
static HOOKS: Ui<(HHOOK, HHOOK)> = Ui::new((HHOOK(std::ptr::null_mut()), HHOOK(std::ptr::null_mut())));

fn menu() -> Option<&'static mut Popup> {
    MENU.get().as_deref_mut().map(|m| unsafe { &mut *(m as *mut Popup) })
}

unsafe extern "system" fn mouse_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 && open() && matches!(wp.0 as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) {
            let p = (*(lp.0 as *const MSLLHOOKSTRUCT)).pt;
            let m = menu().unwrap();
            let mut r = RECT::default();
            let _ = GetWindowRect(m.s.hwnd, &mut r);
            let under = WindowFromPoint(p);
            let in_menu = p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom;
            // los clics sobre nuestras propias ventanas (barra, dock) los resuelven ellas
            if !in_menu && !(!under.is_invalid() && is_own_window(under)) {
                let _ = PostMessageW(Some(crate::shell::msg_wnd()), WM_APP_RENDER, WPARAM(1), LPARAM(0));
            }
        }
        CallNextHookEx(None, code, wp, lp)
    }
}

unsafe extern "system" fn key_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 && open() && matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN) {
            let vk = VIRTUAL_KEY((*(lp.0 as *const KBDLLHOOKSTRUCT)).vkCode as u16);
            let mw = Some(crate::shell::msg_wnd());
            match vk {
                VK_ESCAPE => {
                    let _ = PostMessageW(mw, WM_APP_RENDER, WPARAM(1), LPARAM(0));
                    return LRESULT(1);
                }
                VK_UP => {
                    menu().unwrap().mv(-1);
                    return LRESULT(1);
                }
                VK_DOWN => {
                    menu().unwrap().mv(1);
                    return LRESULT(1);
                }
                VK_RETURN => {
                    let _ = PostMessageW(mw, WM_APP_RENDER, WPARAM(2), LPARAM(0));
                    return LRESULT(1);
                }
                _ => {}
            }
        }
        CallNextHookEx(None, code, wp, lp)
    }
}

/// Llamado desde la ventana de mensajes (para no cerrar el menu dentro del hook).
pub fn on_message(what: usize) {
    let Some(m) = menu() else { return };
    if what == 1 {
        close();
    } else if what == 2 {
        let h = m.hover;
        m.activate(h);
    }
}

pub fn show(items: Vec<MenuItem>, x: i32, y: i32, above: bool, on_close: Option<Box<dyn FnOnce()>>) {
    close();
    if MENU.get().is_none() {
        let p: &'static mut Popup = Box::leak(Box::new(Popup { hover: -1, ..Default::default() }));
        p.s.radius = 8.0;
        p.s.dwm_round = true;
        let pp = p as *mut Popup;
        surface::create(unsafe { &mut *pp }, WS_EX_TOPMOST | WS_EX_NOACTIVATE, false, true);
        *MENU.get() = Some(unsafe { &mut *pp });
    }
    let m = menu().unwrap();
    m.items = items;
    m.on_close = on_close;
    m.hover = -1;
    let f = font(13.5, W_NORMAL);
    let mut wmax: f32 = 180.0;
    let mut hsum = PAD * 2.0;
    for it in &m.items {
        hsum += item_h(it);
        if !it.sep {
            let w = GUTTER
                + 4.0
                + if it.icon.is_empty() { 0.0 } else { 20.0 }
                + text_width(&it.text, &f)
                + if it.shortcut.is_empty() { 0.0 } else { 36.0 + text_width(&it.shortcut, &f) }
                + 16.0;
            wmax = wmax.max(w);
        }
    }
    let (w, h) = (px(wmax), px(hsum));
    let mon = monitor_rect();
    let mut y = if above { y - h } else { y };
    let x = x.min(mon.right - w - 4).max(mon.left + 4);
    y = y.min(mon.bottom - h - 4).max(mon.top);
    surface::set_bounds(m, x, y, w, h, Some(HWND_TOPMOST));
    surface::show(m, true, false);
    unsafe {
        let hk = HOOKS.get();
        if hk.0.is_invalid() {
            hk.0 = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), None, 0).unwrap_or_default();
        }
        if hk.1.is_invalid() {
            hk.1 = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_hook), None, 0).unwrap_or_default();
        }
    }
}

pub fn close() {
    unsafe {
        let hk = HOOKS.get();
        if !hk.0.is_invalid() {
            let _ = UnhookWindowsHookEx(hk.0);
            hk.0 = HHOOK::default();
        }
        if !hk.1.is_invalid() {
            let _ = UnhookWindowsHookEx(hk.1);
            hk.1 = HHOOK::default();
        }
    }
    let Some(m) = menu() else { return };
    if !m.s.visible() {
        return;
    }
    surface::show(m, false, false);
    if let Some(cb) = m.on_close.take() {
        cb();
    }
}

pub fn open() -> bool {
    menu().map(|m| m.s.visible()).unwrap_or(false)
}
pub fn invalidate() {
    if let Some(m) = menu() {
        if m.s.visible() {
            m.s.invalidate();
        }
    }
}
pub fn hwnd() -> HWND {
    menu().map(|m| m.s.hwnd).unwrap_or_default()
}
