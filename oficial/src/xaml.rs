//! Lo mínimo de Windows.UI.Xaml y de su interfaz de diagnóstico (xamlom.h), que el crate `windows` no trae.
#![allow(non_snake_case, reason = "nombres de las interfaces de Windows")]
use std::ffi::c_void;
use windows::core::*;

#[repr(C)]
pub struct Relation {
    pub parent: u64,
    pub child: u64,
    pub index: u32,
}

#[repr(C)]
pub struct Source {
    file: *const u16,
    line: [u32; 3],
    hash: *const u16,
}

/// Los textos son de quien llama: no se liberan aquí.
#[repr(C)]
pub struct Element {
    pub handle: u64,
    pub source: Source,
    pub kind: PCWSTR,
    pub name: PCWSTR,
    pub children: u32,
}

#[interface("AA7A8931-80E4-4FEC-8F3B-553F87B4966E")]
pub unsafe trait ITreeCallback: IUnknown {
    pub unsafe fn OnVisualTreeChange(&self, relation: Relation, element: Element, change: i32) -> HRESULT;
}

#[interface("BAD9EB88-AE77-4397-B948-5FA2DB0A19EA")]
pub unsafe trait ITreeCallback2: ITreeCallback {
    pub unsafe fn OnElementStateChanged(&self, element: u64, state: i32, context: PCWSTR) -> HRESULT;
}

#[repr(C)]
pub struct ChainSource {
    pub handle: u64,
    pub target: BSTR,
    pub name: BSTR,
    pub source: i32,
    pub file: BSTR,
    pub line: [u32; 3],
    pub hash: BSTR,
}

#[repr(C)]
pub struct ChainValue {
    pub index: u32,
    pub kind: BSTR,
    pub declaring: BSTR,
    pub value_type: BSTR,
    pub item_type: BSTR,
    pub value: BSTR,
    pub overridden: BOOL,
    pub metadata: i64,
    pub name: BSTR,
    pub chain_index: u32,
}

#[interface("A593B11A-D17F-48BB-8F66-83910731C8A5")]
pub unsafe trait ITreeService: IUnknown {
    pub unsafe fn AdviseVisualTreeChange(&self, callback: *mut c_void) -> HRESULT;
    pub unsafe fn UnadviseVisualTreeChange(&self, callback: *mut c_void) -> HRESULT;
    unsafe fn GetEnums(&self) -> HRESULT;
    pub unsafe fn CreateInstance(&self, kind: &BSTR, value: &BSTR, out: *mut u64) -> HRESULT;
    pub unsafe fn GetPropertyValuesChain(
        &self,
        element: u64,
        sources: *mut u32,
        source: *mut *mut ChainSource,
        count: *mut u32,
        values: *mut *mut ChainValue,
    ) -> HRESULT;
    pub unsafe fn SetProperty(&self, element: u64, value: u64, index: u32) -> HRESULT;
    pub unsafe fn ClearProperty(&self, element: u64, index: u32) -> HRESULT;
}

/// Una propiedad con valor efectivo: índice, nombre, tipo del valor y el valor como texto (para objetos, su
/// identificador de diagnóstico).
pub struct Prop {
    #[allow(dead_code, reason = "útil al depurar")]
    pub index: u32,
    pub name: String,
    pub kind: String,
    pub value: String,
}

pub fn properties(service: &ITreeService, element: u64) -> Result<Vec<Prop>> {
    use windows::Win32::System::Com::CoTaskMemFree;
    let (mut ns, mut s, mut nv, mut v) = (0, std::ptr::null_mut(), 0, std::ptr::null_mut());
    unsafe {
        service.GetPropertyValuesChain(element, &mut ns, &mut s, &mut nv, &mut v).ok()?;
        // Leerlos por valor libera sus textos; después, los dos arreglos.
        (0..ns as usize).for_each(|i| drop(std::ptr::read(s.add(i))));
        let out = (0..nv as usize)
            .map(|i| std::ptr::read(v.add(i)))
            .filter(|p| !p.overridden.as_bool())
            .map(|p| Prop {
                index: p.index,
                name: String::from_utf16_lossy(&p.name),
                kind: String::from_utf16_lossy(&p.value_type),
                value: String::from_utf16_lossy(&p.value),
            })
            .collect();
        CoTaskMemFree(Some(s as _));
        CoTaskMemFree(Some(v as _));
        Ok(out)
    }
}

#[interface("18C9E2B6-3F43-4116-9F2B-FF935D7770D2")]
pub unsafe trait IDiagnostics: IUnknown {
    pub unsafe fn GetDispatcher(&self, out: *mut *mut c_void) -> HRESULT;
    pub unsafe fn GetUiLayer(&self, out: *mut *mut c_void) -> HRESULT;
    pub unsafe fn GetApplication(&self, out: *mut *mut c_void) -> HRESULT;
    pub unsafe fn GetIInspectableFromHandle(&self, handle: u64, out: *mut *mut c_void) -> HRESULT;
    pub unsafe fn GetHandleFromIInspectable(&self, instance: *mut c_void, out: *mut u64) -> HRESULT;
    unsafe fn HitTest(&self) -> HRESULT;
    unsafe fn RegisterInstance(&self) -> HRESULT;
    pub unsafe fn GetInitializationData(&self, out: *mut BSTR) -> HRESULT;
}

// Las de WinRT heredan de IInspectable: sus tres métodos van declarados para que cuadre la tabla.
#[interface("786f2b75-9aa0-454d-ae06-a2466e37c832")]
pub unsafe trait IShape: IUnknown {
    unsafe fn i0(&self) -> HRESULT;
    unsafe fn i1(&self) -> HRESULT;
    unsafe fn i2(&self) -> HRESULT;
    pub unsafe fn get_Fill(&self, out: *mut *mut c_void) -> HRESULT;
    pub unsafe fn put_Fill(&self, brush: *mut c_void) -> HRESULT;
}

#[interface("08c92b38-ec99-4c55-bc85-a1c180b27646")]
pub unsafe trait IPreviewStatics: IUnknown {
    unsafe fn i0(&self) -> HRESULT;
    unsafe fn i1(&self) -> HRESULT;
    unsafe fn i2(&self) -> HRESULT;
    pub unsafe fn GetElementVisual(&self, element: *mut c_void, out: *mut *mut c_void) -> HRESULT;
    pub unsafe fn GetElementChildVisual(&self, element: *mut c_void, out: *mut *mut c_void) -> HRESULT;
    pub unsafe fn SetElementChildVisual(&self, element: *mut c_void, visual: *mut c_void) -> HRESULT;
}

/// Windows.UI.Xaml.UIElement, hasta Visibility (0 visible, 1 oculto).
#[interface("676d0be9-b65c-41c6-ba40-58cf87f201c1")]
pub unsafe trait IUIElement: IUnknown {
    unsafe fn p0(&self) -> HRESULT;
    unsafe fn p1(&self) -> HRESULT;
    unsafe fn p2(&self) -> HRESULT;
    unsafe fn p3(&self) -> HRESULT;
    unsafe fn p4(&self) -> HRESULT;
    unsafe fn p5(&self) -> HRESULT;
    unsafe fn p6(&self) -> HRESULT;
    unsafe fn p7(&self) -> HRESULT;
    unsafe fn p8(&self) -> HRESULT;
    unsafe fn p9(&self) -> HRESULT;
    unsafe fn p10(&self) -> HRESULT;
    unsafe fn p11(&self) -> HRESULT;
    unsafe fn p12(&self) -> HRESULT;
    unsafe fn p13(&self) -> HRESULT;
    unsafe fn p14(&self) -> HRESULT;
    unsafe fn p15(&self) -> HRESULT;
    unsafe fn p16(&self) -> HRESULT;
    unsafe fn p17(&self) -> HRESULT;
    pub unsafe fn get_Visibility(&self, out: *mut i32) -> HRESULT;
    pub unsafe fn put_Visibility(&self, value: i32) -> HRESULT;
}

#[interface("797c4539-45bd-4633-a044-bfb02ef5170f")]
pub unsafe trait IBorder: IUnknown {
    unsafe fn i0(&self) -> HRESULT;
    unsafe fn i1(&self) -> HRESULT;
    unsafe fn i2(&self) -> HRESULT;
    pub unsafe fn get_BorderBrush(&self, out: *mut *mut c_void) -> HRESULT;
    pub unsafe fn put_BorderBrush(&self, brush: *mut c_void) -> HRESULT;
    unsafe fn get_BorderThickness(&self) -> HRESULT;
    unsafe fn put_BorderThickness(&self) -> HRESULT;
    pub unsafe fn get_Background(&self, out: *mut *mut c_void) -> HRESULT;
    pub unsafe fn put_Background(&self, brush: *mut c_void) -> HRESULT;
}

#[interface("79bbcf4e-cd66-4f1b-a8b6-cd6d2977c18d")]
pub unsafe trait IAcrylicBrush: IUnknown {
    unsafe fn i0(&self) -> HRESULT;
    unsafe fn i1(&self) -> HRESULT;
    unsafe fn i2(&self) -> HRESULT;
    unsafe fn get_BackgroundSource(&self) -> HRESULT;
    unsafe fn put_BackgroundSource(&self) -> HRESULT;
    pub unsafe fn get_TintColor(&self, out: *mut windows::UI::Color) -> HRESULT;
    pub unsafe fn put_TintColor(&self, value: windows::UI::Color) -> HRESULT;
    pub unsafe fn get_TintOpacity(&self, out: *mut f64) -> HRESULT;
    pub unsafe fn put_TintOpacity(&self, value: f64) -> HRESULT;
}

#[interface("c9645383-b19e-5ac0-86ff-3d90506dbcda")]
pub unsafe trait IAcrylicBrush2: IUnknown {
    unsafe fn i0(&self) -> HRESULT;
    unsafe fn i1(&self) -> HRESULT;
    unsafe fn i2(&self) -> HRESULT;
    pub unsafe fn get_TintLuminosityOpacity(&self, out: *mut *mut c_void) -> HRESULT;
    pub unsafe fn put_TintLuminosityOpacity(&self, value: *mut c_void) -> HRESULT;
}
