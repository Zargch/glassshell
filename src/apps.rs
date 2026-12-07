// Catalogo de apps (shell:AppsFolder = todas, Win32 y de la Store), ventanas abiertas y anclados.
use crate::util::*;
use std::collections::HashMap;
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::StructuredStorage::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::PropertiesSystem::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Interface, PCWSTR, PWSTR, w};

#[derive(Clone, Default, Debug)]
pub struct AppInfo {
    pub name: String,  // nombre visible
    pub id: String,    // nombre de analisis dentro de shell:AppsFolder
    pub exe: String,   // ruta del exe en minusculas (si se conoce)
    pub aumid: String, // AppUserModelID en minusculas (si se conoce)
}
impl AppInfo {
    pub fn shell_path(&self) -> String {
        format!("shell:AppsFolder\\{}", self.id)
    }
}

pub static APPS: Ui<Vec<AppInfo>> = Ui::new(Vec::new());
pub static READY: Ui<bool> = Ui::new(false);
pub fn apps() -> &'static Vec<AppInfo> {
    APPS.get()
}

// ---------------------------------------------------------------- catalogo
pub fn resolve_known_folder(p: &str) -> String {
    if p.len() < 39 || !p.starts_with('{') {
        return String::new();
    }
    let Some(close) = p.find('}') else { return String::new() };
    unsafe {
        let Ok(g) = CLSIDFromString(&HSTRING::from(&p[..=close])) else { return String::new() };
        let base = known_path(&g);
        if base.is_empty() { String::new() } else { format!("{base}{}", &p[close + 1..]) }
    }
}

fn skip_app(name: &str, id: &str) -> bool {
    let ln = lower(name);
    const WORDS: [&str; 10] = ["uninstall", "desinstal", "readme", "léame", "release notes", "documentation", "license", "licencia", "website", "sitio web"];
    if WORDS.iter().any(|w| ln.contains(w)) {
        return true;
    }
    [".url", ".chm", ".txt", ".pdf", ".htm", ".html", ".ini", ".log", ".rtf"].iter().any(|e| ends_with_ci(id, e))
}

fn take_pwstr(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = unsafe { p.to_string().unwrap_or_default() };
    unsafe { CoTaskMemFree(Some(p.0 as _)) };
    s
}

fn catalog_thread() {
    let mut out: Vec<AppInfo> = Vec::new();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if let Ok(folder) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) {
            if let Ok(en) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) {
                loop {
                    let mut items = [None];
                    if en.Next(&mut items, None).is_err() {
                        break;
                    }
                    let Some(it) = items[0].take() else { break };
                    let name = it.GetDisplayName(SIGDN_NORMALDISPLAY).map(take_pwstr).unwrap_or_default();
                    let parse = it.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).map(take_pwstr).unwrap_or_default();
                    if name.is_empty() || parse.is_empty() || skip_app(&name, &parse) {
                        continue;
                    }
                    let mut a = AppInfo { name, id: parse, ..Default::default() };
                    let resolved = resolve_known_folder(&a.id);
                    if ends_with_ci(&resolved, ".exe") {
                        a.exe = lower(&resolved);
                    } else if !a.id.contains('\\') && !a.id.contains(':') {
                        a.aumid = lower(&a.id);
                    }
                    if a.exe.is_empty() {
                        if let Ok(it2) = it.cast::<IShellItem2>() {
                            if let Ok(t) = it2.GetString(&PKEY_LINK_TARGET) {
                                let t = take_pwstr(t);
                                if ends_with_ci(&t, ".exe") {
                                    a.exe = lower(&t);
                                }
                            }
                        }
                    }
                    out.push(a);
                }
            }
        }
        out.sort_by(|a, b| {
            let (x, y) = (w16(&a.name), w16(&b.name));
            match CompareStringEx(PCWSTR::null(), LINGUISTIC_IGNORECASE, &x, &y, None, None, None) {
                COMPARESTRING_RESULT(1) => std::cmp::Ordering::Less,
                COMPARESTRING_RESULT(3) => std::cmp::Ordering::Greater,
                _ => std::cmp::Ordering::Equal,
            }
        });
        CoUninitialize();
    }
    crate::shell::ui_call(move || {
        *APPS.get() = out;
        *READY.get() = true;
        crate::shell::on_catalog();
    });
}

pub fn start_catalog() {
    std::thread::spawn(catalog_thread);
}

pub fn find_app(id: &str) -> Option<&'static AppInfo> {
    apps().iter().find(|a| a.id.eq_ignore_ascii_case(id))
}
pub fn match_app(aumid: &str, exe: &str) -> Option<&'static AppInfo> {
    if !aumid.is_empty() {
        if let Some(a) = apps().iter().find(|a| a.aumid == aumid) {
            return Some(a);
        }
    }
    if !exe.is_empty() {
        return apps().iter().find(|a| a.exe == exe);
    }
    None
}
/// Nombre legible de una app a partir de su AUMID o su exe (para la isla y el mezclador).
pub fn display_name(aumid: &str, exe: &str) -> String {
    if let Some(a) = match_app(&lower(aumid), &lower(exe)) {
        return a.name.clone();
    }
    if !exe.is_empty() {
        let d = file_description(exe);
        if !d.trim().is_empty() {
            return d.trim().to_string();
        }
    }
    let base = if exe.is_empty() { aumid.rsplit('!').next().unwrap_or(aumid) } else { file_name(exe) };
    let base = base.trim_end_matches(".exe").trim_end_matches(".EXE");
    let mut c = base.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}
pub fn launch(a: &AppInfo, admin: bool) {
    if admin && !a.exe.is_empty() {
        run_shell_verb(&a.exe, "", "runas");
    } else {
        run_shell(&a.shell_path(), "");
    }
}

/// Busqueda: empieza por > empieza una palabra > contiene > iniciales ("vsc" = Visual Studio Code).
pub fn search(q: &str) -> Vec<&'static AppInfo> {
    let lq = lower(q);
    let mut r: Vec<(i32, &'static AppInfo)> = Vec::new();
    for a in apps() {
        let ln = lower(&a.name);
        let score = if ln.starts_with(&lq) {
            0
        } else if ln.contains(&format!(" {lq}")) {
            1
        } else if icontains(&a.name, q) {
            2
        } else {
            let mut ini = String::new();
            let mut start = true;
            for c in ln.chars() {
                if start && c.is_alphanumeric() {
                    ini.push(c);
                }
                start = !c.is_alphanumeric();
            }
            if ini.starts_with(&lq) { 3 } else { -1 }
        };
        if score >= 0 {
            r.push((score, a));
        }
    }
    r.sort_by_key(|x| x.0);
    r.into_iter().map(|x| x.1).collect()
}

// ---------------------------------------------------------------- ventanas abiertas
pub struct RunningWin {
    pub hwnd: HWND,
    pub key: String,
    pub exe: String,
    pub aumid: String,
    pub title: String,
}

pub fn exe_of_pid(pid: u32) -> String {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let r = if QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok() {
            lower(&String::from_utf16_lossy(&buf[..n as usize]))
        } else {
            String::new()
        };
        let _ = CloseHandle(p);
        r
    }
}
pub fn exe_of_window(h: HWND) -> String {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    exe_of_pid(pid)
}

// apps empaquetadas (Store) a veces no publican el ID en la ventana; el proceso si lo conoce
fn process_aumid(h: HWND) -> String {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buf = [0u16; 512];
        let mut n = 512u32;
        let r = if GetApplicationUserModelId(p, &mut n, Some(PWSTR(buf.as_mut_ptr()))) == ERROR_SUCCESS {
            lower(&from_wide(&buf))
        } else {
            String::new()
        };
        let _ = CloseHandle(p);
        r
    }
}

pub fn aumid_of_window(h: HWND) -> String {
    let mut r = String::new();
    unsafe {
        if let Ok(ps) = SHGetPropertyStoreForWindow::<IPropertyStore>(h) {
            if let Ok(mut pv) = ps.GetValue(&PKEY_AUMID) {
                if let Ok(s) = PropVariantToStringAlloc(&pv) {
                    r = lower(&take_pwstr(s));
                }
                let _ = PropVariantClear(&mut pv);
            }
        }
    }
    if r.is_empty() || match_app(&r, "").is_none() {
        let pr = process_aumid(h);
        if !pr.is_empty() {
            r = pr;
        }
    }
    r
}

pub fn is_app_window(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() || is_own_window(h) {
            return false;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongW(h, GWL_EXSTYLE) as u32);
        let appw = ex.contains(WS_EX_APPWINDOW);
        if GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) && !appw {
            return false;
        }
        if ex.contains(WS_EX_TOOLWINDOW) && !appw {
            return false;
        }
        if ex.contains(WS_EX_NOACTIVATE) && !appw {
            return false;
        }
        let mut cloaked = 0i32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
        if cloaked != 0 || GetWindowTextLengthW(h) == 0 {
            return false;
        }
        let cls = class_name(h);
        !["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "Windows.UI.Core.CoreWindow"].contains(&cls.as_str())
    }
}

pub fn enum_running() -> Vec<RunningWin> {
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> windows::core::BOOL {
        let out = unsafe { &mut *(lp.0 as *mut Vec<RunningWin>) };
        if is_app_window(h) {
            let exe = exe_of_window(h);
            let mut aumid = aumid_of_window(h);
            if aumid.is_empty() && exe.ends_with("\\explorer.exe") {
                aumid = "microsoft.windows.explorer".into();
            }
            let key = if aumid.is_empty() { exe.clone() } else { aumid.clone() };
            out.push(RunningWin { hwnd: h, key, exe, aumid, title: window_text(h) });
        }
        TRUE
    }
    let mut out: Vec<RunningWin> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut out as *mut _ as isize));
    }
    out
}

pub fn file_description(exe: &str) -> String {
    use windows::Win32::Storage::FileSystem::*;
    unsafe {
        let p = HSTRING::from(exe);
        let n = GetFileVersionInfoSizeW(&p, None);
        if n == 0 {
            return String::new();
        }
        let mut buf = vec![0u8; n as usize];
        if GetFileVersionInfoW(&p, None, n, buf.as_mut_ptr() as _).is_err() {
            return String::new();
        }
        let mut tr: *mut u16 = std::ptr::null_mut();
        let mut len = 0u32;
        if !VerQueryValueW(buf.as_ptr() as _, w!("\\VarFileInfo\\Translation"), &mut tr as *mut _ as _, &mut len).as_bool() || len < 4 {
            return String::new();
        }
        let q = HSTRING::from(format!("\\StringFileInfo\\{:04x}{:04x}\\FileDescription", *tr, *tr.add(1)));
        let mut v: *mut u16 = std::ptr::null_mut();
        let mut vl = 0u32;
        if VerQueryValueW(buf.as_ptr() as _, &q, &mut v as *mut _ as _, &mut vl).as_bool() && vl > 1 {
            return pcwstr_to_string(PCWSTR(v));
        }
        String::new()
    }
}

/// Nombre visible de la app de una ventana (catalogo > descripcion del exe > nombre del exe).
pub fn app_name_for_window(h: HWND) -> String {
    static CACHE: Ui<Option<HashMap<String, String>>> = Ui::new(None);
    let cache = CACHE.get().get_or_insert_with(HashMap::new);
    let exe = exe_of_window(h);
    let mut aumid = aumid_of_window(h);
    if aumid.is_empty() && exe.ends_with("\\explorer.exe") {
        aumid = "microsoft.windows.explorer".into();
    }
    if let Some(a) = match_app(&aumid, &exe) {
        return a.name.clone();
    }
    if exe.is_empty() {
        return String::new();
    }
    if let Some(n) = cache.get(&exe) {
        return n.clone();
    }
    let mut d = file_description(&exe);
    if d.is_empty() {
        let b = file_name(&exe);
        d = b.strip_suffix(".exe").unwrap_or(b).to_string();
        if let Some(c) = d.get(..1) {
            d = c.to_uppercase() + &d[1..];
        }
    }
    cache.insert(exe, d.clone());
    d
}

// ---------------------------------------------------------------- anclados de la barra de tareas
fn link_aumid(lnk: &str) -> String {
    unsafe {
        let Ok(it) = SHCreateItemFromParsingName::<_, _, IShellItem2>(&HSTRING::from(lnk), None) else { return String::new() };
        it.GetString(&PKEY_AUMID).map(|v| lower(&take_pwstr(v))).unwrap_or_default()
    }
}
pub fn link_target(lnk: &str) -> (String, String) {
    unsafe {
        let Ok(sl) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else { return Default::default() };
        let Ok(pf) = sl.cast::<IPersistFile>() else { return Default::default() };
        if pf.Load(&HSTRING::from(lnk), STGM_READ).is_err() {
            return Default::default();
        }
        let mut p = [0u16; 260];
        let mut a = [0u16; 1024];
        let _ = sl.GetPath(&mut p, std::ptr::null_mut(), 0);
        let _ = sl.GetArguments(&mut a);
        (lower(&from_wide(&p)), from_wide(&a))
    }
}

/// Ids del catalogo anclados en la barra de tareas, en su orden real (registro Taskband).
pub fn taskbar_pins() -> Vec<String> {
    let mut raw: Vec<u8> = Vec::new();
    unsafe {
        let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Taskband");
        let mut sz = 0u32;
        if RegGetValueW(HKEY_CURRENT_USER, key, w!("Favorites"), RRF_RT_REG_BINARY, None, None, Some(&mut sz)).is_ok() && sz > 0 {
            raw.resize(sz as usize, 0);
            let _ = RegGetValueW(HKEY_CURRENT_USER, key, w!("Favorites"), RRF_RT_REG_BINARY, None, Some(raw.as_mut_ptr() as _), Some(&mut sz));
        }
    }
    let decode = |off: usize| -> Vec<u16> { raw.get(off..).unwrap_or(&[]).chunks(2).filter(|c| c.len() == 2).map(|c| c[0] as u16 | (c[1] as u16) << 8).collect() };
    let even = decode(0);
    let odd = decode(1);
    let find = |hay: &[u16], needle: &[u16]| hay.windows(needle.len().max(1)).position(|w| w == needle);
    let pos_of = |needle: &str| -> usize {
        let n = w16(needle);
        if let Some(a) = find(&even, &n) {
            return a * 2;
        }
        if let Some(b) = find(&odd, &n) {
            return b * 2 + 1;
        }
        usize::MAX
    };
    let mut found: Vec<(usize, &'static AppInfo)> = Vec::new();
    let mut add = |pos: usize, a: Option<&'static AppInfo>| {
        if let Some(a) = a {
            if !found.iter().any(|f| std::ptr::eq(f.1, a)) {
                found.push((pos, a));
            }
        }
    };
    // 1) accesos directos anclados
    let dir = format!("{}\\Microsoft\\Internet Explorer\\Quick Launch\\User Pinned\\TaskBar", known_path(&FOLDERID_RoamingAppData));
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let fname = e.file_name().to_string_lossy().to_string();
            if !ends_with_ci(&fname, ".lnk") {
                continue;
            }
            let file = format!("{dir}\\{fname}");
            let base = &fname[..fname.len() - 4];
            let mut aumid = link_aumid(&file);
            let (exe, args) = link_target(&file);
            if aumid.is_empty() && (base == "File Explorer" || base == "Explorador de archivos") {
                aumid = "microsoft.windows.explorer".into();
            }
            let mut a = if aumid.is_empty() { None } else { match_app(&aumid, "") };
            if a.is_none() {
                a = apps().iter().find(|x| x.name.eq_ignore_ascii_case(base));
            }
            if a.is_none() && args.is_empty() {
                a = match_app("", &exe);
            }
            add(pos_of(&fname), a);
        }
    }
    // 2) apps de la Store: "Paquete_hash!App"
    for (pass, s) in [&even, &odd].into_iter().enumerate() {
        let ok = |c: u16| char::from_u32(c as u32).is_some_and(|c| c.is_alphanumeric() || c == '.' || c == '-' || c == '_');
        for i in 0..s.len() {
            if s[i] != b'!' as u16 {
                continue;
            }
            let (mut a, mut b) = (i, i + 1);
            while a > 0 && ok(s[a - 1]) {
                a -= 1;
            }
            while b < s.len() && ok(s[b]) {
                b += 1;
            }
            if b == i + 1 || a == i {
                continue;
            }
            let id = String::from_utf16_lossy(&s[a..b]);
            if !id.contains('_') {
                continue;
            }
            add(if pass == 1 { a * 2 + 1 } else { a * 2 }, match_app(&lower(&id), ""));
        }
    }
    found.sort_by_key(|f| f.0);
    found.into_iter().map(|f| f.1.id.clone()).collect()
}

const PKEY_AUMID: windows::Win32::Foundation::PROPERTYKEY =
    windows::Win32::Foundation::PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid: 5 };
const PKEY_LINK_TARGET: windows::Win32::Foundation::PROPERTYKEY =
    windows::Win32::Foundation::PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0xb9b4b3fc_2b51_4a42_b5d8_324146afcf25), pid: 2 };
