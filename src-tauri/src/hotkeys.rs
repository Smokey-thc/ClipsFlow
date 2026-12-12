use std::sync::{mpsc, Mutex, OnceLock};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Clip,
    Toggle,
    TempClip,
}

const WM_APPLY: u32 = WM_APP + 1;

struct Ctl {
    thread: u32,
    req: mpsc::Sender<(String, String, String, mpsc::Sender<Result<(), String>>)>,
}
static CTL: OnceLock<Mutex<Ctl>> = OnceLock::new();

const KEYS: &[(&str, u16)] = &[
    ("Space", VK_SPACE), ("Enter", VK_RETURN), ("Tab", VK_TAB), ("Backspace", VK_BACK), ("Escape", VK_ESCAPE),
    ("Insert", VK_INSERT), ("Delete", VK_DELETE), ("Home", VK_HOME), ("End", VK_END), ("PageUp", VK_PRIOR), ("PageDown", VK_NEXT),
    ("ArrowUp", VK_UP), ("ArrowDown", VK_DOWN), ("ArrowLeft", VK_LEFT), ("ArrowRight", VK_RIGHT),
    ("Up", VK_UP), ("Down", VK_DOWN), ("Left", VK_LEFT), ("Right", VK_RIGHT),
    ("PrintScreen", VK_SNAPSHOT), ("ScrollLock", VK_SCROLL), ("Pause", VK_PAUSE), ("CapsLock", VK_CAPITAL),
    ("Backquote", VK_OEM_3), ("Minus", VK_OEM_MINUS), ("Equal", VK_OEM_PLUS), ("BracketLeft", VK_OEM_4), ("BracketRight", VK_OEM_6),
    ("Backslash", VK_OEM_5), ("Semicolon", VK_OEM_1), ("Quote", VK_OEM_7), ("Comma", VK_OEM_COMMA), ("Period", VK_OEM_PERIOD),
    ("Slash", VK_OEM_2), ("IntlBackslash", VK_OEM_102),
    ("NumpadAdd", VK_ADD), ("NumpadSubtract", VK_SUBTRACT), ("NumpadMultiply", VK_MULTIPLY), ("NumpadDivide", VK_DIVIDE),
    ("NumpadDecimal", VK_DECIMAL),
    ("MediaPlayPause", VK_MEDIA_PLAY_PAUSE), ("MediaTrackNext", VK_MEDIA_NEXT_TRACK), ("MediaTrackPrevious", VK_MEDIA_PREV_TRACK),
];

pub fn vk_of(name: &str) -> Option<u16> {
    let n = name.trim();
    if let Some((_, vk)) = KEYS.iter().find(|(k, _)| k.eq_ignore_ascii_case(n)) {
        return Some(*vk);
    }
    if let Some(f) = n.strip_prefix('F').or_else(|| n.strip_prefix('f')).and_then(|d| d.parse::<u16>().ok()) {
        if (1..=24).contains(&f) {
            return Some(VK_F1 + f - 1);
        }
    }
    if let Some(d) = n.strip_prefix("Numpad").and_then(|d| d.parse::<u16>().ok()) {
        if d <= 9 {
            return Some(VK_NUMPAD0 + d);
        }
    }
    let n = n.strip_prefix("Key").or_else(|| n.strip_prefix("Digit")).unwrap_or(n);
    if n.len() == 1 {
        let c = n.chars().next()?.to_ascii_uppercase();
        if c.is_ascii_alphanumeric() {
            return Some(c as u16);
        }
    }
    None
}

pub fn name_of(vk: u16) -> Option<String> {
    if let Some((k, _)) = KEYS.iter().find(|(k, v)| *v == vk && !matches!(*k, "Up" | "Down" | "Left" | "Right")) {
        return Some(k.to_string());
    }
    match vk {
        v if (VK_F1..=VK_F24).contains(&v) => Some(format!("F{}", v - VK_F1 + 1)),
        v if (VK_NUMPAD0..=VK_NUMPAD9).contains(&v) => Some(format!("Numpad{}", v - VK_NUMPAD0)),
        v if (b'A' as u16..=b'Z' as u16).contains(&v) || (b'0' as u16..=b'9' as u16).contains(&v) => Some((v as u8 as char).to_string()),
        _ => None,
    }
}

pub fn parse(s: &str) -> Result<Option<(u32, u16)>, String> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(None);
    }
    let bad = || format!("„{s}“ ist kein gültiges Tastenkürzel");
    let mut mods = 0u32;
    let mut key = None;
    for part in s.split('+').map(str::trim) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "strg" => mods |= MOD_CONTROL,
            "shift" => mods |= MOD_SHIFT,
            "alt" => mods |= MOD_ALT,
            "super" | "win" | "meta" | "cmd" => mods |= MOD_WIN,
            _ => {
                if key.is_some() {
                    return Err(bad());
                }
                key = Some(vk_of(part).ok_or_else(bad)?);
            }
        }
    }
    Ok(Some((mods, key.ok_or_else(bad)?)))
}

pub fn start(on: impl Fn(Action) + Send + 'static) {
    let (tx, rx) = mpsc::channel::<(String, String, String, mpsc::Sender<Result<(), String>>)>();
    let (ready_tx, ready_rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("hotkeys".into())
        .spawn(move || unsafe {
            let mut msg: MSG = std::mem::zeroed();
            PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
            let _ = ready_tx.send(GetCurrentThreadId());
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                match msg.message {
                    WM_HOTKEY => on(match msg.wParam { 1 => Action::Clip, 3 => Action::TempClip, _ => Action::Toggle }),
                    WM_APPLY => {
                        while let Ok((clip, toggle, temp, reply)) = rx.try_recv() {
                            let _ = reply.send(register(&clip, &toggle, &temp));
                        }
                    }
                    _ => {}
                }
            }
        })
        .expect("Kürzel-Thread");
    let thread = ready_rx.recv().unwrap_or(0);
    let _ = CTL.set(Mutex::new(Ctl { thread, req: tx }));
}

fn register(clip: &str, toggle: &str, temp: &str) -> Result<(), String> {
    unsafe {
        UnregisterHotKey(std::ptr::null_mut(), 1);
        UnregisterHotKey(std::ptr::null_mut(), 2);
        UnregisterHotKey(std::ptr::null_mut(), 3);
    }
    let c = parse(clip)?;
    let t = parse(toggle)?;
    let x = parse(temp)?;
    if (c.is_some() && (c == t || c == x)) || (t.is_some() && t == x) {
        return Err("Zwei Aktionen haben dasselbe Kürzel.".into());
    }
    for (id, k, label) in [(1, c, clip), (2, t, toggle), (3, x, temp)] {
        if let Some((mods, vk)) = k {
            if unsafe { RegisterHotKey(std::ptr::null_mut(), id, mods | MOD_NOREPEAT, vk as u32) } == 0 {
                return Err(format!("{label} ist schon von einem anderen Programm belegt."));
            }
        }
    }
    Ok(())
}

pub fn apply(clip: &str, toggle: &str, temp: &str) -> Result<(), String> {
    let ctl = CTL.get().ok_or("Kürzel-Thread läuft nicht")?.lock().unwrap();
    let (tx, rx) = mpsc::channel();
    ctl.req.send((clip.to_string(), toggle.to_string(), temp.to_string(), tx)).map_err(|e| e.to_string())?;
    unsafe {
        PostThreadMessageW(ctl.thread, WM_APPLY, 0, 0);
    }
    rx.recv_timeout(std::time::Duration::from_secs(3)).map_err(|_| "Kürzel-Thread antwortet nicht".to_string())?
}

pub fn pressed_now() -> (Vec<&'static str>, Option<u16>) {
    unsafe {
        let down = |vk: u16| (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0;
        let mut mods = Vec::new();
        if down(VK_CONTROL) {
            mods.push("Ctrl");
        }
        if down(VK_SHIFT) {
            mods.push("Shift");
        }
        if down(VK_MENU) {
            mods.push("Alt");
        }
        if down(VK_LWIN) || down(VK_RWIN) {
            mods.push("Super");
        }
        let skip = [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN, VK_LCONTROL, VK_RCONTROL, VK_LSHIFT, VK_RSHIFT, VK_LMENU, VK_RMENU];
        let key = (0x08u16..0xFF).find(|&vk| !skip.contains(&vk) && down(vk) && name_of(vk).is_some());
        (mods, key)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn formats_parse() {
        for k in ["F8", "Ctrl+Shift+C", "Alt+F10", "Ctrl+1", "Shift+Numpad1", "Ctrl+Alt+Space", "Super+F9", "Ctrl+Backquote", "Insert", "PageUp", "PageDown"] {
            assert!(super::parse(k).unwrap().is_some(), "{k} nicht erkannt");
        }
        assert!(super::parse("").unwrap().is_none());
        assert!(super::parse("Quatsch+Taste").is_err());
        for vk in [0x77u16, 0x22, 0x61, 0x43, 0xC0] {
            let n = super::name_of(vk).unwrap();
            assert_eq!(super::vk_of(&n), Some(vk), "{n}");
        }
    }
}
