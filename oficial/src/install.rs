//! Instalación para el usuario actual: copia a una carpeta fija y acceso directo en Inicio. Sin registro.
use std::path::{Path, PathBuf};
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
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
    Ok(folder(&FOLDERID_Startup)?.join("Vidrio.lnk"))
}

fn modules(dir: &Path) -> Vec<PathBuf> {
    let all = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.path());
    let name = |p: &Path| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("tap-"));
    let mut v: Vec<PathBuf> = all.filter(|p| name(p)).collect();
    v.sort();
    v
}

/// El módulo más nuevo junto al programa.
pub fn module() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let newest = exe.parent().and_then(|d| modules(d).pop());
    Ok(newest.unwrap_or_else(|| exe.with_file_name("vidrio_tap.dll")))
}

/// Copia el programa, activa el arranque y lo abre. La copia anterior ya debe estar cerrada.
pub fn install() -> Result<()> {
    let from = std::env::current_exe()?;
    let dir = folder(&FOLDERID_UserProgramFiles)?.join("Vidrio");
    std::fs::create_dir_all(&dir)?;
    packages_may_read(&dir)?;
    let exe = dir.join("vidrio.exe");
    std::fs::copy(&from, &exe)?;
    // Windows no suelta un módulo ya cargado: cada versión lleva otro nombre y las viejas se borran cuando se puede.
    modules(&dir).iter().for_each(|m| _ = std::fs::remove_file(m));
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    std::fs::copy(from.with_file_name("vidrio_tap.dll"), dir.join(format!("tap-{stamp}.dll")))?;
    if !dir.join("ajustes.txt").exists() {
        std::fs::write(dir.join("ajustes.txt"), include_str!("../ajustes.txt"))?;
    }
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_ALL)?;
        l.SetPath(&HSTRING::from(exe.as_path()))?;
        l.cast::<IPersistFile>()?.Save(&HSTRING::from(link()?.as_path()), true)?;
    }
    std::process::Command::new(exe).spawn()?;
    Ok(())
}

pub fn no_autostart() {
    _ = link().map(std::fs::remove_file);
}

/// El calendario y el menú Inicio corren aislados (AppContainer): sin este permiso no pueden cargar el módulo.
fn packages_may_read(dir: &Path) -> Result<()> {
    use windows::Win32::Security::Authorization::*;
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::*;
    use windows::Win32::Storage::FileSystem::{FILE_GENERIC_EXECUTE, FILE_GENERIC_READ};
    let path = HSTRING::from(dir.as_os_str());
    unsafe {
        let mut sid = PSID::default();
        ConvertStringSidToSidW(w!("S-1-15-2-1"), &mut sid)?;
        let mut old = std::ptr::null_mut();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        GetNamedSecurityInfoW(&path, SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, None, None, Some(&mut old), None, &mut sd).ok()?;
        let entry = EXPLICIT_ACCESS_W {
            grfAccessPermissions: (FILE_GENERIC_READ | FILE_GENERIC_EXECUTE).0,
            grfAccessMode: GRANT_ACCESS,
            grfInheritance: SUB_CONTAINERS_AND_OBJECTS_INHERIT,
            Trustee: TRUSTEE_W { TrusteeForm: TRUSTEE_IS_SID, TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP, ptstrName: PWSTR(sid.0.cast()), ..Default::default() },
        };
        let mut new = std::ptr::null_mut();
        SetEntriesInAclW(Some(&[entry]), Some(old), &mut new).ok()?;
        let r = SetNamedSecurityInfoW(&path, SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, None, None, Some(new), None).ok();
        _ = LocalFree(Some(HLOCAL(new.cast())));
        _ = LocalFree(Some(HLOCAL(sd.0)));
        _ = LocalFree(Some(HLOCAL(sid.0)));
        r
    }
}
