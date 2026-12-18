//! Lo que se le pide a Windows: apps instaladas, iconos, ventanas abiertas y acciones.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::*;
use windows::Win32::Graphics::{Dwm::*, Gdi::*};
use windows::Win32::Networking::NetworkListManager::*;
use windows::Win32::Storage::EnhancedStorage::*;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::PropertiesSystem::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    /// ID en shell:AppsFolder; vacío en una carpeta.
    pub id: String,
    pub sub: String,
    pub kids: Vec<Entry>,
}

/// Acceso directo del menú: carpeta real, carpeta visible y nombre visible.
pub type Link = (String, String, String);
/// App instalada: nombre e ID.
pub type Installed = (String, String);
/// Tamaño y píxeles BGRA premultiplicados.
pub type Pixels = (u32, u32, Vec<u8>);

/// Programas de Windows que Inicio agrupa en «Herramientas de Windows» y no lista sueltos.
const HIDDEN_DIRS: [&str; 6] = [
    "Accessories",
    "Administrative Tools",
    "System Tools",
    "Maintenance",
    "Windows PowerShell",
    "Startup",
];
const HIDDEN_IDS: [&str; 1] = ["!ClickToDoApp"];
const SYSTEM_IDS: [&str; 7] = [
    "windows.immersivecontrolpanel",
    "!WindowsBackup",
    "!WebExperienceHost",
    "Microsoft.Windows.Explorer",
    "Microsoft.Windows.AdministrativeTools",
    "Microsoft.WindowsStore_",
    "Microsoft.SecHealthUI_",
];

/// Marca de las teclas que envía esta app, para que su propio gancho las ignore.
pub const MINE: usize = 0xBA22A;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

pub fn compare(a: &str, b: &str) -> std::cmp::Ordering {
    let r = unsafe { CompareStringEx(PCWSTR::null(), NORM_IGNORECASE, &wide(a), &wide(b), None, None, None) };
    r.0.cmp(&2)
}

/// Busca sin distinguir mayúsculas ni acentos, como el filtro de `inicio.html`.
pub fn contains(text: &str, query: &str) -> bool {
    let flags = FIND_FROMSTART | LINGUISTIC_IGNORECASE.0 | LINGUISTIC_IGNOREDIACRITIC.0;
    unsafe { FindNLSStringEx(PCWSTR::null(), flags, &wide(text), &wide(query), None, None, None, LPARAM(0)) >= 0 }
}

/// Reparte las apps `(nombre, id)` en las carpetas de sus accesos directos.
/// Una carpeta con una sola app se muestra suelta, como hace Inicio.
pub fn group(apps: Vec<Installed>, links: &[Link]) -> Vec<Entry> {
    let mut out: Vec<Entry> = vec![];
    let mut dirs: HashMap<String, Vec<Entry>> = HashMap::new();
    for (name, id) in apps {
        let link = links.iter().find(|l| l.2 == name);
        let hidden = link.is_some_and(|l| HIDDEN_DIRS.contains(&l.0.as_str()));
        if hidden || HIDDEN_IDS.iter().any(|h| id.ends_with(h)) {
            continue;
        }
        let sub = if SYSTEM_IDS.iter().any(|s| id.contains(s)) { "Sistema" } else { "" };
        let e = Entry { name, id, sub: sub.into(), kids: vec![] };
        match link {
            Some(l) if !l.1.is_empty() => dirs.entry(l.1.clone()).or_default().push(e),
            _ => out.push(e),
        }
    }
    for (name, mut kids) in dirs {
        if kids.len() == 1 {
            out.append(&mut kids);
        } else {
            kids.sort_by(|a, b| compare(&a.name, &b.name));
            out.push(Entry { name, id: String::new(), sub: String::new(), kids });
        }
    }
    out.sort_by(|a, b| compare(&a.name, &b.name));
    out
}

pub fn letter(name: &str) -> String {
    match name.chars().next() {
        Some(c) if c.is_alphabetic() => c.to_uppercase().collect(),
        _ => "#".into(),
    }
}

fn item(path: &str) -> Result<IShellItem> {
    unsafe { SHCreateItemFromParsingName(&HSTRING::from(path), None) }
}

/// Copia y libera una cadena que devolvió COM.
fn take(p: PWSTR) -> String {
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

fn name_of(i: &IShellItem, kind: SIGDN) -> Result<String> {
    unsafe { i.GetDisplayName(kind) }.map(take)
}

fn links() -> Vec<Link> {
    let mut out = vec![];
    for root in ["APPDATA", "ProgramData"].iter().filter_map(std::env::var_os) {
        let root = Path::new(&root).join(r"Microsoft\Windows\Start Menu\Programs");
        let mut todo: Vec<(PathBuf, String, String)> = vec![(root, String::new(), String::new())];
        while let Some((dir, real, shown)) = todo.pop() {
            for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let (path, base) = (f.path(), f.file_name().to_string_lossy().into_owned());
                let display = item(&path.to_string_lossy())
                    .and_then(|i| name_of(&i, SIGDN_NORMALDISPLAY))
                    .unwrap_or_else(|_| base.clone());
                if path.is_dir() {
                    let dirs = if real.is_empty() { (base, display) } else { (real.clone(), shown.clone()) };
                    todo.push((path, dirs.0, dirs.1));
                } else if matches!(path.extension().and_then(|e| e.to_str()), Some("lnk" | "url")) {
                    let n = display.strip_suffix(".lnk").or(display.strip_suffix(".url")).unwrap_or(&display);
                    out.push((real.clone(), shown.clone(), n.to_string()));
                }
            }
        }
    }
    out
}

/// Todas las apps instaladas `(nombre, id)` y la lista «Todo» ya agrupada.
pub fn start_list() -> Result<(Vec<Installed>, Vec<Entry>)> {
    let mut all = vec![];
    unsafe {
        let e: IEnumShellItems = item("shell:AppsFolder")?.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let mut one = [None];
            let mut n = 0;
            if e.Next(&mut one, Some(&mut n)).is_err() || n == 0 {
                break;
            }
            if let Some(i) = &one[0] {
                all.push((name_of(i, SIGDN_NORMALDISPLAY)?, name_of(i, SIGDN_PARENTRELATIVEPARSING)?));
            }
        }
    }
    let list = group(all.clone(), &links());
    Ok((all, list))
}

/// Icono (o miniatura) de una ruta de shell.
pub fn icon(path: &str, size: i32) -> Result<Pixels> {
    unsafe {
        let f: IShellItemImageFactory = item(path)?.cast()?;
        // De la foto de la cuenta interesa la miniatura; de lo demás, el icono.
        let kind = if path.ends_with(".jpg") { SIIGBF_RESIZETOFIT } else { SIIGBF_ICONONLY };
        let h = f.GetImage(SIZE { cx: size, cy: size }, kind)?;
        let mut bm = BITMAP::default();
        GetObjectW(h.into(), size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as _));
        let (w, hh) = (bm.bmWidth, bm.bmHeight);
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -hh,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut px = vec![0u8; (w * hh * 4) as usize];
        let dc = GetDC(None);
        GetDIBits(dc, h, 0, hh as u32, Some(px.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        _ = DeleteObject(h.into());
        // Las miniaturas JPEG llegan sin canal alfa.
        if px.iter().skip(3).step_by(4).all(|a| *a == 0) {
            px.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
        }
        Ok((w as u32, hh as u32, px))
    }
}

pub fn shell_path(id: &str) -> String {
    if Path::new(id).is_absolute() && Path::new(id).exists() { id.into() } else { format!("shell:AppsFolder\\{id}") }
}

pub fn open(target: &str, args: &str) {
    unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(target), &HSTRING::from(args), None, SW_SHOWNORMAL) };
}

pub fn class(h: HWND) -> String {
    let mut b = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut b) };
    String::from_utf16_lossy(&b[..n as usize])
}

/// Ventanas que saldrían en la barra de tareas: `(ventana, id de app o ruta del exe)`.
/// Título de una ventana.
pub fn title(h: isize) -> String {
    let mut b = [0u16; 256];
    let n = unsafe { GetWindowTextW(HWND(h as _), &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

pub fn windows(cache: &mut HashMap<isize, String>) -> Vec<(isize, String)> {
    unsafe extern "system" fn add(h: HWND, l: LPARAM) -> BOOL {
        unsafe {
            let ex = WINDOW_EX_STYLE(GetWindowLongW(h, GWL_EXSTYLE) as u32);
            let mut cloaked = 0u32;
            _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
            let owned = GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid());
            if IsWindowVisible(h).as_bool()
                && cloaked == 0
                && GetWindowTextLengthW(h) > 0
                && !ex.contains(WS_EX_TOOLWINDOW)
                && !ex.contains(WS_EX_NOACTIVATE)
                && (!owned || ex.contains(WS_EX_APPWINDOW))
                && class(h) != "Progman"
            {
                // SAFETY: `l` es el Vec que pasa EnumWindows más abajo, vivo durante toda la enumeración.
                (*(l.0 as *mut Vec<isize>)).push(h.0 as isize);
            }
        }
        true.into()
    }
    let mut hs: Vec<isize> = vec![];
    unsafe { _ = EnumWindows(Some(add), LPARAM(&mut hs as *mut _ as isize)) };
    hs.sort(); // EnumWindows va por orden Z; los botones no deben moverse al cambiar de ventana
    cache.retain(|h, _| hs.contains(h));
    hs.into_iter()
        .map(|h| (h, cache.entry(h).or_insert_with(|| app_id(HWND(h as _))).clone()))
        .filter(|w| !w.1.is_empty())
        .collect()
}

fn app_id(h: HWND) -> String {
    unsafe {
        if let Ok(s) = SHGetPropertyStoreForWindow::<IPropertyStore>(h)
            && let Ok(v) = s.GetValue(&PKEY_AppUserModel_ID)
            && !v.is_empty()
        {
            return v.to_string();
        }
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        let packaged = GetApplicationUserModelId(p, &mut n, Some(PWSTR(b.as_mut_ptr()))).is_ok();
        _ = CloseHandle(p);
        let s = if packaged { String::from_utf16_lossy(&b[..n.saturating_sub(1) as usize]) } else { exe_of(pid) };
        if s.to_lowercase().ends_with(r"\windows\explorer.exe") { "Microsoft.Windows.Explorer".into() } else { s }
    }
}

/// Ruta del ejecutable de un proceso, o vacía si no se puede leer.
pub fn exe_of(pid: u32) -> String {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok();
        _ = CloseHandle(p);
        if ok { String::from_utf16_lossy(&b[..n as usize]) } else { String::new() }
    }
}

/// Nombre de archivo sin carpeta ni extensión.
pub fn stem(id: &str) -> String {
    Path::new(id).file_stem().map_or(id.into(), |s| s.to_string_lossy().into_owned())
}

/// Nombre visible de un ejecutable: su descripción o, si no tiene, el nombre del archivo.
pub fn exe_name(path: &str) -> String {
    item(path)
        .and_then(|i| i.cast::<IShellItem2>())
        .and_then(|i| unsafe { i.GetString(&PKEY_FileDescription) })
        .map(take)
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| stem(path))
}

/// Ejecutable de una app, para reconocer sus ventanas cuando no declaran ID.
/// Una ruta anclada a mano es su propio destino, salvo un acceso directo, que se sigue.
pub fn target(id: &str) -> String {
    let path = Path::new(id).is_absolute();
    item(&if path { id.into() } else { format!("shell:AppsFolder\\{id}") })
        .and_then(|i| i.cast::<IShellItem2>())
        .and_then(|i| unsafe { i.GetString(&PKEY_Link_TargetParsingPath) })
        .map(take)
        .unwrap_or_else(|_| if path { id.into() } else { String::new() })
}

/// Abre los iconos ocultos de Windows pulsando su flecha. La barra de Windows ya debe estar visible.
pub fn hidden_icons() {
    let press = || -> Result<()> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let ui: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_ALL)?;
            let tray = ui.ElementFromHandle(FindWindowW(w!("Shell_TrayWnd"), None)?)?;
            let id = VARIANT::from(BSTR::from("SystemTrayIcon"));
            let icon = ui.CreatePropertyCondition(UIA_AutomationIdPropertyId, &id)?;
            // shortcut: la flecha es el primero de la bandeja; si Windows la oculta, se pulsaría otro
            let arrow = tray.FindFirst(TreeScope_Descendants, &icon)?;
            arrow.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)?.Invoke()
        }
    };
    std::thread::spawn(move || {
        // Explorer tarda un momento en mostrar su barra.
        for _ in 0..10 {
            std::thread::sleep(std::time::Duration::from_millis(80));
            if press().is_ok() {
                break;
            }
        }
    });
}

pub fn hidden_icons_open() -> bool {
    unsafe {
        FindWindowW(w!("TopLevelWindowForOverflowXamlIsland"), None).is_ok_and(|h| IsWindowVisible(h).as_bool())
    }
}

/// ¿La ventana de `exe` es de la app que abre `target`? Ambas rutas en minúsculas.
/// Discord y otras se abren con un lanzador, y la ventana es de `app-<versión>\<app>.exe`, a su lado.
pub fn runs(target: &str, exe: &str) -> bool {
    target == exe
        || target.rsplit_once('\\').is_some_and(|(dir, name)| {
            exe.strip_prefix(dir)
                .and_then(|rest| rest.strip_prefix("\\app-"))
                .and_then(|rest| rest.split_once('\\'))
                .is_some_and(|(_, app)| app == name)
        })
}

/// Pulsa una combinación de teclas, p. ej. Win+A para los ajustes rápidos.
pub fn keys(vks: &[VIRTUAL_KEY]) {
    let down = vks.iter().map(|v| input(*v, KEYBD_EVENT_FLAGS(0)));
    let up = vks.iter().rev().map(|v| input(*v, KEYEVENTF_KEYUP));
    let all: Vec<INPUT> = down.chain(up).collect();
    unsafe { SendInput(&all, size_of::<INPUT>() as i32) };
}

pub fn key_up(vk: VIRTUAL_KEY) {
    unsafe { SendInput(&[input(vk, KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32) };
}

fn input(vk: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    let ki = KEYBDINPUT { wVk: vk, dwFlags: flags, dwExtraInfo: MINE, ..Default::default() };
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }
}

pub fn online() -> bool {
    unsafe {
        CoCreateInstance::<_, INetworkListManager>(&NetworkListManager, None, CLSCTX_ALL)
            .and_then(|m| m.IsConnectedToInternet())
            .is_ok_and(|b| b.as_bool())
    }
}

/// Idioma y distribución de la ventana activa, como «ESP US».
pub fn user_name() -> String {
    use windows::Win32::Security::Authentication::Identity::*;
    let mut b = [0u16; 256];
    let mut n = b.len() as u32;
    if unsafe { GetUserNameExW(NameDisplay, Some(PWSTR(b.as_mut_ptr())), &mut n) } != 0 {
        return String::from_utf16_lossy(&b[..n as usize]);
    }
    std::env::var("USERNAME").unwrap_or_default()
}

pub fn user_picture() -> Option<String> {
    let root = std::env::var_os("PUBLIC")?;
    let dirs = std::fs::read_dir(Path::new(&root).join("AccountPictures")).ok()?;
    let dirs: Vec<_> = dirs.flatten().filter(|d| d.path().is_dir()).collect();
    let [only] = &dirs[..] else { return None }; // con varias cuentas no se adivina cuál es
    let mut files = std::fs::read_dir(only.path()).ok()?.flatten();
    let f = files.find(|f| f.file_name().to_string_lossy().ends_with("Image64.jpg"))?;
    Some(f.path().to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn s(x: &str) -> String {
        x.into()
    }

    #[test]
    fn launcher_owns_its_versions() {
        let launcher = r"c:\x\discord\discord.exe";
        assert!(runs(launcher, r"c:\x\discord\app-1.0.9\discord.exe"));
        assert!(!runs(launcher, r"c:\x\other\app-1.0.9\other.exe"));
        assert!(runs(r"c:\a.exe", r"c:\a.exe") && !runs("", r"c:\a.exe"));
    }

    #[test]
    fn groups_like_start() {
        let apps = ["Notepad++", "7-Zip Help", "7-Zip File Manager", "Notepad", "regedit", "Ágil", "Zen"];
        let links = [
            (s("7-Zip"), s("7-Zip"), s("7-Zip Help")),
            (s("7-Zip"), s("7-Zip"), s("7-Zip File Manager")),
            (s("Notepad++"), s("Notepad++"), s("Notepad++")),
            (s("Administrative Tools"), s("Herramientas"), s("regedit")),
            (s(""), s(""), s("Zen")),
        ];
        let g = group(apps.map(|n| (s(n), s(n))).to_vec(), &links);
        let names: Vec<_> = g.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["7-Zip", "Ágil", "Notepad", "Notepad++", "Zen"]);
        assert_eq!(g[0].kids.len(), 2);
        assert!(g[3].kids.is_empty());
    }

    #[test]
    fn search_ignores_case_and_accents() {
        assert!(contains("Configuración", "configuracion"));
        assert!(contains("Google Chrome", "CHROME"));
        assert!(!contains("Steam", "zen"));
    }

    #[test]
    fn letters() {
        assert_eq!(letter("7-Zip"), "#");
        assert_eq!(letter("atlas"), "A");
    }
}
