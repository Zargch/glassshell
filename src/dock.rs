// Dock: dos ventanas. Debajo, el fondo de vidrio (desenfoque de DWM). Encima, una ventana layered
// transparente con los iconos, que pueden crecer por fuera del fondo al ampliarse.
use crate::apps;
use crate::config::{self, cfg};
use crate::gfx::*;
use crate::i18n::t;
use crate::icons;
use crate::menu::{self, MenuItem as M};
use crate::surface::{self, Surface, View};
use crate::util::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::{MK_CONTROL, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::core::{PCWSTR, Ref, implement};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    App,
    Apps,
    Downloads,
    Trash,
    Sep,
}

#[derive(Clone)]
struct Item {
    kind: Kind,
    id: String, // id del catalogo, ruta (anclado por ruta) o "#..."
    name: String,
    path: String,
    exe: String,
    aumid: String,
    pinned: bool,
    wins: Vec<HWND>,
    scale: f32,
    target: f32,
    bounce: u32,
    x0: f32,
    size: f32,
    base_c: f32,
}
impl Item {
    fn new(kind: Kind, id: &str, name: &str) -> Self {
        Item {
            kind,
            id: id.into(),
            name: name.into(),
            path: String::new(),
            exe: String::new(),
            aumid: String::new(),
            pinned: false,
            wins: Vec::new(),
            scale: 1.0,
            target: 1.0,
            bounce: 0,
            x0: 0.0,
            size: 0.0,
            base_c: 0.0,
        }
    }
}

const MARGIN: f32 = 6.0;
const PAD: f32 = 7.0;
const GAP: f32 = 5.0;
const SEP_W: f32 = 15.0;

#[derive(Clone, Copy, PartialEq)]
enum Drop_ {
    None,
    Trash,
    Downloads,
    Open,
    Pin,
}

fn ext_of(p: &str) -> String {
    match p.rfind(['.', '\\']) {
        Some(k) if p.as_bytes()[k] == b'.' => lower(&p[k..]),
        _ => String::new(),
    }
}
fn is_app_file(p: &str) -> bool {
    matches!(ext_of(p).as_str(), ".exe" | ".lnk" | ".url" | ".appref-ms")
}
/// Id con que se ancla un archivo: la app del catalogo si la hay (mismo icono y nombre), si no la ruta.
fn pin_id_for_file(p: &str) -> String {
    let e = ext_of(p);
    let exe = if e == ".exe" { lower(p) } else if e == ".lnk" { apps::link_target(p).0 } else { String::new() };
    if ext_of(&exe) == ".exe" {
        if let Some(a) = apps::match_app("", &exe) {
            return a.id.clone();
        }
    }
    p.to_string()
}
fn is_path_pin(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() > 3 && b[1] == b':' && b[2] == b'\\'
}
fn downloads() -> String {
    known_path(&FOLDERID_Downloads)
}

// ---------------------------------------------------------------- fondo
#[derive(Default)]
struct Bg {
    s: Surface,
}
impl View for Bg {
    fn surf(&mut self) -> &mut Surface {
        &mut self.s
    }
    fn paint(&mut self, rt: &Rt) {
        fill_round(rt, rect(0.0, 0.0, self.s.wd(), self.s.hd()), 0.0, th().tint);
    }
    fn handle(&mut self, m: u32, _: WPARAM, _: LPARAM) -> Option<LRESULT> {
        (m == WM_MOUSEACTIVATE).then_some(LRESULT(MA_NOACTIVATE as isize))
    }
}

// ---------------------------------------------------------------- dock
struct Dock {
    s: Surface,
    bg: &'static mut Bg,
    items: Vec<Item>,
    mx: f32,
    my: f32,
    hover: i32,
    press: i32,
    dragging: bool,
    hidden: bool,
    press_pt: POINT,
    drag_x: f32,
    drag_y: f32,
    animating: bool,
    appbar: bool,
    trash_full: bool,
    bin_dirty: bool,
    bin_at: u32,
    sig: String,
    app_active: bool,
    suppressed: bool,
    slide: f32,
    slide_from: f32,
    slide_start: u32,
    base_y: i32,
    edge_since: u32,
    synced: bool,
    drop_mode: Drop_,
    drop_copy: bool,
    drop_apps: bool,
    drop_files: Vec<String>,
}

static DOCK: Ui<Option<&'static mut Dock>> = Ui::new(None);
fn dk() -> Option<&'static mut Dock> {
    DOCK.get().as_deref_mut().map(|d| unsafe { &mut *(d as *mut Dock) })
}

impl Dock {
    fn sz(&self) -> f32 {
        cfg().dock_icon as f32
    }
    fn mag(&self) -> f32 {
        cfg().dock_magnify
    }
    fn bg_h(&self) -> f32 {
        self.sz() + PAD * 2.0
    }
    fn load_px(&self) -> i32 {
        px(self.sz() * self.mag())
    }
    fn base(&self) -> f32 {
        self.s.hd() - MARGIN - PAD
    }

    fn is_explorer(it: &Item) -> bool {
        it.aumid == "microsoft.windows.explorer"
    }

    fn draw_item(&self, rt: &Rt, it: &Item, r: RectF, mut a: f32, pressed: bool) {
        let s = r.right - r.left;
        if pressed && it.kind != Kind::App {
            a *= 0.7;
        }
        match it.kind {
            Kind::App => icons::draw_app_icon(rt, &it.path, &it.name, r, self.load_px(), a, pressed),
            Kind::Apps => draw_apps_icon(rt, r, a, pressed),
            Kind::Downloads => draw_folder_icon(rt, r, a, Some("\u{E896}")),
            Kind::Trash => {
                let cx = (r.left + r.right) / 2.0;
                let body = if th().dark { rgba(200, 200, 206, 0.55 * a) } else { rgba(255, 255, 255, 0.8 * a) };
                let ln = rgba(120, 120, 128, 0.9 * a);
                let can = make_path(|g| unsafe {
                    g.BeginFigure(pt(cx - s * 0.34, r.top + s * 0.2), windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_BEGIN_FILLED);
                    g.AddLine(pt(cx + s * 0.34, r.top + s * 0.2));
                    g.AddLine(pt(cx + s * 0.27, r.bottom - s * 0.05));
                    g.AddLine(pt(cx - s * 0.27, r.bottom - s * 0.05));
                    g.EndFigure(windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_END_CLOSED);
                });
                if self.trash_full {
                    for k in 0..3 {
                        fill_ellipse(rt, cx - s * 0.15 + k as f32 * s * 0.15, r.top + s * 0.2, s * 0.12, s * 0.08, rgba(240, 240, 240, a));
                    }
                }
                if let Some(can) = can {
                    unsafe {
                        rt.FillGeometry(&can, &brush(body), None);
                        rt.DrawGeometry(&can, &brush(ln), 0.8, None);
                    }
                }
                for k in -2..=2 {
                    let k = k as f32;
                    line(rt, cx + k * s * 0.11, r.top + s * 0.28, cx + k * s * 0.09, r.bottom - s * 0.12, with_a(ln, 0.6), 0.8);
                }
                let lid = rect(cx - s * 0.38, r.top + s * 0.13, cx + s * 0.38, r.top + s * 0.21);
                fill_round(rt, lid, s * 0.03, body);
                stroke_round(rt, lid, s * 0.03, ln, 0.8);
            }
            Kind::Sep => {}
        }
    }

    // ------------------------------------------------------------ modelo
    fn rebuild(&mut self) {
        let old = std::mem::take(&mut self.items);
        let mut items: Vec<Item> = Vec::new();
        let keep = |items: &mut Vec<Item>, mut n: Item| {
            if let Some(o) = old.iter().find(|o| o.kind == n.kind && o.id == n.id && o.path == n.path) {
                n.scale = o.scale;
                n.target = o.target;
                n.bounce = o.bounce;
            }
            items.push(n);
        };
        keep(&mut items, Item::new(Kind::Apps, "#apps", t("Apps", "Apps")));
        for id in cfg().pinned.clone() {
            let mut d = Item::new(Kind::App, "", "");
            if let Some(a) = apps::find_app(&id) {
                d.id = a.id.clone();
                d.name = a.name.clone();
                d.path = a.shell_path();
                d.exe = a.exe.clone();
                d.aumid = a.aumid.clone();
            } else if is_path_pin(&id) && std::path::Path::new(&id).exists() {
                // programa soltado en el dock que no esta en el menu Inicio: se ancla por su ruta
                d.id = id.clone();
                d.path = id.clone();
                let f = file_name(&id);
                d.name = f.rsplit_once('.').map(|x| x.0).unwrap_or(f).to_string();
                let exe = if ext_of(&id) == ".lnk" { apps::link_target(&id).0 } else { lower(&id) };
                if ext_of(&exe) == ".exe" {
                    d.exe = exe;
                }
            } else {
                continue;
            }
            d.pinned = true;
            keep(&mut items, d);
        }
        for r in apps::enum_running() {
            let m = apps::match_app(&r.aumid, &r.exe);
            let own = items.iter().position(|it| {
                it.kind == Kind::App
                    && ((!r.aumid.is_empty() && it.aumid == r.aumid)
                        || (!r.exe.is_empty() && it.exe == r.exe)
                        || m.is_some_and(|m| it.id == m.id || it.name.eq_ignore_ascii_case(&m.name)))
            });
            let idx = match own {
                Some(i) => i,
                None => {
                    let mut d = Item::new(Kind::App, "", "");
                    if let Some(a) = m {
                        d.id = a.id.clone();
                        d.name = a.name.clone();
                        d.path = a.shell_path();
                        d.exe = a.exe.clone();
                        d.aumid = a.aumid.clone();
                    } else {
                        d.name = apps::app_name_for_window(r.hwnd);
                        d.path = r.exe.clone();
                        d.exe = r.exe.clone();
                    }
                    if d.aumid.is_empty() {
                        d.aumid = r.aumid.clone();
                    }
                    if d.exe.is_empty() {
                        d.exe = r.exe.clone();
                    }
                    if d.path.is_empty() {
                        continue;
                    }
                    keep(&mut items, d);
                    items.len() - 1
                }
            };
            items[idx].wins.push(r.hwnd);
        }
        keep(&mut items, Item::new(Kind::Sep, "#sep", ""));
        keep(&mut items, Item::new(Kind::Downloads, "#downloads", t("Descargas", "Downloads")));
        keep(&mut items, Item::new(Kind::Trash, "#trash", t("Papelera", "Recycle Bin")));
        self.items = items;
        // consultar la Papelera recorre sus archivos: como mucho cada 15 s (o al soltar algo en ella)
        if self.bin_at == 0 || self.bin_dirty || tick().wrapping_sub(self.bin_at) > 15000 {
            let mut qi = SHQUERYRBINFO { cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
            self.trash_full = unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut qi).is_ok() } && qi.i64NumItems > 0;
            self.bin_at = tick() | 1;
            self.bin_dirty = false;
        }
        if self.press >= self.items.len() as i32 {
            self.press = -1;
        }
        if self.hover >= self.items.len() as i32 {
            self.hover = -1;
        }
    }

    fn compute_targets(&mut self) {
        let span = self.sz() * 2.6;
        let (mx, m) = (self.mx, self.mag());
        let mopen = menu::open();
        for it in &mut self.items {
            let mut t = 0.0;
            if mx >= 0.0 && m > 1.01 && it.kind != Kind::Sep && !mopen {
                let d = (mx - it.base_c).abs();
                if d < span {
                    t = ((std::f32::consts::PI * d / span).cos() + 1.0) / 2.0;
                }
            }
            it.target = 1.0 + (m - 1.0) * t;
        }
    }

    fn layout(&mut self) {
        let w = self.s.wd();
        let s = self.sz();
        let n = self.items.len().max(1) as f32;
        let wid = |it: &Item| if it.kind == Kind::Sep { SEP_W } else { s };
        let total: f32 = self.items.iter().map(wid).sum::<f32>() + GAP * (n - 1.0);
        let mut x = (w - total) / 2.0;
        for it in &mut self.items {
            let ww = if it.kind == Kind::Sep { SEP_W } else { s };
            it.base_c = x + ww / 2.0;
            x += ww + GAP;
        }
        let mut total = 0.0;
        for it in &mut self.items {
            it.size = if it.kind == Kind::Sep { SEP_W } else { s * it.scale };
            total += it.size;
        }
        total += GAP * (n - 1.0);
        // el bloque crece hacia ambos lados alrededor del centro de la pantalla
        let mut x = (w - total) / 2.0;
        for it in &mut self.items {
            it.x0 = x;
            x += it.size + GAP;
        }
        if let (Some(f), Some(l)) = (self.items.first(), self.items.last()) {
            let (left, right) = (f.x0 - PAD, l.x0 + l.size + PAD);
            let bx = self.s.x + px(left);
            let bw = px(right) - px(left);
            let bh = px(self.bg_h());
            let by = self.s.y + self.s.h - px(MARGIN) - bh;
            let rad = self.bg_h() * 0.36;
            let b = &mut *self.bg;
            if bx != b.s.x || bw != b.s.w || by != b.s.y || bh != b.s.h {
                b.s.radius = rad;
                surface::set_bounds(b, bx, by, bw, bh, None);
            }
        }
    }

    fn hit_item(&self, x: f32) -> i32 {
        self.items
            .iter()
            .position(|i| x >= i.x0 - GAP / 2.0 && x < i.x0 + i.size + GAP / 2.0)
            .map(|i| i as i32)
            .unwrap_or(-1)
    }

    // ------------------------------------------------------------ soltar archivos
    fn insert_index(&self) -> usize {
        self.items.iter().filter(|it| it.kind == Kind::App && it.pinned && it.base_c < self.mx).count()
    }
    fn insert_x(&self) -> f32 {
        let mut last = &self.items[0]; // la cuadricula de apps va siempre primero
        for it in &self.items {
            if it.kind != Kind::App || !it.pinned {
                continue;
            }
            if it.base_c >= self.mx {
                return it.x0 - GAP / 2.0;
            }
            last = it;
        }
        last.x0 + last.size + GAP / 2.0
    }

    fn drop_eval(&mut self, p: POINTL, keys: MODIFIERKEYS_FLAGS) -> DROPEFFECT {
        let mut q = POINT { x: p.x, y: p.y };
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::ScreenToClient(self.s.hwnd, &mut q);
        }
        self.mx = dip(q.x);
        self.my = dip(q.y);
        self.hover = self.hit_item(self.mx);
        self.drop_copy = keys.0 & MK_CONTROL.0 != 0;
        let k = if self.hover >= 0 { self.items[self.hover as usize].kind } else { Kind::Sep };
        let (mode, eff) = if k == Kind::Trash {
            (Drop_::Trash, DROPEFFECT_MOVE)
        } else if k == Kind::Downloads {
            (Drop_::Downloads, if self.drop_copy { DROPEFFECT_COPY } else { DROPEFFECT_MOVE })
        } else if self.drop_apps {
            (Drop_::Pin, DROPEFFECT_LINK)
        } else if k == Kind::App && !self.items[self.hover as usize].exe.is_empty() {
            (Drop_::Open, DROPEFFECT_COPY)
        } else {
            (Drop_::None, DROPEFFECT_NONE)
        };
        if mode != self.drop_mode {
            self.drop_mode = mode;
            self.s.invalidate();
        }
        self.compute_targets();
        self.animate();
        eff
    }

    fn drop_end(&mut self) {
        self.drop_mode = Drop_::None;
        self.mx = -1.0;
        self.hover = -1;
        self.compute_targets();
        self.animate();
        self.s.invalidate();
    }

    /// Se ejecuta fuera de DoDragDrop: el origen ya no esta esperando.
    fn drop_apply(&mut self, mode: Drop_, target: i32, mut insert: usize, files: Vec<String>, copy: bool) {
        if files.is_empty() {
            return;
        }
        let multi = || {
            let mut s: Vec<u16> = Vec::new();
            for f in &files {
                s.extend(f.encode_utf16());
                s.push(0);
            }
            s.push(0);
            s
        };
        match mode {
            Drop_::Trash => {
                let from = multi();
                let mut op = SHFILEOPSTRUCTW {
                    wFunc: FO_DELETE,
                    pFrom: PCWSTR(from.as_ptr()),
                    fFlags: (FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0) as u16,
                    ..Default::default()
                };
                unsafe { SHFileOperationW(&mut op) };
                self.bin_dirty = true;
                self.rebuild();
                self.s.invalidate();
            }
            Drop_::Downloads => {
                let from = multi();
                let to = wide(&downloads());
                let mut op = SHFILEOPSTRUCTW {
                    wFunc: if copy { FO_COPY } else { FO_MOVE },
                    pFrom: PCWSTR(from.as_ptr()),
                    pTo: PCWSTR(to.as_ptr()),
                    fFlags: FOF_ALLOWUNDO.0 as u16,
                    ..Default::default()
                };
                unsafe { SHFileOperationW(&mut op) };
            }
            Drop_::Open => {
                let Some(it) = self.items.get_mut(target.max(0) as usize).filter(|_| target >= 0) else { return };
                if !it.exe.is_empty() {
                    let args: String = files.iter().map(|f| format!("\"{f}\" ")).collect();
                    run_shell(&it.exe, args.trim_end());
                }
                it.bounce = tick();
                self.animate();
            }
            Drop_::Pin => {
                let p = &mut cfg().pinned;
                insert = insert.min(p.len());
                for f in files.iter().filter(|f| is_app_file(f)) {
                    let id = pin_id_for_file(f);
                    if let Some(old) = p.iter().position(|x| x.eq_ignore_ascii_case(&id)) {
                        if old < insert {
                            insert -= 1;
                        }
                        p.remove(old);
                    }
                    p.insert(insert, id);
                    insert += 1;
                }
                cfg().sync_taskbar = false;
                config::save_dock();
                self.rebuild();
                self.compute_targets();
                self.animate();
            }
            Drop_::None => {}
        }
    }

    fn tick_anim(&mut self) {
        let mut moving = false;
        for it in &mut self.items {
            let d = it.target - it.scale;
            if d.abs() > 0.002 {
                it.scale += d * 0.38;
                moving = true;
            } else {
                it.scale = it.target;
            }
            if it.bounce != 0 {
                moving = true;
            }
        }
        self.layout();
        surface::render_now(self);
        if !moving {
            unsafe {
                let _ = KillTimer(Some(self.s.hwnd), 1);
            }
            self.animating = false;
        }
    }

    fn animate(&mut self) {
        if !self.animating {
            self.animating = true;
            unsafe {
                SetTimer(Some(self.s.hwnd), 1, 15, None);
            }
        }
    }

    // ------------------------------------------------------------ acciones
    fn click_item(&mut self, i: usize) {
        let it = &mut self.items[i];
        match it.kind {
            Kind::Apps => return crate::launchpad::toggle(),
            Kind::Trash => return run_shell("shell:RecycleBinFolder", ""),
            Kind::Downloads => return run_shell(&downloads(), ""),
            Kind::Sep => return,
            Kind::App => {}
        }
        if it.wins.is_empty() {
            if let Some(a) = apps::find_app(&it.id) {
                apps::launch(a, false);
            } else {
                run_shell(&it.path, "");
            }
            it.bounce = tick();
            self.animate();
            return;
        }
        let fg = unsafe { GetForegroundWindow() };
        if it.wins.contains(&fg) {
            unsafe {
                let _ = ShowWindow(fg, SW_MINIMIZE);
            }
            return;
        }
        // trae al frente todas las ventanas de la app, la mas reciente al final
        for &w in it.wins.iter().rev() {
            activate_window(w);
        }
    }

    fn context_menu(&mut self, i: i32) {
        let mon = monitor_rect();
        let ay = self.s.y + px(self.base() - self.sz() * self.mag() - 8.0);
        let mut v: Vec<M> = Vec::new();
        let c = cfg();
        let it = if i >= 0 { Some(self.items[i as usize].clone()) } else { None };
        let ax;
        match it {
            None | Some(Item { kind: Kind::Sep, .. }) => {
                ax = if i >= 0 { self.s.x + px(self.items[i as usize].x0) } else { (mon.left + mon.right) / 2 - px(90.0) };
                v.push(M::act(t("Ocultar automáticamente", "Automatically hide"), || {
                    cfg().dock_autohide = !cfg().dock_autohide;
                    config::save_dock();
                    if let Some(d) = dk() {
                        d.apply_autohide();
                    }
                }).check(c.dock_autohide));
                v.push(M::act(t("Ocultar al usar apps", "Hide while using apps"), || {
                    cfg().dock_hide_with_apps = !cfg().dock_hide_with_apps;
                    config::save_dock();
                    if let Some(d) = dk() {
                        d.apply_autohide();
                    }
                }).check(c.dock_hide_with_apps));
                v.push(M::act(t("Fondo de vidrio", "Glass background"), || {
                    cfg().dock_background = !cfg().dock_background;
                    config::save_dock();
                    if let Some(d) = dk() {
                        let on = !d.hidden && cfg().dock_background;
                        surface::show(d.bg, on, false);
                        d.s.invalidate();
                    }
                }).check(c.dock_background));
                v.push(M::act(t("Ampliación", "Magnification"), || {
                    cfg().dock_magnify = if cfg().dock_magnify > 1.01 { 1.0 } else { 1.7 };
                    config::save_dock();
                    update(true);
                }).check(c.dock_magnify > 1.01));
                v.push(M::sep());
                v.push(M::act(t("Ajustes del Dock…", "Dock settings…"), crate::settings::open));
            }
            Some(it) => {
                ax = self.s.x + px(it.x0 + it.size / 2.0) - px(90.0);
                match it.kind {
                    Kind::Trash => {
                        v.push(M::act(t("Abrir", "Open"), || run_shell("shell:RecycleBinFolder", "")));
                        let mut e = M::act(t("Vaciar Papelera", "Empty Recycle Bin"), || {
                            unsafe {
                                let _ = SHEmptyRecycleBinW(None, PCWSTR::null(), 0);
                            }
                            if let Some(d) = dk() {
                                d.bin_dirty = true;
                                d.rebuild();
                                d.s.invalidate();
                            }
                        });
                        e.disabled = !self.trash_full;
                        v.push(e);
                    }
                    Kind::Downloads => v.push(M::act(t("Abrir en el Explorador", "Open in File Explorer"), || run_shell(&downloads(), ""))),
                    Kind::Apps => v.push(M::act(t("Abrir Apps", "Open Apps"), crate::launchpad::toggle)),
                    _ => {
                        let fgw = unsafe { GetForegroundWindow() };
                        for &w in &it.wins {
                            let mut title = window_text(w);
                            if title.chars().count() > 60 {
                                title = title.chars().take(58).collect::<String>() + "…";
                            }
                            v.push(M::act(title, move || activate_window(w)).check(w == fgw));
                        }
                        if !it.wins.is_empty() {
                            v.push(M::sep());
                        }
                        let (id, path, exe) = (it.id.clone(), it.path.clone(), it.exe.clone());
                        if !id.is_empty() {
                            let id2 = id.clone();
                            if it.pinned {
                                v.push(M::act(t("Quitar del Dock", "Remove from Dock"), move || pin(&id2, false)));
                            } else {
                                v.push(M::act(t("Mantener en el Dock", "Keep in Dock"), move || pin(&id2, true)));
                            }
                        }
                        if !exe.is_empty() {
                            v.push(M::act(t("Mostrar en el Explorador", "Show in File Explorer"), move || {
                                run_shell("explorer.exe", &format!("/select,\"{exe}\""))
                            }));
                        }
                        v.push(M::sep());
                        let open = move || match apps::find_app(&id) {
                            Some(a) => apps::launch(a, false),
                            None => run_shell(&path, ""),
                        };
                        v.push(M::act(if it.wins.is_empty() { t("Abrir", "Open") } else { t("Nueva ventana", "New window") }, open));
                        if !it.wins.is_empty() {
                            let wins = it.wins.clone();
                            v.push(M::act(t("Salir", "Quit"), move || {
                                for &w in &wins {
                                    unsafe {
                                        let _ = PostMessageW(Some(w), WM_CLOSE, WPARAM(0), LPARAM(0));
                                    }
                                }
                            }));
                        }
                    }
                }
            }
        }
        menu::show(
            v,
            ax,
            ay,
            true,
            Some(Box::new(|| {
                if let Some(d) = dk() {
                    d.s.invalidate();
                }
            })),
        );
    }

    /// Se oculta siempre (autohide) o solo mientras hay una app en uso; en pantalla completa, nunca aparece.
    fn auto_active(&self) -> bool {
        cfg().dock_autohide || (cfg().dock_hide_with_apps && self.app_active)
    }

    fn apply_autohide(&mut self) {
        self.register_appbar(!(cfg().dock_autohide || cfg().dock_hide_with_apps));
        unsafe {
            if self.suppressed {
                let _ = KillTimer(Some(self.s.hwnd), 2);
                self.set_hidden(true);
                return;
            }
            if self.auto_active() {
                SetTimer(Some(self.s.hwnd), 2, 150, None);
            } else {
                let _ = KillTimer(Some(self.s.hwnd), 2);
                self.set_hidden(false);
            }
        }
    }

    fn bring_top(&self) {
        unsafe {
            let fl = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            let _ = SetWindowPos(self.bg.s.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, fl);
            let _ = SetWindowPos(self.s.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, fl);
        }
    }

    fn set_hidden(&mut self, hide: bool) {
        if hide == self.hidden {
            return;
        }
        self.hidden = hide;
        self.slide_from = self.slide;
        self.slide_start = tick();
        if !hide {
            self.slide_step(); // coloca la ventana en su posicion actual antes de mostrarla
            surface::show(self.bg, cfg().dock_background, false);
            let me = self as *mut Dock;
            surface::show(unsafe { &mut *me }, true, false);
            self.bring_top();
        }
        unsafe {
            SetTimer(Some(self.s.hwnd), 3, 15, None);
        }
    }

    /// Al aparecer desacelera (ease-out); al ocultarse acelera (ease-in).
    fn slide_step(&mut self) {
        let t = clamp(tick().wrapping_sub(self.slide_start) as f32 / if self.hidden { 220.0 } else { 280.0 }, 0.0, 1.0);
        let e = if self.hidden { t * t * t } else { 1.0 - (1.0 - t).powi(3) };
        self.slide = lerp(self.slide_from, if self.hidden { 1.0 } else { 0.0 }, e);
        self.s.y = self.base_y + (self.slide * px(self.bg_h() + MARGIN + 14.0) as f32).round() as i32;
        self.layout();
        surface::render_now(self);
        if t >= 1.0 {
            unsafe {
                let _ = KillTimer(Some(self.s.hwnd), 3);
            }
            if self.hidden {
                surface::show(self.bg, false, false);
                surface::show(self, false, false);
            }
        }
    }

    fn register_appbar(&mut self, on: bool) {
        let mut ab = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: self.bg.s.hwnd, ..Default::default() };
        unsafe {
            if on && !self.appbar {
                ab.uCallbackMessage = WM_APP + 51;
                SHAppBarMessage(ABM_NEW, &mut ab);
                let mon = monitor_rect();
                let h = px(self.bg_h() + MARGIN * 2.0);
                ab.uEdge = ABE_BOTTOM;
                ab.rc = RECT { left: mon.left, top: mon.bottom - h, right: mon.right, bottom: mon.bottom };
                SHAppBarMessage(ABM_QUERYPOS, &mut ab);
                ab.rc.top = ab.rc.bottom - h;
                SHAppBarMessage(ABM_SETPOS, &mut ab);
                self.appbar = true;
            } else if !on && self.appbar {
                SHAppBarMessage(ABM_REMOVE, &mut ab);
                self.appbar = false;
            }
        }
    }

    fn autohide_tick(&mut self) {
        let mut p = POINT::default();
        let mut br = RECT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
            let _ = GetWindowRect(self.bg.s.hwnd, &mut br);
        }
        let mon = monitor_rect();
        // el raton debe quedarse un momento en el borde (no salta al usar el borde inferior de una ventana)
        let at_edge = p.y >= mon.bottom - 2 && p.x >= mon.left && p.x < mon.right;
        if !at_edge {
            self.edge_since = 0;
        } else if self.edge_since == 0 {
            self.edge_since = tick();
        }
        let near = at_edge && (tick().wrapping_sub(self.edge_since) >= 300 || self.drop_mode != Drop_::None);
        let over = !self.hidden && p.y >= br.top - px(self.sz() * (self.mag() - 1.0) + 10.0) && p.x >= br.left && p.x <= br.right;
        let captured = unsafe { GetCapture() } == self.s.hwnd;
        if self.hidden && near {
            self.set_hidden(false);
        } else if !self.hidden && !over && !menu::open() && !captured && self.drop_mode == Drop_::None {
            self.set_hidden(true);
        }
    }

    fn bubble(&self, rt: &Rt, msg: &str, cx: f32, ty: f32) {
        let f = font(13.0, W_NORMAL);
        let tw = text_width(msg, &f) + 22.0;
        let pr = rect(cx - tw / 2.0, ty, cx + tw / 2.0, ty + 26.0);
        draw_shadow(rt, pr, 8.0, 6.0, 0.18);
        fill_round(rt, pr, 8.0, th().pill);
        stroke_round(rt, pr, 8.0, th().sep, 0.7);
        draw_text(rt, msg, &f, pr, th().text, Align::Center);
    }
}

/// Icono de la cuadricula de apps: squircle con degradado y 9 puntos.
pub fn draw_apps_icon(rt: &Rt, r: RectF, a: f32, pressed: bool) {
    let s = r.right - r.left;
    let rad = s * 0.225;
    if let Some(lg) = linear_brush(rt, pt(r.left, r.top), pt(r.right, r.bottom), &[(0.0, rgba(94, 92, 230, a)), (1.0, rgba(48, 176, 199, a))]) {
        unsafe { rt.FillRoundedRectangle(&rr(r, rad), &lg) };
    }
    stroke_round(rt, rect(r.left + 0.4, r.top + 0.4, r.right - 0.4, r.bottom - 0.4), rad, rgba(255, 255, 255, 0.25 * a), 0.8);
    let d = s * 0.2;
    let cx = (r.left + r.right) / 2.0;
    let cy = (r.top + r.bottom) / 2.0;
    for yy in -1..=1 {
        for xx in -1..=1 {
            fill_round(
                rt,
                rect(cx + xx as f32 * d - s * 0.07, cy + yy as f32 * d - s * 0.07, cx + xx as f32 * d + s * 0.07, cy + yy as f32 * d + s * 0.07),
                s * 0.025,
                rgba(255, 255, 255, 0.92 * a),
            );
        }
    }
    if pressed {
        fill_round(rt, r, rad, rgba(0, 0, 0, 0.3));
    }
}

impl View for Dock {
    fn surf(&mut self) -> &mut Surface {
        &mut self.s
    }
    fn paint(&mut self, rt: &Rt) {
        if self.items.is_empty() {
            return;
        }
        let hd = self.s.hd();
        let (left, right) = (self.items[0].x0 - PAD, self.items.last().map(|l| l.x0 + l.size + PAD).unwrap_or(0.0));
        let bg_top = hd - MARGIN - self.bg_h();
        let max_s = self.items.iter().map(|i| i.size).fold(0.0, f32::max);
        // zona "clicable" casi transparente: evita que el raton atraviese los huecos entre iconos
        fill_rect(rt, rect(left, bg_top.min(self.base() - max_s - 4.0), right, hd - MARGIN + 2.0), rgba(0, 0, 0, 1.0 / 255.0));
        let bgon = cfg().dock_background;
        let dark = th().dark;
        if bgon {
            let rad = self.bg_h() * 0.36;
            let b = rect(left, bg_top, right, hd - MARGIN);
            draw_shadow(rt, b, rad, 14.0, 0.30);
            stroke_round(rt, rect(b.left + 0.5, b.top + 0.5, b.right - 0.5, b.bottom - 0.5), rad, if dark { rgba(255, 255, 255, 0.28) } else { rgba(255, 255, 255, 0.75) }, 1.0);
            stroke_round(rt, rect(b.left - 0.5, b.top - 0.5, b.right + 0.5, b.bottom + 0.5), rad + 1.0, rgba(0, 0, 0, if dark { 0.45 } else { 0.12 }), 1.0);
        }
        let now = tick();
        let s = self.sz();
        let base = self.base();
        for i in 0..self.items.len() {
            if self.dragging && i as i32 == self.press {
                continue;
            }
            let it = &mut self.items[i];
            if it.kind == Kind::Sep {
                let cx = it.x0 + it.size / 2.0;
                if !bgon {
                    fill_rect(rt, rect(cx - 1.5, bg_top + 9.0, cx + 1.5, hd - MARGIN - 9.0), rgba(0, 0, 0, 0.18));
                }
                fill_rect(rt, rect(cx - 0.5, bg_top + 10.0, cx + 0.5, hd - MARGIN - 10.0), if bgon { th().sep } else { rgba(255, 255, 255, 0.55) });
                continue;
            }
            let mut lift = 0.0;
            if it.bounce != 0 {
                let tt = now.wrapping_sub(it.bounce) as f32 / 1000.0;
                if tt > 2.4 || (!it.wins.is_empty() && tt > 0.7) {
                    it.bounce = 0;
                } else {
                    lift = (tt * std::f32::consts::PI * 1.4).sin().abs() * s * 0.45;
                }
            }
            let it = self.items[i].clone();
            let r = rect(it.x0, base - it.size - lift, it.x0 + it.size, base - lift);
            self.draw_item(rt, &it, r, 1.0, i as i32 == self.press && !self.dragging);
            if !it.wins.is_empty() {
                let cx = it.x0 + it.size / 2.0;
                let cy = hd - MARGIN - 3.5;
                if bgon {
                    fill_ellipse(rt, cx, cy, 2.0, 2.0, if dark { rgba(255, 255, 255, 0.8) } else { rgba(0, 0, 0, 0.7) });
                } else {
                    // sin panel: punto blanco con borde oscuro, visible sobre cualquier fondo
                    fill_ellipse(rt, cx, cy, 3.0, 3.0, rgba(0, 0, 0, 0.35));
                    fill_ellipse(rt, cx, cy, 2.0, 2.0, rgba(255, 255, 255, 0.95));
                }
            }
        }
        if self.dragging && self.press >= 0 {
            let it = self.items[self.press as usize].clone();
            let ss = s * 1.1;
            let removing = self.drag_y < bg_top - 60.0;
            let (dx, dy) = (self.drag_x, self.drag_y);
            self.draw_item(rt, &it, rect(dx - ss / 2.0, dy - ss / 2.0, dx + ss / 2.0, dy + ss / 2.0), if removing { 0.55 } else { 1.0 }, false);
            if removing {
                draw_text(rt, t("Quitar", "Remove"), &font(12.0, W_SEMI), rect(dx - 40.0, dy + ss / 2.0, dx + 40.0, dy + ss / 2.0 + 18.0), th().text, Align::Center);
            }
        }
        // archivos arrastrados encima: resalta el destino y dice que pasara al soltar
        if self.drop_mode != Drop_::None {
            let ty = base - s * self.mag() - 36.0;
            if self.drop_mode == Drop_::Pin {
                let cx = self.insert_x();
                fill_rect(rt, rect(cx - 1.5, base - s - 4.0, cx + 1.5, base + 2.0), rgba(255, 255, 255, 0.95));
                self.bubble(rt, t("Añadir al Dock", "Add to Dock"), cx, ty);
            } else if self.hover >= 0 {
                let it = &self.items[self.hover as usize];
                let r = rect(it.x0 - 3.0, base - it.size - 3.0, it.x0 + it.size + 3.0, base + 3.0);
                fill_round(rt, r, it.size * 0.26, rgba(255, 255, 255, 0.28));
                stroke_round(rt, r, it.size * 0.26, rgba(255, 255, 255, 0.8), 1.2);
                let msg = match self.drop_mode {
                    Drop_::Trash => t("Mover a la Papelera", "Move to Recycle Bin").to_string(),
                    Drop_::Downloads if self.drop_copy => t("Copiar a Descargas", "Copy to Downloads").to_string(),
                    Drop_::Downloads => t("Mover a Descargas", "Move to Downloads").to_string(),
                    _ => format!("{} {}", t("Abrir con", "Open with"), it.name),
                };
                self.bubble(rt, &msg, it.x0 + it.size / 2.0, ty);
            }
        } else if self.hover >= 0 && !self.dragging && self.press < 0 && !menu::open() {
            // etiqueta con el nombre sobre el icono
            let it = &self.items[self.hover as usize];
            if it.kind != Kind::Sep {
                self.bubble(rt, &it.name, it.x0 + it.size / 2.0, base - it.size - 36.0);
            }
        }
    }

    fn handle(&mut self, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match m {
            WM_MOUSEACTIVATE => Some(LRESULT(MA_NOACTIVATE as isize)),
            WM_MOUSEMOVE => {
                let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.s.hwnd, dwHoverTime: 0 };
                unsafe {
                    let _ = TrackMouseEvent(&mut tme);
                }
                self.mx = dip(x_lparam(lp));
                self.my = dip(y_lparam(lp));
                if self.press >= 0 && (wp.0 & 1) != 0 {
                    let mut p = POINT::default();
                    unsafe {
                        let _ = GetCursorPos(&mut p);
                    }
                    let pi = self.press as usize;
                    if !self.dragging
                        && ((p.x - self.press_pt.x).abs() > px(6.0) || (p.y - self.press_pt.y).abs() > px(6.0))
                        && self.items[pi].kind == Kind::App
                        && self.items[pi].pinned
                    {
                        self.dragging = true;
                    }
                    if self.dragging {
                        self.drag_x = self.mx;
                        self.drag_y = self.my;
                        let over = self.hit_item(self.mx);
                        if over >= 0 && over != self.press && self.items[over as usize].kind == Kind::App && self.items[over as usize].pinned {
                            self.items.swap(over as usize, pi);
                            self.press = over;
                        }
                    }
                }
                self.hover = self.hit_item(self.mx);
                self.compute_targets();
                self.animate();
                Some(LRESULT(0))
            }
            WM_MOUSELEAVE => {
                if unsafe { GetCapture() } == self.s.hwnd {
                    return Some(LRESULT(0));
                }
                self.mx = -1.0;
                self.hover = -1;
                self.compute_targets();
                self.animate();
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                menu::close();
                self.press = self.hit_item(dip(x_lparam(lp)));
                unsafe {
                    let _ = GetCursorPos(&mut self.press_pt);
                    SetCapture(self.s.hwnd);
                }
                self.dragging = false;
                self.s.invalidate();
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                unsafe {
                    let _ = ReleaseCapture();
                }
                let i = self.press;
                self.press = -1;
                if i < 0 {
                    return Some(LRESULT(0));
                }
                if self.dragging {
                    self.dragging = false;
                    let bg_top = self.s.hd() - MARGIN - self.bg_h();
                    if self.my < bg_top - 60.0 {
                        let id = self.items[i as usize].id.clone();
                        pin(&id, false);
                    } else {
                        cfg().pinned = self.items.iter().filter(|it| it.kind == Kind::App && it.pinned).map(|it| it.id.clone()).collect();
                        cfg().sync_taskbar = false;
                        config::save_dock();
                    }
                    self.rebuild();
                    self.compute_targets();
                    self.animate();
                    return Some(LRESULT(0));
                }
                if self.hit_item(dip(x_lparam(lp))) == i {
                    self.click_item(i as usize);
                }
                self.s.invalidate();
                Some(LRESULT(0))
            }
            WM_RBUTTONUP => {
                let i = self.hit_item(dip(x_lparam(lp)));
                self.context_menu(i);
                Some(LRESULT(0))
            }
            WM_TIMER => {
                match wp.0 {
                    1 => self.tick_anim(),
                    2 => self.autohide_tick(),
                    3 => self.slide_step(),
                    _ => {}
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

// ---------------------------------------------------------------- arrastrar y soltar
#[implement(IDropTarget)]
struct DockDrop;

fn dropped_files(d: Option<&IDataObject>) -> Vec<String> {
    let mut out = Vec::new();
    let Some(d) = d else { return out };
    let fe = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
    unsafe {
        let Ok(mut sm) = d.GetData(&fe) else { return out };
        let hd = HDROP(sm.u.hGlobal.0);
        let n = DragQueryFileW(hd, 0xFFFF_FFFF, None);
        for i in 0..n {
            let mut b = vec![0u16; 1024];
            let k = DragQueryFileW(hd, i, Some(&mut b));
            if k > 0 {
                out.push(String::from_utf16_lossy(&b[..k as usize]));
            }
        }
        ReleaseStgMedium(&mut sm);
    }
    out
}

impl IDropTarget_Impl for DockDrop_Impl {
    fn DragEnter(&self, obj: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, eff: *mut DROPEFFECT) -> windows::core::Result<()> {
        let Some(d) = dk() else { return Ok(()) };
        d.drop_files = dropped_files(obj.as_ref());
        d.drop_apps = !d.drop_files.is_empty() && d.drop_files.iter().all(|f| is_app_file(f));
        unsafe {
            *eff = if d.drop_files.is_empty() { DROPEFFECT_NONE } else { DROPEFFECT(d.drop_eval(*pt, keys).0 & (*eff).0) };
        }
        Ok(())
    }
    fn DragOver(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, eff: *mut DROPEFFECT) -> windows::core::Result<()> {
        let Some(d) = dk() else { return Ok(()) };
        unsafe {
            *eff = if d.drop_files.is_empty() { DROPEFFECT_NONE } else { DROPEFFECT(d.drop_eval(*pt, keys).0 & (*eff).0) };
        }
        Ok(())
    }
    fn DragLeave(&self) -> windows::core::Result<()> {
        if let Some(d) = dk() {
            d.drop_files.clear();
            d.drop_end();
        }
        Ok(())
    }
    fn Drop(&self, _: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, eff: *mut DROPEFFECT) -> windows::core::Result<()> {
        let Some(d) = dk() else { return Ok(()) };
        unsafe {
            *eff = if d.drop_files.is_empty() { DROPEFFECT_NONE } else { DROPEFFECT(d.drop_eval(*pt, keys).0 & (*eff).0) };
            if *eff != DROPEFFECT_NONE {
                let (mode, target, insert, copy) = (d.drop_mode, d.hover, d.insert_index(), d.drop_copy);
                let files = std::mem::take(&mut d.drop_files);
                // se aplaza: el origen del arrastre sigue bloqueado dentro de DoDragDrop
                crate::shell::ui_call(move || {
                    if let Some(d) = dk() {
                        d.drop_apply(mode, target, insert, files, copy);
                    }
                });
            }
        }
        d.drop_files.clear();
        d.drop_end();
        Ok(())
    }
}

// ---------------------------------------------------------------- API
fn default_pins() -> Vec<String> {
    let wanted = [
        "Explorador de archivos",
        "File Explorer",
        "Google Chrome",
        "Microsoft Edge",
        "Firefox",
        "Brave",
        "Spotify",
        "Discord",
        "WhatsApp",
        "Steam",
        "Visual Studio Code",
        "Terminal",
        "Bloc de notas",
        "Notepad",
        "Calculadora",
        "Calculator",
        "Microsoft Store",
        "Configuración",
        "Settings",
    ];
    let mut out: Vec<String> = Vec::new();
    for w in wanted {
        if let Some(a) = apps::apps().iter().find(|a| a.name.eq_ignore_ascii_case(w)) {
            if !out.contains(&a.id) {
                out.push(a.id.clone());
            }
        }
    }
    out
}

pub fn create() {
    if !cfg().dock {
        return;
    }
    let bg: &'static mut Bg = Box::leak(Box::default());
    let bgp = bg as *mut Bg;
    surface::create(unsafe { &mut *bgp }, WS_EX_TOPMOST | WS_EX_NOACTIVATE, false, true);
    let d: &'static mut Dock = Box::leak(Box::new(Dock {
        s: Surface::default(),
        bg,
        items: Vec::new(),
        mx: -1.0,
        my: -1.0,
        hover: -1,
        press: -1,
        dragging: false,
        hidden: false,
        press_pt: POINT::default(),
        drag_x: 0.0,
        drag_y: 0.0,
        animating: false,
        appbar: false,
        trash_full: false,
        bin_dirty: false,
        bin_at: 0,
        sig: String::new(),
        app_active: false,
        suppressed: false,
        slide: 0.0,
        slide_from: 0.0,
        slide_start: 0,
        base_y: 0,
        edge_since: 0,
        synced: false,
        drop_mode: Drop_::None,
        drop_copy: false,
        drop_apps: false,
        drop_files: Vec::new(),
    }));
    let dp = d as *mut Dock;
    surface::create(unsafe { &mut *dp }, WS_EX_TOPMOST | WS_EX_NOACTIVATE, true, false);
    d.bg.s.radius = d.bg_h() * 0.36;
    let mon = monitor_rect();
    let fh = px(d.bg_h() + MARGIN + d.sz() * (d.mag() - 1.0) + 48.0);
    d.s.x = mon.left;
    d.s.w = mon.right - mon.left;
    d.s.h = fh;
    d.s.y = mon.bottom - fh;
    d.base_y = d.s.y;
    let target: IDropTarget = DockDrop.into();
    unsafe {
        let _ = RegisterDragDrop(d.s.hwnd, &target); // papelera, Descargas, abrir con una app o anclar programas
    }
    std::mem::forget(target);
    *DOCK.get() = Some(d);
}

pub fn update(relayout: bool) {
    if !*apps::READY.get() {
        return;
    }
    let Some(d) = dk() else { return };
    if !d.synced {
        // una vez por sesion: copiar los anclados de la barra de tareas de Windows
        d.synced = true;
        if cfg().sync_taskbar {
            let pins = apps::taskbar_pins();
            if !pins.is_empty() {
                cfg().pinned = pins;
                config::save_dock();
            }
        }
    }
    if cfg().pinned.len() == 1 && cfg().pinned[0] == "*default*" {
        cfg().pinned = default_pins();
        config::save_dock();
    }
    let first = !d.s.visible() && !d.hidden;
    if relayout && !d.dragging {
        d.rebuild();
    }
    // el mantenimiento periodico casi nunca cambia nada: sin cambios no se vuelve a dibujar
    let mut sig = String::new();
    for it in &d.items {
        sig += &format!("{:?}{}|{}|{}{};", it.kind, it.id, it.path, it.wins.len(), if it.pinned { "p" } else { "" });
    }
    sig += if d.trash_full { "T" } else { "t" };
    d.bg.s.radius = d.bg_h() * 0.36;
    d.compute_targets();
    d.layout();
    if relayout && !first && sig == d.sig && !d.animating {
        return;
    }
    d.sig = sig;
    d.s.invalidate();
    d.bg.s.invalidate();
    if first {
        surface::show(d.bg, cfg().dock_background, false);
        let dp = d as *mut Dock;
        surface::show(unsafe { &mut *dp }, true, false);
        d.bring_top();
        d.apply_autohide();
    }
}

/// Pantalla completa: el dock no aparece.
pub fn show(on: bool) {
    if !*apps::READY.get() {
        return;
    }
    if let Some(d) = dk() {
        d.suppressed = !on;
        d.apply_autohide();
    }
}

pub fn set_app_active(active: bool) {
    let Some(d) = dk() else { return };
    if d.app_active == active {
        return;
    }
    d.app_active = active;
    if *apps::READY.get() && (d.s.visible() || d.hidden) {
        d.apply_autohide();
    }
}

pub fn pin(id: &str, on: bool) {
    let p = &mut cfg().pinned;
    let pos = p.iter().position(|x| x == id);
    match (on, pos) {
        (true, None) => p.push(id.to_string()),
        (false, Some(i)) => {
            p.remove(i);
        }
        _ => {}
    }
    cfg().sync_taskbar = false; // el usuario personalizo el dock: ya no se copia la barra de tareas
    config::save_dock();
    update(true);
}

pub fn is_pinned(id: &str) -> bool {
    cfg().pinned.iter().any(|x| x == id)
}

pub fn destroy() {
    if let Some(d) = dk() {
        d.register_appbar(false);
    }
}
