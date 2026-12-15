use super::style::*;
use super::*;
use eframe::egui::{CornerRadius, Shape};
use chrono::{Datelike, Local, TimeZone};
use eframe::egui::{Align, Layout, RichText, Ui};

pub fn fmt_dur(s: f64) -> String {
    let s = s.max(0.0).round() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

fn num(n: f64, d: usize) -> String {
    format!("{n:.d$}").replace('.', ",")
}

pub fn fmt_size(b: u64) -> String {
    let b = b as f64;
    if b >= 1024f64.powi(3) {
        format!("{} GB", num(b / 1024f64.powi(3), 2))
    } else if b >= 1024f64.powi(2) {
        format!("{} MB", num(b / 1024f64.powi(2), 0))
    } else {
        format!("{} KB", num(b / 1024.0, 0))
    }
}

fn local(ts: u64) -> chrono::DateTime<Local> {
    Local.timestamp_opt(ts as i64, 0).single().unwrap_or_else(Local::now)
}

pub fn day_label(ts: u64) -> &'static str {
    let d = local(ts).date_naive();
    let today = Local::now().date_naive();
    let diff = (today - d).num_days();
    match diff {
        i64::MIN..=0 => "Heute",
        1 => "Gestern",
        2..=6 => "Diese Woche",
        _ => "Älter",
    }
}

pub fn when_text(ts: u64) -> String {
    let l = day_label(ts);
    let t = local(ts);
    if l == "Heute" || l == "Gestern" {
        format!("{l}, {}", t.format("%H:%M"))
    } else {
        t.format("%d.%m., %H:%M").to_string()
    }
}

pub const QUALITY: [(u32, &str); 3] = [(20, "Klein"), (17, "Hoch"), (15, "Verlustfrei")];

pub fn quality_name(q: u32) -> String {
    QUALITY.iter().find(|(v, _)| *v == q).map(|(_, n)| n.to_string()).unwrap_or_else(|| format!("Stufe {q}"))
}

fn rt(s: impl Into<String>, size: f32, w: W, c: Color32) -> RichText {
    RichText::new(s).font(font(size, w)).color(c)
}

fn view_head(app: &mut App, ui: &mut Ui, title: &str, sub: &str, right: impl FnOnce(&mut App, &mut Ui)) {
    let w = ui.available_width();
    ui.horizontal(|ui| {
        ui.set_width(w);
        ui.vertical(|ui| {
            let pos = ui.cursor().min;
            let r = heading(ui, pos, title, 28.0);
            ui.allocate_rect(r, Sense::hover());
            ui.add_space(-2.0);
            ui.label(rt(sub, 13.5, W::Regular, TEXT3));
        });
        ui.with_layout(Layout::right_to_left(Align::Max), |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            right(app, ui)
        });
    });
    ui.add_space(22.0);
}

pub fn art(ui: &Ui, rect: Rect, game: &Game, radius: f32, big: bool) {
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let (c, c2) = (hex(game.c), hex(game.c2));
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), Color32::from_rgb(25, 25, 39));
    mesh.colored_vertex(rect.right_top(), Color32::from_rgb(18, 18, 28));
    mesh.colored_vertex(rect.right_bottom(), Color32::from_rgb(10, 10, 18));
    mesh.colored_vertex(rect.left_bottom(), Color32::from_rgb(16, 16, 26));
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.rect_filled(rect, cr(radius), Color32::from_rgb(14, 14, 22));
    p.add(Shape::mesh(mesh));
    let s = rect.size();
    glow(&p, Rect::from_center_size(rect.right_top() + Vec2::new(-s.x * 0.15, s.y * 0.05), s * Vec2::new(1.1, 0.9)), s.y * 0.45, alpha(c, 0.55), s.y * 0.6);
    glow(&p, Rect::from_center_size(rect.left_bottom(), s * Vec2::new(0.9, 0.9)), s.y * 0.45, alpha(c2, 0.45), s.y * 0.6);
    let fs = if big { s.y * 0.62 } else { s.y * 0.58 };
    p.text(rect.right_bottom() + Vec2::new(-s.x * 0.04, s.y * 0.1), Align2::RIGHT_BOTTOM, game.mark, font(fs, W::Black), white(0.06));
    p.rect_stroke(rect, cr(radius), Stroke::new(1.0_f32, white(0.04)), StrokeKind::Inside);
}

fn thumb_image(app: &mut App, ui: &Ui, rect: Rect, c: &LocalClip, radius: f32) {
    if let Some(t) = c.thumb.as_ref() {
        if let Some(tex) = app.thumbs.get(ui.ctx(), std::path::Path::new(t)) {
            let ts = tex.size_vec2();
            let (ra, ta) = (rect.width() / rect.height(), ts.x / ts.y);
            let uv = if ta > ra {
                let w = ra / ta;
                Rect::from_min_max(Pos2::new((1.0 - w) / 2.0, 0.0), Pos2::new((1.0 + w) / 2.0, 1.0))
            } else {
                let h = ta / ra;
                Rect::from_min_max(Pos2::new(0.0, (1.0 - h) / 2.0), Pos2::new(1.0, (1.0 + h) / 2.0))
            };
            ui.painter().add(Shape::Rect(egui::epaint::RectShape::filled(rect, cr(radius), Color32::WHITE).with_texture(tex.id(), uv)));
        }
    }
}

fn visible(app: &App) -> Vec<usize> {
    let q = app.search.to_lowercase();
    let mut v: Vec<usize> = (0..app.clips.len())
        .filter(|&i| {
            let c = &app.clips[i];
            match &app.filter {
                Filter::Fav if !c.fav => return false,
                Filter::Game(g) if &c.game_id != g => return false,
                _ => {}
            }
            if !q.is_empty() {
                let g = if c.game.is_empty() { app.game_of(&c.game_id).name.to_string() } else { c.game.clone() };
                if !format!("{} {}", c.title, g).to_lowercase().contains(&q) {
                    return false;
                }
            }
            true
        })
        .collect();
    let cl = &app.clips;
    match app.sort {
        Sort::New => v.sort_by(|&a, &b| cl[b].created.cmp(&cl[a].created)),
        Sort::Old => v.sort_by(|&a, &b| cl[a].created.cmp(&cl[b].created)),
        Sort::Size => v.sort_by(|&a, &b| cl[b].size.cmp(&cl[a].size)),
        Sort::Dur => v.sort_by(|&a, &b| cl[b].duration.partial_cmp(&cl[a].duration).unwrap_or(std::cmp::Ordering::Equal)),
        Sort::Game => v.sort_by(|&a, &b| cl[a].game.to_lowercase().cmp(&cl[b].game.to_lowercase()).then(cl[b].created.cmp(&cl[a].created))),
    }
    v
}

pub fn select_all_visible(app: &mut App) {
    let vis: Vec<String> = visible(app).into_iter().map(|i| app.clips[i].path.clone()).collect();
    let all = !vis.is_empty() && vis.iter().all(|p| app.selected.contains(p));
    for p in vis {
        if all {
            app.selected.remove(&p);
        } else {
            app.selected.insert(p);
        }
    }
}

pub fn ask_delete_selected(app: &mut App) {
    let sel: Vec<&LocalClip> = app.clips.iter().filter(|c| app.selected.contains(&c.path)).collect();
    if sel.is_empty() {
        return;
    }
    let size: u64 = sel.iter().map(|c| c.size).sum();
    let text = if sel.len() == 1 { format!("„{}“ wirklich löschen? Die Datei wird entfernt.", sel[0].title) } else { format!("{} Clips ({}) wirklich löschen? Die Dateien werden entfernt.", sel.len(), fmt_size(size)) };
    let paths = sel.iter().map(|c| c.path.clone()).collect();
    app.confirm = Some(Confirm { text, action: ConfirmAction::DeleteSelected(paths) });
}

fn search_box(app: &mut App, ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(260.0, 38.0), Sense::hover());
    let id = egui::Id::new("search");
    let focused = ui.memory(|m| m.has_focus(id));
    let p = ui.painter();
    if focused {
        p.rect_filled(rect.expand(4.0), cr(14.0), alpha(ACCENT, 0.15));
    }
    p.rect(rect, cr(10.0), white(if focused { 0.06 } else { 0.04 }), Stroke::new(1.0_f32, if focused { alpha(ACCENT, 0.6) } else { line2() }), StrokeKind::Inside);
    icon_at(ui, "search", Pos2::new(rect.left() + 20.0, rect.center().y), 16.0, TEXT3);
    let kw = keycaps_width(ui, "Ctrl+K", false);
    keycaps(ui, Pos2::new(rect.right() - 8.0 - kw, rect.center().y), "Ctrl+K", false, false);
    let er = Rect::from_min_max(Pos2::new(rect.left() + 34.0, rect.top() + 9.0), Pos2::new(rect.right() - kw - 14.0, rect.bottom() - 9.0));
    let resp = ui.put(
        er,
        egui::TextEdit::singleline(&mut app.search).id(id).frame(false).hint_text(rt("Clips durchsuchen …", 13.0, W::Regular, TEXT3)).font(font(13.0, W::Regular)).text_color(TEXT).margin(Vec2::ZERO),
    );
    if app.focus_search {
        app.focus_search = false;
        resp.request_focus();
    }
}

pub fn clips(app: &mut App, ui: &mut Ui) {
    let total: u64 = app.clips.iter().map(|c| c.size).sum();
    let sub = format!("{} Clips · {} lokal", app.clips.len(), fmt_size(total));
    let hk = app.settings.hotkey_clip.clone();
    view_head(app, ui, "Deine Clips", &sub, |app, ui| {
        let b = ButtonSpec::new("Clip speichern").icon("dot").kind(Btn::Primary).keycap(if hk.is_empty() { "–" } else { &hk });
        if button(ui, b, &app.grad).clicked() {
            core().trigger_save();
        }
        if button(ui, ButtonSpec::new("Video teilen").icon("upload"), &app.grad).clicked() {
            app.pick_file(Pick::Upload);
        }
        search_box(app, ui);
    });

    featured(app, ui);
    if app.clips.is_empty() {
        return;
    }
    ui.add_space(22.0);

    let w = ui.available_width();
    ui.horizontal(|ui| {
        ui.set_width(w);
        ui.spacing_mut().item_spacing.x = 8.0;
        let mut games: Vec<String> = Vec::new();
        for c in &app.clips {
            if !c.game_id.is_empty() && !games.contains(&c.game_id) {
                games.push(c.game_id.clone());
            }
        }
        let mut chips: Vec<(Filter, String, Option<Color32>)> = vec![(Filter::All, "Alle".into(), None), (Filter::Fav, "★ Favoriten".into(), None)];
        for g in games {
            let gg = app.game_of(&g);
            chips.push((Filter::Game(g), gg.name.to_string(), Some(hex(gg.c))));
        }
        for (f, label, col) in chips {
            let on = app.filter == f;
            let fo = font(12.5, W::Semi);
            let tw = text_w(ui, &label, &fo) + if col.is_some() { 30.0 } else { 26.0 };
            let (r, resp) = ui.allocate_exact_size(Vec2::new(tw, 32.0), Sense::click());
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            let p = ui.painter();
            if on {
                p.rect_filled(r, cr(16.0), Color32::WHITE);
            } else {
                p.rect(r, cr(16.0), white(if resp.hovered() { 0.08 } else { 0.04 }), Stroke::new(1.0_f32, line2()), StrokeKind::Inside);
            }
            let mut x = r.left() + 13.0;
            if let Some(c) = col {
                p.circle_filled(Pos2::new(x + 3.0, r.center().y), 4.0, c);
                x += 13.0;
            }
            p.text(Pos2::new(x, r.center().y), Align2::LEFT_CENTER, label, fo, if on { Color32::from_rgb(10, 10, 18) } else { TEXT2 });
            if resp.clicked() {
                app.filter = f;
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let b = ButtonSpec::new("Auswählen").icon("check-box").small();
            let r = button(ui, b, &app.grad);
            if app.selecting {
                ui.painter().rect_stroke(r.rect, cr(10.0), Stroke::new(1.0_f32, alpha(ACCENT, 0.6)), StrokeKind::Inside);
            }
            if r.clicked() {
                app.selecting = !app.selecting;
                if !app.selecting {
                    app.selected.clear();
                }
            }
            let labels = [(Sort::New, "Neueste zuerst"), (Sort::Old, "Älteste zuerst"), (Sort::Size, "Größte zuerst"), (Sort::Dur, "Längste zuerst"), (Sort::Game, "Nach Spiel")];
            let cur = labels.iter().find(|l| l.0 == app.sort).map(|l| l.1).unwrap_or("");
            egui::ComboBox::from_id_salt("sort").selected_text(rt(cur, 12.5, W::Semi, TEXT)).width(150.0).show_ui(ui, |ui| {
                for (s, l) in labels {
                    ui.selectable_value(&mut app.sort, s, l);
                }
            });
        });
    });
    ui.add_space(14.0);

    if app.selecting {
        let w = ui.available_width();
        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 52.0), Sense::hover());
        card(ui.painter(), r, 14.0);
        let sel: Vec<&LocalClip> = app.clips.iter().filter(|c| app.selected.contains(&c.path)).collect();
        let txt = if sel.is_empty() { "Klick Clips an, um sie auszuwählen".to_string() } else { format!("{} ausgewählt · {}", sel.len(), fmt_size(sel.iter().map(|c| c.size).sum())) };
        let n = sel.len();
        ui.painter().text(Pos2::new(r.left() + 18.0, r.center().y), Align2::LEFT_CENTER, txt, font(13.0, W::Semi), TEXT);
        let mut x = r.right() - 10.0;
        let mut btn = |app: &mut App, ui: &mut Ui, b: ButtonSpec| -> bool {
            let bw = button_width(ui, &b);
            x -= bw;
            let br = Rect::from_min_size(Pos2::new(x, r.center().y - 16.0), Vec2::new(bw, 32.0));
            x -= 8.0;
            let resp = ui.interact(br, ui.id().with(("selbar", b.label)), if b.enabled { Sense::click() } else { Sense::hover() });
            paint_button(ui, br, &resp, &b, &app.grad);
            resp.clicked()
        };
        if btn(app, ui, ButtonSpec::new("Fertig").kind(Btn::Ghost).small()) {
            app.selecting = false;
            app.selected.clear();
        }
        if btn(app, ui, ButtonSpec::new("Löschen").icon("trash").kind(Btn::DangerSolid).small().enabled(n > 0)) {
            ask_delete_selected(app);
        }
        if btn(app, ui, ButtonSpec::new("Alle sichtbaren").kind(Btn::Ghost).small()) {
            select_all_visible(app);
        }
        ui.add_space(14.0);
    }

    let list = visible(app);
    if list.is_empty() {
        empty_box(ui, "Keine Clips gefunden", "Versuch einen anderen Filter oder Suchbegriff.");
        return;
    }
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    if matches!(app.sort, Sort::New | Sort::Old) {
        for i in list {
            let l = day_label(app.clips[i].created).to_string();
            match groups.iter_mut().find(|g| g.0 == l) {
                Some(g) => g.1.push(i),
                None => groups.push((l, vec![i])),
            }
        }
    } else {
        let t = match app.sort {
            Sort::Size => "Nach Größe",
            Sort::Dur => "Nach Länge",
            _ => "Nach Spiel",
        };
        groups.push((t.into(), list));
    }
    for (title, idx) in groups {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(rt(&title, 14.0, W::Bold, TEXT));
            ui.label(rt(idx.len().to_string(), 13.0, W::Semi, TEXT3));
        });
        ui.add_space(10.0);
        grid(app, ui, &idx);
        ui.add_space(18.0);
    }
}

fn empty_box(ui: &mut Ui, title: &str, sub: &str) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 120.0), Sense::hover());
    let p = ui.painter();
    p.rect(r, cr(14.0), white(0.02), Stroke::new(1.0_f32, line()), StrokeKind::Inside);
    p.text(r.center() - Vec2::new(0.0, 11.0), Align2::CENTER_CENTER, title, font(14.0, W::Bold), TEXT);
    p.text(r.center() + Vec2::new(0.0, 12.0), Align2::CENTER_CENTER, sub, font(12.5, W::Regular), TEXT3);
}

fn featured(app: &mut App, ui: &mut Ui) {
    let w = ui.available_width();
    if app.clips.is_empty() {
        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 200.0), Sense::hover());
        let p = ui.painter();
        p.rect(r, cr(18.0), white(0.02), Stroke::new(1.0_f32, line2()), StrokeKind::Inside);
        p.text(r.center() - Vec2::new(0.0, 22.0), Align2::CENTER_CENTER, "Noch keine Clips", font(17.0, W::Bold), TEXT);
        let hk = if app.settings.hotkey_clip.is_empty() { "F8".to_string() } else { app.settings.hotkey_clip.clone() };
        let t1 = "Starte ein Spiel und drück ";
        let t2 = format!(" – die letzten {} Sekunden landen hier.", app.settings.clip_seconds);
        let f = font(13.5, W::Regular);
        let (w1, w2, kw) = (text_w(ui, t1, &f), text_w(ui, &t2, &f), keycaps_width(ui, &hk, true));
        let x0 = r.center().x - (w1 + w2 + kw + 12.0) / 2.0;
        let y = r.center().y + 14.0;
        p.text(Pos2::new(x0, y), Align2::LEFT_CENTER, t1, f.clone(), TEXT2);
        keycaps(ui, Pos2::new(x0 + w1 + 6.0, y), &hk, true, false);
        ui.painter().text(Pos2::new(x0 + w1 + kw + 12.0, y), Align2::LEFT_CENTER, t2, f, TEXT2);
        return;
    }
    let h = 250.0;
    let (row, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    let side_w = 300.0f32.min(w * 0.3);
    let main = Rect::from_min_max(row.min, Pos2::new(row.right() - side_w - 16.0, row.bottom()));
    let i = app.clips.iter().position(|c| c.fav).unwrap_or(0);
    let c = app.clips[i].clone();
    let g = app.game_of(&c.game_id);
    let resp = ui.interact(main, ui.id().with("feat"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let gc = hex(g.c);
    glow(ui.painter(), main.translate(Vec2::new(0.0, 14.0)).shrink(20.0), 18.0, alpha(gc, if resp.hovered() { 0.24 } else { 0.14 }), 40.0);
    art(ui, main, &g, 18.0, true);
    thumb_image(app, ui, main, &c, 18.0);
    let p = ui.painter();
    let mut mesh = egui::Mesh::default();
    let dark = Color32::from_rgba_unmultiplied(7, 7, 12, 235);
    let clear = Color32::from_rgba_unmultiplied(7, 7, 12, 0);
    mesh.colored_vertex(main.left_top(), Color32::from_rgba_unmultiplied(7, 7, 12, 140));
    mesh.colored_vertex(main.right_top(), clear);
    mesh.colored_vertex(main.right_bottom(), Color32::from_rgba_unmultiplied(7, 7, 12, 90));
    mesh.colored_vertex(main.left_bottom(), dark);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.add(Shape::mesh(mesh));
    p.rect_stroke(main, cr(18.0), Stroke::new(1.0_f32, if resp.hovered() { alpha(gc, 0.5) } else { line2() }), StrokeKind::Inside);
    let x = main.left() + 26.0;
    let mut y = main.bottom() - 136.0;
    icon_at(ui, "star-fill", Pos2::new(x + 6.0, y), 13.0, Color32::from_rgb(255, 200, 80));
    p.text(Pos2::new(x + 18.0, y), Align2::LEFT_CENTER, if c.fav { "FAVORIT" } else { "NEUESTER CLIP" }, font(11.0, W::Black), Color32::from_rgb(255, 200, 80));
    y += 26.0;
    let tf = font(24.0, W::Black);
    p.text(Pos2::new(x, y), Align2::LEFT_CENTER, ellipsize(ui, &c.title, &tf, main.width() - 60.0), tf, Color32::WHITE);
    y += 28.0;
    game_badge(ui, Rect::from_center_size(Pos2::new(x + 9.0, y), Vec2::splat(18.0)), &g, 7.5);
    let gname = if c.game.is_empty() { g.name.to_string() } else { c.game.clone() };
    p.text(Pos2::new(x + 26.0, y), Align2::LEFT_CENTER, format!("{gname} · {} · {}", fmt_dur(c.duration), when_text(c.created)), font(12.5, W::Regular), TEXT2);
    y += 22.0;
    let b1 = ButtonSpec::new("Abspielen").icon("play").kind(Btn::White);
    let b1w = button_width(ui, &b1);
    let r1 = Rect::from_min_size(Pos2::new(x, y), Vec2::new(b1w, 38.0));
    let resp1 = ui.interact(r1, ui.id().with("featplay"), Sense::click());
    paint_button(ui, r1, &resp1, &b1, &app.grad);
    let b2 = ButtonSpec::new("Link erstellen").icon("link");
    let r2 = Rect::from_min_size(Pos2::new(r1.right() + 10.0, y), Vec2::new(button_width(ui, &b2), 38.0));
    let resp2 = ui.interact(r2, ui.id().with("featshare"), Sense::click());
    paint_button(ui, r2, &resp2, &ButtonSpec { kind: Btn::Normal, ..b2 }, &app.grad);
    if resp2.clicked() {
        app.open_share(c.title.clone(), gname, c.game_id.clone(), Some(c.path.clone()), c.thumb.clone());
    } else if resp.clicked() || resp1.clicked() {
        let ctx = ui.ctx().clone();
        app.open_clip(c, &ctx);
    }

    let side = Rect::from_min_max(Pos2::new(row.right() - side_w, row.top()), row.max);
    let half = (side.height() - 14.0) / 2.0;
    let m1 = Rect::from_min_size(side.min, Vec2::new(side.width(), half));
    let m2 = Rect::from_min_size(Pos2::new(side.left(), m1.bottom() + 14.0), Vec2::new(side.width(), half));
    card(ui.painter(), m1, 16.0);
    let p = ui.painter();
    p.text(m1.left_top() + Vec2::new(18.0, 22.0), Align2::LEFT_CENTER, "LETZTE 7 TAGE", font(10.5, W::Bold), TEXT3);
    let now = Local::now();
    let today = now.date_naive();
    let week = app.clips.iter().filter(|c| (now.timestamp() - c.created as i64) < 7 * 86400).count();
    let vx = p.text(m1.left_top() + Vec2::new(18.0, 56.0), Align2::LEFT_CENTER, week.to_string(), font(30.0, W::Black), TEXT).right();
    p.text(Pos2::new(vx + 6.0, m1.top() + 62.0), Align2::LEFT_CENTER, "Clips", font(12.0, W::Semi), TEXT3);
    let days: Vec<usize> = (0..7).rev().map(|k| {
        let d = today - chrono::Duration::days(k);
        app.clips.iter().filter(|c| local(c.created).date_naive() == d).count()
    }).collect();
    let _ = today.weekday();
    let max = (*days.iter().max().unwrap_or(&1)).max(1) as f32;
    let bars = Rect::from_min_max(Pos2::new(m1.left() + 18.0, m1.bottom() - 48.0), Pos2::new(m1.right() - 18.0, m1.bottom() - 16.0));
    let bw = (bars.width() - 6.0 * 6.0) / 7.0;
    for (k, n) in days.iter().enumerate() {
        let hgt = (bars.height() * (*n as f32 / max)).max(bars.height() * 0.1);
        let r = Rect::from_min_max(Pos2::new(bars.left() + k as f32 * (bw + 6.0), bars.bottom() - hgt), Pos2::new(bars.left() + k as f32 * (bw + 6.0) + bw, bars.bottom()));
        if *n > 0 {
            grad_rect(p, r, 4.0, &app.grad, Color32::WHITE);
        } else {
            p.rect_filled(r, cr(3.0), white(0.08));
        }
    }
    let resp = ui.interact(m2, ui.id().with("featcloud"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    card(ui.painter(), m2, 16.0);
    let p = ui.painter();
    p.text(m2.left_top() + Vec2::new(18.0, 22.0), Align2::LEFT_CENTER, "CLOUD-SPEICHER", font(10.5, W::Bold), TEXT3);
    let (pct, used, sub) = match &app.account {
        Some(a) => ((a.used as f64 / a.quota.max(1) as f64 * 100.0).min(100.0) as f32, fmt_size(a.used), format!("von {}", fmt_size(a.quota))),
        None => (0.0, "–".into(), "Nicht verbunden".into()),
    };
    p.text(m2.left_top() + Vec2::new(18.0, 56.0), Align2::LEFT_CENTER, used, font(22.0, W::Black), TEXT);
    p.text(m2.left_bottom() + Vec2::new(18.0, -22.0), Align2::LEFT_CENTER, sub, font(12.0, W::Regular), TEXT3);
    ring(ui, Pos2::new(m2.right() - 50.0, m2.center().y + 4.0), 30.0, pct, &if app.account.is_some() { format!("{}%", pct.round()) } else { "–".into() }, Color32::from_rgb(18, 18, 29));
    if resp.clicked() {
        app.show(View::Shared);
    }
}

fn grid(app: &mut App, ui: &mut Ui, idx: &[usize]) {
    let w = ui.available_width();
    let gap = 16.0;
    let cols = ((w + gap) / (230.0 + gap)).floor().max(1.0) as usize;
    let cw = (w - gap * (cols - 1) as f32) / cols as f32;
    let th = cw * 9.0 / 16.0;
    let ch = th + 58.0;
    for row in idx.chunks(cols) {
        let (rr, _) = ui.allocate_exact_size(Vec2::new(w, ch), Sense::hover());
        for (k, &i) in row.iter().enumerate() {
            let r = Rect::from_min_size(Pos2::new(rr.left() + k as f32 * (cw + gap), rr.top()), Vec2::new(cw, ch));
            if ui.is_rect_visible(r) {
                clip_card(app, ui, r, th, i);
            }
        }
        ui.add_space(gap - ui.spacing().item_spacing.y);
    }
}

fn clip_card(app: &mut App, ui: &mut Ui, r: Rect, th: f32, i: usize) {
    let c = app.clips[i].clone();
    let g = app.game_of(&c.game_id);
    let gc = hex(g.c);
    let sel = app.selected.contains(&c.path);
    let thumb = Rect::from_min_size(r.min, Vec2::new(r.width(), th));
    let resp = ui.interact(r, ui.id().with(("card", &c.path)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = resp.hovered();
    if hover || sel {
        glow(ui.painter(), thumb.translate(Vec2::new(0.0, 8.0)).shrink(10.0), 12.0, alpha(if sel { ACCENT } else { gc }, 0.35), 24.0);
    }
    art(ui, thumb, &g, 12.0, false);
    thumb_image(app, ui, thumb, &c, 12.0);
    let p = ui.painter();
    p.rect_stroke(thumb, cr(12.0), Stroke::new(if sel { 2.0 } else { 1.0_f32 }, if sel { ACCENT } else if hover { alpha(gc, 0.6) } else { line() }), StrokeKind::Inside);
    let gname = if c.game.is_empty() { g.name.to_string() } else { c.game.clone() };
    let tf = font(11.0, W::Bold);
    let tw = text_w(ui, &gname, &tf) + 34.0;
    let tag = Rect::from_min_size(thumb.min + Vec2::new(8.0, 8.0), Vec2::new(tw, 24.0));
    p.rect_filled(tag, cr(8.0), Color32::from_black_alpha(150));
    game_badge(ui, Rect::from_center_size(Pos2::new(tag.left() + 13.0, tag.center().y), Vec2::splat(16.0)), &g, 6.5);
    ui.painter().text(Pos2::new(tag.left() + 26.0, tag.center().y), Align2::LEFT_CENTER, &gname, tf, Color32::WHITE);
    let d = fmt_dur(c.duration);
    let df = font(11.0, W::Bold);
    let dw = text_w(ui, &d, &df) + 12.0;
    let dr = Rect::from_min_size(thumb.right_bottom() - Vec2::new(dw + 8.0, 28.0), Vec2::new(dw, 20.0));
    ui.painter().rect_filled(dr, cr(6.0), Color32::from_black_alpha(160));
    ui.painter().text(dr.center(), Align2::CENTER_CENTER, d, df, Color32::WHITE);
    // temp clip badge with time left
    if c.expires > 0 {
        let t = format!("TEMP · {}", temp_left(c.expires));
        let tf2 = font(10.5, W::Black);
        let tw2 = text_w(ui, &t, &tf2) + 26.0;
        let tr = Rect::from_min_size(Pos2::new(thumb.left() + 8.0, thumb.bottom() - 28.0), Vec2::new(tw2, 20.0));
        ui.painter().rect_filled(tr, cr(6.0), alpha(Color32::from_rgb(255, 150, 60), 0.92));
        icon_at(ui, "clock", Pos2::new(tr.left() + 11.0, tr.center().y), 11.0, Color32::BLACK);
        ui.painter().text(Pos2::new(tr.left() + 19.0, tr.center().y), Align2::LEFT_CENTER, t, tf2, Color32::BLACK);
    }
    if hover && !app.selecting {
        let pc = thumb.center();
        ui.painter().circle_filled(pc, 22.0, white(0.18));
        icon_at(ui, "play", pc + Vec2::new(1.5, 0.0), 20.0, Color32::WHITE);
    }
    let fr = Rect::from_min_size(Pos2::new(thumb.right() - 34.0, thumb.top() + 8.0), Vec2::splat(26.0));
    let mut consumed = false;
    if app.selecting {
        let p = ui.painter();
        if sel {
            grad_rect(p, fr, 7.0, &app.grad, Color32::WHITE);
            icon_at(ui, "check", fr.center(), 16.0, Color32::WHITE);
        } else {
            p.rect(fr, cr(7.0), Color32::from_black_alpha(120), Stroke::new(1.5_f32, white(0.6)), StrokeKind::Inside);
        }
    } else if hover || c.fav {
        let fresp = ui.interact(fr, ui.id().with(("fav", &c.path)), Sense::click()).on_hover_text("Favorit");
        let p = ui.painter();
        p.rect_filled(fr, cr(7.0), if c.fav { alpha(Color32::from_rgb(255, 200, 80), 0.25) } else { Color32::from_black_alpha(140) });
        icon_at(ui, if c.fav { "star-fill" } else { "star" }, fr.center(), 15.0, if c.fav { Color32::from_rgb(255, 200, 80) } else { Color32::WHITE });
        if fresp.clicked() {
            consumed = true;
            toggle_fav(app, &c.path, !c.fav);
        }
    }
    let info_y = thumb.bottom() + 12.0;
    let tf = font(13.5, W::Semi);
    let share_w = if app.selecting { 0.0 } else { 34.0 };
    ui.painter().text(Pos2::new(r.left() + 2.0, info_y + 7.0), Align2::LEFT_CENTER, ellipsize(ui, &c.title, &tf, r.width() - share_w - 6.0), tf, TEXT);
    ui.painter().text(Pos2::new(r.left() + 2.0, info_y + 27.0), Align2::LEFT_CENTER, format!("{} · {}", when_text(c.created), fmt_size(c.size)), font(11.5, W::Regular), TEXT3);
    if !app.selecting {
        let sr = Rect::from_min_size(Pos2::new(r.right() - 30.0, info_y + 2.0), Vec2::splat(30.0));
        let sresp = ui.interact(sr, ui.id().with(("share", &c.path)), Sense::click()).on_hover_text("Link erstellen");
        if sresp.hovered() {
            ui.painter().rect_filled(sr, cr(8.0), white(0.08));
        }
        icon_at(ui, "link", sr.center(), 16.0, if sresp.hovered() { TEXT } else { TEXT3 });
        if sresp.clicked() {
            consumed = true;
            app.open_share(c.title.clone(), gname.clone(), c.game_id.clone(), Some(c.path.clone()), c.thumb.clone());
        }
    }
    if resp.secondary_clicked() && !app.selecting {
        let at = resp.interact_pointer_pos().unwrap_or(r.center());
        app.clip_menu = Some((c.path.clone(), at));
    }
    if resp.clicked() && !consumed {
        if app.selecting {
            if sel {
                app.selected.remove(&c.path);
            } else {
                app.selected.insert(c.path.clone());
            }
        } else {
            let ctx = ui.ctx().clone();
            app.open_clip(c, &ctx);
        }
    }
}

pub fn clip_menu(app: &mut App, ctx: &egui::Context) {
    let Some((path, at)) = app.clip_menu.clone() else { return };
    let Some(c) = app.clips.iter().find(|c| c.path == path).cloned() else {
        app.clip_menu = None;
        return;
    };
    let mut items: Vec<(&str, &str, bool, u8)> = vec![
        ("Abspielen", "play", false, 0),
        ("Umbenennen", "pencil", false, 1),
        ("Link erstellen", "link", false, 2),
        (if c.fav { "Kein Favorit mehr" } else { "Favorit" }, if c.fav { "star-fill" } else { "star" }, false, 3),
        ("Im Ordner zeigen", "folder", false, 4),
        ("Löschen", "trash", true, 9),
    ];
    if c.expires > 0 {
        items.insert(1, ("Behalten (nicht löschen)", "check", false, 5));
    }
    let (w, row, pad) = (210.0, 36.0, 6.0);
    let h = pad * 2.0 + row * items.len() as f32 + 9.0;
    let screen = ctx.screen_rect();
    let x = at.x.min(screen.right() - w - 8.0).max(screen.left() + 8.0);
    let y = if at.y + h > screen.bottom() - 8.0 { (at.y - h).max(screen.top() + 8.0) } else { at.y };
    let menu = Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h));
    let mut picked: Option<usize> = None;
    let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    egui::Area::new(egui::Id::new("clip-menu")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        ui.set_clip_rect(screen);
        let bd = ui.allocate_rect(screen, Sense::click());
        if (bd.clicked() || bd.secondary_clicked()) && !bd.interact_pointer_pos().map(|p| menu.contains(p)).unwrap_or(false) {
            close = true;
        }
        let p = ui.painter();
        glow(p, menu.translate(Vec2::new(0.0, 10.0)), 14.0, Color32::from_black_alpha(150), 26.0);
        p.rect(menu, cr(14.0), Color32::from_rgb(22, 21, 36), Stroke::new(1.0_f32, line2()), StrokeKind::Inside);
        ui.interact(menu, egui::Id::new("clip-menu-bg"), Sense::click());
        let mut y = menu.top() + pad;
        for (i, (label, ic, danger, act)) in items.iter().enumerate() {
            if *danger {
                ui.painter().hline(menu.left() + 12.0..=menu.right() - 12.0, y + 4.0, Stroke::new(1.0_f32, line()));
                y += 9.0;
            }
            let ir = Rect::from_min_size(Pos2::new(menu.left() + pad, y), Vec2::new(w - pad * 2.0, row));
            let resp = ui.interact(ir, egui::Id::new(("clip-menu-item", i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            let col = if *danger { DANGER } else if resp.hovered() { TEXT } else { TEXT2 };
            if resp.hovered() {
                ui.painter().rect_filled(ir, cr(9.0), if *danger { alpha(REC, 0.14) } else { white(0.07) });
            }
            icon_at(ui, ic, Pos2::new(ir.left() + 20.0, ir.center().y), 16.0, col);
            ui.painter().text(Pos2::new(ir.left() + 40.0, ir.center().y), Align2::LEFT_CENTER, *label, font(13.0, W::Semi), col);
            if resp.clicked() {
                picked = Some(*act as usize);
            }
            let _ = i;
            y += row;
        }
    });
    if let Some(i) = picked {
        app.clip_menu = None;
        let gname = if c.game.is_empty() { app.game_of(&c.game_id).name.to_string() } else { c.game.clone() };
        match i {
            0 => app.open_clip(c, ctx),
            1 => app.rename = Some((c.path.clone(), c.title.clone())),
            2 => app.open_share(c.title.clone(), gname, c.game_id.clone(), Some(c.path.clone()), c.thumb.clone()),
            3 => toggle_fav(app, &c.path, !c.fav),
            4 => crate::shell::reveal(std::path::Path::new(&c.path)),
            5 => keep_clip(app, &c.path),
            _ => app.confirm = Some(Confirm { text: format!("„{}“ wirklich löschen? Die Datei wird entfernt.", c.title), action: ConfirmAction::DeleteClip(c.path.clone()) }),
        }
    } else if close {
        app.clip_menu = None;
    }
}

fn rename_modal(app: &mut App, ctx: &egui::Context) {
    let Some((path, mut text)) = app.rename.clone() else { return };
    let (mut save, mut cancel) = (false, ctx.input(|i| i.key_pressed(egui::Key::Escape)));
    cancel |= modal_window(ctx, "rename", Vec2::new(440.0, 214.0), |ui, r| {
        let p = ui.painter();
        let ic = Rect::from_center_size(Pos2::new(r.left() + 46.0, r.top() + 50.0), Vec2::splat(40.0));
        p.rect_filled(ic, cr(12.0), alpha(ACCENT, 0.18));
        icon(ui, "pencil", Rect::from_center_size(ic.center(), Vec2::splat(20.0)), TEXT);
        ui.painter().text(Pos2::new(r.left() + 80.0, r.top() + 50.0), Align2::LEFT_CENTER, "Clip umbenennen", font(16.0, W::Black), TEXT);
        let tr = Rect::from_min_size(Pos2::new(r.left() + 28.0, r.top() + 84.0), Vec2::new(r.width() - 56.0, 42.0));
        let te = ui.put(tr, egui::TextEdit::singleline(&mut text).font(font(14.0, W::Semi)).margin(Vec2::new(12.0, 10.0)).hint_text("Titel"));
        if !te.has_focus() && !te.lost_focus() {
            te.request_focus();
        }
        if te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            save = true;
        }
        let b1 = ButtonSpec::new("Speichern").icon("check").kind(Btn::Primary);
        let b2 = ButtonSpec::new("Abbrechen").kind(Btn::Ghost);
        let w1 = button_width(ui, &b1);
        let r1 = Rect::from_min_size(Pos2::new(r.right() - 24.0 - w1, r.bottom() - 62.0), Vec2::new(w1, 38.0));
        let w2 = button_width(ui, &b2);
        let r2 = Rect::from_min_size(Pos2::new(r1.left() - 10.0 - w2, r1.top()), Vec2::new(w2, 38.0));
        let resp1 = ui.interact(r1, egui::Id::new("rn-yes"), Sense::click());
        let resp2 = ui.interact(r2, egui::Id::new("rn-no"), Sense::click());
        paint_button(ui, r1, &resp1, &b1, &app.grad);
        paint_button(ui, r2, &resp2, &b2, &app.grad);
        save |= resp1.clicked();
        cancel |= resp2.clicked();
    });
    if save {
        app.rename = None;
        let t = text.trim().to_string();
        if t.is_empty() {
            return;
        }
        match core().update_clip(&path, Some(t.clone()), None) {
            Ok(u) => {
                if let Some(x) = app.clips.iter_mut().find(|x| x.path == path) {
                    *x = u.clone();
                }
                if app.current.as_ref().map(|c| c.path == path).unwrap_or(false) {
                    app.title_edit = u.title.clone();
                    app.current = Some(u);
                }
                app.toast("Umbenannt", t, false);
            }
            Err(e) => app.toast("Nicht gespeichert", e, true),
        }
    } else if cancel {
        app.rename = None;
    } else {
        app.rename = Some((path, text));
    }
}

/// Time left of a temp clip, e.g. "5 h" or "12 min".
pub fn temp_left(expires: u64) -> String {
    let left = expires.saturating_sub(crate::clips::now());
    if left >= 3600 {
        format!("{} h", (left + 1800) / 3600)
    } else {
        format!("{} min", (left / 60).max(1))
    }
}

/// "Keep" button on a temp clip.
pub fn keep_clip(app: &mut App, path: &str) {
    match core().keep_clip(path) {
        Ok(u) => {
            if let Some(c) = app.clips.iter_mut().find(|c| c.path == path) {
                *c = u.clone();
            }
            if app.current.as_ref().map(|c| c.path == path).unwrap_or(false) {
                app.current = Some(u);
            }
            app.toast("Clip wird behalten", "Er wird nicht mehr automatisch gelöscht", false);
        }
        Err(e) => app.toast("Nicht gespeichert", e, true),
    }
}

pub fn toggle_fav(app: &mut App, path: &str, fav: bool) {
    match core().update_clip(path, None, Some(fav)) {
        Ok(u) => {
            if let Some(c) = app.clips.iter_mut().find(|c| c.path == path) {
                *c = u.clone();
            }
            if app.current.as_ref().map(|c| c.path == path).unwrap_or(false) {
                app.current = Some(u);
            }
        }
        Err(e) => app.toast("Nicht gespeichert", e, true),
    }
}

pub fn record(app: &mut App, ui: &mut Ui) {
    view_head(app, ui, "Aufnahme", "Clips Flow erkennt dein Spiel automatisch und puffert im Hintergrund.", |_, _| {});
    let w = ui.available_width();
    let st = app.status.clone();
    let g = app.game;
    let gi = g.map(|g| app.game_of(g.id)).unwrap_or(Game { id: "", name: "", mark: "?", c: "#7c5cff", c2: "#3de0ff" });
    let (c, c2) = (hex(gi.c), hex(gi.c2));
    let (hero, _) = ui.allocate_exact_size(Vec2::new(w, 250.0), Sense::hover());
    let p = ui.painter();
    glow(p, hero.translate(Vec2::new(0.0, 16.0)).shrink(30.0), 22.0, alpha(c, if st.running { 0.18 } else { 0.08 }), 50.0);
    p.rect(hero, cr(22.0), Color32::from_rgb(16, 15, 26), Stroke::new(1.0_f32, if st.running { alpha(c, 0.45) } else { line2() }), StrokeKind::Inside);
    let pc = p.with_clip_rect(hero.shrink(1.0));
    glow(&pc, Rect::from_center_size(hero.right_top() + Vec2::new(-120.0, 10.0), Vec2::new(520.0, 300.0)), 140.0, alpha(c, 0.13), 200.0);
    glow(&pc, Rect::from_center_size(hero.left_bottom() + Vec2::new(80.0, 0.0), Vec2::new(460.0, 260.0)), 130.0, alpha(c2, 0.08), 200.0);
    let x = hero.left() + 30.0;
    let sy = hero.top() + 32.0;
    let dot = Pos2::new(x + 4.0, sy);
    if st.running {
        p.circle_filled(dot, 7.0, alpha(REC, 0.22));
        p.circle_filled(dot, 4.0, REC);
    } else {
        p.circle_filled(dot, 4.0, TEXT3);
    }
    let status = if st.running { "REPLAY-PUFFER LÄUFT" } else if !app.settings.buffer_on { "PUFFER AUSGESCHALTET" } else { "WARTE AUF SPIEL" };
    p.text(Pos2::new(x + 16.0, sy), Align2::LEFT_CENTER, status, font(11.0, W::Black), if st.running { Color32::from_rgb(255, 120, 140) } else { TEXT3 });
    let br = Rect::from_min_size(Pos2::new(x, sy + 22.0), Vec2::splat(56.0));
    game_badge(ui, br, &gi, 18.0);
    let p = ui.painter();
    p.text(Pos2::new(br.right() + 16.0, br.center().y - 10.0), Align2::LEFT_CENTER, g.map(|g| g.name).unwrap_or("Kein Spiel erkannt"), font(22.0, W::Black), Color32::WHITE);
    p.text(Pos2::new(br.right() + 16.0, br.center().y + 14.0), Align2::LEFT_CENTER, if g.is_some() { "Automatisch erkannt" } else { "Starte irgendein Spiel – Clips Flow merkt es sofort." }, font(12.5, W::Regular), TEXT2);
    let hy = br.bottom() + 30.0;
    let hk = if app.settings.hotkey_clip.is_empty() { "–".to_string() } else { app.settings.hotkey_clip.clone() };
    let f = font(13.5, W::Regular);
    let t1x = p.text(Pos2::new(x, hy), Align2::LEFT_CENTER, "Drück ", f.clone(), TEXT2).right();
    let kw = keycaps(ui, Pos2::new(t1x + 2.0, hy), &hk, true, false);
    let p = ui.painter();
    let t2x = p.text(Pos2::new(t1x + kw + 8.0, hy), Align2::LEFT_CENTER, "um die letzten ", f.clone(), TEXT2).right();
    let t3x = p.text(Pos2::new(t2x, hy), Align2::LEFT_CENTER, crate::core::fmt_len(app.settings.clip_seconds), font(13.5, W::Bold), TEXT).right();
    p.text(Pos2::new(t3x, hy), Align2::LEFT_CENTER, " zu speichern", f, TEXT2);
    let s = &app.settings;
    let mut chips = Vec::new();
    if !s.hotkey_temp.is_empty() {
        chips.push(format!("Temp-Clip (24 h) {}", s.hotkey_temp.replace("Ctrl", "Strg")));
    }
    if !s.hotkey_toggle.is_empty() {
        chips.push(format!("Puffer an/aus {}", s.hotkey_toggle.replace("Ctrl", "Strg")));
    }
    chips.push(format!("{} FPS · Qualität {}", s.fps, quality_name(s.quality)));
    if s.stretch {
        chips.push("Gestreckt".into());
    }
    if s.mic {
        chips.push("Mikro an".into());
    }
    let sound_names = [("pling", "Pling"), ("ping", "Ping"), ("chime", "Glocke"), ("click", "Klick"), ("pop", "Pop")];
    chips.push(if s.sound {
        format!("Sound: {}", if s.sound_name == "custom" { if s.sound_file.is_empty() { "Eigener".into() } else { s.sound_file.clone() } } else { sound_names.iter().find(|n| n.0 == s.sound_name).map(|n| n.1).unwrap_or("Pling").to_string() })
    } else {
        "Sound aus".into()
    });
    let pos_short = [("tl", "oben links"), ("tc", "oben Mitte"), ("tr", "oben rechts"), ("bl", "unten links"), ("bc", "unten Mitte"), ("br", "unten rechts")];
    chips.push(if s.overlay { format!("Einblendung {}", pos_short.iter().find(|p| p.0 == s.overlay_pos).map(|p| p.1).unwrap_or("oben rechts")) } else { "Einblendung aus".into() });
    if !s.only_in_game {
        chips.push("Puffert auch ohne Spiel".into());
    }
    let mut cx = x;
    let cy = hy + 34.0;
    let cf = font(11.5, W::Semi);
    let max_x = hero.right() - 240.0;
    for ch in chips {
        let cw = text_w(ui, &ch, &cf) + 20.0;
        if cx + cw > max_x {
            break;
        }
        let r = Rect::from_min_size(Pos2::new(cx, cy - 13.0), Vec2::new(cw, 26.0));
        let resp = ui.interact(r, ui.id().with(("chip", &ch)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Klicken zum Ändern");
        ui.painter().rect(r, cr(13.0), white(if resp.hovered() { 0.08 } else { 0.05 }), Stroke::new(1.0_f32, line()), StrokeKind::Inside);
        ui.painter().text(r.center(), Align2::CENTER_CENTER, &ch, cf.clone(), TEXT2);
        if resp.clicked() {
            app.show(View::Settings);
        }
        cx += cw + 8.0;
    }
    let center = Pos2::new(hero.right() - 120.0, hero.top() + 108.0);
    let cr_ = Rect::from_center_size(center, Vec2::splat(140.0));
    let resp = ui.interact(cr_, ui.id().with("clipnow"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = ui.painter();
    glow(p, Rect::from_center_size(center, Vec2::splat(120.0)), 60.0, alpha(REC, if resp.hovered() { 0.4 } else { 0.25 }), 40.0);
    p.circle_stroke(center, 66.0, Stroke::new(4.0_f32, alpha(REC, 0.55)));
    p.circle_filled(center, 58.0, Color32::from_rgb(26, 16, 28));
    p.circle_stroke(center, 58.0, Stroke::new(1.0_f32, white(0.1)));
    p.circle_filled(center - Vec2::new(0.0, 12.0), 7.0, REC);
    p.text(center + Vec2::new(0.0, 12.0), Align2::CENTER_CENTER, "CLIP", font(13.0, W::Black), Color32::WHITE);
    if resp.clicked() {
        core().trigger_save();
    }
    let tr = Rect::from_min_size(Pos2::new(center.x - 50.0, hero.bottom() - 46.0), Vec2::new(100.0, 26.0));
    ui.painter().text(Pos2::new(tr.left(), tr.center().y), Align2::LEFT_CENTER, "Puffer", font(12.5, W::Semi), TEXT2);
    let on = app.settings.buffer_on;
    let resp = ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(Pos2::new(tr.right() - 44.0, tr.top() + 1.0), Vec2::new(44.0, 24.0))), |ui| toggle(ui, on, &app.grad)).inner;
    if resp.clicked() {
        app.save(|s| s.buffer_on = !on);
    }

    ui.add_space(16.0);
    let gap = 14.0;
    let sw = (w - gap * 3.0) / 4.0;
    let (row, _) = ui.allocate_exact_size(Vec2::new(w, 78.0), Sense::hover());
    let res_last = st.res.split(" → ").last().unwrap_or("–").to_string();
    let enc = st.encoder.split(" · ").next().unwrap_or("").replace("NVIDIA ", "").replace("AMD ", "").replace("Intel ", "");
    let stats = [
        ("PUFFER", if st.running { format!("{} / {} s", st.buffered, st.clip_seconds) } else { "aus".into() }),
        ("QUALITÄT", format!("{} · {}", if res_last.is_empty() { "–".into() } else { res_last }, st.fps)),
        ("ENCODER", if enc.is_empty() { "–".into() } else { enc }),
        ("STATUS", if st.running { "Aufnahme".into() } else if !st.error.is_empty() { "Fehler".into() } else if g.is_some() { "Pausiert".into() } else { "Wartet".into() }),
    ];
    for (k, (label, val)) in stats.iter().enumerate() {
        let r = Rect::from_min_size(Pos2::new(row.left() + k as f32 * (sw + gap), row.top()), Vec2::new(sw, row.height()));
        card(ui.painter(), r, 14.0);
        ui.painter().text(r.left_top() + Vec2::new(18.0, 22.0), Align2::LEFT_CENTER, *label, font(10.5, W::Bold), TEXT3);
        let vf = font(18.0, W::Black);
        ui.painter().text(r.left_top() + Vec2::new(18.0, 52.0), Align2::LEFT_CENTER, ellipsize(ui, val, &vf, sw - 30.0), vf, TEXT);
    }
    if !st.error.is_empty() {
        ui.add_space(10.0);
        ui.label(rt(format!("Aufnahme-Fehler: {}", st.error), 12.5, W::Semi, DANGER));
    }
    ui.add_space(26.0);
    let running_id = app.game.map(|g| g.id);
    let mut mine: Vec<(Game, usize)> = app
        .catalog
        .iter()
        .map(|g| (*g, app.clips.iter().filter(|c| c.game_id == g.id).count()))
        .filter(|(g, n)| *n > 0 || app.installed.iter().any(|i| i == g.id) || running_id == Some(g.id))
        .collect();
    if let Some(g) = app.game {
        if !mine.iter().any(|(x, _)| x.id == g.id) {
            mine.push((g, 0));
        }
    }
    mine.sort_by_key(|a| (running_id != Some(a.0.id), std::cmp::Reverse(a.1), a.0.name.to_lowercase()));
    ui.horizontal(|ui| {
        ui.label(rt("Deine Spiele", 17.0, W::Black, TEXT));
        ui.label(rt(format!("{} Spiele · installiert oder mit Clips", mine.len()), 13.0, W::Regular, TEXT3));
    });
    ui.add_space(4.0);
    ui.label(rt("Clips Flow erkennt jedes Spiel automatisch – aus Steam, Epic und der Spieleliste von Windows.", 12.0, W::Regular, TEXT3));
    ui.add_space(12.0);
    if mine.is_empty() {
        ui.label(rt("Noch keine Spiele gefunden. Starte ein Spiel – es taucht dann hier auf.", 13.0, W::Regular, TEXT2));
    }
    let cols = ((w + 12.0) / (200.0 + 12.0)).floor().max(1.0) as usize;
    let tw = (w - 12.0 * (cols - 1) as f32) / cols as f32;
    let catalog: Vec<Game> = mine.iter().map(|(g, _)| *g).collect();
    for chunk in catalog.chunks(cols) {
        let (row, _) = ui.allocate_exact_size(Vec2::new(w, 62.0), Sense::hover());
        for (k, gg) in chunk.iter().enumerate() {
            let r = Rect::from_min_size(Pos2::new(row.left() + k as f32 * (tw + 12.0), row.top()), Vec2::new(tw, 62.0));
            let n = app.clips.iter().filter(|c| c.game_id == gg.id).count();
            let active = app.game.map(|a| a.id == gg.id).unwrap_or(false);
            let resp = ui.interact(r, ui.id().with(("tile", gg.id)), if n > 0 { Sense::click() } else { Sense::hover() });
            let resp = if n > 0 { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
            let gc = hex(gg.c);
            let p = ui.painter();
            if active {
                glow(p, r, 14.0, alpha(gc, 0.25), 18.0);
            }
            p.rect(r, cr(14.0), if resp.hovered() && n > 0 { white(0.06) } else { glass() }, Stroke::new(1.0_f32, if active { alpha(gc, 0.6) } else { line() }), StrokeKind::Inside);
            game_badge(ui, Rect::from_center_size(Pos2::new(r.left() + 30.0, r.center().y), Vec2::splat(34.0)), gg, 11.5);
            let nf = font(13.0, W::Bold);
            ui.painter().text(Pos2::new(r.left() + 58.0, r.center().y - 8.0), Align2::LEFT_CENTER, ellipsize(ui, gg.name, &nf, tw - 70.0), nf, TEXT);
            let sub = if active { "● Läuft gerade".to_string() } else if n > 0 { format!("{n} Clip{} ansehen", if n == 1 { "" } else { "s" }) } else { "Installiert".into() };
            ui.painter().text(Pos2::new(r.left() + 58.0, r.center().y + 10.0), Align2::LEFT_CENTER, sub, font(11.5, W::Regular), if active { gc } else { TEXT3 });
            if resp.clicked() {
                app.filter = Filter::Game(gg.id.to_string());
                app.show(View::Clips);
            }
        }
        ui.add_space(12.0 - ui.spacing().item_spacing.y);
    }
}

pub fn shared(app: &mut App, ui: &mut Ui) {
    view_head(app, ui, "Geteilt", "Deine Links auf deinem eigenen Server – bis zu 10 GB pro Person.", |app, ui| {
        if button(ui, ButtonSpec::new("Video teilen").icon("upload").kind(Btn::Primary), &app.grad).clicked() {
            app.pick_file(Pick::Upload);
        }
        if button(ui, ButtonSpec::new("Aktualisieren").icon("refresh"), &app.grad).clicked() {
            app.load_remote();
            app.refresh_account(true);
        }
    });
    let w = ui.available_width();
    let (q, _) = ui.allocate_exact_size(Vec2::new(w, 110.0), Sense::hover());
    card(ui.painter(), q, 16.0);
    let p = ui.painter();
    let (big, sub, pct) = match &app.account {
        Some(a) => {
            let pct = (a.used as f64 / a.quota.max(1) as f64).min(1.0) as f32;
            (fmt_size(a.used), format!("von {} belegt · {} frei", fmt_size(a.quota), fmt_size(a.quota.saturating_sub(a.used))), pct)
        }
        None => ("Nicht verbunden".into(), "Server in den Einstellungen eintragen".into(), 0.0),
    };
    p.text(q.left_top() + Vec2::new(22.0, 32.0), Align2::LEFT_CENTER, big, font(24.0, W::Black), TEXT);
    p.text(q.left_top() + Vec2::new(22.0, 58.0), Align2::LEFT_CENTER, sub, font(12.5, W::Regular), TEXT3);
    if let Some(a) = &app.account {
        let nf = font(13.0, W::Semi);
        let nw = text_w(ui, &a.name, &nf);
        let ac = Pos2::new(q.right() - 30.0 - nw - 16.0, q.top() + 36.0);
        grad_rect(p, Rect::from_center_size(ac, Vec2::splat(30.0)), 15.0, &app.grad, Color32::WHITE);
        p.text(ac, Align2::CENTER_CENTER, a.name.chars().next().unwrap_or('?').to_uppercase().to_string(), font(13.0, W::Black), Color32::WHITE);
        p.text(Pos2::new(ac.x + 24.0, ac.y), Align2::LEFT_CENTER, &a.name, nf, TEXT);
    }
    let bar = Rect::from_min_size(Pos2::new(q.left() + 22.0, q.bottom() - 26.0), Vec2::new(q.width() - 44.0, 8.0));
    p.rect_filled(bar, cr(4.0), white(0.07));
    if pct > 0.0 {
        let fill = Rect::from_min_size(bar.min, Vec2::new(bar.width() * pct.max(0.01), bar.height()));
        if pct >= 0.9 {
            p.rect_filled(fill, cr(4.0), REC);
        } else {
            grad_rect(p, fill, 4.0, &app.grad, Color32::WHITE);
        }
    }
    ui.add_space(18.0);
    match app.remote.clone() {
        None => {
            ui.label(rt("Lade …", 13.0, W::Regular, TEXT3));
        }
        Some(Err(_)) => {
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 150.0), Sense::hover());
            let p = ui.painter();
            p.rect(r, cr(14.0), white(0.02), Stroke::new(1.0_f32, line()), StrokeKind::Inside);
            p.text(r.center() - Vec2::new(0.0, 36.0), Align2::CENTER_CENTER, "Noch kein Server verbunden", font(14.0, W::Bold), TEXT);
            p.text(r.center() - Vec2::new(0.0, 12.0), Align2::CENTER_CENTER, "Trag deine Server-Adresse und deinen Zugangsschlüssel ein.", font(12.5, W::Regular), TEXT3);
            let b = ButtonSpec::new("Zu den Einstellungen").kind(Btn::Primary);
            let bw = button_width(ui, &b);
            let br = Rect::from_center_size(r.center() + Vec2::new(0.0, 30.0), Vec2::new(bw, 38.0));
            let resp = ui.interact(br, ui.id().with("goset"), Sense::click());
            paint_button(ui, br, &resp, &b, &app.grad);
            if resp.clicked() {
                app.show(View::Settings);
                app.stab = STab::Cloud;
            }
        }
        Some(Ok(list)) if list.is_empty() => empty_box(ui, "Noch nichts geteilt", "Öffne einen Clip und klick auf „Link erstellen“."),
        Some(Ok(list)) => {
            for c in list {
                let (r, _) = ui.allocate_exact_size(Vec2::new(w, 84.0), Sense::hover());
                card(ui.painter(), r, 14.0);
                let gid = app.game_id_by_name(&c.game);
                let g = app.game_of(&gid);
                let tr = Rect::from_min_size(r.min + Vec2::new(12.0, 12.0), Vec2::new(107.0, 60.0));
                art(ui, tr, &g, 10.0, false);
                let x = tr.right() + 16.0;
                let p = ui.painter();
                let right_w = 220.0;
                let tf = font(13.5, W::Semi);
                p.text(Pos2::new(x, r.top() + 22.0), Align2::LEFT_CENTER, ellipsize(ui, &c.title, &tf, r.width() - right_w - 150.0), tf, TEXT);
                let lf = font(12.0, W::Semi);
                p.text(Pos2::new(x, r.top() + 42.0), Align2::LEFT_CENTER, ellipsize(ui, &c.url, &lf, r.width() - right_w - 150.0), lf, Color32::from_rgb(190, 160, 255));
                let date = local(c.created).format("%d.%m.%Y, %H:%M").to_string();
                p.text(Pos2::new(x, r.top() + 62.0), Align2::LEFT_CENTER, format!("{} · {} · {}", if c.game.is_empty() { "Video" } else { &c.game }, date, fmt_size(c.size)), font(11.5, W::Regular), TEXT3);
                let mut bx = r.right() - 12.0;
                for (name, tip) in [("trash", "Vom Server löschen"), ("open", "Öffnen")] {
                    bx -= 30.0;
                    let br = Rect::from_min_size(Pos2::new(bx, r.center().y - 15.0), Vec2::splat(30.0));
                    bx -= 6.0;
                    let resp = ui.interact(br, ui.id().with((name, &c.id)), Sense::click()).on_hover_text(tip);
                    if resp.hovered() {
                        ui.painter().rect_filled(br, cr(8.0), white(0.08));
                    }
                    icon_at(ui, name, br.center(), 16.0, if resp.hovered() { TEXT } else { TEXT2 });
                    if resp.clicked() {
                        if name == "open" {
                            crate::shell::open(&c.url);
                        } else {
                            let id = c.id.clone();
                            app.bg(move || Msg::RemoteDeleted(crate::cloud::block_on(crate::cloud::delete_remote(id))));
                        }
                    }
                }
                let b = ButtonSpec::new("Kopieren").icon("copy");
                let bw = button_width(ui, &b);
                let br = Rect::from_min_size(Pos2::new(bx - bw, r.center().y - 19.0), Vec2::new(bw, 38.0));
                let resp = ui.interact(br, ui.id().with(("copy", &c.id)), Sense::click());
                paint_button(ui, br, &resp, &b, &app.grad);
                if resp.clicked() {
                    ui.ctx().copy_text(c.url.clone());
                    app.toast_icon("Link kopiert", c.url.clone(), false, "copy");
                }
                ui.add_space(4.0);
            }
        }
    }
}

fn settings_card(ui: &mut Ui, title: &str, accent: bool, body: impl FnOnce(&mut Ui)) {
    let w = ui.available_width();
    let frame = egui::Frame::NONE
        .fill(glass())
        .stroke(Stroke::new(1.0_f32, if accent { alpha(ACCENT, 0.35) } else { line() }))
        .corner_radius(cr(16.0))
        .inner_margin(egui::Margin { left: 22, right: 22, top: 18, bottom: 10 });
    frame.show(ui, |ui| {
        ui.set_width((w - 44.0).max(10.0));
        ui.label(rt(title.to_uppercase(), 11.0, W::Black, TEXT3));
        ui.add_space(4.0);
        body(ui);
    });
    ui.add_space(14.0);
}

fn divider(ui: &mut Ui) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), Sense::hover());
    ui.painter().line_segment([r.left_center(), r.right_center()], Stroke::new(1.0_f32, line()));
}

fn combo(ui: &mut Ui, id: &str, current: &str, options: &[(String, String)], width: f32) -> Option<String> {
    let mut out = None;
    let shown = options.iter().find(|o| o.0 == current).map(|o| o.1.clone()).unwrap_or_else(|| current.to_string());
    egui::ComboBox::from_id_salt(id).selected_text(rt(shown, 12.5, W::Semi, TEXT)).width(width).show_ui(ui, |ui| {
        for (v, label) in options {
            if ui.selectable_label(v == current, label).clicked() {
                out = Some(v.clone());
            }
        }
    });
    out
}

fn slider(ui: &mut Ui, id: &str, val: u32, min: u32, max: u32, step: u32, grad: &TextureHandle) -> (Option<u32>, bool) {
    let w = 170.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w + 54.0, 24.0), Sense::click_and_drag());
    let track = Rect::from_min_size(Pos2::new(rect.left(), rect.center().y - 3.0), Vec2::new(w, 6.0));
    let p = ui.painter();
    p.rect_filled(track, cr(3.0), white(0.1));
    let k = (val - min) as f32 / (max - min) as f32;
    grad_rect(p, Rect::from_min_size(track.min, Vec2::new(track.width() * k, 6.0)), 3.0, grad, Color32::WHITE);
    let knob = Pos2::new(track.left() + track.width() * k, track.center().y);
    p.circle_filled(knob, 8.0, Color32::WHITE);
    p.circle_stroke(knob, 8.0, Stroke::new(2.0_f32, ACCENT));
    p.text(Pos2::new(rect.right(), rect.center().y), Align2::RIGHT_CENTER, format!("{val} %"), font(12.5, W::Semi), TEXT2);
    let _ = id;
    let mut new = None;
    if resp.dragged() || resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let t = ((pos.x - track.left()) / track.width()).clamp(0.0, 1.0);
            let v = min + ((t * (max - min) as f32 / step as f32).round() as u32 * step);
            if v != val {
                new = Some(v.clamp(min, max));
            }
        }
    }
    (new, resp.drag_stopped() || resp.clicked())
}

pub fn settings(app: &mut App, ui: &mut Ui) {
    view_head(app, ui, "Einstellungen", "Alles lokal, keine Konten bei Fremdfirmen, keine Werbung.", |_, _| {});
    let tabs = [(STab::Rec, "Aufnahme"), (STab::Audio, "Ton"), (STab::Feedback, "Rückmeldung"), (STab::Keys, "Tastenkürzel"), (STab::Clip, "Im Clip"), (STab::Cloud, "Cloud"), (STab::General, "Allgemein")];
    let w = ui.available_width();
    let (bar, _) = ui.allocate_exact_size(Vec2::new(w, 44.0), Sense::hover());
    card(ui.painter(), bar, 12.0);
    let tw = (bar.width() - 8.0) / tabs.len() as f32;
    for (k, (t, label)) in tabs.iter().enumerate() {
        let r = Rect::from_min_size(Pos2::new(bar.left() + 4.0 + k as f32 * tw, bar.top() + 4.0), Vec2::new(tw, 36.0));
        let resp = ui.interact(r, ui.id().with(("stab", k)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let on = app.stab == *t;
        if on {
            glow(ui.painter(), r.shrink(6.0).translate(Vec2::new(0.0, 4.0)), 9.0, alpha(ACCENT, 0.16), 12.0);
            grad_rect(ui.painter(), r, 9.0, &app.grad, Color32::from_white_alpha(52));
            ui.painter().rect_stroke(r, cr(9.0), Stroke::new(1.0_f32, alpha(ACCENT, 0.5)), StrokeKind::Inside);
        } else if resp.hovered() {
            ui.painter().rect_filled(r, cr(9.0), white(0.05));
        }
        ui.painter().text(r.center(), Align2::CENTER_CENTER, *label, font(13.0, W::Semi), if on { Color32::WHITE } else if resp.hovered() { TEXT } else { TEXT2 });
        if resp.clicked() {
            app.stab = *t;
        }
    }
    ui.add_space(18.0);
    match app.stab {
        STab::Rec => tab_rec(app, ui),
        STab::Audio => tab_audio(app, ui),
        STab::Feedback => tab_feedback(app, ui),
        STab::Keys => tab_keys(app, ui),
        STab::Clip => tab_clip(app, ui),
        STab::Cloud => tab_cloud(app, ui),
        STab::General => tab_general(app, ui),
    }
}

fn tab_rec(app: &mut App, ui: &mut Ui) {
    bench_card(app, ui);
    let s = app.settings.clone();
    let grad = app.grad.clone();
    let mut act: Vec<Box<dyn FnOnce(&mut Settings)>> = Vec::new();
    let mons = crate::display::monitors();
    settings_card(ui, "Aufnahme", false, |ui| {
        if mons.len() > 1 || !s.monitor.is_empty() {
            setting_row(ui, "Monitor", "Welcher Bildschirm aufgenommen wird", false, true, |ui| {
                let mut opts = vec![(String::new(), "Hauptmonitor (automatisch)".to_string())];
                opts.extend(mons.iter().enumerate().map(|(i, m)| (m.device.clone(), m.label(i))));
                if !s.monitor.is_empty() && !mons.iter().any(|m| m.device == s.monitor) {
                    opts.push((s.monitor.clone(), format!("{} (nicht angeschlossen)", s.monitor)));
                }
                if let Some(v) = combo(ui, "monitor", &s.monitor, &opts, 300.0) {
                    act.push(Box::new(move |s| s.monitor = v));
                }
            });
            divider(ui);
        }
        setting_row(ui, "Clip-Länge", "Wie viele Sekunden rückwirkend gespeichert werden", false, true, |ui| {
            let vals = [15u32, 30, 60, 120, 300];
            let labels: Vec<String> = vec!["15 s".into(), "30 s".into(), "60 s".into(), "2 min".into(), "5 min".into()];
            if let Some(i) = segmented(ui, &labels, vals.iter().position(|v| *v == s.clip_seconds)) {
                let v = vals[i];
                act.push(Box::new(move |s| s.clip_seconds = v));
            }
        });
        divider(ui);
        let d = crate::display::info_of(&s.monitor);
        let fmt = |r: &crate::display::Res| format!("{}×{}", r.w, r.h);
        let desc = match &d.native {
            None => format!("Monitor-Auflösung nicht erkannt – Desktop {}", fmt(&d.desktop)),
            Some(n) if n.w == d.desktop.w && n.h == d.desktop.h => format!("Monitor {} · Desktop {} – kein Strecken nötig", fmt(n), fmt(&d.desktop)),
            Some(n) if s.stretch => format!("Erkannt: Desktop {} → wird auf {} gestreckt (Monitor nativ)", fmt(&d.desktop), fmt(n)),
            Some(n) => format!("Erkannt: Desktop {}, Monitor {} – Clips bleiben {}", fmt(&d.desktop), fmt(n), fmt(&d.desktop)),
        };
        setting_row(ui, "Nur das Spiel aufnehmen", "Nur das Fenster des erkannten Spiels – Discord, Benachrichtigungen usw. bleiben draußen", false, true, |ui| {
            if toggle(ui, s.capture_game, &grad).clicked() {
                act.push(Box::new(|s| s.capture_game = !s.capture_game));
            }
        });
        divider(ui);
        setting_row(ui, "Gestreckt aufnehmen", &desc, false, true, |ui| {
            if toggle(ui, s.stretch, &grad).clicked() {
                act.push(Box::new(|s| s.stretch = !s.stretch));
            }
        });
        divider(ui);
        let base = crate::native::bench::base_res(&s);
        let res_opts: Vec<u32> = [0u32, 1440, 1080, 720].into_iter().filter(|&h| h == 0 || h < base.h).collect();
        if res_opts.len() > 1 {
            let now = crate::native::bench::scaled(base, s.max_height).unwrap_or(base);
            setting_row(ui, "Auflösung", &format!("Clips in {}×{} · weniger Auflösung = weniger Last und kleinere Dateien", now.w, now.h), false, true, |ui| {
                let labels: Vec<String> = res_opts.iter().map(|&h| if h == 0 { format!("Voll ({}p)", base.h) } else { format!("{h}p") }).collect();
                let cur = res_opts.iter().position(|&h| crate::native::bench::scaled(base, h) == crate::native::bench::scaled(base, s.max_height));
                if let Some(i) = segmented(ui, &labels, cur) {
                    let v = res_opts[i];
                    act.push(Box::new(move |s| {
                        s.max_height = v;
                        s.auto_quality = false;
                    }));
                }
            });
            divider(ui);
        }
        setting_row(ui, "Bildrate", "Standard für alle Spiele · pro Spiel änderbar unter „Spielprofile“ · mehr FPS = mehr Grafiklast", false, true, |ui| {
            if let Some(v) = fps_picker(ui, "global", s.fps) {
                act.push(Box::new(move |s| {
                    s.fps = v;
                    s.auto_quality = false;
                }));
            }
        });
        divider(ui);
        setting_row(ui, "Qualität", "Ruhige Szenen brauchen fast keinen Platz, Action bekommt so viel wie nötig · „Verlustfrei“ = so gut wie früher, deutlich kleiner", false, true, |ui| {
            let labels: Vec<String> = QUALITY.iter().map(|q| q.1.to_string()).collect();
            if let Some(i) = segmented(ui, &labels, QUALITY.iter().position(|q| q.0 == s.quality)) {
                let v = QUALITY[i].0;
                act.push(Box::new(move |s| {
                    s.quality = v;
                    s.auto_quality = false;
                }));
            }
        });
        divider(ui);
        let enc = if app.status.encoder.is_empty() { "wird beim ersten Start ermittelt".to_string() } else { app.status.encoder.clone() };
        setting_row(ui, "Encoder", "Wird automatisch gewählt – Grafikkarte zuerst, damit die CPU frei bleibt", false, true, |ui| {
            let f = font(12.0, W::Semi);
            let t = ellipsize(ui, &enc, &f, 300.0);
            let tw = text_w(ui, &t, &f) + 24.0;
            let (r, _) = ui.allocate_exact_size(Vec2::new(tw, 30.0), Sense::hover());
            ui.painter().rect(r, cr(15.0), white(0.05), Stroke::new(1.0_f32, line()), StrokeKind::Inside);
            ui.painter().text(r.center(), Align2::CENTER_CENTER, t, f, TEXT2);
        });
        divider(ui);
        setting_row(ui, "Nur puffern, wenn ein Spiel läuft", "Ohne Spiel läuft keine Aufnahme – 0 % Last", false, true, |ui| {
            if toggle(ui, s.only_in_game, &grad).clicked() {
                act.push(Box::new(|s| s.only_in_game = !s.only_in_game));
            }
        });
        divider(ui);
        let ram_gb = {
            static TOTAL: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
            *TOTAL.get_or_init(|| {
                let mut sys = sysinfo::System::new();
                sys.refresh_memory();
                sys.total_memory()
            }) as f64 / 1_073_741_824.0
        };
        let need_gb = {
            let base = crate::native::bench::base_res(&s);
            let out = crate::native::bench::scaled(base, s.max_height).unwrap_or(base);
            let q = match s.quality {
                q if q <= 15 => 30.0,
                16..=17 => 22.0,
                _ => 14.0,
            };
            let mbit = (q * ((out.w * out.h) as f64 / (1920.0 * 1080.0)).powf(0.75) * (s.fps as f64 / 60.0).powf(0.25)).min(crate::recorder::ram_cap_mbps(s.clip_seconds) as f64);
            mbit * (s.clip_seconds + crate::recorder::RAM_MARGIN_SECS) as f64 / 8.0 / 1024.0
        };
        let drive = crate::settings::clip_dir(&s).to_string_lossy().chars().take(2).collect::<String>();
        let rdesc = if s.buffer_ram {
            format!("Die letzten Minuten liegen im Arbeitsspeicher – deine SSD wird gar nicht beschrieben · braucht ca. {need_gb:.1} GB, nie mehr als 0,8 GB, von {ram_gb:.0} GB RAM")
        } else {
            format!("Aus: Puffer liegt auf {drive} neben deinen Clips · An: im Arbeitsspeicher, schont die SSD, braucht ca. {need_gb:.1} GB (max. 0,8 GB) von {ram_gb:.0} GB RAM")
        };
        setting_row(ui, "Puffer im RAM", &rdesc, false, true, |ui| {
            if ram_gb < 12.0 && !s.buffer_ram {
                ui.label(rt("wenig RAM", 11.5, W::Semi, TEXT3));
            }
            if toggle(ui, s.buffer_ram, &grad).clicked() {
                act.push(Box::new(|s| s.buffer_ram = !s.buffer_ram));
            }
        });
    });
    for a in act {
        app.save(a);
    }
}

fn est_mbit(o: &crate::native::bench::Outcome) -> f64 {
    let q = match o.preset.quality {
        q if q <= 15 => 36.0,
        16..=17 => 26.0,
        _ => 16.0,
    };
    q * ((o.out.w * o.out.h) as f64 / (1920.0 * 1080.0)).powf(0.75) * (o.preset.fps as f64 / 60.0).powf(0.6)
}

fn bench_card(app: &mut App, ui: &mut Ui) {
    use crate::native::bench;
    if app.bench.is_none() {
        app.bench = core().last_bench.lock().unwrap().clone();
    }
    let state = app.bench.clone();
    let auto = app.settings.auto_quality;
    let mut auto_toggle = false;
    let running = state.as_ref().is_some_and(|s| !s.lock().unwrap().done);
    let mut start = false;
    let mut apply: Option<bench::Preset> = None;
    settings_card(ui, "Beste Einstellungen finden", true, |ui| {
        let adesc = if auto {
            "Clips Flow testet deinen PC einmal von selbst und nimmt die beste Qualität, die ihn kaum belastet. Neuer Test, wenn sich Grafikkarte oder Monitor ändern – nie während du spielst."
        } else {
            "Aus – deine eigenen Werte gelten. Einschalten testet sofort und stellt alles optimal ein."
        };
        setting_row(ui, "Automatisch beste Qualität", adesc, false, true, |ui| {
            if toggle(ui, auto, &app.grad).clicked() && !running {
                auto_toggle = true;
            }
        });
        divider(ui);
        let desc = "Testet drei Stufen mit deiner echten Aufnahme und zeigt, was sie deinen PC kosten. Am genauesten, wenn dein Spiel nebenbei läuft. Der Clip-Puffer pausiert dafür kurz.";
        setting_row(ui, "Leistungstest (ca. 20 s)", desc, false, true, |ui| {
            if running {
                let (step, p) = state.as_ref().map(|s| {
                    let s = s.lock().unwrap();
                    (s.step.clone(), s.progress)
                }).unwrap_or_default();
                let (r, _) = ui.allocate_exact_size(Vec2::new(220.0, 34.0), Sense::hover());
                ui.painter().text(Pos2::new(r.left(), r.top() + 7.0), Align2::LEFT_CENTER, step, font(12.0, W::Semi), TEXT2);
                let bar = Rect::from_min_size(Pos2::new(r.left(), r.bottom() - 8.0), Vec2::new(r.width(), 6.0));
                ui.painter().rect_filled(bar, cr(3.0), white(0.08));
                let fill = Rect::from_min_size(bar.min, Vec2::new(bar.width() * p.clamp(0.02, 1.0), bar.height()));
                grad_rect(ui.painter(), fill, 3.0, &app.grad, Color32::WHITE);
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            } else {
                let label = if state.is_some() { "Nochmal testen" } else { "Test starten" };
                if button(ui, ButtonSpec::new(label).icon("refresh").kind(if state.is_some() { Btn::Ghost } else { Btn::Primary }).small(), &app.grad).clicked() {
                    start = true;
                }
            }
        });
        let Some(st) = state.as_ref() else { return };
        let st = st.lock().unwrap();
        if st.results.is_empty() {
            return;
        }
        ui.add_space(6.0);
        let gap = 12.0;
        let w = ui.available_width();
        let cw = (w - gap * 2.0) / 3.0;
        let ch = 244.0;
        let (area, _) = ui.allocate_exact_size(Vec2::new(w, ch), Sense::hover());
        let presets = bench::presets(&app.settings);
        for (k, p) in presets.iter().enumerate() {
            let r = Rect::from_min_size(Pos2::new(area.left() + k as f32 * (cw + gap), area.top()), Vec2::new(cw, ch));
            let res = st.results.get(k);
            let p = &res.map(|o| o.preset).unwrap_or(*p);
            let rec = st.done && st.recommended == Some(k);
            let active = bench::matches(&app.settings, p);
            let pt = ui.painter();
            pt.rect(r, cr(14.0), if rec { Color32::from_rgb(38, 26, 52) } else { Color32::from_rgb(28, 28, 32) }, Stroke::new(1.0_f32, if rec { alpha(ACCENT, 0.6) } else { line() }), StrokeKind::Inside);
            let x = r.left() + 16.0;
            let mut y = r.top() + 22.0;
            pt.text(Pos2::new(x, y), Align2::LEFT_CENTER, p.name, font(16.0, W::Black), TEXT);
            if rec {
                let f = font(10.0, W::Black);
                let tw = text_w(ui, "EMPFOHLEN", &f) + 14.0;
                let br = Rect::from_min_size(Pos2::new(r.right() - 14.0 - tw, y - 10.0), Vec2::new(tw, 20.0));
                grad_rect(pt, br, 10.0, &app.grad, Color32::WHITE);
                pt.text(br.center(), Align2::CENTER_CENTER, "EMPFOHLEN", f, Color32::WHITE);
            }
            y += 20.0;
            pt.text(Pos2::new(x, y), Align2::LEFT_CENTER, p.desc, font(11.5, W::Regular), TEXT3);
            y += 20.0;
            let out = res.map(|o| o.out).unwrap_or_else(|| bench::scaled(bench::base_res(&app.settings), p.max_height).unwrap_or(bench::base_res(&app.settings)));
            pt.text(Pos2::new(x, y), Align2::LEFT_CENTER, format!("{}p · {} FPS · {}", out.h, p.fps, quality_name(p.quality)), font(12.5, W::Semi), TEXT2);
            y += 14.0;
            pt.line_segment([Pos2::new(x, y), Pos2::new(r.right() - 16.0, y)], Stroke::new(1.0_f32, line()));
            y += 16.0;
            let row = |y: f32, k: &str, v: String, c: Color32| {
                pt.text(Pos2::new(x, y), Align2::LEFT_CENTER, k, font(12.0, W::Regular), TEXT3);
                pt.text(Pos2::new(r.right() - 16.0, y), Align2::RIGHT_CENTER, v, font(12.0, W::Semi), c);
            };
            match res {
                None => {
                    let t = if running { "wird getestet …" } else { "–" };
                    pt.text(Pos2::new(x, y + 20.0), Align2::LEFT_CENTER, t, font(12.0, W::Regular), TEXT3);
                }
                Some(o) if o.error.is_some() => {
                    pt.text(Pos2::new(x, y), Align2::LEFT_CENTER, "Läuft nicht auf deinem PC", font(12.0, W::Semi), DANGER);
                    let e = ellipsize(ui, o.error.as_deref().unwrap_or(""), &font(11.0, W::Regular), cw - 32.0);
                    pt.text(Pos2::new(x, y + 18.0), Align2::LEFT_CENTER, e, font(11.0, W::Regular), TEXT3);
                }
                Some(o) => {
                    let smooth = o.smooth();
                    row(y, "Bildrate", format!("{:.0} / {} {}", o.fps.min(p.fps as f64), p.fps, if smooth { "✓" } else { "· ruckelt" }), if smooth { GREEN } else { DANGER });
                    row(y + 20.0, "CPU", if o.cpu_pct < 1.0 { "unter 1 %".into() } else { format!("{:.0} %", o.cpu_pct) }, TEXT);
                    let g = o.gpu_pct.map(|v| if v < 1.0 { "unter 1 %".to_string() } else { format!("{v:.0} %") }).unwrap_or_else(|| "–".into());
                    row(y + 40.0, "Grafikkarte (Spiel)", g, TEXT);
                    if let Some(e) = o.enc_pct.filter(|e| *e > 0.0) {
                        row(y + 60.0, "Video-Chip", format!("{e:.0} %"), if e > 85.0 { DANGER } else { TEXT });
                    }
                    let mb = if st.with_game.is_some() { o.mbit.max(1.0) } else { est_mbit(o) } * 60.0 / 8.0;
                    row(y + 80.0, "Größe", format!("ca. {:.0} MB/min", (mb / 10.0).round() * 10.0), TEXT);
                }
            }
            let br = Rect::from_min_size(Pos2::new(x, r.bottom() - 44.0), Vec2::new(cw - 32.0, 32.0));
            if active {
                pt.rect(br, cr(9.0), alpha(GREEN, 0.10), Stroke::new(1.0_f32, alpha(GREEN, 0.4)), StrokeKind::Inside);
                pt.text(br.center(), Align2::CENTER_CENTER, "✓ Aktiv", font(12.5, W::Semi), GREEN);
            } else if st.done && res.is_some_and(|o| o.error.is_none()) {
                let resp = ui.interact(br, ui.id().with(("bench_apply", k)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                paint_button(ui, br, &resp, &ButtonSpec::new("Übernehmen").kind(if rec { Btn::Primary } else { Btn::Normal }).small(), &app.grad);
                if resp.clicked() {
                    apply = Some(*p);
                }
            }
        }
        ui.add_space(8.0);
        let note = match (&st.with_game, st.done) {
            (Some(g), _) => format!("Gemessen mit {g} im Hintergrund."),
            (None, true) => "Kein Spiel lief beim Test – Größe ist geschätzt. „Grafikkarte (Spiel)“ = was deinem Spiel an Leistung fehlt, der Video-Chip ist ein extra Bauteil und kostet keine FPS.".into(),
            _ => String::new(),
        };
        if !note.is_empty() {
            ui.label(rt(note, 11.5, W::Regular, TEXT3));
        }
        ui.add_space(6.0);
    });
    if auto_toggle {
        let on = !auto;
        app.save(move |s| {
            s.auto_quality = on;
            s.auto_key.clear();
        });
        start = on;
    }
    if start {
        let st = Arc::new(Mutex::new(bench::State { step: "Startet …".into(), ..Default::default() }));
        app.bench = Some(st.clone());
        std::thread::spawn(move || crate::core::benchmark(st));
    }
    if let Some(p) = apply {
        if app.save(move |s| {
            s.fps = p.fps;
            s.quality = p.quality;
            s.max_height = p.max_height;
            s.auto_quality = false;
        }) {
            let extra = if app.settings.profiles.is_empty() { String::new() } else { " · Spielprofile behalten ihre eigenen Werte".into() };
            app.toast(format!("„{}“ übernommen", p.name), format!("{} FPS, Qualität {}{extra}", p.fps, quality_name(p.quality)), false);
        }
    }
}

fn tab_audio(app: &mut App, ui: &mut Ui) {
    let s = app.settings.clone();
    let grad = app.grad.clone();
    let mut act: Vec<Box<dyn FnOnce(&mut Settings)>> = Vec::new();
    let mut reload = false;
    let mut saved_dev: Option<String> = None;
    let (o, m) = crate::recorder::LEVELS.take();
    let running = app.status.running;
    let db = |v: f32| if v > 0.0 { ((20.0 * v.log10() + 60.0) / 60.0).clamp(0.0, 1.0) } else { 0.0 };
    app.meter.0 = db(o).max(app.meter.0 - 0.06);
    app.meter.1 = db(m).max(app.meter.1 - 0.06);
    let (mo, mm) = (app.meter.0, app.meter.1);
    let devs = app.devices.as_ref().map(|d| (d.outputs.clone(), d.inputs.clone(), d.default_output.clone(), d.default_input.clone()));
    let audio_now = if running { format!("gerade: {}", if app.status.audio.is_empty() { "wird verbunden …" } else { &app.status.audio }) } else { "Aufnahme läuft gerade nicht".into() };
    settings_card(ui, "Ton im Clip", false, |ui| {
        setting_row(ui, "Ton-Ausgabe (Spiel-Sound)", &format!("Der Sound dieses Geräts landet im Clip · {audio_now}"), false, true, |ui| {
            if icon_button(ui, "refresh", 30.0, "Geräteliste neu laden").clicked() {
                reload = true;
            }
            if let Some((outs, _, def, _)) = &devs {
                let mut opts = vec![(String::new(), format!("Windows-Standard{}", if def.is_empty() { String::new() } else { format!(" ({def})") }))];
                opts.extend(outs.iter().map(|n| (n.clone(), n.clone())));
                if !s.audio_output.is_empty() && !outs.contains(&s.audio_output) {
                    opts.push((s.audio_output.clone(), format!("{} (nicht angeschlossen)", s.audio_output)));
                }
                if let Some(v) = combo(ui, "out", &s.audio_output, &opts, 260.0) {
                    saved_dev = Some(if v.is_empty() { "Windows-Standard".into() } else { v.clone() });
                    act.push(Box::new(move |s| s.audio_output = v));
                }
            }
        });
        let mr = ui.cursor().min;
        setting_row(ui, "Spiel-Lautstärke im Clip", "100 % = so wie du es hörst · Balken zeigt den Pegel live", true, true, |ui| {
            let (nv, _) = slider(ui, "outvol", s.out_volume, 0, 200, 5, &grad);
            if let Some(v) = nv {
                act.push(Box::new(move |s| s.out_volume = v));
            }
        });
        meter(ui, Rect::from_min_size(mr + Vec2::new(18.0, 64.0), Vec2::new(220.0, 5.0)), mo, !running);
        divider(ui);
        setting_row(ui, "Mikrofon mit aufnehmen", "Wird in den Spielsound gemischt", false, true, |ui| {
            if toggle(ui, s.mic, &grad).clicked() {
                act.push(Box::new(|s| s.mic = !s.mic));
            }
        });
        setting_row(ui, "Mikrofon", "Welches Mikro aufgenommen wird", true, s.mic, |ui| {
            if let Some((_, ins, _, def)) = &devs {
                let mut opts = vec![(String::new(), format!("Windows-Standard{}", if def.is_empty() { String::new() } else { format!(" ({def})") }))];
                opts.extend(ins.iter().map(|n| (n.clone(), n.clone())));
                if !s.audio_input.is_empty() && !ins.contains(&s.audio_input) {
                    opts.push((s.audio_input.clone(), format!("{} (nicht angeschlossen)", s.audio_input)));
                }
                if let Some(v) = combo(ui, "in", &s.audio_input, &opts, 260.0) {
                    saved_dev = Some(if v.is_empty() { "Windows-Standard".into() } else { v.clone() });
                    act.push(Box::new(move |s| s.audio_input = v));
                }
            }
        });
        let mr = ui.cursor().min;
        setting_row(ui, "Mikro-Lautstärke im Clip", "Sprich kurz rein – der Balken sollte nicht ganz rot werden", true, s.mic, |ui| {
            let (nv, _) = slider(ui, "micvol", s.mic_volume, 0, 200, 5, &grad);
            if let Some(v) = nv {
                act.push(Box::new(move |s| s.mic_volume = v));
            }
        });
        if s.mic {
            meter(ui, Rect::from_min_size(mr + Vec2::new(18.0, 64.0), Vec2::new(220.0, 5.0)), mm, !running);
        }
        let nd = match s.mic_denoise {
            0 => "Aus – das Mikro wird unverändert aufgenommen",
            1 => "Normal – Lüfter, Rauschen und Brummen weg, Stimme bleibt natürlich",
            _ => "Stark – dazu sind zwischen den Worten auch Tastatur und Klicks stumm",
        };
        setting_row(ui, "Getrennte Tonspuren", "Spur 1 Spiel + Mikro, Spur 2 nur Spiel, Spur 3 nur Mikro – zum Schneiden", true, s.mic, |ui| {
            if toggle(ui, s.audio_tracks, &grad).clicked() {
                act.push(Box::new(|s| s.audio_tracks = !s.audio_tracks));
            }
        });
        setting_row(ui, "Rauschunterdrückung", nd, true, s.mic, |ui| {
            let labels: Vec<String> = vec!["Aus".into(), "Normal".into(), "Stark".into()];
            if let Some(i) = segmented(ui, &labels, Some(s.mic_denoise.min(2) as usize)) {
                act.push(Box::new(move |s| s.mic_denoise = i as u32));
            }
        });
    });
    for a in act {
        app.save(a);
    }
    if let Some(d) = saved_dev {
        app.toast("Ton-Gerät gespeichert", d, false);
    }
    if reload {
        app.load_devices();
        app.toast("Geräteliste wird aktualisiert", "", false);
    }
}

fn tab_feedback(app: &mut App, ui: &mut Ui) {
    let s = app.settings.clone();
    let grad = app.grad.clone();
    let mut act: Vec<Box<dyn FnOnce(&mut Settings)>> = Vec::new();
    let (mut test_sound, mut test_all, mut pick_sound) = (false, false, false);
    let mut vol_done = false;
    settings_card(ui, "Rückmeldung beim Speichern", false, |ui| {
        setting_row(ui, "Sound", "Kurzer Ton, wenn ein Clip gespeichert wurde", false, true, |ui| {
            if toggle(ui, s.sound, &grad).clicked() {
                act.push(Box::new(|s| s.sound = !s.sound));
            }
        });
        let desc = if s.sound_name == "custom" && !s.sound_file.is_empty() { format!("Eigener Sound: {} – nochmal klicken für eine andere Datei", s.sound_file) } else { "Oder nimm einen eigenen: MP3, WAV, OGG … (max. 3 Sekunden werden genutzt)".into() };
        setting_row(ui, "Welcher Sound", &desc, true, s.sound, |ui| {
            let names = ["pling", "ping", "chime", "click", "pop", "custom"];
            let custom = if s.sound_file.is_empty() { "Eigener …".to_string() } else { format!("♪ {}", if s.sound_file.chars().count() > 18 { format!("{}…", s.sound_file.chars().take(16).collect::<String>()) } else { s.sound_file.clone() }) };
            let labels: Vec<String> = vec!["Pling".into(), "Ping".into(), "Glocke".into(), "Klick".into(), "Pop".into(), custom];
            if let Some(i) = segmented(ui, &labels, names.iter().position(|n| *n == s.sound_name)) {
                let n = names[i];
                if n == "custom" {
                    if !s.sound_file.is_empty() && s.sound_name != "custom" {
                        act.push(Box::new(|s| s.sound_name = "custom".into()));
                        test_sound = true;
                    } else {
                        pick_sound = true;
                    }
                } else {
                    act.push(Box::new(move |s| s.sound_name = n.into()));
                    test_sound = true;
                }
            }
        });
        setting_row(ui, "Lautstärke", "Gilt für alle Sounds", true, s.sound, |ui| {
            if icon_button(ui, "sound", 30.0, "Anhören").clicked() {
                test_sound = true;
            }
            let (nv, done) = slider(ui, "sndvol", s.sound_volume, 10, 100, 10, &grad);
            if let Some(v) = nv {
                act.push(Box::new(move |s| s.sound_volume = v));
            }
            vol_done = done;
        });
        divider(ui);
        setting_row(ui, "Einblendung", "Kleiner transparenter Hinweis, auch im Spiel – taucht nicht in deinen Clips auf", false, true, |ui| {
            if toggle(ui, s.overlay, &grad).clicked() {
                act.push(Box::new(|s| s.overlay = !s.overlay));
            }
        });
        let pos = [("tl", "oben links"), ("tc", "oben in der Mitte"), ("tr", "oben rechts"), ("bl", "unten links"), ("bc", "unten in der Mitte"), ("br", "unten rechts")];
        let cur = pos.iter().find(|p| p.0 == s.overlay_pos).map(|p| p.1).unwrap_or("oben rechts");
        setting_row(ui, "Position", &format!("Erscheint {cur} – klick auf eine andere Stelle"), true, s.overlay, |ui| {
            if button(ui, ButtonSpec::new("Testen").kind(Btn::Ghost).small(), &app.grad).clicked() {
                test_all = true;
            }
            let (r, _) = ui.allocate_exact_size(Vec2::new(120.0, 68.0), Sense::hover());
            ui.painter().rect(r, cr(8.0), white(0.04), Stroke::new(1.0_f32, line2()), StrokeKind::Inside);
            for (k, (id, label)) in pos.iter().enumerate() {
                let (cx, cy) = (k % 3, k / 3);
                let pr = Rect::from_min_size(Pos2::new(r.left() + 6.0 + cx as f32 * 37.0, r.top() + 6.0 + cy as f32 * 30.0), Vec2::new(34.0, 26.0));
                let resp = ui.interact(pr, ui.id().with(("pos", id)), Sense::click()).on_hover_text(*label).on_hover_cursor(egui::CursorIcon::PointingHand);
                let on = s.overlay_pos == *id;
                let mark = Rect::from_center_size(pr.center(), Vec2::new(18.0, 6.0));
                if on {
                    grad_rect(ui.painter(), mark, 3.0, &app.grad, Color32::WHITE);
                } else {
                    ui.painter().rect_filled(mark, cr(3.0), if resp.hovered() { white(0.35) } else { white(0.14) });
                }
                if resp.clicked() {
                    let v = id.to_string();
                    act.push(Box::new(move |s| s.overlay_pos = v));
                    test_all = true;
                }
            }
        });
    });
    let changed = !act.is_empty();
    for a in act {
        app.save(a);
    }
    if pick_sound {
        app.pick_file(Pick::Sound);
    }
    if test_all {
        core().test_feedback(false);
    } else if test_sound || (vol_done && changed) {
        core().test_feedback(true);
    }
}

fn tab_keys(app: &mut App, ui: &mut Ui) {
    let s = app.settings.clone();
    let rec = app.hotkey_rec;
    let mut start: Option<&'static str> = None;
    let mut clear: Option<&'static str> = None;
    settings_card(ui, "Tastenkürzel", false, |ui| {
        for (field, title, desc, val) in [
            ("clip", "Clip speichern", "Klick drauf und drück die gewünschte Taste/Kombination", &s.hotkey_clip),
            ("temp", "Temp-Clip speichern", "Wie ein Clip, wird aber nach 24 Stunden automatisch gelöscht – zum kurz Zeigen", &s.hotkey_temp),
            ("toggle", "Puffer an/aus", "Optional – schaltet die Aufnahme im Hintergrund ein oder aus", &s.hotkey_toggle),
        ] {
            setting_row(ui, title, desc, false, true, |ui| {
                if field != "clip" && !val.is_empty() && icon_button(ui, "x", 30.0, "Entfernen").clicked() {
                    clear = Some(field);
                }
                let recording = rec == Some(field);
                let label_w = if recording { 230.0 } else if val.is_empty() { 150.0 } else { keycaps_width(ui, val, true) + 28.0 };
                let (r, resp) = ui.allocate_exact_size(Vec2::new(label_w.max(96.0), 42.0), Sense::click());
                let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Klicken zum Ändern");
                let p = ui.painter();
                if recording {
                    p.rect(r, cr(10.0), alpha(ACCENT, 0.15), Stroke::new(1.5_f32, ACCENT), StrokeKind::Inside);
                    p.text(r.center(), Align2::CENTER_CENTER, "Taste drücken … (Esc = Abbruch)", font(12.5, W::Semi), TEXT);
                } else {
                    let hov = resp.hovered();
                    if val.is_empty() {
                        p.rect(r, cr(10.0), alpha(ACCENT, if hov { 0.16 } else { 0.08 }), Stroke::new(1.0_f32, alpha(ACCENT, if hov { 0.9 } else { 0.55 })), StrokeKind::Inside);
                        p.text(r.center(), Align2::CENTER_CENTER, "+  Taste festlegen", font(13.0, W::Semi), TEXT);
                    } else {
                        p.rect(r, cr(10.0), if hov { Color32::from_rgb(38, 38, 44) } else { SOLID2 }, Stroke::new(1.0_f32, if hov { alpha(ACCENT, 0.7) } else { Color32::from_rgb(58, 58, 66) }), StrokeKind::Inside);
                        let kw = keycaps_width(ui, val, true);
                        keycaps(ui, Pos2::new(r.center().x - kw / 2.0, r.center().y), val, true, false);
                    }
                }
                if resp.clicked() {
                    start = Some(field);
                }
            });
            if field != "toggle" {
                divider(ui);
            }
        }
    });
    if let Some(f) = start {
        app.hotkey_rec = Some(f);
        app.hotkey_seen_up = false;
    }
    if let Some(f) = clear {
        if app.save(|s| if f == "temp" { s.hotkey_temp.clear() } else { s.hotkey_toggle.clear() }) {
            app.toast("Tastenkürzel entfernt", "", false);
        }
    }
}

fn tab_cloud(app: &mut App, ui: &mut Ui) {
    let mut connect = false;
    let ok = app.account.clone();
    let err = app.conn_error.clone();
    let connecting = app.connecting;
    let grad = app.grad.clone();
    let (mut url, mut token) = (std::mem::take(&mut app.url_edit), std::mem::take(&mut app.token_edit));
    settings_card(ui, "Cloud & Teilen", true, |ui| {
        let field = |ui: &mut Ui, v: &mut String, hint: &str, pw: bool| {
            ui.add_sized(
                Vec2::new(300.0, 36.0),
                egui::TextEdit::singleline(v).hint_text(rt(hint, 13.0, W::Regular, TEXT3)).password(pw).font(font(13.0, W::Regular)).margin(Vec2::new(10.0, 9.0)),
            );
        };
        setting_row(ui, "Server-Adresse", "Die Domain deines Clips-Flow-Servers", false, true, |ui| field(ui, &mut url, "https://clips.deinedomain.de", false));
        divider(ui);
        setting_row(ui, "Zugangsschlüssel", "Bekommst du vom Server-Admin", false, true, |ui| field(ui, &mut token, "••••••••••••••••", true));
        divider(ui);
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let (c, t) = match (&ok, err.is_empty()) {
                (Some(a), _) => (GREEN, format!("Verbunden als {}", a.name)),
                (None, false) => (REC, err.clone()),
                _ => (TEXT3, "Nicht verbunden".into()),
            };
            let (r, _) = ui.allocate_exact_size(Vec2::new(10.0, 20.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 4.0, c);
            ui.label(rt(t, 12.5, W::Semi, if ok.is_some() { GREEN } else if !err.is_empty() { DANGER } else { TEXT2 }));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let b = ButtonSpec::new(if connecting { "Verbinde …" } else { "Verbinden" }).kind(Btn::Primary).enabled(!connecting);
                if button(ui, b, &grad).clicked() {
                    connect = true;
                }
            });
        });
        ui.add_space(10.0);
    });
    if connect {
        let (u, t) = (url.trim().trim_end_matches('/').to_string(), token.trim().to_string());
        if app.save(|s| {
            s.server_url = u;
            s.token = t;
        }) {
            app.connecting = true;
            app.conn_error.clear();
            app.refresh_account(false);
        }
    }
    app.url_edit = url;
    app.token_edit = token;
}

fn tab_general(app: &mut App, ui: &mut Ui) {
    let s = app.settings.clone();
    let grad = app.grad.clone();
    let mut act: Vec<Box<dyn FnOnce(&mut Settings)>> = Vec::new();
    let (mut open_dir, mut change_dir, mut check) = (false, false, false);
    let dir = core().clip_dir().to_string_lossy().into_owned();
    settings_card(ui, "Speicher", false, |ui| {
        setting_row(ui, "Speicherort", "", false, true, |ui| {
            if button(ui, ButtonSpec::new("Ändern"), &grad).clicked() {
                change_dir = true;
            }
            if button(ui, ButtonSpec::new("Öffnen").kind(Btn::Ghost), &grad).clicked() {
                open_dir = true;
            }
        });
        ui.add_space(-14.0);
        ui.label(RichText::new(&dir).font(mono(12.0)).color(TEXT3));
        ui.add_space(12.0);
    });
    let has_update = core().update.lock().unwrap().is_some();
    settings_card(ui, "Über Clips Flow", false, |ui| {
        let desc = if app.upd_status.is_empty() { "Updates kommen automatisch von clips.smokey.gripe".to_string() } else { app.upd_status.clone() };
        setting_row(ui, &format!("Version {}", crate::paths::VERSION), &desc, false, true, |ui| {
            if has_update {
                if button(ui, ButtonSpec::new("Update ansehen").kind(Btn::Primary), &grad).clicked() {
                    app.upd = Some(UpdModal { step: UpdStep::Ready, error: String::new(), progress: Arc::new((AtomicU64::new(0), AtomicU64::new(0))), started: Instant::now() });
                }
            } else if button(ui, ButtonSpec::new("Nach Updates suchen"), &grad).clicked() {
                check = true;
            }
        });
    });
    settings_card(ui, "Start", false, |ui| {
        setting_row(ui, "Mit Windows starten", "Clips Flow startet automatisch, wenn du dich anmeldest", false, true, |ui| {
            if toggle(ui, s.autostart, &grad).clicked() {
                act.push(Box::new(|s| s.autostart = !s.autostart));
            }
        });
        setting_row(ui, "Minimiert starten", "Nur im Tray, ohne Fenster – spart Arbeitsspeicher. Die Aufnahme läuft trotzdem.", true, s.autostart, |ui| {
            if toggle(ui, s.start_minimized, &grad).clicked() {
                act.push(Box::new(|s| s.start_minimized = !s.start_minimized));
            }
        });
    });
    settings_card(ui, "Hintergrund", false, |ui| {
        setting_row(ui, "Fenster schließen = Tray", "Clips Flow läuft nach dem Schließen unsichtbar weiter (Rechtsklick aufs Tray-Icon → Beenden). Ohne Fenster wird keine Grafik gezeichnet.", false, true, |_| {});
    });
    for a in act {
        app.save(a);
    }
    if open_dir {
        crate::shell::open(&dir);
    }
    if change_dir {
        app.pick_file(Pick::Dir);
    }
    if check {
        app.upd_status = "Suche nach Updates …".into();
        app.bg(|| Msg::UpdCheck(crate::updates::check(), true));
    }
}

fn pos_picker(ui: &mut Ui, id: &str, current: &str, grad: &TextureHandle) -> Option<String> {
    let pos = [("tl", "oben links"), ("tc", "oben Mitte"), ("tr", "oben rechts"), ("bl", "unten links"), ("bc", "unten Mitte"), ("br", "unten rechts")];
    let (r, _) = ui.allocate_exact_size(Vec2::new(120.0, 68.0), Sense::hover());
    ui.painter().rect(r, cr(8.0), white(0.04), Stroke::new(1.0_f32, line2()), StrokeKind::Inside);
    let mut out = None;
    for (k, (p, label)) in pos.iter().enumerate() {
        let (cx, cy) = (k % 3, k / 3);
        let pr = Rect::from_min_size(Pos2::new(r.left() + 6.0 + cx as f32 * 37.0, r.top() + 6.0 + cy as f32 * 30.0), Vec2::new(34.0, 26.0));
        let resp = ui.interact(pr, ui.id().with((id, p)), Sense::click()).on_hover_text(*label).on_hover_cursor(egui::CursorIcon::PointingHand);
        let mark = Rect::from_center_size(pr.center(), Vec2::new(18.0, 6.0));
        if current == *p {
            grad_rect(ui.painter(), mark, 3.0, grad, Color32::WHITE);
        } else {
            ui.painter().rect_filled(mark, cr(3.0), if resp.hovered() { white(0.35) } else { white(0.14) });
        }
        if resp.clicked() {
            out = Some(p.to_string());
        }
    }
    out
}

fn preview_place(screen: Rect, pos: &str, w: f32, h: f32) -> Rect {
    let m = screen.height() * 0.025;
    let x = match pos.as_bytes().get(1) {
        Some(b'l') => screen.left() + m,
        Some(b'c') => screen.center().x - w / 2.0,
        _ => screen.right() - w - m,
    };
    let y = if pos.starts_with('t') { screen.top() + m } else { screen.bottom() - h - m };
    Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h))
}

fn tab_clip(app: &mut App, ui: &mut Ui) {
    let s = app.settings.clone();
    let grad = app.grad.clone();
    let mut act: Vec<Box<dyn FnOnce(&mut Settings)>> = Vec::new();
    if app.cameras.is_none() {
        app.cameras = Some(Vec::new());
        app.bg(|| Msg::Cameras(crate::native::camera::list()));
    }
    let cams = app.cameras.clone().unwrap_or_default();

    let w = ui.available_width();
    let (row, _) = ui.allocate_exact_size(Vec2::new(w, 210.0), Sense::hover());
    card(ui.painter(), row, 16.0);
    let screen = Rect::from_min_size(row.min + Vec2::new(20.0, 18.0), Vec2::new(174.0 * 16.0 / 9.0, 174.0));
    let p = ui.painter();
    p.rect(screen, cr(10.0), Color32::from_rgb(14, 14, 24), Stroke::new(1.0_f32, line2()), StrokeKind::Inside);
    glow(&p.with_clip_rect(screen), Rect::from_center_size(screen.center(), screen.size() * 0.8), 60.0, alpha(ACCENT, 0.12), 60.0);
    p.text(screen.center(), Align2::CENTER_CENTER, "Dein Spiel", font(12.0, W::Semi), TEXT3);
    let sh = screen.height();
    if s.facecam {
        let frac = match s.cam_size { 1 => 0.20, 3 => 0.34, _ => 0.26 };
        let ch = sh * frac;
        let cw = if s.cam_shape == "circle" { ch } else { ch * 16.0 / 9.0 };
        let r = preview_place(screen, &s.cam_pos, cw, ch);
        let rad = if s.cam_shape == "circle" { ch / 2.0 } else { ch * 0.12 };
        p.rect(r, cr(rad), alpha(ACCENT, 0.35), Stroke::new(1.0_f32, white(0.4)), StrokeKind::Inside);
        icon_at(ui, "rec", r.center(), (ch * 0.4).min(18.0), Color32::WHITE);
    }
    if s.input_overlay {
        let u = sh * 0.034;
        let (pw, ph) = (u * 0.84 + 5.5 * u + u * 0.56 + u * 0.7 + 2.4 * u, u * 0.84 + 4.0 * u + u * 0.42);
        let r = preview_place(screen, &s.input_pos, pw, ph);
        p.rect(r, cr(u * 0.45), Color32::from_rgba_unmultiplied(8, 8, 14, 90), Stroke::new(1.0_f32, alpha(ACCENT, 0.35)), StrokeKind::Inside);
        for row_i in 0..4 {
            for k in 0..5 {
                if row_i == 3 && k > 1 {
                    continue;
                }
                let kw = if k == 0 { 1.5 * u } else if row_i == 3 { 4.0 * u + 0.42 * u } else { u };
                let x = r.left() + u * 0.42 + if k == 0 { 0.0 } else { 1.5 * u + u * 0.12 + (k - 1) as f32 * (u + u * 0.12) };
                let kr = Rect::from_min_size(Pos2::new(x, r.top() + u * 0.42 + row_i as f32 * (u * 1.14)), Vec2::new(kw, u));
                let on = row_i == 0 && k == 2;
                if on {
                    grad_rect(p, kr, u * 0.2, &grad, Color32::WHITE);
                } else {
                    p.rect_filled(kr, cr(u * 0.2), white(0.1));
                }
            }
        }
        let mr = Rect::from_min_size(Pos2::new(r.right() - u * 0.42 - 2.4 * u, r.top() + u * 0.42), Vec2::new(2.4 * u, 4.0 * u + u * 0.42));
        p.rect(mr, cr(1.2 * u), white(0.08), Stroke::new(1.0_f32, white(0.16)), StrokeKind::Inside);
        let rc = Pos2::new(mr.center().x, mr.top() + mr.height() * 0.69);
        p.circle_stroke(rc, mr.width() * 0.3, Stroke::new(1.0_f32, white(0.25)));
        p.circle_filled(rc + Vec2::new(mr.width() * 0.15, -mr.width() * 0.08), u * 0.18, ACCENT_HI);
    }
    let tx = screen.right() + 22.0;
    p.text(Pos2::new(tx, row.top() + 34.0), Align2::LEFT_CENTER, "Im Clip eingeblendet", font(15.0, W::Black), TEXT);
    let info = ui.fonts(|f| {
        f.layout(
            "Facecam und Tastatur/Maus werden direkt ins Video gezeichnet – auf der Grafikkarte, sauber und scharf.\n\nSind beide aus, läuft die Aufnahme genau wie vorher: keine Kamera, kein Abfragen der Tasten, keine zusätzliche Last.".into(),
            font(12.5, W::Regular),
            TEXT2,
            (row.right() - tx - 20.0).max(120.0),
        )
    });
    ui.painter().galley(Pos2::new(tx, row.top() + 54.0), info, TEXT2);
    ui.add_space(14.0);

    settings_card(ui, "Facecam", false, |ui| {
        setting_row(ui, "Facecam im Clip", "Dein Webcam-Bild in einer Ecke – die Kamera läuft nur, solange das an ist", false, true, |ui| {
            if toggle(ui, s.facecam, &grad).clicked() {
                act.push(Box::new(|s| s.facecam = !s.facecam));
            }
        });
        setting_row(ui, "Kamera", if cams.is_empty() { "Keine Kamera gefunden" } else { "Welche Webcam benutzt wird" }, true, s.facecam, |ui| {
            let mut opts = vec![(String::new(), format!("Automatisch{}", cams.first().map(|c| format!(" ({c})")).unwrap_or_default()))];
            opts.extend(cams.iter().map(|c| (c.clone(), c.clone())));
            if let Some(v) = combo(ui, "cam", &s.cam_device, &opts, 260.0) {
                act.push(Box::new(move |s| s.cam_device = v));
            }
        });
        setting_row(ui, "Position", "Wo die Facecam im Clip sitzt", true, s.facecam, |ui| {
            if let Some(v) = pos_picker(ui, "campos", &s.cam_pos, &grad) {
                act.push(Box::new(move |s| s.cam_pos = v));
            }
        });
        setting_row(ui, "Größe", "", true, s.facecam, |ui| {
            let labels: Vec<String> = vec!["Klein".into(), "Mittel".into(), "Groß".into()];
            if let Some(i) = segmented(ui, &labels, Some((s.cam_size.clamp(1, 3) - 1) as usize)) {
                act.push(Box::new(move |s| s.cam_size = i as u32 + 1));
            }
        });
        setting_row(ui, "Form", "", true, s.facecam, |ui| {
            let labels: Vec<String> = vec!["Abgerundet".into(), "Kreis".into()];
            if let Some(i) = segmented(ui, &labels, Some(if s.cam_shape == "circle" { 1 } else { 0 })) {
                act.push(Box::new(move |s| s.cam_shape = if i == 1 { "circle".into() } else { "round".into() }));
            }
        });
        setting_row(ui, "Rahmen-Stil", "Neon-Verlauf, HUD-Klammern oder schlichter Rand", true, s.facecam, |ui| {
            let labels: Vec<String> = vec!["Neon".into(), "HUD".into(), "Clean".into()];
            if let Some(i) = segmented(ui, &labels, Some((s.cam_style.clamp(1, 3) - 1) as usize)) {
                act.push(Box::new(move |s| s.cam_style = i as u32 + 1));
            }
        });
    });
    settings_card(ui, "Tastatur & Maus", false, |ui| {
        setting_row(ui, "Tasten im Clip zeigen", "WASD, C, V, Leertaste, Shift, Strg, Alt und Maustasten leuchten live auf – dazu ein Rad, das zeigt, wohin du die Maus bewegst", false, true, |ui| {
            if toggle(ui, s.input_overlay, &grad).clicked() {
                act.push(Box::new(|s| s.input_overlay = !s.input_overlay));
            }
        });
        setting_row(ui, "Position", "Wo die Tasten im Clip sitzen", true, s.input_overlay, |ui| {
            if let Some(v) = pos_picker(ui, "inpos", &s.input_pos, &grad) {
                act.push(Box::new(move |s| s.input_pos = v));
            }
        });
        setting_row(ui, "Stil", "Neon-HUD, Glas-Tastatur oder schwebende Streamer-Tasten", true, s.input_overlay, |ui| {
            let labels: Vec<String> = vec!["Neon".into(), "Glas".into(), "Streamer".into()];
            if let Some(i) = segmented(ui, &labels, Some((s.input_style.clamp(1, 3) - 1) as usize)) {
                act.push(Box::new(move |s| s.input_style = i as u32 + 1));
            }
        });
    });
    for a in act {
        app.save(a);
    }
}

pub fn modals(app: &mut App, ctx: &egui::Context) {
    if app.confirm.is_some() {
        confirm_modal(app, ctx);
    }
    if app.share.is_some() {
        share_modal(app, ctx);
    }
    if app.rename.is_some() {
        rename_modal(app, ctx);
    }
    if app.clip_menu.is_some() {
        clip_menu(app, ctx);
    }
    if app.upd.is_some() {
        update_modal(app, ctx);
    }
}

fn modal_window(ctx: &egui::Context, id: &str, size: Vec2, body: impl FnOnce(&mut Ui, Rect)) -> bool {
    let screen = ctx.screen_rect();
    let r = Rect::from_center_size(screen.center(), size);
    egui::Area::new(egui::Id::new(id)).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        ui.set_clip_rect(screen);
        let bd = ui.allocate_rect(screen, Sense::click());
        let p = ui.painter();
        p.rect_filled(screen, 0.0, Color32::from_rgba_unmultiplied(4, 4, 8, 190));
        glow(p, r.translate(Vec2::new(0.0, 20.0)), 22.0, Color32::from_black_alpha(160), 40.0);
        p.rect(r, cr(22.0), Color32::from_rgb(18, 18, 30), Stroke::new(1.0_f32, line2()), StrokeKind::Inside);
        ui.interact(r, egui::Id::new((id, "win")), Sense::click());
        body(ui, r);
        bd.clicked() && !bd.interact_pointer_pos().map(|p| r.contains(p)).unwrap_or(false)
    })
    .inner
}
fn close_x(ui: &mut Ui, r: Rect, id: &str) -> bool {
    let xr = Rect::from_min_size(Pos2::new(r.right() - 44.0, r.top() + 12.0), Vec2::splat(32.0));
    let resp = ui.interact(xr, egui::Id::new((id, "x")), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(xr, cr(9.0), white(0.08));
    }
    icon_at(ui, "x", xr.center(), 16.0, if resp.hovered() { TEXT } else { TEXT2 });
    resp.clicked()
}

fn confirm_modal(app: &mut App, ctx: &egui::Context) {
    let text = app.confirm.as_ref().map(|c| c.text.clone()).unwrap_or_default();
    let (mut yes, mut no) = (false, false);
    no |= modal_window(ctx, "confirm", Vec2::new(420.0, 200.0), |ui, r| {
        let p = ui.painter();
        let ic = Rect::from_center_size(Pos2::new(r.left() + 46.0, r.top() + 50.0), Vec2::splat(40.0));
        p.rect_filled(ic, cr(12.0), alpha(REC, 0.15));
        icon(ui, "trash", Rect::from_center_size(ic.center(), Vec2::splat(20.0)), DANGER);
        ui.painter().text(Pos2::new(r.left() + 80.0, r.top() + 50.0), Align2::LEFT_CENTER, "Wirklich löschen?", font(16.0, W::Black), TEXT);
        let g = ui.fonts(|f| f.layout(text.clone(), font(13.0, W::Regular), TEXT2, r.width() - 56.0));
        ui.painter().galley(Pos2::new(r.left() + 28.0, r.top() + 84.0), g, TEXT2);
        let b1 = ButtonSpec::new("Löschen").icon("trash").kind(Btn::DangerSolid);
        let b2 = ButtonSpec::new("Abbrechen").kind(Btn::Ghost);
        let w1 = button_width(ui, &b1);
        let r1 = Rect::from_min_size(Pos2::new(r.right() - 24.0 - w1, r.bottom() - 62.0), Vec2::new(w1, 38.0));
        let w2 = button_width(ui, &b2);
        let r2 = Rect::from_min_size(Pos2::new(r1.left() - 10.0 - w2, r1.top()), Vec2::new(w2, 38.0));
        let resp1 = ui.interact(r1, egui::Id::new("cf-yes"), Sense::click());
        let resp2 = ui.interact(r2, egui::Id::new("cf-no"), Sense::click());
        paint_button(ui, r1, &resp1, &b1, &app.grad);
        paint_button(ui, r2, &resp2, &b2, &app.grad);
        yes = resp1.clicked();
        no |= resp2.clicked();
    });
    if ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
        yes = true;
    }
    if yes {
        let c = app.confirm.take().unwrap();
        match c.action {
            ConfirmAction::DeleteClip(p) => {
                app.player = None;
                match core().delete_clip(&p) {
                    Ok(()) => app.toast("Clip gelöscht", "", false),
                    Err(e) => app.toast("Löschen fehlgeschlagen", e, true),
                }
                app.load_clips();
                app.show(View::Clips);
            }
            ConfirmAction::DeleteSelected(paths) => {
                let n = paths.len();
                let failed = paths.iter().filter(|p| core().delete_clip(p).is_err()).count();
                app.selected.clear();
                app.load_clips();
                if failed > 0 {
                    app.toast(format!("{} gelöscht, {failed} fehlgeschlagen", n - failed), "Clip evtl. gerade geöffnet?", true);
                } else {
                    app.toast(if n == 1 { "Clip gelöscht".into() } else { format!("{n} Clips gelöscht") }, "", false);
                }
            }
        }
    } else if no {
        app.confirm = None;
    }
}

fn share_modal(app: &mut App, ctx: &egui::Context) {
    let step = app.share.as_ref().map(|s| s.step).unwrap_or(ShareStep::Ready);
    let mut close = false;
    let (mut upload, mut copy, mut open) = (false, false, false);
    let acc = app.account.clone();
    let grad = app.grad.clone();
    let gid = app.share.as_ref().map(|s| if s.game_id.is_empty() { app.game_id_by_name(&s.game) } else { s.game_id.clone() }).unwrap_or_default();
    let g = app.game_of(&gid);
    let thumb = app.share.as_ref().and_then(|s| s.thumb.clone());
    let thumb_tex = thumb.and_then(|t| app.thumbs.get(ctx, std::path::Path::new(&t)));
    let outside = modal_window(ctx, "share", Vec2::new(480.0, 470.0), |ui, r| {
        let Some(s) = app.share.as_mut() else { return };
        let art_r = Rect::from_min_size(r.min, Vec2::new(r.width(), 170.0));
        art(ui, art_r, &g, 22.0, true);
        if let Some(t) = &thumb_tex {
            ui.painter().add(Shape::Rect(egui::epaint::RectShape::filled(art_r, CornerRadius { nw: 22, ne: 22, sw: 0, se: 0 }, Color32::WHITE).with_texture(t.id(), Rect::from_min_max(Pos2::new(0.0, 0.1), Pos2::new(1.0, 0.9)))));
        }
        if step != ShareStep::Uploading && close_x(ui, r, "share") {
            close = true;
        }
        let x = r.left() + 28.0;
        let mut y = art_r.bottom() + 24.0;
        ui.painter().text(Pos2::new(x, y), Align2::LEFT_CENTER, "LINK ERSTELLEN", font(11.0, W::Black), Color32::from_rgb(200, 170, 255));
        y += 16.0;
        let er = Rect::from_min_size(Pos2::new(x - 4.0, y), Vec2::new(r.width() - 52.0, 36.0));
        ui.put(er, egui::TextEdit::singleline(&mut s.title).frame(false).font(font(20.0, W::Black)).text_color(TEXT).margin(Vec2::new(4.0, 4.0)));
        y += 42.0;
        let file = std::path::Path::new(&s.path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        ui.painter().text(Pos2::new(x, y), Align2::LEFT_CENTER, file, font(12.0, W::Regular), TEXT3);
        y += 22.0;
        let bw = r.width() - 56.0;
        match s.step {
            ShareStep::Ready => {
                let b = ButtonSpec::new("Hochladen & Link erstellen").icon("upload").kind(Btn::Primary).large().wide(bw);
                let br = Rect::from_min_size(Pos2::new(x, y), Vec2::new(bw, 48.0));
                let resp = ui.interact(br, egui::Id::new("sh-up"), Sense::click());
                paint_button(ui, br, &resp, &b, &grad);
                upload = resp.clicked();
            }
            ShareStep::Uploading => {
                let (sent, total) = (s.progress.0.load(Ordering::Relaxed), s.progress.1.load(Ordering::Relaxed));
                let pct = if total > 0 { sent as f32 / total as f32 } else { 0.0 };
                let secs = s.started.elapsed().as_secs_f64();
                ui.painter().text(Pos2::new(x, y + 10.0), Align2::LEFT_CENTER, format!("{} %", (pct * 100.0).round()), font(18.0, W::Black), TEXT);
                let detail = if total > 0 { format!("{} / {} · {}/s", fmt_size(sent), fmt_size(total), fmt_size(if secs > 0.0 { (sent as f64 / secs) as u64 } else { 0 })) } else { "Verbinde …".into() };
                ui.painter().text(Pos2::new(r.right() - 28.0, y + 10.0), Align2::RIGHT_CENTER, detail, font(12.0, W::Regular), TEXT3);
                let bar = Rect::from_min_size(Pos2::new(x, y + 32.0), Vec2::new(bw, 8.0));
                ui.painter().rect_filled(bar, cr(4.0), white(0.08));
                grad_rect(ui.painter(), Rect::from_min_size(bar.min, Vec2::new(bw * pct.max(0.01), 8.0)), 4.0, &grad, Color32::WHITE);
            }
            ShareStep::Done => {
                let lr = Rect::from_min_size(Pos2::new(x, y), Vec2::new(bw, 42.0));
                ui.painter().rect(lr, cr(10.0), white(0.04), Stroke::new(1.0_f32, alpha(ACCENT, 0.4)), StrokeKind::Inside);
                let lf = font(12.5, W::Semi);
                let t = ellipsize(ui, &s.link, &lf, bw - 130.0);
                ui.painter().text(Pos2::new(lr.left() + 12.0, lr.center().y), Align2::LEFT_CENTER, t, lf, Color32::from_rgb(200, 170, 255));
                let cb = ButtonSpec::new("Kopieren").kind(Btn::Primary).small();
                let cw = button_width(ui, &cb);
                let cr_ = Rect::from_min_size(Pos2::new(lr.right() - cw - 5.0, lr.top() + 5.0), Vec2::new(cw, 32.0));
                let resp = ui.interact(cr_, egui::Id::new("sh-copy"), Sense::click());
                paint_button(ui, cr_, &resp, &cb, &grad);
                copy = resp.clicked();
                let ob = ButtonSpec::new("Im Browser öffnen").kind(Btn::Ghost).wide(bw);
                let or = Rect::from_min_size(Pos2::new(x, y + 50.0), Vec2::new(bw, 38.0));
                let resp = ui.interact(or, egui::Id::new("sh-open"), Sense::click());
                paint_button(ui, or, &resp, &ob, &grad);
                open = resp.clicked();
            }
            ShareStep::Error => {
                let g = ui.fonts(|f| f.layout(s.error.clone(), font(12.5, W::Semi), DANGER, bw));
                let h = g.size().y;
                ui.painter().galley(Pos2::new(x, y), g, DANGER);
                let b = ButtonSpec::new("Nochmal versuchen").wide(bw);
                let br = Rect::from_min_size(Pos2::new(x, y + h + 10.0), Vec2::new(bw, 42.0));
                let resp = ui.interact(br, egui::Id::new("sh-retry"), Sense::click());
                paint_button(ui, br, &resp, &b, &grad);
                upload = resp.clicked();
            }
        }
        if let Some(a) = &acc {
            let qy = r.bottom() - 34.0;
            ui.painter().text(Pos2::new(x, qy), Align2::LEFT_CENTER, format!("Cloud: {} von {} belegt", fmt_size(a.used), fmt_size(a.quota)), font(11.5, W::Regular), TEXT3);
            let bar = Rect::from_min_size(Pos2::new(r.right() - 28.0 - 140.0, qy - 3.0), Vec2::new(140.0, 6.0));
            ui.painter().rect_filled(bar, cr(3.0), white(0.08));
            let pct = (a.used as f32 / a.quota.max(1) as f32).min(1.0);
            grad_rect(ui.painter(), Rect::from_min_size(bar.min, Vec2::new(140.0 * pct.max(0.01), 6.0)), 3.0, &grad, Color32::WHITE);
        }
    });
    close |= outside && step != ShareStep::Uploading;
    if upload {
        app.start_upload();
    }
    if copy {
        if let Some(s) = &app.share {
            ctx.copy_text(s.link.clone());
            let l = s.link.clone();
            app.toast_icon("Link kopiert", l, false, "copy");
        }
    }
    if open {
        if let Some(s) = &app.share {
            crate::shell::open(&s.link);
        }
    }
    if step == ShareStep::Uploading {
        ctx.request_repaint_after(Duration::from_millis(100));
    }
    if close {
        app.share = None;
    }
}

fn update_modal(app: &mut App, ctx: &egui::Context) {
    let info = core().update.lock().unwrap().clone().unwrap_or_default();
    let step = app.upd.as_ref().map(|u| u.step).unwrap_or(UpdStep::Ready);
    let busy = matches!(step, UpdStep::Loading | UpdStep::Installing);
    let mut close = false;
    let mut install = false;
    let grad = app.grad.clone();
    let logo = app.logo.clone();
    let notes_g = ctx.fonts(|f| f.layout(info.notes.clone(), font(13.0, W::Regular), TEXT2, 380.0));
    let notes_h = if info.notes.trim().is_empty() { 0.0 } else { notes_g.size().y.min(160.0) };
    let outside = modal_window(ctx, "upd", Vec2::new(440.0, 330.0 + notes_h), |ui, r| {
        let Some(u) = app.upd.as_mut() else { return };
        if !busy && close_x(ui, r, "upd") {
            close = true;
        }
        let lc = Pos2::new(r.center().x, r.top() + 72.0);
        glow(ui.painter(), Rect::from_center_size(lc, Vec2::splat(90.0)), 45.0, alpha(ACCENT, 0.45), 40.0);
        if let Some(l) = &logo {
            ui.painter().image(l.id(), Rect::from_center_size(lc, Vec2::splat(84.0)), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        }
        let kicker = match u.step {
            UpdStep::Ready => "UPDATE VERFÜGBAR",
            UpdStep::Loading => "WIRD HERUNTERGELADEN",
            UpdStep::Installing => "FAST FERTIG",
            UpdStep::Error => "HAT NICHT GEKLAPPT",
        };
        let mut y = r.top() + 138.0;
        ui.painter().text(Pos2::new(r.center().x, y), Align2::CENTER_CENTER, kicker, font(11.0, W::Black), Color32::from_rgb(200, 170, 255));
        y += 26.0;
        ui.painter().text(Pos2::new(r.center().x, y), Align2::CENTER_CENTER, format!("Clips Flow {}", info.version), font(22.0, W::Black), TEXT);
        y += 24.0;
        ui.painter().text(Pos2::new(r.center().x, y), Align2::CENTER_CENTER, format!("Du hast gerade {}", crate::paths::VERSION), font(12.5, W::Regular), TEXT3);
        y += 18.0;
        if notes_h > 0.0 {
            let nr = Rect::from_min_size(Pos2::new(r.center().x - 200.0, y), Vec2::new(400.0, notes_h + 20.0));
            ui.painter().rect(nr, cr(12.0), white(0.03), Stroke::new(1.0_f32, line()), StrokeKind::Inside);
            ui.painter().with_clip_rect(nr.shrink(4.0)).galley(nr.min + Vec2::new(10.0, 10.0), notes_g.clone(), TEXT2);
            y += notes_h + 32.0;
        }
        let bw = r.width() - 56.0;
        let x = r.left() + 28.0;
        match u.step {
            UpdStep::Ready | UpdStep::Error => {
                if u.step == UpdStep::Error {
                    ui.painter().text(Pos2::new(r.center().x, y), Align2::CENTER_CENTER, ellipsize(ui, &u.error, &font(12.5, W::Semi), bw), font(12.5, W::Semi), DANGER);
                    y += 20.0;
                }
                let b = ButtonSpec::new(if u.step == UpdStep::Error { "Nochmal versuchen" } else { "Jetzt aktualisieren" }).icon("download").kind(Btn::Primary).large().wide(bw);
                let br = Rect::from_min_size(Pos2::new(x, y), Vec2::new(bw, 48.0));
                let resp = ui.interact(br, egui::Id::new("upd-go"), Sense::click());
                paint_button(ui, br, &resp, &b, &grad);
                install = resp.clicked();
                if u.step == UpdStep::Ready {
                    let b2 = ButtonSpec::new("Später").kind(Btn::Ghost).wide(bw);
                    let br2 = Rect::from_min_size(Pos2::new(x, y + 54.0), Vec2::new(bw, 38.0));
                    let resp2 = ui.interact(br2, egui::Id::new("upd-later"), Sense::click());
                    paint_button(ui, br2, &resp2, &b2, &grad);
                    close |= resp2.clicked();
                }
            }
            UpdStep::Loading | UpdStep::Installing => {
                let (got, total) = (u.progress.0.load(Ordering::Relaxed), u.progress.1.load(Ordering::Relaxed));
                let pct = if total > 0 { (got as f32 / total as f32).min(1.0) } else { 0.0 };
                if pct >= 1.0 {
                    u.step = UpdStep::Installing;
                }
                let bar = Rect::from_min_size(Pos2::new(x, y + 8.0), Vec2::new(bw, 8.0));
                ui.painter().rect_filled(bar, cr(4.0), white(0.08));
                if u.step == UpdStep::Installing {
                    let t = u.started.elapsed().as_secs_f32();
                    let seg = bw * 0.35;
                    let pos = ((t * 0.7).fract() * (bw + seg)) - seg;
                    let a = (bar.left() + pos).max(bar.left());
                    let e = (bar.left() + pos + seg).min(bar.right());
                    if e > a {
                        grad_rect(ui.painter(), Rect::from_min_max(Pos2::new(a, bar.top()), Pos2::new(e, bar.bottom())), 4.0, &grad, Color32::WHITE);
                    }
                    ui.painter().text(Pos2::new(x, y + 34.0), Align2::LEFT_CENTER, "Wird installiert …", font(13.0, W::Bold), TEXT);
                    ui.painter().text(Pos2::new(r.right() - 28.0, y + 34.0), Align2::RIGHT_CENTER, "Clips Flow startet gleich neu", font(12.0, W::Regular), TEXT3);
                } else {
                    grad_rect(ui.painter(), Rect::from_min_size(bar.min, Vec2::new(bw * pct.max(0.01), 8.0)), 4.0, &grad, Color32::WHITE);
                    let secs = u.started.elapsed().as_secs_f64();
                    ui.painter().text(Pos2::new(x, y + 34.0), Align2::LEFT_CENTER, format!("{} %", (pct * 100.0).round()), font(13.0, W::Bold), TEXT);
                    let detail = if total > 0 { format!("{} / {} · {}/s", fmt_size(got), fmt_size(total), fmt_size(if secs > 0.0 { (got as f64 / secs) as u64 } else { 0 })) } else { "Verbinde …".into() };
                    ui.painter().text(Pos2::new(r.right() - 28.0, y + 34.0), Align2::RIGHT_CENTER, detail, font(12.0, W::Regular), TEXT3);
                }
                ui.ctx().request_repaint_after(Duration::from_millis(30));
            }
        }
    });
    close |= outside && !busy;
    if install {
        app.start_update();
    }
    if close {
        app.upd = None;
    }
}

fn profile_summary(p: &crate::settings::GameProfile) -> String {
    format!("{} FPS · {} · {}", p.fps, if p.capture_game { "Nur Spiel" } else { "Monitor" }, if p.audio_tracks { "3 Tonspuren" } else { "1 Tonspur" })
}

fn profile_item(ui: &mut Ui, id: &str, game: Option<Game>, title: &str, sub: &str, active: bool, live: bool) -> bool {
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 58.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = ui.painter();
    let _ = id;
    if active {
        p.rect(r, cr(14.0), Color32::from_rgb(38, 24, 62), Stroke::new(1.0_f32, alpha(ACCENT, 0.7)), StrokeKind::Inside);
    } else {
        p.rect(r, cr(14.0), white(if resp.hovered() { 0.06 } else { 0.03 }), Stroke::new(1.0_f32, if resp.hovered() { line2() } else { line() }), StrokeKind::Inside);
    }
    let ic = Rect::from_center_size(Pos2::new(r.left() + 30.0, r.center().y), Vec2::splat(32.0));
    match game {
        Some(g) => game_badge(ui, ic, &g, 11.0),
        None => {
            p.rect(ic, cr(10.0), white(0.06), Stroke::new(1.0_f32, line2()), StrokeKind::Inside);
            icon_at(ui, "sliders", ic.center(), 17.0, TEXT);
        }
    }
    let x = r.left() + 56.0;
    let f = font(13.5, W::Bold);
    let tw = r.width() - 56.0 - if live { 70.0 } else { 14.0 };
    p.text(Pos2::new(x, r.center().y - 9.0), Align2::LEFT_CENTER, ellipsize(ui, title, &f, tw), f, TEXT);
    let f2 = font(11.5, W::Regular);
    p.text(Pos2::new(x, r.center().y + 10.0), Align2::LEFT_CENTER, ellipsize(ui, sub, &f2, r.width() - 70.0), f2, if active { TEXT2 } else { TEXT3 });
    if live {
        let c = Pos2::new(r.right() - 50.0, r.center().y - 9.0);
        glow(p, Rect::from_center_size(c, Vec2::splat(6.0)), 3.0, alpha(REC, 0.8), 6.0);
        p.circle_filled(c, 3.0, REC);
        p.text(c + Vec2::new(8.0, 0.0), Align2::LEFT_CENTER, "läuft", font(11.0, W::Bold), REC);
    }
    resp.clicked()
}

fn pick_row(ui: &mut Ui, g: &Game, tag: &str) -> bool {
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 42.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = ui.painter();
    if resp.hovered() {
        p.rect(r, cr(10.0), white(0.06), Stroke::new(1.0_f32, alpha(ACCENT, 0.45)), StrokeKind::Inside);
    }
    game_badge(ui, Rect::from_center_size(Pos2::new(r.left() + 22.0, r.center().y), Vec2::splat(26.0)), g, 9.5);
    let f = font(13.0, W::Semi);
    p.text(Pos2::new(r.left() + 44.0, r.center().y - 7.0), Align2::LEFT_CENTER, ellipsize(ui, g.name, &f, w - 80.0), f, TEXT);
    p.text(Pos2::new(r.left() + 44.0, r.center().y + 9.0), Align2::LEFT_CENTER, tag, font(11.0, W::Regular), TEXT3);
    p.text(Pos2::new(r.right() - 14.0, r.center().y), Align2::RIGHT_CENTER, "+", font(18.0, W::Bold), if resp.hovered() { ACCENT } else { TEXT3 });
    ui.add_space(2.0);
    resp.clicked()
}

fn stack_row(ui: &mut Ui, title: &str, desc: &str, body: impl FnOnce(&mut Ui)) {
    ui.add_space(14.0);
    ui.label(rt(title, 13.5, W::Semi, TEXT));
    if !desc.is_empty() {
        ui.add_space(1.0);
        ui.label(rt(desc, 12.0, W::Regular, TEXT3));
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| body(ui));
    ui.add_space(12.0);
}

fn edit_profile(sel: &Option<String>, f: impl FnOnce(&mut crate::settings::GameProfile) + 'static) -> Box<dyn FnOnce(&mut Settings)> {
    let sel = sel.clone();
    Box::new(move |s: &mut Settings| match sel {
        Some(id) => {
            if let Some(p) = s.profiles.get_mut(&id) {
                f(p);
            }
        }
        None => {
            let mut p = crate::settings::GameProfile::from_settings(s);
            f(&mut p);
            p.apply(s);
        }
    })
}

pub fn profiles(app: &mut App, ui: &mut Ui) {
    view_head(app, ui, "Spielprofile", "Jedes Spiel mit eigenen Aufnahme-Einstellungen – Clips Flow wechselt automatisch, sobald das Spiel startet.", |_, _| {});
    let s = app.settings.clone();
    let grad = app.grad.clone();
    let running = app.game.map(|g| g.id.to_string());
    if app.profile_sel.as_ref().is_some_and(|id| !s.profiles.contains_key(id)) {
        app.profile_sel = None;
    }
    let sel = app.profile_sel.clone();
    let mut act: Vec<Box<dyn FnOnce(&mut Settings)>> = Vec::new();
    let mut new_sel: Option<Option<String>> = None;
    let mut delete = false;
    let total_w = ui.available_width();
    let list_w = 280.0f32.min(total_w * 0.34);
    let catalog = app.catalog.clone();
    let game_of = |id: &str| catalog.iter().find(|g| g.id == id).copied();

    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(list_w);
            let std_sub = format!("{} · alle Spiele ohne Profil", profile_summary(&crate::settings::GameProfile::from_settings(&s)));
            let std_live = running.as_ref().is_none_or(|g| !s.profiles.contains_key(g));
            if profile_item(ui, "std", None, "Standard", &std_sub, sel.is_none(), std_live && app.status.running) {
                new_sel = Some(None);
            }
            ui.add_space(16.0);
            ui.label(rt("SPIELE MIT PROFIL", 10.5, W::Bold, TEXT3));
            ui.add_space(6.0);
            if s.profiles.is_empty() {
                ui.label(rt("Noch keins – unten ein Spiel wählen.", 12.0, W::Regular, TEXT3));
                ui.add_space(6.0);
            }
            for (id, p) in &s.profiles {
                let g = game_of(id);
                let name = g.map(|g| g.name).unwrap_or(id.as_str());
                let live = running.as_deref() == Some(id.as_str());
                if profile_item(ui, id, g, name, &profile_summary(p), sel.as_deref() == Some(id.as_str()), live && app.status.running) {
                    new_sel = Some(Some(id.clone()));
                }
                ui.add_space(6.0);
            }
            ui.add_space(12.0);
            ui.label(rt("PROFIL ANLEGEN", 10.5, W::Bold, TEXT3));
            ui.add_space(6.0);
            let qkey = egui::Id::new("profile_search");
            let mut q: String = ui.ctx().data(|d| d.get_temp(qkey)).unwrap_or_default();
            ui.add_sized([list_w, 34.0], egui::TextEdit::singleline(&mut q).hint_text("Spiel suchen …").margin(egui::vec2(10.0, 8.0)));
            ui.ctx().data_mut(|d| d.insert_temp(qkey, q.clone()));
            let ql = q.trim().to_lowercase();
            let is_inst = |id: &str| app.installed.iter().any(|i| i == id);
            let mut cand: Vec<&Game> = catalog
                .iter()
                .filter(|g| !s.profiles.contains_key(g.id))
                .filter(|g| if ql.is_empty() { is_inst(g.id) || running.as_deref() == Some(g.id) } else { g.name.to_lowercase().contains(&ql) || g.mark.to_lowercase() == ql })
                .collect();
            cand.sort_by_key(|g| (running.as_deref() != Some(g.id), !is_inst(g.id), g.name.to_lowercase()));
            ui.add_space(6.0);
            if cand.is_empty() {
                ui.label(rt(if ql.is_empty() { "Alle deine Spiele haben schon ein Profil." } else { "Kein Spiel gefunden. Läuft es gerade, erkennt Clips Flow es automatisch." }, 12.0, W::Regular, TEXT3));
            } else if ql.is_empty() {
                ui.label(rt("Vorschläge (installiert):", 11.5, W::Regular, TEXT3));
                ui.add_space(4.0);
            }
            for g in cand.iter().take(8) {
                let tag = if running.as_deref() == Some(g.id) { "läuft gerade · Profil anlegen" } else if is_inst(g.id) { "installiert · Profil anlegen" } else { "Profil anlegen" };
                if pick_row(ui, g, tag) {
                    let id = g.id.to_string();
                    act.push(Box::new(move |s: &mut Settings| {
                        let p = crate::settings::GameProfile::from_settings(s);
                        s.profiles.insert(id, p);
                    }));
                    new_sel = Some(Some(g.id.to_string()));
                    ui.ctx().data_mut(|d| d.insert_temp(qkey, String::new()));
                }
            }
            if cand.len() > 8 {
                ui.label(rt(format!("… und {} weitere – Suche genauer eingeben", cand.len() - 8), 11.5, W::Regular, TEXT3));
            }
        });
        ui.add_space(18.0);

        ui.vertical(|ui| {
            ui.set_width(total_w - list_w - 18.0);
            let cur = match &sel {
                Some(id) => s.profiles.get(id).cloned().unwrap_or_default(),
                None => crate::settings::GameProfile::from_settings(&s),
            };
            let title = match &sel {
                Some(id) => format!("Profil: {}", game_of(id).map(|g| g.name).unwrap_or(id.as_str())),
                None => "Standard (alle Spiele ohne eigenes Profil)".to_string(),
            };
            settings_card(ui, &title, sel.is_some(), |ui| {
                stack_row(ui, "Bildrate", "Mehr FPS = flüssigere Clips, aber mehr Grafiklast. „Eigene …“ für jeden Wert von 10 bis 240.", |ui| {
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        if let Some(v) = fps_picker(ui, &format!("prof-{}", sel.as_deref().unwrap_or("std")), cur.fps) {
                            act.push(edit_profile(&sel, move |p| p.fps = v));
                        }
                    });
                });
                divider(ui);
                stack_row(ui, "Qualität", "", |ui| {
                    let labels: Vec<String> = QUALITY.iter().map(|q| q.1.to_string()).collect();
                    if let Some(i) = segmented(ui, &labels, QUALITY.iter().position(|q| q.0 == cur.quality)) {
                        let v = QUALITY[i].0;
                        act.push(edit_profile(&sel, move |p| p.quality = v));
                    }
                });
                divider(ui);
                stack_row(ui, "Clip-Länge", "", |ui| {
                    let vals = [15u32, 30, 60, 120, 300];
                    let labels: Vec<String> = vec!["15 s".into(), "30 s".into(), "60 s".into(), "2 min".into(), "5 min".into()];
                    if let Some(i) = segmented(ui, &labels, vals.iter().position(|v| *v == cur.clip_seconds)) {
                        let v = vals[i];
                        act.push(edit_profile(&sel, move |p| p.clip_seconds = v));
                    }
                });
                divider(ui);
                stack_row(ui, "Was aufgenommen wird", "„Nur das Spiel“: nur das Spiel-Fenster – Discord, Benachrichtigungen und andere Fenster bleiben draußen.", |ui| {
                    let labels: Vec<String> = vec!["Ganzer Monitor".into(), "Nur das Spiel".into()];
                    if let Some(i) = segmented(ui, &labels, Some(cur.capture_game as usize)) {
                        let v = i == 1;
                        act.push(edit_profile(&sel, move |p| p.capture_game = v));
                    }
                });
                divider(ui);
                let mic_hint = if s.mic { "" } else { " (Mikrofon ist gerade aus – dann gibt es nur eine Spur)" };
                stack_row(ui, "Tonspuren", &format!("Getrennt: Spur 1 Spiel + Mikro, Spur 2 nur Spiel, Spur 3 nur Mikro – ideal zum Schneiden{mic_hint}."), |ui| {
                    let labels: Vec<String> = vec!["Eine Spur (gemischt)".into(), "Getrennt (3 Spuren)".into()];
                    if let Some(i) = segmented(ui, &labels, Some(cur.audio_tracks as usize)) {
                        let v = i == 1;
                        act.push(edit_profile(&sel, move |p| p.audio_tracks = v));
                    }
                });
                divider(ui);
                setting_row(ui, "Tastatur & Maus im Clip", "Stil und Position unter Einstellungen → Im Clip", false, true, |ui| {
                    if toggle(ui, cur.input_overlay, &grad).clicked() {
                        act.push(edit_profile(&sel, |p| p.input_overlay = !p.input_overlay));
                    }
                });
                setting_row(ui, "Facecam im Clip", "Kamera, Rahmen und Größe unter Einstellungen → Im Clip", false, true, |ui| {
                    if toggle(ui, cur.facecam, &grad).clicked() {
                        act.push(edit_profile(&sel, |p| p.facecam = !p.facecam));
                    }
                });
            });
            if sel.is_some() {
                ui.add_space(12.0);
                if button(ui, ButtonSpec::new("Profil löschen").icon("trash").kind(Btn::Danger).small(), &grad).clicked() {
                    delete = true;
                }
            }
        });
    });

    if delete {
        if let Some(id) = sel.clone() {
            act.push(Box::new(move |s: &mut Settings| {
                s.profiles.remove(&id);
            }));
            new_sel = Some(None);
        }
    }
    for a in act {
        app.save(a);
    }
    if let Some(n) = new_sel {
        app.profile_sel = n;
    }
}
