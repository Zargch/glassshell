// GlassShell: un escritorio de vidrio para Windows 11 (barra superior, dock, cuadricula de apps,
// buscador e isla flotante). Todo el render es Direct2D por software sobre un unico render target
// compartido, para no cargar el driver de la GPU y mantener la RAM al minimo.
#![windows_subsystem = "windows"]

mod apps;
mod config;
mod controlcenter;
mod dock;
mod eartrumpet;
mod gfx;
mod i18n;
mod icons;
mod island;
mod launchpad;
mod media;
mod menu;
mod menubar;
mod search;
mod settings;
mod shell;
mod surface;
mod textinput;
mod tray;
mod updater;
mod util;
mod volume;
mod weather;

use std::time::{Duration, Instant};
use util::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

// ================================================================ guardian
// Algunos fallos cierran el proceso al instante (memoria danada, panic): GlassShell desapareceria
// y dejaria la pantalla vacia con la barra de tareas oculta. Por eso el proceso que arranca se queda
// como guardian (casi sin memoria: no carga Direct2D ni ventanas) y lanza el shell real con --child.
// Si el hijo muere por un fallo, el guardian anota el codigo, devuelve la barra de tareas y lo reabre.
fn guardian_log(code: u32) {
    use std::io::Write;
    let st = local_time();
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(format!("{}\\crash.log", local_dir())) {
        let _ = writeln!(
            f,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}  code=0x{code:08X}  v{}",
            st.wYear,
            st.wMonth,
            st.wDay,
            st.wHour,
            st.wMinute,
            st.wSecond,
            env!("CARGO_PKG_VERSION")
        );
    }
}

fn run_guardian(args: &str) -> i32 {
    let exe = exe_path();
    let mut args = args.to_string();
    let mut crashes: Vec<Instant> = Vec::new();
    loop {
        let mut line = wide(&format!("\"{exe}\" --child {args}"));
        let si = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..Default::default() };
        let mut pi = PROCESS_INFORMATION::default();
        let code = unsafe {
            if CreateProcessW(None, Some(windows::core::PWSTR(line.as_mut_ptr())), None, None, false, PROCESS_CREATION_FLAGS(0), None, None, &si, &mut pi)
                .is_err()
            {
                return 1;
            }
            let _ = CloseHandle(pi.hThread);
            WaitForSingleObject(pi.hProcess, INFINITE);
            let mut code = 0u32;
            let _ = GetExitCodeProcess(pi.hProcess, &mut code);
            let _ = CloseHandle(pi.hProcess);
            code
        };
        if code == 0 {
            return 0; // salida normal, reinicio pedido (lo hace el hijo) o Ctrl+Alt+Shift+Q
        }
        config::load();
        shell::hide_taskbar(false); // nunca dejar la pantalla sin barra
        // solo se reabre tras un fallo real (codigos NTSTATUS de error); si lo cerraron desde el
        // Administrador de tareas o Windows se esta apagando, se queda cerrado
        if code & 0xC000_0000 != 0xC000_0000 || unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) } != 0 {
            return 0;
        }
        guardian_log(code);
        let now = Instant::now();
        crashes.push(now);
        crashes.retain(|t| now.duration_since(*t) < Duration::from_secs(120));
        if crashes.len() >= 3 {
            return 1; // 3 fallos en 2 minutos: algo va mal al arrancar, no insistir
        }
        args.clear();
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x == a);
    if has("--child") {
        std::process::exit(shell::run());
    }
    if let Some(i) = args.iter().position(|a| a == "--finish-update") {
        // lo lanza el actualizador: espera a que se cierre la version anterior y borra sus restos
        updater::finish(args.get(i + 1).map(|s| s.as_str()).unwrap_or(""));
    }
    if has("--restart") {
        std::thread::sleep(Duration::from_millis(400));
    }
    if has("--autostart") {
        // al iniciar sesion el Explorador puede no estar listo: esperamos al escritorio y la barra
        for _ in 0..120 {
            let ready = unsafe { FindWindowW(w!("Progman"), None).is_ok() && FindWindowW(w!("Shell_TrayWnd"), None).is_ok() };
            if ready {
                break;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    unsafe {
        let name = HSTRING::from("GlassShell.SingleInstance");
        let mut mtx = CreateMutexW(None, true, &name).unwrap_or_default();
        // al reiniciar, la instancia anterior puede tardar un momento en cerrarse
        let mut tries = 0;
        while GetLastError() == ERROR_ALREADY_EXISTS && (has("--restart") || has("--finish-update")) && tries < 40 {
            let _ = CloseHandle(mtx);
            std::thread::sleep(Duration::from_millis(250));
            mtx = CreateMutexW(None, true, &name).unwrap_or_default();
            tries += 1;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return; // ya hay un GlassShell abierto
        }
        let r = run_guardian(""); // el guardian conserva el mutex mientras el shell vive
        let _ = ReleaseMutex(mtx);
        let _ = CloseHandle(mtx);
        std::process::exit(r);
    }
}
