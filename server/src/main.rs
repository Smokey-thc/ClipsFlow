use axum::{
    body::Body,
    extract::{DefaultBodyLimit, Path, Request, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Json, Response},
    routing::{delete, get, post},
    Router,
};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::{io::AsyncWriteExt, sync::Mutex};
use tower::ServiceExt;
use tower_http::services::ServeFile;

const GB: u64 = 1024 * 1024 * 1024;
const ALLOWED_EXT: &[&str] = &["mp4", "mkv", "webm", "mov"];

#[derive(Serialize, Deserialize, Clone)]
struct Config {
    bind: String,
    public_url: String,
    quota_gb: u64,
}

#[derive(Serialize, Deserialize, Clone)]
struct User {
    name: String,
    token: String,
    created: u64,
}

#[derive(Serialize, Deserialize, Clone)]
struct Clip {
    id: String,
    owner: String,
    title: String,
    game: String,
    file: String,
    size: u64,
    created: u64,
}

struct AppState {
    dir: PathBuf,
    cfg: Config,
    clips: Mutex<Vec<Clip>>,
    web_tx: tokio::sync::mpsc::UnboundedSender<(String, String)>,
    downloads: AtomicU64,
    // ip -> last counted download, so one person clicking twice counts once
    recent_dl: std::sync::Mutex<HashMap<String, u64>>,
}
type S = Arc<AppState>;

#[derive(Serialize, Deserialize, Default)]
struct Stats {
    downloads: u64,
}

const DOWNLOAD_REPEAT_SECS: u64 = 6 * 3600;

fn data_dir() -> PathBuf {
    std::env::var("LIGHTCLIPS_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/var/lib/lightclips"))
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &std::path::Path) -> Option<T> {
    std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok())
}

fn write_json<T: Serialize>(path: &std::path::Path, v: &T) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(v)?)?;
    std::fs::rename(tmp, path)
}

fn load_users(dir: &std::path::Path) -> Vec<User> {
    read_json(&dir.join("users.json")).unwrap_or_default()
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::getrandom(&mut b).expect("Zufallsquelle nicht verfügbar");
    b
}

fn new_token() -> String {
    random_bytes::<24>().iter().map(|b| format!("{b:02x}")).collect()
}

fn new_id() -> String {
    const A: &[u8] = b"abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    random_bytes::<10>().iter().map(|b| A[*b as usize % A.len()] as char).collect()
}

fn url_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = |c: u8| (c as char).to_digit(16);
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn fmt_gb(bytes: u64) -> String {
    format!("{:.2} GB", bytes as f64 / GB as f64)
}

struct ApiErr(StatusCode, String);
impl IntoResponse for ApiErr {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({ "error": self.1 }))).into_response()
    }
}
type ApiResult<T> = Result<T, ApiErr>;

fn err(code: StatusCode, msg: impl Into<String>) -> ApiErr {
    ApiErr(code, msg.into())
}

fn auth(s: &S, headers: &HeaderMap) -> ApiResult<User> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or_else(|| err(StatusCode::UNAUTHORIZED, "Kein Zugangsschlüssel angegeben"))?;
    load_users(&s.dir)
        .into_iter()
        .find(|u| u.token == token)
        .ok_or_else(|| err(StatusCode::UNAUTHORIZED, "Zugangsschlüssel ungültig"))
}

fn used_by(clips: &[Clip], user: &str) -> u64 {
    clips.iter().filter(|c| c.owner == user).map(|c| c.size).sum()
}

fn save_clips(s: &S, clips: &[Clip]) -> ApiResult<()> {
    write_json(&s.dir.join("clips.json"), &clips)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, format!("Speichern fehlgeschlagen: {e}")))
}

#[derive(Serialize)]
struct Me {
    name: String,
    used: u64,
    quota: u64,
}

async fn me(State(s): State<S>, headers: HeaderMap) -> ApiResult<Json<Me>> {
    let u = auth(&s, &headers)?;
    let used = used_by(&s.clips.lock().await, &u.name);
    Ok(Json(Me { name: u.name, used, quota: s.cfg.quota_gb * GB }))
}

#[derive(Serialize)]
struct ClipOut {
    id: String,
    title: String,
    game: String,
    size: u64,
    created: u64,
    url: String,
}

fn clip_out(s: &S, c: &Clip) -> ClipOut {
    ClipOut {
        id: c.id.clone(),
        title: c.title.clone(),
        game: c.game.clone(),
        size: c.size,
        created: c.created,
        url: format!("{}/c/{}", s.cfg.public_url, c.id),
    }
}

async fn list(State(s): State<S>, headers: HeaderMap) -> ApiResult<Json<Vec<ClipOut>>> {
    let u = auth(&s, &headers)?;
    let clips = s.clips.lock().await;
    let mut out: Vec<ClipOut> = clips.iter().filter(|c| c.owner == u.name).map(|c| clip_out(&s, c)).collect();
    out.sort_by_key(|c| std::cmp::Reverse(c.created));
    Ok(Json(out))
}

#[derive(Serialize)]
struct UploadOut {
    id: String,
    url: String,
    used: u64,
    quota: u64,
}

fn header_str(h: &HeaderMap, name: &str) -> Option<String> {
    h.get(name).and_then(|v| v.to_str().ok()).map(url_decode).filter(|s| !s.trim().is_empty())
}

async fn upload(State(s): State<S>, headers: HeaderMap, body: Body) -> ApiResult<Json<UploadOut>> {
    let u = auth(&s, &headers)?;
    let quota = s.cfg.quota_gb * GB;
    let used = used_by(&s.clips.lock().await, &u.name);

    let limit_msg = |used: u64| {
        format!(
            "Speicherlimit erreicht: {} von {} belegt. Lösche alte Clips, um Platz zu schaffen.",
            fmt_gb(used),
            fmt_gb(quota)
        )
    };

    if let Some(len) = headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()?.parse::<u64>().ok()) {
        if used + len > quota {
            return Err(err(StatusCode::PAYLOAD_TOO_LARGE, limit_msg(used)));
        }
    }

    let filename = header_str(&headers, "x-filename").unwrap_or_else(|| "clip.mp4".into());
    let ext = std::path::Path::new(&filename)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default();
    if !ALLOWED_EXT.contains(&ext.as_str()) {
        return Err(err(StatusCode::UNSUPPORTED_MEDIA_TYPE, "Nur MP4, MKV, WEBM oder MOV erlaubt"));
    }
    let stem = std::path::Path::new(&filename).file_stem().and_then(|s| s.to_str()).unwrap_or("Clip");
    let title: String = header_str(&headers, "x-title").unwrap_or_else(|| stem.to_string()).chars().take(120).collect();
    let game: String = header_str(&headers, "x-game").unwrap_or_default().chars().take(40).collect();

    let id = new_id();
    let file = format!("{id}.{ext}");
    let path = s.dir.join("clips").join(&file);
    let tmp = path.with_extension("part");

    let result: ApiResult<u64> = async {
        let mut f = tokio::fs::File::create(&tmp)
            .await
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let mut stream = body.into_data_stream();
        let mut size = 0u64;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|_| err(StatusCode::BAD_REQUEST, "Upload abgebrochen"))?;
            size += chunk.len() as u64;
            if used + size > quota {
                return Err(err(StatusCode::PAYLOAD_TOO_LARGE, limit_msg(used)));
            }
            f.write_all(&chunk).await.map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        }
        f.flush().await.map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        if size == 0 {
            return Err(err(StatusCode::BAD_REQUEST, "Leere Datei"));
        }
        Ok(size)
    }
    .await;

    let size = match result {
        Ok(size) => size,
        Err(e) => {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(e);
        }
    };

    let mut clips = s.clips.lock().await;
    let used_now = used_by(&clips, &u.name);
    if used_now + size > quota {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(err(StatusCode::PAYLOAD_TOO_LARGE, limit_msg(used_now)));
    }
    tokio::fs::rename(&tmp, &path)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    clips.push(Clip { id: id.clone(), owner: u.name.clone(), title, game, file: file.clone(), size, created: now() });
    save_clips(&s, &clips)?;
    let _ = s.web_tx.send((id.clone(), file));

    println!("Upload: {} hat {} hochgeladen ({})", u.name, id, fmt_gb(size));
    Ok(Json(UploadOut {
        url: format!("{}/c/{}", s.cfg.public_url, id),
        id,
        used: used_now + size,
        quota,
    }))
}

async fn upload_chunk(State(s): State<S>, headers: HeaderMap, body: Body) -> ApiResult<Json<serde_json::Value>> {
    let u = auth(&s, &headers)?;
    let quota = s.cfg.quota_gb * GB;
    let num = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
    let (Some(offset), Some(total)) = (num("x-offset"), num("x-total")) else {
        return Err(err(StatusCode::BAD_REQUEST, "x-offset/x-total fehlt"));
    };
    let upload_id = headers.get("x-upload-id").and_then(|v| v.to_str().ok()).unwrap_or("");
    if upload_id.len() < 8 || upload_id.len() > 64 || !upload_id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(err(StatusCode::BAD_REQUEST, "Ungültige Upload-ID"));
    }
    if total == 0 {
        return Err(err(StatusCode::BAD_REQUEST, "Leere Datei"));
    }

    let used = used_by(&s.clips.lock().await, &u.name);
    if used + total > quota {
        return Err(err(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("Speicherlimit erreicht: {} von {} belegt. Lösche alte Clips, um Platz zu schaffen.", fmt_gb(used), fmt_gb(quota)),
        ));
    }

    let filename = header_str(&headers, "x-filename").unwrap_or_else(|| "clip.mp4".into());
    let ext = std::path::Path::new(&filename).extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase()).unwrap_or_default();
    if !ALLOWED_EXT.contains(&ext.as_str()) {
        return Err(err(StatusCode::UNSUPPORTED_MEDIA_TYPE, "Nur MP4, MKV, WEBM oder MOV erlaubt"));
    }

    let owner_key: String = u.name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let tmp = s.dir.join("clips").join(format!("up_{owner_key}_{upload_id}.part"));
    let current = tokio::fs::metadata(&tmp).await.map(|m| m.len()).unwrap_or(0);
    if offset != current {
        return Err(err(StatusCode::CONFLICT, format!("Erwarteter Offset {current}")));
    }

    let ise = |e: std::io::Error| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    let mut f = tokio::fs::OpenOptions::new().create(true).append(true).open(&tmp).await.map_err(ise)?;
    let mut stream = body.into_data_stream();
    let mut size = current;
    while let Some(chunk) = stream.next().await {
        let Ok(chunk) = chunk else {
            let _ = f.set_len(current).await;
            return Err(err(StatusCode::BAD_REQUEST, "Upload abgebrochen"));
        };
        size += chunk.len() as u64;
        if size > total {
            drop(f);
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(err(StatusCode::BAD_REQUEST, "Mehr Daten als angekündigt"));
        }
        f.write_all(&chunk).await.map_err(ise)?;
    }
    f.flush().await.map_err(ise)?;
    drop(f);

    if size < total {
        return Ok(Json(serde_json::json!({ "received": size })));
    }

    let stem = std::path::Path::new(&filename).file_stem().and_then(|s| s.to_str()).unwrap_or("Clip");
    let title: String = header_str(&headers, "x-title").unwrap_or_else(|| stem.to_string()).chars().take(120).collect();
    let game: String = header_str(&headers, "x-game").unwrap_or_default().chars().take(40).collect();
    let id = new_id();
    let file = format!("{id}.{ext}");

    let mut clips = s.clips.lock().await;
    let used_now = used_by(&clips, &u.name);
    if used_now + size > quota {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(err(StatusCode::PAYLOAD_TOO_LARGE, format!("Speicherlimit erreicht: {} von {} belegt.", fmt_gb(used_now), fmt_gb(quota))));
    }
    tokio::fs::rename(&tmp, s.dir.join("clips").join(&file)).await.map_err(ise)?;
    clips.push(Clip { id: id.clone(), owner: u.name.clone(), title, game, file: file.clone(), size, created: now() });
    save_clips(&s, &clips)?;
    let _ = s.web_tx.send((id.clone(), file));
    println!("Upload: {} hat {} hochgeladen ({})", u.name, id, fmt_gb(size));

    Ok(Json(serde_json::json!({
        "id": id,
        "url": format!("{}/c/{}", s.cfg.public_url, id),
        "used": used_now + size,
        "quota": quota,
    })))
}

fn cleanup_parts(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir.join("clips")) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("part") {
            continue;
        }
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map(|d| d.as_secs() > 86_400).unwrap_or(false);
        if old {
            let _ = std::fs::remove_file(p);
        }
    }
}

async fn remove(State(s): State<S>, headers: HeaderMap, Path(id): Path<String>) -> ApiResult<StatusCode> {
    let u = auth(&s, &headers)?;
    let mut clips = s.clips.lock().await;
    let pos = clips
        .iter()
        .position(|c| c.id == id && c.owner == u.name)
        .ok_or_else(|| err(StatusCode::NOT_FOUND, "Clip nicht gefunden"))?;
    let c = clips.remove(pos);
    let _ = tokio::fs::remove_file(s.dir.join("clips").join(&c.file)).await;
    let _ = tokio::fs::remove_file(web_path(&s.dir, &c.id)).await;
    save_clips(&s, &clips)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn video(State(s): State<S>, Path(id): Path<String>, req: Request) -> Response {
    let file = s.clips.lock().await.iter().find(|c| c.id == id).map(|c| c.file.clone());
    match file {
        Some(f) => ServeFile::new(s.dir.join("clips").join(f)).oneshot(req).await.into_response(),
        None => (StatusCode::NOT_FOUND, "Clip nicht gefunden").into_response(),
    }
}

fn web_path(dir: &std::path::Path, id: &str) -> PathBuf {
    dir.join("clips").join(format!("{id}.web.mp4"))
}

async fn web_video(State(s): State<S>, Path(id): Path<String>, req: Request) -> Response {
    let file = s.clips.lock().await.iter().find(|c| c.id == id).map(|c| c.file.clone());
    let Some(f) = file else { return (StatusCode::NOT_FOUND, "Clip nicht gefunden").into_response() };
    let web = web_path(&s.dir, &id);
    let p = if web.exists() { web } else { s.dir.join("clips").join(f) };
    ServeFile::new(p).oneshot(req).await.into_response()
}

async fn transcode(dir: &std::path::Path, id: &str, file: &str) -> bool {
    let src = dir.join("clips").join(file);
    let tmp = dir.join("clips").join(format!("{id}.webtmp.mp4"));
    let hw: &[&str] = &["-hwaccel", "vaapi", "-hwaccel_device", "/dev/dri/renderD128", "-hwaccel_output_format", "vaapi"];
    let attempts: [(&[&str], &[&str]); 2] = [
        (hw, &["-c:v", "h264_vaapi", "-b:v", "8M", "-maxrate", "10M", "-bufsize", "16M"]),
        (&[], &["-c:v", "libx264", "-preset", "veryfast", "-b:v", "8M", "-maxrate", "10M", "-bufsize", "16M", "-pix_fmt", "yuv420p"]),
    ];
    for (pre, enc) in attempts {
        let ok = tokio::process::Command::new("nice")
            .args(["-n", "15", "ffmpeg", "-hide_banner", "-loglevel", "error", "-y"])
            .args(pre)
            .arg("-i")
            .arg(&src)
            .args(enc)
            .args(["-c:a", "aac", "-b:a", "160k", "-movflags", "+faststart"])
            .arg(&tmp)
            .stdin(std::process::Stdio::null())
            .status()
            .await
            .map(|st| st.success())
            .unwrap_or(false);
        if ok && tokio::fs::rename(&tmp, web_path(dir, id)).await.is_ok() {
            return true;
        }
        let _ = tokio::fs::remove_file(&tmp).await;
    }
    false
}

async fn web_worker(dir: PathBuf, mut rx: tokio::sync::mpsc::UnboundedReceiver<(String, String)>) {
    while let Some((id, file)) = rx.recv().await {
        if web_path(&dir, &id).exists() || !dir.join("clips").join(&file).exists() {
            continue;
        }
        let t = std::time::Instant::now();
        if transcode(&dir, &id, &file).await {
            println!("Web-Version: {id} fertig ({:.0}s)", t.elapsed().as_secs_f32());
        } else {
            println!("Web-Version: {id} fehlgeschlagen, Original wird gestreamt");
        }
    }
}

async fn share_page(State(s): State<S>, Path(id): Path<String>) -> Response {
    let clip = s.clips.lock().await.iter().find(|c| c.id == id).cloned();
    let Some(c) = clip else {
        return (StatusCode::NOT_FOUND, Html(page("Clip nicht gefunden", "<p class=\"muted\">Dieser Clip existiert nicht (mehr).</p>".into(), ""))).into_response();
    };
    let base = &s.cfg.public_url;
    let vurl = format!("{base}/v/{}", c.id);
    let wurl = format!("{base}/w/{}", c.id);
    let ext = c.file.rsplit('.').next().unwrap_or("mp4");
    let mime = match ext { "webm" => "video/webm", "mkv" => "video/x-matroska", "mov" => "video/quicktime", _ => "video/mp4" };
    let game = if c.game.is_empty() { String::new() } else { format!("<span class=\"tag\">{}</span>", esc(&c.game)) };
    let meta = format!(
        r##"<meta property="og:type" content="video.other">
<meta property="og:title" content="{t}">
<meta property="og:site_name" content="Clips Flow">
<meta property="og:url" content="{base}/c/{id}">
<meta property="og:video" content="{v}">
<meta property="og:video:secure_url" content="{v}">
<meta property="og:video:type" content="{mime}">
<meta property="og:video:width" content="1920">
<meta property="og:video:height" content="1080">
<meta name="twitter:card" content="player">
<meta name="theme-color" content="#a855f7">"##,
        t = esc(&c.title), id = c.id, v = wurl
    );
    let body = format!(
        r#"<div class="head">{game}<h1>{t}</h1><p class="muted">geteilt von {o}</p></div>
<video src="{w}" controls autoplay playsinline preload="auto"></video>
<div class="actions"><a class="btn" href="{v}" download>Herunterladen (Originalqualität)</a></div>"#,
        t = esc(&c.title), o = esc(&c.owner), v = vurl, w = wurl
    );
    Html(page(&c.title, body, &meta)).into_response()
}

fn page(title: &str, body: String, meta: &str) -> String {
    format!(
        r#"<!doctype html><html lang="de"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>{t} · Clips Flow</title><link rel="icon" href="/logo.png">{meta}
<style>
:root{{color-scheme:dark}}*{{box-sizing:border-box}}
body{{margin:0;min-height:100vh;font:15px/1.5 system-ui,"Segoe UI",sans-serif;color:#eef0f6;background:#07070c;
background-image:radial-gradient(900px 500px at 80% -10%,rgba(168,85,247,.25),transparent 60%),radial-gradient(700px 400px at 0% 110%,rgba(56,189,248,.18),transparent 60%);
display:flex;flex-direction:column;align-items:center;padding:32px 16px}}
.wrap{{width:100%;max-width:1100px}}
.brand{{display:flex;align-items:center;gap:10px;font-weight:800;margin-bottom:28px;letter-spacing:-.01em}}
.brand{{text-decoration:none;color:inherit}}.logo{{width:30px;height:30px;filter:drop-shadow(0 0 12px rgba(160,80,255,.55))}}
h1{{margin:6px 0 2px;font-size:26px;letter-spacing:-.02em}}.muted{{color:#8a8fa3;margin:0}}
.tag{{display:inline-block;padding:3px 10px;border-radius:99px;background:rgba(168,85,247,.18);color:#d8c6ff;font-size:12px;font-weight:700}}
video{{width:100%;margin-top:18px;border-radius:16px;background:#000;border:1px solid rgba(255,255,255,.08);box-shadow:0 30px 80px -20px rgba(0,0,0,.8)}}
.actions{{margin-top:16px}}.btn{{display:inline-block;padding:10px 18px;border-radius:10px;background:linear-gradient(135deg,#7c5cff,#c34bff 50%,#ff4fa3);color:#fff;text-decoration:none;font-weight:700}}
.btn.big{{margin:26px 0 8px;padding:16px 26px;font-size:17px;border-radius:14px;box-shadow:0 14px 40px -10px rgba(195,75,255,.8)}}
.btn.big:hover{{filter:brightness(1.1)}}
.lead{{font-size:17px;max-width:640px;margin-top:8px}}
h1{{font-size:clamp(28px,5vw,42px)}}
.card{{margin-top:24px;padding:18px 22px;border-radius:16px;background:rgba(20,20,33,.82);border:1px solid rgba(255,255,255,.08);max-width:720px}}
.card h3{{margin:0 0 8px;font-size:13px;text-transform:uppercase;letter-spacing:.1em;color:#a9a9c2}}
.card ol{{margin:0;padding-left:20px}}.card li{{margin:6px 0}}
code{{background:rgba(255,255,255,.08);padding:2px 7px;border-radius:6px}}
</style></head><body><div class="wrap"><a class="brand" href="/"><img class="logo" src="/logo.png" alt="">Clips Flow</a>{body}</div></body></html>"#,
        t = esc(title)
    )
}

async fn index(State(s): State<S>) -> Html<String> {
    let latest: Option<serde_json::Value> = read_json(&s.dir.join("download").join("latest.json"));
    let size = std::fs::metadata(s.dir.join("download").join("ClipsFlow-Setup.exe")).map(|m| m.len()).unwrap_or(0);
    let get = |k: &str| latest.as_ref().and_then(|l| l.get(k)).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let version = get("version");
    let notes = get("notes");
    let notes_html: String = notes
        .split(['\n', '·'])
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(|n| format!("<li>{}</li>", esc(n)))
        .collect();
    let d = get("pub_date");
    let date = if d.len() >= 10 { format!("{}.{}.{}", &d[8..10], &d[5..7], &d[0..4]) } else { "–".into() };
    let mb = if size > 0 { format!("{:.1}", size as f64 / 1_048_576.0).replace('.', ",") } else { "–".into() };
    let versioned = format!("ClipsFlow_{version}_x64-setup.exe");
    let dl = if !version.is_empty() && s.dir.join("download").join(&versioned).is_file() { versioned } else { "ClipsFlow-Setup.exe".into() };
    Html(
        LANDING
            .replace("/download/ClipsFlow-Setup.exe", &format!("/download/{dl}"))
            .replace("{{VERSION}}", &esc(if version.is_empty() { "–" } else { &version }))
            .replace("{{SIZE_MB}}", &mb)
            .replace("{{DATE}}", &date)
            .replace("{{DOWNLOADS}}", &fmt_count(s.downloads.load(Ordering::SeqCst)))
            .replace("{{NOTES_HTML}}", if notes_html.is_empty() { "<li>Verbesserungen und Fehlerbehebungen</li>" } else { &notes_html }),
    )
}

const LANDING: &str = include_str!("../assets/landing.html");
const LOGO: &[u8] = include_bytes!("../assets/logo.png");

async fn logo() -> Response {
    ([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "public, max-age=86400")], LOGO).into_response()
}

fn download_file(s: &S, name: &str) -> Option<PathBuf> {
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) || name.starts_with('.') {
        return None;
    }
    let p = s.dir.join("download").join(name);
    p.is_file().then_some(p)
}

/// A new download from a person: the installer, fetched by a browser (the app's own
/// updater sends "ClipsFlow" as user agent), from the start, not again within 6 h.
fn counts_as_download(s: &S, name: &str, req: &Request) -> bool {
    let h = req.headers();
    let hv = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).unwrap_or("");
    if req.method() != axum::http::Method::GET || !name.ends_with(".exe") || hv("user-agent").starts_with("ClipsFlow") {
        return false;
    }
    let range = hv("range");
    if !range.is_empty() && !range.starts_with("bytes=0-") {
        return false;
    }
    let ip = [hv("cf-connecting-ip"), hv("x-forwarded-for").split(',').next().unwrap_or("").trim()]
        .into_iter()
        .find(|v| !v.is_empty())
        .unwrap_or("?")
        .to_string();
    let now = now();
    let mut recent = s.recent_dl.lock().unwrap();
    recent.retain(|_, t| now - *t < DOWNLOAD_REPEAT_SECS);
    if recent.contains_key(&ip) {
        return false;
    }
    recent.insert(ip, now);
    true
}

fn count_download(s: &S) {
    let n = s.downloads.fetch_add(1, Ordering::SeqCst) + 1;
    let _ = write_json(&s.dir.join("stats.json"), &Stats { downloads: n });
}

async fn stats(State(s): State<S>) -> Response {
    let body = Json(serde_json::json!({ "downloads": s.downloads.load(Ordering::SeqCst) }));
    ([(header::CACHE_CONTROL, "no-store"), (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")], body).into_response()
}

/// 1234 -> "1.234"
fn fmt_count(n: u64) -> String {
    let d = n.to_string();
    let mut out = String::new();
    for (i, c) in d.chars().enumerate() {
        if i > 0 && (d.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(c);
    }
    out
}

async fn download(State(s): State<S>, Path(name): Path<String>, req: Request) -> Response {
    let Some(p) = download_file(&s, &name) else {
        return (StatusCode::NOT_FOUND, "Datei nicht gefunden").into_response();
    };
    let counted = counts_as_download(&s, &name, &req);
    let mut res = ServeFile::new(p).oneshot(req).await.into_response();
    if counted && res.status().is_success() {
        count_download(&s);
    }
    // .exe never cached by Cloudflare, otherwise downloads skip the server and the counter
    if !name.contains('_') || name.ends_with(".exe") {
        res.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    }
    if name.ends_with(".exe") {
        if let Ok(v) = format!("attachment; filename=\"{name}\"").parse() {
            res.headers_mut().insert(header::CONTENT_DISPOSITION, v);
        }
    }
    res
}

async fn update_manifest(State(s): State<S>) -> Response {
    match std::fs::read(s.dir.join("download").join("latest.json")) {
        Ok(b) => ([(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-cache")], b).into_response(),
        Err(_) => StatusCode::NO_CONTENT.into_response(),
    }
}

fn load_config(dir: &std::path::Path) -> Config {
    read_json(&dir.join("config.json")).unwrap_or_else(|| {
        eprintln!("Keine Konfiguration gefunden. Zuerst ausführen: lightclips-server setup <domain>");
        std::process::exit(1);
    })
}

fn cli_setup(dir: &std::path::Path, args: &[String]) {
    let Some(domain) = args.first() else {
        eprintln!("Nutzung: lightclips-server setup <domain> [port]");
        std::process::exit(1);
    };
    let port = args.get(1).map(|p| p.as_str()).unwrap_or("8787");
    let public_url = if domain.starts_with("http") { domain.trim_end_matches('/').to_string() } else { format!("https://{domain}") };
    std::fs::create_dir_all(dir.join("clips")).expect("Datenordner konnte nicht erstellt werden");
    let cfg = Config { bind: format!("127.0.0.1:{port}"), public_url, quota_gb: 10 };
    write_json(&dir.join("config.json"), &cfg).expect("config.json konnte nicht geschrieben werden");
    println!("✓ Konfiguration gespeichert: {}", dir.join("config.json").display());
    println!("  Öffentliche URL: {}", cfg.public_url);
    println!("  Lauscht auf:     {}", cfg.bind);
    println!("  Limit pro Nutzer: {} GB", cfg.quota_gb);
}

fn cli_user(dir: &std::path::Path, args: &[String]) {
    let mut users = load_users(dir);
    let clips: Vec<Clip> = read_json(&dir.join("clips.json")).unwrap_or_default();
    let save = |users: &Vec<User>| write_json(&dir.join("users.json"), users).expect("users.json konnte nicht geschrieben werden");
    match (args.first().map(|s| s.as_str()), args.get(1)) {
        (Some("add"), Some(name)) => {
            if users.iter().any(|u| &u.name == name) {
                eprintln!("Nutzer '{name}' gibt es schon. Neuen Schlüssel: lightclips-server user reset {name}");
                std::process::exit(1);
            }
            let token = new_token();
            users.push(User { name: name.clone(), token: token.clone(), created: now() });
            save(&users);
            println!("✓ Nutzer '{name}' angelegt.\n  Zugangsschlüssel: {token}");
        }
        (Some("reset"), Some(name)) => {
            let Some(u) = users.iter_mut().find(|u| &u.name == name) else {
                eprintln!("Nutzer '{name}' nicht gefunden");
                std::process::exit(1);
            };
            u.token = new_token();
            let t = u.token.clone();
            save(&users);
            println!("✓ Neuer Schlüssel für '{name}': {t}");
        }
        (Some("remove"), Some(name)) => {
            let before = users.len();
            users.retain(|u| &u.name != name);
            if users.len() == before {
                eprintln!("Nutzer '{name}' nicht gefunden");
                std::process::exit(1);
            }
            save(&users);
            println!("✓ Nutzer '{name}' entfernt (Clips bleiben erhalten).");
        }
        (Some("list"), _) => {
            if users.is_empty() {
                println!("Noch keine Nutzer. Anlegen: lightclips-server user add <name>");
            }
            for u in &users {
                println!("{:<20} {:>10}  {} Clips", u.name, fmt_gb(used_by(&clips, &u.name)), clips.iter().filter(|c| c.owner == u.name).count());
            }
        }
        _ => {
            eprintln!("Nutzung: lightclips-server user <add|list|remove|reset> [name]");
            std::process::exit(1);
        }
    }
}

async fn serve(dir: PathBuf) {
    let cfg = load_config(&dir);
    std::fs::create_dir_all(dir.join("clips")).expect("Datenordner fehlt");
    {
        let dir = dir.clone();
        tokio::spawn(async move {
            let mut every = tokio::time::interval(std::time::Duration::from_secs(3600));
            loop {
                every.tick().await;
                let d = dir.clone();
                let _ = tokio::task::spawn_blocking(move || cleanup_parts(&d)).await;
            }
        });
    }
    let clips: Vec<Clip> = read_json(&dir.join("clips.json")).unwrap_or_default();
    let bind = cfg.bind.clone();
    for e in std::fs::read_dir(dir.join("clips")).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().ends_with(".webtmp.mp4") {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let (web_tx, web_rx) = tokio::sync::mpsc::unbounded_channel();
    for c in &clips {
        let _ = web_tx.send((c.id.clone(), c.file.clone()));
    }
    tokio::spawn(web_worker(dir.clone(), web_rx));
    let downloads = read_json::<Stats>(&dir.join("stats.json")).unwrap_or_default().downloads;
    let state: S = Arc::new(AppState {
        dir,
        cfg,
        clips: Mutex::new(clips),
        web_tx,
        downloads: AtomicU64::new(downloads),
        recent_dl: Default::default(),
    });

    let app = Router::new()
        .route("/", get(index))
        .route("/logo.png", get(logo))
        .route("/download/{name}", get(download))
        .route("/update/latest.json", get(update_manifest))
        .route("/api/health", get(|| async { "ok" }))
        .route("/api/stats", get(stats))
        .route("/api/me", get(me))
        .route("/api/clips", get(list).post(upload))
        .route("/api/clips/chunk", post(upload_chunk))
        .route("/api/clips/{id}", delete(remove))
        .route("/c/{id}", get(share_page))
        .route("/v/{id}", get(video))
        .route("/w/{id}", get(web_video))
        .layer(DefaultBodyLimit::disable())
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(&bind).await.expect("Port belegt?");
    println!("LightClips Server läuft auf {bind}");
    axum::serve(listener, app).await.unwrap();
}

#[cfg(test)]
mod tests {
    #[test]
    fn count_format() {
        assert_eq!(super::fmt_count(0), "0");
        assert_eq!(super::fmt_count(999), "999");
        assert_eq!(super::fmt_count(1234), "1.234");
        assert_eq!(super::fmt_count(1234567), "1.234.567");
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = data_dir();
    match args.first().map(|s| s.as_str()) {
        Some("serve") => serve(dir).await,
        Some("setup") => cli_setup(&dir, &args[1..]),
        Some("user") => cli_user(&dir, &args[1..]),
        _ => {
            println!("LightClips Server\n");
            println!("  setup <domain> [port]   Konfiguration anlegen");
            println!("  serve                   Server starten");
            println!("  user add <name>         Kollegen anlegen");
            println!("  user list               Nutzer & Speicher anzeigen");
            println!("  user remove <name>      Nutzer entfernen");
            println!("  user reset <name>       Neuen Schlüssel erzeugen");
        }
    }
}
