// "Ahora suena": lee la sesion multimedia actual de Windows (Spotify, navegadores, reproductores)
// en un hilo propio. Solo trabaja cuando Windows avisa un cambio; la caratula se decodifica una vez
// por cancion a 128 px.
use crate::shell;
use crate::surface::WM_APP_MEDIA;
use crate::util::*;
use std::sync::{Condvar, Mutex};
use std::time::Duration;
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::*;
use windows::Storage::Streams::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::core::Interface;

#[derive(Clone, Default)]
pub struct Snap {
    pub has: bool,
    pub playing: bool,
    pub track_changed: bool,
    pub title: String,
    pub artist: String,
    pub app: String,
    pub aumid: String,
    pub pos: f64,
    pub dur: f64,
    pub pos_tick: u32,
    pub art: Vec<u8>, // PBGRA art_px x art_px
    pub art_px: u32,
    pub version: u32,
    pub color: (f32, f32, f32),
}

static SNAP: Mutex<Option<Snap>> = Mutex::new(None);
static DIRTY: Mutex<bool> = Mutex::new(true);
static CV: Condvar = Condvar::new();

fn signal() {
    *DIRTY.lock().unwrap() = true;
    CV.notify_one();
}

fn decode_art(wic: &IWICImagingFactory, bytes: &[u8], out: &mut Snap) {
    out.art.clear();
    out.art_px = 0;
    if bytes.is_empty() {
        return;
    }
    let r: Option<()> = (|| unsafe {
        let st = wic.CreateStream().ok()?;
        st.InitializeFromMemory(bytes).ok()?;
        let dec = wic.CreateDecoderFromStream(&st, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        let fr = dec.GetFrame(0).ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        fr.GetSize(&mut w, &mut h).ok()?;
        // recorte cuadrado centrado (algunas apps entregan la caratula con bandas)
        let side = w.min(h);
        let cl = wic.CreateBitmapClipper().ok()?;
        let rc = WICRect { X: ((w - side) / 2) as i32, Y: ((h - side) / 2) as i32, Width: side as i32, Height: side as i32 };
        cl.Initialize(&fr, &rc).ok()?;
        const PX: u32 = 128;
        let sc = wic.CreateBitmapScaler().ok()?;
        sc.Initialize(&cl, PX, PX, WICBitmapInterpolationModeHighQualityCubic).ok()?;
        let cv = wic.CreateFormatConverter().ok()?;
        cv.Initialize(&sc, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let mut px = vec![0u8; (PX * PX * 4) as usize];
        cv.CopyPixels(std::ptr::null(), PX * 4, &mut px).ok()?;
        // color dominante (con saturacion) para tenir el ecualizador
        let (mut r, mut g, mut b, mut ws) = (0.0f64, 0.0, 0.0, 0.0);
        for p in px.chunks(16) {
            let (bb, gg, rr) = (p[0] as f64, p[1] as f64, p[2] as f64);
            let mx = rr.max(gg).max(bb);
            let mn = rr.min(gg).min(bb);
            let wt = if mx > 0.0 { (mx - mn) / mx } else { 0.0 } * (mx / 255.0) + 0.02;
            r += rr * wt;
            g += gg * wt;
            b += bb * wt;
            ws += wt;
        }
        out.color = ((r / ws / 255.0) as f32, (g / ws / 255.0) as f32, (b / ws / 255.0) as f32);
        out.art = px;
        out.art_px = PX;
        Some(())
    })();
    if r.is_none() {
        out.art.clear();
        out.art_px = 0;
    }
}

fn read_thumb(props: &GlobalSystemMediaTransportControlsSessionMediaProperties) -> Vec<u8> {
    let r: windows::core::Result<Vec<u8>> = (|| {
        let th = props.Thumbnail()?;
        let st = th.OpenReadAsync()?.join()?;
        let size = st.Size()? as u32;
        if size == 0 || size > 8 * 1024 * 1024 {
            return Ok(Vec::new());
        }
        let input: IInputStream = st.cast()?;
        let rd = DataReader::CreateDataReader(&input)?;
        let n = rd.LoadAsync(size)?.join()?;
        let mut buf = vec![0u8; n as usize];
        rd.ReadBytes(&mut buf)?;
        Ok(buf)
    })();
    r.unwrap_or_default()
}

const TICKS_PER_SEC: f64 = 10_000_000.0;

/// Avisa al hilo de trabajo cuando Windows cambia algo de la sesion multimedia.
fn handler<S: windows::core::RuntimeType + 'static, A: windows::core::RuntimeType + 'static>() -> TypedEventHandler<S, A> {
    TypedEventHandler::new(|_, _| {
        signal();
        Ok(())
    })
}

fn worker() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let Ok(wic) = (unsafe { CoCreateInstance::<_, IWICImagingFactory>(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }) else { return };
    let Ok(mgr) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync().and_then(|op| op.join()) else { return };
    let _ = mgr.CurrentSessionChanged(&handler::<GlobalSystemMediaTransportControlsSessionManager, CurrentSessionChangedEventArgs>());
    let mut session: Option<GlobalSystemMediaTransportControlsSession> = None;
    let mut tokens = (0i64, 0i64, 0i64);
    let mut need_hook = true;
    let mut last_key = String::new();
    let mut version = 0u32;
    loop {
        {
            let g = DIRTY.lock().unwrap();
            let (mut g, _) = CV.wait_timeout_while(g, Duration::from_secs(30), |d| !*d).unwrap();
            *g = false;
        }
        let cur = mgr.GetCurrentSession().ok();
        if need_hook || cur != session {
            if let Some(s) = &session {
                let _ = s.RemoveMediaPropertiesChanged(tokens.0);
                let _ = s.RemovePlaybackInfoChanged(tokens.1);
                let _ = s.RemoveTimelinePropertiesChanged(tokens.2);
            }
            session = cur;
            if let Some(s) = &session {
                type S = GlobalSystemMediaTransportControlsSession;
                tokens.0 = s.MediaPropertiesChanged(&handler::<S, MediaPropertiesChangedEventArgs>()).unwrap_or(0);
                tokens.1 = s.PlaybackInfoChanged(&handler::<S, PlaybackInfoChangedEventArgs>()).unwrap_or(0);
                tokens.2 = s.TimelinePropertiesChanged(&handler::<S, TimelinePropertiesChangedEventArgs>()).unwrap_or(0);
            }
            need_hook = false;
        }
        let mut n = SNAP.lock().unwrap().clone().unwrap_or_default();
        n.track_changed = false;
        match &session {
            None => {
                n = Snap { version: n.version, ..Default::default() };
                last_key.clear();
            }
            Some(s) => {
                let got = (|| -> windows::core::Result<_> {
                    let props = s.TryGetMediaPropertiesAsync()?.join()?;
                    let pb = s.GetPlaybackInfo()?;
                    let tl = s.GetTimelineProperties()?;
                    Ok((props, pb, tl))
                })();
                // mientras la app cambia de cancion o se cierra, Windows puede no tener datos
                let Ok((props, pb, tl)) = got else {
                    need_hook = true;
                    std::thread::sleep(Duration::from_millis(500));
                    signal();
                    continue;
                };
                n.has = true;
                n.playing = pb.PlaybackStatus().map(|s| s == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing).unwrap_or(false);
                n.title = props.Title().map(|h| h.to_string_lossy()).unwrap_or_default();
                n.artist = props.Artist().map(|h| h.to_string_lossy()).unwrap_or_default();
                let aumid = s.SourceAppUserModelId().map(|h| h.to_string_lossy()).unwrap_or_default();
                n.aumid = aumid.clone();
                n.app = crate::apps::display_name(&aumid, "");
                let start = tl.StartTime().map(|t| t.duration).unwrap_or(0);
                let end = tl.EndTime().map(|t| t.duration).unwrap_or(0);
                let posv = tl.Position().map(|t| t.duration).unwrap_or(0);
                n.dur = (end - start) as f64 / TICKS_PER_SEC;
                let mut pos = (posv - start) as f64 / TICKS_PER_SEC;
                if n.playing {
                    // la posicion se informa con retraso: se lleva hasta "ahora"
                    if let Ok(lu) = tl.LastUpdatedTime() {
                        let now = filetime_now();
                        let since = (now - lu.universal_time) as f64 / TICKS_PER_SEC;
                        if since > 0.0 && since < 3600.0 {
                            pos += since;
                        }
                    }
                }
                n.pos = pos.max(0.0).min(if n.dur > 0.0 { n.dur } else { pos.max(0.0) });
                n.pos_tick = tick();
                let key = format!("{}|{}", n.title, n.artist);
                if key != last_key {
                    last_key = key;
                    let bytes = read_thumb(&props);
                    decode_art(&wic, &bytes, &mut n);
                    version += 1;
                    n.version = version;
                    n.track_changed = true;
                }
            }
        }
        *SNAP.lock().unwrap() = Some(n);
        shell::post(WM_APP_MEDIA, 0, 0);
    }
}

fn filetime_now() -> i64 {
    let ft = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    ((ft.dwHighDateTime as i64) << 32) | ft.dwLowDateTime as i64
}

pub fn start() {
    std::thread::spawn(worker);
}

/// Copia del estado actual; la marca "cancion nueva" se entrega una sola vez.
/// (titulo, artista, sonando) sin consumir el aviso de cambio ni la caratula.
pub fn now_playing() -> Option<(String, String, bool)> {
    let g = SNAP.lock().unwrap();
    g.as_ref().filter(|s| s.has).map(|s| (s.title.clone(), s.artist.clone(), s.playing))
}

pub fn get() -> Snap {
    let mut g = SNAP.lock().unwrap();
    let Some(s) = g.as_mut() else { return Snap::default() };
    let c = s.clone();
    s.track_changed = false;
    s.art = Vec::new(); // los pixeles se entregan una vez (la isla crea su bitmap)
    c
}

/// Trae al frente la app que esta sonando (o la abre si no tiene ventana).
pub fn focus_source(aumid: &str, title: &str) {
    let aumid = lower(aumid);
    if aumid.is_empty() {
        return;
    }
    let is_exe = aumid.ends_with(".exe");
    let browsers = [
        ("chrome", "chrome.exe"),
        ("msedge", "msedge.exe"),
        ("brave", "brave.exe"),
        ("opera", "opera.exe"),
        ("vivaldi", "vivaldi.exe"),
        ("308046b0af4a39cb", "firefox.exe"),
        ("firefox", "firefox.exe"),
    ];
    let browser = browsers.iter().find(|b| b.0 == aumid).map(|b| b.1);
    let base = |e: &str| lower(file_name(e));
    let mut exact = Vec::new();
    let mut same = Vec::new();
    for r in crate::apps::enum_running() {
        if lower(&r.aumid) == aumid {
            exact.push(r.hwnd);
        } else if (is_exe && base(&r.exe) == aumid) || browser.is_some_and(|b| base(&r.exe) == b) {
            if !title.is_empty() && icontains(&r.title, title) {
                same.insert(0, r.hwnd);
            } else {
                same.push(r.hwnd);
            }
        }
    }
    if let Some(&h) = exact.first().or(same.first()) {
        return activate_window(h);
    }
    if let Some(a) = crate::apps::match_app(&aumid, "") {
        return crate::apps::launch(a, false);
    }
    if is_exe {
        if let Some(a) = crate::apps::apps().iter().find(|a| !a.exe.is_empty() && base(&a.exe) == aumid) {
            crate::apps::launch(a, false);
        }
    }
}
