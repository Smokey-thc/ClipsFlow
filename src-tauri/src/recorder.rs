use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::display::Res;

pub fn max_mbps(w: u32, h: u32, fps: u32) -> u32 {
    let px = w as u64 * h as u64 * fps as u64;
    ((px * 50 / (1920 * 1080 * 60)) as u32).clamp(30, 150)
}

pub const RAM_BUDGET_MB: u64 = 900;
pub const RAM_MARGIN_SECS: u32 = 6;

pub fn ram_cap_mbps(clip_seconds: u32) -> u32 {
    ((RAM_BUDGET_MB * 8 / (clip_seconds + RAM_MARGIN_SECS).max(1) as u64) as u32).clamp(8, 150)
}

pub fn pipeline_label(p: &str) -> String {
    p.split_once('|').map(|(_, l)| l).unwrap_or(p).to_string()
}

#[derive(Clone, PartialEq)]
pub struct RecConfig {
    pub fps: u32,
    pub quality: u32,
    pub clip_seconds: u32,
    pub mic: bool,
    pub audio_tracks: bool,
    pub game_pid: u32,
    pub audio_pid: u32,
    pub out: Option<Res>,
    pub out_dev: String,
    pub in_dev: String,
    pub monitor: String,
    pub overlay: crate::native::overlay_gfx::OverlayCfg,
    pub buffer_ram: bool,
    pub buffer_dir: PathBuf,
}

pub struct Recorder {
    pub native: Option<Arc<crate::native::NativeRecorder>>,
    pub audio: Arc<Mutex<AudioInfo>>,
    pub cfg: RecConfig,
    pub encoder: String,
    pub started: Instant,
}

impl Recorder {
    pub fn start_native(dir: &Path, cfg: RecConfig) -> Result<Self, String> {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if n.ends_with(".ts") || n == "ffmpeg.log" {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
        let rlog = crate::paths::log_file();
        let n = crate::native::NativeRecorder::start(dir, &cfg, &rlog)?;
        Ok(Self {
            audio: n.audio.clone(),
            encoder: format!("native|{}", n.label),
            native: Some(Arc::new(n)),
            cfg,
            started: Instant::now(),
        })
    }

    pub fn is_alive(&mut self) -> bool {
        self.native.as_ref().map(|n| n.is_alive()).unwrap_or(false)
    }

    pub fn last_error(&self) -> String {
        self.native.as_ref().map(|n| n.last_error()).unwrap_or_default()
    }

    pub fn buffered_seconds(&self) -> u32 {
        self.native.as_ref().map(|n| n.buffered_seconds().min(self.cfg.clip_seconds)).unwrap_or(0)
    }

    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        if let Some(n) = self.native.take() {
            n.stop_now();
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.shutdown();
    }
}

const AUDIO_RATE: u32 = 48_000;

pub fn output_rate() -> u32 {
    AUDIO_RATE
}

type Ring = Arc<Mutex<VecDeque<f32>>>;

struct Resampler {
    step: f64,
    pos: f64,
    prev: (f32, f32),
}

impl Resampler {
    fn new(in_rate: u32) -> Self {
        Self { step: in_rate as f64 / AUDIO_RATE as f64, pos: 1.0, prev: (0.0, 0.0) }
    }
    fn push(&mut self, frames: &[(f32, f32)], out: &mut VecDeque<f32>) {
        if (self.step - 1.0).abs() < 1e-9 {
            for &(l, r) in frames {
                out.push_back(l);
                out.push_back(r);
            }
            return;
        }
        let at = |i: usize, prev: (f32, f32)| if i == 0 { prev } else { frames[i - 1] };
        let n = frames.len() as f64;
        while self.pos <= n {
            let i = self.pos.floor() as usize;
            let f = (self.pos - i as f64) as f32;
            let a = at(i, self.prev);
            let b = if i < frames.len() { at(i + 1, self.prev) } else { a };
            out.push_back(a.0 + (b.0 - a.0) * f);
            out.push_back(a.1 + (b.1 - a.1) * f);
            self.pos += self.step;
        }
        self.pos -= n;
        if let Some(&last) = frames.last() {
            self.prev = last;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn resample_44k_to_48k() {
        let mut rs = super::Resampler::new(44_100);
        let mut out = std::collections::VecDeque::new();
        let all: Vec<(f32, f32)> = (0..44_100).map(|i| { let s = (i as f32 * 2.0 * std::f32::consts::PI * 1000.0 / 44_100.0).sin(); (s, -s) }).collect();
        for chunk in all.chunks(441) {
            rs.push(chunk, &mut out);
        }
        let frames = out.len() / 2;
        assert!((47_990..=48_001).contains(&frames), "{frames}");
        let l: Vec<f32> = out.iter().step_by(2).copied().collect();
        let zc = l.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count();
        assert!((1990..=2010).contains(&zc), "{zc}");
    }

    #[test]
    fn downmix_keeps_surround() {
        let mut s = [0.0f32; 8];
        s[4] = 0.5;
        let (l, r) = super::downmix(&s, 8);
        assert!(l > 0.3 && r.abs() < 1e-6);
        s = [0.0; 8];
        s[2] = 0.5;
        let (l, r) = super::downmix(&s, 8);
        assert!(l > 0.3 && r > 0.3);
    }

    #[test]
    #[ignore]
    fn surround_tone() {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        let chan: usize = std::env::var("LC_CH").ok().and_then(|v| v.parse().ok()).unwrap_or(4);
        let dev = cpal::default_host().default_output_device().unwrap();
        let sc = dev.default_output_config().unwrap();
        let cfg = sc.config();
        let ch = cfg.channels as usize;
        println!("Gerät {} – {} Kanäle, Ton auf Kanal {chan}", dev.name().unwrap(), ch);
        let rate = cfg.sample_rate.0 as f32;
        let mut n = 0u64;
        let stream = dev
            .build_output_stream(
                &cfg,
                move |out: &mut [f32], _| {
                    for fr in out.chunks_mut(ch) {
                        let v = (n as f32 * 2.0 * std::f32::consts::PI * 2000.0 / rate).sin() * 0.4;
                        for (i, x) in fr.iter_mut().enumerate() {
                            *x = if i == chan { v } else { 0.0 };
                        }
                        n += 1;
                    }
                },
                |e| eprintln!("{e}"),
                None,
            )
            .unwrap();
        stream.play().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1500));
    }
}

#[derive(Clone, Default)]
pub struct AudioInfo {
    pub device: String,
    pub restarts: u32,
    pub problem: String,
    pub fallback: bool,
}

impl AudioInfo {
    pub fn label(&self) -> String {
        if self.device.is_empty() {
            return if self.problem.is_empty() { "Kein Ausgabegerät gefunden".into() } else { self.problem.clone() };
        }
        let mut s = self.device.clone();
        if self.fallback {
            s.push_str(" · gewähltes Gerät nicht gefunden");
        }
        if self.restarts > 0 {
            s.push_str(&format!(" · {}× neu verbunden", self.restarts));
        }
        s
    }
}

fn now_ms() -> u64 {
    static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_millis() as u64
}

pub fn log_line(path: &Path, msg: &str) {
    use std::io::Write as _;
    if std::fs::metadata(path).map(|m| m.len() > 200_000).unwrap_or(false) {
        let _ = std::fs::remove_file(path);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{} {msg}", chrono::Local::now().format("%H:%M:%S"));
    }
}

struct Capture {
    _stream: Option<cpal::Stream>,
    _proc: Option<crate::proc_audio::ProcLoopback>,
    device: String,
    desc: String,
    broken: Arc<Mutex<Option<String>>>,
    last: Arc<std::sync::atomic::AtomicU64>,
    opened: u64,
}

fn build<T>(
    dev: &cpal::Device,
    cfg: &cpal::StreamConfig,
    ring: Ring,
    broken: Arc<Mutex<Option<String>>>,
    last: Arc<std::sync::atomic::AtomicU64>,
) -> Result<cpal::Stream, String>
where
    T: cpal::SizedSample + Send + 'static,
    f32: cpal::FromSample<T>,
{
    let ch = cfg.channels as usize;
    let mut rs = Resampler::new(cfg.sample_rate.0);
    let mut frames: Vec<(f32, f32)> = Vec::new();
    let cap = AUDIO_RATE as usize * 4;
    dev.build_input_stream(
        cfg,
        move |data: &[T], _| {
            last.store(now_ms(), Ordering::Relaxed);
            frames.clear();
            for fr in data.chunks(ch) {
                let s: [f32; 8] = std::array::from_fn(|i| fr.get(i).map(|x| x.to_sample()).unwrap_or(0.0));
                frames.push(downmix(&s, ch));
            }
            let mut q = ring.lock().unwrap();
            rs.push(&frames, &mut q);
            while q.len() > cap {
                q.pop_front();
            }
        },
        move |e| *broken.lock().unwrap() = Some(e.to_string()),
        None,
    )
    .map_err(|e| e.to_string())
}

fn downmix(s: &[f32; 8], ch: usize) -> (f32, f32) {
    const K: f32 = std::f32::consts::FRAC_1_SQRT_2;
    let (mut l, mut r) = match ch {
        0 | 1 => (s[0], s[0]),
        2 => return (s[0], s[1]),
        3 => (s[0] + K * s[2], s[1] + K * s[2]),
        4 => (s[0] + K * s[2], s[1] + K * s[3]),
        5 => (s[0] + K * s[2] + K * s[3], s[1] + K * s[2] + K * s[4]),
        _ => {
            let mut l = s[0] + K * s[2];
            let mut r = s[1] + K * s[2];
            for i in (4..ch.min(8)).step_by(2) {
                l += K * s[i];
                r += K * s[(i + 1).min(7)];
            }
            (l, r)
        }
    };
    let soft = |x: f32| if x.abs() <= 0.8 { x } else { x.signum() * (0.8 + 0.2 * ((x.abs() - 0.8) / 0.2).tanh()) };
    l = soft(l);
    r = soft(r);
    (l, r)
}

pub fn device_names(loopback: bool) -> Vec<String> {
    let host = cpal::default_host();
    let list = if loopback { host.output_devices() } else { host.input_devices() };
    let mut v: Vec<String> = list.map(|it| it.filter_map(|d| d.name().ok()).collect()).unwrap_or_default();
    v.sort();
    v.dedup();
    v
}

fn pick_device(loopback: bool, want: &str) -> Option<cpal::Device> {
    let host = cpal::default_host();
    if !want.is_empty() {
        if let Some(d) = host.devices().ok().and_then(|mut it| it.find(|d| d.name().ok().as_deref() == Some(want))) {
            return Some(d);
        }
    }
    if loopback { host.default_output_device() } else { host.default_input_device() }
}

const ALL_APPS: &str = "Alle Programme";

fn proc_loop_enabled() -> bool {
    std::env::var("LC_PROCLOOP").is_ok()
}

#[derive(Clone, Copy, PartialEq)]
enum Src {
    All,
    Game(u32),
    Rest(u32),
}

fn open_stream(loopback: bool, want: &str, ring: Ring, src: Src) -> Result<Capture, String> {
    let mut why_not = String::new();
    if loopback && want.is_empty() && proc_loop_enabled() {
        let last = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let (pid, include, desc) = match src {
            Src::All => (std::process::id(), false, "Ton aller Programme, unabhängig vom Ausgabegerät".to_string()),
            Src::Game(p) => (p, true, format!("nur das Spiel (Prozess {p})")),
            Src::Rest(p) => (p, false, "alle anderen Programme (Discord, Musik …)".to_string()),
        };
        match crate::proc_audio::start(pid, include, ring.clone(), last.clone(), now_ms) {
            Ok(p) => {
                return Ok(Capture {
                    _stream: None,
                    _proc: Some(p),
                    device: ALL_APPS.into(),
                    desc: format!("{desc} (48000 Hz, Stereo)"),
                    broken: Arc::new(Mutex::new(None)),
                    last,
                    opened: now_ms(),
                })
            }
            Err(e) => why_not = format!(" – Ton direkt von den Programmen nicht möglich ({e}), nehme das Gerät"),
        }
        if matches!(src, Src::Game(_)) {
            return Err(format!("Spiel-Ton einzeln nicht möglich{why_not}"));
        }
    }
    open_device(loopback, want, ring).map(|mut c| {
        c.desc.push_str(&why_not);
        c
    })
}

fn open_device(loopback: bool, want: &str, ring: Ring) -> Result<Capture, String> {
    use cpal::SampleFormat as F;
    let dev = pick_device(loopback, want)
        .ok_or(if loopback { "Kein Ausgabegerät (Lautsprecher/Kopfhörer) gefunden" } else { "Kein Mikrofon gefunden" })?;
    let name = dev.name().unwrap_or_default();
    let sc = if loopback { dev.default_output_config() } else { dev.default_input_config() }.map_err(|e| format!("{name}: {e}"))?;
    let cfg: cpal::StreamConfig = sc.config();
    let broken = Arc::new(Mutex::new(None));
    let last = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let (b, l) = (broken.clone(), last.clone());
    let stream = match sc.sample_format() {
        F::F32 => build::<f32>(&dev, &cfg, ring, b, l),
        F::I16 => build::<i16>(&dev, &cfg, ring, b, l),
        F::I32 => build::<i32>(&dev, &cfg, ring, b, l),
        F::U16 => build::<u16>(&dev, &cfg, ring, b, l),
        f => Err(format!("Format {f:?} nicht unterstützt")),
    }
    .map_err(|e| format!("{name}: {e}"))?;
    stream.play().map_err(|e| format!("{name}: {e}"))?;
    let desc = format!("{name} ({} Hz, {} Kanäle, {:?})", cfg.sample_rate.0, cfg.channels, sc.sample_format());
    Ok(Capture { _stream: Some(stream), _proc: None, device: name, desc, broken, last, opened: now_ms() })
}

fn target_device(loopback: bool, want: &str) -> String {
    pick_device(loopback, want).and_then(|d| d.name().ok()).unwrap_or_default()
}

struct Keeper {
    loopback: bool,
    want: String,
    ring: Ring,
    cap: Option<Capture>,
    next_check: Instant,
    info: Arc<Mutex<AudioInfo>>,
    log: PathBuf,
    src: Src,
}

impl Keeper {
    const SILENT_MS: u64 = 4000;

    fn new(loopback: bool, want: String, ring: Ring, info: Arc<Mutex<AudioInfo>>, log: PathBuf, src: Src) -> Self {
        let mut k = Self { loopback, want, ring, cap: None, next_check: Instant::now(), info, log, src };
        k.open("Start");
        k
    }

    fn shows_device(&self) -> bool {
        self.loopback && !matches!(self.src, Src::Game(_))
    }

    fn open(&mut self, why: &str) {
        self.cap = None;
        self.ring.lock().unwrap().clear();
        let kind = match (self.loopback, self.src) {
            (false, _) => "Mikrofon",
            (true, Src::Game(_)) => "Spielton",
            _ => "Systemsound",
        };
        match open_stream(self.loopback, &self.want, self.ring.clone(), self.src) {
            Ok(c) => {
                log_line(&self.log, &format!("{kind}: {why} -> {}", c.desc));
                if self.shows_device() {
                    let mut i = self.info.lock().unwrap();
                    i.device = c.device.clone();
                    i.problem.clear();
                    i.fallback = !self.want.is_empty() && c.device != self.want;
                }
                self.cap = Some(c);
            }
            Err(e) => {
                log_line(&self.log, &format!("{kind}: {why} -> FEHLER {e}"));
                if matches!(self.src, Src::Game(_)) {
                    self.next_check = Instant::now() + Duration::from_secs(10);
                }
                if self.shows_device() {
                    let mut i = self.info.lock().unwrap();
                    i.device.clear();
                    i.problem = e;
                }
            }
        }
    }

    fn check(&mut self) {
        if Instant::now() < self.next_check {
            return;
        }
        self.next_check = self.next_check.max(Instant::now() + Duration::from_secs(1));
        let now = now_ms();
        let why = match &self.cap {
            None => Some("erneuter Versuch".to_string()),
            Some(c) => {
                let since = now.saturating_sub(c.last.load(Ordering::Relaxed).max(c.opened));
                if let Some(e) = c.broken.lock().unwrap().clone() {
                    Some(format!("Stream abgebrochen ({e})"))
                } else if c.device != ALL_APPS && c.device != target_device(self.loopback, &self.want) {
                    Some(if self.want.is_empty() || c.device == self.want { "Standardgerät gewechselt".into() } else { "gewähltes Gerät wieder da".into() })
                } else if !self.loopback && since > Self::SILENT_MS {
                    Some(format!("{} s kein Ton-Paket", since / 1000))
                } else {
                    None
                }
            }
        };
        if let Some(why) = why {
            let quiet = why.ends_with("kein Ton-Paket");
            if !quiet && self.shows_device() && self.cap.is_some() {
                self.info.lock().unwrap().restarts += 1;
            }
            if quiet {
                let ring = self.ring.clone();
                self.cap = None;
                ring.lock().unwrap().clear();
                if let Ok(c) = open_stream(self.loopback, &self.want, ring, self.src) {
                    self.cap = Some(c);
                }
            } else {
                self.open(&why);
            }
        }
    }
}

struct Jitter {
    primed: bool,
}

impl Jitter {
    const LATENCY: usize = (AUDIO_RATE as usize / 25) * 2;
    const MAX: usize = (AUDIO_RATE as usize / 5) * 2;

    fn take(&mut self, ring: &Ring, frames: usize) -> Vec<f32> {
        let want = frames * 2;
        let mut r = ring.lock().unwrap();
        if r.len() > want + Self::MAX {
            let drop = r.len() - want - Self::LATENCY;
            r.drain(..drop);
        }
        if !self.primed {
            if r.len() < want + Self::LATENCY {
                return vec![0.0; want];
            }
            self.primed = true;
        }
        let n = want.min(r.len());
        let mut v: Vec<f32> = r.drain(..n).collect();
        if v.len() < want {
            self.primed = false;
            v.resize(want, 0.0);
        }
        v
    }
}

const VIDEO_LATENCY: Duration = Duration::from_millis(40);

pub static OUT_VOL: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(100);
pub static MIC_VOL: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(100);

pub static DENOISE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(2);

pub fn set_volumes(out: u32, mic: u32, denoise: u32) {
    OUT_VOL.store(out.min(200), Ordering::Relaxed);
    MIC_VOL.store(mic.min(200), Ordering::Relaxed);
    DENOISE.store(denoise.min(2), Ordering::Relaxed);
}

pub struct Levels {
    out: std::sync::atomic::AtomicU32,
    mic: std::sync::atomic::AtomicU32,
}

pub static LEVELS: Levels = Levels { out: std::sync::atomic::AtomicU32::new(0), mic: std::sync::atomic::AtomicU32::new(0) };

impl Levels {
    fn push(&self, out: f32, mic: f32) {
        self.out.fetch_max(out.to_bits(), Ordering::Relaxed);
        self.mic.fetch_max(mic.to_bits(), Ordering::Relaxed);
    }
    pub fn take(&self) -> (f32, f32) {
        (f32::from_bits(self.out.swap(0, Ordering::Relaxed)), f32::from_bits(self.mic.swap(0, Ordering::Relaxed)))
    }
}

fn soft_clip(x: f32) -> f32 {
    const K: f32 = 0.8;
    let a = x.abs();
    if a <= K {
        x
    } else {
        let over = (a - K) / (1.0 - K);
        x.signum() * (K + (1.0 - K) * over.tanh())
    }
}

pub struct AudioOut {
    pub pos: u64,
    pub mix: Vec<f32>,
    pub game: Vec<f32>,
    pub mic: Vec<f32>,
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_audio_to(
    tx: std::sync::mpsc::SyncSender<AudioOut>,
    rate: u32,
    cfg: &RecConfig,
    stop: Arc<AtomicBool>,
    info: Arc<Mutex<AudioInfo>>,
    log: PathBuf,
    first_frame: Box<dyn Fn() -> Option<SystemTime> + Send>,
    rlog: PathBuf,
) {
    let (mic, out_dev, in_dev) = (cfg.mic, cfg.out_dev.clone(), cfg.in_dev.clone());
    let separate = cfg.audio_tracks && mic;
    let game_pid = if proc_loop_enabled() { cfg.audio_pid } else { 0 };
    let out_dev = if game_pid != 0 { String::new() } else { out_dev };
    let sys_ring: Ring = Arc::default();
    let game_ring: Option<Ring> = (game_pid != 0).then(Ring::default);
    let mic_ring: Option<Ring> = mic.then(Ring::default);
    {
        let (stop, sr, gr, mr) = (stop.clone(), sys_ring.clone(), game_ring.clone(), mic_ring.clone());
        let _ = thread::Builder::new().name("lc-ton-geraete".into()).spawn(move || {
            let src = if game_pid != 0 { Src::Rest(game_pid) } else { Src::All };
            let mut sys = Keeper::new(true, out_dev, sr, info.clone(), log.clone(), src);
            let mut game_k = gr.map(|r| Keeper::new(true, String::new(), r, info.clone(), log.clone(), Src::Game(game_pid)));
            let mut mic_k = mr.map(|r| Keeper::new(false, in_dev, r, info, log, Src::All));
            while !stop.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(200));
                sys.check();
                if let Some(g) = game_k.as_mut() {
                    g.check();
                }
                if let Some(m) = mic_k.as_mut() {
                    m.check();
                }
            }
        });
    }
    let _ = thread::Builder::new().name("lc-ton".into()).spawn(move || {
        let (mut j_sys, mut j_mic, mut j_game) = (Jitter { primed: false }, Jitter { primed: false }, Jitter { primed: false });
        let mut mic_f = crate::denoise::MicFilter::new();

        let mut start = Instant::now();
        let start_wall = SystemTime::now();
        let mut aligned = false;
        let mut written: u64 = 0;
        while !stop.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(20));
            if !aligned {
                if let Some(created) = first_frame() {
                    aligned = true;
                    let d = created.duration_since(start_wall).unwrap_or_default().saturating_sub(VIDEO_LATENCY);
                    if d > Duration::from_millis(20) && d < Duration::from_secs(30) {
                        start += d;
                    }
                    log_line(&rlog, &format!("Erstes Bild nach {:.2} s – Ton angeglichen", d.as_secs_f64()));
                } else if start_wall.elapsed().unwrap_or_default() > Duration::from_secs(30) {
                    aligned = true;
                }
            }
            let target = (start.elapsed().as_secs_f64() * rate as f64) as u64;
            let frames = target.saturating_sub(written) as usize;
            if frames == 0 {
                continue;
            }
            let g_out = OUT_VOL.load(Ordering::Relaxed) as f32 / 100.0;
            let g_mic = MIC_VOL.load(Ordering::Relaxed) as f32 / 100.0;
            static DBG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            if *DBG.get_or_init(|| std::env::var("LC_TEST_AUDIODBG").is_ok()) && (written / rate as u64) % 2 == 0 && (written % rate as u64) < frames as u64 {
                let stat = |r: &Ring| {
                    let q = r.lock().unwrap();
                    let nan = q.iter().filter(|x| !x.is_finite()).count();
                    let pk = q.iter().filter(|x| x.is_finite()).fold(0f32, |a, b| a.max(b.abs()));
                    format!("{} Samples, Spitze {pk:.3}, NaN {nan}", q.len())
                };
                let mic_s = mic_ring.as_ref().map(stat).unwrap_or_else(|| "aus".into());
                let game_s = game_ring.as_ref().map(stat).unwrap_or_else(|| "–".into());
                log_line(&rlog, &format!("Ton-Diagnose: System {} | Spiel {} | Mikro {}", stat(&sys_ring), game_s, mic_s));
            }
            let mut samples = j_sys.take(&sys_ring, frames);
            let game = game_ring.as_ref().map(|g| j_game.take(g, frames));
            if let Some(gs) = &game {
                for (a, b) in samples.iter_mut().zip(gs) {
                    *a += b;
                }
            }
            let mut peak_out = 0f32;
            for a in samples.iter_mut() {
                *a *= g_out;
                peak_out = peak_out.max(a.abs());
            }
            let mut peak_mic = 0f32;
            let mut game_only = if separate {
                match &game {
                    Some(gs) => gs.iter().map(|a| soft_clip(a * g_out)).collect(),
                    None => samples.iter().map(|a| soft_clip(*a)).collect(),
                }
            } else {
                Vec::new()
            };
            let mut mic_only = Vec::new();
            if let Some(m) = mic_ring.as_ref() {
                let mut ms = j_mic.take(m, frames);
                mic_f.process(&mut ms, DENOISE.load(Ordering::Relaxed));
                for b in ms.iter_mut() {
                    *b *= g_mic;
                    peak_mic = peak_mic.max(b.abs());
                }
                for (a, b) in samples.iter_mut().zip(&ms) {
                    *a += b;
                }
                if separate {
                    mic_only = ms.iter().map(|b| soft_clip(*b)).collect();
                }
            }
            for a in samples.iter_mut() {
                *a = soft_clip(*a);
            }
            LEVELS.push(peak_out, peak_mic);
            if !separate {
                game_only.clear();
            }
            static TEST_DROP: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            static CHUNKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            if *TEST_DROP.get_or_init(|| std::env::var("LC_TEST_DROP").is_ok()) && CHUNKS.fetch_add(1, Ordering::Relaxed) % 50 == 49 {
                written += frames as u64;
                continue;
            }
            match tx.try_send(AudioOut { pos: written, mix: samples, game: game_only, mic: mic_only }) {
                Ok(()) => {}
                Err(std::sync::mpsc::TrySendError::Full(_)) => {
                    log_line(&rlog, &format!("Ton: Stück verworfen ({frames} Samples), Encoder kommt nicht hinterher"));
                }
                Err(std::sync::mpsc::TrySendError::Disconnected(_)) => break,
            }
            written += frames as u64;
        }
    });
}
