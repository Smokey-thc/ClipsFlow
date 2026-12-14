pub mod aac;
pub mod capture;
pub mod convert;
pub mod encoder;
pub mod gpu;
pub mod h264;
pub mod media;
pub mod mp4;
pub mod ring;
pub mod shader;
pub mod camera;
pub mod overlay_gfx;
pub mod rawmouse;
pub mod amf;
pub mod diag;
pub mod amf_enc;
pub mod bench;

pub struct Totals {
    pub encoded: std::sync::atomic::AtomicU64,
    pub dropped: std::sync::atomic::AtomicU64,
    pub bytes: std::sync::atomic::AtomicU64,
    pub arrived: std::sync::atomic::AtomicU64,
}

pub static TOTALS: Totals = Totals { encoded: std::sync::atomic::AtomicU64::new(0), dropped: std::sync::atomic::AtomicU64::new(0), bytes: std::sync::atomic::AtomicU64::new(0), arrived: std::sync::atomic::AtomicU64::new(0) };

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

use crate::recorder::{AudioInfo, RecConfig};

pub struct Packet {
    pub pts: i64,
    pub dur: i64,
    pub key: bool,
    pub data: Vec<u8>,
}

#[derive(Clone)]
pub struct Log(PathBuf);
impl Log {
    pub fn new(path: &Path) -> Self {
        Log(path.to_path_buf())
    }
    pub fn line(&self, m: &str) {
        crate::recorder::log_line(&self.0, &format!("[eigen] {m}"));
    }
}

pub fn hr(e: &windows::core::Error) -> String {
    let m = e.message();
    let m = m.trim();
    format!("0x{:08X}{}{}", e.code().0 as u32, if m.is_empty() { "" } else { " " }, m)
}

pub fn private_mb() -> u64 {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
    use windows::Win32::System::Threading::GetCurrentProcess;
    unsafe {
        let mut c = PROCESS_MEMORY_COUNTERS_EX::default();
        let ok = GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS, std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32);
        if ok.is_ok() {
            c.PrivateUsage as u64 / 1_048_576
        } else {
            0
        }
    }
}

pub fn log_system(log: &Log) {
    log.line(&format!("LightClips {} · Windows-Diagnose", env!("CARGO_PKG_VERSION")));
    gpu::log_adapters(log);
    encoder::log_encoders(log);
}

pub struct NativeRecorder {
    stop: Arc<AtomicBool>,
    ring: Arc<Mutex<ring::Ring>>,
    alive: Arc<AtomicBool>,
    error: Arc<Mutex<String>>,
    pub label: String,
    pub audio: Arc<Mutex<AudioInfo>>,
    w: u32,
    h: u32,
    rate: u32,
    video: Mutex<Option<thread::JoinHandle<()>>>,
    beat: Arc<std::sync::atomic::AtomicU64>,
    started: Instant,
    first_frame: Arc<OnceLock<SystemTime>>,
    log: Log,
}

struct Ready {
    label: String,
    w: u32,
    h: u32,
}

impl NativeRecorder {
    pub fn start(dir: &Path, cfg: &RecConfig, rlog: &Path) -> Result<Self, String> {
        let log = Log::new(rlog);
        let r = crate::display::desktop_of(&cfg.monitor);
        let win = (cfg.game_pid != 0).then(|| capture::find_window(cfg.game_pid)).flatten();
        let r = match win {
            Some((_, ww, wh)) if cfg.out.is_none() => crate::display::Res { w: ww as u32, h: wh as u32 },
            _ => r,
        };
        let out = cfg.out.unwrap_or(r);
        let (w, h) = (out.w & !1, out.h & !1);
        let fps = cfg.fps.clamp(10, 240);
        let mut cap = std::env::var("LC_NATIVE_CAP").ok().and_then(|v| v.parse().ok()).unwrap_or_else(|| crate::recorder::max_mbps(w, h, fps) * 5 / 4);
        if cfg.buffer_ram {
            cap = cap.min(crate::recorder::ram_cap_mbps(cfg.clip_seconds));
        }
        let run = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let ring = if cfg.buffer_ram { ring::Ring::new_mem(&dir.join("native"), cfg.clip_seconds + crate::recorder::RAM_MARGIN_SECS, run, crate::recorder::RAM_BUDGET_MB << 20) } else { ring::Ring::new(&dir.join("native"), cfg.clip_seconds + 20, run) };
        let ring = Arc::new(Mutex::new(ring.map_err(|e| format!("Puffer-Ordner: {e}"))?));
        log.line(&format!("Puffer: {}", if cfg.buffer_ram { "im RAM".to_string() } else { dir.join("native").display().to_string() }));
        let stop = Arc::new(AtomicBool::new(false));
        let alive = Arc::new(AtomicBool::new(true));
        let error = Arc::new(Mutex::new(String::new()));
        let first_frame: Arc<OnceLock<SystemTime>> = Arc::new(OnceLock::new());
        let beat = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let started = Instant::now();
        log.line(&format!("Start: {w}×{h} @ {fps} FPS, Qualitätsstufe {}, max {cap} Mbit/s, Puffer {} s", cfg.quality, cfg.clip_seconds));

        let (ready_tx, ready_rx) = mpsc::channel::<Result<Ready, String>>();
        let video = {
            let (stop, ring, alive, error, first_frame, log, beat) = (stop.clone(), ring.clone(), alive.clone(), error.clone(), first_frame.clone(), log.clone(), beat.clone());
            let quality = cfg.quality;
            let opts = (cfg.monitor.clone(), cfg.overlay.clone(), cfg.game_pid);
            thread::Builder::new()
                .name("lc-video".into())
                .spawn(move || {
                    let r = video_loop(w, h, fps, quality, cap, &opts, &stop, &beat, started, &ring, &first_frame, &log, &ready_tx);
                    if let Err(e) = r {
                        log.line(&format!("Aufnahme beendet mit Fehler: {e}"));
                        let _ = ready_tx.send(Err(e.clone()));
                        *error.lock().unwrap() = e;
                    }
                    alive.store(false, Ordering::SeqCst);
                })
                .map_err(|e| e.to_string())?
        };
        let ready = match ready_rx.recv_timeout(Duration::from_secs(15)) {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                stop.store(true, Ordering::SeqCst);
                return Err(e);
            }
            Err(_) => {
                stop.store(true, Ordering::SeqCst);
                return Err("Start dauert zu lange (15 s)".into());
            }
        };

        let rate = crate::recorder::output_rate();
        let audio = Arc::new(Mutex::new(AudioInfo::default()));
        let (atx, arx) = mpsc::sync_channel::<crate::recorder::AudioOut>(3000);
        {
            let (ring, log, stop) = (ring.clone(), log.clone(), stop.clone());
            let separate = cfg.audio_tracks && cfg.mic;
            thread::Builder::new()
                .name("lc-aac".into())
                .spawn(move || {
                    let tracks: &[u8] = if separate { &[ring::AUDIO, ring::AUDIO_GAME, ring::AUDIO_MIC] } else { &[ring::AUDIO] };
                    let mut encs = Vec::new();
                    for _ in tracks {
                        match aac::AacEncoder::new(rate, &log) {
                            Ok(e) => encs.push(e),
                            Err(e) => return log.line(&format!("Ton aus: {e}")),
                        }
                    }
                    if separate {
                        log.line("Getrennte Tonspuren: 1 Spiel + Mikro, 2 Spiel, 3 Mikrofon");
                    }
                    let mut out = Vec::new();
                    let mut acc: Vec<Vec<f32>> = tracks.iter().map(|_| Vec::with_capacity(rate as usize / 5 + 4096)).collect();
                    let mut expect: Option<u64> = None;
                    let mut filled: u64 = 0;
                    'outer: for chunk in arx {
                        if stop.load(Ordering::SeqCst) {
                            break;
                        }
                        let n = (chunk.mix.len() / 2) as u64;
                        if let Some(e) = expect {
                            if chunk.pos > e {
                                let gap = (chunk.pos - e).min(rate as u64 * 10);
                                for a in acc.iter_mut() {
                                    a.resize(a.len() + gap as usize * 2, 0.0);
                                }
                                filled += gap;
                                log.line(&format!("Ton: Lücke von {} ms mit Stille gefüllt (insgesamt {} ms)", gap * 1000 / rate as u64, filled * 1000 / rate as u64));
                            }
                        }
                        expect = Some(chunk.pos + n);
                        let parts = [&chunk.mix, &chunk.game, &chunk.mic];
                        for (k, a) in acc.iter_mut().enumerate() {
                            if parts[k].is_empty() {
                                a.resize(a.len() + chunk.mix.len(), 0.0);
                            } else {
                                a.extend_from_slice(parts[k]);
                            }
                        }
                        if acc[0].len() < rate as usize / 5 {
                            continue;
                        }
                        for (k, enc) in encs.iter_mut().enumerate() {
                            out.clear();
                            let r = enc.encode(&acc[k], &mut out);
                            acc[k].clear();
                            if let Err(e) = r {
                                log.line(&format!("AAC-Fehler (Spur {}): {}", k + 1, hr(&e)));
                                break 'outer;
                            }
                            let mut r = ring.lock().unwrap();
                            for p in &out {
                                let _ = r.push(tracks[k], p);
                            }
                        }
                    }
                })
                .map_err(|e| e.to_string())?;
        }
        let ff = first_frame.clone();
        crate::recorder::spawn_audio_to(atx, rate, cfg, stop.clone(), audio.clone(), dir.join("audio.log"), Box::new(move || ff.get().copied()), rlog.to_path_buf());

        Ok(Self { stop, ring, alive, error, label: ready.label, audio, w: ready.w, h: ready.h, rate, video: Mutex::new(Some(video)), beat, started, first_frame, log })
    }

    pub fn is_alive(&self) -> bool {
        if !self.alive.load(Ordering::SeqCst) {
            return false;
        }
        let now = self.started.elapsed().as_millis() as u64;
        let b = self.beat.load(Ordering::Relaxed);
        if b > 0 && now.saturating_sub(b) > 8000 {
            *self.error.lock().unwrap() = "Aufnahme hing (keine Rückmeldung seit 8 s)".into();
            self.log.line("Bild-Schleife hängt seit 8 s – Aufnahme wird neu gestartet");
            return false;
        }
        true
    }
    pub fn last_error(&self) -> String {
        self.error.lock().unwrap().clone()
    }
    pub fn buffered_seconds(&self) -> u32 {
        self.ring.lock().unwrap().buffered_secs()
    }

    pub fn save(&self, secs: u32, until: Option<SystemTime>, out: &Path) -> Result<f64, String> {
        let t = Instant::now();
        thread::sleep(Duration::from_millis(150));
        let (video, audio, sps, pps, mut reader, limited) = {
            let mut r = self.ring.lock().unwrap();
            let end = until.and_then(|u| self.first_frame.get().and_then(|f| u.duration_since(*f).ok())).map(|d| d.as_nanos() as i64 / 100);
            let (v, a) = r.snapshot(secs, end).map_err(|e| format!("Puffer lesen: {e}"))?;
            (v, a, r.sps.clone(), r.pps.clone(), r.reader(), r.cut_by_limit())
        };
        if video.is_empty() {
            return Err("Puffer ist noch leer".into());
        }
        if let Some(a) = audio.first() {
            let (v0, v1) = (video.iter().map(|e| e.pts).min().unwrap_or(0), video.iter().map(|e| e.pts).max().unwrap_or(0));
            let (a0, a1) = (a.first().map(|e| e.pts).unwrap_or(0), a.last().map(|e| e.pts).unwrap_or(0));
            let span_ms = (a1 - a0) / 10_000;
            let samples_ms = (a.len().saturating_sub(1) as i64) * 1024 * 1000 / self.rate as i64;
            self.log.line(&format!(
                "Bild/Ton: Ton beginnt {:+} ms, endet {:+} ms gegenüber dem Bild · Zeitstempel {} ms vs. Pakete {} ms",
                (a0 - v0) / 10_000,
                (a1 - v1) / 10_000,
                span_ms,
                samples_ms
            ));
        }
        let part = out.with_extension("part.mp4");
        let info = mp4::write(&part, &video, &audio, &mut reader, &sps, &pps, self.w, self.h, self.rate).map_err(|e| {
            let _ = std::fs::remove_file(&part);
            format!("MP4 schreiben: {e}")
        })?;
        std::fs::rename(&part, out).map_err(|e| format!("Umbenennen: {e}"))?;
        if limited && info.duration + 2.0 < secs as f64 {
            self.log.line(&format!("Clip kürzer als eingestellt ({:.0} von {secs} s): RAM-Grenze von {} MB erreicht", info.duration, crate::recorder::RAM_BUDGET_MB));
        }
        self.log.line(&format!(
            "Clip gespeichert: {:.1} s, {} Bilder, {} Ton-Pakete in {} Spur(en), {:.1} MB in {} ms",
            info.duration,
            info.frames,
            audio.iter().map(|t| t.len()).sum::<usize>(),
            audio.len(),
            info.bytes as f64 / 1_048_576.0,
            t.elapsed().as_millis()
        ));
        Ok(info.duration)
    }

    pub fn stop(self) {
        self.stop_now();
    }
    pub fn stop_now(&self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.video.lock().unwrap().take() {
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                let _ = h.join();
                let _ = tx.send(());
            });
            if rx.recv_timeout(Duration::from_secs(3)).is_err() {
                self.log.line("Bild-Schleife reagiert nicht – wird zurückgelassen");
            }
        }
    }
}

impl Drop for NativeRecorder {
    fn drop(&mut self) {
        self.stop_now();
    }
}

#[allow(clippy::too_many_arguments)]
fn video_loop(
    w: u32,
    h: u32,
    fps: u32,
    quality: u32,
    cap: u32,
    opts: &(String, overlay_gfx::OverlayCfg, u32),
    stop: &AtomicBool,
    beat: &std::sync::atomic::AtomicU64,
    started: Instant,
    ring: &Mutex<ring::Ring>,
    first_frame: &OnceLock<SystemTime>,
    log: &Log,
    ready: &mpsc::Sender<Result<Ready, String>>,
) -> Result<(), String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let mut clock = Clock { t0: None, last_n: -1, ready_sent: false, profile: None, profile_ok: false, gpu_key: None, amf_failed: false };
    let mut restarts: Vec<Instant> = Vec::new();
    loop {
        if stop.load(Ordering::SeqCst) {
            return Ok(());
        }
        let r = session(w, h, fps, quality, cap, opts, stop, beat, started, ring, first_frame, log, ready, &mut clock);
        match r {
            Ok(()) => return Ok(()),
            Err(e) if e.starts_with(NO_OUTPUT) && !clock.profile_ok => {
                let cur = clock.profile.unwrap_or(0);
                if cur + 1 >= encoder::PROFILES.len() {
                    if let Some(key) = &clock.gpu_key {
                        save_profile(log, key, "none");
                    }
                    return Err(format!("Encoder liefert mit keinem Profil Bilder, auch nicht über die CPU – gemerkt ({})", &e[NO_OUTPUT.len()..]));
                }
                log.line(&format!("Profil {cur}: {}", &e[NO_OUTPUT.len()..]));
                clock.profile = Some(cur + 1);
                log.line(&format!("Profil {cur} liefert keine Bilder – versuche Profil {} ({})", cur + 1, encoder::PROFILES[cur + 1].label()));
            }
            Err(e) if !clock.ready_sent => return Err(e),
            Err(e) => {
                restarts.retain(|t| t.elapsed() < Duration::from_secs(120));
                restarts.push(Instant::now());
                if restarts.len() > 6 {
                    return Err(format!("{e} (6 Neustarts in 2 Minuten – gebe auf)"));
                }
                log.line(&format!("Problem: {e} – baue die Aufnahme neu auf (Versuch {}), Puffer bleibt erhalten", restarts.len()));
                let wait = Duration::from_millis(300 * restarts.len() as u64);
                let t = Instant::now();
                while t.elapsed() < wait && !stop.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(20));
                }
            }
        }
    }
}

struct Clock {
    t0: Option<Instant>,
    last_n: i64,
    ready_sent: bool,
    profile: Option<usize>,
    profile_ok: bool,
    gpu_key: Option<String>,
    amf_failed: bool,
}

enum Enc {
    Mf(encoder::VideoEncoder),
    Amf(amf_enc::AmfEncoder),
}

impl Enc {
    fn poll(&mut self, out: &mut Vec<Packet>, log: &Log) -> Result<(), String> {
        match self {
            Enc::Mf(e) => e.poll(out, log).map_err(|e| format!("Encoder: {}", hr(&e))),
            Enc::Amf(e) => e.poll(out),
        }
    }
    fn push(&mut self, tex: &windows::Win32::Graphics::Direct3D11::ID3D11Texture2D, busy: Arc<AtomicBool>, pts: i64) -> Result<bool, String> {
        match self {
            Enc::Mf(e) => e.push(tex, busy, pts).map_err(|e| format!("Encoder-Eingabe: {}", hr(&e))),
            Enc::Amf(e) => e.push(tex, busy, pts),
        }
    }
    fn regulate(&mut self, bits: u64, cap: u64, log: &Log) {
        match self {
            Enc::Mf(e) => e.regulate(bits, cap, log),
            Enc::Amf(e) => e.regulate(bits, cap, log),
        }
    }
    fn uses_bframes(&self) -> bool {
        match self {
            Enc::Mf(e) => e.uses_bframes(),
            Enc::Amf(_) => false,
        }
    }
    fn diag(&self) -> String {
        match self {
            Enc::Mf(e) => e.diag(),
            Enc::Amf(e) => e.diag(),
        }
    }
    fn qp(&self) -> u64 {
        match self {
            Enc::Mf(e) => e.qp,
            Enc::Amf(e) => e.qp,
        }
    }
    fn force_key(&self) -> bool {
        match self {
            Enc::Mf(e) => e.force_key(),
            Enc::Amf(_) => false,
        }
    }
    fn is_amf(&self) -> bool {
        matches!(self, Enc::Amf(_))
    }
}

const NO_OUTPUT: &str = "KEINE_AUSGABE:";

fn profile_file(log: &Log) -> PathBuf {
    log.0.with_file_name("native-profile.txt")
}
fn gpu_key(gpu: &gpu::Gpu) -> String {
    format!("{} {}", gpu.name, gpu.driver)
}
enum Saved {
    Unknown,
    Works(usize),
    Unusable,
}
fn load_profile(log: &Log, key: &str) -> Saved {
    let v = std::fs::read_to_string(profile_file(log)).ok().and_then(|s| s.lines().find_map(|l| l.strip_prefix(&format!("{key}|")).map(|v| v.trim().to_string())));
    match v.as_deref() {
        Some("none") => Saved::Unusable,
        Some(n) => n.parse::<usize>().ok().filter(|&i| i < encoder::PROFILES.len()).map(Saved::Works).unwrap_or(Saved::Unknown),
        None => Saved::Unknown,
    }
}
fn save_profile(log: &Log, key: &str, val: &str) {
    let mut lines: Vec<String> = std::fs::read_to_string(profile_file(log)).unwrap_or_default().lines().filter(|l| !l.starts_with(&format!("{key}|"))).map(String::from).collect();
    lines.push(format!("{key}|{val}"));
    let _ = std::fs::write(profile_file(log), lines.join("\n"));
}
fn mf_profile(clock: &mut Clock, log: &Log, key: &str) -> Result<usize, String> {
    if clock.profile.is_none() {
        let forced = std::env::var("LC_PROFILE").ok().and_then(|v| v.parse::<usize>().ok()).filter(|&i| i < encoder::PROFILES.len());
        clock.profile = Some(match (forced, load_profile(log, key)) {
            (Some(i), _) => i,
            (None, Saved::Works(i)) => i,
            (None, Saved::Unknown) => 0,
            (None, Saved::Unusable) => {
                return Err(format!("Eigener Recorder läuft mit {key} nicht (gemerkt) – nach einem Treiber-Update wird neu probiert"));
            }
        });
    }
    Ok(clock.profile.unwrap())
}

#[allow(clippy::too_many_arguments)]
fn session(
    w: u32,
    h: u32,
    fps: u32,
    quality: u32,
    cap: u32,
    opts: &(String, overlay_gfx::OverlayCfg, u32),
    stop: &AtomicBool,
    beat: &std::sync::atomic::AtomicU64,
    started: Instant,
    ring: &Mutex<ring::Ring>,
    first_frame: &OnceLock<SystemTime>,
    log: &Log,
    ready: &mpsc::Sender<Result<Ready, String>>,
    clock: &mut Clock,
) -> Result<(), String> {
    let game_win = if opts.2 != 0 {
        let w = capture::find_window(opts.2);
        match w {
            Some((_, ww, wh)) => log.line(&format!("Nur Spiel: Fenster von Prozess {} ({ww}×{wh})", opts.2)),
            None => log.line(&format!("Nur Spiel: kein Fenster von Prozess {} gefunden – nehme den ganzen Monitor", opts.2)),
        }
        w.map(|w| w.0)
    } else {
        None
    };
    let mon = match game_win {
        Some(hw) => unsafe { windows::Win32::Graphics::Gdi::MonitorFromWindow(hw, windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTOPRIMARY) },
        None => crate::display::selected(&opts.0)
            .map(|m| windows::Win32::Graphics::Gdi::HMONITOR(m.handle as _))
            .unwrap_or_else(|| unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) }),
    };
    if !opts.0.is_empty() && game_win.is_none() {
        log.line(&format!("Monitor: {}", opts.0));
    }
    let gpu = gpu::create(mon, log).map_err(|e| format!("Grafikkarte: {}", hr(&e)))?;
    let cap_ = match game_win {
        Some(hw) => match capture::Capture::start_window(&gpu, hw, log) {
            Ok(c) => c,
            Err(e) => {
                log.line(&format!("Spiel-Fenster aufnehmen nicht möglich ({}) – nehme den ganzen Monitor", hr(&e)));
                capture::Capture::start(&gpu, mon, log).map_err(|e| format!("Bildschirmaufnahme (WGC): {}", hr(&e)))?
            }
        },
        None => capture::Capture::start(&gpu, mon, log).map_err(|e| format!("Bildschirmaufnahme (WGC): {}", hr(&e)))?,
    };
    let key = gpu_key(&gpu);
    let try_amf = gpu.vendor == 0x1002 && !clock.amf_failed && std::env::var("LC_PROFILE").is_err() && std::env::var("LC_NO_AMF").is_err();
    let amf = if try_amf {
        match amf_enc::AmfEncoder::new(&gpu, w, h, fps, quality, log) {
            Ok(e) => Some(e),
            Err(e) => {
                log.line(&format!("AMF nicht nutzbar ({e}) – nehme Windows-Encoder"));
                clock.amf_failed = true;
                None
            }
        }
    } else {
        None
    };
    let (mut enc, prof_idx) = match amf {
        Some(e) => (Enc::Amf(e), None),
        None => {
            let p = mf_profile(clock, log, &key)?;
            (Enc::Mf(encoder::VideoEncoder::new(&gpu, w, h, fps, quality, cap, encoder::PROFILES[p], log)?), Some(p))
        }
    };
    let mut conv = convert::Converter::new(&gpu, w, h, fps, enc.uses_bframes(), log).map_err(|e| format!("Umrechnung: {}", hr(&e)))?;
    let mut ov = if opts.1.any() {
        match overlay_gfx::Overlay::new(&gpu, w, h, &opts.1, log) {
            Ok(o) => Some(o),
            Err(e) => {
                log.line(&format!("Einblendungen nicht möglich: {}", hr(&e)));
                None
            }
        }
    } else {
        None
    };
    if !clock.ready_sent {
        let label = format!("{}{} · eigener Recorder", short_vendor(gpu.vendor), if enc.is_amf() { " AMF" } else { "" });
        let _ = ready.send(Ok(Ready { label, w, h }));
        clock.ready_sent = true;
    }

    let wait = Instant::now();
    while cap_.latest(log).is_none() {
        beat.store(started.elapsed().as_millis().max(1) as u64, Ordering::Relaxed);
        if stop.load(Ordering::SeqCst) {
            return Ok(());
        }
        if wait.elapsed() > Duration::from_secs(10) {
            return Err("WGC liefert keine Bilder (10 s)".into());
        }
        thread::sleep(Duration::from_millis(5));
    }

    let period = 10_000_000f64 / fps as f64;
    let t0 = *clock.t0.get_or_insert_with(|| {
        let _ = first_frame.set(SystemTime::now());
        Instant::now()
    });
    let mut out = Vec::new();
    let (mut encoded, mut dropped, mut bytes) = (0u64, 0u64, 0u64);
    let (mut late, mut no_credit, mut no_slot) = (0u64, 0u64, 0u64);
    let mut window: std::collections::VecDeque<(Instant, u64)> = std::collections::VecDeque::new();
    let mut reg_at = Instant::now();
    let mut stats_at = Instant::now();
    let mut check_at = Instant::now();
    let mut first_packet = true;
    let mut arrived_last = cap_.arrived.load(Ordering::Relaxed);
    let mut last_output = Instant::now();
    let mut pending_since_output = 0u32;
    // encode only frames that changed; force a keyframe every 4 s since the GOP counts frames
    let mut vfr = std::env::var("LC_CFR").is_err() && enc.force_key();
    let (mut used_arrived, mut last_push, mut last_key, mut last_key_pkt) = (u64::MAX, Instant::now(), Instant::now(), Instant::now());
    let (mut same, mut keys) = (0u64, 0u64);
    if !vfr {
        log.line("Feste Bildrate: jedes Bild wird kodiert");
    }
    let sim_noout = std::env::var("LC_TEST_NOOUT").ok().and_then(|v| v.parse::<usize>().ok()).is_some_and(|n| prof_idx.is_some_and(|p| p < n));

    while !stop.load(Ordering::SeqCst) {
        beat.store(started.elapsed().as_millis().max(1) as u64, Ordering::Relaxed);
        if let Err(e) = enc.poll(&mut out, log) {
            if enc.is_amf() {
                clock.amf_failed = true;
            }
            return Err(e);
        }
        if sim_noout {
            out.clear();
        }
        if !out.is_empty() {
            last_output = Instant::now();
            pending_since_output = 0;
            let mut r = ring.lock().unwrap();
            for p in out.drain(..) {
                if first_packet {
                    first_packet = false;
                    log.line(&format!("Erstes Paket: {} Bytes, Keyframe {}, SPS/PPS {}", p.data.len(), p.key, h264::param_sets(&p.data).is_some()));
                    if let (false, Some(pi)) = (clock.profile_ok, prof_idx) {
                        clock.profile_ok = true;
                        if std::env::var("LC_PROFILE").is_err() {
                            save_profile(log, &key, &pi.to_string());
                        }
                        log.line(&format!("Profil {pi} funktioniert ({}) – gemerkt für {}", encoder::PROFILES[pi].label(), gpu.name));
                    } else if enc.is_amf() {
                        log.line(&format!("AMD AMF liefert Bilder auf {}", gpu.name));
                    }
                }
                bytes += p.data.len() as u64;
                keys += p.key as u64;
                if p.key {
                    last_key_pkt = Instant::now();
                }
                TOTALS.bytes.fetch_add(p.data.len() as u64, Ordering::Relaxed);
                window.push_back((Instant::now(), p.data.len() as u64));
                r.push(ring::VIDEO, &p).map_err(|e| format!("Puffer schreiben: {e}"))?;
            }
        }

        let n = (t0.elapsed().as_nanos() as f64 / 100.0 / period) as i64;
        if n > clock.last_n {
            if n > clock.last_n + 1 && clock.last_n >= 0 {
                dropped += (n - clock.last_n - 1) as u64;
                late += (n - clock.last_n - 1) as u64;
                TOTALS.dropped.fetch_add((n - clock.last_n - 1) as u64, Ordering::Relaxed);
            }
            clock.last_n = n;
            let arrived_now = cap_.arrived.load(Ordering::Relaxed);
            if let Some(f) = cap_.latest(log) {
                let conv_r = {
                    let _gpu_lock = if ov.is_some() { gpu.lock() } else { None };
                    let mut ov_changed = false;
                    if let Some(o) = ov.as_mut() {
                        match o.update() {
                            Ok(c) => ov_changed = c,
                            Err(e) => {
                                log.line(&format!("Einblendung: {} – abgeschaltet", hr(&e)));
                                ov = None;
                            }
                        }
                    }
                    let due = !vfr || arrived_now != used_arrived || ov_changed || last_push.elapsed() >= Duration::from_millis(100);
                    if due {
                        Some(conv.convert(&f.tex, f.w, f.h, ov.as_ref().map(|o| (&o.srv, o.params())), log).map_err(|e| format!("Umrechnung: {}", hr(&e)))?)
                    } else {
                        None
                    }
                };
                drop(f);
                let pts = (n as f64 * period) as i64;
                match conv_r {
                    None => same += 1,
                    Some(Some((tex, busy))) => {
                        if vfr && last_key.elapsed() >= Duration::from_secs(4) && enc.force_key() {
                            last_key = Instant::now();
                        }
                        let pushed = match enc.push(&tex, busy, pts) {
                            Ok(b) => b,
                            Err(e) => {
                                if enc.is_amf() {
                                    clock.amf_failed = true;
                                }
                                return Err(e);
                            }
                        };
                        if pushed {
                            encoded += 1;
                            TOTALS.encoded.fetch_add(1, Ordering::Relaxed);
                            pending_since_output += 1;
                            used_arrived = arrived_now;
                            last_push = Instant::now();
                        } else {
                            no_credit += 1;
                            // with vfr the same new frame is tried again next tick
                            if !vfr {
                                dropped += 1;
                                TOTALS.dropped.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    }
                    Some(None) => {
                        dropped += 1;
                        no_slot += 1;
                        TOTALS.dropped.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        }

        if reg_at.elapsed() >= Duration::from_millis(250) {
            reg_at = Instant::now();
            while window.front().is_some_and(|(t, _)| t.elapsed() > Duration::from_secs(1)) {
                window.pop_front();
            }
            let bits: u64 = window.iter().map(|(_, b)| b * 8).sum();
            enc.regulate(bits, cap as u64 * 1_000_000, log);
        }

        if check_at.elapsed() >= Duration::from_millis(500) {
            check_at = Instant::now();
            static TEST_FAILS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            if let Some(at) = std::env::var("LC_TEST_FAIL_AT").ok().and_then(|v| v.parse::<u64>().ok()) {
                let k = TEST_FAILS.load(Ordering::SeqCst);
                if k < 4 && t0.elapsed() > Duration::from_secs(at * (k + 1)) {
                    TEST_FAILS.fetch_add(1, Ordering::SeqCst);
                    return Err("Testfehler (absichtlich)".into());
                }
            }
            if vfr && last_key_pkt.elapsed() > Duration::from_secs(9) {
                vfr = false;
                log.line("Encoder setzt keine Keyframes auf Zuruf – zurück zu fester Bildrate");
            }
            if cap_.closed() {
                return Err("Bildschirmquelle wurde geschlossen".into());
            }
            if let Err(e) = unsafe { gpu.device.GetDeviceRemovedReason() } {
                return Err(format!("Grafiktreiber wurde zurückgesetzt ({})", hr(&e)));
            }
            let now_mon = crate::display::handle_of(&opts.0).unwrap_or(0);
            if game_win.is_none() && now_mon != 0 && now_mon != mon.0 as isize {
                return Err("Monitor hat gewechselt".into());
            }
            if pending_since_output > 0 && last_output.elapsed() > Duration::from_secs(3) {
                let msg = format!("Encoder liefert seit 3 s nichts ({} Bilder offen) – {}", pending_since_output, enc.diag());
                if enc.is_amf() {
                    clock.amf_failed = true;
                    return Err(format!("AMF: {msg} – wechsle auf Windows-Encoder"));
                }
                return Err(if first_packet { format!("{NO_OUTPUT}{msg}") } else { msg });
            }
        }

        if stats_at.elapsed() >= Duration::from_secs(10) {
            let secs = stats_at.elapsed().as_secs_f64();
            let arrived = cap_.arrived.load(Ordering::Relaxed);
            log.line(&format!(
                "Status: {:.0} Bilder/s vom Bildschirm, {:.0} kodiert/s, {} ausgelassen (zu spät {late}, Encoder voll {no_credit}, kein Platz {no_slot}), {same} unverändert, {keys} Keyframes, {:.1} Mbit/s (QP {}), Puffer {} s, RAM LightClips {} MB",
                (arrived - arrived_last) as f64 / secs,
                encoded as f64 / secs,
                dropped,
                bytes as f64 * 8.0 / secs / 1e6,
                enc.qp(),
                ring.lock().unwrap().buffered_secs(),
                private_mb()
            ));
            if let Some(o) = ov.as_mut() {
                log.line(&o.take_stat(secs));
            }
            TOTALS.arrived.fetch_add(arrived.saturating_sub(arrived_last), Ordering::Relaxed);
            arrived_last = arrived;
            encoded = 0;
            dropped = 0;
            (late, no_credit, no_slot, same, keys) = (0, 0, 0, 0, 0);
            bytes = 0;
            stats_at = Instant::now();
        }

        let next = t0 + Duration::from_nanos(((clock.last_n + 1) as f64 * period * 100.0) as u64);
        let now = Instant::now();
        if next > now {
            thread::sleep(next - now);
        }
    }
    log.line("Aufnahme gestoppt");
    Ok(())
}

fn short_vendor(v: u32) -> &'static str {
    match v {
        0x10DE => "NVIDIA",
        0x1002 | 0x1022 => "AMD",
        0x8086 => "Intel",
        _ => "GPU",
    }
}

pub fn self_test(secs: u32) {
    let base = std::env::var("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir()).join("app.lightclips.desktop");
    let rlog = std::env::var("LC_SELFTEST_LOG").map(PathBuf::from).unwrap_or_else(|_| base.join("recorder.log"));
    let log = Log::new(&rlog);
    log.line(&format!("===== Selbsttest {secs} s (Profil {}) =====", std::env::var("LC_PROFILE").unwrap_or_else(|_| "gemerkt".into())));
    log_system(&log);
    let cfg = RecConfig {
        fps: std::env::var("LC_TEST_FPS").ok().and_then(|v| v.parse().ok()).unwrap_or(60),
        quality: 15,
        clip_seconds: secs.max(5),
        mic: std::env::var("LC_TEST_MIC").is_ok(),
        audio_tracks: std::env::var("LC_TEST_TRACKS").is_ok(),
        game_pid: std::env::var("LC_TEST_PID").ok().and_then(|v| v.parse().ok()).unwrap_or(0),
        audio_pid: std::env::var("LC_TEST_AUDIOPID").ok().and_then(|v| v.parse().ok()).unwrap_or(0),
        out: if std::env::var("LC_TEST_STRETCH").is_ok() { crate::display::stretch_target_of(&std::env::var("LC_TEST_MONITOR").unwrap_or_default()) } else { None },
        out_dev: std::env::var("LC_TEST_OUTDEV").unwrap_or_default(),
        in_dev: std::env::var("LC_TEST_INDEV").unwrap_or_default(),
        monitor: std::env::var("LC_TEST_MONITOR").unwrap_or_default(),
        overlay: if std::env::var("LC_TEST_OVERLAY").is_ok() {
            overlay_gfx::OverlayCfg { facecam: std::env::var("LC_TEST_OVERLAY").as_deref() != Ok("input"), cam_device: String::new(), cam_pos: "br".into(), cam_size: 2, cam_shape: "round".into(), input: true, input_pos: "bl".into(), input_style: std::env::var("LC_TEST_STYLE").ok().and_then(|v| v.parse().ok()).unwrap_or(1), cam_style: std::env::var("LC_TEST_STYLE").ok().and_then(|v| v.parse().ok()).unwrap_or(1) }
        } else {
            Default::default()
        },
        buffer_ram: std::env::var("LC_TEST_RAM").is_ok(),
        buffer_dir: base.join("buffer-test"),
    };
    let dir = base.join("buffer-test");
    match NativeRecorder::start(&dir, &cfg, &rlog) {
        Err(e) => log.line(&format!("SELBSTTEST FEHLGESCHLAGEN beim Start: {e}")),
        Ok(rec) => {
            log.line(&format!("Läuft: {}", rec.label));
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(secs as u64 + 2) && rec.is_alive() {
                thread::sleep(Duration::from_millis(200));
            }
            if !rec.is_alive() {
                log.line(&format!("SELBSTTEST: Aufnahme abgebrochen: {}", rec.last_error()));
            }
            let videos = std::env::var("USERPROFILE").map(|p| PathBuf::from(p).join("Videos")).unwrap_or_else(|_| base.clone());
            let out = videos.join(format!("LightClips-Selbsttest-{}.mp4", chrono::Local::now().format("%Y-%m-%d_%H-%M-%S")));
            match rec.save(secs, None, &out) {
                Ok(d) => log.line(&format!("SELBSTTEST OK: {} ({d:.1} s)", out.display())),
                Err(e) => log.line(&format!("SELBSTTEST: Speichern fehlgeschlagen: {e}")),
            }
            rec.stop();
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    unsafe {
        use windows::Win32::Foundation::FILETIME;
        let (mut a, mut b, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        if windows::Win32::System::Threading::GetProcessTimes(windows::Win32::System::Threading::GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u).is_ok() {
            let t = |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 1e7;
            log.line(&format!("SELBSTTEST CPU: {:.2} s Kernel + {:.2} s Nutzer, RAM {} MB", t(k), t(u), private_mb()));
        }
    }
    log.line("===== Selbsttest Ende =====");
}

pub fn enc_bench(input: &Path, out: &Path, w: u32, h: u32, fps: u32) {
    use std::io::Read;
    use std::os::windows::process::CommandExt;
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
    let base = std::env::var("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir()).join("app.lightclips.desktop");
    let log = Log::new(&base.join("recorder.log"));
    let run = || -> Result<String, String> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let ff = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("ffmpeg.exe");
        let mut child = std::process::Command::new(ff)
            .args(["-hide_banner", "-loglevel", "error", "-i"])
            .arg(input)
            .args(["-f", "rawvideo", "-pix_fmt", "bgra", "-"])
            .creation_flags(0x0800_0000)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let mut src = child.stdout.take().unwrap();
        let mon = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
        let gpu = gpu::create(mon, &log).map_err(|e| hr(&e))?;
        let cap = std::env::var("LC_NATIVE_CAP").ok().and_then(|v| v.parse().ok()).unwrap_or_else(|| crate::recorder::max_mbps(w, h, fps));
        let bench_prof = std::env::var("LC_PROFILE").ok().and_then(|v| v.parse::<usize>().ok()).unwrap_or(0).min(encoder::PROFILES.len() - 1);
        let mut enc = encoder::VideoEncoder::new(&gpu, w, h, fps, 15, cap, encoder::PROFILES[bench_prof], &log)?;
        let mut conv = convert::Converter::new(&gpu, w, h, fps, enc.uses_bframes(), &log).map_err(|e| hr(&e))?;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut tex = None;
        unsafe { gpu.device.CreateTexture2D(&desc, None, Some(&mut tex)).map_err(|e| hr(&e))? };
        let tex = tex.unwrap();
        let dir = std::env::temp_dir().join("lc-encbench");
        let ring = Mutex::new(ring::Ring::new(&dir, 100_000, 1).map_err(|e| e.to_string())?);
        let mut frame = vec![0u8; (w * h * 4) as usize];
        let mut raw = if std::env::var("LC_BENCH_RAW").is_ok() {
            let sd = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut st = None;
            unsafe { gpu.device.CreateTexture2D(&sd, None, Some(&mut st)).map_err(|e| hr(&e))? };
            Some((std::io::BufWriter::new(std::fs::File::create(out).map_err(|e| e.to_string())?), st.unwrap()))
        } else {
            None
        };
        let period = 10_000_000f64 / fps as f64;
        let (mut n, mut pk, mut sec_bytes) = (0i64, Vec::new(), 0u64);
        let store = |pk: &mut Vec<Packet>, sec: &mut u64| -> Result<(), String> {
            let mut r = ring.lock().unwrap();
            for p in pk.drain(..) {
                *sec += p.data.len() as u64;
                r.push(ring::VIDEO, &p).map_err(|e| e.to_string())?;
            }
            Ok(())
        };
        while src.read_exact(&mut frame).is_ok() {
            unsafe { gpu.ctx.UpdateSubresource(&tex, 0, None, frame.as_ptr() as _, w * 4, 0) };
            let (nv, busy) = loop {
                if let Some(x) = conv.convert(&tex, w, h, None, &log).map_err(|e| hr(&e))? {
                    break x;
                }
                if raw.is_some() {
                    return Err("kein freier Platz".into());
                }
                enc.poll(&mut pk, &log).map_err(|e| hr(&e))?;
                store(&mut pk, &mut sec_bytes)?;
                thread::sleep(Duration::from_millis(1));
            };
            if let Some((f, st)) = raw.as_mut() {
                use std::io::Write;
                unsafe {
                    gpu.ctx.CopyResource(&*st, &nv);
                    let mut m = D3D11_MAPPED_SUBRESOURCE::default();
                    gpu.ctx.Map(&*st, 0, D3D11_MAP_READ, 0, Some(&mut m)).map_err(|e| hr(&e))?;
                    let base = m.pData as *const u8;
                    for row in 0..(h + h / 2) as usize {
                        f.write_all(std::slice::from_raw_parts(base.add(row * m.RowPitch as usize), w as usize)).map_err(|e| e.to_string())?;
                    }
                    gpu.ctx.Unmap(&*st, 0);
                }
                busy.store(false, std::sync::atomic::Ordering::Release);
                n += 1;
                continue;
            }
            loop {
                enc.poll(&mut pk, &log).map_err(|e| hr(&e))?;
                store(&mut pk, &mut sec_bytes)?;
                if enc.has_credit() {
                    break;
                }
                thread::sleep(Duration::from_millis(1));
            }
            enc.push(&nv, busy, (n as f64 * period) as i64).map_err(|e| hr(&e))?;
            n += 1;
            if n % fps as i64 == 0 {
                enc.regulate(sec_bytes * 8, cap as u64 * 1_000_000, &log);
                sec_bytes = 0;
            }
        }
        if raw.is_some() {
            drop(raw);
            let _ = child.wait();
            return Ok(format!("{n} Bilder roh (NV12) geschrieben"));
        }
        enc.drain(&mut pk, &log).map_err(|e| hr(&e))?;
        store(&mut pk, &mut sec_bytes)?;
        let _ = child.wait();
        let mut r = ring.lock().unwrap();
        let (video, _) = r.snapshot(100_000, None).map_err(|e| e.to_string())?;
        let (sps, pps, mut reader) = (r.sps.clone(), r.pps.clone(), r.reader());
        let info = mp4::write(out, &video, &[], &mut reader, &sps, &pps, w, h, 48000).map_err(|e| e.to_string())?;
        drop(r);
        let _ = std::fs::remove_dir_all(&dir);
        Ok(format!("{n} Bilder rein, {} raus, {:.1} s, {:.1} MB · {}", info.frames, info.duration, info.bytes as f64 / 1_048_576.0, enc.mode))
    };
    match run() {
        Ok(s) => log.line(&format!("TESTBANK OK: {s}")),
        Err(e) => log.line(&format!("TESTBANK FEHLER: {e}")),
    }
}
