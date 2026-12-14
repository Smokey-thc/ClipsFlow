use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use crate::{clips, display, games, native, overlay, recorder, settings, sound};

#[derive(Clone, PartialEq, Default, Debug)]
pub struct RecStatus {
    pub running: bool,
    pub encoder: String,
    pub buffered: u32,
    pub clip_seconds: u32,
    pub fps: u32,
    pub res: String,
    pub error: String,
    pub audio: String,
}

#[derive(Clone)]
pub enum Event {
    ClipSaved(clips::LocalClip),
    ClipError(String),
    ClipsChanged,
    IconsChanged,
    GameChanged(Option<games::Game>),
    UpdateAvailable,
    SettingsChanged,
    Toast { title: String, sub: String, err: bool },
}

#[derive(Default)]
pub struct Core {
    pub game: Mutex<Option<games::Game>>,
    pub game_pid: Mutex<u32>,
    pub recorder: Mutex<Option<recorder::Recorder>>,
    encoder: Mutex<Option<String>>,
    pub status: Mutex<RecStatus>,
    restart: AtomicBool,
    saving: Mutex<()>,
    pub updating: AtomicBool,
    pub benching: AtomicBool,
    pub last_bench: Mutex<Option<std::sync::Arc<Mutex<native::bench::State>>>>,
    settings: Mutex<Option<settings::Settings>>,
    pub update: Mutex<Option<crate::updates::UpdInfo>>,
    events: Mutex<Vec<Event>>,
    ui: Mutex<Option<eframe::egui::Context>>,
    pub quit: AtomicBool,
}

static CORE: OnceLock<Core> = OnceLock::new();

pub fn core() -> &'static Core {
    CORE.get_or_init(Core::default)
}

fn rlog(msg: &str) {
    recorder::log_line(&crate::paths::log_file(), msg);
}

fn res_label(monitor: &str, out: Option<display::Res>) -> String {
    let d = display::desktop_of(monitor);
    match out {
        Some(o) if (o.w, o.h) != (d.w, d.h) => format!("{}×{} → {}×{}", d.w, d.h, o.w, o.h),
        Some(o) => format!("{}×{}", o.w, o.h),
        None => format!("{}×{}", d.w, d.h),
    }
}

pub fn overlay_cfg(s: &settings::Settings) -> native::overlay_gfx::OverlayCfg {
    native::overlay_gfx::OverlayCfg {
        facecam: s.facecam,
        cam_device: s.cam_device.clone(),
        cam_pos: s.cam_pos.clone(),
        cam_size: s.cam_size,
        cam_shape: s.cam_shape.clone(),
        input: s.input_overlay,
        input_pos: s.input_pos.clone(),
        input_style: s.input_style,
        cam_style: s.cam_style,
    }
}

pub fn fmt_len(secs: u32) -> String {
    match (secs / 60, secs % 60) {
        (0, s) => format!("{s} Sekunden"),
        (1, 0) => "Minute".into(),
        (m, 0) => format!("{m} Minuten"),
        (m, s) => format!("{m}:{s:02} Minuten"),
    }
}

static RETRY_AT: Mutex<Option<std::time::Instant>> = Mutex::new(None);

impl Core {
    pub fn attach_ui(&self, ctx: Option<eframe::egui::Context>) {
        *self.ui.lock().unwrap() = ctx;
    }

    pub fn ui_open(&self) -> bool {
        self.ui.lock().unwrap().is_some()
    }

    pub fn repaint(&self) {
        if let Some(c) = self.ui.lock().unwrap().as_ref() {
            c.request_repaint();
        }
    }

    pub fn emit(&self, e: Event) {
        if !self.ui_open() {
            return;
        }
        self.events.lock().unwrap().push(e);
        self.repaint();
    }

    pub fn take_events(&self) -> Vec<Event> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }

    pub fn settings(&self) -> settings::Settings {
        let mut s = self.settings.lock().unwrap();
        s.get_or_insert_with(settings::read).clone()
    }

    pub fn set_settings_mem(&self, s: settings::Settings) {
        *self.settings.lock().unwrap() = Some(s);
    }

    pub fn save_settings(&'static self, new: settings::Settings) -> Result<settings::Settings, String> {
        let old = self.settings();
        let new = new.normalized();
        if (&old.hotkey_clip, &old.hotkey_toggle, &old.hotkey_temp) != (&new.hotkey_clip, &new.hotkey_toggle, &new.hotkey_temp) {
            if let Err(e) = crate::hotkeys::apply(&new.hotkey_clip, &new.hotkey_toggle, &new.hotkey_temp) {
                let _ = crate::hotkeys::apply(&old.hotkey_clip, &old.hotkey_toggle, &old.hotkey_temp);
                return Err(e);
            }
        }
        if old.autostart != new.autostart {
            crate::autostart::apply(new.autostart)?;
        }
        settings::write(&new)?;
        *self.settings.lock().unwrap() = Some(new.clone());
        recorder::set_volumes(new.out_volume, new.mic_volume, new.mic_denoise);
        let rec_changed = self.wanted_cfg(&old) != self.wanted_cfg(&new);
        if rec_changed || old.buffer_on != new.buffer_on || old.only_in_game != new.only_in_game {
            std::thread::spawn(move || self.rec_tick());
        }
        Ok(new)
    }

    fn wanted_cfg(&self, all: &settings::Settings) -> recorder::RecConfig {
        let game = *self.game.lock().unwrap();
        let s = all.for_game(game.as_ref().map(|g| g.id));
        let pid = if s.capture_game && game.is_some() { *self.game_pid.lock().unwrap() } else { 0 };
        let out = native::bench::scaled(native::bench::base_res(&s), s.max_height).or(if s.stretch { display::stretch_target_of(&s.monitor) } else { None });
        recorder::RecConfig {
            fps: s.fps,
            quality: s.quality,
            clip_seconds: s.clip_seconds,
            mic: s.mic,
            audio_tracks: s.audio_tracks,
            game_pid: pid,
            audio_pid: if game.is_some() { *self.game_pid.lock().unwrap() } else { 0 },
            out,
            out_dev: s.audio_output.clone(),
            in_dev: s.audio_input.clone(),
            monitor: s.monitor.clone(),
            overlay: overlay_cfg(&s),
            buffer_ram: s.buffer_ram,
            buffer_dir: settings::buffer_path(&s),
        }
    }

    pub fn rec_tick(&self) {
        let all = self.settings();
        recorder::set_volumes(all.out_volume, all.mic_volume, all.mic_denoise);
        let game = *self.game.lock().unwrap();
        let s = all.for_game(game.as_ref().map(|g| g.id));
        let cfg = self.wanted_cfg(&all);
        let want = s.buffer_on && (!s.only_in_game || game.is_some()) && !self.updating.load(Ordering::SeqCst) && !self.benching.load(Ordering::SeqCst);
        let mut rec = self.recorder.lock().unwrap();
        let mut error = self.status.lock().unwrap().error.clone();

        let differs = rec.as_ref().is_some_and(|r| r.cfg != cfg);
        if self.restart.swap(false, Ordering::SeqCst) || differs {
            if let Some(r) = rec.take() {
                r.stop();
                rlog(if differs { "Neustart: Einstellungen/Spielprofil geändert" } else { "Neustart: Einstellungen geändert" });
            }
        }
        if let Some(r) = rec.as_mut() {
            if !r.is_alive() {
                error = r.last_error();
                rlog(&format!("Aufnahme beendet nach {} s: {error} – neuer Versuch in 10 s", r.started.elapsed().as_secs()));
                *RETRY_AT.lock().unwrap() = Some(std::time::Instant::now() + Duration::from_secs(10));
                *rec = None;
            }
        }

        let may_start = RETRY_AT.lock().unwrap().map(|t| std::time::Instant::now() >= t).unwrap_or(true);
        if want && rec.is_none() && may_start {
            let profile = game.as_ref().is_some_and(|g| all.profiles.contains_key(g.id));
            match recorder::Recorder::start_native(&settings::prepare_buffer(&cfg.buffer_dir), cfg) {
                Ok(r) => {
                    rlog(&format!(
                        "Aufnahme gestartet ({}, Spiel: {}{}, {} FPS{}{})",
                        recorder::pipeline_label(&r.encoder),
                        game.as_ref().map(|g| g.name).unwrap_or("–"),
                        if profile { " mit Spielprofil" } else { "" },
                        r.cfg.fps,
                        if r.cfg.game_pid != 0 { ", nur Spiel-Fenster" } else { "" },
                        if r.cfg.audio_tracks && r.cfg.mic { ", getrennte Tonspuren" } else { "" },
                    ));
                    *self.encoder.lock().unwrap() = Some(r.encoder.clone());
                    *RETRY_AT.lock().unwrap() = None;
                    *rec = Some(r);
                    error.clear();
                }
                Err(e) => {
                    rlog(&format!("Aufnahme konnte nicht starten: {e} – neuer Versuch in 30 s"));
                    *RETRY_AT.lock().unwrap() = Some(std::time::Instant::now() + Duration::from_secs(30));
                    error = e;
                }
            }
        } else if !want {
            if let Some(r) = rec.take() {
                rlog(&format!("Aufnahme gestoppt nach {} s (Spiel weg oder Puffer aus)", r.started.elapsed().as_secs()));
                r.stop();
            }
            error.clear();
        }

        let new = match rec.as_ref() {
            Some(r) => RecStatus {
                running: true,
                encoder: recorder::pipeline_label(&r.encoder),
                buffered: r.buffered_seconds(),
                clip_seconds: r.cfg.clip_seconds,
                fps: r.cfg.fps,
                res: res_label(&r.cfg.monitor, r.cfg.out),
                error: String::new(),
                audio: r.audio.lock().unwrap().label(),
            },
            None => RecStatus {
                running: false,
                encoder: self.encoder.lock().unwrap().as_deref().map(recorder::pipeline_label).unwrap_or_default(),
                buffered: 0,
                clip_seconds: s.clip_seconds,
                fps: s.fps,
                res: res_label(&s.monitor, if s.stretch { display::stretch_target_of(&s.monitor) } else { None }),
                error,
                audio: String::new(),
            },
        };
        let mut st = self.status.lock().unwrap();
        if *st != new {
            *st = new;
            drop(st);
            self.repaint();
        }
    }

    pub fn spawn_loop(&'static self) {
        std::thread::Builder::new()
            .name("erkennung".into())
            .spawn(move || {
                let mut sys = sysinfo::System::new();
                let mut last: Option<games::Game> = None;
                let mut ticks = 0u64;
                let mut watch = Watch::default();
                loop {
                    let found = games::detect_pid(&mut sys);
                    let now = found.map(|(g, _)| g);
                    {
                        let mut pid = self.game_pid.lock().unwrap();
                        let alive = *pid != 0 && sys.process(sysinfo::Pid::from_u32(*pid)).is_some() && crate::native::capture::has_window(*pid);
                        if !(now == last && now.is_some() && alive) {
                            *pid = found.map(|(_, p)| p).unwrap_or(0);
                        }
                    }
                    if now != last {
                        if let Some((g, pid)) = found {
                            let exe = sys.process(sysinfo::Pid::from_u32(pid)).and_then(|p| p.exe()).map(Path::to_path_buf);
                            std::thread::spawn(move || {
                                crate::game_icons::ensure(g.id, exe.as_deref(), pid);
                                core().emit(Event::IconsChanged);
                            });
                        }
                        *self.game.lock().unwrap() = now;
                        self.emit(Event::GameChanged(now));
                        last = now;
                    }
                    self.rec_tick();
                    ticks += 1;
                    if ticks % 10 == 0 {
                        self.watch_drops(&mut watch);
                    }
                    if ticks % 20 == 0 && now.is_none() && !self.benching.load(Ordering::SeqCst) && !self.updating.load(Ordering::SeqCst) && !std::env::args().any(|a| a == "--ui-shot") {
                        let s = self.settings();
                        if s.auto_quality && s.buffer_on && s.auto_key != native::bench::hw_key(&s) {
                            rlog("Automatische Qualität: Hardware neu oder geändert – starte Leistungstest");
                            std::thread::spawn(|| benchmark(std::sync::Arc::new(Mutex::new(native::bench::State::default()))));
                        }
                    }
                    for _ in 0..10 {
                        std::thread::sleep(Duration::from_millis(300));
                        if self.restart.load(Ordering::SeqCst) {
                            break;
                        }
                    }
                }
            })
            .expect("Erkennungs-Thread");
    }

    pub fn stop_recorder(&self) {
        if let Some(r) = self.recorder.lock().unwrap().take() {
            r.stop();
        }
    }

    fn begin_save(&self, temp: bool) -> Result<Pending, String> {
        let at = SystemTime::now();
        let mut game = *self.game.lock().unwrap();
        let rec = self.recorder.lock().unwrap();
        let r = rec.as_ref().ok_or("Der Replay-Puffer läuft gerade nicht.")?;
        if let (Some(g), 0) = (game, r.cfg.game_pid) {
            let pid = *self.game_pid.lock().unwrap();
            let fg = crate::native::capture::foreground_pid();
            let ours = fg == Some(std::process::id());
            let in_game = match fg {
                Some(f) if f == pid => true,
                Some(f) => !ours && games::game_of_pid(f).is_some_and(|x| x.id == g.id),
                None => true,
            };
            if !in_game {
                rlog(&format!("Clip als Desktop: Vordergrund-Prozess {fg:?} gehört nicht zu {} (pid {pid})", g.name));
                game = None;
            }
        }
        Ok(Pending { at, secs: r.cfg.clip_seconds, buffered: r.buffered_seconds(), game, native: r.native.clone(), temp })
    }

    fn save_clip_now(&self, p: Pending) -> Result<clips::LocalClip, String> {
        let _guard = self.saving.lock().unwrap_or_else(|e| e.into_inner());
        let Pending { at, secs, game, native, temp, .. } = p;
        let s = self.settings();
        let clip_dir = settings::clip_dir(&s);
        let g = game.unwrap_or(crate::games::DESKTOP);
        let out = clips::new_path(&clip_dir, g.name);
        let n = native.as_ref().ok_or("Der Replay-Puffer läuft gerade nicht.")?;
        let duration = n.save(secs, Some(at), &out)?;
        if let Err(e) = native::media::thumbnail(&out, &clips::thumb_path(&out)) {
            rlog(&e);
        }
        let created = clips::now();
        let meta = clips::Meta {
            title: format!("{} {}", g.name, if temp { "Temp-Clip" } else { "Clip" }),
            game_id: g.id.to_string(),
            game: g.name.to_string(),
            duration,
            created,
            fav: false,
            expires: if temp { created + clips::TEMP_SECS } else { 0 },
        };
        clips::write_meta(&out, &meta)?;
        clips::load(&out).ok_or_else(|| "Clip nicht gefunden".to_string())
    }

    fn play_saved_sound(&self, s: &settings::Settings) {
        sound::saved(&s.sound_name, s.sound_volume, &settings::custom_sound());
    }

    fn feedback_ok(&self, p: &Pending) {
        let s = self.settings();
        if s.sound {
            self.play_saved_sound(&s);
        }
        if s.overlay {
            let what = p.game.map(|g| g.name).unwrap_or(crate::games::DESKTOP.name);
            let secs = p.buffered.max(1).min(p.secs);
            if p.temp {
                overlay::show("Temp-Clip gespeichert", &format!("{what} · letzte {secs} s · wird in 24 h gelöscht"), overlay::Kind::Ok, &s.overlay_pos);
            } else {
                overlay::show("Clip gespeichert", &format!("{what} · letzte {secs} Sekunden"), overlay::Kind::Ok, &s.overlay_pos);
            }
        }
    }

    fn feedback_err(&self, e: &str) {
        rlog(&format!("Clip NICHT gespeichert: {e}"));
        let s = self.settings();
        if s.sound {
            sound::error(s.sound_volume);
        }
        if s.overlay {
            overlay::show("Clip nicht gespeichert", e, overlay::Kind::Err, &s.overlay_pos);
        }
    }

    pub fn trigger_save(&'static self) {
        self.trigger_save_as(false)
    }

    pub fn trigger_save_temp(&'static self) {
        self.trigger_save_as(true)
    }

    fn trigger_save_as(&'static self, temp: bool) {
        let p = match self.begin_save(temp) {
            Ok(p) => p,
            Err(e) => {
                self.feedback_err(&e);
                self.emit(Event::ClipError(e));
                return;
            }
        };
        self.feedback_ok(&p);
        std::thread::spawn(move || match self.save_clip_now(p) {
            Ok(c) => self.emit(Event::ClipSaved(c)),
            Err(e) => {
                self.feedback_err(&e);
                self.emit(Event::ClipError(e));
            }
        });
    }

    pub fn on_hotkey(&'static self, a: crate::hotkeys::Action) {
        match a {
            crate::hotkeys::Action::Clip => self.trigger_save(),
            crate::hotkeys::Action::TempClip => self.trigger_save_temp(),
            crate::hotkeys::Action::Toggle => {
                let mut s = self.settings();
                s.buffer_on = !s.buffer_on;
                if self.save_settings(s.clone()).is_ok() && s.overlay {
                    overlay::show(
                        if s.buffer_on { "Replay-Puffer an" } else { "Replay-Puffer aus" },
                        if s.buffer_on { "Clips Flow nimmt wieder im Hintergrund auf" } else { "Es wird nichts aufgenommen" },
                        overlay::Kind::Info,
                        &s.overlay_pos,
                    );
                }
            }
        }
    }

    pub fn test_feedback(&self, sound_only: bool) {
        let s = self.settings();
        self.play_saved_sound(&s);
        if !sound_only {
            let what = self.game.lock().unwrap().as_ref().map(|g| g.name.to_string()).unwrap_or_else(|| "Clip".into());
            overlay::show("Clip gespeichert", &format!("{what} · letzte {}", fmt_len(s.clip_seconds)), overlay::Kind::Ok, &s.overlay_pos);
        }
    }

    pub fn set_custom_sound(&'static self, src: &Path) -> Result<settings::Settings, String> {
        native::media::convert_sound(src, &settings::custom_sound())?;
        let mut s = self.settings();
        s.sound_name = "custom".into();
        s.sound = true;
        s.sound_file = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let s = self.save_settings(s)?;
        self.play_saved_sound(&s);
        Ok(s)
    }

    pub fn clip_dir(&self) -> PathBuf {
        settings::clip_dir(&self.settings())
    }

    pub fn list_clips(&self) -> Vec<clips::LocalClip> {
        clips::list(&self.clip_dir())
    }

    fn in_clip_dir(&self, path: &str) -> Result<PathBuf, String> {
        let dir = self.clip_dir().canonicalize().map_err(|e| e.to_string())?;
        let p = Path::new(path).canonicalize().map_err(|_| "Clip nicht gefunden".to_string())?;
        if p.parent() != Some(dir.as_path()) {
            return Err("Clip liegt nicht im Clip-Ordner".into());
        }
        Ok(clips::plain_path(&p))
    }

    pub fn delete_clip(&self, path: &str) -> Result<(), String> {
        clips::delete(&self.in_clip_dir(path)?)
    }

    pub fn update_clip(&self, path: &str, title: Option<String>, fav: Option<bool>) -> Result<clips::LocalClip, String> {
        let p = self.in_clip_dir(path)?;
        let mut m = clips::read_meta(&p);
        if let Some(t) = title {
            m.title = t.trim().chars().take(120).collect();
        }
        if let Some(f) = fav {
            m.fav = f;
            if f {
                m.expires = 0;
            }
        }
        clips::write_meta(&p, &m)?;
        clips::load(Path::new(path)).ok_or_else(|| "Clip nicht gefunden".into())
    }

    pub fn keep_clip(&self, path: &str) -> Result<clips::LocalClip, String> {
        let p = self.in_clip_dir(path)?;
        let mut m = clips::read_meta(&p);
        m.expires = 0;
        clips::write_meta(&p, &m)?;
        clips::load(Path::new(path)).ok_or_else(|| "Clip nicht gefunden".into())
    }

    pub fn spawn_temp_cleanup(&'static self) {
        std::thread::Builder::new()
            .name("temp-clips".into())
            .spawn(move || loop {
                let n = clips::purge_expired(&self.clip_dir());
                if n > 0 {
                    rlog(&format!("{n} Temp-Clip(s) nach 24 h gelöscht"));
                    self.emit(Event::ClipsChanged);
                }
                std::thread::sleep(Duration::from_secs(600));
            })
            .expect("Temp-Clip-Thread");
    }

    pub fn trim_clip(&self, path: &str, start: f64, end: f64) -> Result<clips::LocalClip, String> {
        let p = self.in_clip_dir(path)?;
        if end - start < 1.0 {
            return Err("Der Ausschnitt ist zu kurz.".into());
        }
        let m = clips::read_meta(&p);
        let stem = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let dir = p.parent().unwrap().to_path_buf();
        let mut out = dir.join(format!("{stem} (gekürzt).mp4"));
        let mut n = 2;
        while out.exists() {
            out = dir.join(format!("{stem} (gekürzt {n}).mp4"));
            n += 1;
        }
        let duration = native::media::trim(&p, start, end, &out)?;
        let _ = native::media::thumbnail(&out, &clips::thumb_path(&out));
        let title = if m.title.is_empty() { stem.clone() } else { m.title.clone() };
        let created = if m.created > 0 {
            m.created
        } else {
            clips::stamp_from_name(&stem)
                .or_else(|| std::fs::metadata(&p).and_then(|md| md.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()))
                .unwrap_or_else(clips::now)
        };
        clips::write_meta(&out, &clips::Meta { title: format!("{title} (gekürzt)"), duration, created, fav: false, ..m })?;
        clips::load(&out).ok_or_else(|| "Clip nicht gefunden".to_string())
    }

    pub fn spawn_update_check(&'static self) {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(20));
            let mut announced = String::new();
            loop {
                if let Ok(Some(info)) = crate::updates::check() {
                    let v = info.version.clone();
                    *self.update.lock().unwrap() = Some(info);
                    self.emit(Event::UpdateAvailable);
                    self.repaint();
                    if announced != v && !self.ui_open() {
                        crate::tray::balloon("Clips-Flow-Update verfügbar", &format!("Version {v} – öffne Clips Flow zum Installieren."));
                    }
                    announced = v;
                }
                std::thread::sleep(Duration::from_secs(6 * 3600));
            }
        });
    }

    pub fn install_update(&'static self, progress: impl Fn(u64, u64)) -> Result<(), String> {
        let info = match self.update.lock().unwrap().clone() {
            Some(i) => i,
            None => crate::updates::check()?.ok_or("Kein Update verfügbar.")?,
        };
        self.updating.store(true, Ordering::SeqCst);
        self.stop_recorder();
        let setup = match crate::updates::download_and_install(&info, progress) {
            Ok(p) => p,
            Err(e) => {
                self.updating.store(false, Ordering::SeqCst);
                return Err(e);
            }
        };
        rlog(&format!("Update auf {} wird installiert", info.version));
        crate::update_splash::spawn(&info.version);
        std::process::Command::new(&setup).args(["/S", "/UPDATE"]).spawn().map_err(|e| {
            self.updating.store(false, Ordering::SeqCst);
            format!("Installer startet nicht: {e}")
        })?;
        crate::tray::remove();
        std::process::exit(0);
    }
}

fn drops_too_high(encoded: u64, dropped: u64, arrived: u64) -> bool {
    arrived >= 400 && encoded + dropped > 0 && dropped * 100 > (encoded + dropped) * 8
}

fn step_down(fps: u32, max_height: u32, base: display::Res) -> Option<(u32, u32, String)> {
    let h = native::bench::scaled(base, max_height).unwrap_or(base).h;
    if fps > 120 {
        Some((120, max_height, "120 FPS".into()))
    } else if fps > 60 {
        Some((60, max_height, "60 FPS".into()))
    } else if h > 720 {
        let mh = if h > 1080 { 1080 } else { 720 };
        Some((fps, mh, format!("{mh}p")))
    } else {
        None
    }
}

#[cfg(test)]
mod watch_tests {
    use super::*;
    const FHD: display::Res = display::Res { w: 1920, h: 1080 };
    const QHD: display::Res = display::Res { w: 2560, h: 1440 };

    #[test]
    fn drops() {
        assert!(drops_too_high(3300, 1000, 1600));
        assert!(!drops_too_high(4300, 20, 1600));
        assert!(!drops_too_high(2400, 1900, 30));
        assert!(!drops_too_high(0, 0, 1600));
    }

    #[test]
    fn ladder() {
        assert_eq!(step_down(144, 0, FHD).map(|x| (x.0, x.1)), Some((120, 0)));
        assert_eq!(step_down(120, 0, FHD).map(|x| (x.0, x.1)), Some((60, 0)));
        assert_eq!(step_down(60, 0, FHD).map(|x| (x.0, x.1)), Some((60, 720)));
        assert_eq!(step_down(60, 720, FHD), None);
        assert_eq!(step_down(60, 0, QHD).map(|x| (x.0, x.1)), Some((60, 1080)));
        assert_eq!(step_down(60, 1080, QHD).map(|x| (x.0, x.1)), Some((60, 720)));
    }
}

#[derive(Default)]
struct Watch {
    base: Option<(u64, u64, u64, u32)>,
    strikes: u32,
}

impl Core {
    fn watch_drops(&'static self, w: &mut Watch) {
        use std::sync::atomic::Ordering::Relaxed;
        let t = &native::TOTALS;
        let now = (t.encoded.load(Relaxed), t.dropped.load(Relaxed), t.arrived.load(Relaxed));
        let all = self.settings();
        let game = *self.game.lock().unwrap();
        let rec_fps = self.recorder.lock().unwrap().as_ref().map(|r| r.cfg.fps);
        let own = game.as_ref().is_some_and(|g| all.profiles.contains_key(g.id));
        let base = w.base.replace((now.0, now.1, now.2, rec_fps.unwrap_or(0)));
        let Some((e0, d0, a0, f0)) = base else { return };
        if game.is_none() || !all.auto_quality || own || self.benching.load(Ordering::SeqCst) || rec_fps != Some(all.fps) || f0 != all.fps {
            w.strikes = 0;
            return;
        }
        let (de, dd, da) = (now.0 - e0, now.1 - d0, now.2 - a0);
        let bad = drops_too_high(de, dd, da);
        w.strikes = if bad { w.strikes + 1 } else { 0 };
        if w.strikes < 2 {
            return;
        }
        w.strikes = 0;
        let mut n = all.clone();
        let Some((fps, mh, what)) = step_down(n.fps, n.max_height, native::bench::base_res(&all)) else { return };
        (n.fps, n.max_height) = (fps, mh);
        rlog(&format!("Automatische Qualität: {:.0} % Bilder ausgelassen – senke auf {what}", dd as f64 * 100.0 / (de + dd) as f64));
        if self.save_settings(n).is_ok() {
            w.base = None;
            self.emit(Event::SettingsChanged);
            self.emit(Event::Toast { title: format!("Aufnahme angepasst: {what}"), sub: "Damit deine Clips flüssig bleiben".into(), err: false });
        }
    }
}

pub fn benchmark(state: std::sync::Arc<Mutex<native::bench::State>>) {
    let c = core();
    c.benching.store(true, Ordering::SeqCst);
    c.rec_tick();
    let all = c.settings();
    let game = *c.game.lock().unwrap();
    state.lock().unwrap().with_game = game.as_ref().map(|g| g.name.to_string());
    let pid = if game.is_some() { *c.game_pid.lock().unwrap() } else { 0 };
    *c.last_bench.lock().unwrap() = Some(state.clone());
    rlog("Leistungstest gestartet");
    native::bench::run(&state, &all, pid);
    let now = c.settings();
    if now.auto_quality {
        let list = native::bench::presets(&now);
        let p = {
            let st = state.lock().unwrap();
            st.recommended.and_then(|i| st.results.get(i)).map(|o| o.preset).unwrap_or(list[0])
        };
        let mut n = now.clone();
        n.fps = p.fps;
        n.quality = p.quality;
        n.max_height = p.max_height;
        n.auto_key = native::bench::hw_key(&now);
        let changed = (n.fps, n.quality, n.max_height) != (now.fps, now.quality, now.max_height);
        c.benching.store(false, Ordering::SeqCst);
        match c.save_settings(n) {
            Ok(_) => {
                rlog(&format!("Automatische Qualität: „{}“ ({} FPS, Stufe {}, max {}p)", p.name, p.fps, p.quality, p.max_height));
                c.emit(Event::SettingsChanged);
                if changed {
                    c.emit(Event::Toast { title: format!("Aufnahme optimiert: {}", p.name), sub: "Beste Qualität, die deinen PC kaum belastet".into(), err: false });
                }
            }
            Err(e) => rlog(&format!("Automatische Qualität nicht gespeichert: {e}")),
        }
    }
    c.benching.store(false, Ordering::SeqCst);
    c.rec_tick();
    rlog("Leistungstest beendet");
}

pub fn encoder_diagnose(step: impl Fn(String)) -> Result<PathBuf, String> {
    use std::process::Command;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let out = crate::paths::desktop_dir().join("ClipsFlow-Diagnose.txt");
    let _ = std::fs::remove_file(&out);
    let note = |m: &str| recorder::log_line(&out, m);
    let wait = |mut c: std::process::Child, secs: u64| -> String {
        let t = std::time::Instant::now();
        loop {
            match c.try_wait() {
                Ok(Some(s)) => return format!("Exit-Code {}", s.code().map(|c| c.to_string()).unwrap_or("?".into())),
                Ok(None) if t.elapsed() > Duration::from_secs(secs) => {
                    let _ = c.kill();
                    return format!("nach {secs} s abgebrochen (hing)");
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(200)),
                Err(e) => return e.to_string(),
            }
        }
    };
    step("AMD-Encoder (AMF) wird getestet …".into());
    let r = Command::new(&exe).args(["--encoder-diag", &out.to_string_lossy()]).spawn().map(|c| wait(c, 120)).unwrap_or_else(|e| e.to_string());
    note(&format!("AMF-Test-Prozess: {r}"));
    let videos = crate::paths::videos_dir();
    for p in 0..native::encoder::PROFILES.len() {
        step(format!("Windows-Encoder Profil {} von {} …", p + 1, native::encoder::PROFILES.len()));
        let r = Command::new(&exe)
            .args(["--rec-test", "4"])
            .env("LC_PROFILE", p.to_string())
            .env("LC_SELFTEST_LOG", &out)
            .spawn()
            .map(|c| wait(c, 40))
            .unwrap_or_else(|e| e.to_string());
        note(&format!("Profil {p} ({}): Test-Prozess {r}", native::encoder::PROFILES[p].label()));
        if let Ok(rd) = std::fs::read_dir(&videos) {
            for e in rd.flatten() {
                if e.file_name().to_string_lossy().starts_with("LightClips-Selbsttest-") {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }
    note("===== Ende der Diagnose =====");
    Ok(out)
}

struct Pending {
    at: SystemTime,
    secs: u32,
    buffered: u32,
    game: Option<games::Game>,
    native: Option<std::sync::Arc<native::NativeRecorder>>,
    temp: bool,
}
