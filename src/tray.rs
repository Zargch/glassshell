// Apps en segundo plano: las que tienen icono en la bandeja de Windows (oculta por GlassShell).
// La bandeja de Windows 11 no se deja leer mientras esta oculta, asi que se cruza el registro de
// iconos de bandeja (HKCU\Control Panel\NotifyIconSettings) con los procesos en marcha.
use crate::apps;
use crate::i18n::t;
use crate::menu::{self, MenuItem as M};
use crate::util::*;
use std::collections::{HashMap, HashSet};
use windows::Win32::Foundation::*;
use windows::Win32::System::ProcessStatus::EnumProcesses;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

#[derive(Clone)]
struct BgApp {
    exe: String,
    name: String,
    pids: Vec<u32>,
}

fn reg_sz(root: HKEY, sub: &str, name: &str) -> String {
    let mut buf = vec![0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(root, &HSTRING::from(sub), &HSTRING::from(name), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut len))
    };
    if r.is_err() { String::new() } else { from_wide(&buf) }
}

fn running() -> HashMap<String, Vec<u32>> {
    let mut out: HashMap<String, Vec<u32>> = HashMap::new();
    let mut pids = vec![0u32; 4096];
    let mut got = 0u32;
    unsafe {
        if EnumProcesses(pids.as_mut_ptr(), (pids.len() * 4) as u32, &mut got).is_err() {
            return out;
        }
    }
    for &pid in &pids[..(got / 4) as usize] {
        let exe = apps::exe_of_pid(pid);
        if !exe.is_empty() {
            out.entry(lower(&exe)).or_default().push(pid);
        }
    }
    out
}

fn background_apps() -> Vec<BgApp> {
    let run = running();
    let me = lower(&exe_path());
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    unsafe {
        let mut root = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, w!("Control Panel\\NotifyIconSettings"), None, KEY_READ, &mut root).is_err() {
            return out;
        }
        for i in 0.. {
            let mut name = [0u16; 256];
            let mut nl = 256u32;
            if RegEnumKeyExW(root, i, Some(windows::core::PWSTR(name.as_mut_ptr())), &mut nl, None, None, None, None).is_err() {
                break;
            }
            let sub = from_wide(&name);
            let raw = reg_sz(root, &sub, "ExecutablePath");
            if raw.is_empty() {
                continue;
            }
            let resolved = apps::resolve_known_folder(&raw);
            let exe = if resolved.is_empty() { raw } else { resolved };
            let key = lower(&exe);
            if seen.contains(&key) || key == me {
                continue;
            }
            let Some(pids) = run.get(&key) else { continue };
            let file = file_name(&key);
            if file == "explorer.exe" || file == "rundll32.exe" {
                continue; // iconos del propio sistema
            }
            seen.insert(key.clone());
            let mut nm = apps::match_app("", &key).map(|a| a.name.clone()).unwrap_or_default();
            if nm.is_empty() {
                nm = apps::file_description(&exe);
            }
            if nm.is_empty() {
                let tip: String = reg_sz(root, &sub, "InitialTooltip").chars().filter(|c| *c != '\u{202A}' && *c != '\u{202C}').collect();
                nm = tip.lines().next().unwrap_or("").to_string();
            }
            if nm.is_empty() {
                let f = file_name(&exe);
                nm = f.rsplit_once('.').map(|x| x.0).unwrap_or(f).to_string();
            }
            out.push(BgApp { exe, name: nm, pids: pids.clone() });
        }
        let _ = RegCloseKey(root);
    }
    out.sort_by_key(|a| lower(&a.name));
    out
}

/// Ventanas de primer nivel de los procesos (solo las visibles "de verdad" si `visible`).
fn windows_of(pids: &[u32], visible: bool) -> Vec<HWND> {
    struct Ctx<'a> {
        pids: &'a [u32],
        vis: bool,
        out: Vec<HWND>,
    }
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> windows::core::BOOL {
        unsafe {
            let c = &mut *(lp.0 as *mut Ctx);
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if !c.pids.contains(&pid) {
                return true.into();
            }
            if c.vis
                && (!IsWindowVisible(h).as_bool()
                    || GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid())
                    || GetWindowTextLengthW(h) == 0
                    || (GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0) != 0)
            {
                return true.into();
            }
            c.out.push(h);
            true.into()
        }
    }
    let mut c = Ctx { pids, vis: visible, out: Vec::new() };
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut c as *mut _ as isize));
    }
    c.out
}

fn relaunch(a: &BgApp) {
    match apps::match_app("", &lower(&a.exe)) {
        Some(ai) => apps::launch(ai, false),
        None => run_shell(&a.exe, ""),
    }
}

/// Trae su ventana; sin ventana a la vista, se relanza (casi todas las apps de bandeja son de
/// instancia unica y al relanzarlas muestran su ventana).
fn open_app(a: &BgApp) {
    match windows_of(&a.pids, true).first() {
        Some(&h) => activate_window(h),
        None => relaunch(a),
    }
}

fn any_alive(pids: &[u32]) -> bool {
    pids.iter().any(|&pid| unsafe {
        match OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            Ok(h) => {
                let alive = WaitForSingleObject(h, 0) == WAIT_TIMEOUT;
                let _ = CloseHandle(h);
                alive
            }
            Err(_) => false,
        }
    })
}

fn kill(pids: &[u32]) {
    for &pid in pids {
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid) {
                let _ = TerminateProcess(h, 1);
                WaitForSingleObject(h, 2000);
                let _ = CloseHandle(h);
            }
        }
    }
}

/// Salir "con educacion": fin de sesion y WM_CLOSE a sus ventanas; si sigue viva, ofrece forzar.
fn quit_app(a: BgApp, relaunch_after: bool) {
    std::thread::spawn(move || {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
            for h in windows_of(&a.pids, false) {
                let mut r = 0usize;
                let _ = SendMessageTimeoutW(h, WM_QUERYENDSESSION, WPARAM(0), LPARAM(ENDSESSION_CLOSEAPP as isize), SMTO_ABORTIFHUNG, 500, Some(&mut r));
                let _ = SendMessageTimeoutW(h, WM_ENDSESSION, WPARAM(1), LPARAM(ENDSESSION_CLOSEAPP as isize), SMTO_ABORTIFHUNG, 500, Some(&mut r));
                let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        for _ in 0..30 {
            if !any_alive(&a.pids) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        if any_alive(&a.pids) {
            let q = format!(
                "{} {}",
                a.name,
                t(
                    "sigue abierta (seguramente se fue a la bandeja).\n\n¿Forzar el cierre? Se perderá lo que no esté guardado.",
                    "is still running (probably hiding in the tray).\n\nForce it to close? Unsaved work will be lost."
                )
            );
            if !confirm(&q) {
                return;
            }
            kill(&a.pids);
        }
        if relaunch_after {
            std::thread::sleep(std::time::Duration::from_millis(500));
            relaunch(&a);
        }
    });
}

fn menu_pos() -> (i32, i32) {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(menu::hwnd(), &mut r);
    }
    (r.left, r.top)
}

fn show_app_options(a: BgApp, at: (i32, i32)) {
    let mut v = vec![M::header(a.name.clone()).icon(&a.exe)];
    let a1 = a.clone();
    v.push(M::act(t("Abrir", "Open"), move || open_app(&a1)));
    let wins = windows_of(&a.pids, true);
    if wins.len() > 1 {
        for w_ in wins.iter().copied() {
            v.push(M::act(format!("    {}", window_text(w_)), move || activate_window(w_)));
        }
    }
    if !wins.is_empty() {
        let p = a.pids.clone();
        v.push(M::act(t("Ocultar ventanas", "Hide windows"), move || {
            for h in windows_of(&p, true) {
                unsafe {
                    let _ = ShowWindow(h, SW_MINIMIZE);
                }
            }
        }));
    }
    v.push(M::sep());
    let exe = a.exe.clone();
    v.push(M::act(t("Mostrar en el Explorador", "Show in File Explorer"), move || run_shell("explorer.exe", &format!("/select,\"{exe}\""))));
    v.push(M::sep());
    let a2 = a.clone();
    v.push(M::act(t("Reiniciar", "Restart"), move || quit_app(a2.clone(), true)));
    let a3 = a.clone();
    v.push(M::act(format!("{} {}", t("Salir de", "Quit"), a.name), move || quit_app(a3.clone(), false)));
    let a4 = a.clone();
    v.push(M::act(t("Forzar salida", "Force quit"), move || {
        let q = format!("{} {}?", t("¿Forzar el cierre de", "Force quit"), a4.name);
        if confirm(&q) {
            kill(&a4.pids);
        }
    }));
    v.push(M::sep());
    v.push(M::act(t("‹ Todas las apps", "‹ All apps"), move || menu::show(background_apps_menu(), at.0, at.1, false, None)));
    menu::show(v, at.0, at.1, false, None);
}

pub fn background_apps_menu() -> Vec<M> {
    let mut v = vec![M::header(t("Apps en segundo plano", "Background apps"))];
    let list = background_apps();
    if list.is_empty() {
        let mut m = M::act(t("Ninguna app en segundo plano", "No background apps"), || {});
        m.disabled = true;
        v.push(m);
    }
    for a in list {
        let exe = a.exe.clone();
        let name = a.name.clone();
        v.push(M::act(name, move || show_app_options(a.clone(), menu_pos())).icon(&exe).sc("›"));
    }
    v.push(M::sep());
    v.push(M::act(t("Administrador de tareas…", "Task Manager…"), || run_shell("taskmgr.exe", "")).sc("Ctrl+Shift+Esc"));
    v.push(M::act(t("Iconos de la bandeja…", "Tray icons…"), || run_shell("ms-settings:taskbar", "")));
    v
}
