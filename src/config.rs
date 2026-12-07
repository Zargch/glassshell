// Configuracion en %APPDATA%\GlassShell\config.ini (se puede editar a mano o desde Ajustes).
use crate::util::*;
use windows::Win32::System::WindowsProgramming::*;
use windows::core::HSTRING;

#[derive(Clone)]
pub struct Config {
    pub font: String,
    pub font_display: String,
    pub glass_opacity: i32, // 0 = vidrio transparente, 100 = tenido
    pub menubar: bool,
    pub menubar_autohide: bool, // barra e isla se esconden mientras se usa una app
    pub dock: bool,
    pub dock_icon: i32,
    pub dock_magnify: f32, // 1.0 = sin ampliacion
    pub dock_autohide: bool,
    pub dock_hide_with_apps: bool,
    pub dock_background: bool,
    pub hide_taskbar: bool,
    pub squircle: bool,
    pub sync_taskbar: bool, // el dock copia los anclados de la barra de tareas
    pub hide_on_fullscreen: bool,
    pub pinned: Vec<String>,
    pub hk_search: String,
    pub hk_apps: String,
    pub island: bool,
    pub weather_city: String,
    pub lat: f64,
    pub lon: f64,
    pub has_loc: bool,
    pub fahrenheit: bool,
    pub check_updates: bool,
    pub skip_version: String,
    pub welcomed: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            font: "Segoe UI Variable Text".into(),
            font_display: "Segoe UI Variable Display".into(),
            glass_opacity: 35,
            menubar: true,
            menubar_autohide: true,
            dock: true,
            dock_icon: 52,
            dock_magnify: 1.7,
            dock_autohide: false,
            dock_hide_with_apps: true,
            dock_background: false,
            hide_taskbar: true,
            squircle: true,
            sync_taskbar: true,
            hide_on_fullscreen: true,
            pinned: vec!["*default*".into()],
            hk_search: "Alt+Space".into(),
            hk_apps: "Alt+F1".into(),
            island: true,
            weather_city: String::new(),
            lat: 0.0,
            lon: 0.0,
            has_loc: false,
            fahrenheit: false,
            check_updates: true,
            skip_version: String::new(),
            welcomed: false,
        }
    }
}

pub static CFG: Ui<Option<Config>> = Ui::new(None);
pub fn cfg() -> &'static mut Config {
    CFG.get().get_or_insert_with(Config::default)
}

pub fn ini_path() -> String {
    format!("{}\\config.ini", data_dir())
}
pub fn ini_str(sec: &str, key: &str, def: &str) -> String {
    let mut buf = vec![0u16; 4096];
    let n = unsafe { GetPrivateProfileStringW(&HSTRING::from(sec), &HSTRING::from(key), &HSTRING::from(def), Some(&mut buf), &HSTRING::from(ini_path())) };
    String::from_utf16_lossy(&buf[..n as usize])
}
pub fn ini_int(sec: &str, key: &str, def: i32) -> i32 {
    ini_str(sec, key, &def.to_string()).trim().parse().unwrap_or(def)
}
fn ini_bool(sec: &str, key: &str, def: bool) -> bool {
    ini_int(sec, key, def as i32) != 0
}
pub fn ini_set(sec: &str, key: &str, v: &str) {
    unsafe {
        let _ = WritePrivateProfileStringW(&HSTRING::from(sec), &HSTRING::from(key), &HSTRING::from(v), &HSTRING::from(ini_path()));
    }
}
fn ini_clear_section(sec: &str) {
    unsafe {
        let _ = WritePrivateProfileStringW(&HSTRING::from(sec), None, None, &HSTRING::from(ini_path()));
    }
}

pub fn load() {
    let fresh = !std::path::Path::new(&ini_path()).exists();
    let d = Config::default();
    let mut c = Config {
        font: ini_str("General", "font", &d.font),
        font_display: ini_str("General", "font_display", &d.font_display),
        glass_opacity: ini_int("General", "glass_opacity", d.glass_opacity).clamp(0, 100),
        hide_taskbar: ini_bool("General", "hide_taskbar", d.hide_taskbar),
        hide_on_fullscreen: ini_bool("General", "hide_on_fullscreen", d.hide_on_fullscreen),
        hk_search: ini_str("General", "hotkey_search", &d.hk_search),
        hk_apps: ini_str("General", "hotkey_apps", &d.hk_apps),
        welcomed: ini_bool("General", "welcomed", false),
        menubar: ini_bool("MenuBar", "enabled", d.menubar),
        menubar_autohide: ini_bool("MenuBar", "autohide", d.menubar_autohide),
        dock: ini_bool("Dock", "enabled", d.dock),
        dock_icon: ini_int("Dock", "icon_size", d.dock_icon).clamp(32, 96),
        dock_magnify: ini_int("Dock", "magnification", 170).clamp(100, 250) as f32 / 100.0,
        dock_autohide: ini_bool("Dock", "autohide", d.dock_autohide),
        dock_hide_with_apps: ini_bool("Dock", "hide_with_apps", d.dock_hide_with_apps),
        dock_background: ini_bool("Dock", "background", d.dock_background),
        squircle: ini_bool("Dock", "squircle_icons", d.squircle),
        sync_taskbar: ini_bool("Dock", "sync_taskbar", d.sync_taskbar),
        island: ini_bool("Island", "enabled", d.island),
        weather_city: ini_str("Weather", "city", ""),
        fahrenheit: ini_bool("Weather", "fahrenheit", false),
        check_updates: ini_bool("Update", "check", true),
        skip_version: ini_str("Update", "skip", ""),
        ..d
    };
    let n = ini_int("Dock", "count", -1);
    c.pinned = if n < 0 {
        vec!["*default*".into()]
    } else {
        (0..n).map(|i| ini_str("Dock", &format!("pin{i}"), "")).filter(|s| !s.is_empty()).collect()
    };
    let (la, lo) = (ini_str("Weather", "latitude", ""), ini_str("Weather", "longitude", ""));
    if let (Ok(a), Ok(b)) = (la.trim().parse::<f64>(), lo.trim().parse::<f64>()) {
        c.lat = a;
        c.lon = b;
        c.has_loc = true;
    }
    *CFG.get() = Some(c);
    if fresh {
        save();
    }
}

pub fn save() {
    let c = cfg();
    ini_set("General", "font", &c.font);
    ini_set("General", "font_display", &c.font_display);
    ini_set("General", "glass_opacity", &c.glass_opacity.to_string());
    ini_set("General", "hide_taskbar", &(c.hide_taskbar as i32).to_string());
    ini_set("General", "hide_on_fullscreen", &(c.hide_on_fullscreen as i32).to_string());
    ini_set("General", "hotkey_search", &c.hk_search);
    ini_set("General", "hotkey_apps", &c.hk_apps);
    ini_set("General", "welcomed", &(c.welcomed as i32).to_string());
    ini_set("MenuBar", "enabled", &(c.menubar as i32).to_string());
    ini_set("MenuBar", "autohide", &(c.menubar_autohide as i32).to_string());
    ini_set("Island", "enabled", &(c.island as i32).to_string());
    ini_set("Weather", "city", &c.weather_city);
    ini_set("Weather", "fahrenheit", &(c.fahrenheit as i32).to_string());
    if c.has_loc {
        ini_set("Weather", "latitude", &format!("{:.4}", c.lat));
        ini_set("Weather", "longitude", &format!("{:.4}", c.lon));
    }
    ini_set("Update", "check", &(c.check_updates as i32).to_string());
    ini_set("Update", "skip", &c.skip_version);
    save_dock();
}

pub fn save_dock() {
    let c = cfg();
    ini_clear_section("Dock");
    ini_set("Dock", "enabled", &(c.dock as i32).to_string());
    ini_set("Dock", "icon_size", &c.dock_icon.to_string());
    ini_set("Dock", "magnification", &((c.dock_magnify * 100.0).round() as i32).to_string());
    ini_set("Dock", "autohide", &(c.dock_autohide as i32).to_string());
    ini_set("Dock", "hide_with_apps", &(c.dock_hide_with_apps as i32).to_string());
    ini_set("Dock", "background", &(c.dock_background as i32).to_string());
    ini_set("Dock", "squircle_icons", &(c.squircle as i32).to_string());
    ini_set("Dock", "sync_taskbar", &(c.sync_taskbar as i32).to_string());
    if c.pinned.first().map(|s| s.as_str()) != Some("*default*") {
        ini_set("Dock", "count", &c.pinned.len().to_string());
        for (i, p) in c.pinned.iter().enumerate() {
            ini_set("Dock", &format!("pin{i}"), p);
        }
    }
}
