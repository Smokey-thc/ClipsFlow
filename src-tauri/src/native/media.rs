use std::path::Path;

use windows::core::{Result, HSTRING};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};

use super::encoder::mf_startup;

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
const EOS: u32 = MF_SOURCE_READERF_ENDOFSTREAM.0 as u32;

fn at(step: &'static str) -> impl Fn(windows::core::Error) -> windows::core::Error {
    move |e| windows::core::Error::new(e.code(), format!("{step}: {}", e.message()))
}

fn init() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    mf_startup();
}

fn reader(path: &Path, decode_video: bool) -> Result<IMFSourceReader> {
    unsafe {
        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 2)?;
        let attrs = attrs.unwrap();
        if decode_video {
            attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
        }
        MFCreateSourceReaderFromURL(&HSTRING::from(crate::clips::plain_path(path).as_os_str()), &attrs)
    }
}

unsafe fn sample_bytes(s: &IMFSample) -> Result<Vec<u8>> {
    let buf = s.ConvertToContiguousBuffer()?;
    let mut p: *mut u8 = std::ptr::null_mut();
    let mut len = 0u32;
    buf.Lock(&mut p, None, Some(&mut len))?;
    let v = std::slice::from_raw_parts(p, len as usize).to_vec();
    buf.Unlock()?;
    Ok(v)
}

pub fn duration(path: &Path) -> Option<f64> {
    init();
    unsafe {
        let r = reader(path, false).ok()?;
        let v = r.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION).ok()?;
        let d = u64::try_from(&v).ok()? as f64 / 1e7;
        (d > 0.0).then_some(d)
    }
}

pub const WAVE_N: usize = 600;

pub fn waveform(video: &Path) -> std::result::Result<Vec<u8>, String> {
    let md = std::fs::metadata(video).map_err(|e| e.to_string())?;
    let stamp = format!("{}:{}", md.len(), md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0));
    let cache = crate::clips::meta_dir(video.parent().unwrap_or(Path::new("."))).join(format!("{}.wave", video.file_name().unwrap_or_default().to_string_lossy()));
    if let Ok(b) = std::fs::read(&cache) {
        if let Some(nl) = b.iter().position(|&c| c == b'\n') {
            if b[..nl] == *stamp.as_bytes() && b.len() - nl - 1 == WAVE_N {
                return Ok(b[nl + 1..].to_vec());
            }
        }
    }
    let w = compute_waveform(video)?;
    let mut out = stamp.into_bytes();
    out.push(b'\n');
    out.extend_from_slice(&w);
    let _ = std::fs::write(&cache, out);
    Ok(w)
}

fn compute_waveform(video: &Path) -> std::result::Result<Vec<u8>, String> {
    init();
    const RATE: u32 = 8_000;
    let dur = duration(video).ok_or("Länge unbekannt")?;
    let rms = (|| -> Result<Vec<f32>> {
        unsafe {
            let r = reader(video, false)?;
            r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            r.SetStreamSelection(AUDIO, true)?;
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)?;
            t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 1)?;
            t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
            t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 32)?;
            t.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
            t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, RATE * 4)?;
            r.SetCurrentMediaType(AUDIO, None, &t)?;
            let mut sum = vec![0f64; WAVE_N];
            let mut cnt = vec![0u32; WAVE_N];
            loop {
                let (mut flags, mut ts) = (0u32, 0i64);
                let mut s = None;
                r.ReadSample(AUDIO, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut s))?;
                if let Some(s) = s {
                    let base = ts.max(0) as f64 / 1e7;
                    let b = sample_bytes(&s)?;
                    for (k, c) in b.as_chunks::<4>().0.iter().enumerate() {
                        let v = f32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f64;
                        let t = base + k as f64 / RATE as f64;
                        let i = ((t / dur) * WAVE_N as f64) as usize;
                        if i < WAVE_N {
                            sum[i] += v * v;
                            cnt[i] += 1;
                        }
                    }
                }
                if flags & EOS != 0 {
                    break;
                }
            }
            Ok(sum.iter().zip(&cnt).map(|(s, c)| if *c > 0 { (s / *c as f64).sqrt() as f32 } else { 0.0 }).collect())
        }
    })()
    .map_err(|e| format!("Ton lesen: {}", super::hr(&e)))?;
    let db: Vec<f32> = rms.iter().map(|v| if *v > 1e-6 { 20.0 * v.log10() } else { -120.0 }).collect();
    let max = db.iter().cloned().fold(-120.0f32, f32::max);
    if max <= -90.0 {
        return Ok(vec![0; WAVE_N]);
    }
    Ok(db.iter().map(|d| (((d - (max - 45.0)) / 45.0).clamp(0.0, 1.0) * 255.0) as u8).collect())
}

pub fn thumbnail(video: &Path, out: &Path) -> std::result::Result<(), String> {
    init();
    (|| -> Result<()> {
        unsafe {
            let r = reader(video, true)?;
            r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            r.SetStreamSelection(VIDEO, true)?;
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            r.SetCurrentMediaType(VIDEO, None, &t).map_err(at("RGB32 anfordern"))?;
            let cur = r.GetCurrentMediaType(VIDEO)?;
            let size = cur.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let (w, h) = ((size >> 32) as u32, (size & 0xFFFF_FFFF) as u32);
            let mut best: Option<Vec<u8>> = None;
            for _ in 0..90 {
                let (mut flags, mut ts) = (0u32, 0i64);
                let mut s = None;
                r.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut s))?;
                if let Some(s) = s {
                    best = Some(sample_bytes(&s)?);
                    if ts >= 10_000_000 {
                        break;
                    }
                }
                if flags & EOS != 0 {
                    break;
                }
            }
            let px = best.ok_or_else(|| windows::core::Error::new(windows::Win32::Foundation::E_FAIL, "kein Bild dekodiert"))?;
            let stride = w * 4;
            if (px.len() as u32) < stride * h {
                return Err(windows::core::Error::new(windows::Win32::Foundation::E_FAIL, format!("Bildpuffer zu klein ({} < {})", px.len(), stride * h)));
            }
            let bottom_up = (cur.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(stride) as i32) < 0;
            let px = if bottom_up {
                let mut v = Vec::with_capacity(px.len());
                for row in (0..h as usize).rev() {
                    v.extend_from_slice(&px[row * stride as usize..(row + 1) * stride as usize]);
                }
                v
            } else {
                px
            };
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let bmp = wic.CreateBitmapFromMemory(w, h, &GUID_WICPixelFormat32bppBGR, stride, &px[..(stride * h) as usize])?;
            let (tw, th) = (480u32, ((h as u64 * 480 / w.max(1) as u64) as u32 & !1).max(2));
            let scaler = wic.CreateBitmapScaler()?;
            scaler.Initialize(&bmp, tw, th, WICBitmapInterpolationModeFant)?;
            let stream = wic.CreateStream()?;
            let tmp = out.with_extension("tmp.jpg");
            stream.InitializeFromFilename(&HSTRING::from(tmp.as_os_str()), 0x4000_0000 )?;
            let enc = wic.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())?;
            enc.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let mut frame = None;
            let mut props = None;
            enc.CreateNewFrame(&mut frame, &mut props)?;
            let frame = frame.unwrap();
            frame.Initialize(props.as_ref())?;
            frame.SetSize(tw, th)?;
            let mut fmt = GUID_WICPixelFormat24bppBGR;
            frame.SetPixelFormat(&mut fmt)?;
            let conv = wic.CreateFormatConverter()?;
            conv.Initialize(&scaler, &fmt, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
            frame.WriteSource(&conv, std::ptr::null())?;
            frame.Commit().map_err(at("JPG Bild"))?;
            enc.Commit().map_err(at("JPG speichern"))?;
            drop(frame);
            drop(conv);
            drop(enc);
            drop(stream);
            let _ = std::fs::remove_file(out);
            std::fs::rename(&tmp, out).map_err(|e| windows::core::Error::new(windows::Win32::Foundation::E_FAIL, format!("Umbenennen: {e}")))?;
            Ok(())
        }
    })()
    .map_err(|e| format!("Vorschaubild: {}", super::hr(&e)))
}

pub fn trim(input: &Path, start: f64, end: f64, out: &Path) -> std::result::Result<f64, String> {
    init();
    let to = |s: f64| (s * 10_000_000.0) as i64;
    (|| -> Result<f64> {
        unsafe {
            let r = reader(input, false).map_err(at("Datei öffnen"))?;
            r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            r.SetStreamSelection(VIDEO, true)?;
            let mut key_ts = 0i64;
            loop {
                let (mut flags, mut ts) = (0u32, 0i64);
                let mut s = None;
                r.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut s)).map_err(at("Keyframe suchen"))?;
                if let Some(s) = s {
                    if ts > to(start) {
                        break;
                    }
                    if s.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) == 1 {
                        key_ts = ts;
                    }
                }
                if flags & EOS != 0 {
                    break;
                }
            }
            drop(r);

            let r = reader(input, false).map_err(at("Datei öffnen"))?;
            r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            r.SetStreamSelection(VIDEO, true)?;
            let mut audio_streams: Vec<u32> = Vec::new();
            for i in 0..16u32 {
                let Ok(t) = r.GetNativeMediaType(i, 0) else { break };
                if t.GetGUID(&MF_MT_MAJOR_TYPE).map(|g| g == MFMediaType_Audio).unwrap_or(false) && audio_streams.len() < super::ring::MAX_AUDIO as usize && r.SetStreamSelection(i, true).is_ok() {
                    audio_streams.push(i);
                }
            }
            let vtype = r.GetNativeMediaType(VIDEO, 0).map_err(at("Videotyp lesen"))?;
            let size = vtype.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or((1920u64 << 32) | 1080);
            let (w, h) = ((size >> 32) as u32, (size & 0xFFFF_FFFF) as u32);
            let rate = audio_streams.first().and_then(|&i| r.GetNativeMediaType(i, 0).and_then(|t| t.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)).ok()).unwrap_or(48_000);
            let tmpdir = std::env::temp_dir().join(format!("clipsflow-trim-{}", std::process::id()));
            let mut ring = super::ring::Ring::new(&tmpdir, 1_000_000, 1).map_err(|e| windows::core::Error::new(windows::Win32::Foundation::E_FAIL, e.to_string()))?;
            let mut v_done = false;
            let mut a_done = vec![false; audio_streams.len()];
            let mut annexb = Vec::new();
            while !(v_done && a_done.iter().all(|d| *d)) {
                let (mut idx, mut flags, mut ts) = (0u32, 0u32, 0i64);
                let mut s = None;
                r.ReadSample(MF_SOURCE_READER_ANY_STREAM.0 as u32, 0, Some(&mut idx), Some(&mut flags), Some(&mut ts), Some(&mut s)).map_err(at("Lesen"))?;
                let is_video = idx == VIDEO || r.GetCurrentMediaType(idx).and_then(|t| t.GetGUID(&MF_MT_MAJOR_TYPE)).map(|g| g == MFMediaType_Video).unwrap_or(false);
                let a_pos = audio_streams.iter().position(|&i| i == idx);
                let mut done = |v: bool| {
                    if v {
                        v_done = true;
                    } else if let Some(k) = a_pos {
                        a_done[k] = true;
                    }
                };
                if flags & EOS != 0 {
                    done(is_video);
                }
                let Some(s) = s else { continue };
                if ts < key_ts {
                    continue;
                }
                if ts > to(end) {
                    done(is_video);
                    continue;
                }
                let data = sample_bytes(&s)?;
                let dur = s.GetSampleDuration().unwrap_or(0);
                let key = s.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) == 1;
                let push = if is_video {
                    to_annexb(&data, &mut annexb);
                    ring.push(super::ring::VIDEO, &super::Packet { pts: ts, dur, key, data: annexb.clone() })
                } else {
                    let track = super::ring::AUDIO + a_pos.unwrap_or(0) as u8;
                    ring.push(track, &super::Packet { pts: ts, dur, key: true, data })
                };
                push.map_err(|e| windows::core::Error::new(windows::Win32::Foundation::E_FAIL, e.to_string()))?;
            }
            let fail = |m: String| windows::core::Error::new(windows::Win32::Foundation::E_FAIL, m);
            let (video, audio) = ring.snapshot(1_000_000, None).map_err(|e| fail(e.to_string()))?;
            let (mut sps, mut pps) = (ring.sps.clone(), ring.pps.clone());
            if sps.is_empty() {
                if let Ok(n) = vtype.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER) {
                    let mut hdr = vec![0u8; n as usize];
                    if vtype.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut hdr, None).is_ok() {
                        if let Some((a, b)) = super::h264::param_sets(&hdr) {
                            sps = a;
                            pps = b;
                        }
                    }
                }
            }
            let mut reader = ring.reader();
            let tmp = out.with_extension("part.mp4");
            let info = super::mp4::write(&tmp, &video, &audio, &mut reader, &sps, &pps, w, h, rate).map_err(|e| fail(format!("MP4 schreiben: {e}")))?;
            drop(reader);
            drop(ring);
            let _ = std::fs::remove_dir_all(&tmpdir);
            let _ = std::fs::remove_file(out);
            std::fs::rename(&tmp, out).map_err(|e| fail(format!("Umbenennen: {e}")))?;
            Ok(info.duration)
        }    })()
    .map_err(|e| format!("Zuschneiden fehlgeschlagen: {}", super::hr(&e)))
}

fn to_annexb(data: &[u8], out: &mut Vec<u8>) {
    out.clear();
    if data.starts_with(&[0, 0, 0, 1]) || data.starts_with(&[0, 0, 1]) {
        out.extend_from_slice(data);
        return;
    }
    let mut i = 0;
    while i + 4 <= data.len() {
        let n = u32::from_be_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]) as usize;
        i += 4;
        if n == 0 || i + n > data.len() {
            break;
        }
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(&data[i..i + n]);
        i += n;
    }
}

pub fn convert_sound(input: &Path, out: &Path) -> std::result::Result<(), String> {
    init();
    const RATE: u32 = 44_100;
    let samples = (|| -> Result<Vec<f32>> {
        unsafe {
            let r = reader(input, false)?;
            r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            r.SetStreamSelection(AUDIO, true)?;
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)?;
            t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 1)?;
            t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
            t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 32)?;
            t.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
            t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, RATE * 4)?;
            r.SetCurrentMediaType(AUDIO, None, &t)?;
            let mut out = Vec::new();
            while out.len() < (RATE * 3) as usize {
                let mut flags = 0u32;
                let mut s = None;
                r.ReadSample(AUDIO, 0, None, Some(&mut flags), None, Some(&mut s))?;
                if let Some(s) = s {
                    let b = sample_bytes(&s)?;
                    out.extend(b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])));
                }
                if flags & EOS != 0 {
                    break;
                }
            }
            out.truncate((RATE * 3) as usize);
            Ok(out)
        }
    })()
    .map_err(|_| "Die Datei konnte nicht als Sound gelesen werden (MP3, WAV, M4A, MP4 … gehen).".to_string())?;
    if samples.len() < (RATE / 20) as usize {
        return Err("Die Datei enthält keinen hörbaren Ton.".into());
    }
    let pcm = shape_sound(&samples, RATE);
    let mut wav = Vec::with_capacity(44 + pcm.len() * 2);
    let data_len = (pcm.len() * 2) as u32;
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for s in pcm {
        wav.extend_from_slice(&s.to_le_bytes());
    }
    let tmp = out.with_extension("tmp.wav");
    std::fs::write(&tmp, wav).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, out).map_err(|e| e.to_string())
}

fn shape_sound(x: &[f32], rate: u32) -> Vec<i16> {
    let rms = (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt().max(1e-6);
    let peak = x.iter().fold(0f32, |m, v| m.max(v.abs())).max(1e-6);
    let target_rms = 10f32.powf(-18.0 / 20.0);
    let max_peak = 10f32.powf(-1.5 / 20.0);
    let gain = (target_rms / rms).min(max_peak / peak);
    let fade = (rate as f32 * 0.25) as usize;
    let n = x.len();
    x.iter()
        .enumerate()
        .map(|(i, v)| {
            let f = if i + fade > n { (n - i) as f32 / fade as f32 } else { 1.0 };
            ((v * gain * f).clamp(-1.0, 1.0) * 32767.0) as i16
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn shape_limits_and_fades() {
        let x: Vec<f32> = (0..44100).map(|i| (i as f32 * 0.05).sin() * 0.01).collect();
        let y = super::shape_sound(&x, 44100);
        let peak = y.iter().map(|v| v.unsigned_abs()).max().unwrap();
        assert!(peak <= (32767.0 * 10f32.powf(-1.5 / 20.0)) as u16 + 1, "Spitze begrenzt");
        assert!(peak > 3000, "leiser Ton wurde lauter gemacht");
        assert!(y.last().unwrap().unsigned_abs() < 200, "Ende ausgeblendet");
    }
}
