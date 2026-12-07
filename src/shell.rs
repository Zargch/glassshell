// Ventana de mensajes del shell: atajos globales, bandeja, foco, pantalla completa, barra de tareas,
// mantenimiento periodico y llamadas desde otros hilos.
use crate::config::{self, cfg};
use crate::i18n::t;
use crate::surface::*;
use crate::util::*;
use crate::{apps, dock, gfx, island, launchpad, menu, menubar, search};
use std::sync::atomic::{AtomicIsize, Ordering};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Interface, w};

static MSG_WND: AtomicIsize = AtomicIsize::new(0);
pub fn msg_wnd() -> HWND {
    HWND(MSG_WND.load(Ordering::Relaxed) as _)
}
/// PostMessage a la ventana de mensajes (seguro desde cualquier hilo).
pub fn post(m: u32, wp: usize, lp: isize) {
    unsafe {
        let _ = PostMessageW(Some(msg_wnd()), m, WPARAM(wp), LPARAM(lp));
    }
}
/// Ejecuta `f` en el hilo de la interfaz (desde un hilo de trabajo).
pub fn ui_call(f: impl FnOnce() + Send + 'static) {
    let b: Box<Box<dyn FnOnce() + Send>> = Box::new(Box::new(f));
    post(WM_APP_CALL, 0, Box::into_raw(b) as isize);
}

const HK_SEARCH: i32 = 1;
const HK_APPS: i32 = 2;
const HK_QUIT: i32 = 3;

struct State {
    fg: HWND,
    tb_hidden: bool,
    fullscreen: bool,
    app_active: bool,
    revealed: bool,
    edge_since: u32,
    layout_mon: RECT,
    shell_hook_msg: u32,
    taskbar_created_msg: u32,
    tick: u32,
    trimmed: bool,
}
static ST: Ui<State> = Ui::new(State {
    fg: HWND(std::ptr::null_mut()),
    tb_hidden: false,
    fullscreen: false,
    app_active: false,
    revealed: false,
    edge_since: 0,
    layout_mon: RECT { left: 0, top: 0, right: 0, bottom: 0 },
    shell_hook_msg: 0,
    taskbar_created_msg: 0,
    tick: 0,
    trimmed: false,
});
/// Ultima ventana de otra app que tuvo el foco.
pub fn fg() -> HWND {
    ST.get().fg
}

// ================================================================ barra de tareas de Windows
pub fn hide_taskbar(hide: bool) {
    unsafe {
        let Ok(tb) = FindWindowW(w!("Shell_TrayWnd"), None) else { return };
        let mut ab = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: tb, ..Default::default() };
        if hide {
            // estado original guardado por si el programa se cierra de golpe
            if config::ini_int("State", "taskbar_orig", -1) < 0 {
                let orig = SHAppBarMessage(ABM_GETSTATE, &mut ab);
                config::ini_set("State", "taskbar_orig", &orig.to_string());
            }
            ab.lParam = LPARAM(ABS_AUTOHIDE as isize);
            SHAppBarMessage(ABM_SETSTATE, &mut ab);
            let _ = ShowWindow(tb, SW_HIDE);
            ST.get().tb_hidden = true;
        } else {
            let orig = config::ini_int("State", "taskbar_orig", -1);
            if orig >= 0 {
                ab.lParam = LPARAM(orig as isize);
                SHAppBarMessage(ABM_SETSTATE, &mut ab);
                config::ini_set("State", "taskbar_orig", "");
                let _ = windows::Win32::System::WindowsProgramming::WritePrivateProfileStringW(
                    w!("State"),
                    w!("taskbar_orig"),
                    None,
                    &HSTRING::from(config::ini_path()),
                );
            }
            let _ = ShowWindow(tb, SW_SHOW);
            ST.get().tb_hidden = false;
        }
    }
}

pub fn cleanup() {
    static DONE: Ui<bool> = Ui::new(false);
    if *DONE.get() {
        return;
    }
    *DONE.get() = true;
    menu::close();
    if ST.get().tb_hidden {
        hide_taskbar(false);
    }
    menubar::destroy();
    dock::destroy();
    tray_icon(false);
}

pub fn restart() -> ! {
    cleanup();
    run_shell(&exe_path(), "--restart");
    std::process::exit(0);
}

// ================================================================ atajos
fn parse_hotkey(s: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let mut mods = MOD_NOREPEAT;
    let mut vk = 0u32;
    for part in s.split('+') {
        let p = lower(part.trim());
        match p.as_str() {
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "alt" => mods |= MOD_ALT,
            "shift" => mods |= MOD_SHIFT,
            "win" => mods |= MOD_WIN,
            "space" | "espacio" => vk = VK_SPACE.0 as u32,
            _ if p.chars().count() == 1 && p.chars().all(|c| c.is_ascii_alphanumeric()) => vk = p.to_ascii_uppercase().as_bytes()[0] as u32,
            _ if p.len() >= 2 && p.starts_with('f') => {
                if let Ok(n) = p[1..].parse::<u32>() {
                    vk = VK_F1.0 as u32 + n - 1;
                }
            }
            _ => {}
        }
    }
    (vk != 0).then_some((mods, vk))
}

fn register_hotkeys() {
    unsafe {
        let mw = Some(msg_wnd());
        let _ = RegisterHotKey(mw, HK_QUIT, MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT, b'Q' as u32); // salida de emergencia
        let c = cfg();
        let mut busy = String::new();
        if let Some((m, v)) = parse_hotkey(&c.hk_search) {
            if RegisterHotKey(mw, HK_SEARCH, m, v).is_err() {
                busy += &format!("{} ({}) ", c.hk_search, t("Buscar", "Search"));
            }
        }
        if let Some((m, v)) = parse_hotkey(&c.hk_apps) {
            if RegisterHotKey(mw, HK_APPS, m, v).is_err() {
                busy += &format!("{} ({}) ", c.hk_apps, t("Apps", "Apps"));
            }
        }
        if !busy.is_empty() {
            balloon(&format!("{}{busy}", t("Otro programa ya usa: ", "Another program already uses: ")));
        }
    }
}

// ================================================================ icono de bandeja
fn make_app_icon(size: i32) -> HICON {
    unsafe {
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = CreateCompatibleDC(None);
        let mut bits = std::ptr::null_mut();
        let color = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap_or_default();
        let old = SelectObject(dc, color.into());
        let g = gfx::gfx();
        let rc = RECT { left: 0, top: 0, right: size, bottom: size };
        let _ = g.rt.BindDC(dc, &rc);
        g.rt.BeginDraw();
        g.rt.Clear(Some(&gfx::rgba(0, 0, 0, 0.0)));
        let s = dip(size);
        let rt: gfx::Rt = g.rt.cast().unwrap();
        // burbuja de vidrio con el logo
        if let Some(lg) = gfx::linear_brush(&rt, gfx::pt(0.0, 0.0), gfx::pt(s, s), &[(0.0, gfx::rgba(60, 170, 255, 1.0)), (1.0, gfx::rgba(120, 80, 240, 1.0))]) {
            rt.FillRoundedRectangle(&gfx::rr(gfx::rect(0.5, 0.5, s - 0.5, s - 0.5), s * 0.26), &lg);
        }
        gfx::draw_logo(&rt, gfx::rect(s * 0.12, s * 0.12, s * 0.88, s * 0.88), gfx::rgba(255, 255, 255, 1.0));
        let _ = g.rt.EndDraw(None, None);
        SelectObject(dc, old);
        let _ = DeleteDC(dc);
        let mask = CreateBitmap(size, size, 1, 1, None);
        let ii = ICONINFO { fIcon: TRUE, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let ic = CreateIconIndirect(&ii).unwrap_or_default();
        delete_gdi(mask);
        delete_gdi(color);
        ic
    }
}

fn nid() -> NOTIFYICONDATAW {
    let mut n = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: msg_wnd(), uID: 1, ..Default::default() };
    n.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    n.uCallbackMessage = WM_APP_TRAY;
    let tip = w16("GlassShell");
    n.szTip[..tip.len()].copy_from_slice(&tip);
    n
}
fn tray_icon(add: bool) {
    static ICON: Ui<HICON> = Ui::new(HICON(std::ptr::null_mut()));
    unsafe {
        let mut n = nid();
        if add {
            if ICON.get().is_invalid() {
                *ICON.get() = make_app_icon(GetSystemMetrics(SM_CXSMICON));
            }
            n.hIcon = *ICON.get();
            let _ = Shell_NotifyIconW(NIM_ADD, &n);
        } else {
            let _ = Shell_NotifyIconW(NIM_DELETE, &n);
        }
    }
}
pub fn balloon(text: &str) {
    let mut n = nid();
    n.uFlags = NIF_INFO;
    let title = w16("GlassShell");
    n.szInfoTitle[..title.len()].copy_from_slice(&title);
    let body: Vec<u16> = w16(text).into_iter().take(250).collect();
    n.szInfo[..body.len()].copy_from_slice(&body);
    n.dwInfoFlags = NIIF_INFO;
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &n);
    }
}

// ================================================================ inicio con Windows
const RUN: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
pub fn startup_enabled() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, w!("GlassShell"), RRF_RT_REG_SZ, None, None, None).is_ok() }
}
pub fn set_startup(on: bool) {
    unsafe {
        let mut k = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN, None, KEY_SET_VALUE, &mut k).is_err() {
            return;
        }
        if on {
            let v = wide(&format!("\"{}\" --autostart", exe_path()));
            let bytes = std::slice::from_raw_parts(v.as_ptr() as *const u8, v.len() * 2);
            let _ = RegSetValueExW(k, w!("GlassShell"), None, REG_SZ, Some(bytes));
        } else {
            let _ = RegDeleteValueW(k, w!("GlassShell"));
        }
        let _ = RegCloseKey(k);
        // Windows solo lanza las entradas "aprobadas" (el interruptor de Aplicaciones de inicio)
        let mut ap = HKEY::default();
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run"),
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut ap,
            None,
        )
        .is_ok()
        {
            if on {
                let enabled = [2u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
                let _ = RegSetValueExW(ap, w!("GlassShell"), None, REG_BINARY, Some(&enabled));
            } else {
                let _ = RegDeleteValueW(ap, w!("GlassShell"));
            }
            let _ = RegCloseKey(ap);
        }
    }
}

// ================================================================ menu de la bandeja
fn tray_menu() {
    use menu::MenuItem as M;
    let c = cfg();
    let v = vec![
        M::header("GlassShell"),
        M::act(t("Ajustes…", "Settings…"), crate::settings::open),
        M::act(t("Buscar actualizaciones", "Check for updates"), || crate::updater::check(true)),
        M::sep(),
        M::act(t("Barra superior", "Top bar"), || {
            cfg().menubar ^= true;
            config::save();
            restart();
        })
        .check(c.menubar),
        M::act(t("Isla", "Island"), || {
            cfg().island ^= true;
            config::save();
            restart();
        })
        .check(c.island),
        M::act("Dock", || {
            cfg().dock ^= true;
            config::save();
            restart();
        })
        .check(c.dock),
        M::act(t("Ocultar la barra de tareas de Windows", "Hide the Windows taskbar"), || {
            cfg().hide_taskbar ^= true;
            config::save();
            hide_taskbar(cfg().hide_taskbar);
        })
        .check(c.hide_taskbar),
        M::act(t("Iniciar con Windows", "Start with Windows"), || set_startup(!startup_enabled())).check(startup_enabled()),
        M::sep(),
        M::act(t("Reiniciar GlassShell", "Restart GlassShell"), || restart()),
        M::act(t("Salir", "Quit"), || unsafe {
            cleanup();
            PostQuitMessage(0);
        })
        .sc("Ctrl+Alt+Shift+Q"),
    ];
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    menu::show(v, p.x, p.y, true, None);
}

// ================================================================ foco y pantalla completa
// Pantalla completa "forzada" (juegos, videos en F11, presentaciones). Una ventana maximizada
// normal no cuenta, aunque ocupe toda la pantalla.
fn is_fullscreen(h: HWND) -> bool {
    unsafe {
        if let Ok(qs) = SHQueryUserNotificationState() {
            if qs == QUNS_RUNNING_D3D_FULL_SCREEN || qs == QUNS_PRESENTATION_MODE {
                return true;
            }
        }
        if h.is_invalid() || !IsWindowVisible(h).as_bool() || is_own_window(h) {
            return false;
        }
        let cls = class_name(h);
        if cls == "Progman" || cls == "WorkerW" {
            return false;
        }
        let mon = monitor_rect();
        let mut r = RECT::default();
        let _ = GetWindowRect(h, &mut r);
        let covers = r.left <= mon.left && r.top <= mon.top && r.right >= mon.right && r.bottom >= mon.bottom;
        let st = WINDOW_STYLE(GetWindowLongW(h, GWL_STYLE) as u32);
        // ventana sin barra de titulo que cubre la pantalla ("sin bordes"), aunque este maximizada
        if covers && (st & WS_CAPTION) != WS_CAPTION && !st.contains(WS_THICKFRAME) {
            return true;
        }
        covers && !IsZoomed(h).as_bool()
    }
}

// Barra superior + isla: con una app en uso se esconden; reaparecen al dejar el raton en el borde
// superior (o un momento para avisos de la isla). Con el escritorio activo se ven siempre.
pub fn top_bars_refresh() {
    let s = ST.get();
    let autoh = cfg().menubar_autohide;
    let show = !s.fullscreen && (!autoh || !s.app_active || s.revealed);
    menubar::show(show);
    island::show(show || (!s.fullscreen && island::busy()));
    unsafe {
        if autoh && s.app_active && !s.fullscreen {
            SetTimer(Some(msg_wnd()), 7, 120, None);
        } else {
            let _ = KillTimer(Some(msg_wnd()), 7);
        }
    }
}

fn top_bars_tick() {
    let s = ST.get();
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    let mon = monitor_rect();
    if !s.revealed {
        // hay que dejar el raton un momento en el borde: asi no salta al ir a las pestanas
        if p.y <= mon.top + 1 && p.x >= mon.left && p.x < mon.right {
            if s.edge_since == 0 {
                s.edge_since = tick();
            } else if tick().wrapping_sub(s.edge_since) >= 350 {
                s.revealed = true;
                s.edge_since = 0;
            }
        } else {
            s.edge_since = 0;
        }
    } else {
        let bar_h = menubar::height().max(px(26.0));
        if p.y > mon.top + bar_h + px(8.0) && !menu::open() && !island::busy() {
            s.revealed = false;
        }
    }
    top_bars_refresh();
}

/// ¿La ventana activa es una app a la vista? El escritorio y las ventanas minimizadas
/// (Windows a veces deja activa la ultima que se minimizo) no cuentan.
fn covers_desktop(h: HWND, cls: &str) -> bool {
    cls != "Progman" && cls != "WorkerW" && !unsafe { IsIconic(h) }.as_bool()
}

pub fn on_foreground_changed(h: HWND) {
    if h.is_invalid() || is_own_window(h) {
        return;
    }
    let cls = class_name(h);
    if ["Shell_TrayWnd", "Windows.UI.Core.CoreWindow", "XamlExplorerHostIslandWindow"].contains(&cls.as_str()) {
        return;
    }
    let s = ST.get();
    s.fg = h;
    s.app_active = covers_desktop(h, &cls);
    dock::set_app_active(s.app_active);
    let fs = cfg().hide_on_fullscreen && is_fullscreen(h);
    if fs != s.fullscreen {
        s.fullscreen = fs;
        dock::show(!fs);
    }
    top_bars_refresh();
    menubar::update();
    dock::update(false);
}

unsafe extern "system" fn win_event(_: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    if obj != OBJID_WINDOW.0 {
        return;
    }
    if ev == EVENT_SYSTEM_FOREGROUND {
        on_foreground_changed(h);
    } else if ev == EVENT_OBJECT_LOCATIONCHANGE && h == fg() {
        // minimizar o restaurar la ventana activa: el escritorio vuelve a quedar a la vista (o se tapa)
        if covers_desktop(h, &class_name(h)) != ST.get().app_active {
            on_foreground_changed(h);
            return;
        }
        // entrar/salir de pantalla completa (F11, juegos)
        let s = ST.get();
        let fs = cfg().hide_on_fullscreen && is_fullscreen(h);
        if fs != s.fullscreen {
            s.fullscreen = fs;
            dock::show(!fs);
            top_bars_refresh();
        }
    }
}

pub fn on_catalog() {
    dock::update(true);
    menubar::update();
    trim_memory();
}

pub fn invalidate_all() {
    menubar::update();
    dock::update(false);
    island::invalidate();
}

// ================================================================ ventana de mensajes
unsafe extern "system" fn msg_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let s = ST.get();
        if s.shell_hook_msg != 0 && m == s.shell_hook_msg {
            if matches!(wp.0 as u32, HSHELL_WINDOWCREATED | HSHELL_WINDOWDESTROYED | HSHELL_WINDOWREPLACED) {
                SetTimer(Some(h), 2, 250, None);
            }
            return LRESULT(0);
        }
        if s.taskbar_created_msg != 0 && m == s.taskbar_created_msg {
            // explorer se reinicio
            tray_icon(true);
            if cfg().hide_taskbar {
                hide_taskbar(true);
            }
            return LRESULT(0);
        }
        match m {
            WM_APP_RENDER => menu::on_message(wp.0),
            WM_APP_CALL => {
                let f = Box::from_raw(lp.0 as *mut Box<dyn FnOnce() + Send>);
                f();
            }
            WM_APP_ICONREADY => {
                SetTimer(Some(h), 3, 30, None); // agrupa varios iconos en un solo repintado
            }
            WM_APP_WEATHER => island::invalidate(),
            WM_APP_MEDIA => {
                island::on_media();
                if !s.trimmed {
                    s.trimmed = true; // tras la primera lectura ya no se necesitan los datos de arranque de WinRT
                    trim_memory();
                }
            }
            WM_APP_VOLUME => island::on_volume(wp.0 as i32, lp.0 != 0),
            WM_APP_TRAY => {
                let ev = (lp.0 & 0xFFFF) as u32;
                if ev == WM_RBUTTONUP || ev == WM_LBUTTONUP {
                    tray_menu();
                }
            }
            WM_HOTKEY => match wp.0 as i32 {
                HK_SEARCH => search::toggle(),
                HK_APPS => launchpad::toggle(),
                HK_QUIT => {
                    cleanup();
                    PostQuitMessage(0);
                }
                _ => {}
            },
            WM_TIMER => match wp.0 {
                1 => {
                    // mantenimiento periodico
                    s.tick += 1;
                    let f = fg();
                    let fs = cfg().hide_on_fullscreen && !f.is_invalid() && GetForegroundWindow() == f && is_fullscreen(f);
                    if fs != s.fullscreen {
                        s.fullscreen = fs;
                        dock::show(!fs);
                        top_bars_refresh();
                    }
                    if !s.fullscreen && (cfg().dock || cfg().menubar) {
                        dock::update(true);
                    }
                    if cfg().hide_taskbar {
                        if let Ok(tb) = FindWindowW(w!("Shell_TrayWnd"), None) {
                            if IsWindowVisible(tb).as_bool() {
                                let _ = ShowWindow(tb, SW_HIDE);
                            }
                        }
                    }
                    if s.tick % 1200 == 0 {
                        crate::updater::check(false); // cada hora (el propio modulo limita a una vez al dia)
                    }
                }
                2 => {
                    let _ = KillTimer(Some(h), 2);
                    dock::update(true);
                }
                3 => {
                    let _ = KillTimer(Some(h), 3);
                    dock::update(false);
                    invalidate_all();
                    menu::invalidate();
                    launchpad::invalidate();
                    search::invalidate();
                }
                7 => top_bars_tick(),
                9 => {
                    // cambio de pantalla pendiente (ver WM_DISPLAYCHANGE)
                    let f = GetForegroundWindow();
                    if s.fullscreen || (!f.is_invalid() && is_fullscreen(f)) {
                        return LRESULT(0); // sigue el juego: se vuelve a mirar en 2 s
                    }
                    let _ = KillTimer(Some(h), 9);
                    let now = monitor_rect();
                    if now != s.layout_mon || GetDpiForSystem() as f32 / 96.0 != *SCALE.get() {
                        restart();
                    }
                }
                _ => {}
            },
            WM_SETTINGCHANGE => {
                if lp.0 != 0 && pcwstr_to_string(windows::core::PCWSTR(lp.0 as _)) == "ImmersiveColorSet" {
                    gfx::load_theme();
                    invalidate_all();
                }
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED => {
                // los juegos en pantalla completa exclusiva cambian la resolucion al entrar y salir:
                // se espera a que no haya nada a pantalla completa y solo se reinicia si cambio la pantalla
                SetTimer(Some(h), 9, 2000, None);
            }
            WM_ENDSESSION => {
                if wp.0 != 0 {
                    cleanup();
                }
            }
            _ => return DefWindowProcW(h, m, wp, lp),
        }
        LRESULT(0)
    }
}

/// El shell de verdad (proceso hijo del guardian).
pub fn run() -> i32 {
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = windows::Win32::System::Ole::OleInitialize(None); // STA + arrastrar y soltar
        *SCALE.get() = GetDpiForSystem() as f32 / 96.0;
        config::load();
        gfx::init();
        gfx::load_theme();
        ST.get().layout_mon = monitor_rect();

        let inst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW { lpfnWndProc: Some(msg_proc), hInstance: inst.into(), lpszClassName: w!("GlassShellMsg"), ..Default::default() };
        RegisterClassW(&wc);
        let mw = CreateWindowExW(WS_EX_TOOLWINDOW, w!("GlassShellMsg"), w!("GlassShell"), WS_POPUP, 0, 0, 0, 0, None, None, Some(inst.into()), None)
            .unwrap_or_default();
        MSG_WND.store(mw.0 as isize, Ordering::Relaxed);
        let s = ST.get();
        s.shell_hook_msg = RegisterWindowMessageW(w!("SHELLHOOK"));
        s.taskbar_created_msg = RegisterWindowMessageW(w!("TaskbarCreated"));
        let _ = RegisterShellHookWindow(mw);
        tray_icon(true);
        register_hotkeys();
        if cfg().hide_taskbar {
            hide_taskbar(true);
        }

        menubar::create();
        island::create();
        dock::create();
        apps::start_catalog();
        crate::media::start();
        crate::weather::fetch();
        on_foreground_changed(GetForegroundWindow());

        SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(win_event), 0, 0, WINEVENT_OUTOFCONTEXT);
        SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, None, Some(win_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        SetTimer(Some(mw), 1, 3000, None);
        if !cfg().welcomed {
            crate::settings::open_welcome();
        }
        crate::updater::check(false);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        cleanup();
        CoUninitialize();
    }
    0
}
