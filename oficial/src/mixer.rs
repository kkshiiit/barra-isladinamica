//! Al abrir el panel de sonido desde el parlante de la barra, entra directo al mezclador de volumen.
//! Desde otro lado (red, Windows+A) el panel abre como siempre.
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

fn uia() -> Result<IUIAutomation> {
    unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
}

fn by_id(a: &IUIAutomation, id: &str) -> Result<IUIAutomationCondition> {
    unsafe { a.CreatePropertyCondition(UIA_AutomationIdPropertyId, &VARIANT::from(BSTR::from(id))) }
}

/// ¿El cursor está sobre el botón de volumen de la barra? Su nombre empieza con "Volumen" (o "Volume").
fn on_speaker(a: &IUIAutomation) -> bool {
    let check = || -> Result<bool> {
        let at = unsafe {
            let mut p = POINT::default();
            GetCursorPos(&mut p)?;
            a.ElementFromPoint(p)?
        };
        let name = String::from_utf16_lossy(&unsafe { at.CurrentName()? });
        Ok(name.starts_with("Volumen") || name.starts_with("Volume"))
    };
    check().unwrap_or(false)
}

fn open_mixer(a: &IUIAutomation, window: HWND) -> Result<()> {
    let root = unsafe { a.ElementFromHandle(window)? };
    let cond = by_id(a, "VolumeL2Button")?;
    // El contenido del panel puede tardar un poco en armarse.
    for _ in 0..20 {
        if let Ok(b) = unsafe { root.FindFirst(TreeScope_Descendants, &cond) } {
            let invoke: IUIAutomationInvokePattern = unsafe { b.GetCurrentPatternAs(UIA_InvokePatternId)? };
            return unsafe { invoke.Invoke() };
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    Err(E_FAIL.into())
}

thread_local! {
    static UIA: Option<IUIAutomation> = uia().ok();
}

extern "system" fn shown(_: HWINEVENTHOOK, _: u32, window: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object != OBJID_WINDOW.0 {
        return;
    }
    let mut class = [0u16; 32];
    let n = unsafe { GetClassNameW(window, &mut class) } as usize;
    if String::from_utf16_lossy(&class[..n]) != "ControlCenterWindow" {
        return;
    }
    UIA.with(|a| {
        if let Some(a) = a
            && on_speaker(a)
        {
            _ = open_mixer(a, window);
        }
    });
}

/// Corre en su propio hilo mientras dure el programa.
pub fn run() {
    unsafe {
        _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let hook = SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(shown), 0, 0, WINEVENT_OUTOFCONTEXT);
        if hook.is_invalid() {
            return;
        }
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
    }
}
