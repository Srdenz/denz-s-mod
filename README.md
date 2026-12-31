# denz — Camera, 6DoF Gyro & Viewfinder Suite (v10.25)

A high-performance mobile camera controller, 6DoF ARCore tracker, and ultra-low-latency PC-to-phone viewfinder/recorder built for **Forza Horizon 6**, **Assetto Corsa**, **Bus Simulator**, and generic PC games.

---

## Complete Installation Guide

### Step 1: Install PC Prerequisites (Windows 10 / 11)

1. **ViGEmBus Driver** *(required for virtual Xbox 360 controller support in FH6)*
   - Download and install the latest **ViGEmBus** release (`ViGEmBusSetup_x64.msi`) from GitHub: `nefarius/ViGEmBus/releases`.
2. **FFmpeg** *(required for live H.264 streaming & PC MP4 recording)*
   - Open PowerShell and run:
     ```powershell
     winget install Gyan.FFmpeg
     ```
   - Restart your PC (or terminal) so `ffmpeg` is available on `PATH`.
3. **Android Platform Tools (`adb`)** *(optional — only needed for USB tethering)*
   - Install via `winget install Google.PlatformTools` or Android Studio SDK (`C:\Android\Sdk\platform-tools\adb.exe`).

---

### Step 2: Install & Run the PC Hub (`denz.exe`)

1. Download **`denz.exe`** from the **Releases** page (or build it from `source_rust/`).
2. Place `denz.exe` (and optionally `denz.apk` next to it) in its own folder, then double-click **`denz.exe`**.
3. If Windows Firewall asks for permission, allow **Private networks** so your phone can reach ports `5000`, `5005–5010`.

---

### Step 3: Install & Connect the Android App (`denz.apk`)

1. Transfer **`denz.apk`** to your Android phone and install it (enable *"Install unknown apps"* if prompted).
2. **Connect via Wi-Fi (Recommended)**:
   - Make sure your PC and phone are on the **same Wi-Fi network**.
   - Open **denz** on your phone—it listens on **UDP `:5010`** and **auto-discovers** your PC automatically.
   - Alternatively, tap the **QR icon** in the app and scan the QR code shown in `Overview` → `Quick Pair (QR)` on `denz.exe`.
3. **Connect via USB (Zero Wi-Fi Interference)**:
   - Enable **USB Debugging** in Android Developer Options and plug your phone into your PC.
   - In `denz.exe` → **Phone** tab, click **USB Tunnel (ADB)** (tunnels ports `5000`, `5006`, `5007`, `5008`).
   - On your phone, tap the **USB** button (`127.0.0.1`).

---

### Step 4: Game Setup

#### A. Forza Horizon 6 (`FH6` Profile)
1. Launch **Forza Horizon 6** and enter **Photo / Drone Mode** (or **Free** camera).
2. *(Optional — Direct RAM Hooks in `Games` → `Advanced RAM hooks (FH6)`)*:
   - **`02A` HUD Hook**: Click `Step A (1.0)` while driving (HUD visible) → pause/hide HUD → click `Step B (0.0)`.
   - **`02B` 6DoF Position Hook**: Enter Drone Mode → `Step A (Init)` → fly straight up → `Step B (Flew Up)`.
   - **`02C` 1:1 Rotation Hook**: Look straight forward → `Step A (Look Fwd)` → turn camera ~45° → `Step B (Turned)`.
   - Locked addresses are saved automatically to `fh6_config.json`.

#### B. Assetto Corsa & Bus Simulator (`OpenTrack 6DoF`)
1. Install and open **OpenTrack** on your PC.
2. In OpenTrack:
   - **Input**: `UDP over network` (Port **`4242`**)
   - **Output**: `freetrack 2.0 Enhanced`
   - Click **Start**.
3. In **denz.exe** → **Games** tab, select **Assetto Corsa** or **Bus Simulator** (`OPENTRACK UDP (:4242)` enables automatically with drift-free absolute quaternion head-tracking + smooth Roll).

---

## Controls & Modes Overview

- **Walking (`WALK: HYB / AR / STEP / OFF`)**:
  - `HYBRID`: Uses ARCore 6DoF when tracking is locked and falls back to 360° Step Detection when AR is off or loses tracking.
  - `AR`: Room-scale ARCore 6DoF walking (`6DOF`, `ORBIT`, `DOLLY`, `COCKPIT`, `ZOOM`, plus AR Path Record/Replay).
  - `STEP`: Omnidirectional 360° real step & stride detection.
  - `OFF`: Manual on-screen joystick only *(the on-screen joystick stays active in all 4 modes)*.
- **Shooting Presets (`SHOT: CIN / DRIFT / HAND`)**: One-tap sensitivity, smoothing, `STEADY`, `TRACK`, and `ROLL` presets.
- **Pinch-to-Zoom**: Pinch in/out with 2 fingers anywhere on the phone viewfinder.
- **Recording (`RECORD TO: PHONE / PC / BOTH`)**:
  - Save `.mp4` (H.264 + audio) to your phone (`Movies/denz` or custom folder via **PHONE FOLDER**), your PC (`Videos\denz` or custom folder), or both simultaneously.

---

## Network Ports Reference

| Port | Protocol | Purpose |
| :--- | :--- | :--- |
| `5000` | HTTP | Control API (`/state`, `/cmd`, `/sensor`, `/walk_stick`, `/app_version`, `/download_apk`) |
| `5005` | UDP | High-rate phone sensors (gyro, `AR6\0`, `WLK\0`, `ROL\0`, `ZOM\0`, `OTR\0`) |
| `5006` | TCP | H.264 video stream (USB `adb reverse` & TCP fallback) |
| `5007` | TCP | Sensor stream over USB `adb reverse` |
| `5008` | TCP | Live 48kHz stereo PCM desktop audio (WASAPI loopback) |
| `5009` | UDP | Zero-stall H.264 video stream over Wi-Fi |
| `5010` | UDP | Wi-Fi auto-discovery beacon (`DENZ_PC\|<ip>\|5000`) |
| `4242` | UDP | OpenTrack 6DoF output (`127.0.0.1:4242`) |

---

## Building from Source

### PC Hub (`source_rust/`)
Requires **Rust** (`rustup.rs`):
```powershell
cd source_rust
cargo build --release
```
*(Output binary: `source_rust\target\release\denz.exe`)*

### Android App (`source_android/`)
1. Open `source_android/` in **Android Studio** (SDK 34, Java 17).
2. Let Gradle sync, then click **Build → Build Bundle(s) / APK(s) → Build APK(s)**.
3. *(For release builds, configure your own signing keystore in `source_android/app/build.gradle.kts`.)*

---

## Troubleshooting

- **Phone can't find PC**: Ensure both are on the same Wi-Fi (not Guest isolation) and allow `denz.exe` in Windows Defender Firewall, or use **USB Tunnel (ADB)**.
- **No controller movement in FH6**: Verify **ViGEmBus** is installed (check `PAD: ViGEm 360` in the bottom bar of `denz.exe`).
- **No video stream**: Verify `ffmpeg` is installed (`ffmpeg -version` in PowerShell). `denz.exe` auto-detects `h264_amf` (AMD), `h264_nvenc` (NVIDIA), `h264_qsv` (Intel), or `libx264` (CPU).

---

## Safety Notes

- **Use Private Wi-Fi only:** `denz.exe` exposes its local control server on your LAN (`:5000` / `:5005–5010`) without a pairing token. Only allow it on **Private networks** in Windows Firewall — avoid using it over public/shared Wi-Fi (or use **USB Tunnel (ADB)**).
- **Offline / Solo mode for RAM hooks:** Optional FH6 RAM hooks (`02A–02C`) read and write game memory. Use them in **offline/solo Photo Mode only** — using memory hooks in online multiplayer can trigger anti-cheat bans.

---

## Disclaimer

**denz's mod** is an independent, unofficial fan-made project. It is not affiliated with, endorsed by, sponsored by, or connected to Microsoft, Xbox, Playground Games, Forza, Kunos Simulazioni, or any other game publisher. All trademarks belong to their respective owners.
