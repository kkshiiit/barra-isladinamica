//! Panel de la esquina: mezclador, botones, edición de botones y apariencia.
use crate::audio::{self, Channel};
use crate::cfg::{self, SETTINGS};
use crate::draw::*;
use crate::shell;
use crate::tools::{TOOLS, find};
use crate::{Act, App};
use windows::core::Result;

pub const W: f32 = 360.0;
const HEAD: f32 = 48.0;
const ROW: f32 = 46.0;

#[derive(Clone, Copy, PartialEq)]
pub enum Page {
    Mixer,
    Tools,
    Edit,
    Look,
    /// Iconos de la bandeja, los que Windows esconde tras la flechita.
    Tray,
}

/// Qué mueve un deslizador.
#[derive(Clone, PartialEq)]
pub enum Slide {
    Volume(String),
    Set(usize),
}

/// Colores de muestra: matiz, saturación y luz.
const SWATCHES: [[f32; 3]; 8] = [
    [220.0, 25.0, 12.0],
    [0.0, 0.0, 5.0],
    [0.0, 0.0, 95.0],
    [215.0, 80.0, 45.0],
    [265.0, 60.0, 45.0],
    [330.0, 70.0, 50.0],
    [25.0, 85.0, 50.0],
    [160.0, 65.0, 32.0],
];

impl App {
    /// Alto que pide la página abierta, sin contar el límite de la pantalla.
    pub fn panel_height(&self) -> f32 {
        match self.page {
            Page::Mixer => 64.0 + ROW * self.mix.len().max(2) as f32,
            Page::Tools => HEAD + 84.0 * self.cfg.tools.len().div_ceil(3).max(1) as f32 + 8.0,
            Page::Edit => 560.0,
            Page::Look => HEAD + 38.0 + 34.0 * (SETTINGS.len() + 2) as f32 + 46.0,
            Page::Tray => HEAD + 48.0 * crate::tray::icons().len().div_ceil(7).max(1) as f32 + 12.0,
        }
    }

    pub fn draw_panel(&mut self) -> Result<()> {
        let want = self.panel_height();
        let (p, f, icons) = (&mut self.panel, &self.f, &mut self.icons);
        let (_, h) = p.begin(&self.gpu, &self.cfg, self.cfg.v[cfg::RADIUS])?;
        let name = |id: &str| self.names.get(id).cloned().unwrap_or_else(|| shell::stem(id));
        // Franja que se desplaza y alto de su contenido.
        let mut body = (HEAD, h - 8.0);
        let content;
        match self.page {
            Page::Mixer => {
                let foot = h - 32.0;
                body = (64.0, foot - 4.0);
                p.clip(body.0, body.1);
                let mut y = body.0 - self.pscroll;
                for c in self.mix.iter().skip(1) {
                    channel(p, f, icons, c, y);
                    y += ROW;
                }
                if self.mix.len() < 2 {
                    p.text("Ninguna app está usando el audio", &f.small, r(20.0, y, 320.0, ROW), DIM, false);
                }
                p.unclip(body.0, body.1);
                content = want - 64.0 - h + body.1;
                match self.mix.first() {
                    Some(c) => channel(p, f, icons, c, 10.0),
                    None => p.text("No hay salida de audio", &f.small, r(20.0, 10.0, 320.0, 40.0), DIM, false),
                }
                p.boxed(r(16.0, 60.0, W - 32.0, 1.0), 0.0, LINE, None);
                // Las dos opciones que rara vez hacen falta, sin estorbar.
                for (x, w, s, uri) in [
                    (14.0, 122.0, "Dispositivo de salida", "ms-settings:sound"),
                    (140.0, 98.0, "Sonido espacial", "ms-settings:sound-defaultoutputproperties"),
                ] {
                    p.hit(r(x, foot, w, 24.0), HOVER, false, Act::Link(uri));
                    p.text(s, &f.tiny, r(x, foot, w, 24.0), DIM, true);
                }
                p.hit(r(W - 46.0, foot, 32.0, 24.0), HOVER, false, Act::Page(Page::Look));
                p.text("\u{E713}", &f.g12, r(W - 46.0, foot, 32.0, 24.0), DIM, true);
            }
            Page::Tray => {
                head(p, f, "Iconos de la bandeja", &[]);
                let list = crate::tray::icons();
                p.clip(body.0, body.1);
                if list.is_empty() {
                    p.text("Ningún programa puso iconos todavía", &f.small, r(0.0, HEAD, W, 44.0), DIM, true);
                }
                let mut tip = None;
                for (i, ic) in list.iter().enumerate() {
                    let (x, y) = (12.0 + 48.0 * (i % 7) as f32, HEAD + 48.0 * (i / 7) as f32 - self.pscroll);
                    let q = r(x, y, 44.0, 44.0);
                    if q.left <= p.mouse.0 && p.mouse.0 < q.right && q.top <= p.mouse.1 && p.mouse.1 < q.bottom {
                        tip = Some(ic.tip.clone());
                    }
                    p.hit(q, HOVER, false, Act::TrayIcon(ic.key.clone()));
                    p.image(icons, &ic.key, 24, x + 10.0, y + 10.0);
                }
                p.unclip(body.0, body.1);
                // El nombre del icono bajo el ratón, en la cabecera.
                if let Some(t) = tip.filter(|t| !t.is_empty()) {
                    p.text(t.lines().next().unwrap_or_default(), &f.tiny, r(170.0, 0.0, W - 182.0, HEAD), DIM, false);
                }
                content = want - HEAD - 8.0;
            }
            Page::Tools => {
                let buttons = [("\u{E713}", Act::Page(Page::Look)), ("\u{E70F}", Act::Page(Page::Edit))];
                head(p, f, "Accesos", &buttons);
                p.clip(body.0, body.1);
                if self.cfg.tools.is_empty() {
                    p.text("Agregá botones con el lápiz", &f.small, r(0.0, HEAD, W, 76.0), DIM, true);
                }
                for (i, id) in self.cfg.tools.iter().enumerate() {
                    let (x, y) = (12.0 + 114.0 * (i % 3) as f32, HEAD + 84.0 * (i / 3) as f32 - self.pscroll);
                    let q = r(x, y, 108.0, 76.0);
                    let tool = find(id);
                    let (label, on) = tool.map_or_else(|| (name(id), false), |t| self.tools.label(t));
                    let ink = if on { BACK } else { TEXT };
                    p.boxed(q, 12.0, if on { SOLID } else { SOFT }, None);
                    p.hit(q, HOVER, false, Act::Tool(id.clone()));
                    match tool {
                        Some(t) => p.text(t.glyph, &f.g20, r(x, y + 10.0, 108.0, 28.0), ink, true),
                        None => p.image(icons, id, 24, x + 42.0, y + 12.0),
                    }
                    p.text(&label, &f.tiny, r(x + 4.0, y + 46.0, 100.0, 18.0), ink, true);
                }
                p.unclip(body.0, body.1);
                content = want - HEAD - 8.0;
            }
            Page::Edit => {
                head(p, f, "Elegí los botones", &[("\u{E72B}", Act::Page(Page::Tools))]);
                p.clip(body.0, body.1);
                let mut y = HEAD - self.pscroll;
                let mine = &self.cfg.tools;
                let apps = self.list.iter().flat_map(|e| if e.kids.is_empty() { std::slice::from_ref(e) } else { &e.kids });
                let all = TOOLS.iter().map(|t| t.id).chain(apps.map(|e| e.id.as_str()));
                let rest: Vec<&str> = all.filter(|id| !mine.iter().any(|m| m == id)).collect();
                for (i, id) in mine.iter().map(String::as_str).chain(rest).enumerate() {
                    let on = i < mine.len();
                    if i == 0 || i == mine.len() {
                        let s = if on { "En el panel" } else { "Para agregar" };
                        p.text(s, &f.tiny, r(20.0, y, 200.0, 28.0), DIM, false);
                        y += 28.0;
                    }
                    if y > HEAD - 36.0 && y < h {
                        p.hit(r(12.0, y, W - 24.0, 36.0), HOVER, false, Act::Pick(id.into()));
                        match find(id) {
                            Some(t) => p.text(t.glyph, &f.g16, r(20.0, y, 24.0, 36.0), TEXT, true),
                            None => p.image(icons, id, 24, 20.0, y + 6.0),
                        }
                        let label = find(id).map_or_else(|| name(id), |t| t.name.into());
                        p.text(&label, &f.small, r(56.0, y, 220.0, 36.0), TEXT, false);
                        let sign = if on { "\u{E738}" } else { "\u{E710}" };
                        p.text(sign, &f.g12, r(W - 46.0, y, 24.0, 36.0), DIM, true);
                        if on && i > 0 {
                            let q = r(W - 80.0, y + 4.0, 28.0, 28.0);
                            p.hit(q, HOVER, false, Act::Raise(i));
                            p.text("\u{E70E}", &f.g12, q, DIM, true);
                        }
                    }
                    y += 36.0;
                }
                p.unclip(body.0, body.1);
                content = y + self.pscroll - HEAD;
            }
            Page::Look => {
                head(p, f, "Apariencia", &[("\u{E72B}", Act::Page(Page::Tools))]);
                p.clip(body.0, body.1);
                let mut y = HEAD - self.pscroll;
                for (x, s, g) in [(20.0, "Vidrio", true), (184.0, "Simple (sale en capturas)", false)] {
                    let on = self.cfg.glass == g;
                    let q = r(x, y, 156.0, 28.0);
                    p.boxed(q, 8.0, if on { SOLID } else { SOFT }, None);
                    p.hit(q, HOVER, false, Act::Glass(g));
                    p.text(s, &f.tiny, q, if on { BACK } else { TEXT }, true);
                }
                y += 38.0;
                for (i, s) in SETTINGS.iter().enumerate() {
                    if i == cfg::HUE || i == cfg::SIZES {
                        let s = if i == cfg::HUE { "Color del tono" } else { "Tamaños" };
                        p.text(s, &f.tiny, r(20.0, y, 120.0, 34.0), DIM, false);
                        if i == cfg::HUE {
                            for (n, c) in SWATCHES.into_iter().enumerate() {
                                let q = r(138.0 + 25.0 * n as f32, y + 8.0, 18.0, 18.0);
                                let color = cfg::hsl(c[0], c[1] / 100.0, c[2] / 100.0);
                                p.boxed(q, 9.0, (color, 1.0), Some(DIM));
                                p.hits.push((q, Act::Swatch(c)));
                            }
                        }
                        y += 34.0;
                    }
                    let v = self.cfg.v[i];
                    p.text(s.label, &f.small, r(20.0, y, 120.0, 34.0), TEXT, false);
                    p.slider(146.0, y + 17.0, 150.0, (v - s.min) / (s.max - s.min), Slide::Set(i));
                    p.text(&format!("{v:.0}"), &f.small, r(312.0, y, 36.0, 34.0), DIM, false);
                    y += 34.0;
                }
                let q = r(20.0, y + 4.0, 130.0, 26.0);
                p.hit(q, HOVER, false, Act::Reset);
                p.text("Restablecer todo", &f.tiny, q, DIM, true);
                if !self.saved {
                    p.text("No se pudo guardar", &f.tiny, r(170.0, y + 4.0, 170.0, 26.0), TEXT, false);
                }
                p.unclip(body.0, body.1);
                content = y + 38.0 + self.pscroll - HEAD;
            }
        }
        let view = body.1 - body.0;
        self.pmax = (content - view).max(0.0);
        if self.pmax > 0.5 {
            let len = view * view / content;
            let y = body.0 + (self.pscroll / self.pmax).min(1.0) * (view - len);
            p.boxed(r(W - 5.0, y, 2.0, len), 1.0, DIM, None);
        }
        p.end()
    }
}

fn head(p: &mut Pane, f: &Fonts, title: &str, buttons: &[(&str, Act)]) {
    p.text(title, &f.bold, r(20.0, 0.0, 220.0, HEAD), TEXT, false);
    for (i, (g, a)) in buttons.iter().enumerate() {
        let q = r(W - 44.0 - 36.0 * i as f32, 8.0, 32.0, 32.0);
        p.hit(q, HOVER, false, a.clone());
        p.text(g, &f.g16, q, TEXT, true);
    }
}

/// Fila del mezclador: icono (silencia al pulsarlo), nombre, deslizador y porcentaje.
fn channel(p: &mut Pane, f: &Fonts, icons: &mut Icons, c: &Channel, y: f32) {
    let q = r(14.0, y + 5.0, 36.0, 36.0);
    let ink = if c.mute { DIM } else { TEXT };
    p.hit(q, HOVER, false, Act::Mute(c.key.clone()));
    if c.mute {
        p.text("\u{E74F}", &f.g16, q, ink, true);
    } else if c.key.is_empty() || c.key == audio::SYSTEM {
        p.text("\u{E995}", &f.g16, q, ink, true);
    } else {
        p.image(icons, &c.key, 24, 20.0, y + 11.0);
    }
    p.text(&c.name, &f.tiny, r(60.0, y + 4.0, 236.0, 16.0), ink, false);
    p.slider(60.0, y + 31.0, 236.0, c.level, Slide::Volume(c.key.clone()));
    p.text(&format!("{:.0}", c.level * 100.0), &f.small, r(312.0, y + 20.0, 36.0, 22.0), DIM, false);
}
