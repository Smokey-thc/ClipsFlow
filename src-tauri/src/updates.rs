use futures_util::StreamExt;
use serde::Deserialize;
use std::time::Duration;

const ENDPOINT: &str = "https://clips.smokey.gripe/update/latest.json";
const PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEQ2QjVERURDQjdEOTAzRTAKUldUZ0E5bTMzTjYxMXBlM0VyVFRSUklnL2xhNHB2czJicGxVSU4xMkswcnMyTGJyYUNYdmxpVXYK";

#[derive(Clone, Debug, Default)]
pub struct UpdInfo {
    pub version: String,
    pub current: String,
    pub notes: String,
    url: String,
    signature: String,
}

#[derive(Deserialize)]
struct Manifest {
    version: String,
    #[serde(default)]
    notes: String,
    platforms: std::collections::HashMap<String, Platform>,
}

#[derive(Deserialize)]
struct Platform {
    url: String,
    signature: String,
}

fn parse_ver(v: &str) -> Vec<u64> {
    v.trim().trim_start_matches('v').split(['.', '-']).map(|p| p.parse().unwrap_or(0)).collect()
}

pub fn newer(remote: &str, local: &str) -> bool {
    let (mut a, mut b) = (parse_ver(remote), parse_ver(local));
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    a > b
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().connect_timeout(Duration::from_secs(10)).user_agent("ClipsFlow").build().expect("HTTP-Client")
}

pub fn check() -> Result<Option<UpdInfo>, String> {
    crate::cloud::block_on(async {
        let r = client()
            .get(ENDPOINT)
            .header("Cache-Control", "no-cache")
            .send()
            .await
            .map_err(|e| format!("Update-Prüfung fehlgeschlagen: {e}"))?;
        if !r.status().is_success() {
            return Err(format!("Update-Prüfung fehlgeschlagen: Server antwortet mit {}", r.status()));
        }
        let m: Manifest = r.json().await.map_err(|e| format!("Update-Datei unlesbar: {e}"))?;
        if !newer(&m.version, crate::paths::VERSION) {
            return Ok(None);
        }
        let p = m.platforms.get("windows-x86_64").ok_or("Kein Windows-Update in der Update-Datei")?;
        Ok(Some(UpdInfo { version: m.version, current: crate::paths::VERSION.into(), notes: m.notes, url: p.url.clone(), signature: p.signature.clone() }))
    })
}

pub fn verify(data: &[u8], signature_b64: &str) -> Result<(), String> {
    use minisign_verify::{PublicKey, Signature};
    let b64 = |s: &str| -> Result<String, String> {
        let raw = base64_decode(s.trim()).ok_or("Signatur/Schlüssel nicht lesbar")?;
        String::from_utf8(raw).map_err(|_| "Signatur/Schlüssel nicht lesbar".to_string())
    };
    let pk = PublicKey::decode(&b64(PUBKEY)?).map_err(|e| format!("Schlüssel: {e}"))?;
    let sig = Signature::decode(&b64(signature_b64)?).map_err(|e| format!("Signatur: {e}"))?;
    pk.verify(data, &sig, true).map_err(|_| "Die Update-Datei ist nicht korrekt signiert – wird nicht installiert.".to_string())
}

fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        } as u32)
    };
    let bytes: Vec<u8> = s.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=').collect();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        let mut n = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            n |= val(c)? << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(n as u8);
        }
    }
    Some(out)
}

pub fn download_and_install(info: &UpdInfo, progress: impl Fn(u64, u64)) -> Result<std::path::PathBuf, String> {
    let data = crate::cloud::block_on(async {
        let r = client().get(&info.url).send().await.map_err(|e| format!("Download fehlgeschlagen: {e}"))?;
        if !r.status().is_success() {
            return Err(format!("Download fehlgeschlagen: Server antwortet mit {}", r.status()));
        }
        let total = r.content_length().unwrap_or(0);
        let mut data = Vec::with_capacity(total as usize);
        let mut stream = r.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| format!("Download abgebrochen: {e}"))?;
            data.extend_from_slice(&chunk);
            progress(data.len() as u64, total);
        }
        Ok(data)
    })?;
    verify(&data, &info.signature)?;
    let path = std::env::temp_dir().join(format!("ClipsFlow-{}-setup.exe", info.version));
    std::fs::write(&path, &data).map_err(|e| format!("Update nicht speicherbar: {e}"))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    #[test]
    fn versions() {
        assert!(super::newer("0.5.0", "0.4.3"));
        assert!(super::newer("0.10.0", "0.9.9"));
        assert!(!super::newer("0.4.3", "0.4.3"));
        assert!(!super::newer("0.4.2", "0.4.3"));
    }
    #[test]
    fn key_decodes() {
        let raw = super::base64_decode(super::PUBKEY).unwrap();
        let text = String::from_utf8(raw).unwrap();
        assert!(minisign_verify::PublicKey::decode(&text).is_ok());
    }
}
