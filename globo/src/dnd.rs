//! Soltar archivos, programas y accesos directos sobre la barra para anclarlos.
//! Se devuelve «vínculo» como efecto: el Explorador nunca mueve ni borra lo que se suelta.
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::*;
use windows::core::*;

#[implement(IDropTarget)]
pub struct Target;

const FILES: FORMATETC = FORMATETC {
    cfFormat: CF_HDROP.0,
    ptd: std::ptr::null_mut(),
    dwAspect: DVASPECT_CONTENT.0,
    lindex: -1,
    tymed: TYMED_HGLOBAL.0 as u32,
};

/// Rutas de lo que se soltó.
fn paths(data: &IDataObject) -> Vec<String> {
    unsafe {
        let Ok(mut m) = data.GetData(&FILES) else { return vec![] };
        let drop = HDROP(m.u.hGlobal.0);
        let out = (0..DragQueryFileW(drop, u32::MAX, None))
            .map(|i| {
                let mut b = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                let n = DragQueryFileW(drop, i, Some(&mut b)) as usize;
                String::from_utf16_lossy(&b[..n])
            })
            .collect();
        ReleaseStgMedium(&mut m);
        out
    }
}

fn effect(to: *mut DROPEFFECT, ok: bool) {
    // SAFETY: OLE pasa un puntero válido durante la llamada.
    unsafe { *to = if ok { DROPEFFECT_LINK } else { DROPEFFECT_NONE } };
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, data: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, pt: &POINTL, to: *mut DROPEFFECT) -> Result<()> {
        let files = data.ok().is_ok_and(|d| unsafe { d.QueryGetData(&FILES) } == S_OK);
        crate::drag_enter(files);
        effect(to, crate::drag_over(pt.x));
        Ok(())
    }
    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, pt: &POINTL, to: *mut DROPEFFECT) -> Result<()> {
        effect(to, crate::drag_over(pt.x));
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        crate::drag_leave();
        Ok(())
    }
    fn Drop(&self, data: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, _: &POINTL, to: *mut DROPEFFECT) -> Result<()> {
        let files = data.ok().map(paths).unwrap_or_default();
        effect(to, !files.is_empty());
        crate::drag_drop(files);
        Ok(())
    }
}
