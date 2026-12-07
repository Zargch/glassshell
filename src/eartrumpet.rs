// EarTrumpet (mezclador de volumen gratuito de la Microsoft Store / GitHub).
// Si esta instalado, la pestana Volumen de la isla muestra un acceso que lo abre y despliega su mezclador.
// Para desplegarlo se le envia a la ventana oculta de su icono de bandeja el mismo mensaje que recibe
// cuando se hace clic en el icono (asi funciona aunque la barra de tareas este escondida).
use crate::apps::{self, AppInfo};
use crate::util::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::ProcessStatus::EnumProcesses;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

/// Mensaje de bandeja de los NotifyIcon de .NET (WM_USER + 1024).
const WM_TRAYMOUSEMESSAGE: u32 = WM_USER + 1024;

/// La app EarTrumpet del catalogo de Inicio, si esta instalada.
pub fn app() -> Option<&'static AppInfo> {
    apps::apps().iter().find(|a| a.name.eq_ignore_ascii_case("EarTrumpet"))
}

pub fn installed() -> bool {
    app().is_some()
}

fn pids() -> Vec<u32> {
    let mut all = vec![0u32; 4096];
    let mut got = 0u32;
    if unsafe { EnumProcesses(all.as_mut_ptr(), (all.len() * 4) as u32, &mut got) }.is_err() {
        return Vec::new();
    }
    all[..(got / 4) as usize].iter().copied().filter(|&p| ends_with_ci(&apps::exe_of_pid(p), "\\EarTrumpet.exe")).collect()
}

/// Ventanas de nivel superior de EarTrumpet: (hwnd, clase, visible).
fn windows_of(pids: &[u32]) -> Vec<(HWND, String, bool)> {
    struct Ctx<'a> {
        pids: &'a [u32],
        out: Vec<(HWND, String, bool)>,
    }
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let c = unsafe { &mut *(l.0 as *mut Ctx) };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        if c.pids.contains(&pid) {
            c.out.push((h, class_name(h), unsafe { IsWindowVisible(h) }.as_bool()));
        }
        true.into()
    }
    let mut c = Ctx { pids, out: Vec::new() };
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut c as *mut Ctx as isize));
    }
    c.out
}

/// El mezclador es una ventana WPF (HwndWrapper) que solo esta visible mientras se muestra.
fn flyout_visible(pids: &[u32]) -> bool {
    windows_of(pids).iter().any(|(_, cls, vis)| *vis && cls.starts_with("HwndWrapper"))
}

/// "Clic" en el icono de bandeja: se prueba en cada ventana oculta de NotifyIcon hasta que aparece el mezclador.
fn show_flyout() -> bool {
    let ps = pids();
    if ps.is_empty() {
        return false;
    }
    if flyout_visible(&ps) {
        return true;
    }
    for (h, cls, _) in windows_of(&ps) {
        if !cls.starts_with("WindowsForms10.Window") {
            continue;
        }
        unsafe {
            let _ = PostMessageW(Some(h), WM_TRAYMOUSEMESSAGE, WPARAM(0), LPARAM(WM_LBUTTONUP as isize));
        }
        for _ in 0..8 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            if flyout_visible(&ps) {
                return true;
            }
        }
    }
    false
}

/// Abre EarTrumpet (si no esta abierto) y despliega su mezclador. `done(ok)` corre en el hilo de la interfaz.
pub fn open(done: impl FnOnce(bool) + Send + 'static) {
    let Some(a) = app() else {
        crate::shell::ui_call(move || done(false));
        return;
    };
    std::thread::spawn(move || {
        let mut started = false;
        if pids().is_empty() {
            crate::shell::ui_call(move || apps::launch(a, false));
            started = true;
            for _ in 0..40 {
                if !pids().is_empty() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            std::thread::sleep(std::time::Duration::from_millis(1800)); // a que cree su icono de bandeja
        }
        let mut ok = show_flyout();
        if !ok && started {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            ok = show_flyout();
        }
        crate::shell::ui_call(move || done(ok));
    });
}
