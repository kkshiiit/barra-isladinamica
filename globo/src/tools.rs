//! Botones predeterminados del panel rápido.
use crate::{audio, shell};
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use windows::Devices::Radios::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::Power::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::GUID;

pub struct Tool {
    pub id: &'static str,
    pub name: &'static str,
    pub glyph: &'static str,
}

const fn t(id: &'static str, name: &'static str, glyph: &'static str) -> Tool {
    Tool { id, name, glyph }
}

pub const TOOLS: [Tool; 13] = [
    t("@mic", "Micrófono", "\u{E720}"),
    t("@snip", "Captura", "\u{E7A8}"),
    t("@task", "Admin. de tareas", "\u{E9D9}"),
    t("@bt", "Bluetooth", "\u{E702}"),
    t("@plan", "Plan de energía", "\u{E945}"),
    t("@off", "Apagar pantalla", "\u{E7F4}"),
    t("@clip", "Portapapeles", "\u{E77F}"),
    t("@down", "Descargas", "\u{E896}"),
    t("@term", "Terminal", "\u{E756}"),
    t("@lock", "Bloquear", "\u{E72E}"),
    t("@sleep", "Suspender", "\u{E708}"),
    t("@net", "Red e internet", "\u{E839}"),
    t("@set", "Configuración", "\u{E713}"),
];

pub fn find(id: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.id == id)
}

/// Estado del Bluetooth: 0 sin leer, 1 no hay, 2 apagado, 3 encendido. Lo escribe otro hilo.
static BT: AtomicU8 = AtomicU8::new(0);

#[derive(Default, PartialEq, Clone)]
pub struct State {
    mic: Option<bool>,
    bt: u8,
    plan: String,
}

impl State {
    pub fn read() -> State {
        State { mic: audio::mic_muted(), bt: BT.load(Relaxed), plan: plans().1 }
    }

    /// Texto del botón y si va resaltado.
    pub fn label(&self, t: &Tool) -> (String, bool) {
        match t.id {
            "@mic" => match self.mic {
                None => ("Sin micrófono".into(), false),
                Some(true) => ("Mic. silenciado".into(), true),
                Some(false) => (t.name.into(), false),
            },
            "@bt" if self.bt == 1 => ("Sin Bluetooth".into(), false),
            "@bt" => (t.name.into(), self.bt == 3),
            "@plan" if !self.plan.is_empty() => (self.plan.clone(), false),
            _ => (t.name.into(), false),
        }
    }
}

/// ¿Conviene dejar el panel abierto para ver el cambio?
pub fn stays(id: &str) -> bool {
    matches!(id, "@mic" | "@bt" | "@plan")
}

pub fn run(id: &str) {
    match id {
        "@mic" => audio::toggle_mic(),
        "@snip" => shell::open("ms-screenclip:", ""),
        "@task" => shell::open("taskmgr.exe", ""),
        "@bt" => bluetooth(true),
        "@plan" => next_plan(),
        "@off" => screen_off(),
        "@clip" => shell::keys(&[VK_LWIN, VK_V]),
        "@down" => shell::open("shell:Downloads", ""),
        "@term" => shell::open("wt.exe", ""),
        "@net" => shell::open("ms-settings:network", ""),
        "@set" => shell::open("ms-settings:", ""),
        "@lock" => crate::power(0),
        "@sleep" => crate::power(1),
        _ => shell::open(&shell::shell_path(id), ""),
    }
}

/// Lee el Bluetooth y, si `toggle`, lo cambia. Va en otro hilo porque puede tardar.
pub fn bluetooth(toggle: bool) {
    std::thread::spawn(move || {
        let work = || -> windows::core::Result<u8> {
            for radio in Radio::GetRadiosAsync()?.join()? {
                if radio.Kind()? != RadioKind::Bluetooth {
                    continue;
                }
                let mut on = radio.State()? == RadioState::On;
                if toggle && Radio::RequestAccessAsync()?.join()? == RadioAccessStatus::Allowed {
                    let want = if on { RadioState::Off } else { RadioState::On };
                    if radio.SetStateAsync(want)?.join()? == RadioAccessStatus::Allowed {
                        on = !on;
                    }
                }
                return Ok(if on { 3 } else { 2 });
            }
            Ok(1)
        };
        BT.store(work().unwrap_or(1), Relaxed);
    });
}

/// Planes de energía instalados `(id, activo)` y nombre del activo.
fn plans() -> (Vec<(GUID, bool)>, String) {
    let (mut all, mut current) = (vec![], String::new());
    unsafe {
        let mut p = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut p) != ERROR_SUCCESS {
            return (all, current);
        }
        let active = *p;
        LocalFree(Some(HLOCAL(p as _)));
        for i in 0.. {
            let mut g = GUID::zeroed();
            let mut n = size_of::<GUID>() as u32;
            let to = Some(&mut g as *mut _ as _);
            if PowerEnumerate(None, None, None, ACCESS_SCHEME, i, to, &mut n) != ERROR_SUCCESS {
                break;
            }
            all.push((g, g == active));
        }
        let mut b = [0u16; 128];
        let mut n = size_of_val(&b) as u32;
        let to = Some(b.as_mut_ptr() as _);
        if PowerReadFriendlyName(None, Some(&active), None, None, to, &mut n) == ERROR_SUCCESS {
            current = String::from_utf16_lossy(&b).trim_end_matches('\0').into();
        }
    }
    (all, current)
}

fn next_plan() {
    let all = plans().0;
    if let Some(i) = all.iter().position(|p| p.1) {
        unsafe { _ = PowerSetActiveScheme(None, Some(&all[(i + 1) % all.len()].0)) };
    }
}

fn screen_off() {
    std::thread::spawn(|| {
        // Si se apaga al instante, soltar el ratón la vuelve a encender.
        std::thread::sleep(std::time::Duration::from_millis(800));
        let bar = HWND(crate::BAR.load(Relaxed) as _);
        unsafe { _ = PostMessageW(Some(bar), WM_SYSCOMMAND, WPARAM(SC_MONITORPOWER as usize), LPARAM(2)) };
    });
}
