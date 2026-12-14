use super::style::*;
use super::views::{art, fmt_dur, fmt_size, when_text};
use super::*;
use eframe::egui::{CornerRadius, Shape};
use eframe::egui::Ui;

fn wave_for(ctx: &egui::Context, path: &str) -> Option<Vec<u8>> {
    use std::collections::HashMap;
    static WAVES: Mutex<Option<HashMap<String, (u64, Option<Vec<u8>>)>>> = Mutex::new(None);
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let mut m = WAVES.lock().unwrap();
    let m = m.get_or_insert_with(HashMap::new);
    match m.get(path) {
        Some((s, w)) if *s == size => return w.clone(),
        _ => {}
    }
    m.insert(path.to_string(), (size, None));
    let (p, ctx) = (path.to_string(), ctx.clone());
    std::thread::spawn(move || {
        let w = crate::native::media::waveform(std::path::Path::new(&p)).unwrap_or_else(|_| vec![0; crate::native::media::WAVE_N]);
        if let Some(m) = WAVES.lock().unwrap().as_mut() {
            m.insert(p, (size, Some(w)));
        }
        ctx.request_repaint();
    });
    None
}

pub fn toggle_play(app: &mut App) {
    let Some(p) = &app.player else { return };
    if p.playing() {
        p.pause();
    } else {
        let t = p.position();
        if t < app.trim.0 || t >= app.trim.1 - 0.05 || p.ended() {
            p.seek(app.trim.0);
        }
        p.play();
    }
}

fn duration(app: &App) -> f64 {
    app.current.as_ref().map(|c| c.duration).filter(|d| *d > 0.0).unwrap_or(30.0)
}

fn set_trim(app: &mut App, start: f64, end: f64) {
    let d = duration(app);
    let s = start.min(end - 1.0).max(0.0);
    let e = end.max(s + 1.0).min(d);
    app.trim = (s, e);
}

fn paint_video(app: &mut App, ui: &Ui, r: Rect, radius: f32) {
    let Some(c) = app.current.clone() else { return };
    let g = app.game_of(&c.game_id);
    ui.painter().rect_filled(r, cr(radius), Color32::BLACK);
    match app.player.as_ref().and_then(|p| p.tex.clone()) {
        Some(t) => {
            let ts = t.size_vec2();
            let k = (r.width() / ts.x).min(r.height() / ts.y);
            let vr = Rect::from_center_size(r.center(), ts * k);
            let full = (vr.width() - r.width()).abs() < 2.0 && (vr.height() - r.height()).abs() < 2.0;
            let rad = if full { cr(radius) } else { CornerRadius::ZERO };
            ui.painter().add(Shape::Rect(egui::epaint::RectShape::filled(vr, rad, Color32::WHITE).with_texture(t.id(), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)))));
        }
        None => art(ui, r, &g, radius, true),
    }
}

pub fn fullscreen(app: &mut App, ui: &mut Ui, screen: Rect) {
    ui.painter().rect_filled(screen, 0.0, Color32::BLACK);
    paint_video(app, ui, screen, 0.0);
    let resp = ui.interact(screen, ui.id().with("fs"), Sense::click());
    if resp.double_clicked() {
        app.set_fullscreen(false);
    } else if resp.clicked() {
        toggle_play(app);
    }
    let moving = ui.ctx().input(|i| i.pointer.time_since_last_movement() < 2.0);
    if moving || !app.player.as_ref().map(|p| p.playing()).unwrap_or(false) {
        let bar = Rect::from_min_max(Pos2::new(screen.left(), screen.bottom() - 64.0), screen.max);
        player_bar(app, ui, bar);
        ui.ctx().request_repaint_after(Duration::from_millis(500));
    }
}

fn player_bar(app: &mut App, ui: &mut Ui, bar: Rect) {
    let p = ui.painter();
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(bar.left_top(), Color32::TRANSPARENT);
    mesh.colored_vertex(bar.right_top(), Color32::TRANSPARENT);
    mesh.colored_vertex(bar.right_bottom(), Color32::from_black_alpha(200));
    mesh.colored_vertex(bar.left_bottom(), Color32::from_black_alpha(200));
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.add(Shape::mesh(mesh));
    let y = bar.bottom() - 26.0;
    let (playing, pos, muted) = app.player.as_ref().map(|p| (p.playing(), p.position(), p.muted())).unwrap_or((false, 0.0, false));
    let d = duration(app);
    let pr = Rect::from_center_size(Pos2::new(bar.left() + 30.0, y), Vec2::splat(32.0));
    let resp = ui.interact(pr, ui.id().with("pb-play"), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(pr, cr(8.0), white(0.14));
    }
    icon_at(ui, if playing { "pause" } else { "play" }, pr.center(), 18.0, Color32::WHITE);
    if resp.clicked() {
        toggle_play(app);
    }
    let tf = font(12.5, W::Semi);
    let tx = ui.painter().text(Pos2::new(pr.right() + 10.0, y), Align2::LEFT_CENTER, fmt_dur(pos), tf.clone(), Color32::WHITE).right();
    let tx = ui.painter().text(Pos2::new(tx + 4.0, y), Align2::LEFT_CENTER, format!("/ {}", fmt_dur(d)), tf, TEXT3).right();
    let fr = Rect::from_center_size(Pos2::new(bar.right() - 30.0, y), Vec2::splat(32.0));
    let mr = Rect::from_center_size(Pos2::new(bar.right() - 66.0, y), Vec2::splat(32.0));
    for (r, name, id) in [(mr, if muted { "mute" } else { "volume" }, "pb-mute"), (fr, "full", "pb-full")] {
        let resp = ui.interact(r, ui.id().with(id), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(r, cr(8.0), white(0.14));
        }
        icon_at(ui, name, r.center(), 18.0, if id == "pb-mute" && muted { alpha(Color32::WHITE, 0.45) } else { Color32::WHITE });
        if resp.clicked() {
            if id == "pb-mute" {
                if let Some(p) = &app.player {
                    p.set_muted(!muted);
                }
            } else {
                let on = !app.fullscreen;
                app.set_fullscreen(on);
            }
        }
    }
    let pop = Rect::from_min_max(Pos2::new(mr.center().x - 17.0, mr.top() - 124.0), Pos2::new(mr.center().x + 17.0, mr.top() - 6.0));
    let drag_id = ui.id().with("pb-vol-drag");
    let dragging = ui.ctx().data(|d| d.get_temp::<bool>(drag_id).unwrap_or(false));
    let hover = ui.ctx().pointer_hover_pos().map(|h| mr.union(pop).expand(6.0).contains(h)).unwrap_or(false);
    if hover || dragging {
        let p = ui.painter();
        glow(p, pop.translate(Vec2::new(0.0, 6.0)), 12.0, Color32::from_black_alpha(140), 16.0);
        p.rect(pop, cr(12.0), Color32::from_rgba_unmultiplied(16, 16, 26, 240), Stroke::new(1.0_f32, line2()), StrokeKind::Inside);
        let track = Rect::from_center_size(pop.center(), Vec2::new(8.0, pop.height() - 24.0));
        let vol = if muted { 0 } else { app.volume };
        let k = vol as f32 / 100.0;
        p.rect_filled(track, cr(4.0), white(0.14));
        let fill = Rect::from_min_max(Pos2::new(track.left(), track.bottom() - track.height() * k), track.max);
        if k > 0.0 {
            grad_rect(p, fill, 4.0, &app.grad, Color32::WHITE);
        }
        let vresp = ui.interact(pop, ui.id().with("pb-vol"), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::PointingHand);
        ui.ctx().data_mut(|d| d.insert_temp(drag_id, vresp.dragged()));
        let mut set = None;
        if vresp.clicked() || vresp.dragged() {
            if let Some(pp) = vresp.interact_pointer_pos() {
                set = Some((((track.bottom() - pp.y) / track.height()).clamp(0.0, 1.0) * 100.0).round() as u32);
            }
        }
        let scroll = ui.ctx().input(|i| i.smooth_scroll_delta.y);
        if scroll != 0.0 {
            set = Some((app.volume as f32 + scroll / 10.0).clamp(0.0, 100.0).round() as u32);
        }
        if let Some(v) = set {
            app.volume = v;
            if let Some(p) = &app.player {
                p.set_volume(v);
                p.set_muted(v == 0);
            }
        }
        ui.ctx().request_repaint_after(Duration::from_millis(100));
    }
    let sr = Rect::from_min_max(Pos2::new(tx + 16.0, y - 10.0), Pos2::new(mr.left() - 12.0, y + 10.0));
    let resp = ui.interact(sr, ui.id().with("scrub"), Sense::click_and_drag());
    let track = Rect::from_center_size(sr.center(), Vec2::new(sr.width(), 4.0));
    ui.painter().rect_filled(track, cr(2.0), white(0.2));
    let k = (pos / d).clamp(0.0, 1.0) as f32;
    grad_rect(ui.painter(), Rect::from_min_size(track.min, Vec2::new(track.width() * k, 4.0)), 2.0, &app.grad, Color32::WHITE);
    let knob = Pos2::new(track.left() + track.width() * k, track.center().y);
    ui.painter().circle_filled(knob, if resp.hovered() || resp.dragged() { 7.0 } else { 5.0 }, Color32::WHITE);
    if resp.clicked() || resp.dragged() {
        if let Some(pp) = resp.interact_pointer_pos() {
            let t = ((pp.x - track.left()) / track.width()).clamp(0.0, 1.0) as f64 * d;
            if let Some(p) = &app.player {
                p.seek(t);
            }
        }
    }
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let Some(c) = app.current.clone() else {
        app.show(View::Clips);
        return;
    };
    let w = ui.available_width();
    ui.horizontal(|ui| {
        if button(ui, ButtonSpec::new("Zurück").icon("back").kind(Btn::Ghost), &app.grad).clicked() {
            app.show(View::Clips);
        }
        ui.label(egui::RichText::new(format!("Clips / {}", c.title)).font(font(12.5, W::Regular)).color(TEXT3));
    });
    if app.view != View::Clip {
        return;
    }
    ui.add_space(14.0);
    let side_w = 320.0;
    let col_w = w - side_w - 20.0;
    let ph = (col_w * 9.0 / 16.0).min(560.0);
    let top = ui.cursor().min;
    let pr = Rect::from_min_size(top, Vec2::new(col_w, ph));
    let trim_r = Rect::from_min_size(Pos2::new(top.x, pr.bottom() + 16.0), Vec2::new(col_w, 132.0));
    let side = Rect::from_min_size(Pos2::new(top.x + col_w + 20.0, top.y), Vec2::new(side_w, (trim_r.bottom() - top.y).max(440.0)));
    ui.allocate_rect(Rect::from_min_max(top, Pos2::new(side.right(), side.bottom().max(trim_r.bottom()))), Sense::hover());

    let g = app.game_of(&c.game_id);
    glow(ui.painter(), pr.translate(Vec2::new(0.0, 14.0)).shrink(24.0), 18.0, alpha(hex(g.c), 0.25), 40.0);
    paint_video(app, ui, pr, 18.0);
    ui.painter().rect_stroke(pr, cr(18.0), Stroke::new(1.0_f32, line2()), StrokeKind::Inside);
    let gtag = if c.game.is_empty() { "CLIP".to_string() } else { c.game.to_uppercase() };
    ui.painter().text(pr.left_top() + Vec2::new(20.0, 22.0), Align2::LEFT_CENTER, gtag, font(11.0, W::Black), white(0.75));
    let area = Rect::from_min_max(pr.min, Pos2::new(pr.right(), pr.bottom() - 60.0));
    let resp = ui.interact(area, ui.id().with("video"), Sense::click());
    if resp.double_clicked() {
        app.set_fullscreen(true);
    } else if resp.clicked() {
        toggle_play(app);
    }
    let playing = app.player.as_ref().map(|p| p.playing()).unwrap_or(false);
    if !playing {
        let bc = pr.center();
        let hover = resp.hovered();
        ui.painter().circle_filled(bc, if hover { 38.0 } else { 34.0 }, white(0.16));
        ui.painter().circle_stroke(bc, if hover { 38.0 } else { 34.0 }, Stroke::new(1.0_f32, white(0.25)));
        icon_at(ui, "play", bc + Vec2::new(2.0, 0.0), 30.0, Color32::WHITE);
    }
    ui.scope_builder(egui::UiBuilder::new().max_rect(pr), |ui| {
        let bar = Rect::from_min_max(Pos2::new(pr.left(), pr.bottom() - 64.0), pr.max);
        player_bar(app, ui, bar);
    });
    if let Some(p) = &app.player {
        if p.playing() && p.position() >= app.trim.1 {
            p.pause();
            p.seek(app.trim.1);
        }
    }

    card(ui.painter(), trim_r, 16.0);
    let d = duration(app);
    let full = app.trim.0 < 0.05 && d - app.trim.1 < 0.05;
    let p = ui.painter();
    p.text(trim_r.left_top() + Vec2::new(20.0, 22.0), Align2::LEFT_CENTER, "Zuschneiden", font(13.5, W::Bold), TEXT);
    let info = if full { format!("Ziehe die Griffe, um den Ausschnitt zu wählen · {}", fmt_dur(d)) } else { format!("{} – {} · {} s", fmt_dur(app.trim.0), fmt_dur(app.trim.1), (app.trim.1 - app.trim.0).round()) };
    p.text(trim_r.right_top() + Vec2::new(-20.0, 22.0), Align2::RIGHT_CENTER, info, font(12.0, W::Regular), TEXT3);
    let tl = Rect::from_min_max(Pos2::new(trim_r.left() + 20.0, trim_r.top() + 44.0), Pos2::new(trim_r.right() - 20.0, trim_r.top() + 100.0));
    p.rect_filled(tl, cr(10.0), white(0.03));
    let wave = app.current.as_ref().and_then(|c| wave_for(ui.ctx(), &c.path));
    let n = ((tl.width() / 4.0) as usize).clamp(40, 300);
    let bw = tl.width() / n as f32;
    for i in 0..n {
        let h = match &wave {
            Some(w) if !w.is_empty() => {
                let a = i * w.len() / n;
                let b = ((i + 1) * w.len() / n).max(a + 1).min(w.len());
                w[a..b].iter().copied().max().unwrap_or(0) as f32 / 255.0
            }
            _ => 0.0,
        };
        let x = tl.left() + i as f32 * bw + bw * 0.5;
        let t = (i as f64 + 0.5) / n as f64 * d;
        let inside = t >= app.trim.0 && t <= app.trim.1;
        let bh = (tl.height() * 0.86 * h).max(2.0);
        ui.painter().line_segment([Pos2::new(x, tl.center().y - bh / 2.0), Pos2::new(x, tl.center().y + bh / 2.0)], Stroke::new((bw * 0.6).max(1.0), if inside { alpha(Color32::from_rgb(200, 170, 255), 0.6 + 0.3 * h) } else { white(0.1 + 0.08 * h) }));
    }
    if wave.is_none() {
        ui.painter().text(tl.center(), Align2::CENTER_CENTER, "Tonspur wird gelesen …", font(11.5, W::Regular), TEXT3);
    }
    let xs = |t: f64| tl.left() + (t / d).clamp(0.0, 1.0) as f32 * tl.width();
    let range = Rect::from_min_max(Pos2::new(xs(app.trim.0), tl.top()), Pos2::new(xs(app.trim.1), tl.bottom()));
    ui.painter().rect(range, cr(10.0), alpha(ACCENT, 0.07), Stroke::new(2.0_f32, ACCENT), StrokeKind::Inside);
    let mut seek_to = None;
    for (k, x) in [(0, range.left()), (1, range.right())] {
        let hr = Rect::from_center_size(Pos2::new(if k == 0 { x + 5.0 } else { x - 5.0 }, tl.center().y), Vec2::new(14.0, tl.height()));
        let resp = ui.interact(hr.expand2(Vec2::new(4.0, 0.0)), ui.id().with(("handle", k)), Sense::drag()).on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        grad_rect(ui.painter(), hr, 6.0, &app.grad, Color32::WHITE);
        ui.painter().line_segment([hr.center() - Vec2::new(0.0, 8.0), hr.center() + Vec2::new(0.0, 8.0)], Stroke::new(2.0_f32, white(0.8)));
        if resp.dragged() {
            if let Some(pp) = resp.interact_pointer_pos() {
                let t = ((pp.x - tl.left()) / tl.width()).clamp(0.0, 1.0) as f64 * d;
                if k == 0 {
                    set_trim(app, t, app.trim.1);
                    seek_to = Some(app.trim.0);
                } else {
                    set_trim(app, app.trim.0, t);
                    seek_to = Some(app.trim.1);
                }
            }
        }
    }
    let tresp = ui.interact(Rect::from_min_max(Pos2::new(range.left() + 14.0, tl.top()), Pos2::new(range.right() - 14.0, tl.bottom())), ui.id().with("tl"), Sense::click());
    let lresp = ui.interact(Rect::from_min_max(tl.min, Pos2::new(range.left(), tl.bottom())), ui.id().with("tl-l"), Sense::click());
    let rresp = ui.interact(Rect::from_min_max(Pos2::new(range.right(), tl.top()), tl.max), ui.id().with("tl-r"), Sense::click());
    for r in [tresp, lresp, rresp] {
        if r.clicked() {
            if let Some(pp) = r.interact_pointer_pos() {
                seek_to = Some(((pp.x - tl.left()) / tl.width()).clamp(0.0, 1.0) as f64 * d);
            }
        }
    }
    if let (Some(t), Some(p)) = (seek_to, &app.player) {
        p.seek(t);
    }
    let pos = app.player.as_ref().map(|p| p.position()).unwrap_or(0.0);
    let px = xs(pos);
    ui.painter().line_segment([Pos2::new(px, tl.top() - 4.0), Pos2::new(px, tl.bottom() + 4.0)], Stroke::new(2.0_f32, Color32::WHITE));
    ui.painter().circle_filled(Pos2::new(px, tl.top() - 4.0), 4.0, Color32::WHITE);
    for k in 0..=4 {
        let f = k as f32 / 4.0;
        let a = match k {
            0 => Align2::LEFT_CENTER,
            4 => Align2::RIGHT_CENTER,
            _ => Align2::CENTER_CENTER,
        };
        ui.painter().text(Pos2::new(tl.left() + tl.width() * f, tl.bottom() + 16.0), a, fmt_dur(d * f as f64), font(11.0, W::Semi), TEXT3);
    }

    card(ui.painter(), side, 18.0);
    let inner = side.shrink(20.0);
    let mut y = inner.top();
    ui.painter().text(Pos2::new(inner.left(), y + 8.0), Align2::LEFT_CENTER, "Titel", font(12.0, W::Semi), TEXT3);
    y += 20.0;
    let tr = Rect::from_min_size(Pos2::new(inner.left(), y), Vec2::new(inner.width(), 40.0));
    let tresp = ui.put(tr, egui::TextEdit::singleline(&mut app.title_edit).font(font(14.0, W::Semi)).margin(Vec2::new(12.0, 10.0)));
    if tresp.lost_focus() {
        app.commit_title();
    }
    y += 56.0;
    let meta = [
        ("Spiel", if c.game.is_empty() { "–".to_string() } else { c.game.clone() }),
        ("Aufgenommen", when_text(c.created)),
        ("Dauer", fmt_dur(c.duration)),
        ("Größe", fmt_size(c.size)),
    ];
    for (k, v) in meta {
        ui.painter().text(Pos2::new(inner.left(), y + 10.0), Align2::LEFT_CENTER, k, font(12.5, W::Regular), TEXT3);
        ui.painter().text(Pos2::new(inner.right(), y + 10.0), Align2::RIGHT_CENTER, v, font(12.5, W::Semi), TEXT);
        y += 30.0;
        ui.painter().line_segment([Pos2::new(inner.left(), y - 5.0), Pos2::new(inner.right(), y - 5.0)], Stroke::new(1.0_f32, line()));
    }
    y += 12.0;
    let bw = inner.width();
    let place = |app: &mut App, ui: &mut Ui, y: &mut f32, b: ButtonSpec| -> bool {
        let r = Rect::from_min_size(Pos2::new(inner.left(), *y), Vec2::new(bw, 42.0));
        *y += 50.0;
        let resp = ui.interact(r, ui.id().with(("side", b.label)), if b.enabled { Sense::click() } else { Sense::hover() });
        paint_button(ui, r, &resp, &b, &app.grad);
        resp.clicked()
    };
    if place(app, ui, &mut y, ButtonSpec::new("Link erstellen").icon("link").kind(Btn::Primary).wide(bw)) {
        let title = if app.title_edit.trim().is_empty() { c.title.clone() } else { app.title_edit.trim().to_string() };
        app.open_share(title, c.game.clone(), c.game_id.clone(), Some(c.path.clone()), c.thumb.clone());
    }
    if place(app, ui, &mut y, ButtonSpec::new(if app.trimming { "Wird gespeichert …" } else { "Ausschnitt speichern" }).icon("scissors").wide(bw).enabled(!app.trimming)) {
        if full {
            app.toast("Erst Ausschnitt wählen", "Zieh die lila Griffe in der Zeitleiste", true);
        } else {
            app.trimming = true;
            let (path, s, e) = (c.path.clone(), app.trim.0, app.trim.1);
            app.bg(move || Msg::Trimmed(core().trim_clip(&path, s, e)));
        }
    }
    if place(app, ui, &mut y, ButtonSpec::new("Im Ordner zeigen").icon("folder").wide(bw)) {
        crate::shell::reveal(std::path::Path::new(&c.path));
    }
    let half = (bw - 8.0) / 2.0;
    let fr = Rect::from_min_size(Pos2::new(inner.left(), y), Vec2::new(half, 40.0));
    let dr = Rect::from_min_size(Pos2::new(inner.left() + half + 8.0, y), Vec2::new(half, 40.0));
    let fb = ButtonSpec::new(if c.fav { "Favorit ✓" } else { "Favorit" }).icon(if c.fav { "star-fill" } else { "star" }).kind(Btn::Ghost).wide(half);
    let db = ButtonSpec::new("Löschen").icon("trash").kind(Btn::Danger).wide(half);
    let fresp = ui.interact(fr, ui.id().with("fav-b"), Sense::click());
    let dresp = ui.interact(dr, ui.id().with("del-b"), Sense::click());
    paint_button(ui, fr, &fresp, &fb, &app.grad);
    paint_button(ui, dr, &dresp, &db, &app.grad);
    if fresp.clicked() {
        super::views::toggle_fav(app, &c.path, !c.fav);
    }
    if dresp.clicked() {
        app.confirm = Some(Confirm { text: format!("„{}“ wirklich löschen? Die Datei wird entfernt.", c.title), action: ConfirmAction::DeleteClip(c.path.clone()) });
    }
    if playing {
        ui.ctx().request_repaint_after(Duration::from_millis(16));
    }
}
