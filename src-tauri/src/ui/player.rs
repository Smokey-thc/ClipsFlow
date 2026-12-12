use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use eframe::egui::{self, Color32, ColorImage};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{Interface, HSTRING};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
const EOS: u32 = MF_SOURCE_READERF_ENDOFSTREAM.0 as u32;
const MAX_W: u32 = 1280;

struct Shared {
    duration: f64,
    playing: AtomicBool,
    quit: AtomicBool,
    muted: AtomicBool,
    volume: AtomicU32,
    seek_gen: AtomicU64,
    seek_ms: AtomicU64,
    seeking: AtomicBool,
    base_ms: AtomicU64,
    played: AtomicU64,
    rate: AtomicU32,
    channels: AtomicU32,
    has_audio: AtomicBool,
    audio_eos: AtomicBool,
    wall: Mutex<(Instant, f64)>,
    audio: Mutex<VecDeque<f32>>,
    frame: Mutex<Option<(f64, ColorImage)>>,
    ctx: egui::Context,
    ended: AtomicBool,
    shown: AtomicU64,
    shown_ms: AtomicU64,
}

impl Shared {
    fn clock(&self) -> f64 {
        if self.seeking.load(Ordering::SeqCst) {
            return self.seek_ms.load(Ordering::SeqCst) as f64 / 1000.0;
        }
        if self.has_audio.load(Ordering::SeqCst) && !self.audio_eos_and_empty() {
            let rate = self.rate.load(Ordering::SeqCst).max(1) as f64;
            self.base_ms.load(Ordering::SeqCst) as f64 / 1000.0 + self.played.load(Ordering::SeqCst) as f64 / rate
        } else {
            let (t, base) = *self.wall.lock().unwrap();
            if self.playing.load(Ordering::SeqCst) {
                base + t.elapsed().as_secs_f64()
            } else {
                base
            }
        }
    }
    fn audio_eos_and_empty(&self) -> bool {
        self.audio_eos.load(Ordering::SeqCst) && self.audio.lock().unwrap().is_empty()
    }
    fn set_wall(&self, at: f64) {
        *self.wall.lock().unwrap() = (Instant::now(), at);
    }
}

pub struct Player {
    pub path: PathBuf,
    sh: Arc<Shared>,
    _stream: Option<cpal::Stream>,
    threads: Vec<std::thread::JoinHandle<()>>,
    pub tex: Option<egui::TextureHandle>,
}

fn mf_init() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    crate::native::encoder::mf_startup();
}

fn open_reader(path: &Path) -> windows::core::Result<IMFSourceReader> {
    unsafe {
        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 2)?;
        let attrs = attrs.unwrap();
        attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), &attrs)
    }
}

fn open_reader_hw(path: &Path) -> windows::core::Result<(IMFSourceReader, IMFDXGIDeviceManager)> {
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::*;
    unsafe {
        let mut dev: Option<ID3D11Device> = None;
        D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, None)?;
        let dev = dev.unwrap();
        if let Ok(mt) = dev.cast::<ID3D11Multithread>() {
            let _ = mt.SetMultithreadProtected(true);
        }
        let mut token = 0u32;
        let mut mgr: Option<IMFDXGIDeviceManager> = None;
        MFCreateDXGIDeviceManager(&mut token, &mut mgr)?;
        let mgr = mgr.unwrap();
        mgr.ResetDevice(&dev, token)?;
        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 3)?;
        let attrs = attrs.unwrap();
        attrs.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &mgr)?;
        attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        let r = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), &attrs)?;
        Ok((r, mgr))
    }
}

fn seek_reader(r: &IMFSourceReader, secs: f64) {
    unsafe {
        let v = PROPVARIANT::from((secs.max(0.0) * 10_000_000.0) as i64);
        let _ = r.SetCurrentPosition(&windows::core::GUID::zeroed(), &v);
    }
}

impl Player {
    pub fn open(path: &Path, duration: f64, ctx: &egui::Context) -> Self {
        let sh = Arc::new(Shared {
            duration,
            playing: AtomicBool::new(false),
            quit: AtomicBool::new(false),
            muted: AtomicBool::new(false),
            volume: AtomicU32::new(100),
            seek_gen: AtomicU64::new(0),
            seek_ms: AtomicU64::new(0),
            seeking: AtomicBool::new(true),
            base_ms: AtomicU64::new(0),
            played: AtomicU64::new(0),
            rate: AtomicU32::new(48_000),
            channels: AtomicU32::new(2),
            has_audio: AtomicBool::new(false),
            audio_eos: AtomicBool::new(false),
            wall: Mutex::new((Instant::now(), 0.0)),
            audio: Mutex::new(VecDeque::new()),
            frame: Mutex::new(None),
            ctx: ctx.clone(),
            ended: AtomicBool::new(false),
            shown: AtomicU64::new(0),
            shown_ms: AtomicU64::new(0),
        });
        let stream = (|| {
            let dev = cpal::default_host().default_output_device()?;
            let cfg = dev.default_output_config().ok()?;
            if cfg.sample_format() != cpal::SampleFormat::F32 {
                return None;
            }
            let cfg: cpal::StreamConfig = cfg.into();
            sh.rate.store(cfg.sample_rate.0, Ordering::SeqCst);
            sh.channels.store(cfg.channels as u32, Ordering::SeqCst);
            let s2 = sh.clone();
            let ch = cfg.channels as usize;
            let st = dev
                .build_output_stream(
                    &cfg,
                    move |out: &mut [f32], _| {
                        if !s2.playing.load(Ordering::Relaxed) || s2.seeking.load(Ordering::Relaxed) {
                            out.fill(0.0);
                            return;
                        }
                        let muted = s2.muted.load(Ordering::Relaxed);
                        let vol = s2.volume.load(Ordering::Relaxed) as f32 / 100.0;
                        let mut q = s2.audio.lock().unwrap();
                        let n = out.len().min(q.len()) / ch * ch;
                        for (o, v) in out.iter_mut().zip(q.drain(..n)) {
                            *o = if muted { 0.0 } else { v * vol * vol };
                        }
                        out[n..].fill(0.0);
                        s2.played.fetch_add((n / ch) as u64, Ordering::Relaxed);
                    },
                    |_| {},
                    None,
                )
                .ok()?;
            st.play().ok()?;
            Some(st)
        })();

        let mut threads = Vec::new();
        if stream.is_some() {
            let (s, p) = (sh.clone(), path.to_path_buf());
            threads.push(std::thread::spawn(move || audio_thread(s, p)));
        }
        let (s, p) = (sh.clone(), path.to_path_buf());
        threads.push(std::thread::spawn(move || video_thread(s, p)));
        Self { path: path.to_path_buf(), sh, _stream: stream, threads, tex: None }
    }

    pub fn playing(&self) -> bool {
        self.sh.playing.load(Ordering::SeqCst)
    }
    pub fn muted(&self) -> bool {
        self.sh.muted.load(Ordering::SeqCst)
    }
    pub fn set_muted(&self, m: bool) {
        self.sh.muted.store(m, Ordering::SeqCst);
    }
    pub fn set_volume(&self, v: u32) {
        self.sh.volume.store(v.min(100), Ordering::SeqCst);
    }
    pub fn position(&self) -> f64 {
        self.sh.clock().clamp(0.0, self.sh.duration.max(0.001))
    }

    pub fn play(&self) {
        let at = self.position();
        self.sh.set_wall(at);
        self.sh.ended.store(false, Ordering::SeqCst);
        self.sh.playing.store(true, Ordering::SeqCst);
        self.sh.ctx.request_repaint();
    }
    pub fn pause(&self) {
        let at = self.position();
        self.sh.playing.store(false, Ordering::SeqCst);
        self.sh.set_wall(at);
    }

    pub fn seek(&self, secs: f64) {
        let t = secs.clamp(0.0, self.sh.duration.max(0.0));
        let ms = (t * 1000.0) as u64;
        self.sh.seek_ms.store(ms, Ordering::SeqCst);
        self.sh.seeking.store(true, Ordering::SeqCst);
        self.sh.audio.lock().unwrap().clear();
        self.sh.audio_eos.store(false, Ordering::SeqCst);
        self.sh.base_ms.store(ms, Ordering::SeqCst);
        self.sh.played.store(0, Ordering::SeqCst);
        self.sh.set_wall(t);
        self.sh.ended.store(false, Ordering::SeqCst);
        self.sh.seek_gen.fetch_add(1, Ordering::SeqCst);
    }

    pub fn update(&mut self, ctx: &egui::Context) {
        if let Some((_, img)) = self.sh.frame.lock().unwrap().take() {
            match &mut self.tex {
                Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                None => self.tex = Some(ctx.load_texture("player", img, egui::TextureOptions::LINEAR)),
            }
        }
        if self.playing() || self.sh.seeking.load(Ordering::Relaxed) {
            ctx.request_repaint_after(Duration::from_millis(8));
        }
    }

    pub fn stats(&self) -> (u64, f64) {
        (self.sh.shown.load(Ordering::Relaxed), self.sh.shown_ms.load(Ordering::Relaxed) as f64 / 1000.0)
    }

    pub fn ended(&self) -> bool {
        self.sh.ended.load(Ordering::SeqCst)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.sh.quit.store(true, Ordering::SeqCst);
        self.sh.playing.store(false, Ordering::SeqCst);
        for t in self.threads.drain(..) {
            std::thread::spawn(move || {
                let _ = t.join();
            });
        }
    }
}

fn audio_thread(sh: Arc<Shared>, path: PathBuf) {
    mf_init();
    let r = (|| unsafe {
        let r = open_reader(&path).ok()?;
        r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false).ok()?;
        r.SetStreamSelection(AUDIO, true).ok()?;
        let t = MFCreateMediaType().ok()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio).ok()?;
        t.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float).ok()?;
        t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, sh.rate.load(Ordering::SeqCst)).ok()?;
        t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, sh.channels.load(Ordering::SeqCst)).ok()?;
        t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 32).ok()?;
        r.SetCurrentMediaType(AUDIO, None, &t).ok()?;
        Some(r)
    })();
    let Some(r) = r else { return };
    sh.has_audio.store(true, Ordering::SeqCst);
    let ahead = |sh: &Shared| sh.rate.load(Ordering::SeqCst) as usize * sh.channels.load(Ordering::SeqCst) as usize / 2;
    let mut gen = u64::MAX;
    let mut eos = false;
    while !sh.quit.load(Ordering::SeqCst) {
        let g = sh.seek_gen.load(Ordering::SeqCst);
        if g != gen {
            gen = g;
            let t = sh.seek_ms.load(Ordering::SeqCst) as f64 / 1000.0;
            seek_reader(&r, t);
            sh.audio.lock().unwrap().clear();
            eos = false;
            if !skip_to(&r, &sh, t, gen) {
                eos = true;
                sh.audio_eos.store(true, Ordering::SeqCst);
            }
            continue;
        }
        if eos || sh.audio.lock().unwrap().len() > ahead(&sh) {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        unsafe {
            let (mut flags, mut ts) = (0u32, 0i64);
            let mut s = None;
            if r.ReadSample(AUDIO, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut s)).is_err() || flags & EOS != 0 {
                eos = true;
                sh.audio_eos.store(true, Ordering::SeqCst);
            }
            if let Some(s) = s {
                if let Ok(v) = floats(&s) {
                    if sh.seek_gen.load(Ordering::SeqCst) == gen {
                        sh.audio.lock().unwrap().extend(v);
                    }
                }
            }
        }
    }
}

fn skip_to(r: &IMFSourceReader, sh: &Shared, target: f64, gen: u64) -> bool {
    unsafe {
        for _ in 0..400 {
            if sh.seek_gen.load(Ordering::SeqCst) != gen || sh.quit.load(Ordering::SeqCst) {
                return true;
            }
            let (mut flags, mut ts) = (0u32, 0i64);
            let mut s = None;
            if r.ReadSample(AUDIO, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut s)).is_err() || flags & EOS != 0 {
                return false;
            }
            let Some(s) = s else { continue };
            let Ok(v) = floats(&s) else { continue };
            let t0 = ts as f64 / 1e7;
            let ch = sh.channels.load(Ordering::SeqCst).max(1) as usize;
            let rate = sh.rate.load(Ordering::SeqCst) as f64;
            let frames = v.len() / ch;
            let t1 = t0 + frames as f64 / rate;
            if t1 <= target {
                continue;
            }
            let skip = (((target - t0).max(0.0) * rate) as usize).min(frames) * ch;
            sh.audio.lock().unwrap().extend(v[skip..].iter().copied());
            return true;
        }
        true
    }
}

unsafe fn floats(s: &IMFSample) -> windows::core::Result<Vec<f32>> {
    let b = s.ConvertToContiguousBuffer()?;
    let mut p: *mut u8 = std::ptr::null_mut();
    let mut len = 0u32;
    b.Lock(&mut p, None, Some(&mut len))?;
    let v = std::slice::from_raw_parts(p as *const f32, len as usize / 4).to_vec();
    b.Unlock()?;
    Ok(v)
}

fn setup_video(path: &Path) -> Option<(IMFSourceReader, Option<IMFDXGIDeviceManager>, u32, u32, bool)> {
    let try_setup = |r: IMFSourceReader| -> Option<(IMFSourceReader, u32, u32, bool)> {
        unsafe {
            r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false).ok()?;
            r.SetStreamSelection(VIDEO, true).ok()?;
            let native = r.GetNativeMediaType(VIDEO, 0).ok()?;
            let size = native.GetUINT64(&MF_MT_FRAME_SIZE).ok()?;
            let (w0, h0) = ((size >> 32) as u32, (size & 0xFFFF_FFFF) as u32);
            let (w, h) = if w0 > MAX_W { (MAX_W, ((h0 as u64 * MAX_W as u64 / w0 as u64) as u32) & !1) } else { (w0, h0) };
            let t = MFCreateMediaType().ok()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).ok()?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32).ok()?;
            t.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64).ok()?;
            if r.SetCurrentMediaType(VIDEO, None, &t).is_err() {
                t.SetUINT64(&MF_MT_FRAME_SIZE, ((w0 as u64) << 32) | h0 as u64).ok()?;
                r.SetCurrentMediaType(VIDEO, None, &t).ok()?;
            }
            let cur = r.GetCurrentMediaType(VIDEO).ok()?;
            let size = cur.GetUINT64(&MF_MT_FRAME_SIZE).ok()?;
            let bottom_up = cur.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|s| (s as i32) < 0).unwrap_or(false);
            Some((r, (size >> 32) as u32, (size & 0xFFFF_FFFF) as u32, bottom_up))
        }
    };
    if std::env::var("LC_PLAYER_SW").is_err() {
        if let Ok((r, mgr)) = open_reader_hw(path) {
            if let Some((r, w, h, b)) = try_setup(r) {
                return Some((r, Some(mgr), w, h, b));
            }
        }
    }
    let r = open_reader(path).ok()?;
    try_setup(r).map(|(r, w, h, b)| (r, None, w, h, b))
}

unsafe fn read_frame(r: &IMFSourceReader, w: u32, h: u32, bottom_up: bool, keep_before: f64) -> Result<Option<(f64, f64, Option<ColorImage>)>, ()> {
    let (mut flags, mut ts) = (0u32, 0i64);
    let mut s = None;
    let t0 = Instant::now();
    if r.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut s)).is_err() {
        return Err(());
    }
    let t1 = Instant::now();
    if flags & EOS != 0 && s.is_none() {
        return Ok(None);
    }
    let Some(s) = s else { return Ok(Some((-1.0, 0.0, None))) };
    let t = ts as f64 / 1e7;
    let dur = s.GetSampleDuration().unwrap_or(166_666) as f64 / 1e7;
    if t + dur < keep_before - 0.001 {
        return Ok(Some((t, dur, None)));
    }
    if let Some(b2) = s.GetBufferByIndex(0).ok().and_then(|b| b.cast::<IMF2DBuffer>().ok()) {
        let (mut scan0, mut pitch) = (std::ptr::null_mut::<u8>(), 0i32);
        if b2.Lock2D(&mut scan0, &mut pitch).is_ok() {
            let t2 = Instant::now();
            let img = to_rgba_2d(scan0, pitch as isize, w, h);
            let _ = b2.Unlock2D();
            for (i, d) in [t1 - t0, t2 - t1, t2.elapsed()].iter().enumerate() {
                CONV[i].fetch_add(d.as_nanos() as u64, Ordering::Relaxed);
            }
            CONV[3].fetch_add(1, Ordering::Relaxed);
            return Ok(Some((t, dur, Some(img))));
        }
    }
    let Ok(b) = s.ConvertToContiguousBuffer() else { return Ok(Some((t, dur, None))) };
    let mut p: *mut u8 = std::ptr::null_mut();
    let mut len = 0u32;
    if b.Lock(&mut p, None, Some(&mut len)).is_err() {
        return Ok(Some((t, dur, None)));
    }
    let data = std::slice::from_raw_parts(p, len as usize);
    let t2 = Instant::now();
    let img = to_rgba(data, w, h, bottom_up);
    let _ = b.Unlock();
    for (i, d) in [t1 - t0, t2 - t1, t2.elapsed()].iter().enumerate() {
        CONV[i].fetch_add(d.as_nanos() as u64, Ordering::Relaxed);
    }
    CONV[3].fetch_add(1, Ordering::Relaxed);
    Ok(Some((t, dur, Some(img))))
}

fn video_thread(sh: Arc<Shared>, path: PathBuf) {
    mf_init();
    let Some((r, _mgr, w, h, bottom_up)) = setup_video(&path) else {
        sh.seeking.store(false, Ordering::SeqCst);
        return;
    };
    let mut gen = u64::MAX;
    let mut target = 0.0f64;
    let mut seek_started = Instant::now();
    let mut pending: Option<(f64, ColorImage)> = None;
    let mut eos = false;
    let mut last_shown = Instant::now();
    while !sh.quit.load(Ordering::SeqCst) {
        let g = sh.seek_gen.load(Ordering::SeqCst);
        if g != gen {
            gen = g;
            target = sh.seek_ms.load(Ordering::SeqCst) as f64 / 1000.0;
            seek_reader(&r, target);
            pending = None;
            eos = false;
            seek_started = Instant::now();
        }
        let seeking = sh.seeking.load(Ordering::SeqCst);
        if seeking && seek_started.elapsed() > Duration::from_secs(3) {
            sh.seeking.store(false, Ordering::SeqCst);
        }
        if pending.is_none() && !eos {
            match unsafe { read_frame(&r, w, h, bottom_up, if seeking { target } else { 0.0 }) } {
                Err(()) => eos = true,
                Ok(None) => eos = true,
                Ok(Some((_, _, None))) => continue,
                Ok(Some((t, _, Some(img)))) => pending = Some((t, img)),
            }
        }
        if eos && pending.is_none() {
            if seeking {
                sh.seeking.store(false, Ordering::SeqCst);
            }
            if sh.playing.load(Ordering::SeqCst) {
                let audio_done = !sh.has_audio.load(Ordering::SeqCst) || sh.audio_eos_and_empty();
                if audio_done || sh.clock() >= sh.duration - 0.05 {
                    sh.playing.store(false, Ordering::SeqCst);
                    sh.ended.store(true, Ordering::SeqCst);
                    sh.set_wall(sh.duration);
                    sh.ctx.request_repaint();
                }
            }
            std::thread::sleep(Duration::from_millis(15));
            continue;
        }
        let Some((t, _)) = &pending else { continue };
        let t = *t;
        if seeking {
            let (t, img) = pending.take().unwrap();
            sh.shown.fetch_add(1, Ordering::Relaxed);
            sh.shown_ms.store((t * 1000.0) as u64, Ordering::Relaxed);
            *sh.frame.lock().unwrap() = Some((t, img));
            sh.set_wall(target);
            sh.seeking.store(false, Ordering::SeqCst);
            last_shown = Instant::now();
            sh.ctx.request_repaint();
            continue;
        }
        let playing = sh.playing.load(Ordering::SeqCst);
        if !playing {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        let clk = sh.clock();
        if clk + 0.004 < t {
            std::thread::sleep(Duration::from_secs_f64((t - clk - 0.002).clamp(0.001, 0.008)));
            continue;
        }
        let (t, img) = pending.take().unwrap();
        if clk - t > 0.08 && last_shown.elapsed() < Duration::from_millis(100) {
            continue;
        }
        sh.shown.fetch_add(1, Ordering::Relaxed);
            sh.shown_ms.store((t * 1000.0) as u64, Ordering::Relaxed);
            *sh.frame.lock().unwrap() = Some((t, img));
        last_shown = Instant::now();
        sh.ctx.request_repaint();
    }
}

pub static CONV: [AtomicU64; 4] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];

fn to_rgba(data: &[u8], w: u32, h: u32, bottom_up: bool) -> ColorImage {
    let (w, h) = (w as usize, h as usize);
    let row = if h > 0 && data.len() >= w * 4 * h { (data.len() / h) & !3 } else { w * 4 };
    let mut px = vec![Color32::BLACK; w * h];
    for y in 0..h {
        let sy = if bottom_up { h - 1 - y } else { y };
        let Some(src) = data.get(sy * row..sy * row + w * 4) else { break };
        bgrx_row(src, &mut px[y * w..(y + 1) * w]);
    }
    ColorImage { size: [w, h], pixels: px }
}

unsafe fn to_rgba_2d(scan0: *const u8, pitch: isize, w: u32, h: u32) -> ColorImage {
    let (w, h) = (w as usize, h as usize);
    let mut px = vec![Color32::BLACK; w * h];
    if pitch.unsigned_abs() >= w * 4 {
        for y in 0..h {
            let src = std::slice::from_raw_parts(scan0.offset(y as isize * pitch), w * 4);
            bgrx_row(src, &mut px[y * w..(y + 1) * w]);
        }
    }
    ColorImage { size: [w, h], pixels: px }
}

#[inline]
fn bgrx_row(src: &[u8], dst: &mut [Color32]) {
    for (d, s) in dst.iter_mut().zip(src.chunks_exact(4)) {
        let v = u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
        let o = ((v >> 16) & 0xff) | (v & 0xff00) | ((v & 0xff) << 16) | 0xff00_0000;
        let [r, g, b, a] = o.to_le_bytes();
        *d = Color32::from_rgba_premultiplied(r, g, b, a);
    }
}
