use serde::Serialize;
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

#[derive(Clone, Copy, Serialize, PartialEq, Debug)]
pub struct Game {
    pub id: &'static str,
    pub name: &'static str,
    pub mark: &'static str,
    pub c: &'static str,
    pub c2: &'static str,
}

struct Def {
    game: Game,
    exes: &'static [&'static str],
    fuzzy: &'static str,
}

const fn def(id: &'static str, name: &'static str, mark: &'static str, c: &'static str, c2: &'static str, exes: &'static [&'static str]) -> Def {
    Def { game: Game { id, name, mark, c, c2 }, exes, fuzzy: "" }
}

const GAMES: &[Def] = &[
    def("fortnite",     "Fortnite",          "FN",  "#a35bff", "#2fc6ff", &["fortniteclient-win64-shipping.exe"]),
    def("roblox",       "Roblox",            "RB",  "#ff3b3b", "#5f6b7a", &["robloxplayerbeta.exe"]),
    Def { fuzzy: "robrun", ..def("robrun", "Rob Run", "RR", "#ffb020", "#2f6bff", &[]) },
    def("minecraft",    "Minecraft",         "MC",  "#4fd16a", "#8b5a2b", &["minecraft.windows.exe"]),
    def("valorant",     "Valorant",          "V",   "#ff4655", "#6d5cff", &["valorant-win64-shipping.exe"]),
    def("cs2",          "Counter-Strike 2",  "CS",  "#f5a623", "#3a6ea5", &["cs2.exe"]),
    def("lol",          "League of Legends", "LoL", "#c89b3c", "#0a8f9c", &["league of legends.exe"]),
    def("rl",           "Rocket League",     "RL",  "#3d9bff", "#ff7a3d", &["rocketleague.exe"]),
    def("apex",         "Apex Legends",      "AL",  "#e0352f", "#5a2a2a", &["r5apex.exe", "r5apex_dx12.exe"]),
    Def { fuzzy: "grandtheftautov", ..def("gta5", "GTA V", "GTA", "#57b847", "#f2a900", &["gta5.exe", "gta5_enhanced.exe"]) },
    Def { fuzzy: "callofduty", ..def("cod", "Call of Duty", "CoD", "#9ccf3a", "#3a3f47", &["cod.exe", "modernwarfare.exe", "blackops6.exe"]) },
    def("overwatch",    "Overwatch 2",       "OW",  "#f99e1a", "#405275", &["overwatch.exe"]),
    Def { fuzzy: "rainbowsixsiege", ..def("r6", "Rainbow Six Siege", "R6", "#7aa7ff", "#2b3a55", &["rainbowsix.exe", "rainbowsix_vulkan.exe", "rainbowsix_be.exe"]) },
    def("pubg",         "PUBG",              "PU",  "#f2a900", "#4a3b1a", &["tslgame.exe"]),
    def("dota2",        "Dota 2",            "D2",  "#d0402b", "#3a1410", &["dota2.exe"]),
    def("fallguys",     "Fall Guys",         "FG",  "#ff5fc8", "#3fd2ff", &["fallguys_client_game.exe"]),
    def("rust",         "Rust",              "RU",  "#cd412b", "#4a3426", &["rustclient.exe"]),
    def("marvelrivals", "Marvel Rivals",     "MR",  "#ffd23f", "#e4003a", &["marvel-win64-shipping.exe"]),
    def("eafc",         "EA Sports FC",      "FC",  "#20e070", "#0b4dff", &["fc25.exe", "fc26.exe"]),
    def("amongus",      "Among Us",          "AU",  "#e0262a", "#38fedb", &["among us.exe"]),
    def("helldivers2",  "Helldivers 2",      "HD",  "#ffe600", "#3b4252", &["helldivers2.exe"]),
    def("dbd",          "Dead by Daylight",  "DbD", "#b31b1b", "#1a1a2e", &["deadbydaylight-win64-shipping.exe"]),
    def("eldenring",    "Elden Ring",        "ER",  "#d4af37", "#3b3426", &["eldenring.exe"]),
    def("lethal",       "Lethal Company",    "LC",  "#ff6b00", "#2b2b2b", &["lethal company.exe"]),
    def("genshin",      "Genshin Impact",    "GI",  "#6fc3df", "#e8c36a", &["genshinimpact.exe"]),
    def("destiny2",     "Destiny 2",         "DS",  "#8ab4f8", "#2a2f45", &["destiny2.exe"]),
];

fn squash(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase()
}

pub const DESKTOP: Game = Game { id: "desktop", name: "Desktop", mark: "PC", c: "#8a8f98", c2: "#4a4f58" };

fn by_id(id: &str) -> Option<Game> {
    if id == DESKTOP.id {
        return Some(DESKTOP);
    }
    GAMES.iter().find(|d| d.game.id == id).map(|d| d.game)
}

pub fn list() -> Vec<Game> {
    GAMES.iter().map(|d| d.game).collect()
}

fn match_process(p: &sysinfo::Process) -> Option<Game> {
    let name = p.name().to_string_lossy().to_lowercase();

    if name == "javaw.exe" || name == "java.exe" {
        let is_mc = p.cmd().iter().any(|a| a.to_string_lossy().to_lowercase().contains("minecraft"));
        return if is_mc { by_id("minecraft") } else { None };
    }

    if let Some(d) = GAMES.iter().find(|d| d.exes.contains(&name.as_str())) {
        return Some(d.game);
    }

    let sq_name = squash(&name);
    let sq_path = p.exe().map(|e| squash(&e.to_string_lossy())).unwrap_or_default();
    GAMES
        .iter()
        .find(|d| !d.fuzzy.is_empty() && (sq_name.contains(d.fuzzy) || sq_path.contains(d.fuzzy)))
        .map(|d| d.game)
}

pub fn detect_pid(sys: &mut System) -> Option<(Game, u32)> {
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .with_memory()
            .with_cmd(UpdateKind::OnlyIfNotSet)
            .with_exe(UpdateKind::OnlyIfNotSet),
    );
    let lib = installed();
    sys.processes()
        .values()
        .filter_map(|p| {
            if let Some(g) = match_process(p) {
                if !crate::native::capture::has_window(p.pid().as_u32()) {
                    return None;
                }
                return Some((g, p.memory(), p.pid().as_u32()));
            }
            let g = match_installed(p, &lib)?;
            crate::native::capture::find_window(p.pid().as_u32())?;
            Some((g, p.memory(), p.pid().as_u32()))
        })
        .max_by_key(|(_, mem, _)| *mem)
        .map(|(g, _, pid)| (g, pid))
}

pub fn game_of_pid(pid: u32) -> Option<Game> {
    let mut sys = System::new();
    let id = sysinfo::Pid::from_u32(pid);
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[id]),
        true,
        ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always).with_exe(UpdateKind::Always),
    );
    let p = sys.process(id)?;
    match_process(p).or_else(|| match_installed(p, &installed()))
}

#[derive(Clone)]
pub struct Installed {
    pub game: Game,
    dir: String,
    exe: String,
}

fn is_helper_exe(name: &str) -> bool {
    const H: &[&str] = &[
        "crash", "report", "helper", "setup", "unins", "redist", "dxsetup", "easyanticheat", "battleye", "beservice", "eac_", "updater",
        "webhelper", "cef", "overlay", "install", "launcherpatcher", "vcredist", "dotnet", "prereq", "benchmark", "config", "settings",
    ];
    let n = name.to_lowercase();
    H.iter().any(|h| n.contains(h))
}

fn is_tool_name(name: &str) -> bool {
    const T: &[&str] = &[
        "steamworks", "redistributable", "wallpaperengine", "steamvr", "proton", "steamlinuxruntime", "crosshairx", "soundpad",
        "losslessscaling", "dedicatedserver", "sdk", "obsstudio", "spacewar", "sourcefilmmaker", "blender", "unrealengine",
    ];
    let n = squash(name);
    T.iter().any(|t| n.contains(t))
}

fn catalog_match(name: &str, exe: &str) -> Option<Game> {
    let exe_name = std::path::Path::new(exe).file_name().map(|f| f.to_string_lossy().to_lowercase()).unwrap_or_default();
    if let Some(d) = GAMES.iter().find(|d| !exe_name.is_empty() && d.exes.contains(&exe_name.as_str())) {
        return Some(d.game);
    }
    let sq = squash(name);
    if sq.is_empty() {
        return None;
    }
    let words = |s: &str| s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect::<Vec<_>>();
    let nw = words(name);
    GAMES
        .iter()
        .find(|d| {
            let cw = words(d.game.name);
            sq == squash(d.game.name) || (!cw.is_empty() && nw.len() >= cw.len() && nw[..cw.len()] == cw[..]) || (!d.fuzzy.is_empty() && sq.contains(d.fuzzy))
        })
        .map(|d| d.game)
}

pub fn dynamic(name: &str) -> Game {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static DYN: Mutex<Option<HashMap<String, Game>>> = Mutex::new(None);
    let key = squash(name);
    let mut m = DYN.lock().unwrap();
    let m = m.get_or_insert_with(HashMap::new);
    if let Some(g) = m.get(&key) {
        return *g;
    }
    let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let mark: String = if words.len() >= 2 { words.iter().take(3).filter_map(|w| w.chars().next()).collect::<String>().to_uppercase() } else { name.chars().filter(|c| c.is_alphanumeric()).take(2).collect::<String>().to_uppercase() };
    const PAL: &[(&str, &str)] = &[("#7c5cff", "#2fc6ff"), ("#ff4fa3", "#7c5cff"), ("#34d399", "#2563eb"), ("#f59e0b", "#ef4444"), ("#38bdf8", "#a855f7"), ("#f472b6", "#fb923c"), ("#22d3ee", "#10b981"), ("#e879f9", "#6366f1")];
    let h = key.bytes().fold(5381u32, |a, b| a.wrapping_mul(33) ^ b as u32);
    let (c, c2) = PAL[h as usize % PAL.len()];
    let g = Game { id: leak(format!("s:{key}")), name: leak(name.trim().to_string()), mark: leak(if mark.is_empty() { "?".into() } else { mark }), c, c2 };
    m.insert(key, g);
    g
}

pub fn lookup(id: &str) -> Option<Game> {
    by_id(id).or_else(|| installed().into_iter().map(|i| i.game).find(|g| g.id == id))
}

pub fn known() -> Vec<Game> {
    let mut v = list();
    for i in installed() {
        if !v.iter().any(|g| g.id == i.game.id) {
            v.push(i.game);
        }
    }
    v
}

pub fn icon_sources() -> Vec<(&'static str, std::path::PathBuf)> {
    installed()
        .into_iter()
        .filter_map(|i| {
            let p = std::path::PathBuf::from(&i.exe);
            (p.is_absolute() && p.is_file()).then_some((i.game.id, p))
        })
        .collect()
}

pub fn installed() -> Vec<Installed> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, Vec<Installed>)>> = Mutex::new(None);
    let mut c = CACHE.lock().unwrap();
    if let Some((t, v)) = c.as_ref() {
        if t.elapsed() < Duration::from_secs(300) {
            return v.clone();
        }
    }
    let v = scan_installed();
    *c = Some((Instant::now(), v.clone()));
    v
}

fn match_installed(p: &sysinfo::Process, lib: &[Installed]) -> Option<Game> {
    let exe = p.exe()?.to_string_lossy().to_lowercase();
    let file = std::path::Path::new(&exe).file_name()?.to_string_lossy().into_owned();
    if is_helper_exe(&file) {
        return None;
    }
    if let Some(i) = lib.iter().find(|i| !i.exe.is_empty() && i.exe == exe) {
        return Some(i.game);
    }
    if let Some(i) = lib.iter().filter(|i| !i.dir.is_empty() && exe.starts_with(&i.dir)).max_by_key(|i| i.dir.len()) {
        return Some(i.game);
    }
    let key = "\\steamapps\\common\\";
    let orig = p.exe()?.to_string_lossy();
    // ASCII lowercase keeps byte positions, so the index fits the original path
    let at = orig.to_ascii_lowercase().find(key)?;
    let rest = &orig[at + key.len()..];
    let folder = rest.split('\\').next()?;
    if folder.is_empty() || is_tool_name(folder) {
        return None;
    }
    Some(catalog_match(folder, &exe).unwrap_or_else(|| dynamic(folder)))
}

fn reg_str(root: windows_sys::Win32::System::Registry::HKEY, key: &str, name: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, RRF_RT_REG_SZ};
    let w = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let mut buf = vec![0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let r = unsafe { RegGetValueW(root, w(key).as_ptr(), w(name).as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr() as _, &mut len) };
    if r != 0 {
        return None;
    }
    let n = (len as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buf[..n.min(buf.len())]))
}

fn reg_subkeys(root: windows_sys::Win32::System::Registry::HKEY, key: &str) -> Vec<String> {
    use windows_sys::Win32::System::Registry::{RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, HKEY, KEY_READ};
    let w: Vec<u16> = key.encode_utf16().chain(std::iter::once(0)).collect();
    let mut out = Vec::new();
    unsafe {
        let mut h: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(root, w.as_ptr(), 0, KEY_READ, &mut h) != 0 {
            return out;
        }
        for i in 0..4096u32 {
            let mut name = [0u16; 256];
            let mut n = name.len() as u32;
            if RegEnumKeyExW(h, i, name.as_mut_ptr(), &mut n, std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) != 0 {
                break;
            }
            out.push(String::from_utf16_lossy(&name[..n as usize]));
        }
        RegCloseKey(h);
    }
    out
}

fn vdf_values(text: &str, key: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| {
            let parts: Vec<&str> = l.split('"').collect();
            (parts.len() >= 4 && parts[1].eq_ignore_ascii_case(key)).then(|| parts[3].replace("\\\\", "\\"))
        })
        .collect()
}

fn scan_installed() -> Vec<Installed> {
    use std::path::{Path, PathBuf};
    use windows_sys::Win32::System::Registry::HKEY_CURRENT_USER;
    let mut out: Vec<Installed> = Vec::new();
    let mut add = |name: &str, dir: Option<&Path>, exe: Option<&Path>| {
        if name.trim().is_empty() || is_tool_name(name) {
            return;
        }
        let exe_s = exe.map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let game = catalog_match(name, &exe_s).unwrap_or_else(|| dynamic(name));
        let dir_s = dir.map(|d| format!("{}\\", d.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase())).unwrap_or_default();
        if let Some(e) = out.iter_mut().find(|i| i.game.id == game.id) {
            if e.dir.is_empty() {
                e.dir = dir_s;
            }
            if e.exe.is_empty() {
                e.exe = exe_s;
            }
            return;
        }
        out.push(Installed { game, dir: dir_s, exe: exe_s });
    };

    if let Some(sp) = reg_str(HKEY_CURRENT_USER, "Software\\Valve\\Steam", "SteamPath") {
        let sp = PathBuf::from(sp.replace('/', "\\"));
        let mut libs = vec![sp.clone()];
        if let Ok(t) = std::fs::read_to_string(sp.join("steamapps").join("libraryfolders.vdf")) {
            for p in vdf_values(&t, "path") {
                let p = PathBuf::from(p);
                if !libs.iter().any(|l| l.to_string_lossy().eq_ignore_ascii_case(&p.to_string_lossy())) {
                    libs.push(p);
                }
            }
        }
        for lib in libs {
            let Ok(rd) = std::fs::read_dir(lib.join("steamapps")) else { continue };
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if !(n.starts_with("appmanifest_") && n.ends_with(".acf")) {
                    continue;
                }
                let Ok(t) = std::fs::read_to_string(e.path()) else { continue };
                let (Some(name), Some(dir)) = (vdf_values(&t, "name").into_iter().next(), vdf_values(&t, "installdir").into_iter().next()) else { continue };
                let d = lib.join("steamapps").join("common").join(&dir);
                if d.is_dir() {
                    add(&name, Some(&d), None);
                }
            }
        }
    }

    if let Ok(rd) = std::fs::read_dir("C:\\ProgramData\\Epic\\EpicGamesLauncher\\Data\\Manifests") {
        for e in rd.flatten() {
            let Ok(t) = std::fs::read_to_string(e.path()) else { continue };
            let Ok(j) = serde_json::from_str::<serde_json::Value>(&t) else { continue };
            let is_game = j["AppCategories"].as_array().is_some_and(|a| a.iter().any(|c| c.as_str() == Some("games")));
            let (Some(name), Some(dir)) = (j["DisplayName"].as_str(), j["InstallLocation"].as_str()) else { continue };
            let d = PathBuf::from(dir);
            if is_game && d.is_dir() {
                let exe = j["LaunchExecutable"].as_str().map(|x| d.join(x.replace('/', "\\")));
                add(name, Some(&d), exe.as_deref());
            }
        }
    }

    for k in reg_subkeys(HKEY_CURRENT_USER, "System\\GameConfigStore\\Children") {
        let Some(exe) = reg_str(HKEY_CURRENT_USER, &format!("System\\GameConfigStore\\Children\\{k}"), "MatchedExeFullPath") else { continue };
        let p = PathBuf::from(&exe);
        let low = exe.to_lowercase();
        let file = p.file_name().map(|f| f.to_string_lossy().to_lowercase()).unwrap_or_default();
        if !p.is_file() || is_helper_exe(&file) || file == "javaw.exe" || file == "java.exe" || low.contains("\\windows\\") || low.contains("\\google\\play games\\") || file.contains("studio") {
            continue;
        }
        let name = match low.find("\\steamapps\\common\\") {
            Some(at) => exe[at + 18..].split('\\').next().unwrap_or("").to_string(),
            None => {
                const TECH: &[&str] = &["binaries", "win64", "win32", "x64", "x86", "bin", "current", "client", "game", "retail", "live"];
                let mut d = p.parent();
                let mut n = String::new();
                while let Some(dd) = d {
                    let f = dd.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                    if !f.is_empty() && !TECH.contains(&f.to_lowercase().as_str()) && !f.to_lowercase().starts_with("version-") {
                        n = f;
                        break;
                    }
                    d = dd.parent();
                }
                n
            }
        };
        let dir = p.parent().map(Path::to_path_buf);
        add(&name, dir.as_deref(), Some(&p));
    }

    if let Some(la) = std::env::var_os("LOCALAPPDATA") {
        let v = PathBuf::from(la).join("Roblox").join("Versions");
        if v.is_dir() {
            let exe = std::fs::read_dir(&v)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path().join("RobloxPlayerBeta.exe"))
                .filter(|p| p.is_file())
                .max_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
            add("Roblox", None, Some(exe.as_deref().unwrap_or(Path::new("robloxplayerbeta.exe"))));
        }
    }
    if let Some(ad) = std::env::var_os("APPDATA") {
        if PathBuf::from(ad).join(".minecraft").is_dir() {
            add("Minecraft", None, None);
        }
    }
    for (f, name) in [("league_of_legends.live", "League of Legends"), ("valorant.live", "Valorant")] {
        if Path::new("C:\\ProgramData\\Riot Games\\Metadata").join(f).exists() {
            add(name, None, None);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn catalog_ids_unique() {
        let ids: Vec<_> = super::list().iter().map(|g| g.id).collect();
        let mut sorted = ids.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(ids.len(), sorted.len(), "doppelte Spiel-ID im Katalog");
        assert!(super::list().iter().all(|g| g.c.starts_with('#') && g.c2.starts_with('#') && !g.mark.is_empty()));
    }

    #[test]
    #[ignore]
    fn detect_live() {
        let mut sys = sysinfo::System::new();
        let all: Vec<_> = {
            super::detect_pid(&mut sys).map(|(g, _)| g);
            sys.processes().values().filter_map(|p| super::match_process(p).map(|g| (g.name, p.name().to_string_lossy().into_owned(), p.memory() / 1_048_576))).collect()
        };
        for (g, exe, mb) in &all {
            println!("gefunden: {g:<20} {exe:<35} {mb} MB");
        }
        println!("=> erkannt: {:?}", super::detect_pid(&mut sys).map(|(g, _)| g));
    }
}
