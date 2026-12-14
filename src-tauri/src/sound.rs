use std::{path::Path, sync::Mutex};
use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

pub const PRESETS: &[(&str, &str)] = &[("pling", "Pling"), ("ping", "Ping"), ("chime", "Glocke"), ("click", "Klick"), ("pop", "Pop")];

static SLOT: Mutex<Option<(String, Vec<u8>)>> = Mutex::new(None);

const RATE: u32 = 44_100;

fn tones(id: &str) -> &'static [(f32, f32)] {
    match id {
        "ping" => &[(1318.5, 240.0)],
        "chime" => &[(784.0, 90.0), (988.0, 90.0), (1318.5, 230.0)],
        "click" => &[(2200.0, 28.0)],
        "pop" => &[(520.0, 45.0), (780.0, 70.0)],
        "error" => &[(330.0, 110.0), (247.0, 160.0)],
        _ => &[(988.0, 70.0), (1480.0, 140.0)],
    }
}

fn synth(tones: &[(f32, f32)], gain: f32) -> Vec<u8> {
    let mut samples: Vec<i16> = Vec::new();
    for &(freq, ms) in tones {
        let n = (RATE as f32 * ms / 1000.0) as usize;
        for i in 0..n {
            let t = i as f32 / RATE as f32;
            let attack = (i as f32 / (RATE as f32 * 0.004)).min(1.0);
            let release = ((n - i) as f32 / n as f32).powf(1.6);
            let s = (2.0 * std::f32::consts::PI * freq * t).sin() * 0.85 + (4.0 * std::f32::consts::PI * freq * t).sin() * 0.15;
            samples.push(((s * attack * release * 0.22 * gain).clamp(-1.0, 1.0) * i16::MAX as f32) as i16);
        }
    }
    let mut b = header((samples.len() * 2) as u32);
    for s in samples {
        b.extend_from_slice(&s.to_le_bytes());
    }
    b
}

fn header(data_len: u32) -> Vec<u8> {
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&RATE.to_le_bytes());
    b.extend_from_slice(&(RATE * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    b
}

fn load_custom(path: &Path, gain: f32) -> Option<Vec<u8>> {
    let raw = std::fs::read(path).ok()?;
    if raw.len() < 12 || &raw[0..4] != b"RIFF" || &raw[8..12] != b"WAVE" {
        return None;
    }
    let mut i = 12;
    while i + 8 <= raw.len() {
        let id = &raw[i..i + 4];
        let len = u32::from_le_bytes(raw[i + 4..i + 8].try_into().ok()?) as usize;
        let start = i + 8;
        if id == b"data" {
            let data = &raw[start..(start + len).min(raw.len())];
            let mut b = header((data.len() / 2 * 2) as u32);
            for c in data.as_chunks::<2>().0 {
                let s = i16::from_le_bytes([c[0], c[1]]) as f32 * gain;
                b.extend_from_slice(&(s.clamp(i16::MIN as f32, i16::MAX as f32) as i16).to_le_bytes());
            }
            return Some(b);
        }
        i = start + len + (len & 1);
    }
    None
}

fn gain(volume: u32) -> f32 {
    volume.min(100) as f32 / 70.0
}

fn play(key: String, make: impl FnOnce() -> Option<Vec<u8>>) {
    let mut slot = SLOT.lock().unwrap();
    unsafe {
        if slot.as_ref().map(|(k, _)| k != &key).unwrap_or(true) {
            let Some(bytes) = make() else { return };
            PlaySoundW(std::ptr::null(), std::ptr::null_mut(), 0);
            *slot = Some((key, bytes));
        }
        if let Some((_, b)) = slot.as_ref() {
            PlaySoundW(b.as_ptr() as *const u16, std::ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
        }
    }
}

pub fn saved(name: &str, volume: u32, custom: &Path) {
    if volume == 0 {
        return;
    }
    let g = gain(volume);
    if name == "custom" {
        let stamp = std::fs::metadata(custom).and_then(|m| m.modified()).ok();
        let key = format!("custom|{volume}|{stamp:?}");
        let cached = SLOT.lock().unwrap().as_ref().is_some_and(|(k, _)| *k == key);
        if cached {
            return play(key, || None);
        }
        if let Some(b) = load_custom(custom, g) {
            return play(key, move || Some(b));
        }
        return play(format!("pling|{volume}"), || Some(synth(tones("pling"), g)));
    }
    let id = if PRESETS.iter().any(|(p, _)| *p == name) { name } else { "pling" };
    play(format!("{id}|{volume}"), || Some(synth(tones(id), g)));
}

pub fn error(volume: u32) {
    if volume > 0 {
        play(format!("error|{volume}"), || Some(synth(tones("error"), gain(volume))));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore]
    fn all() {
        for (id, _) in super::PRESETS {
            super::saved(id, 70, std::path::Path::new(""));
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        let wav = std::env::var("LC_TEST_WAV").unwrap();
        let p = std::path::Path::new(&wav);
        assert!(super::load_custom(p, 1.0).is_some());
        for pos in crate::overlay::POSITIONS {
            crate::overlay::show("Clip gespeichert", pos, crate::overlay::Kind::Ok, pos);
            std::thread::sleep(std::time::Duration::from_millis(900));
        }
        super::saved("custom", 40, p);
        std::thread::sleep(std::time::Duration::from_millis(1500));
        super::saved("custom", 100, p);
        std::thread::sleep(std::time::Duration::from_millis(3200));
        super::error(70);
        std::thread::sleep(std::time::Duration::from_millis(600));
        println!("ok");
    }
}
