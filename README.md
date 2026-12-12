<p align="center"><img src="ui/logo.png" width="96" alt=""></p>

<h1 align="center">Clips Flow</h1>

<p align="center"><b><a href="https://clips.smokey.gripe">Website & Download</a></b></p>

A lightweight game clip recorder for Windows, written in Rust. Keeps a replay buffer in the background and saves the last few minutes with one key — no FFmpeg, no browser engine, no account, no ads.

The UI is drawn directly with egui, capture runs on the GPU, and encoding uses the hardware encoder of your graphics card (NVENC, AMD AMF or Media Foundation). Idle, the app sits at around 90 MB RAM.

## Features

- **Replay buffer** — records continuously to a ring buffer on disk; press a key to save the last 15 s up to 5 min
- **Temp clips** — a second hotkey (default `Shift+F8`) saves a clip that deletes itself after 24 hours; pin it with a right-click if you want to keep it
- **Automatic game detection** — Steam, Epic, the Windows game list, Riot, Roblox and Minecraft; a game only counts while its window is in front, everything else is saved as *Desktop*
- **Real game icons** — pulled straight from the game's `.exe` (or its window) and shown in the sidebar
- **Per-game profiles** — FPS (30 – 240 or custom), quality, resolution and "game window only" per game
- **Game window only** — capture just the game window, so Discord, notifications and overlays stay out
- **Separate audio tracks** — mix, game and mic as their own tracks in the MP4
- **Mic noise suppression** — RNNoise (pure Rust) plus a high-pass and an optional voice gate, light enough to run all the time
- **Clip library** — search, favourites, trim with a real waveform, rename, share links
- **Share server (optional)** — self-hosted upload server with per-user quota, link pages and a download page
- **Auto updates** — signed with minisign, checked on start and every 6 hours
- **Overlay & sound feedback** — small on-screen confirmation and a configurable sound when a clip is saved

Windows 10 / 11 only — capture uses Windows.Graphics.Capture and the encoders are Windows APIs.

## Install

Download `ClipsFlow-Setup.exe` from **[clips.smokey.gripe](https://clips.smokey.gripe)** and run it. The setup is the app itself: it copies itself to `%LOCALAPPDATA%\Clips Flow`, adds a Start menu entry and starts.

Default hotkeys:

| Key | Action |
|---|---|
| `F8` | Save clip |
| `Shift+F8` | Save temp clip (deleted after 24 h) |

Both can be changed under *Settings → Hotkeys*.

## Build

Requirements: Rust (stable, MSVC toolchain) and the Visual Studio Build Tools.

```powershell
git clone https://github.com/Smokey-thc/ClipsFlow.git
cd ClipsFlow\src-tauri
cargo build --release
.\target\release\lightclips.exe
```

The binary is self-contained: icons, fonts and shaders are compiled in.

### Share server

Runs on Linux with systemd (tested on Arch). Copy the `server/` folder to `~/lightclips-server` on the machine, then:

```bash
cd ~/lightclips-server
bash deploy/install.sh https://clips.example.com 8811
```

The script builds the server, installs it as a systemd service and stores data in `/var/lib/lightclips`.

User management:

```
lightclips-server user add <name>      create a user, prints their access key
lightclips-server user list            users and storage
lightclips-server user reset <name>    new access key
lightclips-server user remove <name>   delete a user
```

## Files Modified

| Path | What |
|---|---|
| `%LOCALAPPDATA%\Clips Flow\` | Installed app |
| `%APPDATA%\app.lightclips.desktop\settings.json` | Settings |
| `%LOCALAPPDATA%\app.lightclips.desktop\buffer\` | Replay buffer (ring buffer, size depends on clip length) |
| `%LOCALAPPDATA%\app.lightclips.desktop\game-icons\` | Cached game icons |
| `%LOCALAPPDATA%\app.lightclips.desktop\recorder.log` | Log |
| `<clip folder>\.lightclips\` | Clip metadata, thumbnails and waveforms |
| `HKCU\...\CurrentVersion\Run` | Autostart (only if enabled) |
| `HKCU\...\CurrentVersion\Uninstall\Clips Flow` | Uninstall entry |

Uninstalling from *Apps & features* removes the app; your clips stay where they are.

## Architecture

```
src-tauri/src/
├── main.rs          # entry point, CLI test modes
├── core.rs          # game detection loop, buffer control, saving clips
├── recorder.rs      # audio capture (WASAPI loopback + mic), mixer, device handling
├── games.rs         # installed-games scanner and process matching
├── game_icons.rs    # icon extraction from .exe / window
├── clips.rs         # clip library, metadata, temp-clip cleanup
├── denoise.rs       # mic filter (RNNoise, high-pass, gate)
├── hotkeys.rs       # global hotkeys (RegisterHotKey)
├── settings.rs      # settings and per-game profiles
├── cloud.rs         # share server client
├── updates.rs       # signed auto updates
├── installer.rs     # self-installing setup
├── native/          # capture (WGC), D3D11 shaders, H.264 / AAC encoders, MP4 muxer, ring buffer
└── ui/              # egui interface, video player, clip editor
server/              # share server (axum)
```

## License

MIT — see [LICENSE](LICENSE).
