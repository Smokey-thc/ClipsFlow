use std::path::Path;
use std::time::{Duration, Instant};

use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::Foundation::POINT;

use super::amf::{self, Variant, AMF_EOF, AMF_INPUT_FULL, AMF_OK, AMF_REPEAT};
use super::Log;

pub fn run(out: &Path) {
    let log = Log::new(out);
    log.line(&format!("===== Clips Flow {} · Encoder-Diagnose =====", env!("CARGO_PKG_VERSION")));
    if let Ok(o) = std::process::Command::new("cmd").args(["/C", "ver"]).output() {
        log.line(&format!("Windows: {}", String::from_utf8_lossy(&o.stdout).trim()));
    }
    for (i, m) in crate::display::monitors().iter().enumerate() {
        log.line(&format!("Monitor: {} · Gerät {} · nativ {:?}", m.label(i), m.device, m.native));
    }
    super::log_system(&log);
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    super::encoder::mf_startup();
    amf_tests(&log);
    log.line("===== Diagnose fertig =====");
}

fn amf_tests(log: &Log) {
    log.line("--- AMF (direkter AMD-Encoder) ---");
    let rt = match amf::Runtime::load() {
        Ok(r) => r,
        Err(e) => {
            log.line(&format!("AMF: {e}"));
            return;
        }
    };
    log.line(&format!("AMF geladen: {} · Version {}", rt.path, amf::version_text(rt.version)));
    let mon = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    let gpu = match super::gpu::create(mon, log) {
        Ok(g) => g,
        Err(e) => {
            log.line(&format!("D3D11-Gerät: {}", super::hr(&e)));
            return;
        }
    };
    let (w, h, fps) = (1920u32, 1080u32, 60u32);
    let mut conv = match super::convert::Converter::new(&gpu, w, h, fps, true, log) {
        Ok(c) => c,
        Err(e) => {
            log.line(&format!("Umrechnung: {}", super::hr(&e)));
            return;
        }
    };
    let src = match bgra_texture(&gpu, w, h) {
        Ok(t) => t,
        Err(e) => {
            log.line(&format!("Testbild: {}", super::hr(&e)));
            return;
        }
    };
    let variants: [(&str, &str, i64, i64, bool); 6] = [
        ("H.264 · Transcoding · CQP", "AMFVideoEncoderVCE_AVC", 0, 0, false),
        ("H.264 · Transcoding · 2 B-Frames", "AMFVideoEncoderVCE_AVC", 0, 2, false),
        ("H.264 · Low-Latency", "AMFVideoEncoderVCE_AVC", 2, 0, true),
        ("H.264 · High-Quality", "AMFVideoEncoderVCE_AVC", 4, 0, false),
        ("HEVC · Transcoding", "AMFVideoEncoderHW_HEVC", 0, 0, false),
        ("AV1 · Transcoding", "AMFVideoEncoderHW_AV1", 0, 0, false),
    ];
    for (name, comp, usage, bframes, ll) in variants {
        log.line(&format!("· Test {name} ({comp})"));
        match encode_test(&rt, &gpu, &mut conv, &src, comp, usage, bframes, ll, w, h, fps, log) {
            Ok(s) => log.line(&format!("  ERGEBNIS {name}: {s}")),
            Err(e) => log.line(&format!("  FEHLER {name}: {e}")),
        }
    }
}

fn bgra_texture(gpu: &super::gpu::Gpu, w: u32, h: u32) -> windows::core::Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut t = None;
    unsafe { gpu.device.CreateTexture2D(&desc, None, Some(&mut t))? };
    Ok(t.unwrap())
}

fn fill(gpu: &super::gpu::Gpu, tex: &ID3D11Texture2D, w: u32, h: u32, k: u32, buf: &mut Vec<u8>) {
    buf.resize((w * h * 4) as usize, 0);
    let bar = (k * 24) % w;
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let on = x >= bar && x < bar + 120;
            buf[i] = if on { 255 } else { (x * 255 / w) as u8 };
            buf[i + 1] = if on { 255 } else { (y * 255 / h) as u8 };
            buf[i + 2] = if on { 255 } else { ((x + y + k * 8) % 256) as u8 };
            buf[i + 3] = 255;
        }
    }
    unsafe { gpu.ctx.UpdateSubresource(tex, 0, None, buf.as_ptr() as _, w * 4, 0) };
}

#[allow(clippy::too_many_arguments)]
fn encode_test(
    rt: &amf::Runtime,
    gpu: &super::gpu::Gpu,
    conv: &mut super::convert::Converter,
    src: &ID3D11Texture2D,
    comp: &str,
    usage: i64,
    bframes: i64,
    ll: bool,
    w: u32,
    h: u32,
    fps: u32,
    log: &Log,
) -> Result<String, String> {
    unsafe {
        let ctx = rt.create_context().map_err(|r| format!("CreateContext: {}", amf::result_name(r)))?;
        let r = amf::ctx_init_dx11(ctx, gpu.device.as_raw());
        log.line(&format!("  InitDX11: {}", amf::result_name(r)));
        if r != AMF_OK {
            amf::release(ctx);
            return Err(format!("InitDX11 {}", amf::result_name(r)));
        }
        let enc = match rt.create_component(ctx, comp) {
            Ok(e) => e,
            Err(r) => {
                amf::ctx_terminate(ctx);
                amf::release(ctx);
                return Err(format!("CreateComponent: {}", amf::result_name(r)));
            }
        };
        let gop = (fps * 4) as i64;
        let avc = comp.contains("AVC");
        let hevc = comp.contains("HEVC");
        let props: Vec<(String, Variant)> = if avc {
            vec![
                ("Usage".into(), Variant::int(usage)),
                ("Profile".into(), Variant::int(100)),
                ("FrameSize".into(), Variant::size(w as i32, h as i32)),
                ("FrameRate".into(), Variant::rate(fps, 1)),
                ("QualityPreset".into(), Variant::int(2)),
                ("RateControlMethod".into(), Variant::int(0)),
                ("QPI".into(), Variant::int(14)),
                ("QPP".into(), Variant::int(16)),
                ("QPB".into(), Variant::int(18)),
                ("IDRPeriod".into(), Variant::int(gop)),
                ("HeaderInsertionSpacing".into(), Variant::int(gop)),
                ("BPicturesPattern".into(), Variant::int(bframes)),
                ("LowLatencyInternal".into(), Variant::boolean(ll)),
            ]
        } else if hevc {
            vec![
                ("HevcUsage".into(), Variant::int(usage)),
                ("HevcFrameSize".into(), Variant::size(w as i32, h as i32)),
                ("HevcFrameRate".into(), Variant::rate(fps, 1)),
                ("HevcQualityPreset".into(), Variant::int(0)),
                ("HevcRateControlMethod".into(), Variant::int(0)),
                ("HevcQP_I".into(), Variant::int(16)),
                ("HevcQP_P".into(), Variant::int(18)),
                ("HevcGOPSize".into(), Variant::int(gop)),
            ]
        } else {
            vec![
                ("Av1Usage".into(), Variant::int(usage)),
                ("Av1FrameSize".into(), Variant::size(w as i32, h as i32)),
                ("Av1FrameRate".into(), Variant::rate(fps, 1)),
                ("Av1RateControlMethod".into(), Variant::int(0)),
                ("Av1QIndex_Intra".into(), Variant::int(60)),
                ("Av1QIndex_Inter".into(), Variant::int(70)),
                ("Av1GOPSize".into(), Variant::int(gop)),
            ]
        };
        let mut set_log = Vec::new();
        for (n, v) in &props {
            let r = amf::set_property(enc, n, *v);
            set_log.push(format!("{n}={}", if r == AMF_OK { "ok".into() } else { amf::result_name(r) }));
        }
        log.line(&format!("  Eigenschaften: {}", set_log.join(", ")));
        let t_init = Instant::now();
        let r = amf::comp_init(enc, amf::SURFACE_NV12, w as i32, h as i32);
        log.line(&format!("  Init NV12 {w}×{h}: {} in {} ms", amf::result_name(r), t_init.elapsed().as_millis()));
        if r != AMF_OK {
            amf::release(enc);
            amf::ctx_terminate(ctx);
            amf::release(ctx);
            return Err(format!("Init {}", amf::result_name(r)));
        }
        let frames = 120u32;
        let dur = 10_000_000i64 / fps as i64;
        let mut buf = Vec::new();
        let (mut out_n, mut out_bytes, mut keys, mut errs) = (0u32, 0usize, 0u32, Vec::<String>::new());
        let mut first_out: Option<(u32, Vec<u8>)> = None;
        let mut submitted = 0u32;
        let t0 = Instant::now();
        let mut pending: Vec<*mut std::ffi::c_void> = Vec::new();
        let mut drain_out = |enc: *mut std::ffi::c_void, submitted: u32, out_n: &mut u32, out_bytes: &mut usize, keys: &mut u32, first_out: &mut Option<(u32, Vec<u8>)>, errs: &mut Vec<String>| {
            loop {
                let (r, d) = amf::comp_query(enc);
                if r == AMF_OK && !d.is_null() {
                    match amf::query_interface(d, &amf::IID_BUFFER) {
                        Ok(b) => {
                            let bytes = amf::buffer_bytes(b);
                            let kind = amf::get_property(d, "OutputDataType").map(|v| v.v[0] as i64).unwrap_or(-1);
                            let kind = if kind < 0 { amf::get_property(d, "HevcOutputDataType").or_else(|| amf::get_property(d, "Av1OutputFrameType")).map(|v| v.v[0] as i64).unwrap_or(-1) } else { kind };
                            if kind == 0 {
                                *keys += 1;
                            }
                            *out_n += 1;
                            *out_bytes += bytes.len();
                            if first_out.is_none() {
                                *first_out = Some((submitted, bytes));
                            }
                            amf::release(b);
                        }
                        Err(e) => errs.push(format!("QueryInterface(Buffer) {}", amf::result_name(e))),
                    }
                    amf::release(d);
                    continue;
                }
                if r != AMF_OK && r != AMF_REPEAT && r != AMF_EOF {
                    errs.push(format!("QueryOutput {}", amf::result_name(r)));
                }
                break r;
            }
        };
        for k in 0..frames {
            fill(gpu, src, w, h, k, &mut buf);
            let nv12 = match conv.convert(src, w, h, None, log) {
                Ok(Some((t, busy))) => {
                    busy.store(false, std::sync::atomic::Ordering::Release);
                    t
                }
                Ok(None) => {
                    errs.push("kein NV12-Platz".into());
                    continue;
                }
                Err(e) => return Err(format!("Umrechnung {}", super::hr(&e))),
            };
            let surf = match amf::ctx_surface_from_dx11(ctx, nv12.as_raw()) {
                Ok(s) => s,
                Err(r) => {
                    errs.push(format!("CreateSurfaceFromDX11Native {}", amf::result_name(r)));
                    break;
                }
            };
            amf::data_set_pts(surf, k as i64 * dur);
            amf::data_set_duration(surf, dur);
            let mut tries = 0;
            loop {
                let r = amf::comp_submit(enc, surf);
                if r == AMF_OK {
                    submitted += 1;
                    break;
                }
                if r == AMF_INPUT_FULL && tries < 200 {
                    tries += 1;
                    drain_out(enc, submitted, &mut out_n, &mut out_bytes, &mut keys, &mut first_out, &mut errs);
                    std::thread::sleep(Duration::from_millis(1));
                    continue;
                }
                errs.push(format!("SubmitInput {}", amf::result_name(r)));
                break;
            }
            pending.push(surf);
            drain_out(enc, submitted, &mut out_n, &mut out_bytes, &mut keys, &mut first_out, &mut errs);
            if errs.len() > 20 {
                break;
            }
        }
        let r = amf::comp_drain(enc);
        let t_drain = Instant::now();
        loop {
            let r = drain_out(enc, submitted, &mut out_n, &mut out_bytes, &mut keys, &mut first_out, &mut errs);
            if r == AMF_EOF || t_drain.elapsed() > Duration::from_secs(5) {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let secs = t0.elapsed().as_secs_f64();
        for s in pending {
            amf::release(s);
        }
        amf::comp_terminate(enc);
        amf::release(enc);
        amf::ctx_terminate(ctx);
        amf::release(ctx);
        let head = first_out
            .as_ref()
            .map(|(at, b)| format!("erstes Paket nach {at} Eingaben, {} Bytes, Anfang {}", b.len(), b.iter().take(24).map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")))
            .unwrap_or_else(|| "KEIN Paket".into());
        Ok(format!(
            "{submitted}/{frames} eingegeben, {out_n} Pakete, {:.1} MB ({:.1} Mbit/s bei {fps} FPS), Keyframes {keys}, {:.0} Bilder/s, Drain {} · {head}{}",
            out_bytes as f64 / 1_048_576.0,
            out_bytes as f64 * 8.0 / (frames as f64 / fps as f64) / 1e6,
            submitted as f64 / secs,
            amf::result_name(r),
            if errs.is_empty() { String::new() } else { format!(" · Fehler: {}", errs.iter().take(6).cloned().collect::<Vec<_>>().join("; ")) }
        ))
    }
}

pub fn stretch_test(out: &Path) -> Result<(), String> {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let log = Log::new(&out.with_extension("log"));
    let mon = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    let gpu = super::gpu::create(mon, &log).map_err(|e| super::hr(&e))?;
    let (iw, ih, ow, oh) = (1440u32, 1080u32, 1920u32, 1080u32);
    let src = bgra_texture(&gpu, iw, ih).map_err(|e| super::hr(&e))?;
    let mut buf = vec![0u8; (iw * ih * 4) as usize];
    for y in 0..ih {
        for x in 0..iw {
            let i = ((y * iw + x) * 4) as usize;
            let v = if y < 360 { if (x / 2) % 2 == 0 { 230 } else { 30 } } else if y < 720 { if ((x / 8) + (y / 8)) % 2 == 0 { 220 } else { 40 } } else if (x % 24) < 3 || (y % 24) < 3 { 240 } else { 25 };
            buf[i] = v;
            buf[i + 1] = v;
            buf[i + 2] = v;
            buf[i + 3] = 255;
        }
    }
    unsafe { gpu.ctx.UpdateSubresource(&src, 0, None, buf.as_ptr() as _, iw * 4, 0) };
    let mut conv = super::convert::Converter::new(&gpu, ow, oh, 60, false, &log).map_err(|e| super::hr(&e))?;
    let (nv12, _) = conv.convert(&src, iw, ih, None, &log).map_err(|e| super::hr(&e))?.ok_or("kein Platz")?;
    unsafe {
        let mut d = D3D11_TEXTURE2D_DESC::default();
        nv12.GetDesc(&mut d);
        d.Usage = D3D11_USAGE_STAGING;
        d.BindFlags = 0;
        d.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        d.MiscFlags = 0;
        let mut st = None;
        gpu.device.CreateTexture2D(&d, None, Some(&mut st)).map_err(|e| super::hr(&e))?;
        let st = st.unwrap();
        gpu.ctx.CopyResource(&st, &nv12);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        gpu.ctx.Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut m)).map_err(|e| super::hr(&e))?;
        let mut pgm = format!("P5\n{ow} {oh}\n255\n").into_bytes();
        for y in 0..oh as usize {
            pgm.extend_from_slice(std::slice::from_raw_parts((m.pData as *const u8).add(y * m.RowPitch as usize), ow as usize));
        }
        gpu.ctx.Unmap(&st, 0);
        std::fs::write(out, pgm).map_err(|e| e.to_string())?;
    }
    Ok(())
}
