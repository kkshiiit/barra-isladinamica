//! Pone vidrio en la barra de tareas, el menú Inicio, el panel de sonido y el calendario oficiales. No cambia archivos de Windows ni el registro:
//! carga un módulo en memoria, así que queda puesto hasta que se quita o se reinicia el Explorador.
//!
//! `vidrio` lo aplica y vigila, `vidrio --off` lo quita, `vidrio --install` lo deja para cada inicio de sesión
//! y `vidrio --uninstall` quita ambas cosas.
//! `vidrio --sistema` deja un solo teclado y prende la transparencia (esto sí escribe en el registro
//! del usuario); `vidrio --sistema-antes` lo devuelve.
#![windows_subsystem = "windows"]
mod install;
mod mixer;
mod system;

use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Threading::*;
use windows::core::*;

const TAP: GUID = GUID::from_u128(0x6f1c2a54_0b7e_4d0c_9a3e_5d2f8c71b6e4);
type Attach = unsafe extern "system" fn(PCWSTR, u32, PCWSTR, PCWSTR, GUID, PCWSTR) -> HRESULT;

/// Carga el módulo en un proceso y le pasa `data`: los ajustes, u `off`.
fn attach(pid: u32, data: &str) -> Result<()> {
    attach_with(pid, data, None)
}

/// `udk`: ruta del Microsoft.Internal.FrameworkUdk.dll que usa el proceso, para las partes hechas con WinUI 3.
fn attach_with(pid: u32, data: &str, udk: Option<&str>) -> Result<()> {
    unsafe {
        let xaml = match udk {
            Some(p) => LoadLibraryExW(&HSTRING::from(p), None, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS)?,
            None => LoadLibraryExW(w!("Windows.UI.Xaml.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)?,
        };
        let f = GetProcAddress(xaml, s!("InitializeXamlDiagnosticsEx")).ok_or_else(Error::from_thread)?;
        // SAFETY: es la firma de xamlom.h.
        let f: Attach = std::mem::transmute(f);
        let (dll, data) = (HSTRING::from(install::module()?.as_path()), HSTRING::from(data));
        let mut last = HRESULT(0);
        // Cada conexión necesita un nombre libre; los de aplicaciones anteriores siguen ocupados.
        for n in 1..2000 {
            let name = HSTRING::from(format!("VisualDiagConnection{n}"));
            last = f(PCWSTR(name.as_ptr()), pid, w!(""), PCWSTR(dll.as_ptr()), TAP, PCWSTR(data.as_ptr()));
            if last != ERROR_NOT_FOUND.to_hresult() {
                break;
            }
        }
        last.ok()
    }
}

/// Procesos que dibujan el menú Inicio, el panel de sonido y el calendario; 0 si no están.
/// El Explorador queda afuera: su barra la reemplaza globo, y tocar sus árboles XAML (Alt+Tab)
/// lo tiraba con «Excepción con error inmediato».
const HOSTS: [&str; 3] = ["StartMenuExperienceHost.exe\0", "ShellHost.exe\0", "ShellExperienceHost.exe\0"];

fn hosts() -> [u32; 3] {
    let mut pids = [0; 3];
    unsafe {
        if let Ok(s) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut more = Process32FirstW(s, &mut e);
            while more.is_ok() {
                let name = String::from_utf16_lossy(&e.szExeFile);
                if let Some(i) = HOSTS.iter().position(|h| name.starts_with(h)) {
                    pids[i] = e.th32ProcessID;
                }
                more = Process32NextW(s, &mut e);
            }
            _ = CloseHandle(s);
        }
    }
    pids
}

fn settings() -> String {
    let file = std::env::current_exe().map(|e| e.with_file_name("ajustes.txt"));
    let text = file.and_then(std::fs::read_to_string).unwrap_or_default();
    // Sin los comentarios: el texto viaja entero hasta el módulo.
    text.lines().filter(|l| !l.starts_with('#')).collect::<Vec<_>>().join("\n")
}

fn watch(stop: HANDLE) {
    let mut done: [(u32, String); 3] = Default::default();
    let mut recent: Vec<(u32, Instant)> = vec![];
    while unsafe { WaitForSingleObject(stop, 2000) } == WAIT_TIMEOUT {
        let now = settings();
        for (pid, done) in hosts().into_iter().zip(&mut done) {
            if pid == 0 || *done == (pid, now.clone()) {
                continue;
            }
            if !recent.iter().any(|r| r.0 == pid) {
                // Si el Explorador se reinicia una y otra vez, mejor dejarlo en paz.
                recent.retain(|r| r.1.elapsed() < Duration::from_secs(120));
                recent.push((pid, Instant::now()));
                if recent.len() > 6 {
                    return;
                }
            }
            if attach(pid, &now).is_ok() {
                *done = (pid, now.clone());
            }
        }
    }
    for pid in hosts().into_iter().filter(|p| *p != 0) {
        _ = attach(pid, "off");
    }
}

fn main() -> Result<()> {
    let arg = std::env::args().nth(1).unwrap_or_default();
    unsafe {
        let stop = CreateEventW(None, false, false, w!("Local\\vidrio-fin"))?;
        let one = CreateMutexW(None, false, w!("Local\\vidrio"))?;
        let mine = || matches!(WaitForSingleObject(one, 0), WAIT_OBJECT_0 | WAIT_ABANDONED);
        // Para pruebas: `vidrio --pid N [udk]` aplica una vez en ese proceso.
        if arg == "--pid" {
            let a: Vec<String> = std::env::args().skip(2).collect();
            return attach_with(a[0].parse().unwrap_or(0), &settings(), a.get(1).map(|s| s.as_str()));
        }
        // Ajustes de Windows: no tocan el vidrio.
        match arg.as_str() {
            "--sistema" => return system::apply(),
            "--sistema-antes" => return system::revert(),
            "--teclados" => {
                std::fs::write(std::env::temp_dir().join("vidrio-teclados.txt"), system::layouts().join(" "))?;
                return Ok(());
            }
            _ => {}
        }
        if arg.is_empty() {
            if mine() {
                std::thread::spawn(mixer::run);
                watch(stop);
            }
            return Ok(());
        }
        // Cualquier otra orden empieza por quitarlo.
        let start = Instant::now();
        while !mine() && start.elapsed() < Duration::from_secs(15) {
            SetEvent(stop)?;
            std::thread::sleep(Duration::from_millis(300));
        }
        ResetEvent(stop)?;
        ReleaseMutex(one)?;
        match arg.as_str() {
            "--install" => install::install()?,
            "--uninstall" => install::no_autostart(),
            _ => {}
        }
    }
    Ok(())
}
