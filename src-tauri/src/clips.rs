use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Meta {
    pub title: String,
    pub game_id: String,
    pub game: String,
    pub duration: f64,
    pub created: u64,
    pub fav: bool,
    /// Temp clip: unix time when it gets deleted. 0 = normal clip.
    pub expires: u64,
}

/// How long a temp clip (Shift+F8) lives.
pub const TEMP_SECS: u64 = 24 * 3600;

#[derive(Serialize, Clone)]
pub struct LocalClip {
    pub path: String,
    pub file: String,
    pub title: String,
    pub game_id: String,
    pub game: String,
    pub size: u64,
    pub created: u64,
    pub duration: f64,
    pub fav: bool,
    pub thumb: Option<String>,
    pub expires: u64,
}

const VIDEO_EXT: &[&str] = &["mp4", "mkv", "mov", "webm"];

pub fn meta_dir(clip_dir: &Path) -> PathBuf {
    let d = clip_dir.join(".lightclips");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn meta_path(video: &Path) -> PathBuf {
    let dir = video.parent().unwrap_or(Path::new("."));
    meta_dir(dir).join(format!("{}.json", video.file_name().unwrap_or_default().to_string_lossy()))
}

pub fn thumb_path(video: &Path) -> PathBuf {
    let dir = video.parent().unwrap_or(Path::new("."));
    meta_dir(dir).join(format!("{}.jpg", video.file_name().unwrap_or_default().to_string_lossy()))
}

pub fn plain_path(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        p.to_path_buf()
    }
}

pub fn read_meta(video: &Path) -> Meta {
    std::fs::read_to_string(meta_path(video)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn write_meta(video: &Path, m: &Meta) -> Result<(), String> {
    std::fs::write(meta_path(video), serde_json::to_vec_pretty(m).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

fn unix(t: std::time::SystemTime) -> u64 {
    t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn load(video: &Path) -> Option<LocalClip> {
    let md = std::fs::metadata(video).ok()?;
    let mut m = read_meta(video);
    if m.duration <= 0.0 {
        if let Some(d) = crate::native::media::duration(video) {
            m.duration = d;
            let _ = write_meta(video, &m);
        }
    }
    let file = video.file_name()?.to_string_lossy().into_owned();
    let stem = video.file_stem()?.to_string_lossy().into_owned();
    if stem.contains("(gekürzt") {
        if let Some(t) = stamp_from_name(&stem) {
            if m.created > t + 120 {
                m.created = t;
                let _ = write_meta(video, &m);
            }
        }
    }
    let thumb = thumb_path(video);
    Some(LocalClip {
        path: video.to_string_lossy().into_owned(),
        title: if m.title.is_empty() { stem } else { m.title },
        file,
        game_id: if m.game_id.is_empty() { crate::games::DESKTOP.id.to_string() } else { m.game_id },
        game: if m.game.is_empty() { crate::games::DESKTOP.name.to_string() } else { m.game },
        size: md.len(),
        created: if m.created > 0 { m.created } else { md.modified().map(unix).unwrap_or(0) },
        duration: m.duration,
        fav: m.fav,
        thumb: thumb.exists().then(|| thumb.to_string_lossy().into_owned()),
        expires: m.expires,
    })
}

pub fn stamp_from_name(stem: &str) -> Option<u64> {
    use chrono::TimeZone;
    let b = stem.as_bytes();
    (0..b.len().saturating_sub(18)).find_map(|i| {
        let s = stem.get(i..i + 19)?;
        let dt = chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H-%M-%S").ok()?;
        if dt.format("%Y-%m-%d %H-%M-%S").to_string() != s {
            return None;
        }
        chrono::Local.from_local_datetime(&dt).earliest().map(|t| t.timestamp().max(0) as u64)
    })
}

/// Deletes expired temp clips. Favorites are never deleted.
pub fn purge_expired(clip_dir: &Path) -> usize {
    let now = now();
    let mut n = 0;
    for e in std::fs::read_dir(clip_dir).map(|r| r.flatten().collect::<Vec<_>>()).unwrap_or_default() {
        let p = e.path();
        if !p.is_file() || !p.extension().and_then(|x| x.to_str()).map(|x| VIDEO_EXT.contains(&x.to_lowercase().as_str())).unwrap_or(false) {
            continue;
        }
        let m = read_meta(&p);
        if m.expires > 0 && now >= m.expires && !m.fav && delete(&p).is_ok() {
            n += 1;
        }
    }
    n
}

pub fn list(clip_dir: &Path) -> Vec<LocalClip> {
    let mut v: Vec<LocalClip> = std::fs::read_dir(clip_dir)
        .map(|r| r.flatten().collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension().and_then(|x| x.to_str()).map(|x| VIDEO_EXT.contains(&x.to_lowercase().as_str())).unwrap_or(false)
                && !p.to_string_lossy().ends_with(".part.mp4")
        })
        .filter_map(|p| load(&p))
        // hide temp clips that expired but were not purged yet
        .filter(|c| c.expires == 0 || c.fav || now() < c.expires)
        .collect();
    v.sort_by_key(|c| std::cmp::Reverse(c.created));
    v
}

pub fn new_path(clip_dir: &Path, game: &str) -> PathBuf {
    let base = if game.is_empty() { "Clip".to_string() } else { game.to_string() };
    let safe: String = base.chars().map(|c| if r#"<>:"/\|?*"#.contains(c) { '_' } else { c }).collect();
    let stamp = chrono::Local::now().format("%Y-%m-%d %H-%M-%S");
    let mut p = clip_dir.join(format!("{safe} {stamp}.mp4"));
    let mut n = 2;
    while p.exists() {
        p = clip_dir.join(format!("{safe} {stamp} ({n}).mp4"));
        n += 1;
    }
    p
}

pub fn now() -> u64 {
    unix(std::time::SystemTime::now())
}

pub fn delete(video: &Path) -> Result<(), String> {
    std::fs::remove_file(video).map_err(|e| format!("Löschen fehlgeschlagen: {e}"))?;
    let _ = std::fs::remove_file(meta_path(video));
    let _ = std::fs::remove_file(thumb_path(video));
    let dir = video.parent().unwrap_or(Path::new("."));
    let _ = std::fs::remove_file(meta_dir(dir).join(format!("{}.wave", video.file_name().unwrap_or_default().to_string_lossy())));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_from_name() {
        let t = stamp_from_name("Rob Run 2026-12-10 16-26-32 (gekürzt)").unwrap();
        let back = chrono::DateTime::from_timestamp(t as i64, 0).unwrap().with_timezone(&chrono::Local);
        assert_eq!(back.format("%Y-%m-%d %H-%M-%S").to_string(), "2026-12-10 16-26-32");
        assert!(stamp_from_name("Mein Clip").is_none());
    }

    #[test]
    fn expired_temp_clips_are_removed() {
        let dir = std::env::temp_dir().join(format!("lc-temp-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let old = dir.join("a.mp4");
        let fresh = dir.join("b.mp4");
        let fav = dir.join("c.mp4");
        let keep = dir.join("d.mp4");
        for p in [&old, &fresh, &fav, &keep] {
            std::fs::write(p, b"x").unwrap();
        }
        let now = now();
        write_meta(&old, &Meta { expires: now - 1, duration: 1.0, ..Default::default() }).unwrap();
        write_meta(&fresh, &Meta { expires: now + 3600, duration: 1.0, ..Default::default() }).unwrap();
        write_meta(&fav, &Meta { expires: now - 1, fav: true, duration: 1.0, ..Default::default() }).unwrap();
        write_meta(&keep, &Meta { duration: 1.0, ..Default::default() }).unwrap();
        assert_eq!(purge_expired(&dir), 1);
        assert!(!old.exists() && fresh.exists() && fav.exists() && keep.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
