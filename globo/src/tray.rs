//! Bandeja propia. Los programas buscan la barra de Windows por su clase, `Shell_TrayWnd`, y le
//! mandan sus iconos con WM_COPYDATA. Una ventana nuestra con esa clase, puesta por encima de la
//! de Windows, los anota y le reenvía todo igual al Explorador: Windows sigue funcionando como
//! siempre y, si globo se cierra, los programas le hablan de nuevo directo a él.
use crate::shell::Pixels;
use std::cell::RefCell;
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

/// Nuestra ventana `Shell_TrayWnd`; 0 si no hay.
static OURS: AtomicIsize = AtomicIsize::new(0);
/// La de Windows la última vez que se miró: si cambia, el Explorador se reinició.
static LAST: AtomicIsize = AtomicIsize::new(0);

#[derive(Clone)]
pub struct Icon {
    hwnd: isize,
    uid: u32,
    guid: Option<[u8; 16]>,
    callback: u32,
    version: u32,
    /// Copia propia del icono: el programa puede borrar el suyo.
    icon: isize,
    pub tip: String,
    hidden: bool,
    /// Cambia con cada icono nuevo, para que el dibujo no use una imagen vieja.
    pub key: String,
}

thread_local! {
    static TRAY: RefCell<Vec<Icon>> = const { RefCell::new(vec![]) };
}
static SERIAL: AtomicIsize = AtomicIsize::new(0);

/// La barra de Windows, salteando la nuestra.
pub fn native() -> Option<HWND> {
    let ours = OURS.load(Relaxed);
    let mut after = None;
    unsafe {
        while let Ok(h) = FindWindowExW(None, after, w!("Shell_TrayWnd"), None) {
            if h.0 as isize != ours {
                return Some(h);
            }
            after = Some(h);
        }
    }
    None
}

/// Crea la ventana que escucha y pide a los programas que vuelvan a mandar sus iconos.
pub fn start(inst: HINSTANCE) -> Result<()> {
    unsafe {
        let class = w!("Shell_TrayWnd");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: class, ..Default::default() });
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        let h = CreateWindowExW(ex, class, None, WS_POPUP, 0, 0, 0, 0, None, None, Some(inst), None)?;
        OURS.store(h.0 as isize, Relaxed);
        keep();
        announce();
    }
    Ok(())
}

/// Los programas responden a "TaskbarCreated" volviendo a agregar sus iconos.
fn announce() {
    unsafe {
        let m = RegisterWindowMessageW(w!("TaskbarCreated"));
        _ = PostMessageW(Some(HWND_BROADCAST), m, WPARAM(0), LPARAM(0));
    }
}

/// Mantiene la nuestra delante de la de Windows y del mismo tamaño, porque algunos programas
/// miden la barra. Se llama en cada repaso. Si el Explorador se reinició, pide los iconos otra vez.
pub fn keep() {
    let ours = OURS.load(Relaxed);
    let Some(n) = native() else { return };
    if ours == 0 {
        return;
    }
    unsafe {
        let mut q = RECT::default();
        _ = GetWindowRect(n, &mut q);
        let flags = SWP_NOACTIVATE | SWP_HIDEWINDOW;
        _ = SetWindowPos(HWND(ours as _), Some(HWND_TOPMOST), q.left, q.top, q.right - q.left, q.bottom - q.top, flags);
    }
    let old = LAST.swap(n.0 as isize, Relaxed);
    if old != 0 && old != n.0 as isize {
        TRAY.with_borrow_mut(|t| t.drain(..).for_each(forget));
        announce();
    }
    // Programas que se cerraron sin quitar su icono.
    TRAY.with_borrow_mut(|t| {
        let (keep, gone): (Vec<Icon>, Vec<Icon>) = t.drain(..).partition(|i| unsafe { IsWindow(Some(HWND(i.hwnd as _))).as_bool() });
        gone.into_iter().for_each(forget);
        *t = keep;
    });
}

fn forget(i: Icon) {
    if i.icon != 0 {
        unsafe { _ = DestroyIcon(HICON(i.icon as _)) };
    }
}

/// Los iconos a la vista, en el orden en que llegaron.
pub fn icons() -> Vec<Icon> {
    TRAY.with_borrow(|t| t.iter().filter(|i| !i.hidden && i.icon != 0).cloned().collect())
}

unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_COPYDATA && l.0 != 0 {
            // SAFETY: con WM_COPYDATA, Windows pasa en `l` un COPYDATASTRUCT válido durante la llamada.
            let cds = &*(l.0 as *const COPYDATASTRUCT);
            if cds.dwData == 1 && !cds.lpData.is_null() {
                // SAFETY: `lpData` apunta a `cbData` bytes copiados por Windows a este proceso.
                record(std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize));
            }
        }
        // Todo lo demás (y también esto) sigue hacia la barra de Windows, que es la que responde.
        match native() {
            Some(n) if msg == WM_COPYDATA || msg >= WM_USER => {
                let mut out = 0usize;
                let flags = SMTO_ABORTIFHUNG | SMTO_NORMAL;
                _ = SendMessageTimeoutW(n, msg, w, l, flags, 3000, Some(&mut out));
                LRESULT(out as isize)
            }
            _ => DefWindowProcW(h, msg, w, l),
        }
    }
}

/// Lee un pedido de Shell_NotifyIcon: firma, mensaje y NOTIFYICONDATA con manijas de 32 bits.
fn record(d: &[u8]) {
    let u32_at = |o: usize| d.get(o..o + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if d.len() < 8 + 24 || u32_at(0) != 0x3475_3423 {
        return;
    }
    let (msg, n) = (u32_at(4), 8);
    let (hwnd, uid, flags) = (u32_at(n + 4) as i32 as isize, u32_at(n + 8), u32_at(n + 12));
    let guid = (flags & 0x20 != 0).then(|| d.get(n + 936..n + 952)).flatten().map(|g| <[u8; 16]>::try_from(g).unwrap_or_default());
    let same = |i: &Icon| match guid {
        Some(g) => i.guid == Some(g),
        None => i.hwnd == hwnd && i.uid == uid,
    };
    TRAY.with_borrow_mut(|t| {
        if msg == 2 {
            // NIM_DELETE
            if let Some(p) = t.iter().position(same) {
                forget(t.remove(p));
            }
            return;
        }
        let at = match t.iter().position(same) {
            Some(p) => p,
            None if msg == 0 => {
                t.push(Icon { hwnd, uid, guid, callback: 0, version: 0, icon: 0, tip: String::new(), hidden: false, key: String::new() });
                t.len() - 1
            }
            None => return,
        };
        let i = &mut t[at];
        i.hwnd = hwnd;
        if msg == 4 {
            // NIM_SETVERSION
            i.version = u32_at(n + 800);
            return;
        }
        if flags & 1 != 0 {
            i.callback = u32_at(n + 16);
        }
        if flags & 2 != 0 {
            let new = unsafe { CopyIcon(HICON(u32_at(n + 20) as i32 as isize as _)) }.map_or(0, |c| c.0 as isize);
            forget(Icon { icon: std::mem::replace(&mut i.icon, new), ..i.clone() });
            i.key = format!("tray:{}", SERIAL.fetch_add(1, Relaxed));
        }
        if flags & 4 != 0
            && let Some(b) = d.get(n + 24..n + 280)
        {
            let w: Vec<u16> = b.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
            i.tip = String::from_utf16_lossy(&w);
        }
        if flags & 8 != 0 && u32_at(n + 284) & 1 != 0 {
            i.hidden = u32_at(n + 280) & 1 != 0;
        }
    });
}

/// Hace lo que haría Windows al pulsar el icono: avisa al programa con su mensaje.
pub fn click(key: &str, right: bool) {
    let Some(i) = TRAY.with_borrow(|t| t.iter().find(|i| i.key == key).cloned()) else { return };
    if i.callback == 0 {
        return;
    }
    unsafe {
        let mut p = POINT::default();
        _ = GetCursorPos(&mut p);
        let mut pid = 0;
        GetWindowThreadProcessId(HWND(i.hwnd as _), Some(&mut pid));
        // El programa abre su menú o su ventana y tiene que poder pasar al frente.
        _ = AllowSetForegroundWindow(pid);
        let send = |m: u32| {
            let (w, l) = if i.version >= 4 {
                let xy = (p.x as u16 as u32) | ((p.y as u16 as u32) << 16);
                (xy as usize, (m & 0xFFFF) as isize | ((i.uid as isize) << 16))
            } else {
                (i.uid as usize, m as isize)
            };
            _ = PostMessageW(Some(HWND(i.hwnd as _)), i.callback, WPARAM(w), LPARAM(l));
        };
        let steps: &[u32] = match (right, i.version >= 4) {
            (false, true) => &[WM_LBUTTONDOWN, WM_LBUTTONUP, WM_USER],
            (false, false) => &[WM_LBUTTONDOWN, WM_LBUTTONUP],
            (true, true) => &[WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU],
            (true, false) => &[WM_RBUTTONDOWN, WM_RBUTTONUP],
        };
        steps.iter().for_each(|m| send(*m));
    }
}

/// Imagen de un icono de la bandeja, en BGRA premultiplicado.
pub fn pixels(key: &str, px: i32) -> Option<Pixels> {
    let icon = TRAY.with_borrow(|t| t.iter().find(|i| i.key == key).map(|i| i.icon))?;
    unsafe {
        let dc = CreateCompatibleDC(None);
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: px,
                biHeight: -px,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let out = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0).ok().map(|bmp| {
            let old = SelectObject(dc, bmp.into());
            _ = DrawIconEx(dc, 0, 0, HICON(icon as _), px, px, 0, None, DI_NORMAL);
            _ = GdiFlush();
            // SAFETY: la sección es de px*px píxeles de 4 bytes y sigue viva hasta DeleteObject.
            let mut v = std::slice::from_raw_parts(bits as *const u8, (px * px * 4) as usize).to_vec();
            SelectObject(dc, old);
            _ = DeleteObject(bmp.into());
            // Iconos viejos, sin canal alfa: lo pintado se vuelve opaco.
            if v.iter().skip(3).step_by(4).all(|a| *a == 0) {
                v.chunks_mut(4).filter(|c| c[..3] != [0, 0, 0]).for_each(|c| c[3] = 255);
            }
            (px as u32, px as u32, v)
        });
        _ = DeleteDC(dc);
        out
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_add_and_delete() {
        let mut d = vec![0u8; 8 + 956];
        d[0..4].copy_from_slice(&0x3475_3423u32.to_le_bytes());
        d[12..16].copy_from_slice(&77u32.to_le_bytes()); // hWnd
        d[16..20].copy_from_slice(&5u32.to_le_bytes()); // uID
        d[20..24].copy_from_slice(&(1u32 | 4).to_le_bytes()); // NIF_MESSAGE | NIF_TIP
        d[24..28].copy_from_slice(&0x8001u32.to_le_bytes());
        d[32..34].copy_from_slice(&(b'H' as u16).to_le_bytes());
        super::record(&d);
        let all = super::TRAY.with_borrow(|t| t.clone());
        assert_eq!((all.len(), all[0].callback, all[0].tip.as_str()), (1, 0x8001, "H"));
        d[4..8].copy_from_slice(&2u32.to_le_bytes()); // NIM_DELETE
        super::record(&d);
        assert!(super::TRAY.with_borrow(|t| t.is_empty()));
    }
}
