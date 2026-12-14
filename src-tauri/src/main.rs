#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod clips;
mod cloud;
mod core;
mod denoise;
mod proc_audio;
mod display;
mod games;
mod game_icons;
mod hotkeys;
mod icons;
mod installer;
mod legacy;
mod native;
mod overlay;
mod paths;
mod recorder;
mod settings;
mod shell;
mod single;
mod sound;
mod tray;
mod ui;
mod update_splash;
mod updates;

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc;

use crate::core::core;
use ui::UiCmd;

fn own_windows() -> String {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetClassNameW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible};
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL {
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        if pid == std::process::id() && IsWindowVisible(h) != 0 {
            let (mut c, mut t) = ([0u16; 128], [0u16; 128]);
            let nc = GetClassNameW(h, c.as_mut_ptr(), 128).max(0) as usize;
            let nt = GetWindowTextW(h, t.as_mut_ptr(), 128).max(0) as usize;
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(h, &mut r);
            (*(lp as *mut Vec<String>)).push(format!("{} \"{}\" {}x{}", String::from_utf16_lossy(&c[..nc]), String::from_utf16_lossy(&t[..nt]), r.right - r.left, r.bottom - r.top));
        }
        1
    }
    let mut v: Vec<String> = vec![];
    unsafe {
        EnumWindows(Some(cb), &mut v as *mut Vec<String> as LPARAM);
    }
    format!("{} {v:?}", v.len())
}

fn log(msg: &str) {
    recorder::log_line(&paths::log_file(), msg);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    std::panic::set_hook(Box::new(|info| {
        let thread = std::thread::current().name().unwrap_or("?").to_string();
        log(&format!("ABSTURZ in Thread {thread}: {info}"));
    }));
    if let Some(i) = args.iter().position(|a| a == "--rec-test") {
        let secs = args.get(i + 1).and_then(|s| s.parse().ok()).unwrap_or(20);
        native::self_test(secs);
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--update-splash") {
        let pid = args.get(i + 1).and_then(|s| s.parse().ok()).unwrap_or(0);
        update_splash::run(pid, args.get(i + 2).map(String::as_str).unwrap_or(""));
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--audio-sessions") {
        let _ = std::fs::write(args.get(i + 1).cloned().unwrap_or_else(|| "sessions.txt".into()), proc_audio::sessions_report());
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--tone") {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        let want = args.get(i + 1).cloned().unwrap_or_default().to_lowercase();
        let secs: u64 = args.get(i + 2).and_then(|v| v.parse().ok()).unwrap_or(10);
        let host = cpal::default_host();
        let Some(dev) = host.output_devices().ok().and_then(|mut it| it.find(|d| d.name().map(|n| n.to_lowercase().contains(&want)).unwrap_or(false))) else { return };
        let cfg = dev.default_output_config().unwrap().config();
        let (ch, rate) = (cfg.channels as usize, cfg.sample_rate.0 as f32);
        let mut n = 0u64;
        let s = dev.build_output_stream(&cfg, move |out: &mut [f32], _| {
            for fr in out.chunks_mut(ch) {
                let v = (n as f32 * 2.0 * std::f32::consts::PI * 1000.0 / rate).sin() * 0.3;
                fr.iter_mut().for_each(|x| *x = v);
                n += 1;
            }
        }, |_| {}, None).unwrap();
        s.play().unwrap();
        std::thread::sleep(std::time::Duration::from_secs(secs));
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--aac-test") {
        let log = native::Log::new(&std::env::temp_dir().join("aac-test.log"));
        let mut out = Vec::new();
        for (name, sizes) in [("960 (20 ms)", vec![960usize]), ("4800 (100 ms)", vec![4800]), ("gemischt bis 3 s", vec![960, 4800, 144_000, 1234, 48_000, 7, 9600])] {
            let mut enc = native::aac::AacEncoder::new(48_000, &log).unwrap();
            let (mut frames, mut packets, mut k) = (0usize, 0usize, 0usize);
            let mut pk = Vec::new();
            while frames < 48_000 * 60 {
                let n = sizes[k % sizes.len()];
                k += 1;
                let buf: Vec<f32> = (0..n * 2).map(|j| ((frames + j / 2) as f32 * 0.05).sin() * 0.3).collect();
                pk.clear();
                enc.encode(&buf, &mut pk).unwrap();
                packets += pk.len();
                frames += n;
            }
            out.push(format!("{name}: rein {:.3} s, raus {:.3} s, Differenz {:.3} s", frames as f64 / 48_000.0, packets as f64 * 1024.0 / 48_000.0, frames as f64 / 48_000.0 - packets as f64 * 1024.0 / 48_000.0));
        }
        let _ = std::fs::write(args.get(i + 1).cloned().unwrap_or_else(|| "aac.txt".into()), out.join("\n"));
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--icon-test") {
        let mut sys = sysinfo::System::new();
        let mut out = Vec::new();
        for (id, exe) in games::icon_sources() {
            game_icons::ensure(id, Some(&exe), 0);
            out.push(format!("{id}: {}", game_icons::load(id).is_some()));
        }
        if let Some((g, pid)) = games::detect_pid(&mut sys) {
            let exe = sys.process(sysinfo::Pid::from_u32(pid)).and_then(|p| p.exe()).map(std::path::Path::to_path_buf);
            game_icons::ensure(g.id, exe.as_deref(), pid);
            out.push(format!("läuft {} (exe {:?}): {}", g.id, exe, game_icons::load(g.id).is_some()));
        }
        out.push(format!("Ordner: {}", game_icons::dir().display()));
        let _ = std::fs::write(args.get(i + 1).cloned().unwrap_or_else(|| "icons.txt".into()), out.join("\n"));
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--bench") {
        native::encoder::mf_startup();
        let st = std::sync::Arc::new(std::sync::Mutex::new(native::bench::State::default()));
        native::bench::run(&st, &settings::read(), 0);
        let st = st.lock().unwrap();
        let mut out: Vec<String> = st.results.iter().map(|o| format!("{:<11} {}x{} @{} Q{}: {:.1} FPS, {:.1}% aus, CPU {:.1}%, GPU {:?}, Enc {:?}, {:.1} Mbit/s, smooth {} {:?}", o.preset.name, o.out.w, o.out.h, o.preset.fps, o.preset.quality, o.fps, o.drop_pct, o.cpu_pct, o.gpu_pct.map(|v| (v * 10.0).round() / 10.0), o.enc_pct.map(|v| v.round()), o.mbit, o.smooth(), o.error)).collect();
        out.push(format!("Empfohlen: {:?}", st.recommended.map(|i| st.results[i].preset.name)));
        if let Some(f) = args.get(i + 1) {
            let _ = std::fs::write(f, out.join("\n"));
        }
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--games-test") {
        let t = std::time::Instant::now();
        let inst = games::installed();
        let scan_ms = t.elapsed().as_millis();
        let mut out: Vec<String> = inst.iter().map(|g| format!("{:<28} {:<10} {}", g.game.name, g.game.mark, g.game.id)).collect();
        out.insert(0, format!("{} installierte Spiele in {scan_ms} ms:", inst.len()));
        let mut sys = sysinfo::System::new();
        let t = std::time::Instant::now();
        out.push(format!("läuft gerade: {:?} ({} ms)", games::detect_pid(&mut sys).map(|(g, p)| (g.name, p)), t.elapsed().as_millis()));
        for pid in args.iter().skip(i + 2).filter_map(|a| a.parse::<u32>().ok()) {
            let t = std::time::Instant::now();
            out.push(format!("pid {pid}: Spiel {:?} ({} ms)", games::game_of_pid(pid).map(|g| g.name), t.elapsed().as_millis()));
        }
        let _ = std::fs::write(args.get(i + 1).cloned().unwrap_or_else(|| "games.txt".into()), out.join("\n"));
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--denoise-test") {
        let g = |k: usize| args.get(i + k).cloned().unwrap_or_default();
        let r = denoise::file_test(&g(1), &g(2), g(3).parse().unwrap_or(2));
        let _ = std::fs::write(format!("{}.txt", g(2)), format!("{r:?}"));
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--media-test") {
        let g = |k: usize| args.get(i + k).cloned().unwrap_or_default();
        let (inp, out) = (PathBuf::from(g(2)), PathBuf::from(g(3)));
        let t = std::time::Instant::now();
        let r = match g(1).as_str() {
            "thumb" => native::media::thumbnail(&inp, &out).map(|_| "ok".to_string()),
            "wave" => native::media::waveform(&inp).map(|w| {
                let _ = std::fs::write(&out, w.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(" "));
                format!("ok, {} Werte", w.len())
            }),
            "trim" => native::media::trim(&inp, g(4).parse().unwrap_or(0.0), g(5).parse().unwrap_or(5.0), &out).map(|d| format!("{d:.2} s")),
            "sound" => native::media::convert_sound(&inp, &out).map(|_| "ok".to_string()),
            _ => Err("?".into()),
        };
        let _ = std::fs::write(out.with_extension("result.txt"), format!("{:?} in {} ms", r, t.elapsed().as_millis()));
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--player-test") {
        let clip = PathBuf::from(args.get(i + 1).cloned().unwrap_or_default());
        let out = PathBuf::from(args.get(i + 2).cloned().unwrap_or_default());
        let ctx = eframe::egui::Context::default();
        let dur = clips::load(&clip).map(|c| c.duration).unwrap_or(0.0).max(1.0);
        let mut p = ui::player::Player::open(&clip, dur, &ctx);
        p.set_muted(true);
        let mut lines = vec![format!("Clip {} ({dur:.1} s), Hardware-Dekodierung: {}", clip.display(), std::env::var("LC_PLAYER_SW").is_err())];
        let mut run = |p: &mut ui::player::Player, label: &str, secs: f64, lines: &mut Vec<String>| {
            let (n0, _) = p.stats();
            let t0 = std::time::Instant::now();
            let pos0 = p.position();
            let mut first: Option<f64> = None;
            while t0.elapsed().as_secs_f64() < secs {
                p.update(&ctx);
                let (n, _) = p.stats();
                if first.is_none() && n > n0 {
                    first = Some(t0.elapsed().as_secs_f64());
                }
                std::thread::sleep(std::time::Duration::from_millis(8));
            }
            let (n1, last) = p.stats();
            let pos1 = p.position();
            lines.push(format!(
                "{label}: erstes Bild nach {} · {:.0} Bilder/s · Uhr {pos0:.2} -> {pos1:.2} s · letztes Bild bei {last:.2} s (Abstand Bild/Ton {:.0} ms)",
                first.map(|f| format!("{:.0} ms", f * 1000.0)).unwrap_or("–".into()),
                (n1 - n0) as f64 / secs,
                (pos1 - last) * 1000.0
            ));
        };
        p.seek(0.0);
        run(&mut p, "Öffnen", 0.6, &mut lines);
        p.play();
        run(&mut p, "Abspielen 0 s", 3.0, &mut lines);
        for t in [dur * 0.5, dur * 0.8, dur * 0.2, dur * 0.65] {
            p.seek(t);
            run(&mut p, &format!("Springen auf {t:.1} s (läuft)"), 2.5, &mut lines);
        }
        p.pause();
        p.seek(dur * 0.3);
        run(&mut p, "Springen pausiert", 1.0, &mut lines);
        let c = &ui::player::CONV;
        let n = c[3].load(Ordering::Relaxed).max(1) as f64;
        lines.push(format!(
            "Pro Bild ({n} Bilder): Dekodieren {:.2} ms · Puffer holen {:.2} ms · Farbumstellung {:.2} ms",
            c[0].load(Ordering::Relaxed) as f64 / n / 1e6,
            c[1].load(Ordering::Relaxed) as f64 / n / 1e6,
            c[2].load(Ordering::Relaxed) as f64 / n / 1e6
        ));
        let _ = std::fs::write(out, lines.join("\n"));
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--stretch-test") {
        let r = native::diag::stretch_test(std::path::Path::new(&args.get(i + 1).cloned().unwrap_or_default()));
        if let Err(e) = r {
            eprintln!("{e}");
        }
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--encoder-diag") {
        native::diag::run(std::path::Path::new(&args.get(i + 1).cloned().unwrap_or_default()));
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--enc-test") {
        let g = |k: usize| args.get(i + k).cloned().unwrap_or_default();
        native::enc_bench(std::path::Path::new(&g(1)), std::path::Path::new(&g(2)), g(3).parse().unwrap_or(1280), g(4).parse().unwrap_or(720), g(5).parse().unwrap_or(60));
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--ui-shot") {
        let dir = PathBuf::from(args.get(i + 1).cloned().unwrap_or_else(|| ".".into()));
        let _ = std::fs::create_dir_all(&dir);
        *ui::SHOT_DIR.lock().unwrap() = Some(dir);
        if args.iter().any(|a| a == "--with-update") {
            *core().update.lock().unwrap() = updates::check().ok().flatten();
        }
        ui::run(|| {});
        if let Ok(f) = std::env::var("LC_CLOSE_CHECK") {
            let _ = std::fs::write(f, format!("Fenster übrig nach Schließen: {}", own_windows()));
        }
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--verify-sig") {
        let g = |k: usize| args.get(i + k).cloned().unwrap_or_default();
        let r = std::fs::read(g(1)).map_err(|e| e.to_string()).and_then(|d| updates::verify(&d, &std::fs::read_to_string(g(2)).unwrap_or_default()));
        let _ = std::fs::write(g(3), format!("{r:?}"));
        return;
    }
    if args.iter().any(|a| a == "--uninstall") {
        std::process::exit(installer::uninstall(&args));
    }
    if installer::wanted(&args) {
        std::process::exit(installer::run(&args));
    }

    if !single::acquire() {
        return;
    }
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(30));
        update_splash::cleanup();
    });
    let c = core();
    let s = c.settings();
    log(&format!("Clips Flow {} gestartet", paths::VERSION));

    if let Some(msg) = settings::migrate_clip_folder(&s) {
        log(&msg);
    }
    if let Some(msg) = legacy::migrate(&paths::local_dir()) {
        log(&msg);
    }
    if s.autostart && autostart::is_installed() {
        let _ = autostart::apply(true);
    }
    if legacy::remove_ffmpeg() {
        log("Alte ffmpeg.exe entfernt (wird nicht mehr gebraucht)");
    }
    if icons::refresh_once(&paths::local_dir(), paths::VERSION) {
        log(&format!("Icons für {} bei Windows aufgefrischt", paths::VERSION));
    }
    let _ = std::fs::remove_dir_all(paths::local_dir().join("EBWebView"));

    let (tx, rx) = mpsc::channel::<UiCmd>();
    *ui::CMD.lock().unwrap() = Some(rx);
    let tx_tray = tx.clone();
    tray::start(move |cmd| {
        match cmd {
            tray::Cmd::Open => {
                ui::show_native();
                let _ = tx_tray.send(UiCmd::Show);
            }
            tray::Cmd::Save => core().trigger_save(),
            tray::Cmd::Quit => {
                core().quit.store(true, Ordering::SeqCst);
                if ui::window_hidden() {
                    shutdown();
                }
                let _ = tx_tray.send(UiCmd::Quit);
                std::thread::spawn(|| {
                    std::thread::sleep(std::time::Duration::from_secs(3));
                    shutdown();
                });
            }
        }
        core().repaint();
    });
    let tx_single = tx.clone();
    single::listen(move || {
        ui::show_native();
        let _ = tx_single.send(UiCmd::Show);
        core().repaint();
    });

    hotkeys::start(|a| core().on_hotkey(a));
    if let Err(e) = hotkeys::apply(&s.hotkey_clip, &s.hotkey_toggle, &s.hotkey_temp) {
        log(&format!("Tastenkürzel nicht aktiv: {e}"));
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(2));
            tray::balloon("Tastenkürzel nicht aktiv", &format!("{e} Ändere es in den Einstellungen."));
        });
    }

    c.spawn_loop();
    c.spawn_update_check();
    c.spawn_temp_cleanup();
    std::thread::spawn(|| {
        for (id, exe) in games::icon_sources() {
            game_icons::ensure(id, Some(&exe), 0);
        }
        core().emit(core::Event::IconsChanged);
    });

    let minimized = args.iter().any(|a| a == autostart::ARG) && s.start_minimized;
    let mut show = !minimized;
    loop {
        if show {
            ui::run(|| {});
            show = false;
        }
        if c.quit.load(Ordering::SeqCst) {
            break;
        }
        let cmd = loop {
            let r = ui::CMD.lock().unwrap().as_ref().map(|rx| rx.recv_timeout(std::time::Duration::from_millis(250)));
            match r {
                Some(Ok(c)) => break Some(c),
                Some(Err(mpsc::RecvTimeoutError::Timeout)) => ui::pump_messages(std::time::Duration::ZERO),
                _ => break None,
            }
        };
        match cmd {
            Some(UiCmd::Show) => show = true,
            Some(UiCmd::Quit) | None => break,
        }
    }
    shutdown();
}

fn shutdown() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        log("Clips Flow beendet");
        core().stop_recorder();
        tray::remove();
        std::process::exit(0);
    });
}
