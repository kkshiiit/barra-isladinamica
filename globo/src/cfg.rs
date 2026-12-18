//! Ajustes del usuario. Se guardan en `ajustes.txt`, junto al ejecutable, como `clave=valor`.
use std::path::PathBuf;

pub struct Setting {
    pub key: &'static str,
    pub label: &'static str,
    pub min: f32,
    pub max: f32,
    pub def: f32,
}

const fn s(key: &'static str, label: &'static str, min: f32, max: f32, def: f32) -> Setting {
    Setting { key, label, min, max, def }
}

pub const BLUR: usize = 0;
pub const REFRACT: usize = 1;
pub const SHINE: usize = 2;
pub const RADIUS: usize = 3;
pub const TONE: usize = 4;
pub const OPACITY: usize = 5;
pub const FPS: usize = 6;
pub const HUE: usize = 7;
pub const SAT: usize = 8;
pub const LUM: usize = 9;
/// Desde aquí, tamaños: se aplican al soltar, porque mueven el propio control.
pub const SIZES: usize = 10;
pub const TEXT: usize = 10;
pub const START: usize = 11;
pub const PANEL: usize = 12;
/// Estos dos se ven en vivo: no mueven el control que se arrastra.
pub const BARRA: usize = 13;
pub const ISLAK: usize = 14;

pub const SETTINGS: [Setting; 15] = [
    s("desenfoque", "Desenfoque", 0.0, 40.0, 6.0),
    s("refraccion", "Refracción", 0.0, 100.0, 70.0),
    s("brillo", "Brillo del borde", 0.0, 100.0, 70.0),
    s("redondeo", "Redondeo", 0.0, 32.0, 22.0),
    s("fuerza", "Fuerza del tono", 0.0, 100.0, 28.0),
    s("opacidad", "Opacidad", 20.0, 100.0, 100.0),
    s("fps", "FPS del vidrio", 5.0, 60.0, 30.0),
    s("matiz", "Matiz", 0.0, 360.0, 220.0),
    s("saturacion", "Saturación", 0.0, 100.0, 25.0),
    s("luz", "Luz", 0.0, 100.0, 12.0),
    s("texto", "Texto (%)", 80.0, 120.0, 100.0),
    s("inicio", "Inicio (%)", 80.0, 140.0, 100.0),
    s("paneles", "Paneles (%)", 80.0, 140.0, 100.0),
    s("barra", "Barra (%)", 70.0, 150.0, 100.0),
    s("tamisla", "Isla (%)", 70.0, 150.0, 100.0),
];

#[derive(Clone, PartialEq, Debug)]
pub struct Cfg {
    pub v: [f32; SETTINGS.len()],
    /// Vidrio con captura. Si es falso: color translúcido, visible en capturas de pantalla.
    pub glass: bool,
    /// Botones del panel: `@nombre` si es una herramienta propia; si no, el ID de una app.
    pub tools: Vec<String>,
    /// Lugar de la isla: tl, tc, tr, bl o br.
    pub isla: String,
    /// Lugar de la barra: bl, bc o br.
    pub lugar: String,
    /// ¿Inicio va antes que ⇆?
    pub inicio_primero: bool,
    /// ¿El cajón abre hacia la izquierda? En un borde manda el borde.
    pub izq: bool,
}

impl Default for Cfg {
    fn default() -> Self {
        let tools = ["@mic", "@snip", "@task", "@clip", "@plan", "@off"].map(String::from).to_vec();
        let (isla, lugar) = ("tc".into(), "bc".into());
        Cfg { v: std::array::from_fn(|i| SETTINGS[i].def), glass: true, tools, isla, lugar, inicio_primero: true, izq: true }
    }
}

impl Cfg {
    pub fn parse(text: &str) -> Cfg {
        let mut c = Cfg::default();
        for (k, v) in text.lines().filter_map(|l| l.split_once('=')) {
            let (k, v) = (k.trim(), v.trim());
            if k == "vidrio" {
                c.glass = v != "no";
            } else if k == "isla" && ISLA.contains(&v) {
                c.isla = v.into();
            } else if k == "lugar" && LUGAR.contains(&v) {
                c.lugar = v.into();
            } else if k == "orden" {
                c.inicio_primero = v != "cajon";
            } else if k == "lado" {
                c.izq = v != "der";
            } else if k == "botones" {
                c.tools = v.split('|').filter(|t| !t.is_empty()).map(String::from).collect();
            } else if let Some(i) = SETTINGS.iter().position(|s| s.key == k)
                && let Some(n) = v.parse::<f32>().ok().filter(|n| n.is_finite())
            {
                c.v[i] = n.clamp(SETTINGS[i].min, SETTINGS[i].max);
            }
        }
        c
    }

    pub fn text(&self) -> String {
        let mut t = String::new();
        for (s, v) in SETTINGS.iter().zip(self.v) {
            t += &format!("{}={v}\n", s.key);
        }
        t + &format!(
            "vidrio={}\nbotones={}\nisla={}\nlugar={}\norden={}\nlado={}\n",
            if self.glass { "si" } else { "no" },
            self.tools.join("|"),
            self.isla,
            self.lugar,
            if self.inicio_primero { "inicio" } else { "cajon" },
            if self.izq { "izq" } else { "der" },
        )
    }

    fn path() -> Option<PathBuf> {
        Some(std::env::current_exe().ok()?.with_file_name("ajustes.txt"))
    }

    pub fn load() -> Cfg {
        Cfg::parse(&Self::path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default())
    }

    /// Devuelve si se pudo guardar.
    pub fn save(&self) -> bool {
        Self::path().is_some_and(|p| std::fs::write(p, self.text()).is_ok())
    }

    /// Lado real del cajón: con la barra pegada a un borde, solo puede abrir hacia adentro.
    pub fn opens_left(&self) -> bool {
        match self.lugar.as_str() {
            "bl" => false,
            "br" => true,
            _ => self.izq,
        }
    }

    /// La isla no puede ir abajo del mismo lado que la barra.
    pub fn clashes(isla: &str, lugar: &str) -> bool {
        (isla, lugar) == ("bl", "bl") || (isla, lugar) == ("br", "br")
    }

    /// Color del tono en 0xRRGGBB.
    pub fn tint(&self) -> u32 {
        hsl(self.v[HUE], self.v[SAT] / 100.0, self.v[LUM] / 100.0)
    }

    /// ¿El fondo queda tan claro que el texto debe ser oscuro?
    pub fn light(&self) -> bool {
        let c = self.tint();
        let f = |s: u32, k: f32| ((c >> s) & 255) as f32 / 255.0 * k;
        let lum = f(16, 0.299) + f(8, 0.587) + f(0, 0.114);
        let tone = if self.glass { self.v[TONE] / 100.0 } else { 1.0 };
        lum * tone + 0.35 * (1.0 - tone) > 0.55
    }
}

pub const ISLA: [&str; 5] = ["tl", "tc", "tr", "bl", "br"];
pub const LUGAR: [&str; 3] = ["bl", "bc", "br"];

pub fn hsl(h: f32, s: f32, l: f32) -> u32 {
    let a = s * l.min(1.0 - l);
    let f = |n: f32| {
        let k = (n + h / 30.0) % 12.0;
        ((l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)) * 255.0).round() as u32
    };
    f(0.0) << 16 | f(8.0) << 8 | f(4.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_limits() {
        let mut c = Cfg::default();
        (c.v[BLUR], c.glass, c.tools) = (7.0, false, vec!["@mic".into(), "Chrome".into()]);
        (c.isla, c.lugar, c.inicio_primero, c.izq) = ("br".into(), "bl".into(), false, false);
        assert_eq!(Cfg::parse(&c.text()), c);
        let bad = Cfg::parse("inicio=9999\nfps=NaN\ntexto=hola\nnada\nbotones=\nisla=xx\nlugar=tc");
        assert_eq!((bad.v[START], bad.v[FPS], bad.v[TEXT]), (140.0, 30.0, 100.0));
        assert_eq!((bad.isla.as_str(), bad.lugar.as_str()), ("tc", "bc"));
        assert!(!c.opens_left() && Cfg::clashes("bl", "bl") && !Cfg::clashes("tl", "bl"));
        assert!(bad.tools.is_empty());
    }

    #[test]
    fn colors() {
        assert_eq!((hsl(0.0, 1.0, 0.5), hsl(120.0, 1.0, 0.5), hsl(0.0, 0.0, 1.0)), (0xff0000, 0x00ff00, 0xffffff));
        let mut c = Cfg::default();
        assert!(!c.light());
        (c.v[LUM], c.v[TONE]) = (95.0, 70.0);
        assert!(c.light());
    }
}
