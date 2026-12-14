use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::{w, Interface, Result};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface};
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows_numerics::Vector2;

use super::camera::Camera;
use super::gpu::Gpu;
use super::rawmouse::RawMouse;
use super::Log;

#[derive(Clone, Default, PartialEq, Debug)]
pub struct OverlayCfg {
    pub facecam: bool,
    pub cam_device: String,
    pub cam_pos: String,
    pub cam_size: u32,
    pub cam_shape: String,
    pub input: bool,
    pub input_pos: String,
    pub input_style: u32,
    pub cam_style: u32,
}

impl OverlayCfg {
    pub fn any(&self) -> bool {
        self.facecam || self.input
    }
}

const ROWS: [&[(&str, i32, f32)]; 4] = [
    &[("Tab", 0x09, 1.5), ("Q", 0x51, 1.0), ("W", 0x57, 1.0), ("E", 0x45, 1.0), ("R", 0x52, 1.0)],
    &[("Shift", 0x10, 1.5), ("A", 0x41, 1.0), ("S", 0x53, 1.0), ("D", 0x44, 1.0), ("F", 0x46, 1.0)],
    &[("Strg", 0x11, 1.5), ("X", 0x58, 1.0), ("C", 0x43, 1.0), ("V", 0x56, 1.0), ("B", 0x42, 1.0)],
    &[("Alt", 0x12, 1.5), ("Leertaste", 0x20, 0.0)],
];
const MOUSE: [i32; 5] = [0x01, 0x02, 0x04, 0x05, 0x06];

fn col(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}
fn rect(l: f32, t: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: l, top: t, right: l + w, bottom: t + h }
}
fn rr(r: D2D_RECT_F, rad: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: r, radiusX: rad, radiusY: rad }
}
fn grow(r: D2D_RECT_F, e: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: r.left - e, top: r.top - e, right: r.right + e, bottom: r.bottom + e }
}
fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn place(pos: &str, w: f32, h: f32, out_w: f32, out_h: f32) -> (f32, f32) {
    let m = (out_h * 0.025).round();
    let x = match pos.as_bytes().get(1) {
        Some(b'l') => m,
        Some(b'c') => ((out_w - w) / 2.0).round(),
        _ => out_w - w - m,
    };
    let y = if pos.starts_with('t') { m } else { out_h - h - m };
    (x, y)
}

fn unit(out_h: f32) -> f32 {
    (out_h * 0.034).round().max(16.0)
}

struct Brushes {
    white: ID2D1SolidColorBrush,
    solid: ID2D1SolidColorBrush,
    accent: ID2D1LinearGradientBrush,
    face: ID2D1LinearGradientBrush,
    font_key: IDWriteTextFormat,
    font_small: IDWriteTextFormat,
}

pub struct Overlay {
    cfg: OverlayCfg,
    out_w: f32,
    out_h: f32,
    tex: ID3D11Texture2D,
    tex_draw: ID3D11Texture2D,
    ctx: ID3D11DeviceContext,
    pub srv: ID3D11ShaderResourceView,
    factory: ID2D1Factory1,
    dc: ID2D1DeviceContext,
    _target: ID2D1Bitmap1,
    b: Brushes,
    cam: Option<Camera>,
    cam_bmp: Option<(ID2D1Bitmap1, u32, u32)>,
    mouse: Option<Arc<RawMouse>>,
    keys: u32,
    vel: (f32, f32),
    trail: VecDeque<(f32, f32)>,
    wheel: (i32, Instant),
    dirty: bool,
    dirty_cam: bool,
    frame: u64,
    boxes: [Option<(f32, f32, f32, f32, f32)>; 2],
    pub tiles: [f32; 16],
    dw: IDWriteFactory,
    texts: RefCell<Vec<(&'static str, bool, u32, u32, IDWriteTextLayout)>>,
    geos: RefCell<Vec<(Vec<u32>, ID2D1Geometry)>>,
    test_keys: Option<u32>,
    dot_at: Option<(Vector2, f32, f32, u32)>,
    dot: [f32; 28],
    pub stat: (u64, u64, u64),
}

fn input_box(cfg: &OverlayCfg, out_w: f32, out_h: f32) -> (f32, f32, f32, f32) {
    let base = unit(out_h);
    let (x, y, w, h) = match cfg.input_style {
        2 => {
            let u = base * 0.92;
            let (g, pad) = ((u * 0.18).round(), (u * 0.5).round());
            let kb_w = (1.4 + 4.0) * u + 4.0 * g + 0.6 * u;
            let kb_h = 4.0 * u + 3.0 * g;
            let pw = pad * 2.0 + kb_w + u * 0.7 + (1.9 * u).round();
            let ph = pad * 2.0 + kb_h;
            let (x, y) = place(&cfg.input_pos, pw, ph, out_w, out_h);
            (x, y, pw, ph)
        }
        3 => {
            let u = base * 0.9;
            let g = (u * 0.16).round();
            let kb_w = 7.3 * u + 6.0 * g;
            let kb_h = 3.0 * u + 2.0 * g;
            let pw = kb_w + u * 0.6 + (1.7 * u).round();
            let (x, y) = place(&cfg.input_pos, pw, kb_h + u * 0.2, out_w, out_h);
            (x, y, pw, kb_h + u * 0.2)
        }
        _ => {
            let u = base;
            let (g, pad) = ((u * 0.16).round(), (u * 0.5).round());
            let kb_w = 5.5 * u + 4.0 * g;
            let kb_h = 4.0 * u + 3.0 * g;
            let pw = pad * 2.0 + kb_w + (u * 0.9).round() + (2.55 * u).round();
            let ph = pad * 2.0 + kb_h + u * 0.3;
            let (x, y) = place(&cfg.input_pos, pw, ph, out_w, out_h);
            (x, y, pw, ph)
        }
    };
    let m = base + 4.0;
    (x - m, y - m, w + 2.0 * m, h + 2.0 * m)
}

fn cam_box(cfg: &OverlayCfg, out_w: f32, out_h: f32) -> (f32, f32, f32, f32) {
    let frac = match cfg.cam_size {
        1 => 0.20,
        3 => 0.34,
        _ => 0.26,
    };
    let h = (out_h * frac).round();
    let w = if cfg.cam_shape == "circle" { h } else { (h * 16.0 / 9.0).round() };
    let (x, y) = place(&cfg.cam_pos, w, h, out_w, out_h);
    let m = (h * 0.12 + 12.0).round();
    (x - m, y - m, w + 2.0 * m, h + 2.0 * m)
}

fn clamp_box(b: (f32, f32, f32, f32), out_w: f32, out_h: f32) -> (f32, f32, f32, f32) {
    let x0 = b.0.floor().max(0.0);
    let y0 = b.1.floor().max(0.0);
    let x1 = (b.0 + b.2).ceil().min(out_w);
    let y1 = (b.1 + b.3).ceil().min(out_h);
    (x0, y0, (x1 - x0).max(1.0), (y1 - y0).max(1.0))
}

impl Drop for Overlay {
    fn drop(&mut self) {
        if let Some(m) = &self.mouse {
            m.stop();
        }
    }
}

impl Overlay {
    pub fn new(gpu: &Gpu, out_w: u32, out_h: u32, cfg: &OverlayCfg, log: &Log) -> Result<Self> {
        let (fw, fh) = (out_w as f32, out_h as f32);
        let mut boxes = [None, None];
        let (mut aw, mut ah) = (1.0f32, 0.0f32);
        for (i, on) in [cfg.facecam, cfg.input].into_iter().enumerate() {
            if on {
                let b = clamp_box(if i == 0 { cam_box(cfg, fw, fh) } else { input_box(cfg, fw, fh) }, fw, fh);
                boxes[i] = Some((b.0, b.1, b.2, b.3, ah));
                aw = aw.max(b.2);
                ah += b.3 + 2.0;
            }
        }
        let ah = ah.max(1.0);
        let mut tiles = [0.0f32; 16];
        for (i, b) in boxes.iter().enumerate() {
            if let Some((x, y, w, h, yo)) = *b {
                tiles[i * 8..i * 8 + 8].copy_from_slice(&[x / fw, y / fh, w / fw, h / fh, 0.0, yo / ah, w / aw, h / ah]);
            }
        }
        unsafe {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: aw as u32,
                Height: ah as u32,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut tex = None;
            gpu.device.CreateTexture2D(&D3D11_TEXTURE2D_DESC { BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, ..desc }, None, Some(&mut tex))?;
            let tex = tex.unwrap();
            let mut tex_draw = None;
            gpu.device.CreateTexture2D(&D3D11_TEXTURE2D_DESC { BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32, ..desc }, None, Some(&mut tex_draw))?;
            let tex_draw = tex_draw.unwrap();
            let mut srv = None;
            gpu.device.CreateShaderResourceView(&tex, None, Some(&mut srv))?;

            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dxgi: IDXGIDevice = gpu.device.cast()?;
            let d2dev = factory.CreateDevice(&dxgi)?;
            let dc = d2dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: std::mem::ManuallyDrop::new(None),
            };
            let surf: IDXGISurface = tex_draw.cast()?;
            let target = dc.CreateBitmapFromDxgiSurface(&surf, Some(&props))?;
            dc.SetTarget(&target);
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

            let rt: ID2D1RenderTarget = dc.cast()?;
            let lin = |stops: &[D2D1_GRADIENT_STOP]| -> Result<ID2D1LinearGradientBrush> {
                let coll = rt.CreateGradientStopCollection(stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
                dc.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: v2(0.0, 0.0), endPoint: v2(1.0, 1.0) }, None, &coll)
            };
            let accent = lin(&[
                D2D1_GRADIENT_STOP { position: 0.0, color: col(124.0 / 255.0, 92.0 / 255.0, 1.0, 1.0) },
                D2D1_GRADIENT_STOP { position: 0.5, color: col(195.0 / 255.0, 75.0 / 255.0, 1.0, 1.0) },
                D2D1_GRADIENT_STOP { position: 1.0, color: col(1.0, 79.0 / 255.0, 163.0 / 255.0, 1.0) },
            ])?;
            let face = lin(&[
                D2D1_GRADIENT_STOP { position: 0.0, color: col(0.20, 0.20, 0.29, 1.0) },
                D2D1_GRADIENT_STOP { position: 1.0, color: col(0.11, 0.11, 0.17, 1.0) },
            ])?;
            let u = unit(out_h as f32);
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let fmt = |size: f32, weight| -> Result<IDWriteTextFormat> {
                let f = dw.CreateTextFormat(w!("Segoe UI"), None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("de-de"))?;
                f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                Ok(f)
            };
            let b = Brushes {
                white: dc.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, 1.0), None)?,
                solid: dc.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 1.0), None)?,
                accent,
                face,
                font_key: fmt(u * 0.42, DWRITE_FONT_WEIGHT_BOLD)?,
                font_small: fmt(u * 0.28, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            };
            let cam = cfg.facecam.then(|| Camera::start(&cfg.cam_device, log));
            let mouse = cfg.input.then(super::rawmouse::start);
            log.line(&format!(
                "Einblendungen im Clip: {}{} – Kacheln {}×{}",
                if cfg.facecam { format!("Facecam ({}, Größe {}, {}) ", cfg.cam_pos, cfg.cam_size, cfg.cam_shape) } else { String::new() },
                if cfg.input { format!("Tastatur/Maus ({})", cfg.input_pos) } else { String::new() },
                aw,
                ah
            ));
            Ok(Self {
                cfg: cfg.clone(),
                out_w: out_w as f32,
                out_h: out_h as f32,
                tex,
                tex_draw,
                ctx: gpu.ctx.clone(),
                srv: srv.unwrap(),
                factory,
                dc,
                _target: target,
                b,
                cam,
                cam_bmp: None,
                mouse,
                keys: u32::MAX,
                vel: (0.0, 0.0),
                trail: VecDeque::new(),
                wheel: (0, Instant::now() - Duration::from_secs(5)),
                dirty: true,
                dirty_cam: false,
                frame: 0,
                boxes,
                tiles,
                dw,
                texts: RefCell::new(Vec::new()),
                geos: RefCell::new(Vec::new()),
                test_keys: std::env::var("LC_TEST_KEYS").ok().and_then(|v| v.parse::<u32>().ok()),
                dot_at: None,
                dot: [0.0; 28],
                stat: (0, 0, 0),
            })
        }
    }

    /// true when the overlay looks different from the last frame
    pub fn update(&mut self) -> Result<bool> {
        let t = Instant::now();
        let r = self.update_inner();
        self.stat.0 += t.elapsed().as_micros() as u64;
        self.stat.1 += 1;
        r
    }

    pub fn take_stat(&mut self, secs: f64) -> String {
        let (us, n, re) = std::mem::take(&mut self.stat);
        format!("Einblendung Ø {:.2} ms/Bild, {:.0} Neuzeichnungen/s", us as f64 / 1000.0 / n.max(1) as f64, re as f64 / secs)
    }

    fn update_inner(&mut self) -> Result<bool> {
        self.frame += 1;
        if self.cfg.input {
            let mut k = 0u32;
            let all = ROWS.iter().flat_map(|r| r.iter().map(|x| x.1)).chain(MOUSE);
            for (i, vk) in all.enumerate() {
                if unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000 != 0 {
                    k |= 1 << i;
                }
            }
            if let Some(m) = self.test_keys {
                k = m;
                if let Some(ms) = &self.mouse {
                    let a = self.frame as f32 * 0.08;
                    ms.dx.fetch_add((a.cos() * 30.0) as i32, Ordering::Relaxed);
                    ms.dy.fetch_add((a.sin() * 18.0) as i32, Ordering::Relaxed);
                    if self.frame.is_multiple_of(30) {
                        ms.wheel.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
            if k != self.keys {
                self.keys = k;
                self.dirty = true;
            }
            if let Some(m) = &self.mouse {
                let dx = m.dx.swap(0, Ordering::Relaxed) as f32;
                let dy = m.dy.swap(0, Ordering::Relaxed) as f32;
                let wh = m.wheel.swap(0, Ordering::Relaxed);
                self.vel = (self.vel.0 * 0.72 + dx * 0.28, self.vel.1 * 0.72 + dy * 0.28);
                if self.vel.0.abs() < 0.05 && self.vel.1.abs() < 0.05 {
                    self.vel = (0.0, 0.0);
                }
                if wh != 0 {
                    self.wheel = (wh.signum(), Instant::now());
                    self.dirty = true;
                } else if self.wheel.0 != 0 && self.wheel.1.elapsed() > Duration::from_millis(220) {
                    self.wheel.0 = 0;
                    self.dirty = true;
                }
            }
        }
        if let Some(f) = self.cam.as_ref().and_then(|c| c.take()) {
            unsafe {
                let size = D2D_SIZE_U { width: f.w, height: f.h };
                match &self.cam_bmp {
                    Some((b, w, h)) if *w == f.w && *h == f.h => b.CopyFromMemory(None, f.data.as_ptr() as _, f.w * 4)?,
                    _ => {
                        let props = D2D1_BITMAP_PROPERTIES1 {
                            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE },
                            dpiX: 96.0,
                            dpiY: 96.0,
                            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                            colorContext: std::mem::ManuallyDrop::new(None),
                        };
                        let b = self.dc.CreateBitmap(size, Some(f.data.as_ptr() as _), f.w * 4, &props)?;
                        self.cam_bmp = Some((b, f.w, f.h));
                    }
                }
            }
            self.dirty_cam = true;
        }
        let input = self.cfg.input && (self.dirty || self.stat.2 == 0);
        let cam = self.cfg.facecam && (self.dirty_cam || self.stat.2 == 0);
        self.dirty = false;
        self.dirty_cam = false;
        if input || cam {
            self.redraw(cam, input)?;
        }
        let mut moved = false;
        if self.cfg.input {
            let dot = self.dot_params();
            moved = dot != self.dot;
            self.dot = dot;
        }
        Ok(input || cam || moved)
    }

    fn redraw(&mut self, cam: bool, input: bool) -> Result<()> {
        self.stat.2 += 1;
        unsafe {
            self.dc.BeginDraw();
            for (i, on) in [(0usize, cam), (1, input)] {
                let Some((x, y, w, h, yo)) = self.boxes[i].filter(|_| on) else { continue };
                self.dc.SetTransform(&windows_numerics::Matrix3x2::translation(-x, yo - y));
                self.dc.PushAxisAlignedClip(&rect(x, y, w, h), D2D1_ANTIALIAS_MODE_ALIASED);
                self.dc.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
                if i == 0 {
                    self.draw_cam()?;
                } else {
                    match self.cfg.input_style {
                        2 => self.draw_input_glass(),
                        3 => self.draw_input_stream(),
                        _ => self.draw_input(),
                    }
                }
                self.dc.PopAxisAlignedClip();
            }
            self.dc.SetTransform(&windows_numerics::Matrix3x2::identity());
            self.dc.EndDraw(None, None)?;
            self.ctx.OMSetRenderTargets(None, None);
            for (i, on) in [(0usize, cam), (1, input)] {
                if let Some((_, _, w, h, yo)) = self.boxes[i].filter(|_| on) {
                    let b = D3D11_BOX { left: 0, top: yo as u32, front: 0, right: w as u32, bottom: (yo + h) as u32, back: 1 };
                    self.ctx.CopySubresourceRegion(&self.tex, 0, 0, yo as u32, 0, &self.tex_draw, 0, Some(&b));
                }
            }
        }
        Ok(())
    }

    fn layout(&self, label: &'static str, small: bool, r: &D2D_RECT_F) -> Option<IDWriteTextLayout> {
        let (w, h) = ((r.right - r.left).round() as u32, (r.bottom - r.top).round() as u32);
        let mut c = self.texts.borrow_mut();
        if let Some(l) = c.iter().find(|e| e.0 == label && e.1 == small && e.2 == w && e.3 == h) {
            return Some(l.4.clone());
        }
        let f = if small { &self.b.font_small } else { &self.b.font_key };
        let l = unsafe { self.dw.CreateTextLayout(&wide(label), f, w as f32, h as f32).ok()? };
        c.push((label, small, w, h, l.clone()));
        Some(l)
    }

    fn draw_label(&self, r: &D2D_RECT_F, label: &'static str, brush: &ID2D1Brush) {
        let small = label.chars().count() > 1;
        if let Some(l) = self.layout(label, small, r) {
            let (w, h) = ((r.right - r.left).round(), (r.bottom - r.top).round());
            let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
            unsafe { self.dc.DrawTextLayout(v2(cx - w / 2.0, cy - h / 2.0), &l, brush, D2D1_DRAW_TEXT_OPTIONS_NONE) };
        }
    }

    fn cached_geo(&self, key: &[f32], make: impl FnOnce() -> Option<ID2D1Geometry>) -> Option<ID2D1Geometry> {
        let k: Vec<u32> = key.iter().map(|v| v.to_bits()).collect();
        if let Some(g) = self.geos.borrow().iter().find(|e| e.0 == k) {
            return Some(g.1.clone());
        }
        let g = make()?;
        let mut c = self.geos.borrow_mut();
        if c.len() > 64 {
            c.clear();
        }
        c.push((k, g.clone()));
        Some(g)
    }

    fn draw_cam(&self) -> Result<()> {
        let Some((bmp, bw, bh)) = &self.cam_bmp else { return Ok(()) };
        let frac = match self.cfg.cam_size {
            1 => 0.20,
            3 => 0.34,
            _ => 0.26,
        };
        let h = (self.out_h * frac).round();
        let circle = self.cfg.cam_shape == "circle";
        let w = if circle { h } else { (h * 16.0 / 9.0).round() };
        let (x, y) = place(&self.cfg.cam_pos, w, h, self.out_w, self.out_h);
        let dest = rect(x, y, w, h);
        let (sw, sh) = (*bw as f32, *bh as f32);
        let src = if sw / sh > w / h {
            let cw = sh * w / h;
            rect((sw - cw) / 2.0, 0.0, cw, sh)
        } else {
            let ch = sw * h / w;
            rect(0.0, (sh - ch) / 2.0, sw, ch)
        };
        unsafe {
            let radius = if circle { h / 2.0 } else { h * 0.12 };
            let shape = rr(dest, radius);
            for (e, a) in [(6.0f32, 0.10f32), (3.0, 0.16)] {
                self.b.solid.SetColor(&col(0.0, 0.0, 0.0, a));
                self.dc.FillRoundedRectangle(&rr(grow(dest, e), radius + e), &self.b.solid);
            }
            let Some(geom) = self.cached_geo(&[-2.0, dest.left, dest.top, dest.right, dest.bottom, radius], || self.factory.CreateRoundedRectangleGeometry(&shape).ok()?.cast().ok()) else { return Ok(()) };
            let params = D2D1_LAYER_PARAMETERS1 {
                contentBounds: rect(-1e6, -1e6, 2e6, 2e6),
                geometricMask: std::mem::ManuallyDrop::new(Some(geom)),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: windows_numerics::Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS1_NONE,
            };
            self.dc.PushLayer(&params, None::<&ID2D1Layer>);
            self.dc.DrawBitmap(bmp, Some(&dest), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, Some(&src), None);
            self.dc.PopLayer();
            let mut params = params;
            std::mem::ManuallyDrop::drop(&mut params.geometricMask);
            self.cam_frame(dest, &shape, circle);
        }
        Ok(())
    }

    fn glow(&self, r: D2D_RECT_F, rad: f32, u: f32) {
        unsafe {
            for (e, a) in [(0.34f32, 0.05f32), (0.22, 0.10), (0.12, 0.18)] {
                self.b.solid.SetColor(&col(0.62, 0.32, 1.0, a));
                self.dc.FillRoundedRectangle(&rr(grow(r, u * e), rad + u * e), &self.b.solid);
            }
        }
    }

    fn poly(&self, pts: &[(f32, f32)]) -> Option<ID2D1Geometry> {
        let key: Vec<f32> = pts.iter().flat_map(|p| [p.0, p.1]).collect();
        self.cached_geo(&key, || unsafe {
            let g = self.factory.CreatePathGeometry().ok()?;
            let sink = g.Open().ok()?;
            sink.BeginFigure(v2(pts[0].0, pts[0].1), D2D1_FIGURE_BEGIN_FILLED);
            for p in &pts[1..] {
                sink.AddLine(v2(p.0, p.1));
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close().ok()?;
            g.cast().ok()
        })
    }

    fn keycap(&self, r: D2D_RECT_F, label: &'static str, down: bool, u: f32) {
        let rad = u * 0.18;
        unsafe {
            if down {
                self.glow(r, rad, u);
                self.b.accent.SetStartPoint(v2(r.left, r.top));
                self.b.accent.SetEndPoint(v2(r.right, r.bottom));
                self.b.accent.SetOpacity(1.0);
                self.dc.FillRoundedRectangle(&rr(r, rad), &self.b.accent);
                self.b.white.SetOpacity(0.28);
                self.dc.FillRoundedRectangle(&rr(rect(r.left + 2.0, r.top + 2.0, r.right - r.left - 4.0, (r.bottom - r.top) * 0.38), rad * 0.8), &self.b.white);
                self.b.white.SetOpacity(0.75);
                self.dc.DrawRoundedRectangle(&rr(r, rad), &self.b.white, (u * 0.045).max(1.2), None);
                self.text(r, label, 1.0, true);
            } else {
                self.b.solid.SetColor(&col(0.055, 0.055, 0.08, 0.78));
                self.dc.FillRoundedRectangle(&rr(r, rad), &self.b.solid);
                self.b.white.SetOpacity(0.035);
                self.dc.FillRoundedRectangle(&rr(rect(r.left, r.top, r.right - r.left, (r.bottom - r.top) * 0.5), rad), &self.b.white);
                self.b.white.SetOpacity(0.16);
                self.dc.DrawRoundedRectangle(&rr(r, rad), &self.b.white, (u * 0.035).max(1.0), None);
                self.text(r, label, 0.82, false);
            }
        }
    }

    fn text(&self, r: D2D_RECT_F, label: &'static str, a: f32, _bold: bool) {
        if label.is_empty() {
            return;
        }
        unsafe { self.b.white.SetOpacity(a) };
        let brush: ID2D1Brush = self.b.white.clone().into();
        self.draw_label(&r, label, &brush);
    }

    fn draw_input(&mut self) {
        let u = unit(self.out_h);
        let g = (u * 0.16).round();
        let pad = (u * 0.5).round();
        let kb_w = 5.5 * u + 4.0 * g;
        let kb_h = 4.0 * u + 3.0 * g;
        let mw = (2.55 * u).round();
        let gap = (u * 0.9).round();
        let pw = pad * 2.0 + kb_w + gap + mw;
        let ph = pad * 2.0 + kb_h;
        let (px, py) = place(&self.cfg.input_pos, pw, ph + u * 0.3, self.out_w, self.out_h);
        let py = py + u * 0.3;
        let c = u * 0.45;
        let t = u * 0.28;
        let xm = px + pad + kb_w + gap * 0.5;
        unsafe {
            let frame = [
                (px + c, py),
                (xm - t, py),
                (xm, py - t),
                (px + pw - c, py - t),
                (px + pw, py - t + c),
                (px + pw, py + ph - c),
                (px + pw - c * 1.6, py + ph),
                (px + c * 1.6, py + ph),
                (px, py + ph - c * 1.6),
                (px, py + c),
            ];
            if let Some(geo) = self.poly(&frame) {
                self.b.solid.SetColor(&col(0.025, 0.02, 0.05, 0.30));
                self.dc.FillGeometry(&geo, &self.b.solid, None);
                self.b.accent.SetStartPoint(v2(px, py));
                self.b.accent.SetEndPoint(v2(px + pw, py + ph));
                self.b.accent.SetOpacity(0.10);
                self.dc.DrawGeometry(&geo, &self.b.accent, u * 0.22, None);
                self.b.accent.SetOpacity(0.45);
                self.dc.DrawGeometry(&geo, &self.b.accent, (u * 0.05).max(1.5), None);
            }
            self.b.accent.SetOpacity(0.9);
            let lw = (u * 0.07).max(2.0);
            self.dc.DrawLine(v2(px + c + u * 2.0, py), v2(px + c + u * 3.4, py), &self.b.accent, lw, None);
            self.dc.DrawLine(v2(xm + u * 0.6, py - t), v2(xm + u * 1.8, py - t), &self.b.accent, lw, None);
            self.dc.DrawLine(v2(px, py + ph * 0.35), v2(px, py + ph * 0.62), &self.b.accent, lw, None);
            self.dc.DrawLine(v2(px + pw, py + ph * 0.45), v2(px + pw, py + ph * 0.72), &self.b.accent, lw, None);
            self.dc.DrawLine(v2(px + pw * 0.55, py + ph), v2(px + pw * 0.8, py + ph), &self.b.accent, lw, None);
            let sw = u * 0.28;
            let sh = u * 0.2;
            for k in 0..4 {
                let a = (0.95 - k as f32 * 0.18).max(0.3);
                self.b.accent.SetOpacity(a);
                let x0 = px + c * 0.4 + k as f32 * (sw + u * 0.1);
                if let Some(s) = self.poly(&[(x0 + sh, py - sh - u * 0.08), (x0 + sh + sw, py - sh - u * 0.08), (x0 + sw, py - u * 0.08), (x0, py - u * 0.08)]) {
                    self.dc.FillGeometry(&s, &self.b.accent, None);
                }
                let x1 = px + pw - c * 0.4 - (k as f32 + 1.0) * (sw + u * 0.1);
                let y1 = py + ph + u * 0.08;
                if let Some(s) = self.poly(&[(x1 + sh, y1), (x1 + sh + sw, y1), (x1 + sw, y1 + sh), (x1, y1 + sh)]) {
                    self.dc.FillGeometry(&s, &self.b.accent, None);
                }
            }
            self.b.accent.SetOpacity(1.0);
            self.b.accent.SetOpacity(0.28);
            self.dc.DrawLine(v2(xm, py + pad * 0.6), v2(xm, py + ph - pad * 0.6), &self.b.accent, 1.2, None);
            self.b.accent.SetOpacity(1.0);
        }
        let mut bit = 0;
        for (ri, row) in ROWS.iter().enumerate() {
            let mut x = px + pad;
            let y = py + pad + ri as f32 * (u + g);
            for (label, _, wu) in row.iter() {
                let kw = if *wu == 0.0 { px + pad + kb_w - x } else { wu * u };
                let r = rect(x, y, kw, u);
                let down = self.keys & (1 << bit) != 0;
                self.keycap(r, label, down, u);
                if *wu == 0.0 {
                    unsafe {
                        self.b.accent.SetStartPoint(v2(r.left, r.bottom));
                        self.b.accent.SetEndPoint(v2(r.right, r.bottom));
                        self.b.accent.SetOpacity(if down { 1.0 } else { 0.55 });
                        self.dc.DrawLine(v2(r.left + u * 0.3, r.bottom - 1.0), v2(r.right - u * 0.3, r.bottom - 1.0), &self.b.accent, (u * 0.06).max(1.5), None);
                        self.b.accent.SetOpacity(1.0);
                    }
                }
                x += kw + g;
                bit += 1;
            }
        }
        let down = |i: usize| self.keys & (1 << (bit + i)) != 0;
        let d = [down(0), down(1), down(2), down(3), down(4)];
        self.draw_mouse(xm + gap * 0.5, py + pad - u * 0.1, mw, kb_h + u * 0.2, u, g, d);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_mouse(&mut self, mx: f32, my: f32, mw: f32, mh: f32, u: f32, g: f32, down: [bool; 5]) {
        let _ = g;
        let cx = mx + mw / 2.0;
        let bh = mh * 0.40;
        unsafe {
            let body = D2D1_ROUNDED_RECT { rect: rect(mx, my, mw, mh), radiusX: mw * 0.48, radiusY: mw * 0.62 };
            self.b.solid.SetColor(&col(0.05, 0.045, 0.075, 0.85));
            self.dc.FillRoundedRectangle(&body, &self.b.solid);
            self.b.white.SetOpacity(0.04);
            self.dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(mx + mw * 0.08, my + 2.0, mw * 0.84, mh * 0.5), radiusX: mw * 0.4, radiusY: mw * 0.5 }, &self.b.white);
            for (i, x0, x1) in [(0usize, mx, cx - u * 0.05), (1, cx + u * 0.05, mx + mw)] {
                self.dc.PushAxisAlignedClip(&rect(x0, my, x1 - x0, bh), D2D1_ANTIALIAS_MODE_ALIASED);
                if down[i] {
                    self.glow(body.rect, mw * 0.48, u);
                    self.b.accent.SetStartPoint(v2(x0, my));
                    self.b.accent.SetEndPoint(v2(x1, my + bh));
                    self.dc.FillRoundedRectangle(&body, &self.b.accent);
                    self.b.white.SetOpacity(0.25);
                    self.dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(x0 + 3.0, my + 3.0, (x1 - x0) - 6.0, bh * 0.4), radiusX: mw * 0.3, radiusY: mw * 0.3 }, &self.b.white);
                }
                self.dc.PopAxisAlignedClip();
            }
            self.b.accent.SetStartPoint(v2(mx, my));
            self.b.accent.SetEndPoint(v2(mx + mw, my + mh));
            self.b.accent.SetOpacity(0.7);
            self.dc.DrawRoundedRectangle(&body, &self.b.accent, (u * 0.05).max(1.5), None);
            self.b.white.SetOpacity(0.22);
            let curve = self.cached_geo(&[-1.0, mx, my, mw, bh, u], || {
                let geo = self.factory.CreatePathGeometry().ok()?;
                let sink = geo.Open().ok()?;
                sink.BeginFigure(v2(mx + 2.0, my + bh), D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: v2(mx + mw * 0.3, my + bh + u * 0.18), point2: v2(mx + mw * 0.7, my + bh + u * 0.18), point3: v2(mx + mw - 2.0, my + bh) });
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                sink.Close().ok()?;
                geo.cast().ok()
            });
            if let Some(geo) = curve {
                self.dc.DrawGeometry(&geo, &self.b.white, 1.5, None);
            }
            self.dc.DrawLine(v2(cx, my + 2.0), v2(cx, my + bh + u * 0.12), &self.b.white, 1.2, None);

            let wr = rect(cx - u * 0.17, my + bh * 0.16, u * 0.34, bh * 0.62);
            self.b.solid.SetColor(&col(0.02, 0.02, 0.035, 1.0));
            self.dc.FillRoundedRectangle(&rr(grow(wr, u * 0.08), u * 0.24), &self.b.solid);
            let lit = if down[2] { 2 } else if self.wheel.0 > 0 { 1 } else if self.wheel.0 < 0 { -1 } else { 0 };
            if lit != 0 {
                self.glow(wr, u * 0.17, u * 0.7);
                let half = (wr.bottom - wr.top) / 2.0;
                let l = match lit {
                    1 => rect(wr.left, wr.top, wr.right - wr.left, half),
                    -1 => rect(wr.left, wr.top + half, wr.right - wr.left, half),
                    _ => wr,
                };
                self.dc.PushAxisAlignedClip(&l, D2D1_ANTIALIAS_MODE_ALIASED);
                self.b.accent.SetOpacity(1.0);
                self.b.accent.SetStartPoint(v2(wr.left, wr.top));
                self.b.accent.SetEndPoint(v2(wr.right, wr.bottom));
                self.dc.FillRoundedRectangle(&rr(wr, u * 0.17), &self.b.accent);
                self.dc.PopAxisAlignedClip();
            }
            self.b.white.SetOpacity(0.25);
            self.dc.DrawRoundedRectangle(&rr(wr, u * 0.17), &self.b.white, 1.0, None);
            self.b.white.SetOpacity(if lit != 0 { 0.7 } else { 0.3 });
            for k in 0..4 {
                let yy = wr.top + (wr.bottom - wr.top) * (0.24 + k as f32 * 0.17);
                self.dc.DrawLine(v2(wr.left + u * 0.08, yy), v2(wr.right - u * 0.08, yy), &self.b.white, 1.0, None);
            }

            for (k, i) in [(0.0f32, 4usize), (1.0, 3)] {
                let sr = rect(mx - u * 0.1, my + mh * 0.46 + k * (u * 0.62), u * 0.2, u * 0.5);
                if down[i] {
                    self.glow(sr, u * 0.1, u * 0.8);
                    self.b.accent.SetStartPoint(v2(sr.left, sr.top));
                    self.b.accent.SetEndPoint(v2(sr.right, sr.bottom));
                    self.dc.FillRoundedRectangle(&rr(sr, u * 0.1), &self.b.accent);
                } else {
                    self.b.solid.SetColor(&col(0.08, 0.075, 0.11, 0.95));
                    self.dc.FillRoundedRectangle(&rr(sr, u * 0.1), &self.b.solid);
                    self.b.accent.SetOpacity(0.45);
                    self.dc.DrawRoundedRectangle(&rr(sr, u * 0.1), &self.b.accent, 1.0, None);
                    self.b.accent.SetOpacity(1.0);
                }
            }

            let c = v2(cx, my + bh + (mh - bh) * 0.5);
            let rad = (mw * 0.33).min((mh - bh) * 0.38);
            self.b.solid.SetColor(&col(0.0, 0.0, 0.0, 0.35));
            self.dc.FillEllipse(&D2D1_ELLIPSE { point: c, radiusX: rad, radiusY: rad }, &self.b.solid);
            self.b.accent.SetStartPoint(v2(c.X - rad, c.Y - rad));
            self.b.accent.SetEndPoint(v2(c.X + rad, c.Y + rad));
            self.b.accent.SetOpacity(0.18);
            self.dc.DrawEllipse(&D2D1_ELLIPSE { point: c, radiusX: rad, radiusY: rad }, &self.b.accent, u * 0.16, None);
            self.b.accent.SetOpacity(0.85);
            self.dc.DrawEllipse(&D2D1_ELLIPSE { point: c, radiusX: rad, radiusY: rad }, &self.b.accent, (u * 0.05).max(1.5), None);
            for (dx, dy) in [(0.0f32, -1.0f32), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)] {
                self.dc.DrawLine(v2(c.X + dx * rad * 0.72, c.Y + dy * rad * 0.72), v2(c.X + dx * rad * 1.14, c.Y + dy * rad * 1.14), &self.b.accent, (u * 0.05).max(1.5), None);
            }
            self.b.accent.SetOpacity(1.0);
            self.dot_at = Some((c, rad, u, 1));
        }
    }

    fn dot_params(&mut self) -> [f32; 28] {
        let mut p = [0.0f32; 28];
        let Some((c, rad, u, style)) = self.dot_at else { return p };
        let (vx, vy) = self.vel;
        let speed = (vx * vx + vy * vy).sqrt();
        let k = (speed / 40.0).sqrt().min(1.0);
        let (nx, ny) = if speed > 0.0 { (vx / speed, vy / speed) } else { (0.0, 0.0) };
        let f = if style == 1 { 0.7 } else { 0.75 };
        let dot = (c.X + nx * rad * f * k, c.Y + ny * rad * f * k);
        if style == 1 && self.frame.is_multiple_of(2) {
            if speed > 0.0 {
                self.trail.push_back(dot);
                while self.trail.len() > 8 {
                    self.trail.pop_front();
                }
            } else {
                self.trail.pop_front();
            }
        }
        let n = if style == 1 { self.trail.len().min(8) } else { 0 };
        p[..12].copy_from_slice(&[c.X, c.Y, dot.0, dot.1, u, style as f32, k, n as f32, self.out_w, self.out_h, rad + u * 0.5, 0.0]);
        for (i, t) in self.trail.iter().take(8).enumerate() {
            p[12 + i * 2] = t.0;
            p[13 + i * 2] = t.1;
        }
        p
    }

    pub fn params(&self) -> [f32; 44] {
        let mut a = [0.0f32; 44];
        a[..16].copy_from_slice(&self.tiles);
        a[16..].copy_from_slice(&self.dot);
        a
    }

    fn cam_frame(&self, dest: D2D_RECT_F, shape: &D2D1_ROUNDED_RECT, circle: bool) {
        let s = (self.out_h * 0.0032).max(2.0);
        let (w, h) = (dest.right - dest.left, dest.bottom - dest.top);
        unsafe {
            self.b.accent.SetStartPoint(v2(dest.left, dest.top));
            self.b.accent.SetEndPoint(v2(dest.right, dest.bottom));
            match self.cfg.cam_style {
                2 => {
                    self.b.accent.SetOpacity(0.35);
                    self.dc.DrawRoundedRectangle(shape, &self.b.accent, s * 0.6, None);
                    self.b.accent.SetOpacity(1.0);
                    let l = h.min(w) * 0.18;
                    let e = s * 2.5;
                    if circle {
                        let c = v2(dest.left + w / 2.0, dest.top + h / 2.0);
                        let r = w / 2.0 + e;
                        self.b.accent.SetOpacity(0.8);
                        self.dc.DrawEllipse(&D2D1_ELLIPSE { point: c, radiusX: r, radiusY: r }, &self.b.accent, s * 0.8, None);
                        self.b.accent.SetOpacity(1.0);
                        for (dx, dy) in [(0.0f32, -1.0f32), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)] {
                            self.dc.DrawLine(v2(c.X + dx * r, c.Y + dy * r), v2(c.X + dx * (r + l * 0.45), c.Y + dy * (r + l * 0.45)), &self.b.accent, s * 1.3, None);
                        }
                    } else {
                        let (x0, y0, x1, y1) = (dest.left - e, dest.top - e, dest.right + e, dest.bottom + e);
                        for (cx, cy, sx, sy) in [(x0, y0, 1.0f32, 1.0f32), (x1, y0, -1.0, 1.0), (x0, y1, 1.0, -1.0), (x1, y1, -1.0, -1.0)] {
                            self.dc.DrawLine(v2(cx, cy), v2(cx + sx * l, cy), &self.b.accent, s * 1.3, None);
                            self.dc.DrawLine(v2(cx, cy), v2(cx, cy + sy * l), &self.b.accent, s * 1.3, None);
                        }
                        let sw = h * 0.05;
                        for k in 0..3 {
                            self.b.accent.SetOpacity(0.9 - k as f32 * 0.25);
                            let xk = x1 - l - (k as f32 + 1.0) * sw * 1.6;
                            if let Some(g) = self.poly(&[(xk + sw * 0.6, y0 - sw * 1.2), (xk + sw * 1.6, y0 - sw * 1.2), (xk + sw, y0 - sw * 0.2), (xk, y0 - sw * 0.2)]) {
                                self.dc.FillGeometry(&g, &self.b.accent, None);
                            }
                        }
                    }
                    self.b.accent.SetOpacity(1.0);
                }
                3 => {
                    self.b.white.SetOpacity(0.85);
                    if circle {
                        self.dc.DrawEllipse(&D2D1_ELLIPSE { point: v2(dest.left + w / 2.0, dest.top + h / 2.0), radiusX: w / 2.0, radiusY: h / 2.0 }, &self.b.white, s * 0.9, None);
                    } else {
                        self.dc.DrawRoundedRectangle(shape, &self.b.white, s * 0.9, None);
                    }
                }
                _ => {
                    self.b.accent.SetOpacity(0.25);
                    self.dc.DrawRoundedRectangle(shape, &self.b.accent, s * 3.5, None);
                    self.b.accent.SetOpacity(0.95);
                    self.dc.DrawRoundedRectangle(shape, &self.b.accent, s, None);
                    self.b.accent.SetOpacity(1.0);
                }
            }
        }
    }

    fn bit_of(label: &str) -> usize {
        ROWS.iter().flat_map(|r| r.iter()).position(|k| k.0 == label).unwrap_or(0)
    }
    fn nkeys() -> usize {
        ROWS.iter().map(|r| r.len()).sum()
    }
    fn is_down(&self, label: &str) -> bool {
        self.keys & (1 << Self::bit_of(label)) != 0
    }
    fn mouse_down(&self) -> [bool; 5] {
        let n = Self::nkeys();
        [0, 1, 2, 3, 4].map(|i| self.keys & (1 << (n + i)) != 0)
    }

    fn key_glass(&self, r: D2D_RECT_F, label: &'static str, down: bool, u: f32) {
        let rad = (r.bottom - r.top) * 0.42;
        unsafe {
            if down {
                for (e, a) in [(0.3f32, 0.06f32), (0.18, 0.12)] {
                    self.b.solid.SetColor(&col(0.75, 0.55, 1.0, a));
                    self.dc.FillRoundedRectangle(&rr(grow(r, u * e), rad + u * e), &self.b.solid);
                }
                self.b.white.SetOpacity(0.95);
                self.dc.FillRoundedRectangle(&rr(r, rad), &self.b.white);
                self.b.solid.SetColor(&col(0.42, 0.25, 0.85, 1.0));
                let brush: ID2D1Brush = self.b.solid.clone().into();
                self.draw_label(&r, label, &brush);
            } else {
                self.b.white.SetOpacity(0.10);
                self.dc.FillRoundedRectangle(&rr(r, rad), &self.b.white);
                self.b.white.SetOpacity(0.22);
                self.dc.DrawRoundedRectangle(&rr(r, rad), &self.b.white, 1.0, None);
                self.text(r, label, 0.85, false);
            }
        }
    }

    fn draw_input_glass(&mut self) {
        let u = unit(self.out_h) * 0.92;
        let g = (u * 0.18).round();
        let pad = (u * 0.5).round();
        let rows: [(&[(&str, f32)], f32); 4] = [
            (&[("Tab", 1.4), ("Q", 1.0), ("W", 1.0), ("E", 1.0), ("R", 1.0)], 0.0),
            (&[("Shift", 1.4), ("A", 1.0), ("S", 1.0), ("D", 1.0), ("F", 1.0)], 0.3),
            (&[("Strg", 1.4), ("X", 1.0), ("C", 1.0), ("V", 1.0), ("B", 1.0)], 0.6),
            (&[("Alt", 1.4), ("Leertaste", 4.0)], 0.6),
        ];
        let kb_w = (1.4 + 4.0) * u + 4.0 * g + 0.6 * u;
        let kb_h = 4.0 * u + 3.0 * g;
        let mw = (1.9 * u).round();
        let pw = pad * 2.0 + kb_w + u * 0.7 + mw;
        let ph = pad * 2.0 + kb_h;
        let (px, py) = place(&self.cfg.input_pos, pw, ph, self.out_w, self.out_h);
        unsafe {
            let panel = rect(px, py, pw, ph);
            self.b.solid.SetColor(&col(0.06, 0.05, 0.1, 0.5));
            self.dc.FillRoundedRectangle(&rr(panel, u * 0.75), &self.b.solid);
            self.b.white.SetOpacity(0.05);
            self.dc.FillRoundedRectangle(&rr(rect(px, py, pw, ph * 0.45), u * 0.75), &self.b.white);
            self.b.white.SetOpacity(0.14);
            self.dc.DrawRoundedRectangle(&rr(panel, u * 0.75), &self.b.white, 1.2, None);
        }
        for (ri, (row, off)) in rows.iter().enumerate() {
            let mut x = px + pad + off * u;
            let y = py + pad + ri as f32 * (u + g);
            for (label, wu) in row.iter() {
                let kw = if *label == "Leertaste" { px + pad + kb_w - x } else { wu * u };
                self.key_glass(rect(x, y, kw, u), label, self.is_down(label), u);
                x += kw + g;
            }
        }
        let d = self.mouse_down();
        self.draw_mouse_simple(px + pad + kb_w + u * 0.7, py + pad, mw, kb_h, u, d, 2);
    }

    fn key_stream(&self, r: D2D_RECT_F, label: &'static str, down: bool, u: f32) {
        let rad = u * 0.14;
        let depth = (u * 0.12).round().max(2.0);
        unsafe {
            self.b.solid.SetColor(&col(0.0, 0.0, 0.0, 0.35));
            self.dc.FillRoundedRectangle(&rr(rect(r.left + 1.0, r.top + depth + 2.0, r.right - r.left, r.bottom - r.top), rad), &self.b.solid);
            let top = if down { rect(r.left, r.top + depth, r.right - r.left, r.bottom - r.top - depth) } else { rect(r.left, r.top, r.right - r.left, r.bottom - r.top - depth) };
            self.b.solid.SetColor(&col(0.04, 0.035, 0.07, 0.95));
            self.dc.FillRoundedRectangle(&rr(r, rad), &self.b.solid);
            if down {
                self.glow(top, rad, u);
                self.b.accent.SetStartPoint(v2(top.left, top.top));
                self.b.accent.SetEndPoint(v2(top.right, top.bottom));
                self.b.accent.SetOpacity(1.0);
                self.dc.FillRoundedRectangle(&rr(top, rad), &self.b.accent);
                self.text(top, label, 1.0, true);
            } else {
                self.b.face.SetStartPoint(v2(top.left, top.top));
                self.b.face.SetEndPoint(v2(top.left, top.bottom));
                self.dc.FillRoundedRectangle(&rr(top, rad), &self.b.face);
                self.b.white.SetOpacity(0.1);
                self.dc.DrawLine(v2(top.left + rad, top.top + 1.5), v2(top.right - rad, top.top + 1.5), &self.b.white, 1.0, None);
                self.text(top, label, 0.85, false);
            }
        }
    }

    fn draw_input_stream(&mut self) {
        let u = unit(self.out_h) * 0.9;
        let g = (u * 0.16).round();
        let rows: [&[(&str, f32)]; 3] = [
            &[("Tab", 1.3), ("Q", 1.0), ("W", 1.0), ("E", 1.0), ("R", 1.0), ("X", 1.0), ("C", 1.0)],
            &[("Shift", 1.3), ("A", 1.0), ("S", 1.0), ("D", 1.0), ("F", 1.0), ("V", 1.0), ("B", 1.0)],
            &[("Strg", 1.3), ("Alt", 1.3), ("Leertaste", 0.0)],
        ];
        let kb_w = 7.3 * u + 6.0 * g;
        let kb_h = 3.0 * u + 2.0 * g;
        let mw = (1.7 * u).round();
        let pw = kb_w + u * 0.6 + mw;
        let (px, py) = place(&self.cfg.input_pos, pw, kb_h + u * 0.2, self.out_w, self.out_h);
        for (ri, row) in rows.iter().enumerate() {
            let mut x = px;
            let y = py + ri as f32 * (u + g);
            for (label, wu) in row.iter() {
                let kw = if *wu == 0.0 { px + kb_w - x } else { wu * u };
                self.key_stream(rect(x, y, kw, u), label, self.is_down(label), u);
                x += kw + g;
            }
        }
        let d = self.mouse_down();
        self.draw_mouse_simple(px + kb_w + u * 0.6, py, mw, kb_h, u, d, 3);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_mouse_simple(&mut self, mx: f32, my: f32, mw: f32, mh: f32, u: f32, down: [bool; 5], style: u32) {
        let cx = mx + mw / 2.0;
        let bh = mh * 0.42;
        let body = D2D1_ROUNDED_RECT { rect: rect(mx, my, mw, mh), radiusX: mw * 0.5, radiusY: mw * 0.55 };
        unsafe {
            if style == 2 {
                self.b.white.SetOpacity(0.10);
                self.dc.FillRoundedRectangle(&body, &self.b.white);
            } else {
                self.b.solid.SetColor(&col(0.0, 0.0, 0.0, 0.35));
                self.dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(mx + 1.0, my + 4.0, mw, mh), radiusX: mw * 0.5, radiusY: mw * 0.55 }, &self.b.solid);
                self.b.face.SetStartPoint(v2(mx, my));
                self.b.face.SetEndPoint(v2(mx, my + mh));
                self.dc.FillRoundedRectangle(&body, &self.b.face);
            }
            for (i, x0, x1) in [(0usize, mx, cx - 1.0), (1, cx + 1.0, mx + mw)] {
                if !down[i] {
                    continue;
                }
                self.dc.PushAxisAlignedClip(&rect(x0, my, x1 - x0, bh), D2D1_ANTIALIAS_MODE_ALIASED);
                if style == 2 {
                    self.b.white.SetOpacity(0.95);
                    self.dc.FillRoundedRectangle(&body, &self.b.white);
                } else {
                    self.b.accent.SetStartPoint(v2(x0, my));
                    self.b.accent.SetEndPoint(v2(x1, my + bh));
                    self.b.accent.SetOpacity(1.0);
                    self.dc.FillRoundedRectangle(&body, &self.b.accent);
                }
                self.dc.PopAxisAlignedClip();
            }
            for (k, i) in [(0.0f32, 4usize), (1.0, 3)] {
                let sr = rect(mx - u * 0.09, my + mh * 0.5 + k * (u * 0.5), u * 0.18, u * 0.4);
                if down[i] {
                    self.b.accent.SetStartPoint(v2(sr.left, sr.top));
                    self.b.accent.SetEndPoint(v2(sr.right, sr.bottom));
                    self.dc.FillRoundedRectangle(&rr(sr, u * 0.09), &self.b.accent);
                } else {
                    self.b.white.SetOpacity(0.2);
                    self.dc.FillRoundedRectangle(&rr(sr, u * 0.09), &self.b.white);
                }
            }
            self.b.white.SetOpacity(if style == 2 { 0.3 } else { 0.14 });
            self.dc.DrawRoundedRectangle(&body, &self.b.white, 1.2, None);
            self.dc.DrawLine(v2(mx + 2.0, my + bh), v2(mx + mw - 2.0, my + bh), &self.b.white, 1.2, None);
            self.dc.DrawLine(v2(cx, my + 2.0), v2(cx, my + bh), &self.b.white, 1.2, None);
            let wr = rect(cx - u * 0.13, my + bh * 0.2, u * 0.26, bh * 0.55);
            if down[2] || self.wheel.0 != 0 {
                self.b.accent.SetStartPoint(v2(wr.left, wr.top));
                self.b.accent.SetEndPoint(v2(wr.right, wr.bottom));
                self.b.accent.SetOpacity(1.0);
                self.dc.FillRoundedRectangle(&rr(wr, u * 0.13), &self.b.accent);
            } else {
                self.b.solid.SetColor(&col(0.03, 0.03, 0.05, 0.9));
                self.dc.FillRoundedRectangle(&rr(wr, u * 0.13), &self.b.solid);
            }
            let c = v2(cx, my + bh + (mh - bh) * 0.5);
            let rad = (mw * 0.3).min((mh - bh) * 0.35);
            self.b.white.SetOpacity(0.18);
            self.dc.DrawEllipse(&D2D1_ELLIPSE { point: c, radiusX: rad, radiusY: rad }, &self.b.white, 1.0, None);
            self.dot_at = Some((c, rad, u, style));
        }
    }
}
