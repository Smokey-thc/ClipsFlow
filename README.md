<p align="center"><img src="ui/logo.png" width="96" alt=""></p>

<h1 align="center">Clips Flow</h1>

<p align="center"><b><a href="https://clips.smokey.gripe">Website & Download</a></b></p>

A lightweight game clip recorder for Windows, written in Rust. It keeps a replay buffer running in the background and saves the last few minutes with one key — no FFmpeg, no browser engine, no account, no ads, no tracking.

Every frame stays on the GPU from capture to encoder: Windows Graphics Capture → D3D11 shader → hardware H.264 encoder → ring buffer on the SSD. Saving a clip just writes the already-encoded packets into an MP4, so a clip is ready in under a second and the game never stutters. The whole app is a single ~6 MB `.exe`.

<p align="center"><a href="#how-it-works--in-plain-words">How it works</a> · <a href="#features">Features</a> · <a href="#install">Install</a> · <a href="#build">Build</a> · <a href="#architecture">Architecture</a></p>

<p align="center"><img src="docs/app-recording.png" width="820" alt="Clips Flow – recording view"></p>

## How it works – in plain words

**Think of a dashcam for your games.** A dashcam films all the time, but only keeps the last few minutes. When something happens, you press a button and exactly that moment is saved. Clips Flow does the same with your screen.

You don't need to set anything up: install it, start a game, press **F8** after a great moment. That's it.

### 1. What happens from start to clip

```mermaid
sequenceDiagram
    autonumber
    actor You
    participant Game
    participant CF as Clips Flow
    participant GPU as Graphics card
    participant SSD

    You->>CF: Start your PC (Clips Flow starts in the tray)
    CF->>CF: Short performance test, only once
    You->>Game: Start a game
    CF->>Game: Notices the game within ~3 seconds
    loop the whole time you play
        Game->>GPU: Picture of the game
        GPU->>GPU: Turns it into video (dedicated video chip)
        GPU->>SSD: Keeps the last 5 minutes, overwrites older parts
    end
    You->>CF: Press F8 after a great moment
    CF->>SSD: Takes the last 30 s (or what you chose)
    SSD-->>CF: Video is already finished, only needs packing
    CF-->>You: Sound + small pop-up "Clip saved" (under 1 second)
    You->>Game: Close the game
    CF->>CF: Stops recording, 0 % load
```

### 2. The way of one single picture

Your game shows up to 144 pictures (frames) per second. Each one takes this path – and never touches the CPU, which is why your game doesn't lag:

```mermaid
flowchart LR
    A["🎮 Game on your screen"] --> B["📸 Windows takes a copy<br/>(Windows Graphics Capture)"]
    B --> C["🎨 Color conversion<br/>+ keyboard / webcam overlay<br/>(small GPU program)"]
    C --> D["🎞️ Video chip on the graphics card<br/>packs it into H.264 video"]
    D --> E["💾 Replay buffer on the SSD<br/>always the last 5 minutes"]
    E -->|"you press F8"| F["📁 MP4 file in your clip folder"]

    style A fill:#2b1f4a,stroke:#a855f7,color:#fff
    style D fill:#2b1f4a,stroke:#a855f7,color:#fff
    style F fill:#14321f,stroke:#3ddc97,color:#fff
```

The sound goes the same way on the CPU side: game audio and (optionally) your microphone are recorded, cleaned up by a noise filter and stored next to the video.

### 3. The replay buffer – why it needs almost no RAM

Other recorders keep the last minutes in your RAM – for 5 minutes in 1080p that's around **2 GB**. Clips Flow writes them to your SSD in small pieces and simply overwrites the oldest one, like a ring:

```mermaid
flowchart LR
    P1["piece 1<br/>(oldest)"] --> P2["piece 2"] --> P3["piece 3"] --> P4["..."] --> P5["newest piece"]
    P5 -.->|"buffer full: the oldest piece is overwritten"| P1
```

That's why Clips Flow uses about **25 MB of RAM** in the background (the value the Task Manager shows).

### 4. Best quality automatically

Most people don't know which settings their PC can handle. Clips Flow finds out by itself:

```mermaid
flowchart TD
    S["First start, no game running"] --> T["20-second test with the real recording:<br/>Performance · Balanced · Quality"]
    T --> M["Measure: frame rate held? CPU? GPU load for the game?"]
    M --> Q{"Quality tier smooth<br/>and under 5 % load?"}
    Q -->|yes| HQ["✅ Quality<br/>full resolution, up to 144 FPS, lossless"]
    Q -->|no| B{"Balanced OK?"}
    B -->|yes| MQ["✅ Balanced<br/>full resolution, 60 FPS"]
    B -->|no| LQ["✅ Performance<br/>720p / 1080p, 60 FPS"]
    HQ & MQ & LQ --> G["You play"]
    G --> W{"Frames dropping<br/>for over a minute?"}
    W -->|yes| D["Step down by itself<br/>144 → 120 → 60 FPS → lower resolution"]
    W -->|no| G
    D --> G
```

- The test runs **once**, and again only if you change your graphics card or monitor – never while you play.
- The "watchdog" during play only reads counters the recorder keeps anyway, so it costs nothing.
- Change a setting yourself and the automatic mode switches off – your choice wins.

<p align="center"><img src="docs/app-auto-quality.png" width="820" alt="Automatic quality and performance test in the settings"></p>

### 5. Sharing a clip with friends (optional)

```mermaid
flowchart LR
    C["📁 Your clip"] -->|"right-click → Create link"| U["⬆️ Upload to your own server"]
    U --> S["🖥️ Server keeps the original<br/>and makes a light web version"]
    S --> L["🔗 Link copied"]
    L --> D["💬 Paste in Discord / WhatsApp"]
    D --> P["▶️ Friends watch it in the browser,<br/>smooth even on slow internet"]
```

The server is your own small machine – no company in between, no ads.

### 6. Who does the work?

| Part of the PC | What it does | Load (measured, RTX 2060, 1080p, 144 FPS) |
|---|---|---|
| **Video chip** (part of the graphics card) | Packs the frames into video | ~30 % – this is the "GPU" value in Task Manager, it does **not** take FPS from your game |
| **Graphics card** (the part your game uses) | Color conversion and overlays | ~0 % |
| **CPU** | Sound, saving files, the app itself | ~1.5 % (60 FPS: 0.5 %) |
| **RAM** | | ~25 MB in the background |
| **SSD** | Replay buffer | the last few minutes, overwritten all the time |
| **App window closed** | Nothing is drawn, the app sleeps | 0 % CPU |


## Features

### Recording
- **Best quality automatically** — on first start (and whenever the graphics card or monitor changes) Clips Flow runs a short test with the real recording pipeline while no game is running and picks the best settings that stay under 5 % CPU and GPU load; no knowledge needed. If frames start dropping in a real game, it steps down on its own (144 → 120 → 60 FPS, then resolution), using counters the recorder keeps anyway
- **Performance test** — run it yourself any time: three tiers (*Performance*, *Balanced*, *Quality*) with measured frame rate, CPU, game GPU load, video-engine load and file size per minute, one click to apply
- **Replay buffer** — saves the last 15 s, 30 s, 1 min, 2 min or 5 min after the moment happened
- **Temp clips** — a second hotkey (default `Shift+F8`) saves a clip that deletes itself after 24 hours, for moments you only want to show a friend; right-click → *Keep* to make it permanent
- **Up to 240 FPS** — 30, 60, 120, 165, 240 or any custom value
- **Resolution** — full, 1440p, 1080p or 720p for lighter recording and smaller files
- **Quality presets** — from *Small* to *Lossless*; variable bitrate, so quiet scenes take almost no space and action gets what it needs
- **Hardware encoding** — NVIDIA NVENC, AMD AMF and Intel Quick Sync via Media Foundation, picked automatically so the CPU stays free for the game
- **Game window only** — capture just the game instead of the whole monitor, so Discord, notifications and pop-ups never end up in a clip
- **Multi-monitor** — choose which screen is recorded
- **Stretched resolution** — playing 4:3 stretched? Clips are scaled to full screen with Lanczos filtering and sharpening
- **Buffer only while gaming** — no game, no recording, zero load
- **Buffer on/off hotkey** — pause recording with a key

### Games
- **Automatic game detection** — scans Steam, Epic Games, Riot, Roblox, Minecraft and the Windows game list, so every installed game is known
- **Foreground check** — a game only counts while its window is in front; anything else is saved as *Desktop*
- **Real game icons** — extracted straight from the game's `.exe` (or its window) and shown in the sidebar
- **Per-game profiles** — every game gets its own FPS, quality, clip length, "game window only", audio tracks, input overlay and facecam; Clips Flow switches automatically when the game starts

### Audio
- **Game + mic** — system audio via WASAPI loopback, mic mixed in, both with their own volume and a live level meter
- **Separate audio tracks** — track 1 game + mic, track 2 game only, track 3 mic only — ready for Premiere or DaVinci Resolve
- **Mic noise suppression** — RNNoise (pure Rust) plus a high-pass filter and an optional voice gate; removes fans, hum and keyboard noise at almost no CPU cost
- **Device handling** — follows the Windows default device and reconnects when a headset is plugged in or out

### In the clip
- **Keyboard & mouse overlay** — WASD, C, V, Space, Shift, Ctrl, Alt and mouse buttons light up live, plus a wheel that shows mouse movement; three styles (Neon HUD, Glass keyboard, Streamer keys) and six positions
- **Facecam** — webcam in a corner of the clip, round or square, with Neon, HUD or Clean frame; the camera is only on while the feature is enabled

### Clip library
- **Browse** — grid with thumbnails, sorted by game in the sidebar; search, sort by newest, oldest, largest or longest
- **Favourites** — mark clips; favourite temp clips are kept automatically
- **Built-in player** — hardware-decoded playback right in the app
- **Trim** — drag the handles on a timeline with the real audio waveform; trimmed clips keep their original date
- **Rename, delete, show in folder** — from the right-click menu; select several clips to delete them at once
- **Share links** — right-click → *Create link*: the clip is uploaded and the link plays directly in Discord and other chats

### App
- **Tiny footprint** — the replay buffer lives on the SSD, not in RAM; with the window in the tray nothing is drawn and the UI thread sleeps (~0 % CPU)
- **Tray & autostart** — starts with Windows, optionally minimized to the tray
- **Global hotkeys** — freely assignable, with conflict check
- **Feedback** — a short sound (five built-in or your own file) and a small transparent overlay when a clip is saved; the overlay never shows up in your clips
- **Auto updates** — checked on start and every 6 hours, signature verified with minisign before installing
- **Self-installing** — the setup is the app itself; uninstall from *Apps & features*

### Share server (optional)
- Small self-hosted server written in Rust (axum)
- Per-user access keys and storage quota
- Chunked uploads, clip pages with video embeds for Discord
- Smooth playback in the browser: every clip also gets a lighter web version (8 Mbit/s, made on the server's GPU via VA-API, CPU fallback), the original stays available for download
- Hosts the download page and the update feed for the app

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

Install `ffmpeg` on the server for the web versions; without it, clip pages stream the original file.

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
src-tauri/vendor/eframe/  # eframe 0.31.1 with a fix: no busy loop while the window is hidden in the tray
```

## License

MIT — see [LICENSE](LICENSE).
