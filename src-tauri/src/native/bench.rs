use std::{
    sync::{atomic::Ordering, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use crate::{display::Res, recorder::RecConfig, settings::Settings};

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Preset {
    pub name: &'static str,
    pub desc: &'static str,
    pub fps: u32,
    pub quality: u32,
    pub max_height: u32,
}

#[derive(Clone, Debug)]
pub struct Outcome {
    pub preset: Preset,
    pub out: Res,
    pub fps: f64,
    pub drop_pct: f64,
    pub cpu_pct: f64,
    pub gpu_pct: Option<f64>,
    pub enc_pct: Option<f64>,
    pub mbit: f64,
    pub error: Option<String>,
}

impl Outcome {
    pub fn smooth(&self) -> bool {
        self.error.is_none() && self.fps >= self.preset.fps as f64 * 0.95 && self.drop_pct < 3.0
    }
}

#[derive(Default)]
pub struct State {
    pub step: String,
    pub progress: f32,
    pub results: Vec<Outcome>,
    pub recommended: Option<usize>,
    pub done: bool,
    pub with_game: Option<String>,
}

pub fn base_res(s: &Settings) -> Res {
    let r = if s.stretch { crate::display::stretch_target_of(&s.monitor) } else { None };
    r.unwrap_or_else(|| crate::display::desktop_of(&s.monitor))
}

pub fn scaled(base: Res, max_height: u32) -> Option<Res> {
    (max_height > 0 && base.h > max_height).then(|| Res { w: (base.w * max_height / base.h) & !1, h: max_height & !1 })
}

pub fn presets(s: &Settings) -> [Preset; 3] {
    let base = base_res(s);
    let low = if base.h > 1080 { 1080 } else { 720 };
    let hz = crate::display::refresh_of(&s.monitor);
    let high_fps = if hz >= 140 { 144 } else if hz >= 115 { 120 } else { 60 };
    [
        Preset { name: "Leistung", desc: "Kaum spürbar, auch auf schwächeren PCs", fps: 60, quality: 20, max_height: low },
        Preset { name: "Ausgewogen", desc: "Volle Auflösung, gute Qualität", fps: 60, quality: 17, max_height: 0 },
        Preset { name: "Qualität", desc: "Bestes Bild, flüssigste Clips", fps: high_fps, quality: 15, max_height: 0 },
    ]
}

pub fn hw_key(s: &Settings) -> String {
    let b = base_res(s);
    format!("{}|{}x{}@{}", super::gpu::primary_name(), b.w, b.h, crate::display::refresh_of(&s.monitor))
}

pub fn matches(s: &Settings, p: &Preset) -> bool {
    s.fps == p.fps && s.quality == p.quality && scaled(base_res(s), s.max_height) == scaled(base_res(s), p.max_height)
}

fn cpu_secs() -> f64 {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let (mut a, mut b, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe {
        if GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u).is_err() {
            return 0.0;
        }
    }
    let t = |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 1e7;
    t(k) + t(u)
}

struct GpuQuery {
    q: windows::Win32::System::Performance::PDH_HQUERY,
    c: windows::Win32::System::Performance::PDH_HCOUNTER,
}

impl GpuQuery {
    fn new() -> Option<Self> {
        use windows::Win32::System::Performance::*;
        unsafe {
            let mut q = PDH_HQUERY::default();
            if PdhOpenQueryW(windows::core::PCWSTR::null(), 0, &mut q) != 0 {
                return None;
            }
            let mut c = PDH_HCOUNTER::default();
            if PdhAddEnglishCounterW(q, windows::core::w!("\\GPU Engine(*)\\Utilization Percentage"), 0, &mut c) != 0 {
                PdhCloseQuery(q);
                return None;
            }
            PdhCollectQueryData(q);
            Some(Self { q, c })
        }
    }

    fn sample(&self) -> Option<(f64, f64)> {
        use windows::Win32::System::Performance::*;
        unsafe {
            if PdhCollectQueryData(self.q) != 0 {
                return None;
            }
            let (mut size, mut count) = (0u32, 0u32);
            PdhGetFormattedCounterArrayW(self.c, PDH_FMT_DOUBLE, &mut size, &mut count, None);
            if size == 0 {
                return None;
            }
            let mut buf = vec![0u8; size as usize + 64];
            let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            if PdhGetFormattedCounterArrayW(self.c, PDH_FMT_DOUBLE, &mut size, &mut count, Some(items)) != 0 {
                return None;
            }
            let prefix = format!("pid_{}_", std::process::id());
            let (mut g3d, mut enc) = (0f64, 0f64);
            for i in 0..count as usize {
                let it = &*items.add(i);
                let name = it.szName.to_string().unwrap_or_default();
                if !name.starts_with(&prefix) || it.FmtValue.CStatus != 0 {
                    continue;
                }
                let v = it.FmtValue.Anonymous.doubleValue;
                if name.ends_with("engtype_3D") || name.ends_with("engtype_Compute_0") || name.ends_with("engtype_Graphics_1") {
                    g3d += v;
                } else if name.contains("engtype_VideoEncode") || name.contains("engtype_Codec") {
                    enc = enc.max(v);
                }
            }
            Some((g3d, enc))
        }
    }
}

impl Drop for GpuQuery {
    fn drop(&mut self) {
        unsafe {
            windows::Win32::System::Performance::PdhCloseQuery(self.q);
        }
    }
}

const RUN_SECS: f64 = 4.0;

pub fn run(state: &Arc<Mutex<State>>, s: &Settings, game_pid: u32) {
    let set = |step: String, p: f32| {
        let mut st = state.lock().unwrap();
        st.step = step;
        st.progress = p;
    };
    let cores = thread::available_parallelism().map(|n| n.get()).unwrap_or(4) as f64;
    let gpu = GpuQuery::new();
    set("Messe Grundlast …".into(), 0.02);
    let (c0, t0) = (cpu_secs(), Instant::now());
    if let Some(g) = &gpu {
        g.sample();
    }
    thread::sleep(Duration::from_millis(1500));
    let idle_gpu = gpu.as_ref().and_then(|g| g.sample()).map(|x| x.0).unwrap_or(0.0);
    let idle_cpu = (cpu_secs() - c0) / t0.elapsed().as_secs_f64() / cores * 100.0;

    let dir = crate::settings::buffer_dir().with_file_name("bench-test");
    let rlog = crate::settings::buffer_dir().with_file_name("recorder.log");
    let list = presets(s);
    let n = list.len() as f32;
    let mut queue: Vec<(usize, Preset)> = list.iter().copied().enumerate().collect();
    queue.reverse();
    while let Some((k, p)) = queue.pop() {
        let p = &p;
        set(format!("Teste „{}“ ({} von {}) …", p.name, k + 1, list.len()), (k as f32 + 0.1) / n);
        let base = base_res(s);
        let out = scaled(base, p.max_height);
        let cfg = RecConfig {
            fps: p.fps,
            quality: p.quality,
            clip_seconds: 10,
            mic: false,
            audio_tracks: false,
            game_pid: if s.capture_game { game_pid } else { 0 },
            audio_pid: 0,
            out: out.or(if s.stretch { crate::display::stretch_target_of(&s.monitor) } else { None }),
            out_dev: s.audio_output.clone(),
            in_dev: String::new(),
            monitor: s.monitor.clone(),
            overlay: crate::core::overlay_cfg(s),
            buffer_ram: s.buffer_ram,
            buffer_dir: dir.clone(),
        };
        let res = out.unwrap_or(base);
        let mut o = Outcome { preset: *p, out: res, fps: 0.0, drop_pct: 0.0, cpu_pct: 0.0, gpu_pct: None, enc_pct: None, mbit: 0.0, error: None };
        match super::NativeRecorder::start(&dir, &cfg, &rlog) {
            Err(e) => o.error = Some(e),
            Ok(rec) => {
                thread::sleep(Duration::from_millis(1500));
                let tot = &super::TOTALS;
                let (e0, d0, b0) = (tot.encoded.load(Ordering::Relaxed), tot.dropped.load(Ordering::Relaxed), tot.bytes.load(Ordering::Relaxed));
                let (c0, t0) = (cpu_secs(), Instant::now());
                if let Some(g) = &gpu {
                    g.sample();
                }
                let steps = 8;
                for i in 0..steps {
                    thread::sleep(Duration::from_secs_f64(RUN_SECS / steps as f64));
                    set(format!("Teste „{}“ ({} von {}) …", p.name, k + 1, list.len()), (k as f32 + 0.2 + 0.8 * (i + 1) as f32 / steps as f32) / n);
                    if !rec.is_alive() {
                        break;
                    }
                }
                let dt = t0.elapsed().as_secs_f64();
                let g = gpu.as_ref().and_then(|g| g.sample());
                let (de, dd, db) = (
                    tot.encoded.load(Ordering::Relaxed) - e0,
                    tot.dropped.load(Ordering::Relaxed) - d0,
                    tot.bytes.load(Ordering::Relaxed) - b0,
                );
                o.fps = de as f64 / dt;
                o.drop_pct = if de + dd > 0 { dd as f64 * 100.0 / (de + dd) as f64 } else { 100.0 };
                o.cpu_pct = ((cpu_secs() - c0) / dt / cores * 100.0 - idle_cpu).max(0.0);
                o.gpu_pct = g.map(|x| (x.0 - idle_gpu).max(0.0));
                o.enc_pct = g.map(|x| x.1);
                o.mbit = db as f64 * 8.0 / dt / 1e6;
                if !rec.is_alive() {
                    o.error = Some(rec.last_error());
                }
                rec.stop();
            }
        }
        crate::recorder::log_line(
            &rlog,
            &format!(
                "Leistungstest {}: {}×{} @ {} FPS Q{} → {:.1} FPS, {:.1} % ausgelassen, CPU {:.1} %, GPU {:?} %, Encoder {:?} %, {:.1} Mbit/s{}",
                p.name, res.w, res.h, p.fps, p.quality, o.fps, o.drop_pct, o.cpu_pct, o.gpu_pct.map(|v| v.round()), o.enc_pct.map(|v| v.round()), o.mbit,
                o.error.as_ref().map(|e| format!(", Fehler: {e}")).unwrap_or_default()
            ),
        );
        thread::sleep(Duration::from_millis(300));
        if !o.smooth() && o.error.is_none() && k == list.len() - 1 && p.fps > 60 {
            let lower = if p.fps > 120 { 120 } else { 60 };
            if lower > list[1].fps || p.quality != list[1].quality {
                queue.push((k, Preset { fps: lower, ..*p }));
                continue;
            }
        }
        state.lock().unwrap().results.push(o);
    }
    let _ = std::fs::remove_dir_all(&dir);
    let mut st = state.lock().unwrap();
    st.recommended = recommend(&st.results);
    st.progress = 1.0;
    st.step.clear();
    st.done = true;
}

pub fn recommend(r: &[Outcome]) -> Option<usize> {
    let ok: Vec<usize> = (0..r.len()).filter(|&i| r[i].smooth()).collect();
    let light = ok.iter().rev().find(|&&i| r[i].gpu_pct.unwrap_or(0.0) <= 5.0 && r[i].cpu_pct <= 5.0 && r[i].enc_pct.unwrap_or(0.0) <= 60.0);
    light.or(ok.first()).copied()
}
