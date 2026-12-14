use eframe::egui::{
    self, epaint::RectShape, Align2, Color32, CornerRadius, FontFamily, FontId, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, TextureHandle, Ui, Vec2,
};

pub const BG: Color32 = Color32::from_rgb(16, 16, 18);
pub const SOLID: Color32 = Color32::from_rgb(24, 24, 27);
pub const SOLID2: Color32 = Color32::from_rgb(32, 32, 36);
pub const TEXT: Color32 = Color32::from_rgb(236, 236, 238);
pub const TEXT2: Color32 = Color32::from_rgb(166, 166, 172);
pub const TEXT3: Color32 = Color32::from_rgb(112, 112, 120);
pub const ACCENT: Color32 = Color32::from_rgb(176, 78, 255);
pub const ACCENT_HI: Color32 = Color32::from_rgb(255, 79, 163);
pub const CYAN: Color32 = Color32::from_rgb(61, 200, 230);
pub const GREEN: Color32 = Color32::from_rgb(61, 220, 151);
pub const REC: Color32 = Color32::from_rgb(255, 61, 90);
pub const DANGER: Color32 = Color32::from_rgb(255, 107, 128);

pub fn white(a: f32) -> Color32 {
    Color32::from_white_alpha((a * 255.0) as u8)
}
pub fn alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0) as u8)
}
pub fn glass() -> Color32 {
    SOLID
}
pub fn line() -> Color32 {
    white(0.07)
}
pub fn line2() -> Color32 {
    white(0.12)
}
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}
pub fn hex(s: &str) -> Color32 {
    let s = s.trim_start_matches('#');
    let p = |i: usize| u8::from_str_radix(s.get(i..i + 2).unwrap_or("80"), 16).unwrap_or(128);
    Color32::from_rgb(p(0), p(2), p(4))
}

#[derive(Clone, Copy)]
pub enum W {
    Regular,
    Semi,
    Bold,
    Black,
}
pub fn font(size: f32, w: W) -> FontId {
    let fam = match w {
        W::Regular => FontFamily::Proportional,
        W::Semi => FontFamily::Name("semi".into()),
        W::Bold => FontFamily::Name("bold".into()),
        W::Black => FontFamily::Name("black".into()),
    };
    FontId::new(size, fam)
}
pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

fn map_font(path: &std::path::Path) -> Option<&'static [u8]> {
    use std::collections::HashMap;
    use std::os::windows::io::AsRawHandle;
    use std::sync::Mutex;
    use windows_sys::Win32::System::Memory::{CreateFileMappingW, MapViewOfFile, FILE_MAP_READ, PAGE_READONLY};
    static MAPPED: Mutex<Option<HashMap<std::path::PathBuf, (usize, usize)>>> = Mutex::new(None);
    let mut m = MAPPED.lock().unwrap();
    let m = m.get_or_insert_with(HashMap::new);
    if let Some(&(p, n)) = m.get(path) {
        return Some(unsafe { std::slice::from_raw_parts(p as *const u8, n) });
    }
    let f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len() as usize;
    if len == 0 {
        return None;
    }
    unsafe {
        let h = CreateFileMappingW(f.as_raw_handle() as _, std::ptr::null(), PAGE_READONLY, 0, 0, std::ptr::null());
        if h.is_null() {
            return None;
        }
        let v = MapViewOfFile(h, FILE_MAP_READ, 0, 0, 0);
        windows_sys::Win32::Foundation::CloseHandle(h);
        if v.Value.is_null() {
            return None;
        }
        m.insert(path.to_path_buf(), (v.Value as usize, len));
        Some(std::slice::from_raw_parts(v.Value as *const u8, len))
    }
}

pub fn install_fonts(ctx: &egui::Context) {
    use egui::{FontData, FontDefinitions};
    use std::sync::Arc;
    let dir = std::path::PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())).join("Fonts");
    let mut defs = FontDefinitions::empty();
    let mut load = |key: &str, files: &[&str]| -> bool {
        for f in files {
            let p = dir.join(f);
            let data = match map_font(&p) {
                Some(b) => FontData::from_static(b),
                None => match std::fs::read(&p) {
                    Ok(b) => FontData::from_owned(b),
                    Err(_) => continue,
                },
            };
            defs.font_data.insert(key.into(), Arc::new(data));
            return true;
        }
        false
    };
    let ok_r = load("r", &["segoeui.ttf", "arial.ttf"]);
    let ok_s = load("s", &["seguisb.ttf", "segoeui.ttf"]);
    let ok_b = load("b", &["segoeuib.ttf", "arialbd.ttf"]);
    let ok_k = load("k", &["seguibl.ttf", "segoeuib.ttf"]);
    let ok_sym = load("sym", &["seguisym.ttf"]);
    let ok_emo = load("emo", &["seguiemj.ttf"]);
    let ok_m = load("m", &["CascadiaMono.ttf", "consola.ttf"]);
    let fallback: Vec<String> = [("sym", ok_sym), ("emo", ok_emo)].iter().filter(|x| x.1).map(|x| x.0.to_string()).collect();
    let fam = |main: &str, ok: bool| -> Vec<String> {
        let mut v = Vec::new();
        if ok {
            v.push(main.to_string());
        }
        if ok_r && main != "r" {
            v.push("r".into());
        }
        v.extend(fallback.iter().cloned());
        v
    };
    defs.families.insert(FontFamily::Proportional, fam("r", ok_r));
    defs.families.insert(FontFamily::Name("semi".into()), fam("s", ok_s));
    defs.families.insert(FontFamily::Name("bold".into()), fam("b", ok_b));
    defs.families.insert(FontFamily::Name("black".into()), fam("k", ok_k));
    defs.families.insert(FontFamily::Monospace, fam("m", ok_m));
    ctx.set_fonts(defs);
}

pub fn icon_svg(name: &str) -> &'static str {
    match name {
        "grid" => r##"<path d="M3 3h7.5v7.5H3zM13.5 3H21v7.5h-7.5zM3 13.5h7.5V21H3zM13.5 13.5H21V21h-7.5z" stroke-linejoin="round"/>"##,
        "rec" => r##"<circle cx="12" cy="12" r="8.5"/><circle cx="12" cy="12" r="3.5" fill="#fff" stroke="none"/>"##,
        "link" => r##"<path d="M10 14a4.5 4.5 0 0 0 6.4 0l3-3a4.5 4.5 0 0 0-6.4-6.4l-1 1"/><path d="M14 10a4.5 4.5 0 0 0-6.4 0l-3 3a4.5 4.5 0 0 0 6.4 6.4l1-1"/>"##,
        "gear" => r##"<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z"/>"##,
        "search" => r##"<circle cx="11" cy="11" r="7"/><path d="M20 20l-3.5-3.5"/>"##,
        "upload" => r##"<path d="M12 15V4M7.5 8.5L12 4l4.5 4.5M5 19.5h14"/>"##,
        "dot" => r##"<circle cx="12" cy="12" r="4" fill="#fff" stroke="none"/>"##,
        "check-box" => r##"<rect x="4" y="4" width="16" height="16" rx="4"/><path d="M8.5 12l2.5 2.5 4.5-5"/>"##,
        "sliders" => r##"<path d="M4 7h9M17 7h3M4 17h3M11 17h9"/><circle cx="15" cy="7" r="2.2"/><circle cx="9" cy="17" r="2.2"/>"##,
        "pencil" => r##"<path d="M4.5 19.5l1-4.2L15.8 5a2 2 0 0 1 2.8 0l.4.4a2 2 0 0 1 0 2.8L8.7 18.5z"/><path d="M13.8 7l3.2 3.2"/>"##,
        "trash" =>r##"<path d="M4.5 7h15M9.5 7V4.5h5V7M6.5 7l1 12.5h9l1-12.5"/>"##,
        "back" => r##"<path d="M15 18l-6-6 6-6"/>"##,
        "play" => r##"<path d="M8 5.5v13l11-6.5z" fill="#fff" stroke="none"/>"##,
        "pause" => r##"<rect x="6.5" y="5" width="4" height="14" rx="1" fill="#fff" stroke="none"/><rect x="13.5" y="5" width="4" height="14" rx="1" fill="#fff" stroke="none"/>"##,
        "volume" => r##"<path d="M4 9.5h3.5L12 5.5v13l-4.5-4H4z"/><path d="M15.5 9a4 4 0 0 1 0 6M18 6.5a7.5 7.5 0 0 1 0 11"/>"##,
        "mute" => r##"<path d="M4 9.5h3.5L12 5.5v13l-4.5-4H4z"/><path d="M16 9.5l5 5M21 9.5l-5 5"/>"##,
        "full" => r##"<path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"/>"##,
        "scissors" => r##"<circle cx="6" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="M8.1 8.1L20 20M14.5 9.5L20 4M8.1 15.9l3.4-3.4"/>"##,
        "folder" => r##"<path d="M3.5 7.5a2 2 0 0 1 2-2h4l2 2h7a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z"/>"##,
        "star" => r##"<path d="M12 3.5l2.6 5.3 5.9.9-4.25 4.1 1 5.8L12 16.9l-5.25 2.7 1-5.8L3.5 9.7l5.9-.9z"/>"##,
        "star-fill" => r##"<path d="M12 3.5l2.6 5.3 5.9.9-4.25 4.1 1 5.8L12 16.9l-5.25 2.7 1-5.8L3.5 9.7l5.9-.9z" fill="#fff"/>"##,
        "refresh" => r##"<path d="M20 11a8 8 0 1 0-2.3 5.7M20 4v7h-7"/>"##,
        "x" => r##"<path d="M6 6l12 12M18 6L6 18"/>"##,
        "copy" => r##"<rect x="8.5" y="8.5" width="12" height="12" rx="2.5"/><path d="M15.5 8.5V6a2.5 2.5 0 0 0-2.5-2.5H6A2.5 2.5 0 0 0 3.5 6v7A2.5 2.5 0 0 0 6 15.5h2.5"/>"##,
        "open" => r##"<path d="M14 4h6v6M20 4l-9 9M18 14v4.5a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 4 18.5v-11A1.5 1.5 0 0 1 5.5 6H10"/>"##,
        "check" => r##"<path d="M5 12.5l4.5 4.5L19 7.5"/>"##,
        "clock" => r##"<circle cx="12" cy="12" r="8.5"/><path d="M12 7.5V12l3 2"/>"##,
        "alert" => r##"<path d="M12 8v5M12 16.5v.5"/><circle cx="12" cy="12" r="9"/>"##,
        "bolt" => r##"<path d="M13 2L4.5 13.5H11L10 22l8.5-11.5H12z"/>"##,
        "sound" => r##"<path d="M11 5L6 9H3v6h3l5 4zM15.5 8.5a5 5 0 010 7M18.5 5.5a9 9 0 010 13"/>"##,
        "download" => r##"<path d="M12 4v11M7.5 10.5L12 15l4.5-4.5M5 19.5h14"/>"##,
        "min" => r##"<path d="M5 12h14"/>"##,
        "max" => r##"<rect x="5" y="5" width="14" height="14" rx="2"/>"##,
        _ => r##"<circle cx="12" cy="12" r="2"/>"##,
    }
}

pub fn icon(ui: &Ui, name: &'static str, rect: Rect, c: Color32) {
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#fff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{}</svg>"##,
        icon_svg(name)
    );
    let uri = format!("bytes://icon-{name}.svg");
    egui::Image::from_bytes(uri, svg.into_bytes()).tint(c).fit_to_exact_size(rect.size()).paint_at(ui, rect);
}

pub fn icon_at(ui: &Ui, name: &'static str, center: Pos2, size: f32, c: Color32) {
    icon(ui, name, Rect::from_center_size(center, Vec2::splat(size)), c);
}

pub fn cr(r: f32) -> CornerRadius {
    CornerRadius::same(r.round().clamp(0.0, 255.0) as u8)
}

pub fn glow(p: &Painter, rect: Rect, radius: f32, c: Color32, blur: f32) {
    if c.r().max(c.g()).max(c.b()) > 40 {
        return;
    }
    p.add(Shape::Rect(RectShape::filled(rect, cr(radius), c).with_blur_width(blur)));
}

pub fn grad_rect(p: &Painter, rect: Rect, radius: f32, tex: &TextureHandle, tint: Color32) {
    let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    p.add(Shape::Rect(RectShape::filled(rect, cr(radius), tint).with_texture(tex.id(), uv)));
}

pub fn card(p: &Painter, rect: Rect, radius: f32) {
    p.rect(rect, cr(radius), glass(), Stroke::new(1.0_f32, line()), StrokeKind::Inside);
}

pub fn heading(ui: &Ui, pos: Pos2, text: &str, size: f32) -> Rect {
    ui.painter().text(pos, Align2::LEFT_TOP, text, font(size, W::Bold), TEXT)
}

pub fn text_w(ui: &Ui, s: &str, f: &FontId) -> f32 {
    ui.fonts(|fo| fo.layout_no_wrap(s.to_string(), f.clone(), TEXT).size().x)
}

pub fn ellipsize(ui: &Ui, s: &str, f: &FontId, max: f32) -> String {
    if text_w(ui, s, f) <= max {
        return s.to_string();
    }
    let mut out: String = s.to_string();
    while !out.is_empty() && text_w(ui, &format!("{out}…"), f) > max {
        out.pop();
    }
    format!("{}…", out.trim_end())
}

#[derive(Clone, Copy, PartialEq)]
pub enum Btn {
    Normal,
    Primary,
    Ghost,
    White,
    Danger,
    DangerSolid,
}

pub struct ButtonSpec<'a> {
    pub label: &'a str,
    pub icon: Option<&'static str>,
    pub kind: Btn,
    pub height: f32,
    pub width: Option<f32>,
    pub enabled: bool,
    pub keycap: Option<&'a str>,
}

impl<'a> ButtonSpec<'a> {
    pub fn new(label: &'a str) -> Self {
        Self { label, icon: None, kind: Btn::Normal, height: 38.0, width: None, enabled: true, keycap: None }
    }
    pub fn icon(mut self, i: &'static str) -> Self {
        self.icon = Some(i);
        self
    }
    pub fn kind(mut self, k: Btn) -> Self {
        self.kind = k;
        self
    }
    pub fn small(mut self) -> Self {
        self.height = 32.0;
        self
    }
    pub fn large(mut self) -> Self {
        self.height = 48.0;
        self
    }
    pub fn wide(mut self, w: f32) -> Self {
        self.width = Some(w);
        self.height = self.height.max(42.0);
        self
    }
    pub fn enabled(mut self, e: bool) -> Self {
        self.enabled = e;
        self
    }
    pub fn keycap(mut self, k: &'a str) -> Self {
        self.keycap = Some(k);
        self
    }
}

pub fn button_width(ui: &Ui, b: &ButtonSpec) -> f32 {
    let f = font(13.0, W::Semi);
    let mut w = text_w(ui, b.label, &f) + 30.0;
    if b.icon.is_some() {
        w += 24.0;
    }
    if let Some(k) = b.keycap {
        w += keycaps_width(ui, k, false) + 8.0;
    }
    b.width.unwrap_or(w)
}

pub fn button(ui: &mut Ui, b: ButtonSpec, grad: &TextureHandle) -> Response {
    let w = button_width(ui, &b);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, b.height), if b.enabled { Sense::click() } else { Sense::hover() });
    paint_button(ui, rect, &resp, &b, grad);
    if b.enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

pub fn paint_button(ui: &Ui, rect: Rect, resp: &Response, b: &ButtonSpec, grad: &TextureHandle) {
    let p = ui.painter();
    let hover = resp.hovered() && b.enabled;
    let down = resp.is_pointer_button_down_on() && b.enabled;
    let rect = if down { rect.shrink(1.0) } else { rect };
    let r = 8.0;
    let mut fg = TEXT;
    match b.kind {
        Btn::Primary => {
            grad_rect(p, rect, r, grad, if hover { Color32::WHITE } else { Color32::from_gray(225) });
            fg = Color32::WHITE;
        }
        Btn::White => {
            p.rect_filled(rect, cr(r), if hover { Color32::from_gray(230) } else { Color32::WHITE });
            fg = Color32::from_rgb(10, 10, 18);
        }
        Btn::Ghost => {
            if hover {
                p.rect_filled(rect, cr(r), white(0.06));
            }
            fg = if hover { TEXT } else { TEXT2 };
        }
        Btn::Danger => {
            if hover {
                p.rect_filled(rect, cr(r), alpha(REC, 0.1));
            }
            fg = if hover { DANGER } else { TEXT2 };
        }
        Btn::DangerSolid => {
            p.rect_filled(rect, cr(r), if hover { Color32::from_rgb(255, 80, 105) } else { Color32::from_rgb(229, 64, 79) });
            fg = Color32::WHITE;
        }
        Btn::Normal => {
            p.rect(rect, cr(r), white(if hover { 0.1 } else { 0.06 }), Stroke::new(1.0_f32, if hover { white(0.18) } else { line2() }), StrokeKind::Inside);
        }
    }
    let fg = if b.enabled { fg } else { alpha(fg, 0.5) };
    let f = font(if b.height >= 48.0 { 14.0 } else { 13.0 }, W::Semi);
    let tw = text_w(ui, b.label, &f);
    let iw = if b.icon.is_some() { 24.0 } else { 0.0 };
    let kw = b.keycap.map(|k| keycaps_width(ui, k, false) + 8.0).unwrap_or(0.0);
    let mut x = rect.center().x - (tw + iw + kw) / 2.0;
    if let Some(i) = b.icon {
        icon_at(ui, i, Pos2::new(x + 8.0, rect.center().y), 16.0, fg);
        x += iw;
    }
    p.text(Pos2::new(x, rect.center().y), Align2::LEFT_CENTER, b.label, f, fg);
    if let Some(k) = b.keycap {
        keycaps(ui, Pos2::new(x + tw + 8.0, rect.center().y), k, false, b.kind == Btn::Primary);
    }
}

pub fn icon_button(ui: &mut Ui, name: &'static str, size: f32, tip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let hover = resp.hovered();
    if hover {
        ui.painter().rect_filled(rect, cr(8.0), white(0.08));
    }
    icon_at(ui, name, rect.center(), 16.0, if hover { TEXT } else { TEXT2 });
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if tip.is_empty() {
        resp
    } else {
        resp.on_hover_text(tip)
    }
}

pub fn key_label(k: &str) -> String {
    match k {
        "Ctrl" => "Strg".into(),
        "Super" => "Win".into(),
        "Space" => "Leertaste".into(),
        "Backquote" => "^".into(),
        "Escape" => "Esc".into(),
        "PageDown" => "Bild ↓".into(),
        "PageUp" => "Bild ↑".into(),
        k if k.starts_with("Numpad") => format!("Num {}", &k[6..]),
        k => k.to_string(),
    }
}

pub fn keycaps_width(ui: &Ui, combo: &str, large: bool) -> f32 {
    let f = font(if large { 14.0 } else { 11.0 }, W::Bold);
    let pad = if large { 22.0 } else { 12.0 };
    combo.split('+').map(|k| text_w(ui, &key_label(k), &f) + pad).sum::<f32>() + (combo.split('+').count() as f32 - 1.0) * 4.0
}

pub fn keycaps(ui: &Ui, pos: Pos2, combo: &str, large: bool, on_primary: bool) -> f32 {
    let p = ui.painter();
    let f = font(if large { 14.0 } else { 11.0 }, W::Bold);
    let (pad, h) = if large { (22.0, 30.0) } else { (12.0, 21.0) };
    let mut x = pos.x;
    for k in combo.split('+') {
        let label = key_label(k);
        let w = text_w(ui, &label, &f) + pad;
        let r = Rect::from_min_size(Pos2::new(x, pos.y - h / 2.0), Vec2::new(w, h));
        let (bg, border, fg) = if on_primary {
            (Color32::from_black_alpha(56), white(0.2), Color32::WHITE)
        } else {
            (Color32::from_rgb(46, 46, 52), Color32::from_rgb(78, 78, 88), TEXT)
        };
        p.rect(r, cr(6.0), bg, Stroke::new(1.0_f32, border), StrokeKind::Inside);
        p.line_segment([r.left_bottom() + Vec2::new(4.0, -0.5), r.right_bottom() + Vec2::new(-4.0, -0.5)], Stroke::new(1.5_f32, border));
        p.text(r.center() - Vec2::new(0.0, 0.5), Align2::CENTER_CENTER, label, f.clone(), fg);
        x += w + 4.0;
    }
    x - pos.x - 4.0
}

pub fn toggle(ui: &mut Ui, on: bool, grad: &TextureHandle) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(44.0, 24.0), Sense::click());
    let t = ui.ctx().animate_bool_with_time(resp.id, on, 0.15);
    let p = ui.painter();
    if t > 0.0 {
        grad_rect(p, rect, 12.0, grad, Color32::from_white_alpha((t * 255.0) as u8));
    }
    if t < 1.0 {
        p.rect(rect, cr(12.0), white(0.1 * (1.0 - t)), Stroke::new(1.0_f32, line2().gamma_multiply(1.0 - t)), StrokeKind::Inside);
    }
    let x = rect.left() + 12.0 + t * 20.0;
    p.circle_filled(Pos2::new(x, rect.center().y), 9.0, mix(Color32::from_gray(200), Color32::WHITE, t));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn segmented(ui: &mut Ui, labels: &[String], active: Option<usize>) -> Option<usize> {
    let f = font(12.5, W::Semi);
    let widths: Vec<f32> = labels.iter().map(|l| text_w(ui, l, &f) + 24.0).collect();
    let total = widths.iter().sum::<f32>() + 8.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(total, 36.0), Sense::hover());
    let p = ui.painter();
    p.rect(rect, cr(10.0), white(0.04), Stroke::new(1.0_f32, line()), StrokeKind::Inside);
    let mut x = rect.left() + 4.0;
    let mut clicked = None;
    for (i, l) in labels.iter().enumerate() {
        let r = Rect::from_min_size(Pos2::new(x, rect.top() + 4.0), Vec2::new(widths[i], 28.0));
        let resp = ui.interact(r, ui.id().with(("seg", l, i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let on = active == Some(i);
        if on {
            p.rect(r, cr(7.0), alpha(ACCENT, 0.22), Stroke::new(1.0_f32, alpha(ACCENT, 0.45)), StrokeKind::Inside);
        } else if resp.hovered() {
            p.rect_filled(r, cr(7.0), white(0.05));
        }
        p.text(r.center(), Align2::CENTER_CENTER, l, f.clone(), if on { Color32::WHITE } else if resp.hovered() { TEXT } else { TEXT2 });
        if resp.clicked() {
            clicked = Some(i);
        }
        x += widths[i];
    }
    clicked
}

pub fn fps_picker(ui: &mut Ui, id: &str, cur: u32) -> Option<u32> {
    const VALS: [u32; 5] = [30, 60, 120, 165, 240];
    let key = egui::Id::new(("fps_custom", id));
    let ekey = egui::Id::new(("fps_edit", id));
    let known = VALS.contains(&cur);
    let mut custom = ui.ctx().data(|d| d.get_temp::<bool>(key)).unwrap_or(false) || !known;
    let mut labels: Vec<String> = VALS.iter().map(|v| v.to_string()).collect();
    labels.push(if known { "Eigene …".into() } else { format!("Eigene: {cur}") });
    let active = if custom { Some(VALS.len()) } else { VALS.iter().position(|v| *v == cur) };
    let mut out = None;
    if let Some(i) = segmented(ui, &labels, active) {
        if i == VALS.len() {
            custom = true;
        } else {
            custom = false;
            out = Some(VALS[i]);
        }
    }
    if custom {
        let mut v: u32 = ui.ctx().data(|d| d.get_temp(ekey)).unwrap_or(cur);
        ui.add_space(6.0);
        let r = ui.add_sized([96.0, 34.0], egui::DragValue::new(&mut v).range(10..=240).suffix(" FPS").speed(0.5));
        ui.ctx().data_mut(|d| d.insert_temp(ekey, v));
        if (r.drag_stopped() || r.lost_focus()) && v != cur {
            out = Some(v);
        }
        r.on_hover_text("Ziehen oder klicken und Zahl eintippen (10–240)");
    } else {
        ui.ctx().data_mut(|d| d.remove::<u32>(ekey));
    }
    ui.ctx().data_mut(|d| d.insert_temp(key, custom));
    out
}

pub fn ring(ui: &Ui, center: Pos2, radius: f32, pct: f32, label: &str, inner: Color32) {
    let p = ui.painter();
    p.circle_filled(center, radius, white(0.08));
    let n = 64;
    let a0 = -std::f32::consts::FRAC_PI_2;
    let steps = ((pct.clamp(0.0, 100.0) / 100.0) * n as f32).round() as usize;
    if steps > 0 {
        let mut mesh = egui::Mesh::default();
        for i in 0..=steps {
            let a = a0 + i as f32 / n as f32 * std::f32::consts::TAU;
            let c = mix(ACCENT, ACCENT_HI, i as f32 / steps.max(1) as f32);
            let dir = Vec2::new(a.cos(), a.sin());
            mesh.colored_vertex(center + dir * radius, c);
            mesh.colored_vertex(center + dir * (radius - 4.0), c);
        }
        for i in 0..steps as u32 {
            let k = i * 2;
            mesh.add_triangle(k, k + 1, k + 2);
            mesh.add_triangle(k + 1, k + 3, k + 2);
        }
        p.add(Shape::mesh(mesh));
    }
    p.circle_filled(center, radius - 4.0, inner);
    p.text(center, Align2::CENTER_CENTER, label, font(if radius > 30.0 { 13.0 } else { 10.5 }, W::Bold), TEXT);
}

pub fn setting_row(ui: &mut Ui, title: &str, desc: &str, sub: bool, enabled: bool, right: impl FnOnce(&mut Ui)) {
    let width = ui.available_width();
    let left_pad = if sub { 18.0 } else { 0.0 };
    ui.add_space(2.0);
    let top = ui.cursor().top();
    ui.horizontal(|ui| {
        ui.set_width(width);
        ui.add_space(left_pad);
        let desc_w = (width - left_pad - 340.0).max(120.0);
        ui.vertical(|ui| {
            ui.set_width(desc_w);
            ui.add_space(12.0);
            let c = if enabled { TEXT } else { TEXT3 };
            ui.label(egui::RichText::new(title).font(font(13.5, W::Semi)).color(c));
            if !desc.is_empty() {
                ui.add_space(1.0);
                ui.label(egui::RichText::new(desc).font(font(12.0, W::Regular)).color(TEXT3));
            }
            ui.add_space(12.0);
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if !enabled {
                ui.disable();
            }
            right(ui)
        });
    });
    let bottom = ui.cursor().top();
    if sub {
        let x = ui.min_rect().left() + 6.0;
        ui.painter().line_segment([Pos2::new(x, top + 6.0), Pos2::new(x, bottom - 6.0)], Stroke::new(2.0_f32, alpha(ACCENT, 0.3)));
    }
}

static ICONS: std::sync::Mutex<Vec<(String, Option<TextureHandle>, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());

pub fn reset_icons() {
    ICONS.lock().unwrap().retain(|e| e.1.is_some());
}

fn game_icon(ui: &Ui, id: &str) -> Option<TextureHandle> {
    let mut icons = ICONS.lock().unwrap();
    if let Some(e) = icons.iter().find(|e| e.0 == id) {
        if e.1.is_some() || e.2.elapsed().as_secs() < 30 {
            return e.1.clone();
        }
    }
    let tex = crate::game_icons::load(id).map(|px| {
        let n = crate::game_icons::SIZE;
        let img = egui::ColorImage::from_rgba_unmultiplied([n, n], &px);
        ui.ctx().load_texture(format!("game-icon-{id}"), img, egui::TextureOptions::LINEAR)
    });
    icons.retain(|e| e.0 != id);
    icons.push((id.to_string(), tex.clone(), std::time::Instant::now()));
    tex
}

pub fn game_badge(ui: &Ui, rect: Rect, g: &crate::games::Game, size: f32) {
    match game_icon(ui, g.id) {
        Some(t) => {
            let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
            ui.painter().add(Shape::Rect(RectShape::filled(rect, cr(rect.width() * 0.22), Color32::WHITE).with_texture(t.id(), uv)));
        }
        None => badge(ui, rect, g.mark, hex(g.c), size),
    }
}

pub fn badge(ui: &Ui, rect: Rect, mark: &str, c: Color32, size: f32) {
    let p = ui.painter();
    glow(p, rect.expand(2.0), rect.width() * 0.32, alpha(c, 0.35), 8.0);
    let mut mesh = egui::Mesh::default();
    let dark = mix(c, Color32::BLACK, 0.55);
    mesh.colored_vertex(rect.left_top(), c);
    mesh.colored_vertex(rect.right_top(), mix(c, dark, 0.5));
    mesh.colored_vertex(rect.right_bottom(), dark);
    mesh.colored_vertex(rect.left_bottom(), mix(c, dark, 0.5));
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.rect_filled(rect, cr(rect.width() * 0.3), mix(c, dark, 0.45));
    p.add(Shape::Rect(RectShape::filled(rect.shrink(rect.width() * 0.18), cr(rect.width() * 0.2), alpha(c, 0.35)).with_blur_width(rect.width() * 0.4)));
    p.text(rect.center(), Align2::CENTER_CENTER, mark, font(size, W::Black), Color32::WHITE);
}

pub fn meter(ui: &Ui, rect: Rect, level: f32, off: bool) {
    let p = ui.painter();
    p.rect_filled(rect, cr(3.0), white(0.06));
    if off {
        return;
    }
    let w = rect.width() * level.clamp(0.0, 1.0);
    if w > 0.5 {
        let mut mesh = egui::Mesh::default();
        let r = Rect::from_min_size(rect.min, Vec2::new(w, rect.height()));
        let c1 = mix(GREEN, Color32::from_rgb(255, 200, 60), (level * 1.2).min(1.0));
        let c2 = if level > 0.85 { REC } else { c1 };
        mesh.colored_vertex(r.left_top(), GREEN);
        mesh.colored_vertex(r.right_top(), c2);
        mesh.colored_vertex(r.right_bottom(), c2);
        mesh.colored_vertex(r.left_bottom(), GREEN);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        p.add(Shape::mesh(mesh));
    }
}
