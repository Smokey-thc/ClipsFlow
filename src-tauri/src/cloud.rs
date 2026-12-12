use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    time::{Duration, Instant},
};
use tokio_util::io::ReaderStream;

use crate::settings::{self, Settings};

#[derive(Serialize, Deserialize, Clone)]
pub struct Account {
    pub name: String,
    pub used: u64,
    pub quota: u64,
}

#[derive(Serialize, Deserialize)]
pub struct UploadResult {
    pub id: String,
    pub url: String,
    pub used: u64,
    pub quota: u64,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct RemoteClip {
    pub id: String,
    pub title: String,
    pub game: String,
    pub size: u64,
    pub created: u64,
    pub url: String,
}

pub fn block_on<F: std::future::Future>(f: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread().enable_all().build().expect("Laufzeit").block_on(f)
}

fn load() -> Result<Settings, String> {
    let s = settings::read();
    if s.server_url.is_empty() || s.token.is_empty() {
        return Err("Kein Server verbunden – trag ihn in den Einstellungen ein.".into());
    }
    Ok(s)
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .user_agent("ClipsFlow")
        .build()
        .expect("HTTP-Client")
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

async fn check(r: reqwest::Response) -> Result<reqwest::Response, String> {
    if r.status().is_success() {
        return Ok(r);
    }
    let status = r.status();
    let msg = r
        .json::<serde_json::Value>()
        .await
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(String::from));
    Err(msg.unwrap_or_else(|| format!("Server antwortet mit {status}")))
}

fn net_err(e: reqwest::Error) -> String {
    if e.is_connect() || e.is_timeout() {
        "Server nicht erreichbar – Adresse prüfen.".into()
    } else {
        e.to_string()
    }
}

pub async fn account_info() -> Result<Account, String> {
    let s = load()?;
    let r = client()
        .get(format!("{}/api/me", s.server_url))
        .bearer_auth(&s.token)
        .send()
        .await
        .map_err(net_err)?;
    check(r).await?.json().await.map_err(|e| e.to_string())
}

pub async fn list_remote() -> Result<Vec<RemoteClip>, String> {
    let s = load()?;
    let r = client()
        .get(format!("{}/api/clips", s.server_url))
        .bearer_auth(&s.token)
        .send()
        .await
        .map_err(net_err)?;
    check(r).await?.json().await.map_err(|e| e.to_string())
}

pub async fn delete_remote(id: String) -> Result<(), String> {
    let s = load()?;
    let r = client()
        .delete(format!("{}/api/clips/{}", s.server_url, enc(&id)))
        .bearer_auth(&s.token)
        .send()
        .await
        .map_err(net_err)?;
    check(r).await.map(|_| ())
}

const CHUNK: u64 = 32 * 1024 * 1024;

pub async fn upload_clip(path: String, title: String, game: String, progress: std::sync::Arc<dyn Fn(u64, u64) + Send + Sync>) -> Result<UploadResult, String> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};

    let s = load()?;
    let total = tokio::fs::metadata(&path).await.map_err(|e| format!("Datei nicht lesbar: {e}"))?.len();
    if total == 0 {
        return Err("Die Datei ist leer.".into());
    }
    let filename = Path::new(&path).file_name().and_then(|n| n.to_str()).unwrap_or("clip.mp4").to_string();
    let upload_id = format!(
        "{:x}{:x}",
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0),
        std::process::id()
    );

    let client = client();
    let mut offset = 0u64;

    loop {
        let len = CHUNK.min(total - offset);
        let mut attempt = 0;
        let resp: serde_json::Value = loop {
            attempt += 1;
            let mut file = tokio::fs::File::open(&path).await.map_err(|e| e.to_string())?;
            file.seek(std::io::SeekFrom::Start(offset)).await.map_err(|e| e.to_string())?;

            let progress = progress.clone();
            let mut sent = offset;
            let mut last_emit = Instant::now() - Duration::from_secs(1);
            let stream = ReaderStream::with_capacity(file.take(len), 256 * 1024).map(move |chunk| {
                if let Ok(c) = &chunk {
                    sent += c.len() as u64;
                    if last_emit.elapsed() > Duration::from_millis(80) || sent == total {
                        last_emit = Instant::now();
                        progress(sent, total);
                    }
                }
                chunk
            });

            let result = client
                .post(format!("{}/api/clips/chunk", s.server_url))
                .bearer_auth(&s.token)
                .header(reqwest::header::CONTENT_LENGTH, len)
                .header("x-upload-id", &upload_id)
                .header("x-offset", offset)
                .header("x-total", total)
                .header("x-filename", enc(&filename))
                .header("x-title", enc(&title))
                .header("x-game", enc(&game))
                .body(reqwest::Body::wrap_stream(stream))
                .send()
                .await;

            match result {
                Ok(r) => break check(r).await?.json().await.map_err(|e| e.to_string())?,
                Err(_) if attempt < 3 => tokio::time::sleep(Duration::from_secs(2)).await,
                Err(e) => return Err(net_err(e)),
            }
        };

        if resp.get("url").is_some() {
            return serde_json::from_value(resp).map_err(|e| e.to_string());
        }
        offset = resp.get("received").and_then(|v| v.as_u64()).unwrap_or(offset + len);
        if offset >= total {
            return Err("Server hat den Upload nicht abgeschlossen.".into());
        }
    }
}
