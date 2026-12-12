use std::mem::ManuallyDrop;

use windows::core::Result;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;

use super::encoder::{mf_startup, packet_from};
use super::{hr, Log, Packet};

pub struct AacEncoder {
    mft: IMFTransform,
    rate: u32,
    out_size: u32,
    frames_in: u64,
}

impl AacEncoder {
    pub fn new(rate: u32, log: &Log) -> std::result::Result<Self, String> {
        mf_startup();
        unsafe {
            let inp = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Audio, guidSubtype: MFAudioFormat_PCM };
            let out = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Audio, guidSubtype: MFAudioFormat_AAC };
            let mut arr: *mut Option<IMFActivate> = std::ptr::null_mut();
            let mut n = 0u32;
            MFTEnumEx(MFT_CATEGORY_AUDIO_ENCODER, MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER, Some(&inp), Some(&out), &mut arr, &mut n)
                .map_err(|e| format!("AAC-Suche: {}", hr(&e)))?;
            let mut acts = Vec::new();
            for i in 0..n as usize {
                if let Some(a) = std::ptr::read(arr.add(i)) {
                    acts.push(a);
                }
            }
            if !arr.is_null() {
                CoTaskMemFree(Some(arr as _));
            }
            let a = acts.first().ok_or("Kein AAC-Encoder in Windows gefunden (N-Edition ohne Media Feature Pack?)")?;
            let mft: IMFTransform = a.ActivateObject().map_err(|e| format!("AAC aktivieren: {}", hr(&e)))?;

            let o = MFCreateMediaType().map_err(|e| hr(&e))?;
            let s = |r: Result<()>| r.map_err(|e| format!("AAC-Typ: {}", hr(&e)));
            s(o.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio))?;
            s(o.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC))?;
            s(o.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16))?;
            s(o.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, rate))?;
            s(o.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2))?;
            s(o.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 20_000))?;
            s(o.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0))?;
            s(mft.SetOutputType(0, &o, 0))?;

            let i = MFCreateMediaType().map_err(|e| hr(&e))?;
            s(i.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio))?;
            s(i.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM))?;
            s(i.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16))?;
            s(i.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, rate))?;
            s(i.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2))?;
            s(i.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4))?;
            s(i.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, rate * 4))?;
            s(mft.SetInputType(0, &i, 0))?;
            let info = mft.GetOutputStreamInfo(0).map_err(|e| hr(&e))?;
            let _ = mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
            let _ = mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);
            log.line(&format!("AAC-Encoder bereit: {rate} Hz, Stereo, 160 kbit/s"));
            Ok(Self { mft, rate, out_size: info.cbSize.max(8192), frames_in: 0 })
        }
    }

    pub fn encode(&mut self, samples: &[f32], out: &mut Vec<Packet>) -> Result<()> {
        if samples.is_empty() {
            return Ok(());
        }
        let frames = (samples.len() / 2) as u64;
        unsafe {
            let bytes = samples.len() as u32 * 2;
            let buf = MFCreateMemoryBuffer(bytes)?;
            let mut p: *mut u8 = std::ptr::null_mut();
            buf.Lock(&mut p, None, None)?;
            let dst = std::slice::from_raw_parts_mut(p as *mut i16, samples.len());
            for (d, s) in dst.iter_mut().zip(samples) {
                *d = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
            }
            buf.Unlock()?;
            buf.SetCurrentLength(bytes)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buf)?;
            sample.SetSampleTime((self.frames_in * 10_000_000 / self.rate as u64) as i64)?;
            sample.SetSampleDuration((frames * 10_000_000 / self.rate as u64) as i64)?;
            self.mft.ProcessInput(0, &sample, 0)?;
            self.frames_in += frames;
            loop {
                let s = MFCreateSample()?;
                s.AddBuffer(&MFCreateMemoryBuffer(self.out_size)?)?;
                let mut db = [MFT_OUTPUT_DATA_BUFFER { dwStreamID: 0, pSample: ManuallyDrop::new(Some(s)), dwStatus: 0, pEvents: ManuallyDrop::new(None) }];
                let mut status = 0u32;
                let r = self.mft.ProcessOutput(0, &mut db, &mut status);
                let [d] = db;
                let s = ManuallyDrop::into_inner(d.pSample);
                drop(ManuallyDrop::into_inner(d.pEvents));
                match r {
                    Ok(()) => {
                        if let Some(s) = s {
                            let mut pk = packet_from(&s, 1024 * 10_000_000 / self.rate as i64)?;
                            pk.key = true;
                            if !pk.data.is_empty() {
                                out.push(pk);
                            }
                        }
                    }
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => break,
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(())
    }
}

pub fn audio_specific_config(rate: u32) -> [u8; 2] {
    let idx: u8 = match rate {
        96000 => 0,
        88200 => 1,
        64000 => 2,
        48000 => 3,
        44100 => 4,
        32000 => 5,
        24000 => 6,
        22050 => 7,
        16000 => 8,
        _ => 3,
    };
    [(2 << 3) | (idx >> 1), ((idx & 1) << 7) | (2 << 3)]
}
