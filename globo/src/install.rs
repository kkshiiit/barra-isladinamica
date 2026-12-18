//! Instalación para el usuario actual: copia a una carpeta fija y acceso directo en Inicio. Sin registro.
use std::path::PathBuf;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

fn folder(id: &GUID) -> Result<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None)?;
        let s = p.to_string();
        CoTaskMemFree(Some(p.0 as _));
        Ok(s?.into())
    }
}

fn link() -> Result<PathBuf> {
    Ok(folder(&FOLDERID_Startup)?.join("Globo.lnk"))
}

/// ¿Se abre sola al iniciar sesión?
pub fn at_logon() -> bool {
    link().is_ok_and(|l| l.exists())
}

/// Activa o quita el arranque automático de este ejecutable.
pub fn set_at_logon(on: bool) -> Result<()> {
    if on { shortcut(&std::env::current_exe()?) } else { Ok(std::fs::remove_file(link()?)?) }
}

fn shortcut(exe: &std::path::Path) -> Result<()> {
    unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_ALL)?;
        l.SetPath(&HSTRING::from(exe))?;
        l.cast::<IPersistFile>()?.Save(&HSTRING::from(link()?.as_path()), true)
    }
}

/// Cierra la que esté abierta, copia el programa, activa el arranque y, si `launch`, lo abre.
pub fn install(launch: bool) -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let open = || unsafe { FindWindowW(w!("Globo"), w!("Barra de tareas")) };
    if let Ok(h) = open() {
        // Si está abierta como administrador, Windows no deja cerrarla desde aquí: se espera a que la cierre el usuario.
        unsafe { _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        let start = std::time::Instant::now();
        while open().is_ok() {
            if start.elapsed().as_secs() > 1800 {
                return Err(ERROR_TIMEOUT.into());
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        // El guardián también usa el archivo: se le da tiempo a terminar.
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    let from = std::env::current_exe()?;
    let dir = folder(&FOLDERID_UserProgramFiles)?.join("Globo");
    std::fs::create_dir_all(&dir)?;
    let exe = dir.join("globo.exe");
    std::fs::copy(&from, &exe)?;
    for name in ["pins.txt", "ajustes.txt"] {
        // Lo que ya haya personalizado se respeta.
        if from.with_file_name(name).exists() && !dir.join(name).exists() {
            std::fs::copy(from.with_file_name(name), dir.join(name))?;
        }
    }
    shortcut(&exe)?;
    if launch {
        std::process::Command::new(exe).spawn()?;
    }
    Ok(())
}
