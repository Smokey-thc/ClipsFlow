use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use windows::core::{Interface, Result};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_RATIONAL, DXGI_SAMPLE_DESC};

use super::gpu::Gpu;
use super::Log;

fn pool_size(bframes: bool) -> usize {
    std::env::var("LC_POOL").ok().and_then(|v| v.parse().ok()).unwrap_or(if bframes { 8 } else { 6 }).clamp(3, 16)
}

pub struct Converter {
    vdev: ID3D11VideoDevice,
    vctx: ID3D11VideoContext,
    fps: u32,
    out_w: u32,
    out_h: u32,
    vp: Option<((u32, u32), ID3D11VideoProcessorEnumerator, ID3D11VideoProcessor)>,
    pool: Vec<(ID3D11Texture2D, Option<ID3D11VideoProcessorOutputView>, Arc<AtomicBool>)>,
    next: usize,
    frame_no: u32,
    gpu: Gpu,
    shader: Option<super::shader::Shader>,
    rts: Vec<Option<(ID3D11RenderTargetView, ID3D11RenderTargetView)>>,
}

impl Converter {
    pub fn new(gpu: &Gpu, out_w: u32, out_h: u32, fps: u32, bframes: bool, log: &Log) -> Result<Self> {
        let n_pool = pool_size(bframes);
        let vdev: ID3D11VideoDevice = gpu.device.cast()?;
        let vctx: ID3D11VideoContext = gpu.ctx.cast()?;
        let mut pool = Vec::new();
        let mut bind = D3D11_BIND_RENDER_TARGET.0 as u32 | D3D11_BIND_VIDEO_ENCODER.0 as u32;
        for i in 0..n_pool {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: out_w,
                Height: out_h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: bind,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut tex = None;
            let r = unsafe { gpu.device.CreateTexture2D(&desc, None, Some(&mut tex)) };
            if r.is_err() && i == 0 && bind != D3D11_BIND_RENDER_TARGET.0 as u32 {
                log.line("Umrechnung: NV12 mit VIDEO_ENCODER-Flag nicht möglich, ohne weiter");
                bind = D3D11_BIND_RENDER_TARGET.0 as u32;
                let desc = D3D11_TEXTURE2D_DESC { BindFlags: bind, ..desc };
                unsafe { gpu.device.CreateTexture2D(&desc, None, Some(&mut tex))? };
            } else {
                r?;
            }
            pool.push((tex.unwrap(), None, Arc::new(AtomicBool::new(false))));
        }
        let shader = if std::env::var("LC_CONV_VP").is_ok() {
            None
        } else {
            match super::shader::Shader::new(gpu) {
                Ok(s) => Some(s),
                Err(e) => {
                    log.line(&format!("Umrechnung: eigener Shader geht nicht ({e}) – nehme Videoprozessor des Treibers"));
                    None
                }
            }
        };
        log.line(&format!("Umrechnung: {} NV12-Bilder {out_w}×{out_h} auf der GPU, {}", pool.len(), if shader.is_some() { "eigener Shader (BT.709)" } else { "Videoprozessor" }));
        Ok(Self { vdev, vctx, fps, out_w, out_h, vp: None, pool, next: 0, frame_no: 0, gpu: gpu.clone(), shader, rts: vec![None; n_pool] })
    }

    fn processor(&mut self, in_w: u32, in_h: u32, log: &Log) -> Result<()> {
        if matches!(&self.vp, Some((s, _, _)) if *s == (in_w, in_h)) {
            return Ok(());
        }
        let rate = DXGI_RATIONAL { Numerator: self.fps, Denominator: 1 };
        let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: in_w,
            InputHeight: in_h,
            OutputFrameRate: rate,
            OutputWidth: self.out_w,
            OutputHeight: self.out_h,
            Usage: if std::env::var("LC_VP_SPEED").is_ok() { D3D11_VIDEO_USAGE_OPTIMAL_SPEED } else { D3D11_VIDEO_USAGE_OPTIMAL_QUALITY },
        };
        unsafe {
            let en = self.vdev.CreateVideoProcessorEnumerator(&desc)?;
            let vp = self.vdev.CreateVideoProcessor(&en, 0)?;
            if let Ok(v1) = self.vctx.cast::<ID3D11VideoContext1>() {
                use windows::Win32::Graphics::Dxgi::Common::{DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709};
                v1.VideoProcessorSetStreamColorSpace1(&vp, 0, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
                v1.VideoProcessorSetOutputColorSpace1(&vp, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709);
            } else {
                log.line("Umrechnung: alte Farbraum-API (VideoContext1 fehlt)");
                self.vctx.VideoProcessorSetStreamColorSpace(&vp, 0, &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 });
                self.vctx.VideoProcessorSetOutputColorSpace(&vp, &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: (1 << 2) | (1 << 4) });
            }
            self.vctx.VideoProcessorSetStreamAutoProcessingMode(&vp, 0, false);
            self.vctx.VideoProcessorSetStreamFrameFormat(&vp, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
            let out = RECT { left: 0, top: 0, right: self.out_w as i32, bottom: self.out_h as i32 };
            self.vctx.VideoProcessorSetStreamDestRect(&vp, 0, true, Some(&out));
            self.vctx.VideoProcessorSetOutputTargetRect(&vp, true, Some(&out));
            for (_, v, _) in self.pool.iter_mut() {
                *v = None;
            }
            log.line(&format!("Umrechnung: Videoprozessor {in_w}×{in_h} -> {}×{}", self.out_w, self.out_h));
            self.vp = Some(((in_w, in_h), en, vp));
        }
        Ok(())
    }

    pub fn convert(&mut self, src: &ID3D11Texture2D, in_w: u32, in_h: u32, overlay: Option<super::shader::OvIn>, log: &Log) -> Result<Option<(ID3D11Texture2D, Arc<AtomicBool>)>> {
        let n = self.pool.len();
        let Some(slot) = (0..n).map(|i| (self.next + i) % n).find(|&i| !self.pool[i].2.load(Ordering::Acquire)) else {
            return Ok(None);
        };
        self.next = (slot + 1) % n;
        if let Some(sh) = &self.shader {
            if self.rts[slot].is_none() {
                self.rts[slot] = Some(super::shader::Shader::targets(&self.gpu, &self.pool[slot].0)?);
            }
            match sh.draw(&self.gpu, src, in_w, in_h, self.rts[slot].as_ref().unwrap(), self.out_w, self.out_h, overlay) {
                Ok(()) => {
                    self.pool[slot].2.store(true, Ordering::Release);
                    return Ok(Some((self.pool[slot].0.clone(), self.pool[slot].2.clone())));
                }
                Err(e) => {
                    log.line(&format!("Umrechnung: Shader-Fehler ({}) – wechsle auf Videoprozessor", super::hr(&e)));
                    self.shader = None;
                }
            }
        }
        self.processor(in_w, in_h, log)?;
        let (_, en, vp) = self.vp.as_ref().unwrap();
        unsafe {
            if self.pool[slot].1.is_none() {
                let od = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                    ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 } },
                };
                let mut v = None;
                self.vdev.CreateVideoProcessorOutputView(&self.pool[slot].0, en, &od, Some(&mut v))?;
                self.pool[slot].1 = v;
            }
            let id = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_VPIV { MipSlice: 0, ArraySlice: 0 } },
            };
            let mut iv = None;
            self.vdev.CreateVideoProcessorInputView(src, en, &id, Some(&mut iv))?;
            let src_rect = RECT { left: 0, top: 0, right: in_w as i32, bottom: in_h as i32 };
            self.vctx.VideoProcessorSetStreamSourceRect(vp, 0, true, Some(&src_rect));
            let stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: std::mem::ManuallyDrop::new(iv),
                ..Default::default()
            };
            let streams = [stream];
            let r = self.vctx.VideoProcessorBlt(vp, self.pool[slot].1.as_ref().unwrap(), self.frame_no, &streams);
            let [mut s] = streams;
            std::mem::ManuallyDrop::drop(&mut s.pInputSurface);
            r?;
        }
        self.frame_no = self.frame_no.wrapping_add(1);
        self.pool[slot].2.store(true, Ordering::Release);
        Ok(Some((self.pool[slot].0.clone(), self.pool[slot].2.clone())))
    }
}
