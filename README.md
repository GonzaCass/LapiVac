<p align="center">
  <img src="assets/lapivac.png" width="96" height="96" alt="LapiVac retrobit icon" />
</p>

<h1 align="center">LapiVac</h1>

<p align="center">
  <strong>🇬🇧 English</strong> &nbsp;·&nbsp; <a href="README.es.md">🇪🇸 Español</a>
</p>

**Lightweight native Rust desktop control center for robot vacuums — live 2D LiDAR map, `W A S D` manual driving, maintenance, custom voices, and automatic SHA-256 updates, 100% local with zero cloud.**

Built from scratch in **Rust (`eframe`/`egui` GPU-accelerated + pure-Rust SSH `russh` + native `rodio` audio)** as a single ~10 MB Windows executable (`LapiVac.exe`) with instant startup and a handcrafted minimalist dark/light interface.

---

## Screenshot

![LapiVac — Live 2D LiDAR Map & Control Console](docs/screenshots/lapivac-main.png)

---

## Features

- **Single ~10 MB native Rust executable (`LapiVac.exe`)**: zero Python, zero Electron, zero WebView2 runtime required.
- **Live 2D LiDAR floorplan map**: soft color-coded rooms, glowing cleaning trajectory, dock station beacon, LiDAR heading cone, click-to-go coral target pin, and floating zoom/layer controls.
- **Direct manual control (`W A S D` + Space)**: drive the robot from the tactile on-screen keycap pad or directly from your keyboard over local SSH UDS IPC (`/tmp/uds40702`, `/tmp/uds40601`) and TCP `8086`.
- **Fast local `/24` LAN discovery**: scans your local subnet for SSH robot vacuums and verifies the SSH host fingerprint.
- **Maintenance & station controls**: inspect wear gauges for main brush, side brushes, HEPA filter, mop pads, dust bag, and cleaning solution, plus automation toggles.
- **Voice studio**: browse robot voice prompts, inspect real-time PCM waveforms, play natively on PC (`rodio`) or on the robot (`aplay`), and replace `.wav` prompts with local SHA-256 backups.
- **Automatic updates**: background checks against GitHub Releases with SHA-256 verification and one-click self-update on Windows.

---

## Quick Start (Windows)

1. Download **`LapiVac.exe`** from [Releases](https://github.com/GonzaCass/LapiVac/releases).
2. Run **`LapiVac.exe`** (or `LapiVac.exe --demo` to explore the interactive Demo mode without a physical robot).
3. Click **Buscar en mi red** or enter your robot's local IP to connect.

## Building from Source

Requires Rust 1.85+:

```powershell
cargo test
cargo build --release
.\target\release\LapiVac.exe --demo
```

## License

[MIT License](LICENSE) · [Versión en Español (README.es.md)](README.es.md)
