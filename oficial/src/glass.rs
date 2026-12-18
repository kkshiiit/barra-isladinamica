//! El vidrio: desenfoque de lo que hay detrás, tono, reflejo y borde, como capas de composición.
use crate::cfg::Cfg;
use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::*;
use windows::UI::Color;
use windows::UI::Composition::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::System::WinRT::Graphics::Direct2D::*;
use windows::core::*;
use windows_numerics::{Vector2, Vector3};

enum Value {
    Float(f32),
    Int(u32),
}

struct Input(IGraphicsEffectSource);
// SAFETY: la fuente es otro `Effect`, inmutable y con contador atómico, o un
// CompositionEffectSourceParameter, que Windows declara ágil.
unsafe impl Send for Input {}
unsafe impl Sync for Input {}

/// Efecto de Direct2D descrito para el compositor de Windows.
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Effect {
    id: GUID,
    values: Vec<Value>,
    source: Input,
}

impl IGraphicsEffect_Impl for Effect_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(HSTRING::new())
    }
    fn SetName(&self, _: &HSTRING) -> Result<()> {
        Ok(())
    }
}
impl IGraphicsEffectSource_Impl for Effect_Impl {}
impl IGraphicsEffectD2D1Interop_Impl for Effect_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(self.id)
    }
    fn GetNamedPropertyMapping(&self, _: &PCWSTR, _: *mut u32, _: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING) -> Result<()> {
        Err(E_INVALIDARG.into())
    }
    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(self.values.len() as u32)
    }
    fn GetProperty(&self, i: u32) -> Result<IPropertyValue> {
        match self.values.get(i as usize) {
            Some(Value::Float(v)) => PropertyValue::CreateSingle(*v)?.cast(),
            Some(Value::Int(v)) => PropertyValue::CreateUInt32(*v)?.cast(),
            None => Err(E_BOUNDS.into()),
        }
    }
    fn GetSource(&self, _: u32) -> Result<IGraphicsEffectSource> {
        Ok(self.source.0.clone())
    }
    fn GetSourceCount(&self) -> Result<u32> {
        Ok(1)
    }
}

fn white(a: f32) -> Color {
    Color { A: (a.clamp(0.0, 1.0) * 255.0) as u8, R: 255, G: 255, B: 255 }
}

/// Capas con el tamaño de `host` y esquinas de radio `radius`.
pub fn layers(host: &Visual, cfg: &Cfg, radius: f32) -> Result<Visual> {
    let c = host.Compositor()?;
    let follow = |target: &CompositionObject, what: &HSTRING, how: &HSTRING| -> Result<()> {
        let e = c.CreateExpressionAnimationWithExpression(how)?;
        e.SetReferenceParameter(h!("h"), host)?;
        target.StartAnimation(what, &e)
    };
    let root = c.CreateContainerVisual()?;
    follow(&root.cast()?, h!("Size"), h!("h.Size"))?;
    let add = |brush: &CompositionBrush| -> Result<SpriteVisual> {
        let s = c.CreateSpriteVisual()?;
        s.SetRelativeSizeAdjustment(Vector2 { x: 1.0, y: 1.0 })?;
        s.SetBrush(brush)?;
        root.Children()?.InsertAtTop(&s)?;
        Ok(s)
    };

    let behind = CompositionEffectSourceParameter::Create(h!("fondo"))?.cast()?;
    let vivid = Effect { id: CLSID_D2D1Saturation, values: vec![Value::Float(cfg.vivid)], source: Input(behind) };
    let hard = Value::Int(1); // D2D1_BORDER_MODE_HARD: sin halo transparente en los bordes
    let quality = Value::Int(D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED.0 as u32);
    let vivid: IGraphicsEffectSource = vivid.into();
    let blur = Effect { id: CLSID_D2D1GaussianBlur, values: vec![Value::Float(cfg.blur), quality, hard], source: Input(vivid) };
    let blur: IGraphicsEffect = blur.into();
    let brush = c.CreateEffectFactory(&blur)?.CreateBrush()?;
    brush.SetSourceParameter(h!("fondo"), &c.CreateBackdropBrush()?)?;
    add(&brush.cast()?)?;

    let (r, g, b) = cfg.tint;
    let tint = Color { A: (cfg.strength * 255.0) as u8, R: r, G: g, B: b };
    add(&c.CreateColorBrushWithColor(tint)?.cast()?)?;

    // Reflejo: luz arriba que se apaga, y un rebote leve abajo.
    let gradient = |stops: &[(f32, f32)], across: bool| -> Result<CompositionBrush> {
        let g = c.CreateLinearGradientBrush()?;
        g.SetStartPoint(Vector2 { x: 0.0, y: 0.0 })?;
        g.SetEndPoint(if across { Vector2 { x: 1.0, y: 0.0 } } else { Vector2 { x: 0.0, y: 1.0 } })?;
        for (at, a) in stops {
            g.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(*at, white(a * cfg.shine))?)?;
        }
        g.cast()
    };
    add(&gradient(&[(0.0, 0.22), (0.35, 0.05), (0.6, 0.0), (1.0, 0.10)], false)?)?;
    // Filo brillante de un píxel, más intenso en el centro.
    let edge = add(&gradient(&[(0.0, 0.25), (0.3, 0.75), (0.5, 1.0), (0.7, 0.75), (1.0, 0.25)], true)?)?;
    edge.SetRelativeSizeAdjustment(Vector2 { x: 1.0, y: 0.0 })?;
    edge.SetSize(Vector2 { x: 0.0, y: 1.0 })?;
    edge.SetOffset(Vector3 { x: 0.0, y: 0.0, z: 0.0 })?;

    if radius > 0.0 {
        let q = Vector2 { x: radius, y: radius };
        let clip = c.CreateRectangleClip()?;
        clip.SetTopLeftRadius(q)?;
        clip.SetTopRightRadius(q)?;
        clip.SetBottomLeftRadius(q)?;
        clip.SetBottomRightRadius(q)?;
        follow(&clip.cast()?, h!("Right"), h!("h.Size.X"))?;
        follow(&clip.cast()?, h!("Bottom"), h!("h.Size.Y"))?;
        root.SetClip(&clip)?;
    }
    root.cast()
}
