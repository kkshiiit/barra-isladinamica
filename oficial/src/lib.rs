//! Módulo que XAML carga dentro del Explorador y del menú Inicio para vestirlos.
mod cfg;
mod glass;
mod xaml;

use cfg::Cfg;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Foundation::PropertyValue;
use windows::UI::Color;
use windows::UI::Composition::Visual;
use windows::Win32::System::WinRT::RoGetActivationFactory;
use windows::Win32::System::Ole::{IObjectWithSite, IObjectWithSite_Impl};
use windows::core::*;
use xaml::*;

/// Cada inyección deja sin efecto a la anterior.
static TURN: AtomicU32 = AtomicU32::new(0);

#[implement(IClassFactory)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, _: Ref<IUnknown>, id: *const GUID, out: *mut *mut c_void) -> Result<()> {
        let site: IObjectWithSite = Site.into();
        unsafe { site.query(id, out).ok() }
    }
    fn LockServer(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
}

#[implement(IObjectWithSite)]
struct Site;

impl IObjectWithSite_Impl for Site_Impl {
    fn SetSite(&self, site: Ref<IUnknown>) -> Result<()> {
        let Some(site) = site.as_ref() else { return Ok(()) };
        let diag: IDiagnostics = site.cast()?;
        let mut data = BSTR::new();
        unsafe { diag.GetInitializationData(&mut data).ok()? };
        let turn = TURN.fetch_add(1, Relaxed) + 1;
        let service: AgileReference<ITreeService> = AgileReference::new(&site.cast()?)?;
        // `off` devuelve el aspecto original.
        let text = String::from_utf16_lossy(&data);
        let cfg = (text != "off").then(|| Cfg::parse(&text));
        let watch: ITreeCallback2 = Watch { turn, cfg, diag: AgileReference::new(&diag)?, service: service.clone() }.into();
        let watch = AgileReference::new(&watch)?;
        // En el hilo de la interfaz se bloquearía: XAML responde por ese mismo hilo.
        std::thread::spawn(move || unsafe {
            _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            if let (Ok(s), Ok(w)) = (service.resolve(), watch.resolve()) {
                let r = s.AdviseVisualTreeChange(w.as_raw());
                if cfg!(debug_assertions) {
                    _ = std::fs::write(std::env::temp_dir().join("vidrio-advise.log"), format!("{r:?}"));
                }
            }
        });
        Ok(())
    }
    fn GetSite(&self, _: *const GUID, _: *mut *mut c_void) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

/// Tono, opacidad y luminosidad de un acrílico de Windows.
type Tint = (Color, f64, Option<IUnknown>);

thread_local! {
    /// Fondos originales, por identificador: los punteros de XAML cambian de una consulta a otra.
    static ORIGINAL: RefCell<HashMap<u64, Option<IUnknown>>> = RefCell::default();
    /// Elementos dentro del globo que aparece al pasar el ratón: ese tiene esquinas redondas.
    static HOVER: RefCell<HashSet<u64>> = RefCell::default();
    /// Pinceles compartidos ya aclarados en cada inyección, y sus valores de fábrica para devolverlos.
    /// Padre y tipo de cada elemento, para subir desde un título hasta su sección.
    static PARENT: RefCell<HashMap<u64, (u64, String)>> = RefCell::default();
    static GLAZED: RefCell<HashSet<(u32, u64)>> = RefCell::default();
    static ACRYLIC: RefCell<HashMap<u64, Tint>> = RefCell::default();
}

#[implement(ITreeCallback2, ITreeCallback)]
struct Watch {
    turn: u32,
    cfg: Option<Cfg>,
    diag: AgileReference<IDiagnostics>,
    service: AgileReference<ITreeService>,
}

type Get = fn(&IUnknown, *mut *mut c_void) -> HRESULT;
type Put = fn(&IUnknown, *mut c_void) -> HRESULT;

fn shape_get(e: &IUnknown, out: *mut *mut c_void) -> HRESULT {
    e.cast::<IShape>().map_or_else(|e| e.code(), |s| unsafe { s.get_Fill(out) })
}
fn shape_put(e: &IUnknown, b: *mut c_void) -> HRESULT {
    e.cast::<IShape>().map_or_else(|e| e.code(), |s| unsafe { s.put_Fill(b) })
}
fn border_get(e: &IUnknown, out: *mut *mut c_void) -> HRESULT {
    e.cast::<IBorder>().map_or_else(|e| e.code(), |s| unsafe { s.get_Background(out) })
}
fn border_put(e: &IUnknown, b: *mut c_void) -> HRESULT {
    e.cast::<IBorder>().map_or_else(|e| e.code(), |s| unsafe { s.put_Background(b) })
}

impl Watch {
    fn element(&self, handle: u64) -> Result<IUnknown> {
        let mut p = std::ptr::null_mut();
        unsafe {
            self.diag.resolve()?.GetIInspectableFromHandle(handle, &mut p).ok()?;
            Ok(IUnknown::from_raw(p))
        }
    }

    /// Quita el fondo de un elemento y, si `glass`, pone el vidrio en su lugar; sin ajustes, lo devuelve.
    fn dress(&self, handle: u64, (get, put): (Get, Put), glass: bool, radius: f32) -> Result<()> {
        let e = self.element(handle)?;
        let ui: IUIElement = e.cast()?;
        let preview: IPreviewStatics = preview()?;
        let Some(cfg) = &self.cfg else {
            if let Some(old) = ORIGINAL.with_borrow_mut(|o| o.remove(&handle)) {
                unsafe { preview.SetElementChildVisual(ui.as_raw(), std::ptr::null_mut()).ok()? };
                put(&e, old.as_ref().map_or(std::ptr::null_mut(), |b| b.as_raw())).ok()?;
            }
            return Ok(());
        };
        if glass {
            let mut p = std::ptr::null_mut();
            let host = unsafe {
                preview.GetElementVisual(ui.as_raw(), &mut p).ok()?;
                Visual::from_raw(p)
            };
            // Primero el vidrio: si falla, el fondo original sigue puesto.
            let layers = glass::layers(&host, cfg, radius)?;
            unsafe { preview.SetElementChildVisual(ui.as_raw(), layers.as_raw()).ok()? };
        }
        if !ORIGINAL.with_borrow(|o| o.contains_key(&handle)) {
            let mut p = std::ptr::null_mut();
            get(&e, &mut p).ok()?;
            let old = (!p.is_null()).then(|| unsafe { IUnknown::from_raw(p) });
            ORIGINAL.with_borrow_mut(|o| o.insert(handle, old));
        }
        put(&e, std::ptr::null_mut()).ok()
    }
}

impl Watch {
    /// Paneles con acrílico de Windows (sonido, calendario...): se aclara su pincel, que es compartido, con el
    /// tono y la fuerza de los ajustes. Va por la interfaz de diagnóstico, así que sirve en cualquier proceso.
    /// Cambiar el pincel del elemento no alcanza: una animación de Windows lo vuelve a poner.
    fn glaze(&self, background: &Prop) -> Result<()> {
        let Ok(handle) = background.value.parse::<u64>() else { return Ok(()) };
        if !GLAZED.with_borrow_mut(|g| g.insert((self.turn, handle))) {
            return Ok(());
        }
        let mut p = std::ptr::null_mut();
        let brush = unsafe {
            self.diag.resolve()?.GetIInspectableFromHandle(handle, &mut p).ok()?;
            IUnknown::from_raw(p)
        };
        let (one, two): (IAcrylicBrush, IAcrylicBrush2) = (brush.cast()?, brush.cast()?);
        let saved = ACRYLIC.with_borrow(|a| a.get(&handle).cloned());
        let saved = match saved {
            Some(s) => s,
            None => unsafe {
                let (mut c, mut o, mut l) = (Color::default(), 0.0, std::ptr::null_mut());
                one.get_TintColor(&mut c).ok()?;
                one.get_TintOpacity(&mut o).ok()?;
                two.get_TintLuminosityOpacity(&mut l).ok()?;
                let s = (c, o, (!l.is_null()).then(|| IUnknown::from_raw(l)));
                ACRYLIC.with_borrow_mut(|a| a.insert(handle, s.clone()));
                s
            },
        };
        let (color, opacity, luminosity) = match &self.cfg {
            Some(cfg) => {
                let (r, g, b) = cfg.tint;
                // Sin bajar la luminosidad el acrílico queda gris aunque el tono sea transparente.
                let none: IUnknown = PropertyValue::CreateDouble(0.0)?.cast()?;
                (Color { A: 255, R: r, G: g, B: b }, cfg.strength as f64, Some(none))
            }
            None => saved,
        };
        unsafe {
            one.put_TintColor(color).ok()?;
            one.put_TintOpacity(opacity).ok()?;
            two.put_TintLuminosityOpacity(luminosity.as_ref().map_or(std::ptr::null_mut(), |l| l.as_raw())).ok()
        }
    }
}

/// La fila de la lista de secciones que contiene a `handle`.
fn section(mut handle: u64) -> Option<u64> {
    PARENT.with_borrow(|p| {
        for _ in 0..12 {
            let (up, kind) = p.get(&handle)?;
            if kind.ends_with("GridViewItem") {
                return Some(handle);
            }
            handle = *up;
        }
        None
    })
}

impl Watch {
    /// Oculta un elemento mientras haya vidrio; al quitarlo, lo vuelve a mostrar.
    fn show(&self, handle: u64, visible: bool) -> Result<()> {
        let hidden = !visible && self.cfg.is_some();
        unsafe { self.element(handle)?.cast::<IUIElement>()?.put_Visibility(i32::from(hidden)).ok() }
    }
}

fn preview() -> Result<IPreviewStatics> {
    unsafe { RoGetActivationFactory(h!("Windows.UI.Xaml.Hosting.ElementCompositionPreview")) }
}

impl ITreeCallback_Impl for Watch_Impl {
    unsafe fn OnVisualTreeChange(&self, r: Relation, e: Element, change: i32) -> HRESULT {
        // Un pánico no puede salir de aquí: tiraría el Explorador.
        let r = catch_unwind(AssertUnwindSafe(|| {
            if change != 0 {
                PARENT.with_borrow_mut(|p| p.remove(&e.handle));
                HOVER.with_borrow_mut(|s| s.remove(&e.handle));
                ORIGINAL.with_borrow_mut(|o| o.remove(&e.handle));
                return;
            }
            let name = if e.name.is_null() { String::new() } else { unsafe { e.name.to_string().unwrap_or_default() } };
            let hover = name == "HoverFlyoutBackgroundControl" || HOVER.with_borrow(|s| s.contains(&r.parent));
            if hover {
                HOVER.with_borrow_mut(|s| s.insert(e.handle));
            }
            let kind = unsafe { e.kind.to_string().unwrap_or_default() };
            PARENT.with_borrow_mut(|p| p.insert(e.handle, (r.parent, kind)));
            if self.turn != TURN.load(Relaxed) {
                return;
            }
            let radius = if hover { 8.0 } else { 0.0 };
            let done = match name.as_str() {
                "BackgroundFill" => self.dress(e.handle, (shape_get, shape_put), true, radius),
                "BackgroundStroke" => self.dress(e.handle, (shape_get, shape_put), false, 0.0),
                // Los iconos ocultos, y el fondo del menú Inicio.
                "OverflowFlyoutBackgroundBorder" | "AcrylicBorder" => self.dress(e.handle, (border_get, border_put), true, 8.0),
                "AcrylicOverlay" => self.dress(e.handle, (border_get, border_put), false, 0.0),
                // En la página del mezclador quedan solo los volúmenes por aplicación; la salida y el sonido
                // espacial siguen en "Más opciones de configuración del volumen".
                // Si la fila todavía no está registrada, se oculta al menos el bloque título + lista.
                "OutputGroupTitle" | "SpatialGroupTitle" => self.show(section(r.parent).unwrap_or(r.parent), false),
                // La tarjeta de notificaciones sobre el calendario: el usuario no la quiere.
                "NotificationCenterGrid" => self.show(e.handle, false),
                _ => {
                    let props = self.service.resolve().and_then(|s| properties(&s, e.handle)).unwrap_or_default();
                    match props.iter().find(|p| p.name == "Background" && p.kind.ends_with("AcrylicBrush")) {
                        Some(b) => self.glaze(b),
                        None => Ok(()),
                    }
                }
            };
            // Solo en compilaciones de prueba: árbol y errores, para ubicar las piezas en otra versión de Windows.
            if cfg!(debug_assertions)
                && let Ok(mut f) =
                    std::fs::OpenOptions::new().append(true).create(true).open(std::env::temp_dir().join("vidrio-arbol.log"))
            {
                let kind = unsafe { e.kind.to_string().unwrap_or_default() };
                let fondo: Vec<String> = self.service.resolve().and_then(|s| properties(&s, e.handle)).unwrap_or_default()
                    .into_iter().filter(|p| matches!(p.name.as_str(), "Background" | "Fill")).map(|p| format!("{}={}", p.name, p.kind)).collect();
                _ = writeln!(f, "{:x} {:x} {kind} {name} {done:?} {}", r.parent, e.handle, fondo.join(","));
            }
        }));
        if cfg!(debug_assertions) && let Err(p) = r {
            let m = p.downcast_ref::<String>().cloned().or(p.downcast_ref::<&str>().map(|s| s.to_string()));
            _ = std::fs::write(std::env::temp_dir().join("vidrio-panic.log"), format!("{m:?}"));
        }
        S_OK
    }
}

impl ITreeCallback2_Impl for Watch_Impl {
    unsafe fn OnElementStateChanged(&self, _: u64, _: i32, _: PCWSTR) -> HRESULT {
        S_OK
    }
}

/// # Safety
/// La llama COM con punteros válidos.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllGetClassObject(_: *const GUID, id: *const GUID, out: *mut *mut c_void) -> HRESULT {
    let f: IClassFactory = Factory.into();
    unsafe { f.query(id, out) }
}

#[unsafe(no_mangle)]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}
