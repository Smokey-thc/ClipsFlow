use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use crate::paths;

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub server_url: String,
    pub token: String,
    pub buffer_on: bool,
    pub only_in_game: bool,
    pub clip_seconds: u32,
    pub fps: u32,
    pub bitrate: u32,
    pub quality: u32,
    pub engine: String,
    pub mic: bool,
    pub audio_output: String,
    pub audio_input: String,
    pub out_volume: u32,
    pub mic_volume: u32,
    pub mic_denoise: u32,
    pub stretch: bool,
    pub sound: bool,
    pub overlay: bool,
    pub overlay_pos: String,
    pub sound_name: String,
    pub sound_volume: u32,
    pub sound_file: String,
    pub save_dir: String,
    pub hotkey_clip: String,
    pub hotkey_toggle: String,
    pub hotkey_temp: String,
    pub autostart: bool,
    pub start_minimized: bool,
    pub monitor: String,
    pub facecam: bool,
    pub cam_device: String,
    pub cam_pos: String,
    pub cam_size: u32,
    pub cam_shape: String,
    pub input_overlay: bool,
    pub input_pos: String,
    pub input_style: u32,
    pub cam_style: u32,
    pub audio_tracks: bool,
    pub capture_game: bool,
    pub max_height: u32,
    pub auto_quality: bool,
    pub buffer_ram: bool,
    pub auto_key: String,
    pub profiles: std::collections::BTreeMap<String, GameProfile>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct GameProfile {
    pub fps: u32,
    pub quality: u32,
    pub clip_seconds: u32,
    pub capture_game: bool,
    pub audio_tracks: bool,
    pub input_overlay: bool,
    pub facecam: bool,
}

impl Default for GameProfile {
    fn default() -> Self {
        Self::from_settings(&Settings::default())
    }
}

impl GameProfile {
    pub fn from_settings(s: &Settings) -> Self {
        Self { fps: s.fps, quality: s.quality, clip_seconds: s.clip_seconds, capture_game: s.capture_game, audio_tracks: s.audio_tracks, input_overlay: s.input_overlay, facecam: s.facecam }
    }
    pub fn apply(&self, s: &mut Settings) {
        s.fps = self.fps;
        s.quality = self.quality;
        s.clip_seconds = self.clip_seconds;
        s.capture_game = self.capture_game;
        s.audio_tracks = self.audio_tracks;
        s.input_overlay = self.input_overlay;
        s.facecam = self.facecam;
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            server_url: String::new(),
            token: String::new(),
            buffer_on: true,
            only_in_game: true,
            clip_seconds: 30,
            fps: 60,
            bitrate: 25,
            quality: 15,
            engine: "ffmpeg".into(),
            mic: false,
            audio_output: String::new(),
            audio_input: String::new(),
            out_volume: 100,
            mic_volume: 100,
            mic_denoise: 2,
            stretch: true,
            sound: true,
            overlay: true,
            overlay_pos: "tr".into(),
            sound_name: "pling".into(),
            sound_volume: 70,
            sound_file: String::new(),
            save_dir: String::new(),
            hotkey_clip: "F8".into(),
            hotkey_toggle: String::new(),
            hotkey_temp: "Shift+F8".into(),
            autostart: false,
            start_minimized: true,
            monitor: String::new(),
            facecam: false,
            cam_device: String::new(),
            cam_pos: "br".into(),
            cam_size: 2,
            cam_shape: "round".into(),
            input_overlay: false,
            input_pos: "bl".into(),
            input_style: 1,
            cam_style: 1,
            audio_tracks: false,
            capture_game: false,
            max_height: 0,
            auto_quality: true,
            buffer_ram: false,
            auto_key: String::new(),
            profiles: Default::default(),
        }
    }
}

impl Settings {
    pub fn for_game(&self, game_id: Option<&str>) -> Settings {
        let mut s = self.clone();
        if let Some(p) = game_id.and_then(|g| self.profiles.get(g)) {
            p.apply(&mut s);
        }
        s
    }

    pub fn normalized(mut self) -> Self {
        self.server_url = self.server_url.trim().trim_end_matches('/').to_string();
        if !self.server_url.is_empty() && !self.server_url.starts_with("http") {
            self.server_url = format!("https://{}", self.server_url);
        }
        self.token = self.token.trim().to_string();
        self.clip_seconds = self.clip_seconds.clamp(10, 300);
        self.fps = self.fps.clamp(10, 240);
        for p in self.profiles.values_mut() {
            p.fps = p.fps.clamp(10, 240);
            p.quality = p.quality.clamp(14, 30);
            p.clip_seconds = p.clip_seconds.clamp(10, 300);
        }
        self.bitrate = self.bitrate.clamp(5, 100);
        self.quality = self.quality.clamp(14, 30);
        if ![0, 720, 1080, 1440].contains(&self.max_height) {
            self.max_height = 0;
        }
        if self.engine != "native" {
            self.engine = "ffmpeg".into();
        }
        for p in [&mut self.cam_pos, &mut self.input_pos] {
            if !crate::overlay::POSITIONS.contains(&p.as_str()) {
                *p = "br".into();
            }
        }
        self.cam_size = self.cam_size.clamp(1, 3);
        self.input_style = self.input_style.clamp(1, 3);
        self.cam_style = self.cam_style.clamp(1, 3);
        if self.cam_shape != "circle" {
            self.cam_shape = "round".into();
        }
        if !crate::overlay::POSITIONS.contains(&self.overlay_pos.as_str()) {
            self.overlay_pos = "tr".into();
        }
        if self.sound_name != "custom" && !crate::sound::PRESETS.iter().any(|(id, _)| *id == self.sound_name) {
            self.sound_name = "pling".into();
        }
        self.sound_volume = self.sound_volume.min(100);
        self.out_volume = self.out_volume.min(200);
        self.mic_volume = self.mic_volume.min(200);
        self.mic_denoise = self.mic_denoise.min(2);
        self.save_dir = self.save_dir.trim().to_string();
        self.hotkey_clip = self.hotkey_clip.trim().to_string();
        self.hotkey_toggle = self.hotkey_toggle.trim().to_string();
        self.hotkey_temp = self.hotkey_temp.trim().to_string();
        self
    }
}

fn file() -> Result<PathBuf, String> {
    let dir = paths::config_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("settings.json"))
}

pub fn read() -> Settings {
    let Some(text) = file().ok().and_then(|p| std::fs::read_to_string(p).ok()) else {
        return Settings::default().normalized();
    };
    let (s, plain_token) = from_disk(&text);
    let s = s.normalized();
    if plain_token {
        // older versions stored the token readable; re-save it encrypted
        let _ = write(&s);
    }
    s
}

pub fn write(s: &Settings) -> Result<(), String> {
    std::fs::write(file()?, to_disk(s)?).map_err(|e| e.to_string())
}

// the cloud token is stored DPAPI-encrypted ("token_dpapi"), never as plain text
const TOKEN_KEY: &str = "token_dpapi";

fn to_disk(s: &Settings) -> Result<String, String> {
    let mut v = serde_json::to_value(s).map_err(|e| e.to_string())?;
    let obj = v.as_object_mut().ok_or("settings")?;
    obj.remove("token");
    if !s.token.is_empty() {
        let enc = secret::protect(s.token.as_bytes()).ok_or("Token konnte nicht verschlüsselt werden")?;
        obj.insert(TOKEN_KEY.into(), serde_json::Value::String(secret::to_hex(&enc)));
    }
    serde_json::to_string_pretty(&v).map_err(|e| e.to_string())
}

/// Returns the settings and whether the file still held a plain-text token.
fn from_disk(text: &str) -> (Settings, bool) {
    let Ok(mut v) = serde_json::from_str::<serde_json::Value>(text) else { return (Settings::default(), false) };
    let enc = v.get(TOKEN_KEY).and_then(|t| t.as_str()).map(str::to_owned);
    let plain = v.get("token").and_then(|t| t.as_str()).map_or(false, |t| !t.is_empty());
    let mut s: Settings = serde_json::from_value(v.take()).unwrap_or_default();
    if let Some(token) = enc.and_then(|h| secret::from_hex(&h)).and_then(|b| secret::unprotect(&b)) {
        s.token = String::from_utf8(token).unwrap_or_default();
    }
    (s, plain)
}

mod secret {
    use windows_sys::Win32::Foundation::{LocalFree, HLOCAL};
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    fn run(data: &[u8], protect: bool) -> Option<Vec<u8>> {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        let ok = unsafe {
            if protect {
                CryptProtectData(&input, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
            } else {
                CryptUnprotectData(&input, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
            }
        };
        if ok == 0 || out.pbData.is_null() {
            return None;
        }
        let bytes = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec() };
        unsafe { LocalFree(out.pbData as HLOCAL) };
        Some(bytes)
    }

    pub fn protect(data: &[u8]) -> Option<Vec<u8>> { run(data, true) }
    pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> { run(data, false) }

    pub fn to_hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }
    pub fn from_hex(h: &str) -> Option<Vec<u8>> {
        if h.len() % 2 != 0 { return None; }
        (0..h.len()).step_by(2).map(|i| u8::from_str_radix(h.get(i..i + 2)?, 16).ok()).collect()
    }
}

const CLIP_FOLDER: &str = "Clips Flow";
const OLD_CLIP_FOLDER: &str = "LightClips";

fn videos() -> PathBuf {
    paths::videos_dir()
}

pub fn migrate_clip_folder(s: &Settings) -> Option<String> {
    let base = paths::local_dir();
    migrate_in(&videos(), &base.join("clip-ordner-umbenannt"), &s.save_dir)
}

fn migrate_in(videos: &std::path::Path, marker: &std::path::Path, save_dir: &str) -> Option<String> {
    if marker.exists() {
        return None;
    }
    let (old, new) = (videos.join(OLD_CLIP_FOLDER), videos.join(CLIP_FOLDER));
    let msg = if !save_dir.is_empty() {
        format!("Clip-Ordner: eigener Speicherort ({save_dir}) – nichts umbenannt")
    } else if new.exists() {
        format!("Clip-Ordner: {} gibt es schon – nichts umbenannt", new.display())
    } else if old.exists() {
        match std::fs::rename(&old, &new) {
            Ok(()) => format!("Clip-Ordner umbenannt: {} -> {}", old.display(), new.display()),
            Err(e) => return Some(format!("Clip-Ordner konnte nicht umbenannt werden ({e}) – nächster Versuch beim nächsten Start")),
        }
    } else {
        "Clip-Ordner: kein alter LightClips-Ordner – nichts zu tun".into()
    };
    if let Some(dir) = marker.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(marker, &msg);
    Some(msg)
}

pub fn clip_dir(s: &Settings) -> PathBuf {
    let dir = if s.save_dir.is_empty() {
        let (old, new) = (videos().join(OLD_CLIP_FOLDER), videos().join(CLIP_FOLDER));
        if !new.exists() && old.exists() {
            old
        } else {
            new
        }
    } else {
        PathBuf::from(&s.save_dir)
    };
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn custom_sound() -> PathBuf {
    let dir = paths::local_dir();
    let _ = std::fs::create_dir_all(&dir);
    dir.join("clip-sound.wav")
}

pub fn buffer_path(s: &Settings) -> PathBuf {
    let dir = clip_dir(s);
    // OneDrive would upload every buffer piece, so keep the buffer local there
    if under_onedrive(&dir) {
        return buffer_dir();
    }
    crate::clips::meta_dir(&dir).join("buffer")
}

fn under_onedrive(p: &std::path::Path) -> bool {
    ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"].iter().filter_map(std::env::var_os).any(|r| !r.is_empty() && p.starts_with(r))
}

pub fn prepare_buffer(d: &std::path::Path) -> PathBuf {
    let d = d.to_path_buf();
    if std::fs::create_dir_all(d.join("native")).is_ok() {
        let local = buffer_dir();
        if local != d {
            if let Ok(rd) = std::fs::read_dir(local.join("native")) {
                for e in rd.flatten() {
                    if e.file_name().to_string_lossy().ends_with(".pkt") {
                        let _ = std::fs::remove_file(e.path());
                    }
                }
            }
        }
        d
    } else {
        buffer_dir()
    }
}

pub fn buffer_dir() -> PathBuf {
    let dir = paths::local_dir().join("buffer");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_never_plain_on_disk() {
        let s = Settings { token: "geheim-123".into(), ..Default::default() };
        let disk = to_disk(&s).unwrap();
        assert!(!disk.contains("geheim-123"));
        assert!(!disk.contains("\"token\""));
        let (back, plain) = from_disk(&disk);
        assert_eq!(back.token, "geheim-123");
        assert!(!plain);
        // old file with a plain token: still read, flagged for re-save
        let (old, plain) = from_disk(r#"{"token":"alt-456","fps":144}"#);
        assert_eq!(old.token, "alt-456");
        assert_eq!(old.fps, 144);
        assert!(plain);
        // no token: nothing written
        assert!(!to_disk(&Settings::default()).unwrap().contains("token"));
    }

    #[test]
    fn buffer_next_to_clips() {
        let clips = std::env::temp_dir().join("lc-buffer-test-clips");
        let s = Settings { save_dir: clips.to_string_lossy().into_owned(), ..Default::default() };
        let p = buffer_path(&s);
        assert_eq!(p, clips.join(".lightclips").join("buffer"));
        let d = prepare_buffer(&p);
        assert_eq!(d, p);
        assert!(d.join("native").is_dir());
        let _ = std::fs::remove_dir_all(&clips);
    }

    #[test]
    fn buffer_not_in_onedrive() {
        let od = std::env::temp_dir().join("lc-fake-onedrive");
        std::env::set_var("OneDriveCommercial", &od);
        let s = Settings { save_dir: od.join("Videos").to_string_lossy().into_owned(), ..Default::default() };
        let p = buffer_path(&s);
        std::env::remove_var("OneDriveCommercial");
        assert_eq!(p, buffer_dir());
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cf-migtest-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn renames_old_folder_once() {
        let v = tmp("rename");
        let marker = v.join("marker");
        std::fs::create_dir_all(v.join("LightClips/.lightclips")).unwrap();
        std::fs::write(v.join("LightClips/clip.mp4"), b"x").unwrap();
        std::fs::write(v.join("LightClips/.lightclips/clip.mp4.json"), b"{}").unwrap();
        let m = migrate_in(&v, &marker, "").unwrap();
        assert!(m.contains("umbenannt:"), "{m}");
        assert!(!v.join("LightClips").exists());
        assert!(v.join("Clips Flow/clip.mp4").exists());
        assert!(v.join("Clips Flow/.lightclips/clip.mp4.json").exists(), "Clip-Infos ziehen mit");
        std::fs::create_dir_all(v.join("LightClips")).unwrap();
        assert!(migrate_in(&v, &marker, "").is_none());
        assert!(v.join("LightClips").exists());
        let _ = std::fs::remove_dir_all(&v);
    }

    #[test]
    fn keeps_both_when_new_exists() {
        let v = tmp("both");
        std::fs::create_dir_all(v.join("LightClips")).unwrap();
        std::fs::create_dir_all(v.join("Clips Flow")).unwrap();
        let m = migrate_in(&v, &v.join("marker"), "").unwrap();
        assert!(m.contains("gibt es schon"), "{m}");
        assert!(v.join("LightClips").exists() && v.join("Clips Flow").exists());
        let _ = std::fs::remove_dir_all(&v);
    }

    #[test]
    fn custom_folder_untouched() {
        let v = tmp("custom");
        std::fs::create_dir_all(v.join("LightClips")).unwrap();
        let m = migrate_in(&v, &v.join("marker"), "D:\\Clips").unwrap();
        assert!(m.contains("eigener Speicherort"), "{m}");
        assert!(v.join("LightClips").exists() && !v.join("Clips Flow").exists());
        let _ = std::fs::remove_dir_all(&v);
    }

    #[test]
    fn nothing_there() {
        let v = tmp("none");
        let m = migrate_in(&v, &v.join("marker"), "").unwrap();
        assert!(m.contains("nichts zu tun"), "{m}");
        assert!(v.join("marker").exists(), "auch ohne alten Ordner nur einmal");
        let _ = std::fs::remove_dir_all(&v);
    }

    #[test]
    fn locked_file_retries_next_start() {
        let v = tmp("locked");
        std::fs::create_dir_all(v.join("LightClips")).unwrap();
        let f = std::fs::File::create(v.join("LightClips/offen.mp4")).unwrap();
        let m = migrate_in(&v, &v.join("marker"), "").unwrap();
        if m.contains("nicht umbenannt") {
            assert!(!v.join("marker").exists());
            drop(f);
            let m2 = migrate_in(&v, &v.join("marker"), "").unwrap();
            assert!(m2.contains("umbenannt:"), "{m2}");
        }
        let _ = std::fs::remove_dir_all(&v);
    }
}
