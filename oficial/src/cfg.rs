//! Ajustes del vidrio, con los mismos nombres que ya usaba `ajustes.txt`.
#[derive(Clone, Debug, PartialEq)]
pub struct Cfg {
    pub blur: f32,
    pub strength: f32,
    pub shine: f32,
    pub vivid: f32,
    pub tint: (u8, u8, u8),
}

impl Cfg {
    /// Una línea `nombre=valor` por ajuste; lo que falte o no sea un número queda de fábrica.
    pub fn parse(text: &str) -> Cfg {
        let get = |name: &str, normal: f32, max: f32| {
            let v = text.lines().filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim() == name);
            v.and_then(|(_, v)| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(normal).clamp(0.0, max)
        };
        Cfg {
            blur: get("desenfoque", 14.0, 40.0),
            strength: get("fuerza", 18.0, 100.0) / 100.0,
            shine: get("brillo", 70.0, 100.0) / 100.0,
            vivid: get("viveza", 140.0, 200.0) / 100.0,
            tint: hsl(get("matiz", 220.0, 360.0), get("saturacion", 25.0, 100.0) / 100.0, get("luz", 12.0, 100.0) / 100.0),
        }
    }
}

fn hsl(h: f32, s: f32, l: f32) -> (u8, u8, u8) {
    let a = s * l.min(1.0 - l);
    let f = |n: f32| {
        let k = (n + h / 30.0) % 12.0;
        ((l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)) * 255.0).round() as u8
    };
    (f(0.0), f(8.0), f(4.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bad_values_keep_defaults_and_limits() {
        assert_eq!(Cfg::parse("desenfoque=x\nfuerza=nan\nbasura"), Cfg::parse(""));
        let c = Cfg::parse("desenfoque = 999\nmatiz=0\nsaturacion=100\nluz=50");
        assert_eq!((c.blur, c.tint), (40.0, (255, 0, 0)));
    }
}
