// Volumen: escucha la salida de audio predeterminada (para el aviso de la isla) y lee/ajusta el
// volumen general y el de cada app que esta sonando (mezclador de la isla).
use crate::shell;
use crate::surface::WM_APP_VOLUME;
use crate::util::*;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::core::{GUID, Interface, implement};

#[implement(IAudioEndpointVolumeCallback)]
struct Cb;
impl IAudioEndpointVolumeCallback_Impl for Cb_Impl {
    fn OnNotify(&self, d: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> windows::core::Result<()> {
        if let Some(d) = unsafe { d.as_ref() } {
            shell::post(WM_APP_VOLUME, (d.fMasterVolume * 100.0).round() as usize, d.bMuted.0 as isize);
        }
        Ok(())
    }
}

struct State {
    dev_id: String,
    name: String,
    vol: Option<IAudioEndpointVolume>,
    cb: Option<IAudioEndpointVolumeCallback>,
    sessions: Option<IAudioSessionManager2>,
}
static ST: Ui<State> = Ui::new(State { dev_id: String::new(), name: String::new(), vol: None, cb: None, sessions: None });

const FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };

/// Engancha la salida predeterminada; si cambio (auriculares, HDMI...) se vuelve a enganchar.
pub fn hook() {
    let s = ST.get();
    unsafe {
        let Ok(en) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return };
        let Ok(dev) = en.GetDefaultAudioEndpoint(eRender, eConsole) else { return };
        let id = dev.GetId().map(|p| {
            let r = pcwstr_to_string(windows::core::PCWSTR(p.0));
            CoTaskMemFree(Some(p.0 as _));
            r
        });
        let id = id.unwrap_or_default();
        if s.vol.is_some() && id == s.dev_id {
            return;
        }
        unhook();
        s.dev_id = id;
        if let Ok(v) = dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
            let cb: IAudioEndpointVolumeCallback = Cb.into();
            let _ = v.RegisterControlChangeNotify(&cb);
            s.vol = Some(v);
            s.cb = Some(cb);
        }
        s.sessions = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None).ok();
        s.name.clear();
        if let Ok(ps) = dev.OpenPropertyStore(STGM_READ) {
            if let Ok(v) = ps.GetValue(&FRIENDLY_NAME) {
                if let Ok(p) = PropVariantToStringAlloc(&v) {
                    s.name = pcwstr_to_string(windows::core::PCWSTR(p.0));
                    CoTaskMemFree(Some(p.0 as _));
                }
            }
        }
    }
}

fn unhook() {
    let s = ST.get();
    unsafe {
        if let (Some(v), Some(cb)) = (&s.vol, &s.cb) {
            let _ = v.UnregisterControlChangeNotify(cb);
        }
    }
    s.vol = None;
    s.cb = None;
    s.sessions = None;
}

pub fn device_name() -> String {
    ST.get().name.clone()
}

/// (volumen 0..1, silencio)
pub fn master() -> (f32, bool) {
    let s = ST.get();
    let Some(v) = &s.vol else { return (0.0, false) };
    unsafe { (v.GetMasterVolumeLevelScalar().unwrap_or(0.0), v.GetMute().map(|b| b.as_bool()).unwrap_or(false)) }
}
pub fn set_master(x: f32) {
    if let Some(v) = &ST.get().vol {
        unsafe {
            let _ = v.SetMasterVolumeLevelScalar(clamp(x, 0.0, 1.0), std::ptr::null());
            if x > 0.0 {
                let _ = v.SetMute(false, std::ptr::null());
            }
        }
    }
}
pub fn set_master_mute(m: bool) {
    if let Some(v) = &ST.get().vol {
        unsafe {
            let _ = v.SetMute(m, std::ptr::null());
        }
    }
}

/// Una app que esta usando el sonido (puede tener varias sesiones, p. ej. un navegador).
pub struct AudioApp {
    pub name: String,
    pub exe: String,
    pub vol: f32,
    pub mute: bool,
    vols: Vec<ISimpleAudioVolume>,
}
impl AudioApp {
    pub fn set_volume(&mut self, v: f32) {
        self.vol = v;
        for s in &self.vols {
            unsafe {
                let _ = s.SetMasterVolume(v, std::ptr::null());
                if v > 0.0 && self.mute {
                    let _ = s.SetMute(false, std::ptr::null());
                }
            }
        }
        if v > 0.0 {
            self.mute = false;
        }
    }
    pub fn toggle_mute(&mut self) {
        self.mute = !self.mute;
        for s in &self.vols {
            unsafe {
                let _ = s.SetMute(self.mute, std::ptr::null());
            }
        }
    }
}

/// Apps con una sesion de audio activa en la salida predeterminada.
pub fn sessions() -> Vec<AudioApp> {
    let mut out: Vec<AudioApp> = Vec::new();
    let Some(mgr) = &ST.get().sessions else { return out };
    unsafe {
        let Ok(en) = mgr.GetSessionEnumerator() else { return out };
        let n = en.GetCount().unwrap_or(0);
        for i in 0..n {
            let Ok(c) = en.GetSession(i) else { continue };
            if c.GetState().map(|s| s != AudioSessionStateActive).unwrap_or(true) {
                continue;
            }
            let Ok(c2) = c.cast::<IAudioSessionControl2>() else { continue };
            let Ok(sv) = c.cast::<ISimpleAudioVolume>() else { continue };
            let system = c2.IsSystemSoundsSession().0 == 0; // S_OK = sonidos del sistema
            let pid = c2.GetProcessId().unwrap_or(0);
            let exe = if system { String::new() } else { crate::apps::exe_of_pid(pid) };
            let name = if system {
                crate::i18n::t("Sonidos del sistema", "System sounds").to_string()
            } else {
                crate::apps::display_name("", &exe)
            };
            let vol = sv.GetMasterVolume().unwrap_or(1.0);
            let mute = sv.GetMute().map(|b| b.as_bool()).unwrap_or(false);
            if let Some(a) = out.iter_mut().find(|a| a.name == name) {
                a.vols.push(sv);
            } else {
                out.push(AudioApp { name, exe, vol, mute, vols: vec![sv] });
            }
        }
    }
    out
}
