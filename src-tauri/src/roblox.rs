//! Which Roblox game (experience) is running: the place id comes from the newest
//! Roblox client log, the name from the public Roblox web API (cached per place).

use std::{
    collections::HashMap,
    io::{Read, Seek, SeekFrom},
    path::PathBuf,
    sync::{LazyLock, Mutex},
    time::Duration,
};

#[derive(Default)]
struct State {
    log: PathBuf,
    read: u64,
    place: u64,
    names: HashMap<u64, String>,
    fetching: bool,
}

static ST: LazyLock<Mutex<State>> = LazyLock::new(Default::default);

/// Called every few seconds while Roblox runs: follows the log, fetches the name of a new place.
pub fn refresh() {
    let place = {
        let mut st = ST.lock().unwrap();
        follow_log(&mut st);
        if st.place == 0 || st.fetching || st.names.contains_key(&st.place) {
            return;
        }
        st.fetching = true;
        st.place
    };
    std::thread::spawn(move || {
        let name = crate::cloud::block_on(fetch_name(place));
        let mut st = ST.lock().unwrap();
        st.fetching = false;
        match name {
            Ok(n) => {
                st.names.insert(place, n);
            }
            Err(e) => crate::core::rlog(&format!("Roblox-Spielname für Place {place} nicht geladen: {e}")),
        }
    });
}

/// Name of the Roblox game you're in right now, if known.
pub fn current_name() -> Option<String> {
    let mut st = ST.lock().unwrap();
    follow_log(&mut st);
    st.names.get(&st.place).cloned()
}

/// Reads only what was added to the newest player log since the last call.
fn follow_log(st: &mut State) {
    let Some(log) = newest_log() else { return };
    if log != st.log {
        st.log = log;
        st.read = 0;
        st.place = 0;
    }
    let Ok(mut f) = std::fs::File::open(&st.log) else { return };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if len < st.read {
        st.read = 0;
    }
    if len == st.read || f.seek(SeekFrom::Start(st.read)).is_err() {
        return;
    }
    let mut buf = Vec::new();
    if f.read_to_end(&mut buf).is_err() {
        return;
    }
    // only complete lines, a half-written one is read again next time
    let end = buf.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
    st.read += end as u64;
    if let Some(p) = last_place(&String::from_utf8_lossy(&buf[..end])) {
        st.place = p;
    }
}

fn newest_log() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Roblox").join("logs");
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.contains("_Player_") && !n.contains("CrashHandler") && n.ends_with(".log")
        })
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .map(|e| e.path())
}

/// `... ! Joining game '<job>' place 85144937817055 at 10.0.0.1`
fn last_place(text: &str) -> Option<u64> {
    text.lines().rev().find_map(|l| {
        let rest = &l[l.find("! Joining game '")?..];
        let digits: String = rest[rest.find(" place ")? + 7..].chars().take_while(char::is_ascii_digit).collect();
        digits.parse().ok()
    })
}

async fn fetch_name(place: u64) -> Result<String, String> {
    let http = reqwest::Client::builder().timeout(Duration::from_secs(8)).user_agent("ClipsFlow").build().map_err(|e| e.to_string())?;
    let get = |url: String| {
        let http = http.clone();
        async move { http.get(url).send().await.map_err(|e| e.to_string())?.json::<serde_json::Value>().await.map_err(|e| e.to_string()) }
    };
    let u = get(format!("https://apis.roblox.com/universes/v1/places/{place}/universe")).await?;
    let universe = u["universeId"].as_u64().ok_or("keine Universe-ID")?;
    let g = get(format!("https://games.roblox.com/v1/games?universeIds={universe}")).await?;
    let name = clean(g["data"][0]["name"].as_str().ok_or("kein Name")?);
    if name.is_empty() {
        return Err("leerer Name".into());
    }
    Ok(name)
}

/// "[🔥UPD] GUILD WARS ❄️" -> "GUILD WARS": drops [tags], (tags) and emojis.
fn clean(name: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in name.chars() {
        match c {
            '[' | '(' | '【' => depth += 1,
            ']' | ')' | '】' => depth = (depth - 1).max(0),
            _ if depth > 0 => {}
            c if c.is_alphanumeric() || " -'!&.,+".contains(c) => out.push(c),
            _ => out.push(' '),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ").trim_matches(['-', '.', ',', ' ']).to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn names() {
        assert_eq!(super::clean("[🔥UPD] GUILD WARS ❄️"), "GUILD WARS");
        assert_eq!(super::clean("Blox Fruits"), "Blox Fruits");
        assert_eq!(super::clean("🌱 Grow a Garden 🌱"), "Grow a Garden");
        assert_eq!(super::clean("Steal a Brainrot (UPDATE!)"), "Steal a Brainrot");
        assert_eq!(super::clean("Murder Mystery 2"), "Murder Mystery 2");
    }

    #[test]
    fn place_from_log() {
        let log = "x [FLog::Output] ! Joining game 'aa-bb' place 111 at 1.2.3.4\n\
                   y other line\n\
                   z [FLog::Output] ! Joining game 'cc-dd' place 85144937817055 at 10.30.3.170\n";
        assert_eq!(super::last_place(log), Some(85144937817055));
        assert_eq!(super::last_place("nothing here"), None);
    }
}
