//! Ajustes de Windows que pidió el usuario: un solo teclado (Español de México, distribución de EE. UU.)
//! con los efectos de transparencia prendidos (sin ellos, los paneles de Windows
//! salen gris sólido). `revert` deja lo que había antes.
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

/// Español (México) con teclado de EE. UU.: el que se queda.
const KEEP: &str = "080A:00000409";
/// Español (Argentina) con teclado latinoamericano: el que sobra.
const EXTRA: &str = "2C0A:0000080A";
const POLICY: PCWSTR = w!("Software\\Policies\\Microsoft\\Windows\\Explorer");
const UNINSTALL: u32 = 1;

fn layout(tip: &str, flags: u32) -> Result<()> {
    type Install = unsafe extern "system" fn(PCWSTR, u32) -> BOOL;
    unsafe {
        let input = LoadLibraryExW(w!("input.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)?;
        let f = GetProcAddress(input, s!("InstallLayoutOrTip")).ok_or_else(Error::from_thread)?;
        // SAFETY: firma documentada de InstallLayoutOrTip.
        let f: Install = std::mem::transmute(f);
        let tip = HSTRING::from(tip);
        f(PCWSTR(tip.as_ptr()), flags).ok()
    }
}

/// Una versión anterior ponía esta política, pero Windows también se lleva el calendario con ella: se quita.
fn no_policy() -> Result<()> {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, POLICY, None, KEY_SET_VALUE, &mut key).is_err() {
            return Ok(());
        }
        let r = RegDeleteValueW(key, w!("DisableNotificationCenter"));
        _ = RegCloseKey(key);
        if r == ERROR_FILE_NOT_FOUND { Ok(()) } else { r.ok() }
    }
}

fn transparency(on: bool) -> Result<()> {
    unsafe {
        let mut key = HKEY::default();
        RegCreateKeyW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), &mut key).ok()?;
        let r = RegSetValueExW(key, w!("EnableTransparency"), None, REG_DWORD, Some(&u32::from(on).to_le_bytes()));
        _ = RegCloseKey(key);
        r.ok()?;
        // Así lo aplican los programas abiertos sin cerrar sesión, como hace Configuración.
        let topic = w!("ImmersiveColorSet");
        SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(topic.as_ptr() as isize), SMTO_ABORTIFHUNG, 2000, None);
        Ok(())
    }
}

pub fn apply() -> Result<()> {
    no_policy()?;
    transparency(true)?;
    layout(KEEP, 0)?;
    // Falla si ya no estaba: no importa.
    _ = layout(EXTRA, UNINSTALL);
    Ok(())
}

pub fn revert() -> Result<()> {
    layout(EXTRA, 0)?;
    transparency(false)
}

/// Teclados cargados ahora, para comprobar.
pub fn layouts() -> Vec<String> {
    let mut l = [HKL::default(); 16];
    let n = unsafe { GetKeyboardLayoutList(Some(&mut l)) } as usize;
    l[..n].iter().map(|h| format!("{:08x}", h.0 as usize)).collect()
}
