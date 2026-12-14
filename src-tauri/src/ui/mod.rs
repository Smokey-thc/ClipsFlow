mod clip_view;
mod img;
pub mod player;
pub mod style;
mod views;

use eframe::egui::{self, Align2, Color32, ColorImage, Pos2, Rect, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Vec2};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::clips::LocalClip;
use crate::cloud::{Account, RemoteClip, UploadResult};
use crate::core::{core, Event, RecStatus};
use crate::games::{self, Game};
use crate::settings::Settings;
use style::*;

pub enum UiCmd {
    Show,
    Quit,
}
pub static CMD: Mutex<Option<Receiver<UiCmd>>> = Mutex::new(None);
pub static SHOT_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

const LOGO_PNG: &[u8] = include_bytes!("../../../ui/logo.png");

#[derive(Clone, Copy, PartialEq)]
pub enum View {
    Clips,
    Clip,
    Record,
    Shared,
    Profiles,
    Settings,
}

#[derive(Clone, PartialEq)]
pub enum Filter {
    All,
    Fav,
    Game(String),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Sort {
    New,
    Old,
    Size,
    Dur,
    Game,
}

const SHOT_PLAN: [&str; 15] = ["clips", "menu", "rename", "record", "shared", "profiles", "set-rec", "set-audio", "set-feedback", "set-keys", "set-clip", "set-cloud", "set-general", "clip", "update"];

#[derive(Clone, Copy, PartialEq)]
pub enum STab {
    Rec,
    Audio,
    Feedback,
    Keys,
    Clip,
    Cloud,
    General,
}

pub struct AudioDevices {
    pub outputs: Vec<String>,
    pub inputs: Vec<String>,
    pub default_output: String,
    pub default_input: String,
}

pub enum Msg {
    Clips(Vec<LocalClip>),
    Account(Result<Account, String>, bool),
    Remote(Result<Vec<RemoteClip>, String>),
    RemoteDeleted(Result<(), String>),
    Upload(Result<UploadResult, String>),
    Trimmed(Result<LocalClip, String>),
    Devices(AudioDevices),
    UpdCheck(Result<Option<crate::updates::UpdInfo>, String>, bool),
    UpdFailed(String),
    Sound(Result<Settings, String>),
    Toast(String, String, bool),
    Cameras(Vec<String>),
    Diag(Result<PathBuf, String>),
}

#[derive(Clone, Copy, PartialEq)]
pub enum ShareStep {
    Ready,
    Uploading,
    Done,
    Error,
}

pub struct Share {
    pub title: String,
    pub game: String,
    pub game_id: String,
    pub path: String,
    pub thumb: Option<String>,
    pub step: ShareStep,
    pub link: String,
    pub error: String,
    pub progress: Arc<(AtomicU64, AtomicU64)>,
    pub started: Instant,
}

#[derive(Clone, Copy, PartialEq)]
pub enum UpdStep {
    Ready,
    Loading,
    Installing,
    Error,
}

pub struct UpdModal {
    pub step: UpdStep,
    pub error: String,
    pub progress: Arc<(AtomicU64, AtomicU64)>,
    pub started: Instant,
}

pub enum ConfirmAction {
    DeleteClip(String),
    DeleteSelected(Vec<String>),
}

pub struct Confirm {
    pub text: String,
    pub action: ConfirmAction,
}

pub struct Toast {
    pub title: String,
    pub sub: String,
    pub err: bool,
    pub icon: &'static str,
    pub at: Instant,
}

pub enum Pick {
    Upload,
    Sound,
    Dir,
}

pub struct App {
    pub grad: TextureHandle,
    pub logo: Option<TextureHandle>,
    pub thumbs: img::Thumbs,
    pub view: View,
    pub filter: Filter,
    pub search: String,
    pub sort: Sort,
    pub selecting: bool,
    pub selected: HashSet<String>,
    pub stab: STab,
    pub clips: Vec<LocalClip>,
    pub settings: Settings,
    pub status: RecStatus,
    pub game: Option<Game>,
    pub catalog: Vec<Game>,
    pub installed: Vec<String>,
    pub account: Option<Account>,
    pub conn_error: String,
    pub connecting: bool,
    pub remote: Option<Result<Vec<RemoteClip>, String>>,
    pub current: Option<LocalClip>,
    pub player: Option<player::Player>,
    pub trim: (f64, f64),
    pub trimming: bool,
    pub title_edit: String,
    pub share: Option<Share>,
    pub upd: Option<UpdModal>,
    pub upd_status: String,
    pub confirm: Option<Confirm>,
    pub clip_menu: Option<(String, egui::Pos2)>,
    pub rename: Option<(String, String)>,
    pub toast: Option<Toast>,
    pub hotkey_rec: Option<&'static str>,
    pub hotkey_seen_up: bool,
    pub devices: Option<AudioDevices>,
    pub meter: (f32, f32, bool),
    pub url_edit: String,
    pub token_edit: String,
    pub pick: Option<(Pick, Receiver<Option<PathBuf>>)>,
    pub tx: Sender<Msg>,
    rx: Receiver<Msg>,
    pub hwnd: isize,
    first_frame: bool,
    pub focus_search: bool,
    pub fullscreen: bool,
    pub profile_sel: Option<String>,
    fs_saved: Option<(i32, i32, i32, i32, bool)>,
    pub volume: u32,
    pub cameras: Option<Vec<String>>,
    pub diag: Option<Arc<Mutex<String>>>,
    pub bench: Option<Arc<Mutex<crate::native::bench::State>>>,
    shot: Option<(PathBuf, usize, Instant, bool)>,
}

pub fn run(minimized_cb: impl FnOnce()) {
    let _ = minimized_cb;
    let icon = img::load_bytes(LOGO_PNG, 64).map(|i| egui::IconData { width: i.size[0] as u32, height: i.size[1] as u32, rgba: i.pixels.iter().flat_map(|c| c.to_srgba_unmultiplied()).collect() });
    let mut vp = egui::ViewportBuilder::default()
        .with_title("Clips Flow")
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([960.0, 620.0])
        .with_decorations(false)
        .with_transparent(false)
        .with_resizable(true)
        .with_drag_and_drop(false);
    if let Some(i) = icon {
        vp = vp.with_icon(Arc::new(i));
    }
    if SHOT_DIR.lock().unwrap().is_some() {
        vp = vp.with_position([-12000.0, -12000.0]).with_taskbar(false).with_active(false);
    }
    let opts = eframe::NativeOptions { viewport: vp, centered: true, run_and_return: true, vsync: true, persist_window: false, ..Default::default() };
    let r = eframe::run_native(
        "Clips Flow",
        opts,
        Box::new(|cc| {
            core().attach_ui(Some(cc.egui_ctx.clone()));
            Ok(Box::new(App::new(cc)))
        }),
    );
    core().attach_ui(None);
    pump_messages(std::time::Duration::from_millis(150));
    if let Err(e) = r {
        crate::recorder::log_line(&crate::paths::log_file(), &format!("Fenster konnte nicht geöffnet werden: {e}"));
    }
}

fn gradient_texture(ctx: &egui::Context) -> TextureHandle {
    let n = 32;
    let pixels = (0..n).map(|x| mix(ACCENT, ACCENT_HI, x as f32 / (n - 1) as f32)).collect();
    ctx.load_texture("grad", ColorImage { size: [n, 1], pixels }, TextureOptions::LINEAR)
}

impl App {
    fn new(cc: &eframe::CreationContext) -> Self {
        let ctx = &cc.egui_ctx;
        install_fonts(ctx);
        egui_extras::install_image_loaders(ctx);
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = BG;
        visuals.window_fill = SOLID;
        visuals.extreme_bg_color = Color32::from_rgb(14, 14, 22);
        visuals.selection.bg_fill = alpha(ACCENT, 0.45);
        visuals.selection.stroke = Stroke::new(1.0, ACCENT);
        visuals.widgets.inactive.bg_fill = white(0.06);
        visuals.widgets.inactive.weak_bg_fill = white(0.04);
        visuals.widgets.hovered.weak_bg_fill = white(0.08);
        visuals.widgets.active.weak_bg_fill = white(0.1);
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, line2());
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, white(0.2));
        visuals.widgets.inactive.corner_radius = cr(10.0);
        visuals.widgets.hovered.corner_radius = cr(10.0);
        visuals.widgets.active.corner_radius = cr(10.0);
        visuals.widgets.open.corner_radius = cr(10.0);
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT2);
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
        visuals.text_cursor.stroke = Stroke::new(2.0, ACCENT);
        visuals.window_corner_radius = cr(14.0);
        visuals.menu_corner_radius = cr(10.0);
        visuals.popup_shadow = egui::Shadow { offset: [0, 10], blur: 30, spread: 0, color: Color32::from_black_alpha(140) };
        ctx.set_visuals(visuals);
        ctx.style_mut(|s| {
            s.spacing.item_spacing = Vec2::new(10.0, 8.0);
            s.spacing.button_padding = Vec2::new(12.0, 6.0);
            s.spacing.scroll.bar_width = 8.0;
            s.spacing.scroll.floating = true;
            s.interaction.selectable_labels = false;
            s.text_styles.insert(egui::TextStyle::Body, font(13.5, W::Regular));
            s.text_styles.insert(egui::TextStyle::Button, font(13.0, W::Semi));
        });
        let logo = img::load_bytes(LOGO_PNG, 128).map(|i| ctx.load_texture("logo", i, TextureOptions::LINEAR));
        let (tx, rx) = channel();
        let settings = core().settings();
        let mut app = Self {
            grad: gradient_texture(ctx),
            logo,
            thumbs: img::Thumbs::new(ctx),
            view: View::Clips,
            filter: Filter::All,
            search: String::new(),
            sort: Sort::New,
            selecting: false,
            selected: HashSet::new(),
            stab: STab::Rec,
            clips: Vec::new(),
            url_edit: settings.server_url.clone(),
            token_edit: settings.token.clone(),
            settings,
            status: core().status.lock().unwrap().clone(),
            game: *core().game.lock().unwrap(),
            catalog: games::known(),
            installed: games::installed().iter().map(|i| i.game.id.to_string()).collect(),
            account: None,
            conn_error: String::new(),
            connecting: false,
            remote: None,
            current: None,
            player: None,
            trim: (0.0, 0.0),
            trimming: false,
            title_edit: String::new(),
            clip_menu: None,
            rename: None,
            share: None,
            upd: None,
            upd_status: String::new(),
            confirm: None,
            toast: None,
            hotkey_rec: None,
            hotkey_seen_up: false,
            devices: None,
            meter: (0.0, 0.0, false),
            pick: None,
            tx,
            rx,
            hwnd: 0,
            first_frame: true,
            focus_search: false,
            fullscreen: false,
            profile_sel: None,
            fs_saved: None,
            volume: 100,
            cameras: None,
            diag: None,
            bench: None,
            shot: SHOT_DIR.lock().unwrap().clone().map(|d| (d, 0, Instant::now(), false)),
        };
        app.load_clips();
        app.refresh_account(true);
        app.load_devices();
        app.bg(|| {
            std::thread::sleep(Duration::from_secs(3));
            Msg::UpdCheck(crate::updates::check(), false)
        });
        app
    }

    pub fn bg(&self, f: impl FnOnce() -> Msg + Send + 'static) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(f());
            core().repaint();
        });
    }

    pub fn refresh_games(&mut self) {
        let mut cat = games::known();
        for c in &self.clips {
            if c.game_id.starts_with("s:") && !c.game.is_empty() && !cat.iter().any(|g| g.id == c.game_id) {
                cat.push(games::dynamic(&c.game));
            }
        }
        self.installed = games::installed().iter().map(|i| i.game.id.to_string()).collect();
        self.catalog = cat;
    }

    pub fn load_clips(&self) {
        self.bg(|| Msg::Clips(core().list_clips()));
    }

    pub fn refresh_account(&self, silent: bool) {
        self.bg(move || Msg::Account(crate::cloud::block_on(crate::cloud::account_info()), silent));
    }

    pub fn load_remote(&self) {
        self.bg(|| Msg::Remote(crate::cloud::block_on(crate::cloud::list_remote())));
    }

    pub fn load_devices(&self) {
        self.bg(|| {
            use cpal::traits::{DeviceTrait, HostTrait};
            let host = cpal::default_host();
            Msg::Devices(AudioDevices {
                outputs: crate::recorder::device_names(true),
                inputs: crate::recorder::device_names(false),
                default_output: host.default_output_device().and_then(|d| d.name().ok()).unwrap_or_default(),
                default_input: host.default_input_device().and_then(|d| d.name().ok()).unwrap_or_default(),
            })
        });
    }

    pub fn toast(&mut self, title: impl Into<String>, sub: impl Into<String>, err: bool) {
        self.toast_icon(title, sub, err, if err { "alert" } else { "check" });
    }

    pub fn toast_icon(&mut self, title: impl Into<String>, sub: impl Into<String>, err: bool, icon: &'static str) {
        self.toast = Some(Toast { title: title.into(), sub: sub.into(), err, icon, at: Instant::now() });
    }

    pub fn save(&mut self, f: impl FnOnce(&mut Settings)) -> bool {
        let mut s = self.settings.clone();
        f(&mut s);
        match core().save_settings(s) {
            Ok(n) => {
                self.settings = n;
                true
            }
            Err(e) => {
                self.toast("Nicht gespeichert", e, true);
                false
            }
        }
    }

    pub fn game_of(&self, id: &str) -> Game {
        self.catalog
            .iter()
            .find(|g| g.id == id)
            .copied()
            .or_else(|| games::lookup(id))
            .unwrap_or(games::DESKTOP)
    }

    pub fn game_id_by_name(&self, name: &str) -> String {
        self.catalog.iter().find(|g| g.name == name).map(|g| g.id.to_string()).unwrap_or_default()
    }

    pub fn commit_title(&mut self) {
        let Some(c) = self.current.clone() else { return };
        let t = self.title_edit.trim().to_string();
        if t.is_empty() || t == c.title {
            return;
        }
        match core().update_clip(&c.path, Some(t.clone()), None) {
            Ok(u) => {
                if let Some(x) = self.clips.iter_mut().find(|x| x.path == c.path) {
                    *x = u.clone();
                }
                self.current = Some(u);
                self.toast("Titel gespeichert", t, false);
            }
            Err(e) => self.toast("Nicht gespeichert", e, true),
        }
    }

    pub fn show(&mut self, v: View) {
        if self.view == View::Clip {
            self.commit_title();
        }
        if v != View::Clip && self.fullscreen {
            self.set_fullscreen(false);
        }
        if v != View::Clip {
            self.player = None;
        }
        if matches!(v, View::Record | View::Profiles) && self.view != v {
            self.refresh_games();
        }
        if v == View::Shared && self.view != View::Shared {
            self.load_remote();
            self.refresh_account(true);
        }
        self.view = v;
    }

    pub fn open_clip(&mut self, c: LocalClip, ctx: &egui::Context) {
        if self.view == View::Clip {
            self.commit_title();
        }
        self.title_edit = c.title.clone();
        self.trim = (0.0, c.duration.max(1.0));
        self.player = Some(player::Player::open(std::path::Path::new(&c.path), c.duration, ctx));
        if let Some(p) = &self.player {
            p.set_volume(self.volume);
            p.seek(0.0);
        }
        self.current = Some(c);
        self.view = View::Clip;
    }

    pub fn open_share(&mut self, title: String, game: String, game_id: String, path: Option<String>, thumb: Option<String>) {
        if self.settings.server_url.is_empty() || self.settings.token.is_empty() {
            self.toast("Kein Server verbunden", "Trag zuerst deine Server-Adresse ein", true);
            self.show(View::Settings);
            self.stab = STab::Cloud;
            return;
        }
        let Some(path) = path else {
            self.pick_file(Pick::Upload);
            return;
        };
        self.share = Some(Share { title, game, game_id, path, thumb, step: ShareStep::Ready, link: String::new(), error: String::new(), progress: Arc::new((AtomicU64::new(0), AtomicU64::new(0))), started: Instant::now() });
        self.refresh_account(true);
    }

    pub fn start_upload(&mut self) {
        let Some(s) = self.share.as_mut() else { return };
        s.step = ShareStep::Uploading;
        s.started = Instant::now();
        s.progress.0.store(0, Ordering::SeqCst);
        s.progress.1.store(0, Ordering::SeqCst);
        let (path, title, game, prog) = (s.path.clone(), if s.title.trim().is_empty() { "Clip".to_string() } else { s.title.trim().to_string() }, s.game.clone(), s.progress.clone());
        self.bg(move || {
            let p2 = prog.clone();
            let cb: Arc<dyn Fn(u64, u64) + Send + Sync> = Arc::new(move |sent, total| {
                p2.0.store(sent, Ordering::Relaxed);
                p2.1.store(total, Ordering::Relaxed);
                core().repaint();
            });
            Msg::Upload(crate::cloud::block_on(crate::cloud::upload_clip(path, title, game, cb)))
        });
    }

    pub fn pick_file(&mut self, what: Pick) {
        let rx = match what {
            Pick::Upload => crate::shell::pick("Video teilen", Some(("Video", &["mp4", "mkv", "webm", "mov"])), false, self.hwnd),
            Pick::Sound => crate::shell::pick("Clip-Sound wählen", Some(("Sound", &["mp3", "wav", "ogg", "m4a", "aac", "flac", "opus", "wma", "mp4", "webm"])), false, self.hwnd),
            Pick::Dir => crate::shell::pick("Speicherort für Clips", None, true, self.hwnd),
        };
        self.pick = Some((what, rx));
    }

    pub fn start_update(&mut self) {
        let progress = Arc::new((AtomicU64::new(0), AtomicU64::new(0)));
        self.upd = Some(UpdModal { step: UpdStep::Loading, error: String::new(), progress: progress.clone(), started: Instant::now() });
        self.player = None;
        self.bg(move || {
            let r = core().install_update(|got, total| {
                progress.0.store(got, Ordering::Relaxed);
                progress.1.store(total, Ordering::Relaxed);
                core().repaint();
            });
            Msg::UpdFailed(r.err().unwrap_or_default())
        });
    }

    pub fn set_fullscreen(&mut self, on: bool) {
        use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let hwnd = self.hwnd as windows_sys::Win32::Foundation::HWND;
        if hwnd.is_null() || on == self.fullscreen {
            return;
        }
        unsafe {
            if on {
                let mut r: windows_sys::Win32::Foundation::RECT = std::mem::zeroed();
                GetWindowRect(hwnd, &mut r);
                let maxed = IsZoomed(hwnd) != 0;
                self.fs_saved = Some((r.left, r.top, r.right - r.left, r.bottom - r.top, maxed));
                if maxed {
                    ShowWindow(hwnd, SW_RESTORE);
                }
                let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                let mut mi: MONITORINFO = std::mem::zeroed();
                mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
                GetMonitorInfoW(mon, &mut mi);
                let m = mi.rcMonitor;
                SetWindowPos(hwnd, HWND_TOPMOST, m.left, m.top, m.right - m.left, m.bottom - m.top - 1, SWP_SHOWWINDOW | SWP_FRAMECHANGED);
            } else {
                let (x, y, w, h, maxed) = self.fs_saved.take().unwrap_or((100, 100, 1280, 800, false));
                SetWindowPos(hwnd, HWND_NOTOPMOST, x, y, w, h, SWP_SHOWWINDOW | SWP_FRAMECHANGED);
                if maxed {
                    ShowWindow(hwnd, SW_MAXIMIZE);
                }
            }
        }
        self.fullscreen = on;
    }

    fn handle_msgs(&mut self, ctx: &egui::Context) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Clips(c) => {
                    let paths: HashSet<&String> = c.iter().map(|c| &c.path).collect();
                    self.selected.retain(|p| paths.contains(p));
                    self.clips = c;
                    self.refresh_games();
                    if self.selecting && self.clips.is_empty() {
                        self.selecting = false;
                    }
                }
                Msg::Account(r, silent) => {
                    self.connecting = false;
                    match r {
                        Ok(a) => {
                            if !silent {
                                self.toast("Server verbunden", format!("Angemeldet als {}", a.name), false);
                                self.load_remote();
                            }
                            self.conn_error.clear();
                            self.account = Some(a);
                        }
                        Err(e) => {
                            self.account = None;
                            if !silent {
                                self.conn_error = e;
                            }
                        }
                    }
                }
                Msg::Remote(r) => self.remote = Some(r),
                Msg::RemoteDeleted(r) => {
                    match r {
                        Ok(()) => self.toast("Vom Server gelöscht", "Der Link funktioniert nicht mehr", false),
                        Err(e) => self.toast("Löschen fehlgeschlagen", e, true),
                    }
                    self.load_remote();
                    self.refresh_account(true);
                }
                Msg::Upload(r) => {
                    if let Some(s) = self.share.as_mut() {
                        match r {
                            Ok(u) => {
                                s.step = ShareStep::Done;
                                s.link = u.url.clone();
                                ctx.copy_text(u.url.clone());
                                if let Some(a) = self.account.as_mut() {
                                    a.used = u.used;
                                    a.quota = u.quota;
                                }
                                self.toast_icon("Link erstellt & kopiert", u.url, false, "link");
                                self.refresh_account(true);
                            }
                            Err(e) => {
                                s.step = ShareStep::Error;
                                s.error = e;
                            }
                        }
                    }
                }
                Msg::Trimmed(r) => {
                    self.trimming = false;
                    match r {
                        Ok(n) => {
                            self.toast("Ausschnitt gespeichert", n.title.clone(), false);
                            self.load_clips();
                            self.open_clip(n, ctx);
                        }
                        Err(e) => self.toast("Zuschneiden fehlgeschlagen", e, true),
                    }
                }
                Msg::Devices(d) => self.devices = Some(d),
                Msg::UpdCheck(r, manual) => match r {
                    Ok(Some(i)) => {
                        self.upd_status = format!("Version {} ist verfügbar.", i.version);
                        *core().update.lock().unwrap() = Some(i);
                    }
                    Ok(None) => {
                        if manual {
                            self.upd_status = "Du hast die neueste Version.".into();
                        }
                    }
                    Err(e) => {
                        if manual {
                            self.upd_status = e;
                        }
                    }
                },
                Msg::UpdFailed(e) => {
                    if let Some(u) = self.upd.as_mut() {
                        u.step = UpdStep::Error;
                        u.error = e;
                    }
                }
                Msg::Sound(r) => match r {
                    Ok(s) => {
                        self.toast("Eigener Sound gesetzt", s.sound_file.clone(), false);
                        self.settings = s;
                    }
                    Err(e) => self.toast("Sound nicht übernommen", e, true),
                },
                Msg::Toast(t, s, e) => self.toast(t, s, e),
                Msg::Cameras(c) => self.cameras = Some(c),
                Msg::Diag(r) => {
                    self.diag = None;
                    match r {
                        Ok(p) => {
                            self.toast("Diagnose fertig", "Datei liegt auf dem Desktop: ClipsFlow-Diagnose.txt", false);
                            crate::shell::reveal(&p);
                        }
                        Err(e) => self.toast("Diagnose fehlgeschlagen", e, true),
                    }
                }
            }
        }
        for e in core().take_events() {
            match e {
                Event::ClipSaved(c) => {
                    if !self.settings.overlay {
                        self.toast("Clip gespeichert", format!("{} · {}", c.title, views::fmt_dur(c.duration)), false);
                    }
                    self.load_clips();
                }
                Event::ClipsChanged => self.load_clips(),
                Event::IconsChanged => style::reset_icons(),
                Event::ClipError(e) => {
                    if !self.settings.overlay {
                        self.toast("Clip nicht gespeichert", e, true);
                    }
                }
                Event::GameChanged(g) => {
                    if let Some(g) = g {
                        self.toast_icon(format!("{} erkannt", g.name), "Replay-Puffer startet", false, "bolt");
                    }
                }
                Event::UpdateAvailable => {
                    if let Some(i) = core().update.lock().unwrap().as_ref() {
                        self.upd_status = format!("Version {} ist verfügbar.", i.version);
                    }
                }
                Event::Toast { title, sub, err } => self.toast(title, sub, err),
                Event::SettingsChanged => self.settings = core().settings(),
            }
        }
        if let Some((what, rx)) = &self.pick {
            if let Ok(r) = rx.try_recv() {
                let what = match what {
                    Pick::Upload => 0,
                    Pick::Sound => 1,
                    Pick::Dir => 2,
                };
                self.pick = None;
                if let Some(p) = r {
                    match what {
                        0 => {
                            let title = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                            let (g, gid) = self.game.map(|g| (g.name.to_string(), g.id.to_string())).unwrap_or_default();
                            self.open_share(title, g, gid, Some(p.to_string_lossy().into_owned()), None);
                        }
                        1 => self.bg(move || Msg::Sound(core().set_custom_sound(&p))),
                        _ => {
                            let d = p.to_string_lossy().into_owned();
                            if self.save(|s| s.save_dir = d) {
                                self.load_clips();
                            }
                        }
                    }
                }
            }
        }
        let cmds: Vec<UiCmd> = CMD.lock().unwrap().as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        for c in cmds {
            match c {
                UiCmd::Show => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                UiCmd::Quit => {
                    core().quit.store(true, Ordering::SeqCst);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    fn sync_core(&mut self) {
        self.status = core().status.lock().unwrap().clone();
        self.game = *core().game.lock().unwrap();
        let s = core().settings();
        if s != self.settings {
            self.settings = s;
        }
    }

    fn titlebar(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let ctx = ui.ctx().clone();
        let p = ui.painter();
        p.rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(7, 7, 12, 153));
        p.line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(1.0, line()));
        let drag = ui.interact(rect, ui.id().with("titlebar"), Sense::click_and_drag());
        if drag.drag_started() {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if drag.double_clicked() {
            let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
        }
        let lr = Rect::from_center_size(Pos2::new(rect.left() + 31.0, rect.center().y), Vec2::splat(30.0));
        if let Some(l) = &self.logo {
            glow(p, lr.shrink(4.0), 12.0, alpha(Color32::from_rgb(160, 80, 255), 0.35), 14.0);
            p.image(l.id(), lr, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        }
        p.text(Pos2::new(lr.right() + 10.0, rect.center().y), Align2::LEFT_CENTER, "Clips Flow", font(15.0, W::Bold), TEXT);

        let running = self.status.running;
        let secs = self.settings.clip_seconds;
        let (txt_game, rest) = match &self.game {
            Some(g) => (Some(g.name.to_string()), format!(" · {}", if running { format!("Puffer {secs} s") } else { "Puffer aus".into() })),
            None => (None, if running { format!("Puffer {secs} s") } else { "Kein Spiel erkannt".into() }),
        };
        let f = font(12.0, W::Semi);
        let gc = self.game.map(|g| hex(g.c)).unwrap_or(CYAN);
        let w1 = txt_game.as_ref().map(|t| text_w(ui, t, &font(12.0, W::Bold))).unwrap_or(0.0);
        let w2 = text_w(ui, &rest, &f);
        let pill = Rect::from_center_size(rect.center(), Vec2::new(w1 + w2 + 42.0, 28.0));
        if running && self.game.is_some() {
            glow(p, pill, 14.0, alpha(gc, 0.35), 18.0);
        }
        p.rect(pill, cr(14.0), SOLID, Stroke::new(1.0, if running && self.game.is_some() { alpha(gc, 0.55) } else { line2() }), StrokeKind::Inside);
        let dot = Pos2::new(pill.left() + 15.0, pill.center().y);
        if running {
            p.circle_filled(dot, 7.0, alpha(REC, 0.22));
            glow(p, Rect::from_center_size(dot, Vec2::splat(8.0)), 4.0, alpha(REC, 0.7), 6.0);
            p.circle_filled(dot, 4.0, REC);
        } else {
            p.circle_filled(dot, 4.0, TEXT3);
        }
        let mut tx = pill.left() + 27.0;
        if let Some(t) = txt_game {
            tx = p.text(Pos2::new(tx, pill.center().y), Align2::LEFT_CENTER, t, font(12.0, W::Bold), gc).right();
        }
        p.text(Pos2::new(tx, pill.center().y), Align2::LEFT_CENTER, rest, f, if running { TEXT } else { TEXT2 });

        let bw = 46.0;
        for (i, name) in ["min", "max", "x"].iter().enumerate() {
            let r = Rect::from_min_size(Pos2::new(rect.right() - bw * (3 - i) as f32, rect.top()), Vec2::new(bw, rect.height()));
            let resp = ui.interact(r, ui.id().with(("win", i)), Sense::click());
            let hover = resp.hovered();
            if hover {
                ui.painter().rect_filled(r, 0.0, if *name == "x" { Color32::from_rgb(229, 64, 79) } else { white(0.07) });
            }
            icon_at(ui, name, r.center(), 13.0, if hover { Color32::WHITE } else { TEXT2 });
            if resp.clicked() {
                match *name {
                    "min" => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
                    "max" => {
                        let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
                    }
                    _ => self.hide_window(&ctx),
                }
            }
        }
    }

    fn resize_edges(&self, ui: &mut egui::Ui, rect: Rect) {
        use egui::{CursorIcon as C, ResizeDirection as D};
        if ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false)) {
            return;
        }
        let e = 5.0;
        let zones = [
            (Rect::from_min_max(rect.left_top(), Pos2::new(rect.left() + e, rect.bottom())), D::West, C::ResizeWest),
            (Rect::from_min_max(Pos2::new(rect.right() - e, rect.top()), rect.right_bottom()), D::East, C::ResizeEast),
            (Rect::from_min_max(rect.left_top(), Pos2::new(rect.right(), rect.top() + e)), D::North, C::ResizeNorth),
            (Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - e), rect.right_bottom()), D::South, C::ResizeSouth),
            (Rect::from_min_size(rect.left_top(), Vec2::splat(e * 2.0)), D::NorthWest, C::ResizeNorthWest),
            (Rect::from_min_size(Pos2::new(rect.right() - e * 2.0, rect.top()), Vec2::splat(e * 2.0)), D::NorthEast, C::ResizeNorthEast),
            (Rect::from_min_size(Pos2::new(rect.left(), rect.bottom() - e * 2.0), Vec2::splat(e * 2.0)), D::SouthWest, C::ResizeSouthWest),
            (Rect::from_min_size(rect.right_bottom() - Vec2::splat(e * 2.0), Vec2::splat(e * 2.0)), D::SouthEast, C::ResizeSouthEast),
        ];
        for (i, (r, dir, cur)) in zones.into_iter().enumerate() {
            let resp = ui.interact(r, ui.id().with(("resize", i)), Sense::drag()).on_hover_cursor(cur);
            if resp.drag_started() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
            }
        }
    }

    fn sidebar(&mut self, ui: &mut egui::Ui, rect: Rect, ctx: &egui::Context) {
        let p = ui.painter().clone();
        p.rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(7, 7, 12, 115));
        p.line_segment([rect.right_top(), rect.right_bottom()], Stroke::new(1.0, line()));
        let inner = rect.shrink2(Vec2::new(12.0, 16.0));
        let mut y = inner.top();
        let mut item = |app: &mut App, ui: &mut egui::Ui, y: &mut f32, icon: Option<&'static str>, game: Option<Game>, label: &str, count: String, active: bool, live: bool| -> bool {
            let r = Rect::from_min_size(Pos2::new(inner.left(), *y), Vec2::new(inner.width(), 38.0));
            *y += 41.0;
            let resp = ui.interact(r, ui.id().with(("nav", label)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            let p = ui.painter();
            if active {
                glow(p, r.translate(Vec2::new(0.0, 6.0)).shrink2(Vec2::new(14.0, 6.0)), 10.0, alpha(ACCENT, 0.16), 14.0);
                grad_rect(p, r, 10.0, &app.grad, Color32::from_white_alpha(48));
                p.rect_stroke(r, cr(10.0), Stroke::new(1.0, alpha(ACCENT, 0.28)), StrokeKind::Inside);
            } else if resp.hovered() {
                p.rect_filled(r, cr(10.0), white(0.05));
            }
            let fg = if active { Color32::WHITE } else if resp.hovered() { TEXT } else { TEXT2 };
            let ic = Pos2::new(r.left() + 21.0, r.center().y);
            if let Some(i) = icon {
                icon_at(ui, i, ic, 18.0, if active { Color32::from_rgb(226, 184, 255) } else { fg });
            }
            if let Some(g) = game {
                game_badge(ui, Rect::from_center_size(ic, Vec2::splat(22.0)), &g, 8.5);
            }
            let f = font(13.5, W::Semi);
            let max_w = r.width() - 80.0;
            p.text(Pos2::new(r.left() + 42.0, r.center().y), Align2::LEFT_CENTER, ellipsize(ui, label, &f, max_w), f, fg);
            if live {
                let c = Pos2::new(r.right() - 16.0, r.center().y);
                glow(p, Rect::from_center_size(c, Vec2::splat(7.0)), 3.5, alpha(REC, 0.8), 6.0);
                p.circle_filled(c, 3.5, REC);
            } else if !count.is_empty() {
                p.text(Pos2::new(r.right() - 12.0, r.center().y), Align2::RIGHT_CENTER, count, font(11.0, W::Semi), if active { white(0.75) } else { TEXT3 });
            }
            resp.clicked()
        };
        let n = self.clips.len();
        let shared_n = match &self.remote {
            Some(Ok(l)) if !l.is_empty() => l.len().to_string(),
            _ => String::new(),
        };
        if item(self, ui, &mut y, Some("grid"), None, "Clips", if n > 0 { n.to_string() } else { String::new() }, self.view == View::Clips && self.filter == Filter::All || self.view == View::Clip, false) {
            self.filter = Filter::All;
            self.show(View::Clips);
        }
        let running = self.status.running;
        if item(self, ui, &mut y, Some("rec"), None, "Aufnahme", String::new(), self.view == View::Record, running) {
            self.show(View::Record);
        }
        if item(self, ui, &mut y, Some("link"), None, "Geteilt", shared_n, self.view == View::Shared, false) {
            self.show(View::Shared);
        }
        let prof_n = if self.settings.profiles.is_empty() { String::new() } else { self.settings.profiles.len().to_string() };
        if item(self, ui, &mut y, Some("sliders"), None, "Spielprofile", prof_n, self.view == View::Profiles, false) {
            self.show(View::Profiles);
        }
        y += 18.0;
        p.text(Pos2::new(inner.left() + 12.0, y + 6.0), Align2::LEFT_CENTER, "SPIELE", font(10.5, W::Bold), TEXT3);
        y += 22.0;
        let mut counts: Vec<(String, usize)> = Vec::new();
        for c in &self.clips {
            if c.game_id.is_empty() {
                continue;
            }
            match counts.iter_mut().find(|(id, _)| *id == c.game_id) {
                Some(e) => e.1 += 1,
                None => counts.push((c.game_id.clone(), 1)),
            }
        }
        counts.sort_by(|a, b| b.1.cmp(&a.1));
        let has_update = core().update.lock().unwrap().is_some();
        let bottom_h = 41.0 + 72.0 + if has_update { 140.0 } else { 0.0 } + 16.0;
        let max_games = (((inner.bottom() - bottom_h) - y) / 41.0).floor().max(0.0) as usize;
        if counts.is_empty() {
            p.text(Pos2::new(inner.left() + 12.0, y + 10.0), Align2::LEFT_CENTER, "Noch keine Clips", font(12.0, W::Regular), TEXT3);
        }
        for (id, cnt) in counts.iter().take(max_games) {
            let g = self.game_of(id);
            let active = self.view == View::Clips && self.filter == Filter::Game(id.clone());
            if item(self, ui, &mut y, None, Some(g), g.name, cnt.to_string(), active, false) {
                self.filter = Filter::Game(id.clone());
                self.show(View::Clips);
            }
        }

        let mut by = inner.bottom() - 38.0;
        let set_r = Rect::from_min_size(Pos2::new(inner.left(), by), Vec2::new(inner.width(), 38.0));
        let mut yy = set_r.top();
        if item(self, ui, &mut yy, Some("gear"), None, "Einstellungen", String::new(), self.view == View::Settings, false) {
            self.show(View::Settings);
        }
        by -= 8.0 + 64.0;
        let cloud_r = Rect::from_min_size(Pos2::new(inner.left(), by), Vec2::new(inner.width(), 64.0));
        let resp = ui.interact(cloud_r, ui.id().with("cloudcard"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        p.rect(cloud_r, cr(14.0), white(if resp.hovered() { 0.06 } else { 0.035 }), Stroke::new(1.0, if resp.hovered() { line2() } else { line() }), StrokeKind::Inside);
        let (pct, label, txt) = match &self.account {
            Some(a) => {
                let pct = (a.used as f64 / a.quota.max(1) as f64 * 100.0).min(100.0) as f32;
                (pct, format!("{}%", pct.round()), format!("{} / {}", views::fmt_size(a.used), views::fmt_size(a.quota)))
            }
            None => (0.0, "–".into(), "Nicht verbunden".into()),
        };
        ring(ui, Pos2::new(cloud_r.left() + 32.0, cloud_r.center().y), 20.0, pct, &label, Color32::from_rgb(16, 16, 26));
        p.text(Pos2::new(cloud_r.left() + 64.0, cloud_r.center().y - 8.0), Align2::LEFT_CENTER, "Cloud", font(12.5, W::Bold), TEXT);
        p.text(Pos2::new(cloud_r.left() + 64.0, cloud_r.center().y + 9.0), Align2::LEFT_CENTER, txt, font(11.5, W::Regular), TEXT3);
        if resp.clicked() {
            self.show(View::Settings);
            self.stab = STab::Cloud;
        }
        if has_update {
            let info = core().update.lock().unwrap().clone().unwrap_or_default();
            by -= 8.0 + 132.0;
            let ur = Rect::from_min_size(Pos2::new(inner.left(), by), Vec2::new(inner.width(), 132.0));
            glow(&p, ur, 14.0, alpha(ACCENT, 0.2), 16.0);
            p.rect(ur, cr(14.0), Color32::from_rgb(22, 20, 40), Stroke::new(1.0, alpha(ACCENT, 0.45)), StrokeKind::Inside);
            let d = Pos2::new(ur.left() + 16.0, ur.top() + 19.0);
            glow(&p, Rect::from_center_size(d, Vec2::splat(8.0)), 4.0, alpha(CYAN, 0.8), 6.0);
            p.circle_filled(d, 4.0, CYAN);
            p.text(Pos2::new(ur.left() + 28.0, ur.top() + 19.0), Align2::LEFT_CENTER, format!("Update {}", info.version), font(12.5, W::Bold), TEXT);
            let note = info.notes.lines().next().unwrap_or("").to_string();
            let note = if note.is_empty() { format!("Du hast {}", info.current) } else { note };
            let g = ui.fonts(|f| f.layout(note, font(11.5, W::Regular), TEXT2, ur.width() - 28.0));
            let lines_h = g.size().y.min(32.0);
            p.with_clip_rect(Rect::from_min_size(Pos2::new(ur.left() + 14.0, ur.top() + 34.0), Vec2::new(ur.width() - 28.0, lines_h))).galley(Pos2::new(ur.left() + 14.0, ur.top() + 34.0), g, TEXT2);
            let br = Rect::from_min_size(Pos2::new(ur.left() + 12.0, ur.bottom() - 48.0), Vec2::new(ur.width() - 24.0, 36.0));
            let resp = ui.interact(br, ui.id().with("updbtn"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            paint_button(ui, br, &resp, &ButtonSpec::new("Ansehen & installieren").kind(Btn::Primary), &self.grad);
            if resp.clicked() {
                self.upd = Some(UpdModal { step: UpdStep::Ready, error: String::new(), progress: Arc::new((AtomicU64::new(0), AtomicU64::new(0))), started: Instant::now() });
            }
        }
        let _ = ctx;
    }

    fn background(&self, p: &egui::Painter, rect: Rect) {
        p.rect_filled(rect, 0.0, BG);
    }

    fn toast_ui(&mut self, ctx: &egui::Context, screen: Rect) {
        let Some(t) = &self.toast else { return };
        let age = t.at.elapsed().as_secs_f32();
        if age > 3.1 {
            self.toast = None;
            return;
        }
        let a = (age / 0.18).min(1.0).min(((3.1 - age) / 0.25).min(1.0));
        ctx.request_repaint_after(Duration::from_millis(16));
        let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("toast"));
        let p = ctx.layer_painter(layer);
        let fsub = font(12.0, W::Regular);
        let sub_w = ctx.fonts(|f| f.layout_no_wrap(t.sub.clone(), fsub.clone(), TEXT).size().x).min(380.0);
        let title_w = ctx.fonts(|f| f.layout_no_wrap(t.title.clone(), font(13.0, W::Bold), TEXT).size().x);
        let w = sub_w.max(title_w) + 76.0;
        let r = Rect::from_min_size(Pos2::new(screen.right() - w - 24.0, screen.bottom() - 82.0 + (1.0 - a) * 14.0), Vec2::new(w, 58.0));
        glow(&p, r.translate(Vec2::new(0.0, 10.0)), 14.0, Color32::from_black_alpha((140.0 * a) as u8), 24.0);
        p.rect(r, cr(14.0), Color32::from_rgba_unmultiplied(24, 24, 38, (250.0 * a) as u8), Stroke::new(1.0, alpha(if t.err { REC } else { line2() }, if t.err { 0.5 * a } else { a })), StrokeKind::Inside);
        let c = if t.err { REC } else { GREEN };
        let ic = Rect::from_center_size(Pos2::new(r.left() + 30.0, r.center().y), Vec2::splat(32.0));
        p.rect_filled(ic, cr(10.0), alpha(c, 0.16 * a));
        let ui = egui::Ui::new(ctx.clone(), egui::Id::new("toast_ui"), egui::UiBuilder::new().layer_id(layer).max_rect(r));
        icon(&ui, t.icon, Rect::from_center_size(ic.center(), Vec2::splat(18.0)), alpha(c, a));
        p.text(Pos2::new(r.left() + 56.0, r.center().y - 9.0), Align2::LEFT_CENTER, &t.title, font(13.0, W::Bold), alpha(TEXT, a));
        let sub = ellipsize(&ui, &t.sub, &fsub, 380.0);
        p.text(Pos2::new(r.left() + 56.0, r.center().y + 10.0), Align2::LEFT_CENTER, sub, fsub, alpha(TEXT3, a));
    }

    fn hide_test(&mut self, ctx: &egui::Context) -> bool {
        static STAGE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
        static HIDDEN_FRAMES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let Ok(out) = std::env::var("LC_HIDE_TEST") else { return false };
        match STAGE.load(Ordering::SeqCst) {
            0 => {
                STAGE.store(1, Ordering::SeqCst);
                self.hide_window(ctx);
                if std::env::var("LC_SPAM_REPAINT").is_ok() {
                    let c = ctx.clone();
                    std::thread::spawn(move || loop {
                        c.request_repaint();
                        std::thread::sleep(Duration::from_millis(1));
                    });
                }
                std::thread::spawn(|| {
                    std::thread::sleep(Duration::from_millis(std::env::var("LC_HIDE_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(1500)));
                    STAGE.store(2, Ordering::SeqCst);
                    let h = WIN.load(Ordering::SeqCst) as windows_sys::Win32::Foundation::HWND;
                    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(h, windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNOACTIVATE) };
                });
                true
            }
            1 => {
                HIDDEN_FRAMES.fetch_add(1, Ordering::SeqCst);
                ctx.request_repaint_after(Duration::from_millis(100));
                true
            }
            2 => {
                STAGE.store(3, Ordering::SeqCst);
                let vis = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(WIN.load(Ordering::SeqCst) as _) } != 0;
                let _ = std::fs::write(out, format!("versteckt: {} Bilder gezeichnet; nach Zeigen: zeichnet wieder, sichtbar={vis}, RAM {} MB", HIDDEN_FRAMES.load(Ordering::SeqCst), crate::native::private_mb()));
                false
            }
            _ => false,
        }
    }

    fn shot_step(&mut self, ctx: &egui::Context) {
        let Some((dir, k, at, asked)) = self.shot.clone() else { return };
        if k >= SHOT_PLAN.len() {
            let hold: u64 = std::env::var("LC_SHOT_HOLD").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
            let play = std::env::var("LC_SHOT_PLAY").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
            let el = at.elapsed().as_secs();
            if el < play && !self.clips.is_empty() {
                let every = std::env::var("LC_SHOT_SWITCH").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(4).max(1);
                let want = (el / every) as usize % self.clips.len();
                let cur = self.current.as_ref().map(|c| c.path.clone());
                if self.view != View::Clip || cur.as_deref() != Some(&self.clips[want].path) {
                    let c = self.clips[want].clone();
                    self.volume = 0;
                    self.open_clip(c, ctx);
                    if let Some(p) = &self.player {
                        p.set_muted(true);
                        p.play();
                    }
                }
                ctx.request_repaint_after(Duration::from_millis(16));
                return;
            }
            if self.view != View::Clips {
                self.upd = None;
                self.show(View::Clips);
            }
            if at.elapsed() >= Duration::from_secs(hold) {
                if self.hide_test(ctx) {
                    return;
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                ctx.request_repaint_after(Duration::from_secs(1));
            }
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(50));
        let img = ctx.input(|i| i.raw.events.iter().find_map(|e| if let egui::Event::Screenshot { image, .. } = e { Some(image.clone()) } else { None }));
        if let Some(img) = img {
            let _ = img::save_png(&dir.join(format!("{}-{}.png", k, SHOT_PLAN[k])), &img);
            self.shot = Some((dir, k + 1, Instant::now(), false));
            return;
        }
        if at.elapsed() < Duration::from_millis(30) {
            self.upd = None;
            match SHOT_PLAN[k] {
                "clips" => self.show(View::Clips),
                "menu" => { self.show(View::Clips); if let Some(c) = self.clips.first() { self.clip_menu = Some((c.path.clone(), egui::pos2(420.0, 600.0))); } }
                "rename" => { self.clip_menu = None; if let Some(c) = self.clips.first() { self.rename = Some((c.path.clone(), c.title.clone())); } }
                "record" => { self.rename = None; self.show(View::Record) }
                "shared" => self.show(View::Shared),
                "profiles" => {
                    self.show(View::Profiles);
                    ctx.data_mut(|d| d.insert_temp(egui::Id::new("profile_search"), "ph".to_string()));
                    if self.settings.profiles.is_empty() {
                        let mut p = crate::settings::GameProfile::from_settings(&self.settings);
                        (p.fps, p.capture_game, p.audio_tracks) = (144, true, true);
                        self.settings.profiles.insert("robrun".into(), p);
                        core().set_settings_mem(self.settings.clone());
                    }
                    self.profile_sel = self.settings.profiles.keys().next().cloned();
                    if let Some(id) = &self.profile_sel {
                        ctx.data_mut(|d| d.insert_temp(egui::Id::new(("fps_custom", format!("prof-{id}").as_str())), true));
                    }
                }
                "set-rec" => {
                    self.show(View::Settings);
                    self.stab = STab::Rec;
                    if std::env::var("LC_SHOT_BENCH").is_ok() && self.bench.is_none() {
                        let st = Arc::new(Mutex::new(crate::native::bench::State::default()));
                        self.bench = Some(st.clone());
                        std::thread::spawn(move || crate::core::benchmark(st));
                    }
                }
                "set-audio" => self.stab = STab::Audio,
                "set-feedback" => self.stab = STab::Feedback,
                "set-keys" => self.stab = STab::Keys,
                "set-clip" => self.stab = STab::Clip,
                "set-cloud" => self.stab = STab::Cloud,
                "set-general" => self.stab = STab::General,
                "clip" => if self.view != View::Clip { if let Some(c) = self.clips.first().cloned() { self.open_clip(c, ctx); } },
                "update" => self.upd = Some(UpdModal { step: UpdStep::Ready, error: String::new(), progress: Arc::new((AtomicU64::new(0), AtomicU64::new(0))), started: Instant::now() }),
                _ => {}
            }
        }
        let wait = if SHOT_PLAN[k] == "clip" { 2500 } else if k == 0 { 2500 } else { 900 };
        let busy = self.bench.as_ref().is_some_and(|b| !b.lock().unwrap().done);
        if !asked && !busy && at.elapsed() > Duration::from_millis(wait) {
            if std::env::var("LC_SHOT_NOSHOT").is_ok() {
                self.shot = Some((dir, k + 1, Instant::now(), false));
                return;
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            self.shot = Some((dir, k, at, true));
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        if let Some(field) = self.hotkey_rec {
            ctx.request_repaint_after(Duration::from_millis(30));
            let (mods, key) = crate::hotkeys::pressed_now();
            if key.is_none() && mods.is_empty() {
                self.hotkey_seen_up = true;
            }
            if self.hotkey_seen_up {
                if let Some(vk) = key {
                    self.hotkey_rec = None;
                    if vk == 0x1B {
                        return;
                    }
                    let name = crate::hotkeys::name_of(vk).unwrap_or_default();
                    let mut combo: Vec<&str> = mods.clone();
                    combo.push(&name);
                    let combo = combo.join("+");
                    let c2 = combo.clone();
                    if self.save(|s| match field { "clip" => s.hotkey_clip = c2, "temp" => s.hotkey_temp = c2, _ => s.hotkey_toggle = c2 }) {
                        self.toast("Tastenkürzel gespeichert", combo.replace("Ctrl", "Strg"), false);
                    }
                }
            }
            return;
        }
        let typing = ctx.wants_keyboard_input();
        let (esc, ctrl_k, ctrl_a, del, space) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Escape),
                i.modifiers.ctrl && i.key_pressed(egui::Key::K),
                i.modifiers.ctrl && i.key_pressed(egui::Key::A),
                i.key_pressed(egui::Key::Delete),
                i.key_pressed(egui::Key::Space),
            )
        });
        if esc {
            if self.fullscreen {
                self.set_fullscreen(false);
            } else if self.confirm.is_some() {
                self.confirm = None;
            } else if self.upd.as_ref().map(|u| matches!(u.step, UpdStep::Ready | UpdStep::Error)).unwrap_or(false) {
                self.upd = None;
            } else if self.share.as_ref().map(|s| s.step != ShareStep::Uploading).unwrap_or(false) {
                self.share = None;
            } else if self.selecting {
                self.selecting = false;
                self.selected.clear();
            }
        }
        if ctrl_k {
            self.show(View::Clips);
            self.focus_search = true;
        }
        if !typing && self.selecting && ctrl_a {
            views::select_all_visible(self);
        }
        if !typing && self.selecting && del && !self.selected.is_empty() {
            views::ask_delete_selected(self);
        }
        if !typing && space && self.view == View::Clip && self.share.is_none() {
            clip_view::toggle_play(self);
        }
        if !typing && self.view == View::Clip && self.share.is_none() {
            let (l, r) = ctx.input(|i| (i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight)));
            if l || r {
                if let Some(p) = &self.player {
                    let d = self.current.as_ref().map(|c| c.duration).unwrap_or(0.0);
                    p.seek((p.position() + if r { 5.0 } else { -5.0 }).clamp(0.0, d));
                }
            }
        }
    }
}

impl eframe::App for App {
    fn clear_color(&self, _v: &egui::Visuals) -> [f32; 4] {
        [7.0 / 255.0, 7.0 / 255.0, 12.0 / 255.0, 1.0]
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.thumbs.sweep();
        if ctx.input(|i| i.viewport().close_requested()) && !core().quit.load(Ordering::SeqCst) && self.shot.is_none() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hide_window(ctx);
        }
        if self.first_frame {
            self.first_frame = false;
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(h) = frame.window_handle() {
                if let RawWindowHandle::Win32(w) = h.as_raw() {
                    self.hwnd = w.hwnd.get();
                    WIN.store(self.hwnd, Ordering::SeqCst);
                    round_corners(self.hwnd);
                }
            }
        }
        self.handle_msgs(ctx);
        self.sync_core();
        if (self.shot.is_none() || std::env::var("LC_HIDE_TEST").is_ok()) && (window_hidden() || window_minimized()) {
            self.toast = None;
            static LAST: Mutex<Option<Instant>> = Mutex::new(None);
            let mut last = LAST.lock().unwrap();
            if let Some(t) = *last {
                let gap = Duration::from_millis(250);
                if t.elapsed() < gap {
                    std::thread::sleep(gap - t.elapsed());
                }
            }
            *last = Some(Instant::now());
            ctx.request_repaint_after(Duration::from_millis(500));
            return;
        }
        if let Some((dir, k, _, _)) = self.shot.clone() {
            let tag = if k >= SHOT_PLAN.len() { if self.view == View::Clip { "z-abspielen" } else { "z-uebersicht" } } else { SHOT_PLAN[k] };
            if let Some(cpu) = frame.info().cpu_usage {
                static PERF: Mutex<Vec<(String, u32, f32, f32)>> = Mutex::new(Vec::new());
                let mut p = PERF.lock().unwrap();
                match p.iter_mut().find(|e| e.0 == tag) {
                    Some(e) => {
                        e.1 += 1;
                        e.2 += cpu;
                        e.3 = e.3.max(cpu);
                    }
                    None => p.push((tag.to_string(), 1, cpu, cpu)),
                }
                if ctx.cumulative_pass_nr() % 30 == 0 {
                    let mut txt: Vec<String> = p.iter().map(|(t, n, s, m)| format!("{t:14} {n:5} Bilder  Ø {:5.2} ms  max {:6.2} ms", s / *n as f32 * 1000.0, m * 1000.0)).collect();
                    txt.push(format!("RAM jetzt {} MB", crate::native::private_mb()));
                    let _ = std::fs::write(dir.join("perf.txt"), txt.join("\n"));
                }
            }
        }
        self.shot_step(ctx);
        self.keys(ctx);
        if let Some(p) = self.player.as_mut() {
            p.update(ctx);
        }

        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
            let screen = ui.max_rect();
            self.background(ui.painter(), screen);
            if self.fullscreen && self.view == View::Clip {
                clip_view::fullscreen(self, ui, screen);
                return;
            }
            let title = Rect::from_min_size(screen.min, Vec2::new(screen.width(), 46.0));
            let side = Rect::from_min_max(Pos2::new(screen.left(), title.bottom()), Pos2::new(screen.left() + 240.0, screen.bottom()));
            let content = Rect::from_min_max(Pos2::new(side.right(), title.bottom()), screen.max);
            self.titlebar(ui, title);
            self.sidebar(ui, side, ctx);
            ui.scope_builder(egui::UiBuilder::new().max_rect(content), |ui| {
                ui.set_clip_rect(content);
                let id = match self.view {
                    View::Clips => "s-clips",
                    View::Clip => "s-clip",
                    View::Record => "s-rec",
                    View::Shared => "s-shared",
                    View::Profiles => "s-prof",
                    View::Settings => "s-set",
                };
                egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, false]).show(ui, |ui| {
                    egui::Frame::NONE.inner_margin(egui::Margin { left: 34, right: 34, top: 30, bottom: 48 }).show(ui, |ui| {
                        ui.set_width((content.width() - 68.0).max(10.0));
                        match self.view {
                            View::Clips => views::clips(self, ui),
                            View::Clip => clip_view::show(self, ui),
                            View::Record => views::record(self, ui),
                            View::Shared => views::shared(self, ui),
                            View::Profiles => views::profiles(self, ui),
                            View::Settings => views::settings(self, ui),
                        }
                    });
                });
            });
            self.resize_edges(ui, screen);
        });
        views::modals(self, ctx);
        let screen = ctx.screen_rect();
        self.toast_ui(ctx, screen);
        if self.view == View::Settings && self.stab == STab::Audio {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
        if self.status.running && self.status.buffered < self.status.clip_seconds {
            ctx.request_repaint_after(Duration::from_millis(1000));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        WIN.store(0, Ordering::SeqCst);
        if self.view == View::Clip {
            self.commit_title();
        }
        self.player = None;
    }
}

pub fn pump_messages(dauer: Duration) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE};
    let end = Instant::now() + dauer;
    loop {
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if Instant::now() >= end {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub static WIN: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

pub fn show_native() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW};
    let h = WIN.load(Ordering::SeqCst);
    if h == 0 {
        return false;
    }
    unsafe {
        let hwnd = h as windows_sys::Win32::Foundation::HWND;
        ShowWindow(hwnd, if IsIconic(hwnd) != 0 { SW_RESTORE } else { SW_SHOW });
        SetForegroundWindow(hwnd);
    }
    true
}

pub fn window_minimized() -> bool {
    let h = WIN.load(Ordering::SeqCst);
    h != 0 && unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsIconic(h as _) } != 0
}

pub fn window_hidden() -> bool {
    let h = WIN.load(Ordering::SeqCst);
    h != 0 && unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(h as _) } == 0
}

impl App {
    fn hide_window(&mut self, ctx: &egui::Context) {
        if self.view == View::Clip {
            self.commit_title();
            self.show(View::Clips);
        }
        self.player = None;
        if self.fullscreen {
            self.set_fullscreen(false);
        }
        self.thumbs.clear();
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
    }
}

fn round_corners(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
    use windows::Win32::UI::Controls::MARGINS;
    unsafe {
        let h = HWND(hwnd as *mut _);
        let pref = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &pref as *const _ as _, std::mem::size_of_val(&pref) as u32);
        let m = MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 1, cyBottomHeight: 0 };
        let _ = DwmExtendFrameIntoClientArea(h, &m);
    }
}

pub fn path_buf(s: &str) -> PathBuf {
    PathBuf::from(s)
}
