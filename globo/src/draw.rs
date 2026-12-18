//! Dibujo con Direct2D. Las medidas salen de las capturas de la barra y el Inicio reales.
use crate::cfg::{self, Cfg};
use crate::glass::{self, Gpu, Surface};
use crate::panel::{Page, Slide};
use crate::shell::{self, Entry, Pixels};
use crate::{Act, App, Pop};
use std::collections::HashMap;
use std::mem::ManuallyDrop;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::{Common::*, *};
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::{Dxgi::Common::*, Gdi::*};
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
use windows::core::*;
use windows_numerics::{Matrix3x2, Vector2};

pub const START_W: f32 = 640.0;
pub const BAR_H: f32 = 56.0;
pub const ISLA_H: f32 = 48.0;
pub const ISLA_W: f32 = 224.0;
/// Alt+Tab: ancho de cada tarjeta, alto del panel y cuántas tarjetas entran a la vez.
pub const SW_CARD: f32 = 220.0;
pub const SW_H: f32 = 188.0;
pub const SW_MAX: usize = 5;
/// Lo que ocupa cada botón de la barra: 44 de botón y 2 de aire a cada lado.
pub const SLOT: f32 = 48.0;
const PAD: f32 = 6.0;

/// Dónde empieza cada parte de la barra, en unidades de dibujo desde su borde izquierdo.
pub struct Bar {
    pub start: f32,
    pub btn: f32,
    pub drawer: f32,
    pub w: f32,
}
/// Lo que la zona sensible de un deslizador sobresale de su pista, para poder agarrar los extremos.
pub const KNOB: f32 = 9.0;

/// Color y opacidad. `FRONT` y `REAR` se resuelven según el tono sea oscuro o claro.
pub type Ink = (u32, f32);
const FRONT: u32 = 1 << 24;
const REAR: u32 = 2 << 24;
pub const TEXT: Ink = (FRONT, 1.0);
pub const DIM: Ink = (FRONT, 0.72);
pub const HOVER: Ink = (FRONT, 0.10);
pub const SOFT: Ink = (FRONT, 0.07);
pub const LINE: Ink = (FRONT, 0.12);
/// Relleno de un botón activo; su texto va en `BACK`.
pub const SOLID: Ink = (FRONT, 0.88);
pub const BACK: Ink = (REAR, 1.0);
/// Fondo de los menús que se abren encima de Inicio.
const CARD: Ink = (REAR, 0.97);

/// Iconos ya leídos, por ID y tamaño en píxeles.
pub type Icons = HashMap<(String, i32), Option<Pixels>>;

/// Ventana con su lienzo, sus zonas pulsables y sus iconos ya subidos a la GPU.
pub struct Pane {
    pub hwnd: HWND,
    /// Píxeles físicos por unidad de dibujo: pantalla por tamaño elegido.
    pub k: f32,
    canvas: Option<(Surface, ID2D1RenderTarget, ID2D1SolidColorBrush)>,
    bmp: HashMap<(String, i32), Option<ID2D1Bitmap>>,
    pub hits: Vec<(D2D_RECT_F, Act)>,
    from: usize,
    light: bool,
    pub mouse: (f32, f32),
    /// Redondeo del resaltado: el de la píldora menos su margen, para que no se corte en las puntas.
    pub round: f32,
}

pub struct Fonts {
    pub tiny: IDWriteTextFormat,
    pub small: IDWriteTextFormat,
    pub body: IDWriteTextFormat,
    pub bold: IDWriteTextFormat,
    pub title: IDWriteTextFormat,
    pub g20: IDWriteTextFormat,
    pub g16: IDWriteTextFormat,
    pub g12: IDWriteTextFormat,
    pub g10: IDWriteTextFormat,
}

pub fn fonts(scale: f32) -> Result<Fonts> {
    unsafe {
        let f: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let make = |family: PCWSTR, size: f32, bold: bool| -> Result<IDWriteTextFormat> {
            let w = if bold { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
            let (style, stretch) = (DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL);
            let t = f.CreateTextFormat(family, None, w, style, stretch, size * scale, w!("es"))?;
            t.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            t.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
            t.SetTrimming(&trim, &f.CreateEllipsisTrimmingSign(&t)?)?;
            Ok(t)
        };
        let (text, glyph) = (w!("Segoe UI Variable Text"), w!("Segoe Fluent Icons"));
        Ok(Fonts {
            tiny: make(text, 11.5, false)?,
            small: make(text, 12.0, false)?,
            body: make(text, 14.0, false)?,
            bold: make(text, 14.0, true)?,
            title: make(text, 20.0, true)?,
            g20: make(glyph, 20.0, false)?,
            g16: make(glyph, 16.0, false)?,
            g12: make(glyph, 12.0, false)?,
            g10: make(glyph, 10.0, false)?,
        })
    }
}

pub fn r(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }
}
fn inside(r: &D2D_RECT_F, p: (f32, f32)) -> bool {
    p.0 >= r.left && p.0 < r.right && p.1 >= r.top && p.1 < r.bottom
}
pub fn rgba(c: u32, a: f32) -> D2D1_COLOR_F {
    let f = |s: u32| ((c >> s) & 255) as f32 / 255.0;
    D2D1_COLOR_F { r: f(16), g: f(8), b: f(0), a }
}

impl Pane {
    pub fn new(hwnd: HWND) -> Self {
        let mouse = (-1.0, -1.0);
        Pane { hwnd, k: 1.0, canvas: None, bmp: HashMap::new(), hits: vec![], from: 0, light: false, mouse, round: 6.0 }
    }
    /// Descarta el lienzo: cambió el tamaño o se reinició la GPU.
    pub fn reset(&mut self) {
        self.canvas = None;
        self.bmp.clear();
        self.paint();
    }
    pub fn paint(&self) {
        unsafe { _ = InvalidateRect(Some(self.hwnd), None, false) };
    }
    pub fn at(&self, p: (f32, f32)) -> Option<&(D2D_RECT_F, Act)> {
        self.hits.iter().rev().find(|h| inside(&h.0, p))
    }
    fn canvas(&self) -> &(Surface, ID2D1RenderTarget, ID2D1SolidColorBrush) {
        self.canvas.as_ref().expect("begin() crea el lienzo antes de dibujar")
    }
    fn rt(&self) -> &ID2D1RenderTarget {
        &self.canvas().1
    }
    /// Empieza a dibujar sobre el vidrio y devuelve el tamaño en unidades de dibujo.
    pub fn begin(&mut self, gpu: &Gpu, c: &Cfg, radius: f32) -> Result<(f32, f32)> {
        unsafe {
            let mut q = RECT::default();
            GetWindowRect(self.hwnd, &mut q)?;
            let size = ((q.right - q.left).max(1) as u32, (q.bottom - q.top).max(1) as u32);
            if self.canvas.as_ref().is_none_or(|s| s.0.size != size) {
                self.canvas = None; // solo puede haber un lienzo por ventana
                let s = gpu.surface(self.hwnd, size)?;
                s.dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                let brush = s.dc.CreateSolidColorBrush(&rgba(0, 1.0), None)?;
                let rt = s.dc.cast()?;
                self.canvas = Some((s, rt, brush));
            }
            self.hits.clear();
            self.light = c.light();
            let k = self.k;
            if let Some((s, rt, _)) = &mut self.canvas {
                rt.BeginDraw();
                s.back(gpu, c, (q.left, q.top), k, radius * k)?;
            }
            Ok((size.0 as f32 / k, size.1 as f32 / k))
        }
    }
    pub fn end(&mut self) -> Result<()> {
        unsafe { self.rt().EndDraw(None, None)? };
        self.canvas().0.present()
    }
    fn ink(&self, (c, a): Ink) -> &ID2D1SolidColorBrush {
        let b = &self.canvas().2;
        let c = match (c, self.light) {
            (FRONT, false) | (REAR, true) => 0xffffff,
            (FRONT, true) | (REAR, false) => 0x1c1c1e,
            _ => c,
        };
        unsafe { b.SetColor(&rgba(c, a)) };
        b
    }
    pub fn boxed(&self, q: D2D_RECT_F, rad: f32, fill: Ink, line: Option<Ink>) {
        unsafe {
            let shape = D2D1_ROUNDED_RECT { rect: q, radiusX: rad, radiusY: rad };
            self.rt().FillRoundedRectangle(&shape, self.ink(fill));
            if let Some(c) = line {
                let q = D2D_RECT_F { left: q.left + 0.5, top: q.top + 0.5, right: q.right - 0.5, bottom: q.bottom - 0.5 };
                self.rt().DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: q, ..shape }, self.ink(c), 1.0, None);
            }
        }
    }
    pub fn text(&self, s: &str, f: &IDWriteTextFormat, q: D2D_RECT_F, c: Ink, center: bool) {
        let s: Vec<u16> = s.encode_utf16().collect();
        let align = if center { DWRITE_TEXT_ALIGNMENT_CENTER } else { DWRITE_TEXT_ALIGNMENT_LEADING };
        unsafe {
            _ = f.SetTextAlignment(align);
            self.rt().DrawText(&s, f, &q, self.ink(c), D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        }
    }
    /// Zona pulsable: dibuja el resaltado si el ratón está encima o si `on`.
    pub fn hit(&mut self, q: D2D_RECT_F, color: Ink, on: bool, a: Act) {
        if on || inside(&q, self.mouse) {
            self.boxed(q, self.round, color, None);
        }
        self.hits.push((q, a));
    }
    /// Deslizador de ancho `w` centrado en `y`; `v` va de 0 a 1.
    pub fn slider(&mut self, x: f32, y: f32, w: f32, v: f32, s: Slide) {
        let v = v.clamp(0.0, 1.0);
        self.boxed(r(x, y - 2.0, w, 4.0), 2.0, (FRONT, 0.22), None);
        self.boxed(r(x, y - 2.0, w * v, 4.0), 2.0, SOLID, None);
        self.boxed(r(x + w * v - 7.0, y - 7.0, 14.0, 14.0), 7.0, TEXT, None);
        self.hits.push((r(x - KNOB, y - 11.0, w + 2.0 * KNOB, 22.0), Act::Slide(s)));
    }
    /// Limita dibujo y zonas pulsables a una franja, hasta `unclip`.
    pub fn clip(&mut self, top: f32, bottom: f32) {
        self.from = self.hits.len();
        unsafe { self.rt().PushAxisAlignedClip(&r(0.0, top, 9999.0, bottom - top), D2D1_ANTIALIAS_MODE_ALIASED) };
    }
    pub fn unclip(&mut self, top: f32, bottom: f32) {
        unsafe { self.rt().PopAxisAlignedClip() };
        for h in &mut self.hits[self.from..] {
            (h.0.top, h.0.bottom) = (h.0.top.max(top), h.0.bottom.min(bottom));
        }
    }
    pub fn image(&mut self, icons: &mut Icons, id: &str, size: i32, x: f32, y: f32) {
        self.image_in(icons, id, size, r(x, y, size as f32, size as f32), 1.0);
    }
    /// Icono leído a `size` y dibujado dentro de `q`, que puede ser más grande o más chico.
    pub fn image_in(&mut self, icons: &mut Icons, id: &str, size: i32, q: D2D_RECT_F, alpha: f32) {
        let rt = self.rt().clone();
        // Se pide al tamaño en que se ve (la lupa lo agranda), redondeado hacia arriba a un tamaño
        // de icono habitual: achicar se ve nítido, agrandar se ve borroso.
        let want = (size as f32).max(q.right - q.left).max(q.bottom - q.top) * self.k;
        let px = [16, 20, 24, 32, 40, 48, 64, 80, 96, 128, 256].into_iter().find(|s| *s as f32 >= want - 0.5).unwrap_or(256);
        let b = self.bmp.entry((id.into(), px)).or_insert_with(|| {
            let (w, h, data) = load(icons, id, px).as_ref()?;
            let format = DXGI_FORMAT_B8G8R8A8_UNORM;
            let pixel = D2D1_PIXEL_FORMAT { format, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };
            let props = D2D1_BITMAP_PROPERTIES { pixelFormat: pixel, dpiX: 96.0, dpiY: 96.0 };
            let size = D2D_SIZE_U { width: *w, height: *h };
            unsafe { rt.CreateBitmap(size, Some(data.as_ptr() as _), w * 4, &props).ok() }
        });
        if let Some(b) = b {
            // Cúbico de alta calidad: al achicar no quedan dientes.
            match rt.cast::<ID2D1DeviceContext>() {
                Ok(dc) => unsafe { dc.DrawBitmap(&*b, Some(&q), alpha, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None) },
                Err(_) => unsafe { rt.DrawBitmap(&*b, Some(&q), alpha, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None) },
            }
        }
    }
    /// Icono de 32 px con su nombre; `one` lo deja en una sola línea, como dentro de las carpetas.
    #[expect(clippy::too_many_arguments, reason = "posición, contenido y recursos de un solo dibujo")]
    fn tile(&mut self, icons: &mut Icons, f: &Fonts, id: &str, name: &str, one: bool, x: f32, y: f32) {
        self.hit(r(x, y, 96.0, 84.0), HOVER, false, Act::Open(id.into()));
        self.image(icons, id, 32, x + 32.0, y + 8.0);
        if one {
            self.text(name, &f.small, r(x + 8.0, y + 45.0, 80.0, 16.0), TEXT, true);
            return;
        }
        unsafe {
            _ = f.small.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            _ = f.small.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            self.text(name, &f.small, r(x + 4.0, y + 45.0, 88.0, 39.0), TEXT, true);
            _ = f.small.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            _ = f.small.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        }
    }
}

/// Lee un icono una sola vez. El ID vacío es el de carpeta.
pub fn load<'a>(icons: &'a mut Icons, id: &str, px: i32) -> &'a Option<Pixels> {
    icons.entry((id.into(), px)).or_insert_with(|| {
        if id.starts_with("tray:") {
            return crate::tray::pixels(id, px);
        }
        let path = if id.is_empty() { std::env::var("PUBLIC").unwrap_or_default() } else { shell::shell_path(id) };
        shell::icon(&path, px).ok()
    })
}

impl App {
    /// Dónde va cada parte de la barra. El cajón sale pegado a ⇆, del lado que toque.
    pub fn bar_layout(&self) -> Bar {
        let mut seq = if self.cfg.inicio_primero { vec![(0, SLOT), (1, SLOT)] } else { vec![(1, SLOT), (0, SLOT)] };
        let b = seq.iter().position(|s| s.0 == 1).unwrap_or(0);
        seq.insert(if self.cfg.opens_left() { b } else { b + 1 }, (2, self.dw));
        let mut out = Bar { start: 0.0, btn: 0.0, drawer: 0.0, w: 0.0 };
        let mut x = PAD;
        for (k, w) in seq {
            *[&mut out.start, &mut out.btn, &mut out.drawer][k] = x;
            x += w;
        }
        out.w = x + PAD;
        out
    }

    /// Índice en `tasks` del icono que se está arrastrando dentro del cajón.
    fn grabbed(&self) -> Option<usize> {
        self.grab.as_ref().filter(|g| g.moved).map(|g| g.i)
    }

    /// Ancho que pide el cajón: sus iconos y el hueco, o nada si está cerrado.
    pub fn drawer_target(&self) -> f32 {
        if !self.drawer {
            let open = self.tasks.iter().filter(|t| !t.wins.is_empty()).count();
            return if open == 0 { 0.0 } else { open as f32 * SLOT + 8.0 };
        }
        let n = self.tasks.len() - self.grabbed().is_some() as usize + self.gap.is_some() as usize;
        if n == 0 { 200.0 } else { n as f32 * SLOT + 8.0 }
    }

    fn slot_x(&self, l: &Bar, s: usize) -> f32 {
        if self.cfg.opens_left() { l.drawer + self.dw - 4.0 - (s + 1) as f32 * SLOT } else { l.drawer + 4.0 + s as f32 * SLOT }
    }

    /// Cada icono del cajón con su x: deja el hueco y salta el que se arrastra.
    pub fn slots(&self) -> Vec<(usize, f32)> {
        let l = self.bar_layout();
        let skip = self.grabbed();
        let mut s = 0;
        let mut out = vec![];
        // Cerrado, solo quedan los programas abiertos.
        let shown = |i: &usize| self.drawer || !self.tasks[*i].wins.is_empty();
        for i in (0..self.tasks.len()).filter(|i| Some(*i) != skip).filter(shown) {
            if self.gap == Some(s) {
                s += 1;
            }
            out.push((i, self.slot_x(&l, s)));
            s += 1;
        }
        out
    }

    /// Lugar del cajón bajo `x`, contando solo los iconos que quedan en él.
    pub fn slot_at(&self, x: f32) -> usize {
        let l = self.bar_layout();
        let n = self.tasks.len() - self.grabbed().is_some() as usize;
        let t = if self.cfg.opens_left() { (l.drawer + self.dw - 4.0 - x) / SLOT } else { (x - l.drawer - 4.0) / SLOT };
        (t.floor().max(0.0) as usize).min(n)
    }

    /// Programa abierto bajo el ratón en la barra, para mostrar su miniatura.
    pub fn hovered_task(&self) -> Option<usize> {
        let m = self.bar.mouse;
        if m.0 < 0.0 || self.grab.is_some() {
            return None;
        }
        let l = self.bar_layout();
        let seen = l.drawer - 1.0..l.drawer + self.dw + 1.0;
        self.slots()
            .into_iter()
            .find(|(_, x)| (*x..x + SLOT).contains(&m.0) && seen.contains(x) && seen.contains(&(x + SLOT)))
            .map(|s| s.0)
            .filter(|i| !self.tasks[*i].wins.is_empty())
    }

    pub fn draw_bar(&mut self) -> Result<()> {
        let l = self.bar_layout();
        let slots = self.slots();
        let gap = self.gap.map(|g| self.slot_x(&l, g));
        let busy = self.tasks.iter().any(|t| !t.wins.is_empty());
        let held = self.grabbed().and_then(|i| self.tasks.get(i)).map(|t| t.id.clone());
        let bounce = self.bounce.as_ref().map(|(id, t)| {
            let s = t.elapsed().as_secs_f32();
            (id.clone(), 9.0 * (s * 19.0).sin().abs() * (-s * 7.0).exp())
        });
        let (f, p, icons) = (&self.f, &mut self.bar, &mut self.icons);
        let (_, h) = p.begin(&self.gpu, &self.cfg, BAR_H / 2.0)?;
        p.round = 14.0;
        let t = p.rt().clone();
        let m = p.mouse;
        let over = |x: f32| m.1 >= 0.0 && m.0 >= x && m.0 < x + SLOT;

        // Inicio: cuadrado con degradé que gira al pasar el ratón.
        p.hit(r(l.start + 2.0, 6.0, 44.0, 44.0), HOVER, self.open, Act::Start);
        let c = Vector2 { x: l.start + 24.0, y: h / 2.0 };
        let q = r(c.x - 13.0, c.y - 13.0, 26.0, 26.0);
        let stops = [(0.0, 0x6aa8ff), (1.0, 0x9a7cff)].map(|(o, c)| D2D1_GRADIENT_STOP { position: o, color: rgba(c, 1.0) });
        let line = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: Vector2 { x: q.left, y: q.top },
            endPoint: Vector2 { x: q.right, y: q.bottom },
        };
        unsafe {
            let g = t.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
            let turn = if over(l.start) || self.open { 45.0 } else { 0.0 };
            t.SetTransform(&Matrix3x2::rotation_around(turn, c));
            let shape = D2D1_ROUNDED_RECT { rect: q, radiusX: 7.0, radiusY: 7.0 };
            t.FillRoundedRectangle(&shape, &t.CreateLinearGradientBrush(&line, None, &g)?);
            t.SetTransform(&Matrix3x2::identity());
        }

        // ⇆: dos flechas que se separan al pasar el ratón y se juntan con el cajón abierto.
        p.hit(r(l.btn + 2.0, 6.0, 44.0, 44.0), HOVER, self.drawer, Act::Drawer);
        let spread = if self.drawer { -1.5 } else if over(l.btn) { 2.5 } else { 0.0 };
        let mid = l.btn + 24.0;
        p.text("\u{E76B}", &f.g12, r(mid - 14.0 - spread, 6.0, 16.0, 44.0), TEXT, true);
        p.text("\u{E76C}", &f.g12, r(mid - 2.0 + spread, 6.0, 16.0, 44.0), TEXT, true);
        if busy && !self.drawer {
            p.boxed(r(mid - 6.0, h - 8.0, 12.0, 2.0), 1.0, DIM, None);
        }

        // Cajón: se recorta a su ancho mientras se abre o se cierra.
        if self.dw > 1.0 {
            unsafe { t.PushAxisAlignedClip(&r(l.drawer, 0.0, self.dw, h), D2D1_ANTIALIAS_MODE_ALIASED) };
            if self.tasks.is_empty() && gap.is_none() {
                p.text("Arrastrá algo acá para anclarlo", &f.tiny, r(l.drawer, 0.0, 200.0, h), DIM, true);
            }
            if let Some(x) = gap {
                p.boxed(r(x + 4.0, 8.0, 40.0, 40.0), 14.0, SOFT, Some(LINE));
            }
            for (i, x) in slots {
                let task = &self.tasks[i];
                let cx = x + SLOT / 2.0;
                // Lupa: crece el icono bajo el ratón y, un poco menos, sus vecinos.
                let k = if m.1 >= 0.0 && self.grab.is_none() { (1.0 - (cx - m.0).abs() / 100.0).max(0.0) } else { 0.0 };
                let jump = bounce.as_ref().filter(|b| b.0 == task.id).map_or(0.0, |b| b.1);
                let size = 28.0 * (1.0 + 0.24 * k);
                let cy = h / 2.0 - 1.0 - 5.0 * k - jump;
                let area = r(x + 2.0, 6.0, 44.0, 44.0);
                if inside(&area, m) && self.grab.is_none() {
                    let e = size / 2.0 + 7.0;
                    p.boxed(r(cx - e, cy - e, 2.0 * e, 2.0 * e), e * 0.42, HOVER, None);
                }
                p.hits.push((area, Act::Task(i)));
                p.image_in(icons, &task.id, 32, r(cx - size / 2.0, cy - size / 2.0, size, size), 1.0);
                if !task.wins.is_empty() {
                    let front = task.wins.contains(&self.front);
                    let wide = if front { 14.0 } else { 5.0 };
                    p.boxed(r(cx - wide / 2.0, h - 6.5, wide, 2.5), 1.25, if front { TEXT } else { DIM }, None);
                }
            }
            unsafe { t.PopAxisAlignedClip() };
        }
        // El icono que se arrastra sigue al ratón.
        if let Some(id) = held {
            p.image_in(icons, &id, 32, r(m.0 - 17.0, h / 2.0 - 19.0, 34.0, 34.0), 0.9);
        }
        p.end()
    }

    pub fn draw_island(&mut self) -> Result<()> {
        // Mientras crece todavía es la rayita; el contenido aparece casi abierta.
        if self.isla_t < 0.7 {
            let p = &mut self.island;
            p.begin(&self.gpu, &self.cfg, 4.0)?;
            return p.end();
        }
        let s = &self.status;
        let top = self.cfg.isla.starts_with('t');
        let page = if self.panel_open { Some(self.page) } else { None };
        let tray = page == Some(Page::Tray);
        let (f, p) = (&self.f, &mut self.island);
        let (w, h) = p.begin(&self.gpu, &self.cfg, ISLA_H / 2.0)?;
        p.round = 20.0;
        // La flecha apunta hacia donde se abren los iconos ocultos, y se da vuelta abiertos.
        let arrow = if top != tray { "\u{E70D}" } else { "\u{E70E}" };
        let speaker = match s.volume {
            None => "\u{E74F}",
            Some(0) => "\u{E992}",
            Some(1..=33) => "\u{E993}",
            Some(34..=66) => "\u{E994}",
            _ => "\u{E995}",
        };
        let net = if s.online { "\u{E839}" } else { "\u{F384}" };
        let items = [
            (arrow, Act::Tray, tray),
            (net, Act::Net, page == Some(Page::Tools)),
            (speaker, Act::Volume, page == Some(Page::Mixer)),
        ];
        for (i, (g, a, on)) in items.into_iter().enumerate() {
            let q = r(4.0 + 40.0 * i as f32, 4.0, 40.0, h - 8.0);
            let lift = if inside(&q, p.mouse) { 1.0 } else { 0.0 };
            p.hit(q, HOVER, on, a);
            p.text(g, &f.g12, r(q.left, q.top - lift, 40.0, q.bottom - q.top), TEXT, true);
        }
        let q = r(124.0, 4.0, w - 128.0, h - 8.0);
        p.hit(q, HOVER, false, Act::Clock);
        p.text(&s.clock, &f.small, r(q.left, 8.0, q.right - q.left, 17.0), TEXT, true);
        p.text(&s.date, &f.tiny, r(q.left, 24.0, q.right - q.left, 15.0), DIM, true);
        p.end()
    }

    /// Alt+Tab: una tarjeta por ventana con su icono, su título y la miniatura en vivo de DWM.
    pub fn draw_switch(&mut self) -> Result<()> {
        let Some((list, sel)) = &self.switch else { return Ok(()) };
        let (f, p, icons) = (&self.f, &mut self.sw, &mut self.icons);
        p.begin(&self.gpu, &self.cfg, 24.0)?;
        p.round = 16.0;
        let first = sel.saturating_sub(SW_MAX - 1);
        for (n, (h, id)) in list.iter().enumerate() {
            let shown = (first..first + SW_MAX).contains(&n);
            let x = 8.0 + SW_CARD * n.saturating_sub(first) as f32;
            if shown {
                p.hit(r(x, 8.0, SW_CARD, SW_H - 16.0), HOVER, n == *sel && self.peek.is_none(), Act::Peek(n));
                p.image(icons, id, 20, x + 10.0, 15.0);
                p.text(&shell::title(*h), &f.small, r(x + 36.0, 8.0, SW_CARD - 46.0, 34.0), TEXT, false);
                // Debajo de la miniatura: se ve si la ventana está minimizada y DWM no tiene imagen.
                p.image(icons, id, 48, x + SW_CARD / 2.0 - 24.0, 82.0);
            }
            let Some(&t) = self.thumbs.get(n).filter(|t| **t != 0) else { continue };
            // Cabe en la caja sin deformarse, centrada.
            let (bw, bh) = ((SW_CARD - 20.0) * p.k, 124.0 * p.k);
            let src = unsafe { DwmQueryThumbnailSourceSize(t) }.unwrap_or(SIZE { cx: 16, cy: 9 });
            let s = (bw / src.cx.max(1) as f32).min(bh / src.cy.max(1) as f32);
            let (dw, dh) = (src.cx as f32 * s, src.cy as f32 * s);
            let (dx, dy) = ((x + 10.0) * p.k + (bw - dw) / 2.0, 46.0 * p.k + (bh - dh) / 2.0);
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_SOURCECLIENTAREAONLY,
                rcDestination: RECT { left: dx as i32, top: dy as i32, right: (dx + dw) as i32, bottom: (dy + dh) as i32 },
                fVisible: shown.into(),
                fSourceClientAreaOnly: false.into(),
                ..Default::default()
            };
            unsafe { _ = DwmUpdateThumbnailProperties(t, &props) };
        }
        p.end()
    }

    pub fn draw_start(&mut self) -> Result<()> {
        let found = if self.query.is_empty() { vec![] } else { self.found() };
        let pinned: Vec<(String, String)> = self.pins[1].iter().map(|p| (p.clone(), self.name(p))).collect();
        let pins_h = 84.0 * pinned.len().div_ceil(6) as f32;
        let (p, f, icons) = (&mut self.start, &self.f, &mut self.icons);
        let (_, h) = p.begin(&self.gpu, &self.cfg, self.cfg.v[cfg::RADIUS])?;
        let (top, bottom) = (64.0, h - 66.0);
        // Un menú abierto se lleva el ratón: lo de debajo no se resalta.
        let mouse = p.mouse;
        if self.pop != Pop::None {
            p.mouse = (-1.0, -1.0);
        }

        p.clip(top, bottom);
        let y0 = top - self.scroll;
        let row = |p: &mut Pane, icons: &mut Icons, e: &Entry, y: f32, on: bool, a: Act| {
            if y + 40.0 < top || y > bottom {
                return;
            }
            p.hit(r(52.0, y, 536.0, 40.0), HOVER, on, a);
            p.image(icons, &e.id, 24, 64.0, y + 8.0);
            if e.sub.is_empty() {
                p.text(&e.name, &f.small, r(108.0, y, 470.0, 41.0), TEXT, false);
            } else {
                p.text(&e.name, &f.small, r(108.0, y + 4.0, 470.0, 16.0), TEXT, false);
                p.text(&e.sub, &f.small, r(108.0, y + 20.0, 470.0, 16.0), DIM, false);
            }
        };
        let mut y;
        if self.query.is_empty() {
            p.text("Anclado", &f.bold, r(63.0, y0 + 29.0, 300.0, 20.0), TEXT, false);
            for (i, (id, name)) in pinned.iter().enumerate() {
                let (x, y) = (32.0 + 96.0 * (i % 6) as f32, y0 + 68.0 + 84.0 * (i / 6) as f32);
                p.tile(icons, f, id, name, false, x, y);
            }
            y = y0 + 68.0 + pins_h;
            p.text("Todo", &f.bold, r(63.0, y + 33.0, 200.0, 20.0), TEXT, false);
            p.hit(r(434.0, y + 27.0, 154.0, 32.0), HOVER, false, Act::View);
            p.text("Visualización: Lista", &f.body, r(444.0, y + 27.0, 130.0, 32.0), TEXT, false);
            p.text("\u{E70D}", &f.g10, r(562.0, y + 27.0, 20.0, 32.0), TEXT, true);
            y += 67.0;
            let mut last = String::new();
            for (i, e) in self.list.iter().enumerate() {
                let l = shell::letter(&e.name);
                if l != last {
                    if !last.is_empty() {
                        y += 8.0;
                    }
                    p.hit(r(52.0, y, 536.0, 40.0), HOVER, false, Act::None);
                    p.text(&l, &f.body, r(64.0, y, 60.0, 41.0), TEXT, false);
                    y += 45.0;
                    last = l;
                }
                let a = if e.kids.is_empty() { Act::Open(e.id.clone()) } else { Act::Folder(i) };
                row(p, icons, e, y, false, a);
                y += 40.0;
            }
        } else {
            y = y0 + 8.0;
            if found.is_empty() {
                p.text("No se encontraron resultados", &f.small, r(64.0, y, 470.0, 40.0), DIM, false);
            }
            for (i, e) in found.iter().enumerate() {
                row(p, icons, e, y, i == self.sel, Act::Open(e.id.clone()));
                y += 40.0;
            }
        }
        p.unclip(top, bottom);
        let (view, total) = (bottom - top, y + 22.0 - y0);
        self.max.0 = (total - view).max(0.0);
        if self.max.0 > 0.0 {
            let len = (view - 32.0) * view / total;
            let pos = self.scroll / self.max.0 * (view - 32.0 - len);
            p.boxed(r(634.0, 80.0 + pos, 2.0, len), 1.0, DIM, None);
        }

        // Cabecera
        p.boxed(r(1.0, top - 1.0, START_W - 2.0, 1.0), 0.0, LINE, None);
        let search = r(32.0, 16.0, 576.0, 32.0);
        p.boxed(search, 16.0, SOFT, Some(LINE));
        p.hits.push((search, Act::Search));
        p.text("\u{E721}", &f.g16, r(44.0, 16.0, 24.0, 32.0), (0x3aa0e8, 1.0), true);
        if self.query.is_empty() {
            let hint = "Buscar aplicaciones";
            p.text(hint, &f.body, r(76.0, 15.0, 500.0, 32.0), DIM, false);
            p.boxed(r(76.0, 23.0, 1.0, 18.0), 0.0, TEXT, None);
        } else {
            p.text(&self.query, &f.body, r(76.0, 15.0, 520.0, 32.0), TEXT, false);
        }

        // Pie
        p.boxed(r(1.0, bottom, START_W - 2.0, 1.0), 0.0, LINE, None);
        let fy = bottom + 33.0;
        p.hit(r(52.0, fy - 20.0, 250.0, 40.0), HOVER, false, Act::Account);
        if let Some(pic) = &self.user.1 {
            unsafe {
                let mask = glass::mask(&self.gpu.d2d, 80.0, fy, 16.0)?;
                p.rt().PushLayer(&mask, None);
                drop(ManuallyDrop::into_inner(mask.geometricMask));
                p.image(icons, pic, 32, 64.0, fy - 16.0);
                p.rt().PopLayer();
            }
        } else {
            p.boxed(r(64.0, fy - 16.0, 32.0, 32.0), 16.0, SOFT, Some(DIM));
            p.text("\u{E77B}", &f.g16, r(64.0, fy - 16.0, 32.0, 32.0), TEXT, true);
        }
        p.text(&self.user.0, &f.small, r(108.0, fy - 20.0, 190.0, 41.0), TEXT, false);
        for (x, g, a) in [(508.0, "\u{E713}", Act::Settings), (548.0, "\u{E7E8}", Act::Power)] {
            p.hit(r(x, fy - 20.0, 40.0, 40.0), HOVER, false, a);
            p.text(g, &f.g16, r(x, fy - 20.0, 40.0, 40.0), TEXT, true);
        }

        // Menú abierto encima: solo cuentan sus zonas pulsables
        p.mouse = mouse;
        if self.pop != Pop::None {
            p.hits.clear();
        }
        match self.pop {
            Pop::None => {}
            Pop::Power => {
                let y = bottom - 124.0;
                p.boxed(r(506.0, y, 125.0, 133.0), 8.0, CARD, Some(LINE));
                let items = [("\u{E72E}", "Bloquear"), ("\u{E708}", "Suspender"), ("\u{E7E8}", "Apagar"), ("\u{E777}", "Reiniciar")];
                for (i, (g, s)) in items.into_iter().enumerate() {
                    let y = y + 2.0 + 32.0 * i as f32;
                    p.hit(r(510.0, y, 117.0, 32.0), HOVER, false, Act::Do(i as u8));
                    p.text(g, &f.g16, r(517.0, y, 24.0, 32.0), TEXT, true);
                    p.text(s, &f.body, r(549.0, y, 80.0, 32.0), TEXT, false);
                }
            }
            Pop::View => {
                let y = y0 + 68.0 + pins_h + 63.0;
                p.boxed(r(447.0, y, 126.0, 102.0), 8.0, CARD, Some(LINE));
                // Categoría y Cuadrícula no están hechas: se ven apagadas.
                let off = (FRONT, 0.4);
                for (i, (s, c)) in [("Categoría", off), ("Cuadrícula", off), ("Lista", TEXT)].into_iter().enumerate() {
                    p.text(s, &f.body, r(491.0, y + 3.0 + 32.0 * i as f32, 80.0, 32.0), c, false);
                }
                p.text("\u{E73E}", &f.g12, r(457.0, y + 67.0, 24.0, 32.0), TEXT, true);
            }
            Pop::Folder(n) => {
                let e = &self.list[n];
                let q = r(96.0, 148.0, 449.0, 378.0);
                p.boxed(q, 12.0, CARD, Some(LINE));
                p.hits.push((q, Act::Inside));
                p.clip(q.top + 1.0, q.bottom - 1.0);
                let y = q.top - self.fscroll;
                p.text(&e.name, &f.title, r(106.0, y + 39.0, 429.0, 28.0), TEXT, true);
                for (i, c) in e.kids.iter().enumerate() {
                    let (x, y) = (128.0 + 96.0 * (i % 4) as f32, y + 97.0 + 84.0 * (i / 4) as f32);
                    p.tile(icons, f, &c.id, &c.name, true, x, y);
                }
                p.unclip(q.top, q.bottom);
                self.max.1 = (97.0 + 84.0 * e.kids.len().div_ceil(4) as f32 + 16.0 - 378.0).max(0.0);
            }
        }
        p.end()
    }
}
