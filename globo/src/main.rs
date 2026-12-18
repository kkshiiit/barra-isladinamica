//! Barra globo: una píldora de vidrio abajo con Inicio y el cajón ⇆, y una isla con la bandeja y el reloj.
//! Sustituye a la barra de Windows mientras está abierta: oculta la original y la devuelve al salir.
#![windows_subsystem = "windows"]
mod audio;
mod cfg;
mod dnd;
mod draw;
mod glass;
mod install;
mod panel;
mod shell;
mod tools;
mod tray;

use audio::Channel;
use cfg::{Cfg, ISLA, LUGAR, SETTINGS};
use draw::{BAR_H, Fonts, ISLA_H, ISLA_W, Icons, KNOB, Pane, START_W, SW_CARD, SW_H, SW_MAX, load};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute, DwmRegisterThumbnail, DwmUnregisterThumbnail};
use glass::Gpu;
use panel::{Page, Slide};
use shell::Entry;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::{OleInitialize, RegisterDragDrop, RevokeDragDrop, IDropTarget};
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

/// Cada cuánto se miran ventanas, hora y volumen.
const TICK: usize = 1;
/// Cada cuánto se refresca el vidrio.
const FRAME: usize = 2;
/// Un paso de animación; se apaga sola al terminar.
const ANIM: usize = 3;
/// Abre el cajón un momento después de entrar arrastrando algo.
const OPEN_SOON: usize = 4;
/// Cierra el cajón poco después de abrir una app o de soltar algo.
const SHUT_SOON: usize = 5;
/// Muestra, cambia o esconde la miniatura de la barra un rato después de mover el ratón.
const PEEK: usize = 6;
/// Aire entre la barra o la isla y el borde de la pantalla.
const MARGIN: f32 = 14.0;
const TOGGLE: u32 = WM_APP + 1;
const CLOSE: u32 = WM_APP + 2;
#[cfg(debug_assertions)]
const FREEZE: u32 = WM_APP + 9;
const SWITCH: u32 = WM_APP + 20;
const COMMIT: u32 = WM_APP + 21;
const CANCEL: u32 = WM_APP + 22;
const LAUNCH: u32 = WM_APP + 23;
/// ¿Alt sigue apretado después de un Alt+Tab nuestro?
static SWITCHING: AtomicBool = AtomicBool::new(false);

pub static BAR: AtomicIsize = AtomicIsize::new(0);
static ISLAND: AtomicIsize = AtomicIsize::new(0);
static WIN_ALONE: AtomicBool = AtomicBool::new(false);

#[derive(Clone, PartialEq)]
pub enum Act {
    None,
    Start,
    Task(usize),
    Tray,
    /// Abre o cierra el cajón con todas las apps.
    Drawer,
    /// Red: abre los botones. Con el botón derecho, la configuración de red.
    Net,
    /// Altavoz: abre el mezclador.
    Volume,
    Clock,
    Search,
    /// Hueco dentro de una carpeta abierta: no hace nada ni la cierra.
    Inside,
    Open(String),
    Folder(usize),
    View,
    Power,
    Do(u8),
    Settings,
    Account,
    Page(Page),
    Slide(Slide),
    Mute(String),
    Tool(String),
    /// Agrega o quita un botón del panel.
    Pick(String),
    /// Sube un botón un puesto.
    Raise(usize),
    Glass(bool),
    /// Clic en una miniatura de la barra: trae esa ventana.
    Peek(usize),
    /// Icono de la bandeja propia, por su clave.
    TrayIcon(String),
    Swatch([f32; 3]),
    Reset,
    Link(&'static str),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Pop {
    None,
    Power,
    View,
    Folder(usize),
}

#[derive(Clone, PartialEq)]
pub struct Task {
    id: String,
    name: String,
    wins: Vec<isize>,
}

#[derive(Default, PartialEq)]
pub struct Status {
    clock: String,
    date: String,
    online: bool,
    volume: Option<u32>,
}

pub struct App {
    gpu: Gpu,
    cfg: Cfg,
    /// ¿Se pudo guardar el último cambio?
    saved: bool,
    /// Ajustes ya aplicados a las ventanas; los tamaños van por detrás de `cfg` al arrastrar.
    sizes: [f32; SETTINGS.len()],
    /// Barra, Inicio, panel e isla.
    rects: [RECT; 5],
    f: Fonts,
    bar: Pane,
    island: Pane,
    start: Pane,
    panel: Pane,
    page: Page,
    panel_open: bool,
    pscroll: f32,
    pmax: f32,
    /// Deslizador en uso, con el inicio y el ancho de su pista.
    drag: Option<(Slide, f32, f32)>,
    /// Volumen general y, detrás, el de cada app.
    mix: Vec<Channel>,
    tools: tools::State,
    /// Escala de la pantalla: 1.0 es el 100 %.
    k: f32,
    preview: bool,
    /// IDs anclados en la barra y en Inicio.
    pins: [Vec<String>; 2],
    names: HashMap<String, String>,
    targets: HashMap<String, String>,
    list: Vec<Entry>,
    scanned: Instant,
    user: (String, Option<String>),
    icons: Icons,
    ids: HashMap<isize, String>,
    tasks: Vec<Task>,
    front: isize,
    status: Status,
    open: bool,
    closed: Instant,
    query: String,
    sel: usize,
    scroll: f32,
    fscroll: f32,
    /// Desplazamiento máximo de la lista y de la carpeta abierta.
    max: (f32, f32),
    pop: Pop,
    hook: HHOOK,
    covered: bool,
    /// ¿El cajón está abierto? `dw` es su ancho de ahora, que va detrás al animar.
    drawer: bool,
    dw: f32,
    /// Lugar del cajón donde caería lo que se arrastra.
    gap: Option<usize>,
    grab: Option<Grab>,
    /// El cajón se abrió solo al arrastrar algo encima: se cierra solo si no se suelta.
    auto_open: bool,
    /// Se están arrastrando archivos desde afuera sobre la barra.
    ole: bool,
    born: Instant,
    bounce: Option<(String, Instant)>,
    /// Alt+Tab propio: ventanas por orden de uso y la elegida.
    switch: Option<(Vec<(isize, String)>, usize)>,
    sw: Pane,
    /// Miniaturas de DWM, una por ventana de `switch`; 0 si no se pudo.
    thumbs: Vec<isize>,
    /// ¿Escritorio al frente, o ninguna ventana tapa el lugar de la isla abierta?
    free: bool,
    /// La miniatura sobre la barra: ID del programa. Usa la misma ventana que Alt+Tab.
    peek: Option<String>,
    /// Isla de 0 (rayita) a 1 (abierta), animada.
    isla_t: f32,
    /// Desplazamiento que les queda a la barra y a la isla al cambiar de lugar, en píxeles.
    slide: [(f32, f32); 2],
    /// Lugares de la isla y la barra en la última colocación, para animar el cambio.
    spot: (String, String),
    /// Refrescos del vidrio seguidos sin cambios: con muchos, baja la frecuencia.
    idle: u32,
}

/// Icono del cajón agarrado con el ratón para cambiarlo de lugar.
pub struct Grab {
    pub i: usize,
    x: f32,
    pub moved: bool,
}

thread_local!(static APP: RefCell<Option<App>> = const { RefCell::new(None) });

/// Da acceso al estado. Devuelve `None` si ya está en uso: Windows puede llamar a `wndproc`
/// en mitad de otra llamada, así que aquí dentro no se muestran, ocultan ni enfocan ventanas.
fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

fn hw(h: isize) -> HWND {
    HWND(h as _)
}

impl App {
    fn name(&self, id: &str) -> String {
        self.names.get(id).cloned().unwrap_or_else(|| shell::stem(id))
    }

    /// Relee las apps instaladas y carga sus iconos.
    fn scan(&mut self) {
        self.scanned = Instant::now();
        let Ok((all, list)) = shell::start_list() else { return };
        self.names = all.into_iter().map(|(n, i)| (i, n)).collect();
        self.list = list;
        self.targets = self.pins[0].iter().map(|p| (p.clone(), shell::target(p).to_lowercase())).collect();
        for e in &self.list {
            load(&mut self.icons, &e.id, (24.0 * self.start.k).round() as i32);
        }
        for p in &self.pins[1] {
            load(&mut self.icons, p, (32.0 * self.start.k).round() as i32);
        }
    }

    /// Actualiza los botones de la barra. Devuelve si algo cambió.
    fn refresh_tasks(&mut self) -> bool {
        let pins = &self.pins[0];
        let mut tasks: Vec<Task> = pins.iter().map(|p| Task { id: p.clone(), name: self.name(p), wins: vec![] }).collect();
        // Las que ya estaban conservan su sitio.
        tasks.extend(self.tasks.iter().filter(|t| !pins.contains(&t.id)).map(|t| Task { wins: vec![], ..t.clone() }));
        for (h, id) in shell::windows(&mut self.ids) {
            let low = id.to_lowercase();
            match tasks.iter_mut().find(|t| t.id == id || self.targets.get(&t.id).is_some_and(|x| shell::runs(x, &low))) {
                Some(t) => t.wins.push(h),
                None => tasks.push(Task { name: self.name(&id), id, wins: vec![h] }),
            }
        }
        tasks.retain(|t| !t.wins.is_empty() || pins.contains(&t.id));
        let front = unsafe { GetForegroundWindow().0 as isize };
        let changed = tasks != self.tasks || front != self.front;
        (self.tasks, self.front) = (tasks, front);
        changed
    }

    /// Resultados de la búsqueda, incluidas las apps dentro de carpetas.
    fn found(&self) -> Vec<Entry> {
        let mut out: Vec<Entry> = vec![];
        for e in &self.list {
            if e.kids.is_empty() {
                out.push(e.clone());
            }
            out.extend(e.kids.iter().map(|k| Entry { sub: e.name.clone(), ..k.clone() }));
        }
        out.retain(|e| shell::contains(&e.name, &self.query));
        out
    }

    /// La GPU se reinició o falló el dibujo: se rehace todo en el próximo refresco.
    fn lost(&mut self) {
        for p in [&mut self.bar, &mut self.island, &mut self.start, &mut self.panel, &mut self.sw] {
            p.reset();
        }
        if let Ok(g) = Gpu::new() {
            self.gpu = g;
        }
    }

    /// La isla se abre con el ratón encima o con algo suyo abierto.
    fn isla_shown(&self) -> bool {
        self.island.mouse.0 >= 0.0 || self.panel_open || self.free
    }

    fn paint(&self) {
        self.bar.paint();
        self.island.paint();
        if self.open {
            self.start.paint();
        }
        if self.panel_open {
            self.panel.paint();
        }
        if self.switch.is_some() {
            self.sw.paint();
        }
    }

    /// Relee lo que muestra el panel abierto.
    fn refresh_panel(&mut self) {
        match self.page {
            Page::Mixer if self.drag.is_none() => {
                let apps = audio::apps(&self.mix);
                self.mix = audio::master().map(|m| [vec![m], apps].concat()).unwrap_or_default();
            }
            Page::Tools => self.tools = tools::State::read(),
            _ => {}
        }
        self.panel.paint();
    }

    /// Dónde va cada ventana: barra, Inicio, panel e isla, en píxeles físicos.
    fn layout(&self) -> [RECT; 5] {
        let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        let px = |v: f32| (v * self.k).round() as i32;
        let rect = |x: i32, y: i32, wide: i32, high: i32| RECT { left: x, top: y, right: x + wide, bottom: y + high };
        let m = px(MARGIN);
        // Al arrancar, la barra sube desde abajo y la isla baja desde arriba, con un rebote al llegar.
        let t = ((self.born.elapsed().as_secs_f32() - 0.15) / 0.45).clamp(0.0, 1.0) - 1.0;
        let off = px(90.0 * -(2.70158 * t.powi(3) + 1.70158 * t.powi(2)));
        let kb = self.k * self.cfg.v[cfg::BARRA] / 100.0;
        let (bw, bh) = ((self.bar_layout().w * kb).round() as i32, (BAR_H * kb).round() as i32);
        let bx = match self.cfg.lugar.as_str() {
            "bl" => m,
            "br" => w - m - bw,
            _ => (w - bw) / 2,
        };
        // Escondida queda una rayita; con el ratón encima se abre entera.
        let ki = self.k * self.cfg.v[cfg::ISLAK] / 100.0;
        let t = self.isla_t;
        let lerp = |a: f32, b: f32| (a + (b - a) * t).round() as i32;
        let (iw, ih) = (lerp(110.0 * self.k, ISLA_W * ki), lerp(12.0 * self.k, ISLA_H * ki));
        // El panel usa el tamaño ya aplicado: no se corre mientras se arrastra su control.
        let ih0 = px(ISLA_H * self.sizes[cfg::ISLAK] / 100.0);
        let top = self.cfg.isla.starts_with('t');
        let ix = match &self.cfg.isla[1..] {
            "l" => m,
            "r" => w - m - iw,
            _ => (w - iw) / 2,
        };
        // Inicio se abre sobre la barra y el panel junto a la isla, siempre hacia el centro.
        let ks = self.sizes[cfg::START] / 100.0;
        let (sw, sh) = (px(START_W * ks), px(675.0 * ks).min(h - 2 * m - bh - px(24.0)));
        let kp = self.sizes[cfg::PANEL] / 100.0;
        let (pw, ph) = (px(panel::W * kp), px(self.panel_height() * kp).min(h - 2 * m - ih0 - px(24.0)));
        let [(sx, sy), (ux, uy)] = self.slide.map(|(x, y)| (x as i32, y as i32));
        [
            rect(bx + sx, h - m - bh + off + sy, bw, bh),
            rect((bx + bw / 2 - sw / 2).clamp(m, w - m - sw), h - m - bh - px(12.0) - sh, sw, sh),
            rect((ix + iw / 2 - pw / 2).clamp(m, w - m - pw), if top { m + ih0 + px(12.0) } else { h - m - ih0 - px(12.0) - ph }, pw, ph),
            rect(ix + ux, if top { m - off } else { h - m - ih + off } + uy, iw, ih),
            {
                let n = self.switch.as_ref().map_or(1, |s| s.0.len().clamp(1, SW_MAX)) as f32;
                let (zw, zh) = (px(16.0 + SW_CARD * n), px(SW_H));
                // La miniatura de la barra sale arriba de su icono; Alt+Tab, al centro.
                let at = self.peek.as_ref().and_then(|id| self.tasks.iter().position(|t| &t.id == id));
                let icon = at.and_then(|i| self.slots().into_iter().find(|s| s.0 == i));
                match icon {
                    Some((_, sx)) => {
                        let cx = bx + ((sx + draw::SLOT / 2.0) * kb) as i32;
                        rect((cx - zw / 2).clamp(m, w - m - zw), h - m - bh + off - px(10.0) - zh, zw, zh)
                    }
                    None => rect((w - zw) / 2, (h - zh) / 2, zw, zh),
                }
            },
        ]
    }

    /// Ancla `id` en el lugar `at` del cajón; si ya estaba, solo lo mueve. Guarda la lista.
    fn pin_at(&mut self, id: &str, at: usize) {
        let pins = &mut self.pins[0];
        pins.retain(|p| p != id);
        pins.insert(at.min(pins.len()), id.into());
        self.targets.insert(id.into(), shell::target(id).to_lowercase());
        save_pins(&self.pins);
        self.refresh_tasks();
    }

    fn unpin(&mut self, id: &str) {
        self.pins[0].retain(|p| p != id);
        save_pins(&self.pins);
        self.refresh_tasks();
    }

    /// Valor de un deslizador, de 0 a 1.
    fn value(&self, s: &Slide) -> f32 {
        match s {
            Slide::Volume(key) => self.mix.iter().find(|c| c.key == *key).map_or(0.0, |c| c.level),
            Slide::Set(i) => (self.cfg.v[*i] - SETTINGS[*i].min) / (SETTINGS[*i].max - SETTINGS[*i].min),
        }
    }

    fn slide(&mut self, s: &Slide, v: f32) {
        let v = v.clamp(0.0, 1.0);
        match s {
            Slide::Volume(key) => {
                audio::set_level(key, v);
                if let Some(c) = self.mix.iter_mut().find(|c| c.key == *key) {
                    c.level = v;
                }
            }
            Slide::Set(i) => {
                let s = &SETTINGS[*i];
                self.cfg.v[*i] = (s.min + v * (s.max - s.min)).round();
                if *i == cfg::BARRA || *i == cfg::ISLAK {
                    kick(); // en vivo: el paso de animación las acomoda
                }
            }
        }
        self.paint();
    }
}

// ---------------------------------------------------------------- acciones

fn show_start(on: bool) {
    let Some((start, was)) = with(|a| {
        let was = std::mem::replace(&mut a.open, on);
        (a.query, a.sel, a.scroll, a.pop) = (String::new(), 0, 0.0, Pop::None);
        a.start.mouse = (-1.0, -1.0);
        if was && !on {
            a.closed = Instant::now();
        }
        a.bar.paint();
        a.start.paint();
        (a.start.hwnd, was)
    }) else {
        return;
    };
    unsafe {
        if on {
            focus(start);
        } else if was {
            _ = ShowWindow(start, SW_HIDE);
            with(|a| {
                if a.scanned.elapsed() > Duration::from_secs(60) {
                    a.scan();
                }
            });
        }
    }
}

/// Abre el panel en una página, o lo cierra.
fn show_panel(page: Option<Page>) {
    if page == Some(Page::Tools) {
        tools::bluetooth(false);
    }
    let Some((hwnd, was)) = with(|a| {
        let was = std::mem::replace(&mut a.panel_open, page.is_some());
        if let Some(p) = page {
            (a.page, a.pscroll) = (p, 0.0);
            a.refresh_panel();
        }
        a.drag = None;
        a.panel.mouse = (-1.0, -1.0);
        (a.panel.hwnd, was)
    }) else {
        return;
    };
    if page.is_none() {
        if was {
            unsafe { _ = ShowWindow(hwnd, SW_HIDE) };
        }
        return;
    }
    place();
    if !was {
        focus(hwnd);
    }
}

/// Muestra una ventana propia y le da el teclado.
fn focus(hwnd: HWND) {
    unsafe {
        _ = ShowWindow(hwnd, SW_SHOW);
        if !SetForegroundWindow(hwnd).as_bool() {
            // Windows solo cede el foco a quien acaba de enviar o recibir una pulsación.
            shell::keys(&[VIRTUAL_KEY(0xFF)]);
            _ = SetForegroundWindow(hwnd);
        }
    }
}

/// Cambia los ajustes, los guarda y los aplica.
fn change(f: impl FnOnce(&mut Cfg)) {
    with(|a| {
        f(&mut a.cfg);
        a.saved = a.cfg.save();
        a.paint();
    });
    place();
}

fn act(a: Act) {
    match a {
        Act::None | Act::Search => _ = with(|a| a.pop = Pop::None),
        Act::Inside | Act::Slide(_) => {}
        Act::Peek(n) => {
            // Clic en una tarjeta, de la barra o de Alt+Tab: trae esa ventana.
            let win = with(|a| a.switch.as_ref().and_then(|s| s.0.get(n)).map(|w| w.0)).flatten();
            close_switch();
            if let Some(x) = win {
                unsafe {
                    if IsIconic(hw(x)).as_bool() {
                        _ = ShowWindowAsync(hw(x), SW_RESTORE);
                    }
                    _ = SetForegroundWindow(hw(x));
                }
            }
        }
        Act::Start => {
            // Pulsar el botón ya le quitó el foco a Inicio y lo cerró: no hay que reabrirlo.
            let on = with(|a| !a.open && a.closed.elapsed() > Duration::from_millis(200));
            show_start(on == Some(true));
        }
        Act::Task(i) => {
            if let Some(Some((t, front))) = with(|a| a.tasks.get(i).map(|t| (t.clone(), a.front))) {
                task(&t, front);
                with(|a| a.bounce = Some((t.id, Instant::now())));
                kick();
                unsafe { SetTimer(Some(hw(BAR.load(Relaxed))), SHUT_SOON, 260, None) };
            }
        }
        Act::Drawer => {
            with(|a| (a.drawer, a.auto_open) = (!a.drawer, false));
            kick();
        }
        Act::Tray => {
            let open = with(|a| a.panel_open && a.page == Page::Tray) == Some(true);
            show_panel((!open).then_some(Page::Tray));
        }
        Act::TrayIcon(k) => {
            show_panel(None);
            tray::click(&k, false);
        }
        Act::Net | Act::Volume => {
            let page = if a == Act::Volume { Page::Mixer } else { Page::Tools };
            let open = with(|a| a.panel_open && a.page == page) == Some(true);
            show_panel((!open).then_some(page));
        }
        Act::Page(p) => show_panel(Some(p)),
        Act::Mute(key) => _ = with(|a| {
            if let Some(c) = a.mix.iter_mut().find(|c| c.key == key) {
                c.mute = !c.mute;
                audio::set_mute(&key, c.mute);
            }
        }),
        Act::Tool(id) => {
            if !tools::stays(&id) {
                show_panel(None);
            }
            tools::run(&id);
        }
        Act::Pick(id) => change(|c| match c.tools.iter().position(|t| *t == id) {
            Some(i) => _ = c.tools.remove(i),
            None => c.tools.push(id),
        }),
        Act::Raise(i) => change(|c| c.tools.swap(i - 1, i)),
        Act::Glass(on) => change(|c| c.glass = on),
        Act::Swatch(v) => change(|c| c.v[cfg::HUE..=cfg::LUM].copy_from_slice(&v)),
        Act::Reset => change(|c| *c = Cfg { tools: std::mem::take(&mut c.tools), ..Cfg::default() }),
        Act::Link(uri) => {
            show_panel(None);
            shell::open(uri, "");
        }
        Act::Clock => shell::keys(&[VK_LWIN, VK_N]),
        Act::Open(id) => {
            show_start(false);
            shell::open(&shell::shell_path(&id), "");
        }
        Act::Folder(i) => _ = with(|a| (a.pop, a.fscroll) = (Pop::Folder(i), 0.0)),
        Act::View => _ = with(|a| a.pop = Pop::View),
        Act::Power => _ = with(|a| a.pop = Pop::Power),
        Act::Settings => {
            show_start(false);
            shell::open("ms-settings:", "");
        }
        Act::Account => {
            show_start(false);
            shell::open("ms-settings:yourinfo", "");
        }
        Act::Do(n) => {
            show_start(false);
            power(n);
        }
    }
    with(|a| a.paint());
    tick();
}

/// 0 bloquear, 1 suspender, 2 apagar, 3 reiniciar. En vista previa no hace nada.
pub fn power(n: u8) {
    if with(|a| a.preview) != Some(false) {
        return;
    }
    unsafe {
        match n {
            0 => _ = LockWorkStation(),
            1 => _ = SetSuspendState(0, 0, 0),
            2 => shell::open("shutdown.exe", "/s /hybrid /t 0"),
            _ => shell::open("shutdown.exe", "/r /t 0"),
        }
    }
}

/// Abre la app, la trae al frente, pasa a su siguiente ventana o la minimiza.
fn task(t: &Task, front: isize) {
    let Some(first) = t.wins.first() else { return shell::open(&shell::shell_path(&t.id), "") };
    let next = match t.wins.iter().position(|w| *w == front) {
        Some(_) if t.wins.len() == 1 => {
            unsafe { _ = ShowWindowAsync(hw(front), SW_MINIMIZE) };
            return;
        }
        Some(p) => t.wins[(p + 1) % t.wins.len()],
        None => *first,
    };
    unsafe {
        if IsIconic(hw(next)).as_bool() {
            _ = ShowWindowAsync(hw(next), SW_RESTORE);
        }
        _ = SetForegroundWindow(hw(next));
    }
}

// ---------------------------------------------------------------- Windows

/// Muestra u oculta la barra de tareas original.
fn native(show: bool) {
    unsafe {
        if let Some(t) = tray::native()
            && IsWindowVisible(t).as_bool() != show
        {
            _ = ShowWindowAsync(t, if show { SW_SHOWNA } else { SW_HIDE });
        }
    }
}

/// Aplica tamaños y modo de vidrio, y coloca las ventanas.
fn place() {
    let Some((panes, rects, glass, fps)) = with(|a| {
        if a.sizes[cfg::TEXT] != a.cfg.v[cfg::TEXT]
            && let Ok(f) = draw::fonts(a.cfg.v[cfg::TEXT] / 100.0)
        {
            a.f = f;
        }
        if a.drag.is_none() {
            a.sizes = a.cfg.v;
        }
        a.bar.k = a.k * a.cfg.v[cfg::BARRA] / 100.0;
        a.island.k = a.k * a.cfg.v[cfg::ISLAK] / 100.0;
        a.sw.k = a.k;
        a.start.k = a.k * a.sizes[cfg::START] / 100.0;
        a.panel.k = a.k * a.sizes[cfg::PANEL] / 100.0;
        // Cambio de lugar: arrancan desde donde estaban y se deslizan.
        let spot = (a.cfg.isla.clone(), a.cfg.lugar.clone());
        let old = a.rects;
        let jump = !a.spot.0.is_empty() && a.spot != spot;
        a.spot = spot;
        a.rects = a.layout();
        if jump {
            for (s, i) in [(0, 0), (1, 3)] {
                a.slide[s] = ((old[i].left - a.rects[i].left) as f32, (old[i].top - a.rects[i].top) as f32);
            }
            a.rects = a.layout();
            kick();
        }
        if !a.cfg.glass {
            a.gpu.stop();
        }
        a.paint();
        ([a.bar.hwnd, a.start.hwnd, a.panel.hwnd, a.island.hwnd, a.sw.hwnd], a.rects, a.cfg.glass, a.cfg.v[cfg::FPS])
    }) else {
        return;
    };
    unsafe {
        for (h, q) in panes.into_iter().zip(rects) {
            // Sin esto, el vidrio se capturaría a sí mismo.
            _ = SetWindowDisplayAffinity(h, if glass { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE });
            let (w, t) = (q.right - q.left, q.bottom - q.top);
            _ = SetWindowPos(h, Some(HWND_TOPMOST), q.left, q.top, w, t, SWP_NOACTIVATE);
        }
        if glass {
            SetTimer(Some(panes[0]), FRAME, (1000.0 / fps) as u32, None);
        } else {
            _ = KillTimer(Some(panes[0]), FRAME);
        }
    }
}

static LOW: AtomicIsize = AtomicIsize::new(0);

/// Pide a Explorer que reserve `size` píxeles en un borde, para que las ventanas maximizadas no
/// queden debajo. Abajo se suman sobre el hueco de su barra. Con 0 devuelve el espacio.
fn reserve(h: HWND, edge: u32, size: i32, now: &AtomicIsize) {
    let old = now.swap(size as isize, Relaxed) as i32;
    if old == size {
        return;
    }
    unsafe {
        let (w, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let mut d = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: h, uEdge: edge, ..Default::default() };
        if size == 0 {
            SHAppBarMessage(ABM_REMOVE, &mut d);
            return;
        }
        if old == 0 {
            SHAppBarMessage(ABM_NEW, &mut d);
        }
        let top = edge == ABE_TOP;
        d.rc = if top { RECT { left: 0, top: 0, right: w, bottom: size } } else { RECT { left: 0, top: sh - size, right: w, bottom: sh } };
        SHAppBarMessage(ABM_QUERYPOS, &mut d); // se corre hasta lo que ya reservó Windows
        if top {
            d.rc.bottom = d.rc.top + size;
        } else {
            d.rc.top = d.rc.bottom - size;
        }
        SHAppBarMessage(ABM_SETPOS, &mut d);
    }
}

/// Cierra la ventana de miniaturas, sea Alt+Tab o la de la barra.
fn close_switch() {
    SWITCHING.store(false, Relaxed);
    let h = with(|a| {
        unthumb(a);
        (a.switch, a.peek) = (None, None);
        a.sw.hwnd
    });
    if let Some(h) = h {
        unsafe { _ = ShowWindow(h, SW_HIDE) };
    }
}

/// Suelta las miniaturas de DWM.
fn unthumb(a: &mut App) {
    for t in a.thumbs.drain(..).filter(|t| *t != 0) {
        unsafe { _ = DwmUnregisterThumbnail(t) };
    }
}

/// Muestra las ventanas del programa `target` arriba de su icono, o esconde la miniatura.
fn peek(target: Option<usize>) {
    let Some(Some((h, on))) = with(|a| {
        // Alt+Tab abierto no se toca; sin cambios, tampoco.
        let id = target.map(|i| a.tasks[i].id.clone());
        if (a.peek.is_none() && a.switch.is_some()) || a.peek == id {
            return None;
        }
        unthumb(a);
        a.peek = id;
        a.switch = target.map(|i| {
            let t = &a.tasks[i];
            let l: Vec<(isize, String)> = t.wins.iter().map(|w| (*w, t.id.clone())).collect();
            let to = a.sw.hwnd;
            a.thumbs = l.iter().map(|w| unsafe { DwmRegisterThumbnail(to, hw(w.0)) }.unwrap_or(0)).collect();
            (l, 0)
        });
        a.sw.mouse = (-1.0, -1.0);
        Some((a.sw.hwnd, target.is_some()))
    }) else {
        return;
    };
    place();
    unsafe { _ = ShowWindow(h, if on { SW_SHOWNA } else { SW_HIDE }) };
}

/// Ventanas de apps, de la más reciente a la más vieja (orden Z).
fn recent(ids: &mut HashMap<isize, String>) -> Vec<(isize, String)> {
    let mut z = vec![];
    let mut h = unsafe { GetTopWindow(None) }.ok();
    while let Some(x) = h.filter(|x| !x.is_invalid()) {
        z.push(x.0 as isize);
        h = unsafe { GetWindow(x, GW_HWNDNEXT) }.ok();
    }
    let mut l = shell::windows(ids);
    l.sort_by_key(|w| z.iter().position(|x| *x == w.0));
    l
}

/// Alto de la barra de Windows, oculta o no: Explorer sigue reservando su hueco.
fn native_height() -> i32 {
    let mut q = RECT::default();
    unsafe {
        match tray::native() {
            Some(t) if GetWindowRect(t, &mut q).is_ok() => q.bottom - q.top,
            _ => 0,
        }
    }
}

/// Arranca las animaciones; cada paso decide si sigue.
fn kick() {
    unsafe { SetTimer(Some(hw(BAR.load(Relaxed))), ANIM, 15, None) };
}

/// Un paso: arranque, cajón que se abre o se cierra y rebote de un icono.
fn animate() {
    let more = with(|a| {
        let target = a.drawer_target();
        let d = target - a.dw;
        a.dw = if d.abs() < 0.6 { target } else { a.dw + d * 0.3 };
        if a.bounce.as_ref().is_some_and(|b| b.1.elapsed() > Duration::from_millis(700)) {
            a.bounce = None;
        }
        let shown = if a.isla_shown() { 1.0 } else { 0.0 };
        let d = shown - a.isla_t;
        a.isla_t = if d.abs() < 0.02 { shown } else { a.isla_t + d * 0.28 };
        for s in &mut a.slide {
            *s = if s.0.abs() + s.1.abs() < 1.0 { (0.0, 0.0) } else { (s.0 * 0.72, s.1 * 0.72) };
        }
        a.bar.paint();
        a.island.paint();
        a.dw != target
            || a.bounce.is_some()
            || a.born.elapsed() < Duration::from_millis(700)
            || a.isla_t != shown
            || a.slide != [(0.0, 0.0); 2]
    });
    place();
    if more != Some(true) {
        unsafe { _ = KillTimer(Some(hw(BAR.load(Relaxed))), ANIM) };
    }
}

/// Algo entró arrastrándose a la barra: si son archivos, el cajón se abre en un momento.
pub fn drag_enter(files: bool) {
    with(|a| a.ole = files);
    if files {
        unsafe { SetTimer(Some(hw(BAR.load(Relaxed))), OPEN_SOON, 250, None) };
    }
}

/// Mueve el hueco bajo el ratón (`x` en píxeles de pantalla). Devuelve si se acepta lo que llega.
pub fn drag_over(x: i32) -> bool {
    let ok = with(|a| {
        let gap = (a.ole && a.drawer).then(|| a.slot_at((x - a.rects[0].left) as f32 / a.k));
        if gap != a.gap {
            a.gap = gap;
            a.bar.paint();
        }
        a.ole
    });
    kick();
    ok == Some(true)
}

pub fn drag_leave() {
    unsafe { _ = KillTimer(Some(hw(BAR.load(Relaxed))), OPEN_SOON) };
    with(|a| {
        (a.ole, a.gap) = (false, None);
        if std::mem::take(&mut a.auto_open) {
            a.drawer = false;
        }
    });
    kick();
}

/// Ancla lo soltado donde estaba el hueco, o al final si el cajón seguía cerrado.
pub fn drag_drop(files: Vec<String>) {
    let bar = hw(BAR.load(Relaxed));
    unsafe { _ = KillTimer(Some(bar), OPEN_SOON) };
    let auto = with(|a| {
        let at = a.gap.filter(|_| a.drawer).unwrap_or(usize::MAX);
        for (n, f) in files.iter().enumerate() {
            a.pin_at(f, at.saturating_add(n));
        }
        if let Some(f) = files.first() {
            a.bounce = Some((f.clone(), Instant::now()));
        }
        (a.ole, a.gap) = (false, None);
        std::mem::take(&mut a.auto_open)
    });
    if auto == Some(true) {
        unsafe { SetTimer(Some(bar), SHUT_SOON, 900, None) };
    }
    kick();
}

/// Suelta el icono agarrado: lo ancla en su lugar nuevo. Una app abierta sin anclar solo se ancla
/// si cae entre las ancladas.
fn release(g: Grab, inside: bool) {
    with(|a| {
        let at = a.gap.take();
        a.grab = None;
        let (Some(at), Some(t), true) = (at, a.tasks.get(g.i), inside) else { return };
        let id = t.id.clone();
        let pinned = a.pins[0].contains(&id);
        if pinned || at <= a.pins[0].len() {
            a.pin_at(&id, at);
        }
    });
    kick();
}

fn tick() {
    let now = unsafe { GetLocalTime() };
    let status = Status {
        clock: format!("{:02}:{:02}", now.wHour, now.wMinute),
        date: format!("{:02}/{:02}/{}", now.wDay, now.wMonth, now.wYear),
        online: shell::online(),
        volume: audio::master().filter(|m| !m.mute).map(|m| (m.level * 100.0).round() as u32),
    };
    let full = covered();
    let Some((panes, preview, changed, moved, low)) = with(|a| {
        let front = a.front;
        if a.refresh_tasks() | (status != a.status) {
            a.status = status;
            a.bar.paint();
            a.island.paint();
            kick();
        }
        // Clic afuera: otra ventana pasó al frente y el cajón se cierra.
        if a.drawer && !a.ole && a.grab.is_none() && a.front != front {
            (a.drawer, a.auto_open) = (false, false);
            kick();
        }
        if a.panel_open {
            a.refresh_panel();
        }
        let changed = std::mem::replace(&mut a.covered, full) != full;
        a.free = isla_free(a);
        if a.isla_shown() != (a.isla_t > 0.5) {
            kick();
        }
        let rects = a.layout();
        let px = |v: f32| (v * a.k).round() as i32;
        let low = (px(MARGIN) + (BAR_H * a.k * a.cfg.v[cfg::BARRA] / 100.0) as i32 - native_height()).max(0);
        ([a.bar.hwnd, a.island.hwnd], a.preview, changed, rects != a.rects, low)
    }) else {
        return;
    };
    // Otro programa pudo minimizarlas al despejar el escritorio.
    let iconic = panes.iter().any(|h| unsafe { IsIconic(*h).as_bool() });
    if iconic {
        panes.iter().for_each(|h| unsafe { _ = ShowWindow(*h, SW_SHOWNOACTIVATE) });
    }
    if moved || iconic {
        place();
    }
    let show = !full;
    for h in panes {
        unsafe {
            if IsWindowVisible(h).as_bool() != show {
                _ = ShowWindow(h, if show { SW_SHOWNA } else { SW_HIDE });
            }
        }
    }
    // A pantalla completa (un juego, un video) se esconden también en la vista previa.
    if preview {
        return;
    }
    native(false);
    tray::keep();
    reserve(panes[0], ABE_BOTTOM, low, &LOW);
    if changed {
        hook(!full);
    }
}

/// ¿Hay que dejar la isla abierta? Sí con el escritorio al frente o si ninguna ventana
/// (sin minimizar) toca el lugar que ocupa abierta.
fn isla_free(a: &App) -> bool {
    unsafe {
        if matches!(shell::class(GetForegroundWindow()).as_str(), "Progman" | "WorkerW") {
            return true;
        }
        let (w, h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let ki = a.k * a.cfg.v[cfg::ISLAK] / 100.0;
        let (iw, ih, m) = ((ISLA_W * ki) as i32, (ISLA_H * ki) as i32, (MARGIN * a.k) as i32);
        let x = match &a.cfg.isla[1..] {
            "l" => m,
            "r" => w - m - iw,
            _ => (w - iw) / 2,
        };
        let y = if a.cfg.isla.starts_with('t') { m } else { h - m - ih };
        !a.tasks.iter().flat_map(|t| &t.wins).any(|&v| {
            let mut q = RECT::default();
            !IsIconic(hw(v)).as_bool()
                && DwmGetWindowAttribute(hw(v), DWMWA_EXTENDED_FRAME_BOUNDS, &mut q as *mut _ as _, size_of::<RECT>() as u32).is_ok()
                && q.left < x + iw
                && q.right > x
                && q.top < y + ih
                && q.bottom > y
        })
    }
}

/// ¿La ventana activa ocupa toda la pantalla (un juego, un vídeo)?
fn covered() -> bool {
    unsafe {
        let f = GetForegroundWindow();
        let mut q = RECT::default();
        if f.is_invalid() || GetWindowRect(f, &mut q).is_err() {
            return false;
        }
        let (w, h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let shell_ui = ["Progman", "WorkerW", "XamlExplorerHostIslandWindow", "Windows.UI.Core.CoreWindow"];
        q.left <= 0 && q.top <= 0 && q.right >= w && q.bottom >= h && !shell_ui.contains(&shell::class(f).as_str())
    }
}

/// El gancho solo detecta si la tecla Windows se pulsó sola. A pantalla completa se quita.
fn hook(on: bool) {
    with(|a| unsafe {
        if !a.hook.is_invalid() {
            _ = UnhookWindowsHookEx(a.hook);
            a.hook = HHOOK::default();
        }
        if on {
            a.hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0).unwrap_or_default();
        }
    });
}

unsafe extern "system" fn on_key(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        // SAFETY: con code >= 0, Windows pasa en `l` un KBDLLHOOKSTRUCT válido durante la llamada.
        if code >= 0 && (*(l.0 as *const KBDLLHOOKSTRUCT)).dwExtraInfo != shell::MINE {
            let vk = VIRTUAL_KEY((*(l.0 as *const KBDLLHOOKSTRUCT)).vkCode as u16);
            let win = vk == VK_LWIN || vk == VK_RWIN;
            let down = matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            let alt = (*(l.0 as *const KBDLLHOOKSTRUCT)).flags.0 & LLKHF_ALTDOWN.0 != 0;
            let bar = Some(hw(BAR.load(Relaxed)));
            // Alt+Tab propio: el de Windows es gris y vestirlo tiraba al Explorador.
            if vk == VK_TAB && down && alt {
                SWITCHING.store(true, Relaxed);
                let back = usize::from(GetAsyncKeyState(VK_SHIFT.0 as i32) < 0);
                _ = PostMessageW(bar, SWITCH, WPARAM(back), LPARAM(0));
                return LRESULT(1);
            }
            if SWITCHING.load(Relaxed) {
                if vk == VK_ESCAPE && down {
                    SWITCHING.store(false, Relaxed);
                    _ = PostMessageW(bar, CANCEL, WPARAM(0), LPARAM(0));
                    return LRESULT(1);
                }
                if matches!(vk, VK_MENU | VK_LMENU | VK_RMENU) && !down {
                    SWITCHING.store(false, Relaxed);
                    // Tecla vacía: soltar Alt no abre el menú de la ventana y Windows nos deja darle el frente.
                    shell::keys(&[VIRTUAL_KEY(0xFF)]);
                    _ = PostMessageW(bar, COMMIT, WPARAM(0), LPARAM(0));
                }
            }
            let held = GetAsyncKeyState(VK_LWIN.0 as i32) < 0 || GetAsyncKeyState(VK_RWIN.0 as i32) < 0;
            if held && down && (0x31..=0x39).contains(&vk.0) {
                WIN_ALONE.store(false, Relaxed);
                // Tecla vacía: así al soltar Win no se abre el Inicio de Windows.
                shell::keys(&[VIRTUAL_KEY(0xFF)]);
                _ = PostMessageW(bar, LAUNCH, WPARAM((vk.0 - 0x31) as usize), LPARAM(0));
                return LRESULT(1);
            }
            if !win {
                WIN_ALONE.store(false, Relaxed);
            } else if !down {
                if WIN_ALONE.swap(false, Relaxed) {
                    // Se retiene la subida y se reenvía tras una tecla vacía: así Windows no abre
                    // su propio Inicio, por rápida que sea la pulsación.
                    shell::keys(&[VIRTUAL_KEY(0xFF)]);
                    shell::key_up(vk);
                    _ = PostMessageW(Some(hw(BAR.load(Relaxed))), TOGGLE, WPARAM(0), LPARAM(0));
                    return LRESULT(1);
                }
            } else if GetAsyncKeyState(vk.0 as i32) >= 0 {
                // Primera pulsación, no repetición. Win+E, Win+R, etc. pasan sin tocar.
                WIN_ALONE.store(true, Relaxed);
            }
        }
        CallNextHookEx(None, code, w, l)
    }
}

/// Abre un menú donde está el ratón, hacia arriba si está en la mitad de abajo.
fn popup(hwnd: HWND, m: HMENU) -> usize {
    unsafe {
        let mut p = POINT::default();
        _ = GetCursorPos(&mut p);
        let align = if p.y > GetSystemMetrics(SM_CYSCREEN) / 2 { TPM_BOTTOMALIGN } else { TPM_TOPALIGN };
        _ = SetForegroundWindow(hwnd);
        let n = TrackPopupMenu(m, TPM_RETURNCMD | align, p.x, p.y, None, hwnd, None).0 as usize;
        _ = DestroyMenu(m);
        n
    }
}

/// Opciones de un icono del cajón.
fn task_menu(hwnd: HWND, i: usize) {
    let Some(Some((id, pinned, wins))) = with(|a| a.tasks.get(i).map(|t| (t.id.clone(), a.pins[0].contains(&t.id), t.wins.clone()))) else {
        return;
    };
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        _ = AppendMenuW(m, MF_STRING, 1, if pinned { w!("Desanclar de la barra") } else { w!("Anclar a la barra") });
        if !wins.is_empty() {
            _ = AppendMenuW(m, MF_STRING, 2, if wins.len() > 1 { w!("Cerrar todas las ventanas") } else { w!("Cerrar ventana") });
        }
        match popup(hwnd, m) {
            1 => _ = with(|a| if pinned { a.unpin(&id) } else { a.pin_at(&id, usize::MAX) }),
            2 => wins.iter().for_each(|w| _ = PostMessageW(Some(hw(*w)), WM_CLOSE, WPARAM(0), LPARAM(0))),
            _ => {}
        }
    }
    kick();
}

/// Configuración de la barra: lugares fijos, orden, lado del cajón, arranque y salida.
fn bar_menu(hwnd: HWND) {
    let Some(c) = with(|a| a.cfg.clone()) else { return };
    let flag = |on: bool, off: bool| MF_STRING | if on { MF_CHECKED } else { MF_UNCHECKED } | if off { MF_GRAYED } else { MF_ENABLED };
    unsafe {
        let (Ok(m), Ok(isla), Ok(lugar), Ok(orden), Ok(lado)) = (CreatePopupMenu(), CreatePopupMenu(), CreatePopupMenu(), CreatePopupMenu(), CreatePopupMenu()) else {
            return;
        };
        let names = ["Arriba a la izquierda", "Arriba al centro", "Arriba a la derecha", "Abajo a la izquierda", "Abajo a la derecha"];
        for (i, (k, n)) in ISLA.iter().zip(names).enumerate() {
            _ = AppendMenuW(isla, flag(c.isla == *k, Cfg::clashes(k, &c.lugar)), 100 + i, &HSTRING::from(n));
        }
        for (i, (k, n)) in LUGAR.iter().zip(["Abajo a la izquierda", "Abajo al centro", "Abajo a la derecha"]).enumerate() {
            _ = AppendMenuW(lugar, flag(c.lugar == *k, Cfg::clashes(&c.isla, k)), 200 + i, &HSTRING::from(n));
        }
        _ = AppendMenuW(orden, flag(c.inicio_primero, false), 300, w!("Inicio y después ⇆"));
        _ = AppendMenuW(orden, flag(!c.inicio_primero, false), 301, w!("⇆ y después Inicio"));
        let edge = c.lugar != "bc";
        _ = AppendMenuW(lado, flag(c.opens_left(), edge), 400, w!("Hacia la izquierda"));
        _ = AppendMenuW(lado, flag(!c.opens_left(), edge), 401, w!("Hacia la derecha"));
        _ = AppendMenuW(m, MF_POPUP, isla.0 as usize, w!("Lugar de la isla"));
        _ = AppendMenuW(m, MF_POPUP, lugar.0 as usize, w!("Lugar de la barra"));
        _ = AppendMenuW(m, MF_POPUP, orden.0 as usize, w!("Orden de Inicio y ⇆"));
        _ = AppendMenuW(m, MF_POPUP, lado.0 as usize, if edge { w!("El cajón abre hacia (lo decide el borde)") } else { w!("El cajón abre hacia") });
        _ = AppendMenuW(m, MF_STRING, 5, w!("Apariencia y tamaño"));
        _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        let auto = install::at_logon();
        _ = AppendMenuW(m, flag(auto, false), 4, w!("Abrir al iniciar sesión"));
        _ = AppendMenuW(m, MF_STRING, 1, w!("Administrador de tareas"));
        _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        _ = AppendMenuW(m, MF_STRING, 3, w!("Salir y volver a la barra de Windows"));
        match popup(hwnd, m) {
            n @ 100..=104 => change(|c| c.isla = ISLA[n - 100].into()),
            n @ 200..=202 => change(|c| c.lugar = LUGAR[n - 200].into()),
            n @ 300..=301 => change(|c| c.inicio_primero = n == 300),
            n @ 400..=401 => change(|c| c.izq = n == 400),
            5 => show_panel(Some(Page::Look)),
            1 => shell::open("taskmgr.exe", ""),
            3 => _ = DestroyWindow(hw(BAR.load(Relaxed))),
            4 => _ = install::set_at_logon(!auto),
            _ => {}
        }
    }
}

fn key(vk: VIRTUAL_KEY) {
    match vk {
        VK_ESCAPE => {
            // Primero el menú abierto, luego la búsqueda y al final Inicio.
            let close = with(|a| {
                let idle = a.pop == Pop::None && a.query.is_empty();
                if a.pop == Pop::None {
                    a.query.clear();
                    a.scroll = 0.0;
                }
                a.pop = Pop::None;
                a.start.paint();
                idle
            });
            if close == Some(true) {
                show_start(false);
            }
        }
        VK_RETURN => {
            let id = with(|a| if a.query.is_empty() { None } else { a.found().get(a.sel).map(|e| e.id.clone()) });
            if let Some(Some(id)) = id {
                act(Act::Open(id));
            }
        }
        VK_DOWN | VK_UP => _ = with(|a| {
            if a.query.is_empty() {
                a.scroll = (a.scroll + if vk == VK_DOWN { 40.0 } else { -40.0 }).clamp(0.0, a.max.0);
            } else {
                let last = a.found().len().saturating_sub(1);
                a.sel = if vk == VK_DOWN { (a.sel + 1).min(last) } else { a.sel.saturating_sub(1) };
                let y = a.sel as f32 * 40.0;
                a.scroll = a.scroll.clamp((y - 480.0).max(0.0), y);
            }
            a.start.paint();
        }),
        _ => {}
    }
}

/// Un cuadro de vidrio: copia el escritorio y redibuja si cambió algo detrás.
fn frame() {
    with(|a| {
        if a.covered {
            a.gpu.stop();
            return;
        }
        let reach = ((a.cfg.v[cfg::BLUR] * 3.0 + a.cfg.v[cfg::REFRACT]) * a.k) as i32;
        let grow = |q: RECT| RECT {
            left: q.left - reach,
            top: q.top - reach,
            right: q.right + reach,
            bottom: q.bottom + reach,
        };
        let on = [true, a.open, a.panel_open, true, a.switch.is_some()];
        let areas: Vec<RECT> = a.rects.into_iter().zip(on).filter(|r| r.1).map(|r| grow(r.0)).collect();
        let bar = Some(a.bar.hwnd);
        if a.gpu.capture(&areas) {
            a.paint();
            if a.idle >= 30 {
                unsafe { SetTimer(bar, FRAME, (1000.0 / a.cfg.v[cfg::FPS]) as u32, None) };
            }
            a.idle = 0;
        } else {
            a.idle += 1;
            if a.idle == 30 {
                unsafe { SetTimer(bar, FRAME, 250, None) };
            }
        }
    });
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let is_bar = hwnd.0 as isize == BAR.load(Relaxed);
    let is_isl = hwnd.0 as isize == ISLAND.load(Relaxed);
    fn pane(a: &mut App, hwnd: HWND) -> &mut Pane {
        match hwnd {
            h if h == a.bar.hwnd => &mut a.bar,
            h if h == a.island.hwnd => &mut a.island,
            h if h == a.sw.hwnd => &mut a.sw,
            h if h == a.start.hwnd => &mut a.start,
            _ => &mut a.panel,
        }
    }
    let point = |p: &Pane| (l.0 as i16 as f32 / p.k, (l.0 >> 16) as i16 as f32 / p.k);
    // Zona bajo el ratón en un mensaje de botón.
    let hit = || {
        with(|a| {
            let p = pane(a, hwnd);
            p.at(point(p)).cloned()
        })
        .flatten()
    };
    match msg {
        WM_PAINT => {
            let done = with(|a| {
                let drawn = match hwnd {
                    h if h == a.bar.hwnd => a.draw_bar(),
                    h if h == a.island.hwnd => a.draw_island(),
                    h if h == a.sw.hwnd => a.draw_switch(),
                    h if h == a.start.hwnd => a.draw_start(),
                    _ => a.draw_panel(),
                };
                if drawn.is_err() {
                    a.lost();
                }
            });
            if done.is_some() {
                unsafe { _ = ValidateRect(Some(hwnd), None) };
            }
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_MOUSEACTIVATE if is_bar || is_isl => return LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONDOWN => {
            let h = hit();
            if is_bar && let Some((_, Act::Task(i))) = h {
                // Puede ser un clic o el comienzo de un arrastre para cambiarlo de lugar.
                unsafe { SetCapture(hwnd) };
                with(|a| a.grab = Some(Grab { i, x: point(&a.bar).0, moved: false }));
            } else if let Some((q, Act::Slide(s))) = h {
                unsafe { SetCapture(hwnd) };
                with(|a| {
                    let (x, wide) = (q.left + KNOB, q.right - q.left - 2.0 * KNOB);
                    let v = (point(&a.panel).0 - x) / wide;
                    a.drag = Some((s.clone(), x, wide));
                    a.slide(&s, v);
                });
            }
        }
        WM_MOUSEMOVE => _ = with(|a| {
            if is_bar && let Some(g) = &mut a.grab {
                let x = point(&a.bar).0;
                g.moved |= (x - g.x).abs() > 5.0;
                if g.moved {
                    if !a.drawer {
                        a.drawer = true;
                        kick();
                    }
                    a.bar.mouse = point(&a.bar);
                    a.gap = Some(a.slot_at(x));
                    a.bar.paint();
                    kick();
                }
                return;
            }
            if let Some((s, x, wide)) = a.drag.clone() {
                let v = (point(&a.panel).0 - x) / wide;
                a.slide(&s, v);
                return;
            }
            let p = pane(a, hwnd);
            if p.mouse.0 < 0.0 {
                if is_isl {
                    kick(); // la isla se abre
                }
                let size = size_of::<TRACKMOUSEEVENT>() as u32;
                let mut t = TRACKMOUSEEVENT { cbSize: size, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                unsafe { _ = TrackMouseEvent(&mut t) };
            }
            p.mouse = point(p);
            p.paint();
            if is_bar && a.hovered_task().map(|i| &a.tasks[i].id) != a.peek.as_ref() {
                unsafe { SetTimer(Some(hwnd), PEEK, if a.peek.is_some() { 120 } else { 400 }, None) };
            }
        }),
        WM_MOUSELEAVE => _ = with(|a| {
            if is_bar || hwnd == a.sw.hwnd {
                unsafe { SetTimer(Some(hw(BAR.load(Relaxed))), PEEK, 250, None) };
            }
            if is_isl {
                kick(); // la isla se esconde
            }
            let p = pane(a, hwnd);
            p.mouse = (-1.0, -1.0);
            p.paint();
        }),
        WM_LBUTTONUP => {
            // Al soltar un deslizador: guardar y, si era un tamaño, aplicarlo.
            let grab = if is_bar { with(|a| a.grab.take()).flatten() } else { None };
            if let Some(g) = grab {
                unsafe { _ = ReleaseCapture() };
                let (x, y) = with(|a| point(&a.bar)).unwrap_or_default();
                let inside = with(|a| (0.0..BAR_H).contains(&y) && (0.0..a.bar_layout().w).contains(&x)) == Some(true);
                if g.moved {
                    release(g, inside);
                } else {
                    with(|a| a.gap = None);
                    act(Act::Task(g.i));
                }
            } else if let Some(Some((s, ..))) = with(|a| a.drag.take()) {
                unsafe { _ = ReleaseCapture() };
                if matches!(s, Slide::Set(_)) {
                    change(|_| {});
                }
            } else if let Some((_, a)) = hit() {
                act(a);
            } else if !is_bar {
                act(Act::None);
            }
        }
        WM_CAPTURECHANGED => _ = with(|a| a.drag = None),
        WM_MBUTTONUP if is_bar => {
            if let Some((_, Act::Task(i))) = hit()
                && let Some(Some(id)) = with(|a| a.tasks.get(i).map(|t| t.id.clone()))
            {
                shell::open(&shell::shell_path(&id), "");
            }
        }
        WM_RBUTTONUP if !is_bar && !is_isl => {
            if let Some((_, Act::TrayIcon(k))) = hit() {
                show_panel(None);
                tray::click(&k, true);
            }
        }
        WM_RBUTTONUP if is_bar || is_isl => match hit() {
            Some((_, Act::Net)) => shell::open("ms-settings:network", ""),
            Some((_, Act::Volume)) => shell::open("ms-settings:sound", ""),
            Some((_, Act::Task(i))) => task_menu(hwnd, i),
            _ => bar_menu(hwnd),
        },
        WM_MOUSEWHEEL => {
            let notch = (w.0 >> 16) as i16 as f32 / 120.0;
            let set = with(|a| {
                if hwnd == a.panel.hwnd {
                    // Sobre el volumen, la rueda lo mueve; sobre un ajuste no, para poder desplazarse.
                    if let Some((_, Act::Slide(s @ Slide::Volume(_)))) = a.panel.at(a.panel.mouse).cloned() {
                        let v = a.value(&s) + notch * 0.02;
                        a.slide(&s, v);
                    } else {
                        a.pscroll = (a.pscroll - notch * 60.0).clamp(0.0, a.pmax);
                    }
                    a.panel.paint();
                    return;
                }
                match a.pop {
                    Pop::Folder(_) => a.fscroll = (a.fscroll - notch * 82.0).clamp(0.0, a.max.1),
                    Pop::None => a.scroll = (a.scroll - notch * 82.0).clamp(0.0, a.max.0),
                    _ => {}
                }
                a.start.paint();
            });
            _ = set;
        }
        WM_CHAR => _ = with(|a| {
            if hwnd != a.start.hwnd {
                return;
            }
            match w.0 as u32 {
                8 => _ = a.query.pop(),
                // shortcut: un emoji llega en dos mitades y se descarta; unirlas si algún nombre de app los usa
                c if c >= 32 => a.query.extend(char::from_u32(c)),
                _ => return,
            }
            (a.sel, a.scroll, a.pop) = (0, 0.0, Pop::None);
            a.start.paint();
        }),
        WM_KEYDOWN => {
            let vk = VIRTUAL_KEY(w.0 as u16);
            if with(|a| hwnd == a.start.hwnd) == Some(true) {
                key(vk);
            } else if vk == VK_ESCAPE {
                show_panel(None);
            }
        }
        WM_ACTIVATE if !is_bar && w.0 & 0xffff == 0 => unsafe {
            _ = PostMessageW(Some(hwnd), CLOSE, WPARAM(0), LPARAM(0));
        },
        CLOSE => {
            if unsafe { GetForegroundWindow() } != hwnd {
                if with(|a| hwnd == a.start.hwnd) == Some(true) {
                    show_start(false);
                } else {
                    show_panel(None);
                }
            }
        }
        TOGGLE => act(Act::Start),
        // Solo en compilaciones de prueba: congela el vidrio y lo deja salir en capturas.
        #[cfg(debug_assertions)]
        FREEZE => unsafe {
            _ = KillTimer(Some(hwnd), FRAME);
            if let Some(panes) = with(|a| [a.bar.hwnd, a.start.hwnd, a.panel.hwnd]) {
                for h in panes {
                    _ = SetWindowDisplayAffinity(h, WDA_NONE);
                }
            }
        },
        WM_TIMER if w.0 == FRAME => frame(),
        WM_TIMER if w.0 == ANIM => animate(),
        WM_TIMER if w.0 == OPEN_SOON || w.0 == SHUT_SOON => {
            unsafe { _ = KillTimer(Some(hwnd), w.0) };
            let open = w.0 == OPEN_SOON;
            with(|a| {
                if open && a.ole && !a.drawer {
                    (a.drawer, a.auto_open) = (true, true);
                } else if !open && a.grab.is_none() && !a.ole {
                    (a.drawer, a.auto_open) = (false, false);
                }
            });
            kick();
        }
        WM_TIMER if w.0 == PEEK => {
            unsafe { _ = KillTimer(Some(hwnd), PEEK) };
            // Sobre otro icono abierto: su miniatura. Sobre la miniatura: se queda. Si no, se va.
            let want = with(|a| {
                let kept = a.peek.as_ref().filter(|_| a.sw.mouse.0 >= 0.0);
                a.hovered_task().or_else(|| kept.and_then(|id| a.tasks.iter().position(|t| &t.id == id)))
            })
            .flatten();
            peek(want);
        }
        WM_TIMER => tick(),
        LAUNCH => {
            // El n-ésimo icono tal como está en el cajón: anclados primero, después los abiertos.
            if with(|a| w.0 < a.tasks.len()) == Some(true) {
                act(Act::Task(w.0));
            }
        }
        WM_DISPLAYCHANGE if is_bar => place(),
        SWITCH => {
            peek(None); // Alt+Tab manda sobre la miniatura de la barra
            let back = w.0 == 1;
            let h = with(|a| {
                match &mut a.switch {
                    Some((l, i)) => {
                        let n = l.len().max(1);
                        *i = if back { (*i + n - 1) % n } else { (*i + 1) % n };
                    }
                    None => {
                        let l = recent(&mut a.ids);
                        let i = match l.len() {
                            0 | 1 => 0,
                            n if back => n - 1,
                            _ => 1,
                        };
                        let to = a.sw.hwnd;
                        a.thumbs = l.iter().map(|w| unsafe { DwmRegisterThumbnail(to, hw(w.0)) }.unwrap_or(0)).collect();
                        a.switch = Some((l, i));
                    }
                }
                a.sw.hwnd
            });
            place();
            if let Some(h) = h {
                unsafe { _ = ShowWindow(h, SW_SHOWNA) };
            }
        }
        COMMIT | CANCEL => {
            let pick = with(|a| {
                unthumb(a);
                a.switch.take().map(|(l, i)| (a.sw.hwnd, l.get(i).map(|x| x.0)))
            });
            if let Some(Some((h, win))) = pick {
                unsafe {
                    _ = ShowWindow(h, SW_HIDE);
                    if msg == COMMIT
                        && let Some(x) = win
                    {
                        if IsIconic(hw(x)).as_bool() {
                            _ = ShowWindowAsync(hw(x), SW_RESTORE);
                        }
                        _ = SetForegroundWindow(hw(x));
                    }
                }
            }
        }
        WM_DESTROY if is_bar => {
            hook(false);
            unsafe { _ = RevokeDragDrop(hwnd) };
            if with(|a| a.preview) == Some(false) {
                reserve(hwnd, ABE_BOTTOM, 0, &LOW);
                native(true);
            }
            unsafe { PostQuitMessage(0) };
        }
        _ => return unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
    LRESULT(0)
}

/// `pins.txt` junto al ejecutable; si no está, el que se compiló dentro.
fn pins() -> [Vec<String>; 2] {
    let file = std::env::current_exe().ok().and_then(|e| std::fs::read_to_string(e.with_file_name("pins.txt")).ok());
    let text = file.unwrap_or_else(|| include_str!("../pins.txt").into());
    parse_pins(&text.replace("%APPDATA%", &std::env::var("APPDATA").unwrap_or_default()))
}

/// Guarda lo anclado junto al ejecutable, para la próxima vez.
fn save_pins(p: &[Vec<String>; 2]) {
    let head = "# Un ID de aplicación o una ruta por línea. La barra lo reescribe al anclar o desanclar.";
    let text = format!("{head}\n[barra]\n{}\n[inicio]\n{}\n", p[0].join("\n"), p[1].join("\n"));
    if let Ok(e) = std::env::current_exe() {
        _ = std::fs::write(e.with_file_name("pins.txt"), text);
    }
}

fn parse_pins(text: &str) -> [Vec<String>; 2] {
    let mut out = [vec![], vec![]];
    let mut n = 0;
    for l in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        match l {
            "[barra]" => n = 0,
            "[inicio]" => n = 1,
            _ => out[n].push(l.to_string()),
        }
    }
    out
}

/// Segundo proceso: espera a que termine el principal, como sea, y devuelve la barra de Windows.
fn guard(pid: u32) {
    unsafe {
        if let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(p, INFINITE);
        }
    }
    native(true);
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Antes que nada: también el guardián mide la pantalla en píxeles reales.
    unsafe { _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    match args.first().map(String::as_str) {
        Some("--restore") => native(true),
        Some("--install") => install::install(args.get(1).map(String::as_str) != Some("--no-abrir"))?,
        Some("--guard") => guard(args.get(1).and_then(|p| p.parse().ok()).unwrap_or(0)),
        Some("--list") => {
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
            for e in shell::start_list()?.1 {
                println!("{}{}\t{}", e.name, if e.kids.is_empty() { "" } else { "/" }, e.id);
                e.kids.iter().for_each(|c| println!("    {}\t{}", c.name, c.id));
            }
        }
        other => run(other == Some("--preview"))?,
    }
    Ok(())
}

fn run(preview: bool) -> Result<()> {
    unsafe {
        // OLE para poder soltar archivos sobre la barra; también deja COM listo.
        OleInitialize(None)?;
        let _one = CreateMutexW(None, true, w!("Local\\globo"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(());
        }
        let inst: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = w!("Globo");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: inst,
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        });
        let make = |ex, title| {
            let ex = ex | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP;
            CreateWindowExW(ex, class, title, WS_POPUP, 0, 0, 1, 1, None, None, Some(inst), None)
        };
        let bar = make(WS_EX_NOACTIVATE, w!("Barra de tareas"))?;
        let island = make(WS_EX_NOACTIVATE, w!("Isla"))?;
        let start = make(WINDOW_EX_STYLE(0), w!("Inicio"))?;
        let panel = make(WINDOW_EX_STYLE(0), w!("Panel"))?;
        let sw = make(WS_EX_NOACTIVATE, w!("Cambiar de ventana"))?;
        let cfg = Cfg::load();
        let now = Instant::now();
        let mut app = App {
            gpu: Gpu::new()?,
            f: draw::fonts(cfg.v[cfg::TEXT] / 100.0)?,
            saved: true,
            sizes: cfg.v,
            rects: Default::default(),
            cfg,
            bar: Pane::new(bar),
            island: Pane::new(island),
            start: Pane::new(start),
            panel: Pane::new(panel),
            page: Page::Mixer,
            panel_open: false,
            pscroll: 0.0,
            pmax: 0.0,
            drag: None,
            mix: vec![],
            tools: Default::default(),
            k: GetDpiForSystem() as f32 / 96.0,
            preview,
            pins: pins(),
            names: HashMap::new(),
            targets: HashMap::new(),
            list: vec![],
            scanned: now,
            user: (shell::user_name(), shell::user_picture()),
            icons: HashMap::new(),
            ids: HashMap::new(),
            tasks: vec![],
            front: 0,
            status: Status::default(),
            open: false,
            closed: now,
            query: String::new(),
            sel: 0,
            scroll: 0.0,
            fscroll: 0.0,
            max: (0.0, 0.0),
            pop: Pop::None,
            hook: HHOOK::default(),
            covered: false,
            drawer: false,
            dw: 0.0,
            gap: None,
            grab: None,
            auto_open: false,
            ole: false,
            born: now,
            bounce: None,
            switch: None,
            sw: Pane::new(sw),
            thumbs: vec![],
            free: false,
            peek: None,
            isla_t: 0.0,
            slide: [(0.0, 0.0); 2],
            spot: (String::new(), String::new()),
            idle: 0,
        };
        app.start.k = app.k * app.sizes[cfg::START] / 100.0;
        app.scan();
        APP.with(|a| *a.borrow_mut() = Some(app));
        BAR.store(bar.0 as isize, Relaxed);
        ISLAND.store(island.0 as isize, Relaxed);
        if !preview {
            // Si no se puede, la flechita queda sin iconos pero todo lo demás sigue.
            _ = tray::start(inst);
        }
        let target: IDropTarget = dnd::Target.into();
        RegisterDragDrop(bar, &target)?;
        place();
        if !preview {
            // Sin guardián no se oculta la barra de Windows.
            let exe = std::env::current_exe()?;
            std::process::Command::new(exe).args(["--guard", &std::process::id().to_string()]).spawn()?;
            hook(true);
        }
        _ = ShowWindow(bar, SW_SHOWNA);
        _ = ShowWindow(island, SW_SHOWNA);
        tick();
        kick();
        SetTimer(Some(bar), TICK, 250, None);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        // Direct2D falla si sus objetos se liberan ya con el hilo terminando.
        drop(APP.take());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn pins_by_section() {
        let [bar, start] = super::parse_pins("# nota\n[barra]\nA\n\n[inicio]\nB\n C \n");
        assert_eq!((bar, start), (vec!["A".to_string()], vec!["B".to_string(), "C".to_string()]));
    }
}
