// Actualizaciones: consulta la ultima version publicada en GitHub (Releases) y, si es mas nueva,
// muestra una ventana con la version y las novedades. "Actualizar" descarga el .exe del release,
// reemplaza el actual (un exe en uso se puede renombrar, no borrar) y reinicia GlassShell.
use crate::config::{self, cfg, ini_int, ini_set, ini_str};
use crate::gfx::*;
use crate::i18n::t;
use crate::shell;
use crate::surface::{self, Surface, View};
use crate::util::*;
use serde_json::Value;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::*;

pub const REPO: &str = "Zargch/glassshell";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Default)]
pub struct Release {
    pub version: String, // sin la "v"
    pub name: String,
    pub notes: String,
    pub url: String,       // pagina del release
    pub asset: String,     // descarga del .exe
    pub asset_size: u64,
    pub date: String,
}

fn parse_ver(s: &str) -> (u32, u32, u32) {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let core = s.split(['-', '+']).next().unwrap_or("");
    let mut it = core.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
    (it.next().unwrap_or(0), it.next().unwrap_or(0), it.next().unwrap_or(0))
}
pub fn is_newer(remote: &str, local: &str) -> bool {
    parse_ver(remote) > parse_ver(local)
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Lee el ultimo release (bloquea: llamar desde un hilo).
fn fetch_latest() -> Result<Release, String> {
    // GLASSSHELL_UPDATE_REPO=usuario/repo permite probar con otro repositorio (o un fork)
    let repo = std::env::var("GLASSSHELL_UPDATE_REPO").unwrap_or_else(|_| REPO.to_string());
    let (code, body) = http_get_status("api.github.com", &format!("/repos/{repo}/releases/latest"));
    if code == 404 {
        return Err(t("Todavía no hay versiones publicadas.", "No releases published yet.").into());
    }
    if body.is_empty() {
        return Err(t("No se pudo conectar con GitHub.", "Couldn't reach GitHub.").into());
    }
    let j: Value = serde_json::from_slice(&body).map_err(|_| t("Respuesta no válida de GitHub.", "Invalid response from GitHub.").to_string())?;
    let tag = j["tag_name"].as_str().unwrap_or("").to_string();
    if tag.is_empty() {
        return Err(t("Todavía no hay versiones publicadas.", "No releases published yet.").into());
    }
    let mut r = Release {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        name: j["name"].as_str().unwrap_or(&tag).to_string(),
        notes: j["body"].as_str().unwrap_or("").replace("\r\n", "\n"),
        url: j["html_url"].as_str().unwrap_or("").to_string(),
        date: j["published_at"].as_str().unwrap_or("").get(..10).unwrap_or("").to_string(),
        ..Default::default()
    };
    // el ejecutable: "GlassShell.exe" (o el primer .exe si se llama distinto)
    let assets = j["assets"].as_array().cloned().unwrap_or_default();
    let pick = assets
        .iter()
        .find(|a| a["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case("GlassShell.exe")))
        .or_else(|| assets.iter().find(|a| a["name"].as_str().is_some_and(|n| ends_with_ci(n, ".exe"))));
    if let Some(a) = pick {
        r.asset = a["browser_download_url"].as_str().unwrap_or("").to_string();
        r.asset_size = a["size"].as_u64().unwrap_or(0);
    }
    Ok(r)
}

static CHECKING: AtomicBool = AtomicBool::new(false);

/// Busca actualizaciones. Automatica: como mucho una vez al dia y respeta "saltar esta version".
pub fn check(manual: bool) {
    // aviso tras actualizar (lo deja `finish`)
    let updated = ini_str("Update", "updated", "");
    if !updated.is_empty() {
        ini_set("Update", "updated", "");
        if updated == VERSION {
            shell::balloon(&format!("{} {VERSION}", t("GlassShell se actualizó a la versión", "GlassShell was updated to version")));
        }
    }
    if !manual {
        if !cfg().check_updates {
            return;
        }
        let last = ini_int("State", "last_update_check", 0) as i64;
        if now_secs() - last < 20 * 3600 {
            return;
        }
    }
    if CHECKING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        let r = fetch_latest();
        CHECKING.store(false, Ordering::SeqCst);
        shell::ui_call(move || {
            ini_set("State", "last_update_check", &(now_secs() as i32).to_string());
            match r {
                Ok(rel) if is_newer(&rel.version, VERSION) => {
                    if manual || rel.version != cfg().skip_version {
                        open_window(rel);
                    }
                }
                Ok(_) => {
                    if manual {
                        info_box(&format!("{} ({VERSION}).", t("Ya tienes la última versión", "You're on the latest version")));
                    }
                }
                Err(e) => {
                    if manual {
                        info_box(&e);
                    }
                }
            }
        });
    });
}

fn info_box(text: &str) {
    let tx = windows::core::HSTRING::from(text);
    unsafe {
        MessageBoxW(None, &tx, windows::core::w!("GlassShell"), MB_OK | MB_ICONINFORMATION | MB_TOPMOST | MB_SETFOREGROUND);
    }
}

/// Lo llama la version nueva al arrancar (`--finish-update <exe viejo>`): borra el exe anterior
/// cuando la version vieja termine de cerrarse.
pub fn finish(old: &str) {
    ini_set("Update", "updated", VERSION);
    let old = old.to_string();
    if old.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        for _ in 0..60 {
            if std::fs::remove_file(&old).is_ok() || !std::path::Path::new(&old).exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    });
}

// ---------------------------------------------------------------- descarga e instalacion
fn install(rel: Release) {
    std::thread::spawn(move || {
        let res: Result<(), String> = (|| {
            if rel.asset.is_empty() {
                return Err(t("Este release no incluye GlassShell.exe.", "This release has no GlassShell.exe.").into());
            }
            let data = http_get_url(&rel.asset);
            if data.len() < 1024 || &data[..2] != b"MZ" || (rel.asset_size > 0 && data.len() as u64 != rel.asset_size) {
                return Err(t("La descarga falló o está incompleta.", "The download failed or is incomplete.").into());
            }
            let exe = exe_path();
            let new = format!("{exe}.new");
            let old = format!("{exe}.old");
            std::fs::write(&new, &data).map_err(|e| format!("{} ({e})", t("No se pudo guardar la descarga", "Couldn't save the download")))?;
            let _ = std::fs::remove_file(&old);
            // un exe en uso no se puede borrar, pero si renombrar
            std::fs::rename(&exe, &old).map_err(|e| {
                let _ = std::fs::remove_file(&new);
                format!("{} ({e})", t("No se pudo reemplazar el programa", "Couldn't replace the program"))
            })?;
            if let Err(e) = std::fs::rename(&new, &exe) {
                let _ = std::fs::rename(&old, &exe);
                return Err(format!("{} ({e})", t("No se pudo instalar la versión nueva", "Couldn't install the new version")));
            }
            Ok(())
        })();
        shell::ui_call(move || match res {
            Ok(()) => {
                let exe = exe_path();
                shell::cleanup();
                run_shell(&exe, &format!("--finish-update \"{exe}.old\""));
                std::process::exit(0);
            }
            Err(e) => {
                if let Some(w) = win() {
                    w.busy = false;
                    w.error = e;
                    w.s.invalidate();
                }
            }
        });
    });
}

// ---------------------------------------------------------------- ventana
struct Btn {
    r: RectF,
    f: Rc<dyn Fn()>,
}

#[derive(Default)]
struct Win {
    s: Surface,
    rel: Release,
    btns: Vec<Btn>,
    hot: i32,
    scroll: f32,
    content_h: f32,
    busy: bool,
    error: String,
}
static WIN: Ui<Option<&'static mut Win>> = Ui::new(None);
fn win() -> Option<&'static mut Win> {
    WIN.get().as_deref_mut().map(|d| unsafe { &mut *(d as *mut Win) })
}

const WW: f32 = 560.0;
const WH: f32 = 470.0;
const NOTES_TOP: f32 = 112.0;
const NOTES_BOTTOM: f32 = WH - 76.0;

/// Altura de un texto con ajuste de linea.
fn text_height(s: &str, f: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat, width: f32) -> f32 {
    use windows::Win32::Graphics::DirectWrite::*;
    let tx = w16(s);
    unsafe {
        let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
        let h = match gfx().dw.CreateTextLayout(&tx, f, width, 10000.0) {
            Ok(l) => {
                let mut m = DWRITE_TEXT_METRICS::default();
                let _ = l.GetMetrics(&mut m);
                m.height
            }
            Err(_) => 18.0,
        };
        let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        h
    }
}

/// "[texto](url)" -> "texto" (y "![img](url)" se quita).
fn strip_links(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(open) = rest.find('[') {
        let Some(close) = rest[open..].find("](").map(|i| open + i) else { break };
        let Some(end) = rest[close..].find(')').map(|i| close + i) else { break };
        let img = open > 0 && rest[..open].ends_with('!');
        out.push_str(&rest[..if img { open - 1 } else { open }]);
        if !img {
            out.push_str(&rest[open + 1..close]);
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Markdown simple de GitHub -> lineas (texto, titulo?, vineta?).
fn notes_lines(md: &str) -> Vec<(String, bool, bool)> {
    let mut out = Vec::new();
    for raw in md.lines() {
        let l = raw.trim_end();
        if l.trim().is_empty() {
            out.push((String::new(), false, false));
            continue;
        }
        let clean = |s: &str| strip_links(s).replace("**", "").replace("__", "").replace('`', "");
        let tl = l.trim_start();
        if let Some(h) = tl.strip_prefix('#') {
            out.push((clean(h.trim_start_matches('#').trim()), true, false));
        } else if let Some(b) = tl.strip_prefix("- ").or_else(|| tl.strip_prefix("* ")) {
            out.push((clean(b), false, true));
        } else {
            out.push((clean(tl), false, false));
        }
    }
    while out.last().is_some_and(|l| l.0.is_empty()) {
        out.pop();
    }
    out
}

impl Win {
    fn add(&mut self, r: RectF, f: impl Fn() + 'static) {
        self.btns.push(Btn { r, f: Rc::new(f) });
    }
    fn button(&mut self, rt: &Rt, r: RectF, text: &str, primary: bool, f: impl Fn() + 'static) {
        let t_ = th();
        let hot = self.hot == self.btns.len() as i32;
        let bg = if primary { with_a(t_.accent, if hot { 0.85 } else { 1.0 }) } else if hot { with_a(t_.text, 0.14) } else { with_a(t_.text, 0.08) };
        fill_round(rt, r, 8.0, bg);
        draw_text(rt, text, &font(13.0, W_SEMI), r, if primary { rgba(255, 255, 255, 1.0) } else { t_.text }, Align::Center);
        self.add(r, f);
    }
    fn close(&mut self) {
        surface::show(self, false, false);
    }
}

impl View for Win {
    fn surf(&mut self) -> &mut Surface {
        &mut self.s
    }
    fn paint(&mut self, rt: &Rt) {
        self.btns.clear();
        let t_ = th();
        let (wd, hd) = (self.s.wd(), self.s.hd());
        draw_glass(rt, rect(0.0, 0.0, wd, hd), self.s.radius, 0.25);
        // cabecera
        draw_logo(rt, rect(24.0, 22.0, 56.0, 54.0), t_.accent);
        draw_text(rt, t("Hay una nueva versión de GlassShell", "A new version of GlassShell is available"), &font(17.0, W_SEMI), rect(70.0, 18.0, wd - 24.0, 42.0), t_.text, Align::Left);
        let sub = format!(
            "{} {VERSION}  →  {} {}{}",
            t("Tienes la", "You have"),
            t("nueva", "new"),
            self.rel.version,
            if self.rel.date.is_empty() { String::new() } else { format!("  ·  {}", self.rel.date) }
        );
        draw_text(rt, &sub, &font(13.0, W_NORMAL), rect(70.0, 42.0, wd - 24.0, 62.0), t_.text_dim, Align::Left);
        draw_text(rt, t("Qué cambia:", "What's new:"), &font(13.0, W_SEMI), rect(24.0, 80.0, wd - 24.0, 102.0), t_.text, Align::Left);

        // novedades (con desplazamiento)
        let box_ = rect(20.0, NOTES_TOP - 4.0, wd - 20.0, NOTES_BOTTOM);
        fill_round(rt, box_, 10.0, with_a(t_.text, 0.05));
        push_round_clip(rt, box_, 10.0);
        let fb = font(13.0, W_NORMAL);
        let fh = font(14.0, W_SEMI);
        let (x0, width) = (36.0, wd - 72.0);
        let mut y = NOTES_TOP + 6.0 - self.scroll;
        let lines = notes_lines(&self.rel.notes);
        if lines.is_empty() {
            draw_text(rt, t("(Sin notas para esta versión)", "(No notes for this version)"), &fb, rect(x0, y, x0 + width, y + 20.0), t_.text_dim, Align::Left);
        }
        for (text, head, bullet) in &lines {
            if text.is_empty() {
                y += 8.0;
                continue;
            }
            let (f, indent) = if *head { (&fh, 0.0) } else if *bullet { (&fb, 16.0) } else { (&fb, 0.0) };
            let h = text_height(text, f, width - indent);
            if *bullet {
                fill_ellipse(rt, x0 + 5.0, y + 9.0, 2.2, 2.2, t_.text_dim);
            }
            if *head {
                y += 4.0;
            }
            draw_text_wrap(rt, text, f, rect(x0 + indent, y, x0 + width, y + h + 2.0), t_.text);
            y += h + if *head { 4.0 } else { 3.0 };
        }
        self.content_h = y + self.scroll - NOTES_TOP;
        pop_clip(rt);
        let view_h = NOTES_BOTTOM - NOTES_TOP;
        if self.content_h > view_h {
            // barra de desplazamiento
            let track = view_h - 12.0;
            let th_ = (track * view_h / self.content_h).max(24.0);
            let ty = NOTES_TOP + 2.0 + (track - th_) * (self.scroll / (self.content_h - view_h));
            fill_round(rt, rect(wd - 28.0, ty, wd - 24.0, ty + th_), 2.0, with_a(t_.text, 0.3));
        }

        // pie
        let by = hd - 56.0;
        if !self.error.is_empty() {
            draw_text(rt, &self.error, &font(12.0, W_NORMAL), rect(24.0, by - 18.0, wd - 24.0, by - 2.0), rgba(255, 69, 58, 1.0), Align::Left);
        }
        if self.busy {
            draw_text(rt, t("Descargando e instalando…", "Downloading and installing…"), &font(13.0, W_SEMI), rect(24.0, by, wd - 24.0, by + 34.0), t_.text, Align::Left);
            return;
        }
        let url = self.rel.url.clone();
        self.button(rt, rect(20.0, by, 140.0, by + 34.0), t("Ver en GitHub", "View on GitHub"), false, move || run_shell(&url, ""));
        let ver = self.rel.version.clone();
        self.button(rt, rect(wd - 412.0, by, wd - 282.0, by + 34.0), t("Saltar versión", "Skip version"), false, move || {
            cfg().skip_version = ver.clone();
            config::save();
            if let Some(w) = win() {
                w.close();
            }
        });
        self.button(rt, rect(wd - 274.0, by, wd - 164.0, by + 34.0), t("Más tarde", "Later"), false, || {
            if let Some(w) = win() {
                w.close();
            }
        });
        self.button(rt, rect(wd - 156.0, by, wd - 20.0, by + 34.0), t("Actualizar", "Update now"), true, || {
            if let Some(w) = win() {
                w.busy = true;
                w.error.clear();
                w.s.invalidate();
                install(w.rel.clone());
            }
        });
    }

    fn handle(&mut self, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let (mx, my) = (dip(x_lparam(lp)), dip(y_lparam(lp)));
        match m {
            WM_MOUSEMOVE => {
                let h = self.btns.iter().position(|b| inside(&b.r, mx, my)).map(|i| i as i32).unwrap_or(-1);
                if h != self.hot {
                    self.hot = h;
                    self.s.invalidate();
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                if let Some(b) = self.btns.iter().find(|b| inside(&b.r, mx, my)) {
                    let f = b.f.clone();
                    f();
                    return Some(LRESULT(0));
                }
                // arrastrar la ventana desde la cabecera
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN if my < 76.0 => unsafe {
                let _ = ReleaseCapture();
                SendMessageW(self.s.hwnd, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(LPARAM(0)));
                Some(LRESULT(0))
            },
            WM_MOUSEWHEEL => {
                let d = ((wp.0 >> 16) & 0xFFFF) as i16 as f32;
                let max = (self.content_h - (NOTES_BOTTOM - NOTES_TOP)).max(0.0);
                self.scroll = clamp(self.scroll - d / 120.0 * 40.0, 0.0, max);
                self.s.invalidate();
                Some(LRESULT(0))
            }
            WM_KEYDOWN if wp.0 as u16 == VK_ESCAPE.0 => {
                self.close();
                Some(LRESULT(0))
            }
            WM_WINDOWPOSCHANGED => {
                // se movio arrastrando: guardar la posicion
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

fn open_window(rel: Release) {
    if win().is_none() {
        let w: &'static mut Win = Box::leak(Box::new(Win { hot: -1, ..Default::default() }));
        w.s.radius = 8.0;
        w.s.dwm_round = true;
        let p = w as *mut Win;
        surface::create(unsafe { &mut *p }, WS_EX_TOPMOST, false, true);
        *WIN.get() = Some(w);
    }
    let w = win().unwrap();
    w.rel = rel;
    w.scroll = 0.0;
    w.busy = false;
    w.error.clear();
    let m = monitor_rect();
    let (ww, hh) = (px(WW), px(WH));
    surface::set_bounds(w, (m.left + m.right - ww) / 2, (m.top + m.bottom - hh) / 2, ww, hh, Some(HWND_TOPMOST));
    surface::show(w, true, true);
}
