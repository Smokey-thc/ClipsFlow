use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use windows::core::HSTRING;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};

fn decode_frame(factory: &IWICImagingFactory, decoder: &IWICBitmapDecoder, max: u32) -> windows::core::Result<ColorImage> {
    unsafe {
        let frame = decoder.GetFrame(0)?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h)?;
        let source: IWICBitmapSource = if w > max || h > max {
            let k = max as f32 / w.max(h) as f32;
            let (nw, nh) = (((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1));
            let s = factory.CreateBitmapScaler()?;
            s.Initialize(&frame, nw, nh, WICBitmapInterpolationModeFant)?;
            w = nw;
            h = nh;
            s.into()
        } else {
            frame.into()
        };
        let conv = factory.CreateFormatConverter()?;
        conv.Initialize(&source, &GUID_WICPixelFormat32bppRGBA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let mut buf = vec![0u8; (w * h * 4) as usize];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut buf)?;
        Ok(ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &buf))
    }
}

fn factory() -> windows::core::Result<IWICImagingFactory> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
    }
}

pub fn load_file(path: &Path, max: u32) -> Option<ColorImage> {
    unsafe {
        let f = factory().ok()?;
        let d = f.CreateDecoderFromFilename(&HSTRING::from(path.as_os_str()), None, windows::Win32::Foundation::GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
        decode_frame(&f, &d, max).ok()
    }
}

pub fn load_bytes(bytes: &[u8], max: u32) -> Option<ColorImage> {
    unsafe {
        let f = factory().ok()?;
        let stream = f.CreateStream().ok()?;
        stream.InitializeFromMemory(bytes).ok()?;
        let d = f.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        decode_frame(&f, &d, max).ok()
    }
}

pub fn save_png(path: &Path, img: &ColorImage) -> windows::core::Result<()> {
    use windows::Win32::System::Com::StructuredStorage::IPropertyBag2;
    unsafe {
        let f = factory()?;
        let stream = f.CreateStream()?;
        stream.InitializeFromFilename(&HSTRING::from(path.as_os_str()), windows::Win32::Foundation::GENERIC_WRITE.0)?;
        let enc = f.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        enc.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        let mut bag: Option<IPropertyBag2> = None;
        enc.CreateNewFrame(&mut frame, &mut bag)?;
        let frame = frame.unwrap();
        frame.Initialize(bag.as_ref())?;
        let (w, h) = (img.size[0] as u32, img.size[1] as u32);
        frame.SetSize(w, h)?;
        let mut fmt = GUID_WICPixelFormat32bppRGBA;
        frame.SetPixelFormat(&mut fmt)?;
        let bgra = fmt != GUID_WICPixelFormat32bppRGBA;
        let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| { let [r, g, b, a] = c.to_srgba_unmultiplied(); if bgra { [b, g, r, a] } else { [r, g, b, a] } }).collect();
        frame.WritePixels(h, w * 4, &bytes)?;
        frame.Commit()?;
        enc.Commit()?;
        Ok(())
    }
}

const THUMB_KEEP: std::time::Duration = std::time::Duration::from_secs(20);

pub struct Thumbs {
    tex: HashMap<PathBuf, (Option<TextureHandle>, std::time::Instant)>,
    tx: mpsc::Sender<PathBuf>,
    rx: mpsc::Receiver<(PathBuf, Option<ColorImage>)>,
    swept: std::time::Instant,
}

impl Thumbs {
    pub fn new(ctx: &egui::Context) -> Self {
        let (tx, req_rx) = mpsc::channel::<PathBuf>();
        let (res_tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name("vorschau".into())
            .spawn(move || {
                while let Ok(p) = req_rx.recv() {
                    let img = load_file(&p, 640);
                    if res_tx.send((p, img)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            })
            .ok();
        Self { tex: HashMap::new(), tx, rx, swept: std::time::Instant::now() }
    }

    pub fn get(&mut self, ctx: &egui::Context, path: &Path) -> Option<TextureHandle> {
        let now = std::time::Instant::now();
        while let Ok((p, img)) = self.rx.try_recv() {
            let t = img.map(|i| ctx.load_texture(p.to_string_lossy(), i, TextureOptions::LINEAR));
            self.tex.insert(p, (t, now));
        }
        self.sweep();
        match self.tex.get_mut(path) {
            Some((t, used)) => {
                *used = now;
                t.clone()
            }
            None => {
                self.tex.insert(path.to_path_buf(), (None, now));
                let _ = self.tx.send(path.to_path_buf());
                None
            }
        }
    }

    pub fn sweep(&mut self) {
        let now = std::time::Instant::now();
        if now.duration_since(self.swept) > std::time::Duration::from_secs(5) {
            self.swept = now;
            self.tex.retain(|_, (t, used)| t.is_none() || now.duration_since(*used) < THUMB_KEEP);
        }
    }

    pub fn clear(&mut self) {
        self.tex.clear();
    }

    pub fn forget(&mut self, path: &Path) {
        self.tex.remove(path);
    }
}
