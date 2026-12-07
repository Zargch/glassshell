// Utilidades compartidas: cadenas UTF-16, estado global del hilo de interfaz, pantalla, shell, red.
use std::cell::UnsafeCell;
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{GUID, HSTRING, PCWSTR, w};

// ---------------------------------------------------------------- estado del hilo de interfaz
/// Celda global para el estado que solo toca el hilo de la interfaz (como las variables
/// estaticas del GlassShell original en C++). Todo el shell vive en un unico hilo de mensajes:
/// los hilos de trabajo nunca la usan, se comunican con `PostMessageW`.
pub struct Ui<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Ui<T> {}
impl<T> Ui<T> {
    pub const fn new(v: T) -> Self {
        Ui(UnsafeCell::new(v))
    }
    #[allow(clippy::mut_from_ref)]
    pub fn get(&self) -> &mut T {
        unsafe { &mut *self.0.get() }
    }
}

// ---------------------------------------------------------------- cadenas
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
pub fn w16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}
pub fn from_wide(p: &[u16]) -> String {
    let n = p.iter().position(|&c| c == 0).unwrap_or(p.len());
    String::from_utf16_lossy(&p[..n])
}
pub fn pcwstr_to_string(p: PCWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe { p.to_string().unwrap_or_default() }
}
pub fn lower(s: &str) -> String {
    s.to_lowercase()
}
/// Contiene, sin distinguir mayusculas ni tildes ("cancion" encuentra "Canción").
pub fn icontains(hay: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    let h = w16(hay);
    let n = w16(needle);
    unsafe {
        FindNLSStringEx(
            PCWSTR::null(),
            FIND_FROMSTART | LINGUISTIC_IGNORECASE.0 | LINGUISTIC_IGNOREDIACRITIC.0,
            &h,
            &n,
            None,
            None,
            None,
            LPARAM(0),
        ) >= 0
    }
}
pub fn ends_with_ci(s: &str, suf: &str) -> bool {
    s.len() >= suf.len() && s.is_char_boundary(s.len() - suf.len()) && s[s.len() - suf.len()..].eq_ignore_ascii_case(suf)
}
pub fn file_name(p: &str) -> &str {
    p.rsplit(['\\', '/']).next().unwrap_or(p)
}

// ---------------------------------------------------------------- numeros
pub fn clamp(v: f32, a: f32, b: f32) -> f32 {
    if v < a { a } else if v > b { b } else { v }
}
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
pub fn tick() -> u32 {
    unsafe { windows::Win32::System::SystemInformation::GetTickCount() }
}

// ---------------------------------------------------------------- escala (DIPs <-> pixeles)
pub static SCALE: Ui<f32> = Ui::new(1.0);
pub fn px(dip: f32) -> i32 {
    (dip * *SCALE.get()).round() as i32
}
pub fn dip(p: i32) -> f32 {
    p as f32 / *SCALE.get()
}
pub fn x_lparam(lp: LPARAM) -> i32 {
    (lp.0 & 0xFFFF) as i16 as i32
}
pub fn y_lparam(lp: LPARAM) -> i32 {
    ((lp.0 >> 16) & 0xFFFF) as i16 as i32
}

// ---------------------------------------------------------------- pantalla y ventanas
pub fn monitor_rect() -> RECT {
    unsafe {
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY), &mut mi);
        mi.rcMonitor
    }
}
pub fn is_own_window(h: HWND) -> bool {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
        pid == GetCurrentProcessId()
    }
}
pub fn class_name(h: HWND) -> String {
    let mut b = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}
pub fn window_text(h: HWND) -> String {
    let mut b = [0u16; 256];
    let n = unsafe { GetWindowTextW(h, &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}
pub fn activate_window(h: HWND) {
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        if !SetForegroundWindow(h).as_bool() {
            SwitchToThisWindow(h, true);
        }
    }
}

#[repr(C)]
struct AccentPolicy {
    state: i32,
    flags: i32,
    color: u32,
    anim: i32,
}
#[repr(C)]
struct CompAttr {
    attr: i32,
    data: *mut core::ffi::c_void,
    size: usize,
}
/// Desenfoque de DWM detras de la ventana (el "vidrio").
pub fn apply_glass(h: HWND, on: bool) {
    type Swca = unsafe extern "system" fn(HWND, *mut CompAttr) -> windows::core::BOOL;
    unsafe {
        let Ok(user) = windows::Win32::System::LibraryLoader::GetModuleHandleW(w!("user32.dll")) else { return };
        let Some(f) = windows::Win32::System::LibraryLoader::GetProcAddress(user, windows::core::s!("SetWindowCompositionAttribute")) else {
            return;
        };
        let f: Swca = std::mem::transmute(f);
        let mut ap = AccentPolicy { state: if on { 3 } else { 0 }, flags: 0, color: 0, anim: 0 };
        let mut d = CompAttr { attr: 19, data: &mut ap as *mut _ as _, size: std::mem::size_of::<AccentPolicy>() };
        let _ = f(h, &mut d);
    }
}

// ---------------------------------------------------------------- shell
pub fn run_shell(target: &str, args: &str) {
    run_shell_verb(target, args, "open");
}
pub fn run_shell_verb(target: &str, args: &str, verb: &str) {
    let t = HSTRING::from(target);
    let a = HSTRING::from(args);
    let v = HSTRING::from(verb);
    unsafe {
        ShellExecuteW(None, &v, &t, if args.is_empty() { PCWSTR::null() } else { PCWSTR(a.as_ptr()) }, PCWSTR::null(), SW_SHOWNORMAL);
    }
}
/// Pulsa las teclas en orden y las suelta en orden inverso.
pub fn send_keys(keys: &[VIRTUAL_KEY]) {
    let mut v: Vec<INPUT> = Vec::new();
    let key = |k: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: k, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() },
        },
    };
    for &k in keys {
        v.push(key(k, false));
    }
    for &k in keys.iter().rev() {
        v.push(key(k, true));
    }
    unsafe {
        SendInput(&v, std::mem::size_of::<INPUT>() as i32);
    }
}
pub fn confirm(text: &str) -> bool {
    let t = HSTRING::from(text);
    unsafe { MessageBoxW(None, &t, w!("GlassShell"), MB_YESNO | MB_ICONQUESTION | MB_TOPMOST | MB_SETFOREGROUND) == IDYES }
}
pub fn known_path(id: &GUID) -> String {
    unsafe {
        match SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None) {
            Ok(p) => {
                let s = pcwstr_to_string(PCWSTR(p.0));
                CoTaskMemFree(Some(p.0 as _));
                s
            }
            Err(_) => String::new(),
        }
    }
}
pub fn exe_path() -> String {
    std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default()
}
/// %APPDATA%\GlassShell (configuracion) y %LOCALAPPDATA%\GlassShell (cache, registros).
pub fn data_dir() -> String {
    let d = format!("{}\\GlassShell", std::env::var("APPDATA").unwrap_or_else(|_| ".".into()));
    let _ = std::fs::create_dir_all(&d);
    d
}
pub fn local_dir() -> String {
    let d = format!("{}\\GlassShell", std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into()));
    let _ = std::fs::create_dir_all(&d);
    d
}
pub fn format_date(fmt: &str, st: &windows::Win32::Foundation::SYSTEMTIME) -> String {
    let f = HSTRING::from(fmt);
    let mut b = [0u16; 128];
    let n = unsafe { GetDateFormatEx(PCWSTR::null(), ENUM_DATE_FORMATS_FLAGS(0), Some(st), &f, Some(&mut b), None) };
    from_wide(&b[..n.max(0) as usize])
}
pub fn format_time(st: &windows::Win32::Foundation::SYSTEMTIME) -> String {
    let mut b = [0u16; 64];
    let n = unsafe { GetTimeFormatEx(PCWSTR::null(), TIME_NOSECONDS, Some(st), PCWSTR::null(), Some(&mut b)) };
    from_wide(&b[..n.max(0) as usize])
}
pub fn local_time() -> SYSTEMTIME {
    unsafe { windows::Win32::System::SystemInformation::GetLocalTime() }
}
pub fn delete_gdi(o: impl Into<HGDIOBJ>) {
    unsafe {
        let _ = DeleteObject(o.into());
    }
}

// ---------------------------------------------------------------- red (WinHTTP, sin dependencias)
/// GET por HTTPS. Devuelve el cuerpo o una cadena vacia si falla.
pub fn http_get(host: &str, path: &str) -> Vec<u8> {
    http_get_status(host, path).1
}
/// Como http_get pero devuelve tambien el codigo HTTP (0 si no hubo conexion).
pub fn http_get_status(host: &str, path: &str) -> (u32, Vec<u8>) {
    use windows::Win32::Networking::WinHttp::*;
    let mut out = Vec::new();
    let mut code = 0u32;
    unsafe {
        let agent = HSTRING::from(format!("GlassShell/{}", env!("CARGO_PKG_VERSION")));
        let s = WinHttpOpen(&agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0);
        if s.is_null() {
            return (0, out);
        }
        let _ = WinHttpSetTimeouts(s, 8000, 8000, 10000, 20000);
        let h = HSTRING::from(host);
        let c = WinHttpConnect(s, &h, INTERNET_DEFAULT_HTTPS_PORT, 0);
        if !c.is_null() {
            let p = HSTRING::from(path);
            let r = WinHttpOpenRequest(c, w!("GET"), &p, PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE);
            if !r.is_null() {
                let hdr = w16("Accept: application/json, */*\r\n");
                if WinHttpSendRequest(r, Some(&hdr), None, 0, 0, 0).is_ok() && WinHttpReceiveResponse(r, std::ptr::null_mut()).is_ok() {
                    let mut status = 0u32;
                    let mut sz = 4u32;
                    let _ = WinHttpQueryHeaders(
                        r,
                        WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                        PCWSTR::null(),
                        Some(&mut status as *mut _ as _),
                        &mut sz,
                        std::ptr::null_mut(),
                    );
                    code = status;
                    if status == 200 {
                        loop {
                            let mut avail = 0u32;
                            if WinHttpQueryDataAvailable(r, &mut avail).is_err() || avail == 0 {
                                break;
                            }
                            let start = out.len();
                            out.resize(start + avail as usize, 0);
                            let mut read = 0u32;
                            if WinHttpReadData(r, out[start..].as_mut_ptr() as _, avail, &mut read).is_err() {
                                out.truncate(start);
                                break;
                            }
                            out.truncate(start + read as usize);
                        }
                    }
                }
                let _ = WinHttpCloseHandle(r);
            }
            let _ = WinHttpCloseHandle(c);
        }
        let _ = WinHttpCloseHandle(s);
    }
    (code, out)
}
/// GET de una URL completa (https://host/ruta), siguiendo redirecciones (WinHTTP lo hace solo).
pub fn http_get_url(url: &str) -> Vec<u8> {
    let rest = url.strip_prefix("https://").unwrap_or(url);
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    http_get(host, path)
}
pub fn url_encode(s: &str) -> String {
    let mut r = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            r.push(b as char);
        } else {
            r.push_str(&format!("%{b:02X}"));
        }
    }
    r
}
