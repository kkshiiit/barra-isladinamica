//! Volumen general, volumen por app y micrófono.
use crate::shell;
use windows::Win32::Foundation::S_OK;
use windows::Win32::Media::Audio::{Endpoints::IAudioEndpointVolume, *};
use windows::Win32::System::Com::*;
use windows::core::*;

/// Clave de la sesión de sonidos de Windows, que no pertenece a ninguna app.
pub const SYSTEM: &str = "@sistema";

/// Una fila del mezclador.
#[derive(Clone, PartialEq, Default)]
pub struct Channel {
    /// Ruta del ejecutable, o `SYSTEM`. Vacía en el volumen general.
    pub key: String,
    pub name: String,
    pub level: f32,
    pub mute: bool,
}

fn device(flow: EDataFlow) -> Result<IMMDevice> {
    unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        e.GetDefaultAudioEndpoint(flow, eMultimedia)
    }
}

fn endpoint(flow: EDataFlow) -> Result<IAudioEndpointVolume> {
    unsafe { device(flow)?.Activate(CLSCTX_ALL, None) }
}

/// Volumen general, o `None` si no hay salida de audio.
pub fn master() -> Option<Channel> {
    unsafe {
        let v = endpoint(eRender).ok()?;
        let (level, mute) = (v.GetMasterVolumeLevelScalar().ok()?, v.GetMute().ok()?.as_bool());
        Some(Channel { name: "Volumen general".into(), level, mute, ..Default::default() })
    }
}

/// `None` si no hay micrófono.
pub fn mic_muted() -> Option<bool> {
    unsafe { endpoint(eCapture).ok()?.GetMute().ok().map(|m| m.as_bool()) }
}

pub fn toggle_mic() {
    if let Some(m) = mic_muted() {
        unsafe { _ = endpoint(eCapture).and_then(|v| v.SetMute(!m, std::ptr::null())) };
    }
}

/// Recorre las sesiones de audio vivas de la salida actual.
fn sessions(mut f: impl FnMut(String, ISimpleAudioVolume)) -> Result<()> {
    unsafe {
        let m: IAudioSessionManager2 = device(eRender)?.Activate(CLSCTX_ALL, None)?;
        let list = m.GetSessionEnumerator()?;
        for i in 0..list.GetCount()? {
            let Ok(s) = list.GetSession(i) else { continue };
            let Ok(c) = s.cast::<IAudioSessionControl2>() else { continue };
            if s.GetState().is_ok_and(|s| s == AudioSessionStateExpired) {
                continue;
            }
            let key = if c.IsSystemSoundsSession() == S_OK {
                SYSTEM.into()
            } else {
                shell::exe_of(c.GetProcessId().unwrap_or(0))
            };
            if !key.is_empty() {
                f(key, s.cast()?);
            }
        }
        Ok(())
    }
}

/// Una fila por app, aunque tenga varias sesiones. `old` evita releer los nombres.
pub fn apps(old: &[Channel]) -> Vec<Channel> {
    let mut out: Vec<Channel> = vec![];
    _ = sessions(|key, v| {
        let (Ok(level), Ok(mute)) = (unsafe { v.GetMasterVolume() }, unsafe { v.GetMute() }) else { return };
        if out.iter().any(|c| c.key == key) {
            return;
        }
        let known = old.iter().find(|c| c.key == key).map(|c| c.name.clone());
        let fresh = || if key == SYSTEM { "Sonidos del sistema".into() } else { shell::exe_name(&key) };
        let name = known.unwrap_or_else(fresh);
        out.push(Channel { key, name, level, mute: mute.as_bool() });
    });
    out.sort_by(|a, b| (a.key == SYSTEM).cmp(&(b.key == SYSTEM)).then(shell::compare(&a.name, &b.name)));
    out
}

pub fn set_level(key: &str, level: f32) {
    if key.is_empty() {
        _ = endpoint(eRender).and_then(|v| unsafe { v.SetMasterVolumeLevelScalar(level, std::ptr::null()) });
    } else {
        _ = sessions(|k, v| {
            if k == key {
                unsafe { _ = v.SetMasterVolume(level, std::ptr::null()) };
            }
        });
    }
}

pub fn set_mute(key: &str, mute: bool) {
    if key.is_empty() {
        _ = endpoint(eRender).and_then(|v| unsafe { v.SetMute(mute, std::ptr::null()) });
    } else {
        _ = sessions(|k, v| {
            if k == key {
                unsafe { _ = v.SetMute(mute, std::ptr::null()) };
            }
        });
    }
}
