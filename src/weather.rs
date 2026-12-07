// Clima de Open-Meteo (https://open-meteo.com, sin clave, datos CC BY 4.0). Se pide en un hilo
// aparte; la isla lo muestra al expandirse.
use crate::config::{self, cfg};
use crate::gfx::*;
use crate::i18n::{spanish, t};
use crate::menu::{self, MenuItem as M};
use crate::shell;
use crate::surface::WM_APP_WEATHER;
use crate::util::*;
use serde_json::Value;
use std::sync::Mutex;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

#[derive(Clone, Default)]
pub struct Hour {
    pub hour: String,
    pub temp: f64,
    pub code: i32,
    pub day: bool,
}
#[derive(Clone, Default)]
pub struct Weather {
    pub ok: bool,
    pub city: String,
    pub err: String,
    pub temp: f64,
    pub tmax: f64,
    pub tmin: f64,
    pub code: i32,
    pub day: bool,
    pub hours: Vec<Hour>,
}

static W: Mutex<Option<Weather>> = Mutex::new(None);

pub fn info() -> Weather {
    W.lock().unwrap().clone().unwrap_or_default()
}

fn lang() -> &'static str {
    if spanish() { "es" } else { "en" }
}

/// Pide el clima de la ubicacion guardada (en segundo plano).
pub fn fetch() {
    let (city, lat, lon, has, fahr) = {
        let c = cfg();
        (c.weather_city.clone(), c.lat, c.lon, c.has_loc, c.fahrenheit)
    };
    std::thread::spawn(move || {
        let mut w = Weather::default();
        if city.is_empty() || !has {
            w.err = t("Clic para elegir tu ciudad", "Click to choose your city").into();
        } else {
            let unit = if fahr { "&temperature_unit=fahrenheit" } else { "" };
            let path = format!(
                "/v1/forecast?latitude={lat:.4}&longitude={lon:.4}&current=temperature_2m,weather_code,is_day\
                 &hourly=temperature_2m,weather_code,is_day&daily=temperature_2m_max,temperature_2m_min\
                 &timezone=auto&forecast_hours=7&forecast_days=1{unit}"
            );
            let body = http_get("api.open-meteo.com", &path);
            match serde_json::from_slice::<Value>(&body) {
                Ok(j) if j.get("current").is_some() => {
                    let cur = &j["current"];
                    w.ok = true;
                    w.city = city.split(',').next().unwrap_or("").trim().to_string();
                    w.temp = cur["temperature_2m"].as_f64().unwrap_or(0.0);
                    w.code = cur["weather_code"].as_i64().unwrap_or(0) as i32;
                    w.day = cur["is_day"].as_i64().unwrap_or(1) != 0;
                    w.tmax = j["daily"]["temperature_2m_max"][0].as_f64().unwrap_or(w.temp);
                    w.tmin = j["daily"]["temperature_2m_min"][0].as_f64().unwrap_or(w.temp);
                    let h = &j["hourly"];
                    let times = h["time"].as_array().cloned().unwrap_or_default();
                    for i in 1..times.len().min(7) {
                        let tm = times[i].as_str().unwrap_or("");
                        w.hours.push(Hour {
                            hour: tm.get(11..13).unwrap_or(tm).to_string(),
                            temp: h["temperature_2m"][i].as_f64().unwrap_or(0.0),
                            code: h["weather_code"][i].as_i64().unwrap_or(0) as i32,
                            day: h["is_day"][i].as_i64().unwrap_or(1) != 0,
                        });
                    }
                }
                _ => w.err = t("Sin conexión", "Offline").into(),
            }
        }
        *W.lock().unwrap() = Some(w);
        shell::post(WM_APP_WEATHER, 0, 0);
    });
}

#[derive(Clone)]
pub struct Place {
    pub label: String,
    pub lat: f64,
    pub lon: f64,
}

/// Busca ciudades por nombre (bloquea: llamar desde un hilo o con el cursor de espera).
pub fn geocode(name: &str) -> Vec<Place> {
    let path = format!("/v1/search?count=8&format=json&language={}&name={}", lang(), url_encode(name));
    let body = http_get("geocoding-api.open-meteo.com", &path);
    let Ok(j) = serde_json::from_slice::<Value>(&body) else { return Vec::new() };
    let mut out = Vec::new();
    for r in j["results"].as_array().cloned().unwrap_or_default() {
        let n = r["name"].as_str().unwrap_or("").to_string();
        if n.is_empty() {
            continue;
        }
        let adm = r["admin1"].as_str().unwrap_or("");
        let ctry = r["country"].as_str().unwrap_or("");
        let mut label = n.clone();
        if !adm.is_empty() && adm != n {
            label += &format!(", {adm}");
        }
        if !ctry.is_empty() {
            label += &format!(", {ctry}");
        }
        out.push(Place { label, lat: r["latitude"].as_f64().unwrap_or(0.0), lon: r["longitude"].as_f64().unwrap_or(0.0) });
    }
    out
}

/// Fija la ubicacion elegida, la guarda y vuelve a pedir el clima.
pub fn set_place(p: &Place) {
    let c = cfg();
    c.weather_city = p.label.clone();
    c.lat = p.lat;
    c.lon = p.lon;
    c.has_loc = true;
    config::save();
    *W.lock().unwrap() = None;
    fetch();
}

/// Pide la ciudad; si hay varias con ese nombre, deja elegir en un menu.
pub fn ask_city() {
    let cur = cfg().weather_city.split(',').next().unwrap_or("").to_string();
    let Some(c) = crate::textinput::input_box(t("Clima", "Weather"), t("Escribe tu ciudad (por ejemplo: Madrid, Bogotá):", "Type your city (e.g. London, Austin):"), &cur) else {
        return;
    };
    if c.trim().is_empty() {
        return;
    }
    let res = geocode(c.trim());
    if res.is_empty() {
        let mut w = Weather::default();
        w.err = format!("{} «{}»", t("No encontré", "Couldn't find"), c.trim());
        *W.lock().unwrap() = Some(w);
        shell::post(WM_APP_WEATHER, 0, 0);
        return;
    }
    if res.len() == 1 {
        return set_place(&res[0]);
    }
    let items = res.into_iter().map(|p| {
        let l = p.label.clone();
        M::act(l, move || set_place(&p))
    });
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    menu::show(items.collect(), pt.x, pt.y, false, None);
}

pub fn text(c: i32) -> &'static str {
    match c {
        0 => t("Despejado", "Clear"),
        1 | 2 => t("Parcialmente nublado", "Partly cloudy"),
        3 => t("Nublado", "Cloudy"),
        45 | 48 => t("Niebla", "Fog"),
        51..=57 => t("Llovizna", "Drizzle"),
        61..=67 | 80..=82 => t("Lluvia", "Rain"),
        71..=77 | 85 | 86 => t("Nieve", "Snow"),
        95.. => t("Tormenta", "Thunderstorm"),
        _ => "—",
    }
}

pub fn unit() -> &'static str {
    if cfg().fahrenheit { "°F" } else { "°" }
}

fn cap_line(rt: &Rt, x0: f32, y0: f32, x1: f32, y1: f32, c: Color, w: f32) {
    let s = round_caps();
    unsafe { rt.DrawLine(pt(x0, y0), pt(x1, y1), &brush(c), w, s.as_ref()) };
}

fn cloud(rt: &Rt, cx: f32, cy: f32, s: f32, c: Color) {
    fill_ellipse(rt, cx - s * 0.16, cy + s * 0.02, s * 0.2, s * 0.2, c);
    fill_ellipse(rt, cx + s * 0.08, cy - s * 0.08, s * 0.26, s * 0.26, c);
    fill_round(rt, rect(cx - s * 0.38, cy + s * 0.02, cx + s * 0.4, cy + s * 0.22), s * 0.1, c);
}

/// Icono del clima dibujado (sol, luna, nubes, lluvia, nieve, tormenta).
pub fn icon(rt: &Rt, code: i32, day: bool, cx: f32, cy: f32, s: f32) {
    let sun = rgba(255, 204, 0, 1.0);
    let white = rgba(255, 255, 255, 1.0);
    let sun_at = |x: f32, y: f32, k: f32| {
        if day {
            fill_ellipse(rt, x, y, s * 0.2 * k, s * 0.2 * k, sun);
            for i in 0..8 {
                let a = i as f32 * 0.785;
                cap_line(rt, x + a.cos() * s * 0.28 * k, y + a.sin() * s * 0.28 * k, x + a.cos() * s * 0.38 * k, y + a.sin() * s * 0.38 * k, sun, s * 0.05 * k);
            }
        } else {
            // luna: un circulo menos otro desplazado
            unsafe {
                let g = &gfx().d2d;
                let (Ok(a), Ok(b)) = (
                    g.CreateEllipseGeometry(&ellipse(x, y, s * 0.24 * k, s * 0.24 * k)),
                    g.CreateEllipseGeometry(&ellipse(x + s * 0.13 * k, y - s * 0.1 * k, s * 0.2 * k, s * 0.2 * k)),
                ) else {
                    return;
                };
                if let Some(p) = make_path(|sk| {
                    let _ = a.CombineWithGeometry(&b, D2D1_COMBINE_MODE_EXCLUDE, None, 0.25, sk);
                }) {
                    rt.FillGeometry(&p, &brush(rgba(236, 236, 245, 1.0)), None);
                }
            }
        }
    };
    if code == 0 {
        return sun_at(cx, cy, 1.1);
    }
    if code <= 2 {
        sun_at(cx - s * 0.14, cy - s * 0.14, 0.8);
        return cloud(rt, cx + s * 0.06, cy + s * 0.04, s * 0.85, white);
    }
    if code == 45 || code == 48 {
        for i in 0..3 {
            let i = i as f32;
            cap_line(rt, cx - s * 0.34 + i * s * 0.05, cy - s * 0.14 + i * s * 0.14, cx + s * 0.34 - i * s * 0.05, cy - s * 0.14 + i * s * 0.14, white, s * 0.07);
        }
        return;
    }
    cloud(rt, cx, cy - s * 0.1, s, if code == 3 { rgba(235, 238, 245, 1.0) } else { white });
    let y0 = cy + s * 0.2;
    if (51..=67).contains(&code) || (80..=82).contains(&code) {
        for i in -1..=1 {
            let i = i as f32;
            cap_line(rt, cx + i * s * 0.18 + s * 0.04, y0, cx + i * s * 0.18 - s * 0.04, y0 + s * 0.18, rgba(90, 200, 255, 1.0), s * 0.06);
        }
    } else if (71..=77).contains(&code) || code == 85 || code == 86 {
        for i in -1..=1 {
            fill_ellipse(rt, cx + i as f32 * s * 0.18, y0 + s * 0.1, s * 0.045, s * 0.045, white);
        }
    } else if code >= 95 {
        if let Some(b) = make_path(|k| unsafe {
            k.BeginFigure(pt(cx + s * 0.04, y0 - s * 0.02), D2D1_FIGURE_BEGIN_FILLED);
            for (x, y) in [(-0.1, 0.14), (0.0, 0.14), (-0.06, 0.3), (0.12, 0.08), (0.02, 0.08)] {
                k.AddLine(pt(cx + s * x, y0 + s * y));
            }
            k.EndFigure(D2D1_FIGURE_END_CLOSED);
        }) {
            unsafe { rt.FillGeometry(&b, &brush(sun), None) };
        }
    }
}
