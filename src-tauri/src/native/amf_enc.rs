use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;

use super::amf::{self, Variant, AMF_EOF, AMF_INPUT_FULL, AMF_OK, AMF_REPEAT};
use super::gpu::Gpu;
use super::{Log, Packet};

pub struct AmfEncoder {
    _rt: amf::Runtime,
    ctx: *mut c_void,
    comp: *mut c_void,
    pending: VecDeque<(*mut c_void, Arc<AtomicBool>)>,
    frame_dur: i64,
    pub qp: u64,
    base_qp: u64,
    last_up: Instant,
    last_down: Instant,
    pub mode: String,
    submitted: u64,
    outputs: u64,
    last_err: String,
}

unsafe impl Send for AmfEncoder {}

impl AmfEncoder {
    pub fn new(gpu: &Gpu, w: u32, h: u32, fps: u32, cq: u32, log: &Log) -> Result<Self, String> {
        let rt = amf::Runtime::load()?;
        unsafe {
            let ctx = rt.create_context().map_err(|r| format!("AMF-Kontext: {}", amf::result_name(r)))?;
            let r = amf::ctx_init_dx11(ctx, gpu.device.as_raw());
            if r != AMF_OK {
                amf::release(ctx);
                return Err(format!("AMF InitDX11: {}", amf::result_name(r)));
            }
            let comp = match rt.create_component(ctx, "AMFVideoEncoderVCE_AVC") {
                Ok(c) => c,
                Err(r) => {
                    amf::ctx_terminate(ctx);
                    amf::release(ctx);
                    return Err(format!("AMF H.264-Encoder: {}", amf::result_name(r)));
                }
            };
            let qp = std::env::var("LC_NATIVE_QP").ok().and_then(|v| v.parse().ok()).unwrap_or((cq as u64).saturating_sub(4).max(8));
            let gop = (fps * 4) as i64;
            let props = [
                ("Usage", Variant::int(0)),
                ("Profile", Variant::int(100)),
                ("FrameSize", Variant::size(w as i32, h as i32)),
                ("FrameRate", Variant::rate(fps, 1)),
                ("QualityPreset", Variant::int(2)),
                ("RateControlMethod", Variant::int(0)),
                ("QPI", Variant::int(qp as i64)),
                ("QPP", Variant::int(qp as i64)),
                ("QPB", Variant::int(qp as i64 + 2)),
                ("IDRPeriod", Variant::int(gop)),
                ("HeaderInsertionSpacing", Variant::int(gop)),
                ("BPicturesPattern", Variant::int(0)),
                ("LowLatencyInternal", Variant::boolean(false)),
            ];
            let mut bad = Vec::new();
            for (n, v) in props {
                let r = amf::set_property(comp, n, v);
                if r != AMF_OK {
                    bad.push(format!("{n}: {}", amf::result_name(r)));
                }
            }
            let r = amf::comp_init(comp, amf::SURFACE_NV12, w as i32, h as i32);
            if r != AMF_OK {
                amf::release(comp);
                amf::ctx_terminate(ctx);
                amf::release(ctx);
                return Err(format!("AMF Init: {}", amf::result_name(r)));
            }
            let mode = format!(
                "AMF {} · H.264 High, feste Qualität QP {qp}, Keyframe alle {gop} Bilder, direkt GPU{}",
                amf::version_text(rt.version),
                if bad.is_empty() { String::new() } else { format!(" · nicht gesetzt: {}", bad.join(", ")) }
            );
            log.line(&format!("Encoder bereit: AMD AMF ({}) {w}×{h} @ {fps} · {mode}", rt.path));
            Ok(Self {
                _rt: rt,
                ctx,
                comp,
                pending: VecDeque::new(),
                frame_dur: 10_000_000 / fps as i64,
                qp,
                base_qp: qp,
                last_up: Instant::now() - Duration::from_secs(10),
                last_down: Instant::now(),
                mode,
                submitted: 0,
                outputs: 0,
                last_err: String::new(),
            })
        }
    }

    pub fn push(&mut self, tex: &ID3D11Texture2D, busy: Arc<AtomicBool>, pts: i64) -> Result<bool, String> {
        unsafe {
            let surf = match amf::ctx_surface_from_dx11(self.ctx, tex.as_raw()) {
                Ok(s) => s,
                Err(r) => {
                    busy.store(false, Ordering::Release);
                    return Err(format!("AMF-Oberfläche: {}", amf::result_name(r)));
                }
            };
            amf::data_set_pts(surf, pts);
            amf::data_set_duration(surf, self.frame_dur);
            let r = amf::comp_submit(self.comp, surf);
            if r == AMF_OK {
                self.pending.push_back((surf, busy));
                self.submitted += 1;
                Ok(true)
            } else {
                amf::release(surf);
                busy.store(false, Ordering::Release);
                if r == AMF_INPUT_FULL {
                    Ok(false)
                } else {
                    self.last_err = amf::result_name(r);
                    Err(format!("AMF SubmitInput: {}", amf::result_name(r)))
                }
            }
        }
    }

    pub fn poll(&mut self, out: &mut Vec<Packet>) -> Result<(), String> {
        unsafe {
            loop {
                let (r, d) = amf::comp_query(self.comp);
                if r == AMF_OK && !d.is_null() {
                    let pts = amf::data_get_pts(d);
                    let key = amf::get_property(d, "OutputDataType").map(|v| v.v[0] as i64 == 0).unwrap_or(false);
                    let bytes = match amf::query_interface(d, &amf::IID_BUFFER) {
                        Ok(b) => {
                            let v = amf::buffer_bytes(b);
                            amf::release(b);
                            v
                        }
                        Err(e) => {
                            amf::release(d);
                            return Err(format!("AMF-Ausgabe: {}", amf::result_name(e)));
                        }
                    };
                    amf::release(d);
                    if let Some((s, busy)) = self.pending.pop_front() {
                        amf::release(s);
                        busy.store(false, Ordering::Release);
                    }
                    self.outputs += 1;
                    if !bytes.is_empty() {
                        out.push(Packet { pts, dur: self.frame_dur, key, data: bytes });
                    }
                    continue;
                }
                if r == AMF_OK || r == AMF_REPEAT || r == AMF_EOF {
                    return Ok(());
                }
                self.last_err = amf::result_name(r);
                return Err(format!("AMF QueryOutput: {}", amf::result_name(r)));
            }
        }
    }

    pub fn regulate(&mut self, bits_last_sec: u64, cap_bps: u64, log: &Log) {
        let now = Instant::now();
        let want = if bits_last_sec > cap_bps {
            let over = bits_last_sec as f64 / cap_bps as f64;
            self.last_up = now;
            (self.qp + (over.log2() * 6.0).ceil().clamp(1.0, 3.0) as u64).min(self.base_qp + 16).min(45)
        } else if bits_last_sec < cap_bps * 70 / 100 && self.qp > self.base_qp && now.duration_since(self.last_up) > Duration::from_millis(1500) && now.duration_since(self.last_down) > Duration::from_millis(500) {
            self.last_down = now;
            self.qp - 1
        } else {
            self.qp
        };
        if want == self.qp {
            return;
        }
        unsafe {
            let a = amf::set_property(self.comp, "QPI", Variant::int(want as i64));
            let b = amf::set_property(self.comp, "QPP", Variant::int(want as i64));
            if a == AMF_OK && b == AMF_OK {
                self.qp = want;
            } else {
                log.line(&format!("AMF: QP-Regelung nicht möglich ({}) – Bitrate ohne Deckel", amf::result_name(if a != AMF_OK { a } else { b })));
                self.base_qp = 99;
            }
        }
    }

    pub fn diag(&self) -> String {
        format!("AMF: {} Bilder übergeben, {} Pakete, {} offen, letzter Fehler {}", self.submitted, self.outputs, self.pending.len(), if self.last_err.is_empty() { "–" } else { &self.last_err })
    }
}

impl Drop for AmfEncoder {
    fn drop(&mut self) {
        unsafe {
            let _ = amf::comp_drain(self.comp);
            let t = Instant::now();
            while t.elapsed() < Duration::from_millis(500) {
                let (r, d) = amf::comp_query(self.comp);
                if !d.is_null() {
                    amf::release(d);
                }
                if r == AMF_EOF || (r != AMF_OK && r != AMF_REPEAT) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            for (s, busy) in self.pending.drain(..) {
                amf::release(s);
                busy.store(false, Ordering::Release);
            }
            amf::comp_terminate(self.comp);
            amf::release(self.comp);
            amf::ctx_terminate(self.ctx);
            amf::release(self.ctx);
        }
    }
}
