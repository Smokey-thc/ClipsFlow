use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::core::PWSTR;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED};

use super::Log;

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const MAX_W: u32 = 640;

pub struct Frame {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

fn init() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    super::encoder::mf_startup();
}

fn devices() -> Vec<(String, IMFActivate)> {
    init();
    let mut out = Vec::new();
    unsafe {
        let mut attrs: Option<IMFAttributes> = None;
        if MFCreateAttributes(&mut attrs, 1).is_err() {
            return out;
        }
        let Some(attrs) = attrs else { return out };
        if attrs.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID).is_err() {
            return out;
        }
        let mut arr: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut n = 0u32;
        if MFEnumDeviceSources(&attrs, &mut arr, &mut n).is_err() || arr.is_null() {
            return out;
        }
        for i in 0..n as usize {
            if let Some(a) = (*arr.add(i)).take() {
                let mut name = PWSTR::null();
                let mut len = 0u32;
                let label = if a.GetAllocatedString(&MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, &mut name, &mut len).is_ok() {
                    let s = name.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(name.0 as _));
                    s
                } else {
                    format!("Kamera {}", i + 1)
                };
                out.push((label, a));
            }
        }
        CoTaskMemFree(Some(arr as _));
    }
    out
}

pub fn list() -> Vec<String> {
    devices().into_iter().map(|(n, _)| n).collect()
}

pub struct Camera {
    stop: Arc<AtomicBool>,
    latest: Arc<Mutex<Option<Frame>>>,
    pub seq: Arc<AtomicU64>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Camera {
    pub fn start(name: &str, log: &Log) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let latest = Arc::new(Mutex::new(None));
        let seq = Arc::new(AtomicU64::new(0));
        let (s2, l2, q2, log2, name) = (stop.clone(), latest.clone(), seq.clone(), log.clone(), name.to_string());
        let thread = std::thread::Builder::new()
            .name("lc-kamera".into())
            .spawn(move || {
                if let Err(e) = run(&name, &s2, &l2, &q2, &log2) {
                    log2.line(&format!("Facecam: {e}"));
                }
            })
            .ok();
        Self { stop, latest, seq, thread }
    }

    pub fn take(&self) -> Option<Frame> {
        self.latest.lock().unwrap().take()
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            std::thread::spawn(move || {
                let _ = t.join();
            });
        }
    }
}

fn run(name: &str, stop: &AtomicBool, latest: &Mutex<Option<Frame>>, seq: &AtomicU64, log: &Log) -> Result<(), String> {
    let list = devices();
    if list.is_empty() {
        return Err("keine Kamera gefunden".into());
    }
    let (label, act) = list.iter().find(|(n, _)| !name.is_empty() && n == name).or(list.first()).cloned().unwrap();
    let hr = |what: &str| {
        let what = what.to_string();
        move |e: windows::core::Error| format!("{what}: {}", super::hr(&e))
    };
    unsafe {
        let source: IMFMediaSource = act.ActivateObject().map_err(hr("Kamera öffnen (Datenschutz-Einstellung „Kamera“ erlaubt?)"))?;
        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 1).map_err(hr("Attribute"))?;
        let attrs = attrs.unwrap();
        attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1).map_err(hr("Attribute"))?;
        let reader = MFCreateSourceReaderFromMediaSource(&source, &attrs).map_err(hr("Leser"))?;
        let mut best: Option<(i64, IMFMediaType, u32, u32)> = None;
        let mut i = 0;
        while let Ok(t) = reader.GetNativeMediaType(VIDEO, i) {
            i += 1;
            let size = t.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
            let (w, h) = ((size >> 32) as u32, (size & 0xFFFF_FFFF) as u32);
            let rate = t.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or((30u64 << 32) | 1);
            let fps = (rate >> 32) as f64 / ((rate & 0xFFFF_FFFF).max(1)) as f64;
            if w == 0 || h == 0 {
                continue;
            }
            let score = (if fps >= 29.0 { 10_000 } else { 0 }) + if h <= 720 { h as i64 } else { 720 - (h as i64 - 720) };
            if best.as_ref().map(|b| score > b.0).unwrap_or(true) {
                best = Some((score, t, w, h));
            }
        }
        let (_, native, w0, h0) = best.ok_or("Kamera meldet keine Formate")?;
        reader.SetCurrentMediaType(VIDEO, None, &native).map_err(hr("Kamera-Format"))?;
        let (w, h) = if w0 > MAX_W { (MAX_W, ((h0 as u64 * MAX_W as u64 / w0 as u64) as u32) & !1) } else { (w0, h0) };
        let t = MFCreateMediaType().map_err(hr("Typ"))?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(hr("Typ"))?;
        t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32).map_err(hr("Typ"))?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64).map_err(hr("Typ"))?;
        if reader.SetCurrentMediaType(VIDEO, None, &t).is_err() {
            t.SetUINT64(&MF_MT_FRAME_SIZE, ((w0 as u64) << 32) | h0 as u64).map_err(hr("Typ"))?;
            reader.SetCurrentMediaType(VIDEO, None, &t).map_err(hr("RGB anfordern"))?;
        }
        let cur = reader.GetCurrentMediaType(VIDEO).map_err(hr("Typ"))?;
        let size = cur.GetUINT64(&MF_MT_FRAME_SIZE).map_err(hr("Größe"))?;
        let (w, h) = ((size >> 32) as u32, (size & 0xFFFF_FFFF) as u32);
        let stride = cur.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|s| s as i32).unwrap_or(w as i32 * 4);
        log.line(&format!("Facecam: {label} · Kamera {w0}×{h0} -> {w}×{h}"));
        let mut errors = 0;
        while !stop.load(Ordering::SeqCst) {
            let (mut flags, mut ts) = (0u32, 0i64);
            let mut s = None;
            if reader.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut s)).is_err() {
                errors += 1;
                if errors > 50 {
                    return Err("Kamera liefert keine Bilder mehr (evtl. von anderem Programm belegt)".into());
                }
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            let Some(s) = s else { continue };
            let Ok(b) = s.ConvertToContiguousBuffer() else { continue };
            let mut p: *mut u8 = std::ptr::null_mut();
            let mut len = 0u32;
            if b.Lock(&mut p, None, Some(&mut len)).is_err() {
                continue;
            }
            let src = std::slice::from_raw_parts(p, len as usize);
            let row = (w * 4) as usize;
            let st = stride.unsigned_abs() as usize;
            let mut data = vec![0u8; row * h as usize];
            for y in 0..h as usize {
                let sy = if stride < 0 { h as usize - 1 - y } else { y };
                if let Some(r) = src.get(sy * st..sy * st + row) {
                    data[y * row..(y + 1) * row].copy_from_slice(r);
                }
            }
            let _ = b.Unlock();
            for px in data.chunks_exact_mut(4) {
                px[3] = 255;
            }
            *latest.lock().unwrap() = Some(Frame { w, h, data });
            seq.fetch_add(1, Ordering::Relaxed);
        }
        let _ = source.Shutdown();
    }
    Ok(())
}
