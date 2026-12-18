//! Vidrio: copia del escritorio que hay detrás, desenfocada y deformada en el borde, en la GPU.
use crate::cfg::{BLUR, Cfg, OPACITY, REFRACT, SHINE, TONE};
use crate::draw::{r, rgba};
use std::mem::ManuallyDrop;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::{Common::*, *};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dxgi::{Common::*, *};
use windows::core::*;
use windows_numerics::{Matrix3x2, Vector2};

pub struct Gpu {
    d3d: ID3D11Device,
    ctx: ID3D11DeviceContext,
    pub d2d: ID2D1Factory1,
    dev: ID2D1Device,
    dxgi: IDXGIDevice,
    comp: IDCompositionDevice,
    dup: Option<IDXGIOutputDuplication>,
    /// Última imagen del escritorio, sin las ventanas de esta app.
    desk: Option<(ID3D11Texture2D, ID2D1Bitmap1)>,
}

/// Lienzo con transparencia de una ventana.
pub struct Surface {
    pub dc: ID2D1DeviceContext,
    pub size: (u32, u32),
    swap: IDXGISwapChain1,
    _keep: (IDCompositionTarget, IDCompositionVisual),
    shift: ID2D1Effect,
    blur: ID2D1Effect,
    bend: ID2D1Effect,
    /// Radio con el que se calculó el mapa de refracción.
    bent: f32,
}

const PIXEL: D2D1_PIXEL_FORMAT =
    D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };
const OPAQUE: D2D1_PIXEL_FORMAT =
    D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE };

fn props(pixel: D2D1_PIXEL_FORMAT, options: D2D1_BITMAP_OPTIONS) -> D2D1_BITMAP_PROPERTIES1 {
    D2D1_BITMAP_PROPERTIES1 { pixelFormat: pixel, dpiX: 96.0, dpiY: 96.0, bitmapOptions: options, ..Default::default() }
}

fn set(e: &ID2D1Effect, index: i32, bytes: &[u8]) -> Result<()> {
    unsafe { e.SetValue(index as u32, D2D1_PROPERTY_TYPE_UNKNOWN, bytes) }
}

impl Gpu {
    pub fn new() -> Result<Gpu> {
        unsafe {
            let (mut d3d, mut ctx) = (None, None);
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d),
                None,
                Some(&mut ctx),
            )?;
            let (Some(d3d), Some(ctx)) = (d3d, ctx) else { return Err(E_FAIL.into()) };
            let dxgi: IDXGIDevice = d3d.cast()?;
            let d2d: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dev = d2d.CreateDevice(&dxgi)?;
            let comp = DCompositionCreateDevice(&dxgi)?;
            Ok(Gpu { d3d, ctx, d2d, dev, dxgi, comp, dup: None, desk: None })
        }
    }

    pub fn stop(&mut self) {
        (self.dup, self.desk) = (None, None);
    }

    /// Trae el escritorio si cambió. Devuelve si hay que redibujar alguna de las `areas`.
    pub fn capture(&mut self, areas: &[RECT]) -> bool {
        if self.dup.is_none() {
            self.dup = self.duplicate().ok();
        }
        let Some(dup) = self.dup.clone() else { return false };
        unsafe {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res = None;
            match dup.AcquireNextFrame(0, &mut info, &mut res) {
                Ok(()) => {}
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return false,
                Err(_) => {
                    // Pantalla bloqueada o cambio de resolución: se reintenta en el próximo ciclo.
                    self.stop();
                    return false;
                }
            }
            let first = self.desk.is_none();
            let copied = match res.and_then(|r| r.cast::<ID3D11Texture2D>().ok()) {
                Some(t) if info.LastPresentTime != 0 || first => self.copy(&t).is_ok(),
                _ => false,
            };
            let (mut dirty, mut moved) = ([RECT::default(); 64], DXGI_OUTDUPL_MOVE_RECT::default());
            let (mut n, mut m) = (0, 0);
            _ = dup.GetFrameMoveRects(size_of_val(&moved) as u32, &mut moved, &mut m);
            // Si no caben, falla y `n` trae lo que haría falta: se da por cambiado todo.
            let known = info.TotalMetadataBufferSize > 0
                && m == 0
                && dup.GetFrameDirtyRects(size_of_val(&dirty) as u32, dirty.as_mut_ptr(), &mut n).is_ok();
            _ = dup.ReleaseFrame();
            let dirty = if known { &dirty[..n as usize / size_of::<RECT>()] } else { &[] };
            let hit = |a: &RECT, d: &RECT| a.left < d.right && d.left < a.right && a.top < d.bottom && d.top < a.bottom;
            copied && (first || !known || dirty.iter().any(|d| areas.iter().any(|a| hit(a, d))))
        }
    }

    /// Solo el monitor principal, que es donde está la barra.
    fn duplicate(&self) -> Result<IDXGIOutputDuplication> {
        unsafe {
            let adapter = self.dxgi.GetAdapter()?;
            let mut i = 0;
            loop {
                let o = adapter.EnumOutputs(i)?;
                let q = o.GetDesc()?.DesktopCoordinates;
                if (q.left, q.top) == (0, 0) {
                    return o.cast::<IDXGIOutput1>()?.DuplicateOutput(&self.d3d);
                }
                i += 1;
            }
        }
    }

    fn copy(&mut self, from: &ID3D11Texture2D) -> Result<()> {
        unsafe {
            if self.desk.is_none() {
                let mut d = D3D11_TEXTURE2D_DESC::default();
                from.GetDesc(&mut d);
                d.Usage = D3D11_USAGE_DEFAULT;
                d.BindFlags = D3D11_BIND_SHADER_RESOURCE.0 as u32;
                (d.CPUAccessFlags, d.MiscFlags) = (0, 0);
                let mut t = None;
                self.d3d.CreateTexture2D(&d, None, Some(&mut t))?;
                let t = t.ok_or(E_FAIL)?;
                let dc = self.dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
                let p = props(OPAQUE, D2D1_BITMAP_OPTIONS_NONE);
                let b = dc.CreateBitmapFromDxgiSurface(&t.cast::<IDXGISurface>()?, Some(&p))?;
                self.desk = Some((t, b));
            }
            if let Some((t, _)) = &self.desk {
                self.ctx.CopyResource(t, from);
            }
            Ok(())
        }
    }

    pub fn surface(&self, hwnd: HWND, size: (u32, u32)) -> Result<Surface> {
        unsafe {
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: size.0,
                Height: size.1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };
            let dxgi: IDXGIFactory2 = self.dxgi.GetAdapter()?.GetParent()?;
            let swap = dxgi.CreateSwapChainForComposition(&self.d3d, &desc, None)?;
            let dc = self.dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let back: IDXGISurface = swap.GetBuffer(0)?;
            let opt = D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW;
            dc.SetTarget(&dc.CreateBitmapFromDxgiSurface(&back, Some(&props(PIXEL, opt)))?);
            let target = self.comp.CreateTargetForHwnd(hwnd, true)?;
            let visual = self.comp.CreateVisual()?;
            visual.SetContent(&swap)?;
            target.SetRoot(&visual)?;
            self.comp.Commit()?;
            let shift = dc.CreateEffect(&CLSID_D2D12DAffineTransform)?;
            let blur = dc.CreateEffect(&CLSID_D2D1GaussianBlur)?;
            let bend = dc.CreateEffect(&CLSID_D2D1DisplacementMap)?;
            set(&blur, D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0, &D2D1_BORDER_MODE_HARD.0.to_ne_bytes())?;
            set(&bend, D2D1_DISPLACEMENTMAP_PROP_X_CHANNEL_SELECT.0, &D2D1_CHANNEL_SELECTOR_R.0.to_ne_bytes())?;
            set(&bend, D2D1_DISPLACEMENTMAP_PROP_Y_CHANNEL_SELECT.0, &D2D1_CHANNEL_SELECTOR_G.0.to_ne_bytes())?;
            shift.SetInput(0, &blur.GetOutput()?, true);
            bend.SetInput(0, &shift.GetOutput()?, true);
            Ok(Surface { dc, size, swap, _keep: (target, visual), shift, blur, bend, bent: -1.0 })
        }
    }
}

impl Surface {
    /// Pinta el fondo de la ventana, cuya esquina está en `at`. Todo en píxeles físicos.
    pub fn back(&mut self, gpu: &Gpu, c: &Cfg, at: (i32, i32), k: f32, radius: f32) -> Result<()> {
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let shape = D2D1_ROUNDED_RECT { rect: r(0.0, 0.0, w, h), radiusX: radius, radiusY: radius };
        let desk = if c.glass { gpu.desk.as_ref() } else { None };
        unsafe {
            self.dc.SetDpi(96.0, 96.0);
            self.dc.Clear(None);
            let opacity = c.v[OPACITY] / 100.0;
            if let Some((_, pic)) = desk {
                self.blur.SetInput(0, pic, true);
                set(&self.blur, D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0, &(c.v[BLUR] * k).to_ne_bytes())?;
                let m: [f32; 6] = [1.0, 0.0, 0.0, 1.0, -at.0 as f32, -at.1 as f32];
                set(&self.shift, D2D1_2DAFFINETRANSFORM_PROP_TRANSFORM_MATRIX.0, &m.map(f32::to_ne_bytes).concat())?;
                let out = if c.v[REFRACT] > 0.0 {
                    if self.bent != radius {
                        let px = lens(self.size, radius, 22.0 * k);
                        let size = D2D_SIZE_U { width: self.size.0, height: self.size.1 };
                        let p = props(PIXEL, D2D1_BITMAP_OPTIONS_NONE);
                        let map = self.dc.CreateBitmap(size, Some(px.as_ptr() as _), size.width * 4, &p)?;
                        self.bend.SetInput(1, &map, true);
                        self.bent = radius;
                    }
                    set(&self.bend, D2D1_DISPLACEMENTMAP_PROP_SCALE.0, &(c.v[REFRACT] * k).to_ne_bytes())?;
                    self.bend.GetOutput()?
                } else {
                    self.shift.GetOutput()?
                };
                let brush = D2D1_IMAGE_BRUSH_PROPERTIES { sourceRectangle: shape.rect, ..Default::default() };
                let look = D2D1_BRUSH_PROPERTIES { opacity, transform: Matrix3x2::identity() };
                self.dc.FillRoundedRectangle(&shape, &self.dc.CreateImageBrush(&out, &brush, Some(&look))?);
            }
            // Sin imagen del escritorio, el tono hace de fondo para que el texto se lea.
            let alpha = if desk.is_some() { c.v[TONE] / 100.0 } else { opacity };
            let tint = self.dc.CreateSolidColorBrush(&rgba(c.tint(), alpha), None)?;
            self.dc.FillRoundedRectangle(&shape, &tint);
            let shine = c.v[SHINE] / 100.0;
            if shine > 0.0 {
                let stops = [(0.0, 0.75), (0.35, 0.12), (0.7, 0.08), (1.0, 0.4)]
                    .map(|(o, a)| D2D1_GRADIENT_STOP { position: o, color: rgba(0xffffff, a * shine) });
                let line = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2 { x: 0.0, y: 0.0 },
                    endPoint: Vector2 { x: w * 0.3, y: h },
                };
                let rt: &ID2D1RenderTarget = &self.dc;
                let g = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
                let g = self.dc.CreateLinearGradientBrush(&line, None, &g)?;
                let edge = D2D1_ROUNDED_RECT { rect: r(0.5, 0.5, w - 1.0, h - 1.0), ..shape };
                self.dc.DrawRoundedRectangle(&edge, &g, k, None);
            }
            self.dc.SetDpi(96.0 * k, 96.0 * k);
        }
        Ok(())
    }

    pub fn present(&self) -> Result<()> {
        unsafe { self.swap.Present(0, DXGI_PRESENT(0)).ok() }
    }
}

/// Mapa de refracción: rojo y verde dicen hacia dónde mira cada píxel; 128 es «sin mover».
/// Solo dobla una franja de ancho `edge` junto al borde, más cuanto más cerca está.
fn lens((w, h): (u32, u32), radius: f32, edge: f32) -> Vec<u8> {
    let half = (w as f32 / 2.0, h as f32 / 2.0);
    let radius = radius.min(half.0).min(half.1);
    let edge = edge.min(half.1);
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let p = (x as f32 + 0.5 - half.0, y as f32 + 0.5 - half.1);
            let q = (p.0.abs() - half.0 + radius, p.1.abs() - half.1 + radius);
            let (out, n) = if q.0 > 0.0 && q.1 > 0.0 {
                let len = q.0.hypot(q.1);
                (len, (q.0 / len, q.1 / len))
            } else if q.0 > q.1 {
                (q.0, (1.0, 0.0))
            } else {
                (q.1, (0.0, 1.0))
            };
            let m = (1.0 - (radius - out).max(0.0) / edge).max(0.0).powi(2);
            let to = |n: f32, p: f32| (127.5 - 127.5 * m * n * p.signum()).round() as u8;
            px.extend([128, to(n.1, p.1), to(n.0, p.0), 255]);
        }
    }
    px
}

/// Máscara circular para la foto de la cuenta.
pub fn mask(d2d: &ID2D1Factory1, x: f32, y: f32, rad: f32) -> Result<D2D1_LAYER_PARAMETERS> {
    let e = D2D1_ELLIPSE { point: Vector2 { x, y }, radiusX: rad, radiusY: rad };
    Ok(D2D1_LAYER_PARAMETERS {
        contentBounds: r(x - rad, y - rad, 2.0 * rad, 2.0 * rad),
        geometricMask: ManuallyDrop::new(Some(unsafe { d2d.CreateEllipseGeometry(&e)? }.cast()?)),
        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        maskTransform: Matrix3x2::identity(),
        opacity: 1.0,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn lens_bends_only_the_edge_and_inwards() {
        let (w, h) = (100u32, 60u32);
        let px = super::lens((w, h), 10.0, 12.0);
        let at = |x: u32, y: u32| (px[((y * w + x) * 4 + 2) as usize], px[((y * w + x) * 4 + 1) as usize]);
        assert!((127..=128).contains(&at(50, 30).0) && (127..=128).contains(&at(50, 30).1));
        assert!(at(0, 30).0 > 200 && at(99, 30).0 < 50);
        assert!(at(50, 0).1 > 200 && at(50, 59).1 < 50);
    }
}
