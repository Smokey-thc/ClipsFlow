use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Once};

use windows::core::{implement, Interface, Result, GUID};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Variant::{VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_BOOL, VT_UI4};

use super::gpu::{vendor_name, Gpu};
use super::{hr, Log, Packet};

static MF_INIT: Once = Once::new();
pub fn mf_startup() {
    MF_INIT.call_once(|| unsafe {
        let _ = MFStartup(MF_VERSION, MFSTARTUP_FULL);
    });
}

fn var_u32(v: u32) -> VARIANT {
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: ManuallyDrop::new(VARIANT_0_0 { vt: VT_UI4, wReserved1: 0, wReserved2: 0, wReserved3: 0, Anonymous: VARIANT_0_0_0 { ulVal: v } }),
        },
    }
}
fn var_u64(v: u64) -> VARIANT {
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                vt: windows::Win32::System::Variant::VT_UI8,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: VARIANT_0_0_0 { ullVal: v },
            }),
        },
    }
}
fn var_bool(b: bool) -> VARIANT {
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                vt: VT_BOOL,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: VARIANT_0_0_0 { boolVal: windows::Win32::Foundation::VARIANT_BOOL(if b { -1 } else { 0 }) },
            }),
        },
    }
}

fn attr_string(a: &IMFAttributes, key: &GUID) -> String {
    unsafe {
        let mut p = windows::core::PWSTR::null();
        let mut len = 0;
        if a.GetAllocatedString(key, &mut p, &mut len).is_ok() && !p.is_null() {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as _));
            s
        } else {
            String::new()
        }
    }
}

fn enum_encoders(gpu: Option<&Gpu>, log: &Log, software: bool) -> Vec<IMFActivate> {
    let out = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_H264 };
    let flags = if software { MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER } else { MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER };
    let gpu = if software { None } else { gpu };
    let mut list = Vec::new();
    unsafe {
        let mut arr: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut n = 0u32;
        let mut ok = false;
        if let Some(g) = gpu {
            let mut attrs: Option<IMFAttributes> = None;
            if MFCreateAttributes(&mut attrs, 1).is_ok() {
                let attrs = attrs.unwrap();
                let luid = std::slice::from_raw_parts(&g.luid as *const _ as *const u8, std::mem::size_of_val(&g.luid));
                let _ = attrs.SetBlob(&MFT_ENUM_ADAPTER_LUID, luid);
                ok = MFTEnum2(MFT_CATEGORY_VIDEO_ENCODER, flags, None, Some(&out), &attrs, &mut arr, &mut n).is_ok();
                if !ok {
                    log.line("Encoder-Suche: MFTEnum2 nicht möglich, nehme MFTEnumEx");
                }
            }
        }
        if !ok {
            if let Err(e) = MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, flags, None, Some(&out), &mut arr, &mut n) {
                log.line(&format!("Encoder-Suche: FEHLER {}", hr(&e)));
                return list;
            }
        }
        for i in 0..n as usize {
            if let Some(a) = std::ptr::read(arr.add(i)) {
                list.push(a);
            }
        }
        if !arr.is_null() {
            CoTaskMemFree(Some(arr as _));
        }
    }
    list
}

pub fn log_encoders(log: &Log) {
    mf_startup();
    let all = enum_encoders(None, log, false);
    if all.is_empty() {
        log.line("Hardware-H.264-Encoder: KEINE gefunden (Treiber zu alt oder keine GPU-Unterstützung?)");
    }
    for (i, a) in all.iter().enumerate() {
        let name = attr_string(a, &MFT_FRIENDLY_NAME_Attribute);
        let url = attr_string(a, &MFT_ENUM_HARDWARE_URL_Attribute);
        let vendor = attr_string(a, &MFT_ENUM_HARDWARE_VENDOR_ID_Attribute);
        log.line(&format!("Hardware-H.264-Encoder {i}: \"{name}\" · Vendor {vendor} · {url}"));
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Profile {
    pub bframes: bool,
    pub tuned: bool,
    pub sysmem: bool,
    pub low_latency: bool,
    pub software: bool,
}
const fn prof(bframes: bool, tuned: bool, sysmem: bool, low_latency: bool) -> Profile {
    Profile { bframes, tuned, sysmem, low_latency, software: false }
}
pub const PROFILES: [Profile; 7] = [
    prof(true, true, false, false),
    prof(false, true, false, false),
    prof(false, true, false, true),
    prof(false, false, false, true),
    prof(false, true, true, true),
    prof(false, false, true, true),
    Profile { bframes: false, tuned: true, sysmem: true, low_latency: true, software: true },
];
impl Profile {
    pub fn label(&self) -> String {
        format!(
            "{}, {}, {}, {}",
            if self.bframes { "B-Frames" } else { "ohne B-Frames" },
            if self.tuned { "eigene Qualität" } else { "ohne Einstellungen" },
            if self.sysmem { "über Arbeitsspeicher" } else { "direkt GPU" },
            if self.low_latency { "Low-Latency" } else { "normal" }
        ) + if self.software { ", CPU (Windows-Encoder)" } else { "" }
    }
}
const MFT_OUTPUT_STREAM_PROVIDES_SAMPLES: u32 = 0x100;
const MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES: u32 = 0x200;

#[allow(dead_code)]
pub struct VideoEncoder {
    mft: IMFTransform,
    activate: IMFActivate,
    events: Option<IMFMediaEventGenerator>,
    _mgr: Option<IMFDXGIDeviceManager>,
    sync_out: Vec<Packet>,
    sys: Option<(windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext, ID3D11Texture2D, u32, u32)>,
    credits: u32,
    provides_samples: bool,
    out_size: u32,
    frame_dur: i64,
    pub name: String,
    pub mode: String,
    api: Option<ICodecAPI>,
    codec: Option<ICodecAPI>,
    base_qp: u64,
    pub qp: u64,
    qp_works: bool,
    last_up: std::time::Instant,
    last_down: std::time::Instant,
    log: Log,
    ev_need: u32,
    ev_have: u32,
    ev_other: Vec<u32>,
    pushed: u32,
    push_err: String,
}

impl VideoEncoder {
    pub fn new(gpu: &Gpu, w: u32, h: u32, fps: u32, cq: u32, cap_mbps: u32, prof: Profile, log: &Log) -> std::result::Result<Self, String> {
        mf_startup();
        let cands = enum_encoders(Some(gpu), log, prof.software);
        if cands.is_empty() {
            return Err(format!("Kein Hardware-H.264-Encoder für {} gefunden", gpu.name));
        }
        let mut last = String::new();
        for (i, a) in cands.iter().enumerate() {
            let name = attr_string(a, &MFT_FRIENDLY_NAME_Attribute);
            log.line(&format!("Encoder-Versuch {i}: \"{name}\" · Profil: {}", prof.label()));
            match unsafe { Self::init(a, &name, gpu, w, h, fps, cq, cap_mbps, prof, log) } {
                Ok(e) => return Ok(e),
                Err(e) => {
                    log.line(&format!("Encoder \"{name}\" geht nicht: {e}"));
                    last = e;
                }
            }
        }
        Err(format!("Kein Hardware-Encoder ließ sich starten ({last})"))
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn init(a: &IMFActivate, name: &str, gpu: &Gpu, w: u32, h: u32, fps: u32, cq: u32, cap_mbps: u32, prof: Profile, log: &Log) -> std::result::Result<Self, String> {
        let step = |what: &str, r: Result<()>| -> std::result::Result<(), String> { r.map_err(|e| format!("{what}: {}", hr(&e))) };
        let mft: IMFTransform = a.ActivateObject().map_err(|e| format!("Aktivieren: {}", hr(&e)))?;
        let attrs = mft.GetAttributes().map_err(|e| format!("Attribute: {}", hr(&e)))?;
        let is_async = attrs.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) == 1;
        let d3d11 = attrs.GetUINT32(&MF_SA_D3D11_AWARE).unwrap_or(0) == 1;
        log.line(&format!("  asynchron: {is_async} · D3D11: {d3d11}"));
        if !is_async && !prof.software {
            return Err("Encoder ist nicht asynchron (kein Hardware-Encoder?)".into());
        }
        if !d3d11 && !prof.sysmem {
            return Err("Encoder kann keine D3D11-Bilder annehmen".into());
        }
        if is_async {
            step("Entsperren", attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1))?;
        }
        let _ = attrs.SetUINT32(&MF_LOW_LATENCY, prof.low_latency as u32);

        let mgr = if prof.sysmem {
            None
        } else {
            let mut token = 0u32;
            let mut mgr: Option<IMFDXGIDeviceManager> = None;
            step("DXGI-Manager", MFCreateDXGIDeviceManager(&mut token, &mut mgr))?;
            let mgr = mgr.unwrap();
            step("DXGI-Manager Gerät", mgr.ResetDevice(&gpu.device, token))?;
            step("D3D-Manager setzen", mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, mgr.as_raw() as usize))?;
            Some(mgr)
        };
        let sys = if prof.sysmem {
            use windows::Win32::Graphics::Direct3D11::*;
            let sd = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12,
                SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut st = None;
            step("Zwischen-Textur", gpu.device.CreateTexture2D(&sd, None, Some(&mut st)))?;
            Some((gpu.ctx.clone(), st.unwrap(), w, h))
        } else {
            None
        };

        let mut mode = Vec::new();
        if !prof.tuned {
            mode.push(format!("ohne Einstellungen, Ø {} Mbit/s{}", cap_mbps / 4, if prof.low_latency { ", Low-Latency" } else { "" }));
        } else if let Ok(api) = mft.cast::<ICodecAPI>() {
            let set = |key: &GUID, v: VARIANT, label: &str, mode: &mut Vec<String>| -> bool {
                match api.SetValue(key, &v) {
                    Ok(()) => {
                        mode.push(label.to_string());
                        true
                    }
                    Err(e) => {
                        log.line(&format!("  {label}: nicht unterstützt ({})", hr(&e)));
                        false
                    }
                }
            };
            let quality = std::env::var("LC_NATIVE_Q").ok().and_then(|v| v.parse().ok()).unwrap_or(((51 - cq.min(51)) * 100 / 51).clamp(1, 100));
            let q_mode = set(&CODECAPI_AVEncCommonRateControlMode, var_u32(eAVEncCommonRateControlMode_Quality.0 as u32), "Qualitäts-Modus", &mut mode);
            let qp = std::env::var("LC_NATIVE_QP").ok().and_then(|v| v.parse().ok()).unwrap_or((cq as u64).saturating_sub(4).max(8));
            let q_ok = q_mode
                && (std::env::var("LC_NATIVE_Q").is_err() && set(&CODECAPI_AVEncVideoEncodeQP, var_u64(qp), &format!("QP {qp}"), &mut mode)
                    || set(&CODECAPI_AVEncCommonQuality, var_u32(quality), &format!("Qualität {quality}"), &mut mode));
            if !q_ok {
                set(&CODECAPI_AVEncCommonRateControlMode, var_u32(eAVEncCommonRateControlMode_PeakConstrainedVBR.0 as u32), "VBR mit Obergrenze", &mut mode);
                set(&CODECAPI_AVEncCommonMeanBitRate, var_u32(cap_mbps / 3 * 1_000_000), &format!("Ø {} Mbit/s", cap_mbps / 3), &mut mode);
            }
            let env = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok());
            if let Some(q) = env("LC_NATIVE_FTQP") {
                set(&CODECAPI_AVEncVideoEncodeFrameTypeQP, var_u64(q | (q << 16) | (q << 32)), &format!("Bildtyp-QP {q}"), &mut mode);
            }
            if let Some(q) = env("LC_NATIVE_MINQP") {
                set(&CODECAPI_AVEncVideoMinQP, var_u32(q as u32), &format!("min QP {q}"), &mut mode);
            }
            if let Some(q) = env("LC_NATIVE_MAXQP") {
                set(&CODECAPI_AVEncVideoMaxQP, var_u32(q as u32), &format!("max QP {q}"), &mut mode);
            }
            if let Some(v) = env("LC_NATIVE_RC") {
                set(&CODECAPI_AVEncCommonRateControlMode, var_u32(v as u32), &format!("RC-Modus {v}"), &mut mode);
            }
            if let Some(v) = env("LC_NATIVE_MEAN") {
                set(&CODECAPI_AVEncCommonMeanBitRate, var_u32(v as u32 * 1_000_000), &format!("Ø {v} Mbit/s"), &mut mode);
            }
            set(&CODECAPI_AVEncCommonMaxBitRate, var_u32(cap_mbps * 1_000_000), &format!("max {cap_mbps} Mbit/s"), &mut mode);
            let gop = env("LC_NATIVE_GOP").map(|g| g as u32).unwrap_or(fps * 4);
            set(&CODECAPI_AVEncMPVGOPSize, var_u32(gop), &format!("Keyframe alle {gop} Bilder"), &mut mode);
            if !prof.bframes {
                set(&CODECAPI_AVEncMPVDefaultBPictureCount, var_u32(0), "keine B-Frames", &mut mode);
            } else if !set(&CODECAPI_AVEncMPVDefaultBPictureCount, var_u32(2), "2 B-Frames", &mut mode) {
                set(&CODECAPI_AVEncMPVDefaultBPictureCount, var_u32(1), "1 B-Frame", &mut mode);
            }
            let fast = if fps > 144 { 0 } else if fps > 90 { 33 } else { 70 };
            let qvs = env("LC_NATIVE_QVS").unwrap_or(if prof.software { 0 } else { fast }) as u32;
            set(&CODECAPI_AVEncCommonQualityVsSpeed, var_u32(qvs), &format!("Qualität vor Tempo {qvs}"), &mut mode);
            set(&CODECAPI_AVLowLatencyMode, var_bool(prof.low_latency), if prof.low_latency { "Low-Latency" } else { "kein Low-Latency" }, &mut mode);
        } else {
            log.line("  ICodecAPI fehlt – Encoder-Standardwerte");
        }

        let out = MFCreateMediaType().map_err(|e| format!("Medientyp: {}", hr(&e)))?;
        step("Typ", out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video))?;
        step("Typ", out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264))?;
        step("Bitrate", out.SetUINT32(&MF_MT_AVG_BITRATE, if prof.tuned { cap_mbps / 3 } else { cap_mbps / 4 } * 1_000_000))?;
        step("Größe", out.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64))?;
        step("Bildrate", out.SetUINT64(&MF_MT_FRAME_RATE, ((fps as u64) << 32) | 1))?;
        step("Seitenverhältnis", out.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1))?;
        step("Vollbilder", out.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32))?;
        step("Profil", out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32))?;
        color_tags(&out);
        step("Ausgabe-Typ setzen", mft.SetOutputType(0, &out, 0))?;
        if prof.bframes && prof.tuned && !mode.iter().any(|m| m.contains("B-Frame")) {
            if let Ok(api) = mft.cast::<ICodecAPI>() {
                for n in [2u32, 1] {
                    if api.SetValue(&CODECAPI_AVEncMPVDefaultBPictureCount, &var_u32(n)).is_ok() {
                        mode.push(format!("{n} B-Frames (nach Typ)"));
                        break;
                    }
                }
            }
        }

        let inp = MFCreateMediaType().map_err(|e| format!("Medientyp: {}", hr(&e)))?;
        step("Typ", inp.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video))?;
        step("Typ", inp.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12))?;
        step("Größe", inp.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64))?;
        step("Bildrate", inp.SetUINT64(&MF_MT_FRAME_RATE, ((fps as u64) << 32) | 1))?;
        step("Seitenverhältnis", inp.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1))?;
        step("Vollbilder", inp.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32))?;
        color_tags(&inp);
        step("Eingabe-Typ NV12 setzen", mft.SetInputType(0, &inp, 0))?;

        let info = mft.GetOutputStreamInfo(0).map_err(|e| format!("Stream-Info: {}", hr(&e)))?;
        let provides_samples = info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES) != 0;
        let events: Option<IMFMediaEventGenerator> = if is_async { Some(mft.cast().map_err(|e| format!("Ereignisse: {}", hr(&e)))?) } else { None };
        step("Start", mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0))?;
        step("Start", mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0))?;
        let qp_set = mode.iter().find_map(|m| m.strip_prefix("QP ").and_then(|v| v.parse::<u64>().ok()));
        let api = if qp_set.is_some() { mft.cast::<ICodecAPI>().ok() } else { None };
        let codec = mft.cast::<ICodecAPI>().ok();
        let mode = mode.join(", ");
        log.line(&format!(
            "Encoder bereit: \"{name}\" ({}) {w}×{h} @ {fps} · {mode} · liefert Speicher selbst: {provides_samples}",
            vendor_name(gpu.vendor)
        ));
        Ok(Self {
            mft,
            activate: a.clone(),
            events,
            sync_out: Vec::new(),
            _mgr: mgr,
            sys,
            credits: 0,
            provides_samples,
            out_size: info.cbSize.max(1 << 20),
            frame_dur: 10_000_000 / fps as i64,
            name: name.to_string(),
            mode,
            api,
            codec,
            base_qp: qp_set.unwrap_or(0),
            qp: qp_set.unwrap_or(0),
            qp_works: qp_set.is_some(),
            last_up: std::time::Instant::now(),
            last_down: std::time::Instant::now(),
            log: log.clone(),
            ev_need: 0,
            ev_have: 0,
            ev_other: Vec::new(),
            pushed: 0,
            push_err: String::new(),
        })
    }

    pub fn regulate(&mut self, bits_last_sec: u64, cap_bps: u64, log: &Log) {
        if !self.qp_works {
            return;
        }
        let now = std::time::Instant::now();
        let want = if bits_last_sec > cap_bps {
            let over = bits_last_sec as f64 / cap_bps as f64;
            self.last_up = now;
            (self.qp + (over.log2() * 6.0).ceil().clamp(1.0, 3.0) as u64).min(self.base_qp + 16).min(45)
        } else if bits_last_sec < cap_bps * 70 / 100
            && self.qp > self.base_qp
            && now.duration_since(self.last_up) > std::time::Duration::from_millis(1500)
            && now.duration_since(self.last_down) > std::time::Duration::from_millis(500)
        {
            self.last_down = now;
            self.qp - 1
        } else {
            self.qp
        };
        if want == self.qp {
            return;
        }
        let ok = self.api.as_ref().map(|a| unsafe { a.SetValue(&CODECAPI_AVEncVideoEncodeQP, &var_u64(want)) });
        match ok {
            Some(Ok(())) => self.qp = want,
            Some(Err(e)) => {
                log.line(&format!("QP-Regelung nicht möglich ({}) – Bitrate ohne Deckel", hr(&e)));
                self.qp_works = false;
            }
            None => self.qp_works = false,
        }
    }

    pub fn poll(&mut self, out: &mut Vec<Packet>, log: &Log) -> Result<()> {
        let Some(events) = self.events.clone() else {
            out.append(&mut self.sync_out);
            self.credits = 1;
            return Ok(());
        };
        loop {
            let ev = match unsafe { events.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                Ok(ev) => ev,
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(()),
                Err(e) => return Err(e),
            };
            let t = unsafe { ev.GetType()? };
            if t == METransformNeedInput.0 as u32 {
                self.credits += 1;
                self.ev_need += 1;
            } else if t == METransformHaveOutput.0 as u32 {
                self.ev_have += 1;
                self.pull(out, log)?;
            } else if t != MEError.0 as u32
                && self.ev_other.len() < 8 && !self.ev_other.contains(&t) {
                    self.ev_other.push(t);
                }
            if t == MEError.0 as u32 {
                let st = unsafe { ev.GetStatus() }.unwrap_or_default();
                log.line(&format!("Encoder meldet Fehler: {}", hr(&windows::core::Error::from(st))));
                return Err(windows::core::Error::from(st));
            }
        }
    }

    pub fn drain(&mut self, out: &mut Vec<Packet>, log: &Log) -> Result<()> {
        self.drain_for(out, log, std::time::Duration::from_secs(5))
    }

    fn drain_for(&mut self, out: &mut Vec<Packet>, log: &Log, max: std::time::Duration) -> Result<()> {
        unsafe { self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)? };
        let Some(events) = self.events.clone() else {
            out.append(&mut self.sync_out);
            for _ in 0..64 {
                let before = out.len();
                self.pull(out, log)?;
                if out.len() == before {
                    break;
                }
            }
            return Ok(());
        };
        let t = std::time::Instant::now();
        while t.elapsed() < max {
            let ev = match unsafe { events.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                Ok(ev) => ev,
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                    continue;
                }
                Err(e) => return Err(e),
            };
            let ty = unsafe { ev.GetType()? };
            if ty == METransformHaveOutput.0 as u32 {
                self.pull(out, log)?;
            } else if ty == METransformDrainComplete.0 as u32 {
                return Ok(());
            }
        }
        Ok(())
    }

    pub fn uses_bframes(&self) -> bool {
        self.mode.contains("B-Frame") && !self.mode.contains("keine B-Frames")
    }

    pub fn diag(&self) -> String {
        format!("Encoder-Meldungen: {}× will Bild, {}× hat Ausgabe, andere {:?}, Bilder übergeben {}, Eingabe-Fehler {}", self.ev_need, self.ev_have, self.ev_other, self.pushed, self.push_err)
    }

    pub fn force_key(&self) -> bool {
        self.codec.as_ref().is_some_and(|c| unsafe { c.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &var_u32(1)) }.is_ok())
    }

    pub fn has_credit(&self) -> bool {
        self.credits > 0
    }

    pub fn push(&mut self, tex: &ID3D11Texture2D, busy: Arc<AtomicBool>, pts: i64) -> Result<bool> {
        if self.credits == 0 {
            busy.store(false, Ordering::Release);
            return Ok(false);
        }
        if let Some((ctx, st, w, h)) = &self.sys {
            let r = unsafe {
                (|| -> Result<()> {
                    use windows::Win32::Graphics::Direct3D11::{D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ};
                    ctx.CopyResource(st, tex);
                    let mut m = D3D11_MAPPED_SUBRESOURCE::default();
                    ctx.Map(st, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
                    let (w, h) = (*w as usize, *h as usize);
                    let size = w * h * 3 / 2;
                    let buf = MFCreateMemoryBuffer(size as u32)?;
                    let mut dst: *mut u8 = std::ptr::null_mut();
                    buf.Lock(&mut dst, None, None)?;
                    let src = m.pData as *const u8;
                    for row in 0..(h + h / 2) {
                        std::ptr::copy_nonoverlapping(src.add(row * m.RowPitch as usize), dst.add(row * w), w);
                    }
                    buf.Unlock()?;
                    ctx.Unmap(st, 0);
                    buf.SetCurrentLength(size as u32)?;
                    let sample = MFCreateSample()?;
                    sample.AddBuffer(&buf)?;
                    sample.SetSampleTime(pts)?;
                    sample.SetSampleDuration(self.frame_dur)?;
                    self.mft.ProcessInput(0, &sample, 0)
                })()
            };
            busy.store(false, Ordering::Release);
            if let Err(e) = &r {
                self.push_err = hr(e);
            }
            r?;
            if self.events.is_none() {
                let log = self.log.clone();
                let mut got = std::mem::take(&mut self.sync_out);
                for _ in 0..16 {
                    let before = got.len();
                    self.pull(&mut got, &log)?;
                    if got.len() == before {
                        break;
                    }
                }
                self.sync_out = got;
            }
            self.credits -= 1;
        self.pushed += 1;
            return Ok(true);
        }
        let r = unsafe {
            (|| -> Result<()> {
                let buf = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, tex, 0, false)?;
                let tracked = MFCreateTrackedSample()?;
                let sample: IMFSample = tracked.cast()?;
                sample.AddBuffer(&buf)?;
                sample.SetSampleTime(pts)?;
                sample.SetSampleDuration(self.frame_dur)?;
                let cb: IMFAsyncCallback = Released(busy.clone()).into();
                tracked.SetAllocator(&cb, None)?;
                self.mft.ProcessInput(0, &sample, 0)
            })()
        };
        if let Err(e) = r {
            busy.store(false, Ordering::Release);
            self.push_err = hr(&e);
            return Err(e);
        }
        self.credits -= 1;
        self.pushed += 1;
        Ok(true)
    }

    fn pull(&mut self, out: &mut Vec<Packet>, log: &Log) -> Result<()> {
        unsafe {
            let own = if self.provides_samples {
                None
            } else {
                let s = MFCreateSample()?;
                s.AddBuffer(&MFCreateMemoryBuffer(self.out_size)?)?;
                Some(s)
            };
            let mut db = [MFT_OUTPUT_DATA_BUFFER { dwStreamID: 0, pSample: ManuallyDrop::new(own), dwStatus: 0, pEvents: ManuallyDrop::new(None) }];
            let mut status = 0u32;
            let r = self.mft.ProcessOutput(0, &mut db, &mut status);
            let [d] = db;
            let sample = ManuallyDrop::into_inner(d.pSample);
            drop(ManuallyDrop::into_inner(d.pEvents));
            match r {
                Ok(()) => {
                    if let Some(s) = sample {
                        out.push(packet_from(&s, self.frame_dur)?);
                    }
                    Ok(())
                }
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    let t = self.mft.GetOutputAvailableType(0, 0)?;
                    self.mft.SetOutputType(0, &t, 0)?;
                    log.line("Encoder: Ausgabe-Typ neu bestätigt");
                    Ok(())
                }
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(()),
                Err(e) => Err(e),
            }
        }
    }
}

impl Drop for VideoEncoder {
    fn drop(&mut self) {
        let log = self.log.clone();
        let mut sink = Vec::new();
        let _ = self.drain_for(&mut sink, &log, std::time::Duration::from_millis(1000));
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            if let Ok(s) = self.mft.cast::<IMFShutdown>() {
                let _ = s.Shutdown();
            }
            let _ = self.activate.ShutdownObject();
        }
        struct Grave(#[allow(dead_code)] IMFTransform, #[allow(dead_code)] IMFActivate, #[allow(dead_code)] Option<IMFMediaEventGenerator>, #[allow(dead_code)] Option<IMFDXGIDeviceManager>);
        unsafe impl Send for Grave {}
        let grave = Grave(self.mft.clone(), self.activate.clone(), self.events.clone(), self._mgr.clone());
        let _ = std::thread::Builder::new().name("lc-enc-ende".into()).spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(2));
            drop(grave);
        });
    }
}
fn color_tags(t: &IMFMediaType) {
    unsafe {
        let _ = t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32);
        let _ = t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32);
        let _ = t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32);
        let _ = t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32);
    }
}

#[implement(IMFAsyncCallback)]
struct Released(Arc<AtomicBool>);

impl IMFAsyncCallback_Impl for Released_Impl {
    fn GetParameters(&self, _flags: *mut u32, _queue: *mut u32) -> Result<()> {
        Err(windows::Win32::Foundation::E_NOTIMPL.into())
    }
    fn Invoke(&self, _r: windows::core::Ref<IMFAsyncResult>) -> Result<()> {
        self.0.store(false, Ordering::Release);
        Ok(())
    }
}

pub(super) unsafe fn packet_from(s: &IMFSample, default_dur: i64) -> Result<Packet> {
    let buf = s.ConvertToContiguousBuffer()?;
    let mut p: *mut u8 = std::ptr::null_mut();
    let mut len = 0u32;
    buf.Lock(&mut p, None, Some(&mut len))?;
    let data = std::slice::from_raw_parts(p, len as usize).to_vec();
    buf.Unlock()?;
    let pts = s.GetSampleTime().unwrap_or(0);
    let dur = s.GetSampleDuration().unwrap_or(default_dur);
    let key = s.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) == 1;
    Ok(Packet { pts, dur, key, data })
}
