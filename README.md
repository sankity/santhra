# Santhra

**Offline live captions for whatever plays through your speakers.**

Santhra listens to your system audio locally — no virtual microphone, no cloud account, and no audio ever leaves your device — and turns it into real-time captions in a desktop window, a floating overlay, a mobile app, or a terminal.

| Platform | Audio Backend | Status |
|---|---|---|
| **Linux** (`x86_64`) | PipeWire (default output, specific sink, or single app/tab) | Supported |
| **Windows** (`x86_64`) | WASAPI loopback (default or specific output device) | Supported |
| **Android** (10+ / API 29+, `arm64-v8a`) | `AudioPlaybackCapture` foreground service | Supported |
| **macOS** | — | Planned |

> Microphone capture is not implemented yet; Santhra currently focuses on system playback audio.

![Santhra desktop live captions workspace](docs/screenshots/desktop-captions-dark.png)

---

## Features

- **Real-time captions & floating overlay**: Streaming partial captions alongside finalized lines, with an always-on-top floating overlay that supports drag-to-move, resize, click-through lock, opacity, and card or text-highlight styles.
- **10 speech languages, fully offline**: English, Mandarin Chinese, Spanish, Hindi, Indonesian, French, German, Japanese, Portuguese, and Russian.
- **Smart recognition controls**: Fast / Balanced / Accurate presets, optional Silero Voice Activity Detection (VAD) for cleaner segment boundaries, and optional start-of-session automatic language detection.
- **Searchable transcript history & export**: Saved locally in a private SQLite database (`0600` on Unix) with full-text search (including CJK), inline editing, bookmarks, session notes, and export to **TXT**, **Markdown**, **JSON**, **SRT**, and **WebVTT**.
- **Local offline translation**: On-device translation powered by quantized Opus-MT CTranslate2 models across all 10 supported languages with English pivot routing, and Original / Translated / Both display modes.
- **Desktop & mobile polish**: English and Indonesian UI, light/dark/system themes, system tray with close-to-tray, global keyboard shortcuts, launch at login, and interactive Android notification controls.
- **Privacy first**: Zero runtime network calls once your models are downloaded. Every model download is verified against its pinned Hugging Face commit SHA, exact file size, and SHA-256 checksum.

---

## Installation

### Linux (`x86_64`)

Download the package for your distro from **GitHub Releases** and verify it against `SHA256SUMS.txt`:

- **Flatpak *(recommended for most distros)***: Works across Fedora, Ubuntu, Mint, Pop!_OS, openSUSE, and immutable systems with PipeWire, `pactl`, and XDG portals ready out of the box:
  ```bash
  flatpak install --user santhra-<version>-linux-x86_64.flatpak
  flatpak run com.sankity.santhra
  ```
  Models and transcript history are stored in `~/.var/app/com.sankity.santhra/data/santhra/`. See [packaging/flatpak/README.md](packaging/flatpak/README.md) for local build instructions.
- **Arch Linux / CachyOS / EndeavourOS (`.pkg.tar.zst` & AUR)**: Install the native release package with `sudo pacman -U ./santhra-<version>-1-x86_64.pkg.tar.zst`, or see [packaging/aur/README.md](packaging/aur/README.md) for `santhra-bin` (prebuilt), `santhra` (tagged source), and `santhra-git` (`main`):
  ```bash
  paru -S santhra-bin   # or santhra / santhra-git
  ```
- **Debian / Ubuntu / Linux Mint (`.deb`)**:
  ```bash
  sudo apt install ./santhra_<version>-1_amd64.deb
  ```
- **Fedora / RHEL / openSUSE (`.rpm`)**:
  ```bash
  sudo dnf install ./santhra-<version>-1.x86_64.rpm
  ```
- **Tarball**: Extract `santhra-<version>-linux-x86_64.tar.gz` and run `./install.sh` (or `./uninstall.sh` to remove) to install `santhra-desktop`, `santhra-cli`, `santhra-translate`, the desktop entry, icons, and AppStream metadata into `~/.local`.

### Windows & Android

- **Windows (`x86_64`)**: Run `santhra-<version>-windows-x86_64-setup.exe` for a standard per-user install (with Start Menu shortcut, optional CLI `PATH` entry, and Apps & Features uninstaller), or extract portable `santhra-<version>-windows-x86_64.zip` and double-click `santhra-desktop.exe` (keep `santhra-translate.exe` in the same folder for local translation). See [packaging/windows/README.md](packaging/windows/README.md) for WASAPI loopback permission and SmartScreen notes.
- **Android (10+)**: Install `santhra-<version>-arm64-v8a.apk`. You can also track updates automatically via **Obtainium** pointed at this GitHub repository.

> **Upgrading from a debug Android build**: Uninstall the debug build once before installing a release-signed APK (Android blocks signature changes). All subsequent `v1.x` releases upgrade in place without losing data.

---

## Quick Start

### Desktop

Launch **Santhra** from your app launcher (or run `santhra-desktop`):

1. Open **Recognition** and download a speech model (for example, *Zipformer EN 20M* or *Zipformer Multi 8-lang*).
2. Pick an audio source (default output, a specific output device, or an individual application stream on Linux).
3. Press **Start** (or `Ctrl+Alt+Space`) and play audio. Press `Ctrl+Alt+O` to toggle the floating overlay.
4. Browse, search, edit, bookmark, and export saved sessions anytime under **History**.

**Desktop notes:**
- Closing the window minimizes Santhra to the system tray when your desktop supports StatusNotifierItem (GNOME users need the AppIndicator extension).
- On Wayland compositors with the GlobalShortcuts portal, install `com.sankity.santhra.desktop` and ensure `santhra-desktop` is on `PATH` so the portal can identify the app and prompt once for shortcut approval.
- On Linux, per-application stream listing uses `pactl` (`libpulse` on Arch, `pulseaudio-utils` on Debian/Ubuntu, or `--socket=pulseaudio` in Flatpak). Without `pactl`, system output capture still works normally.

### Android

1. Open **Models** and download an ASR model (plus *Silero VAD* if you want speech-based endpointing, or an *Opus-MT* model for offline translation).
2. Tap **Start**, grant `RECORD_AUDIO` permission, and approve the system screen-capture prompt.
3. Optionally enable the **Floating Overlay** (requires "Display over other apps") and use the notification shade controls to start/stop, toggle the overlay, or lock touch-through while watching videos or listening in another app.

> Android apps can opt out of playback capture (`ALLOW_CAPTURE_BY_NONE`) and DRM-protected streams are excluded by the OS — those streams remain silent by design.

### Command Line (`santhra-cli`)

```bash
# Download the default English streaming model
santhra-cli models download zipformer-en-20m

# Start live captions from your default audio output
santhra-cli live

# Useful live options
santhra-cli live --target <sink-name>               # specific output sink
santhra-cli live --target app:<serial>              # single PipeWire app stream (Linux)
santhra-cli live --preset fast                      # fast | balanced | accurate
santhra-cli live --vad                              # Silero VAD endpointing
santhra-cli live --auto-language                    # auto-detect language at start
santhra-cli live --translate --target-language id   # offline translation to Indonesian
santhra-cli live --no-save                          # skip writing to SQLite history

# Transcribe local WAV files (16 kHz mono)
santhra-cli transcribe path/to/audio.wav
santhra-cli transcribe-batch manifest.json

# Manage models and saved transcripts
santhra-cli models list [--language <id>] [--category <asr|translation|vad|all>]
santhra-cli models verify <id>
santhra-cli models uninstall <id>
santhra-cli history list [--limit <n>] [--json]
santhra-cli export --session <id> --format <txt|md|json|srt|vtt> --out transcript.srt
```

---

## Languages, Presets & Models

### Recognition Presets

| Preset | Latency / Accuracy Trade-off | Preferred Model Tier |
|---|---|---|
| **Fast** | Lowest latency, earliest partials, 1 s offline buffer | Lightweight streaming model when installed, else Whisper Tiny |
| **Balanced** *(default)* | Good balance of speed and accuracy, 2.5 s offline buffer | Default model for the selected language |
| **Accurate** | Highest accuracy, higher RAM usage, 4 s offline buffer | Whisper Small (multilingual, offline) |

Presets never force unexpected downloads — if the preferred model isn't installed yet, Santhra keeps your current model active and offers a one-click download in Settings.

### Model Catalog

Models are downloaded on demand and verified against pinned commit SHAs and SHA-256 checksums. Interrupted downloads resume automatically.

| Model ID | Type | Languages | Size | Est. RAM | License |
|---|---|---|---:|---:|---|
| `zipformer-en-20m` | Streaming ASR | English | ~44 MB | ~112 MB | Apache-2.0 |
| `zipformer-multilingual-2025-02-10` | Streaming ASR | EN, ID, ZH, JA, RU (+ AR, TH, VI) | ~339 MB | ~512 MB | Apache-2.0 |
| `paraformer-zh-online` | Streaming ASR | Mandarin Chinese | ~237 MB | ~400 MB | Apache-2.0 |
| `paraformer-zh-offline` | Offline ASR | Mandarin Chinese | ~223 MB | ~416 MB | MIT |
| `whisper-tiny-multilingual` | Offline ASR & Language ID | All 10 supported languages | ~103 MB | ~272 MB | MIT |
| `whisper-base-multilingual` | Offline ASR & Language ID | All 10 supported languages | ~161 MB | ~384 MB | MIT |
| `whisper-small-multilingual` | Offline ASR & Language ID | All 10 supported languages | ~375 MB | ~848 MB | MIT |
| `whisper-tiny-id` | Offline ASR | Indonesian | ~153 MB | ~320 MB | Apache-2.0 |
| `nemotron-3-5-asr-560ms` | Streaming ASR | 9 supported languages (no ID) | ~682 MB | ~1024 MB | OpenMDW-1.1 |
| `silero-vad-int8` | Voice Activity Detection | Language-agnostic | ~208 KB | ~16 MB | MIT |
| `opus-mt-en-id-ct2-int8` | Translation | English → Indonesian | ~78 MB | ~160 MB | Apache-2.0 / CC BY 4.0 |
| `opus-mt-id-en-ct2-int8` | Translation | Indonesian → English | ~78 MB | ~160 MB | Apache-2.0 / CC BY 4.0 |

Santhra checks available device memory and flags models that exceed your comfortable memory budget without blocking you from trying them.

---

## Configuration & Data Locations

| Platform | Configuration File | Data, Models & Transcript DB |
|---|---|---|
| **Linux (native)** | `~/.config/santhra/config.toml` *(or `$XDG_CONFIG_HOME`)* | `~/.local/share/santhra/` *(or `$XDG_DATA_HOME`)* |
| **Linux (Flatpak)** | `~/.var/app/com.sankity.santhra/config/santhra/config.toml` | `~/.var/app/com.sankity.santhra/data/santhra/` |
| **Windows** | `%APPDATA%\Santhra\config.toml` | `%LOCALAPPDATA%\Santhra\` |
| **Android** | `<app filesDir>/santhra/config.toml` | `<app filesDir>/santhra/` |

You can override the model directory on desktop/CLI with `SANTHRA_MODELS_DIR`. Delete `config.toml` at any time to reset settings to defaults.

---

## Building from Source

### Prerequisites

- **Rust**: Pinned in `rust-toolchain.toml` (`1.99.1`, edition 2024). Always build with `--locked` to preserve exact dependency versions.
- **Linux**: PipeWire & xkbcommon headers plus CMake/libclang:
  - Arch: `pipewire libxkbcommon cmake clang pkgconf`
  - Debian/Ubuntu: `libpipewire-0.3-dev libspa-0.2-dev libclang-dev libxkbcommon-dev cmake pkg-config`
- **Windows**: MSVC Build Tools + CMake (static CRT `/MT` is configured automatically in `.cargo/config.toml`).
- **Android**: Android SDK (`android-36`, `build-tools 37.0.0`, NDK `28.2.13676358`), `cmake`, `kotlinc 2.4.21`, JDK 21 LTS, and Rust targets `aarch64-linux-android` / `x86_64-linux-android` — or simply use `podman` / `docker` with `scripts/android-container.sh` for a turnkey reproducible build environment.
- Internet access is needed on the first build only so `sherpa-onnx-sys` can fetch its prebuilt native libraries; for offline builds, pre-fetch and verify them with `scripts/fetch-sherpa-onnx.sh` and set `SHERPA_ONNX_ARCHIVE_DIR` (see [docs/OFFLINE_BUILD.md](docs/OFFLINE_BUILD.md)).

### Desktop & CLI

```bash
git clone https://github.com/sankity/santhra.git
cd santhra

# Download the default English model
scripts/fetch-model.sh

# Run desktop app or CLI
cargo run --locked -p santhra-desktop
cargo run --locked -p santhra-cli -- live

# Build release packages
scripts/package-linux.sh              # Linux x86_64 tarball + SHA-256
scripts/package-deb.sh --skip-build   # Debian/Ubuntu .deb (requires cargo-deb)
scripts/package-rpm.sh --skip-build   # Fedora/RHEL .rpm (requires cargo-generate-rpm)
scripts/package-flatpak.sh --smoke-test # Flatpak offline bundle + sandbox smoke test
pwsh -File scripts/package-windows.ps1 # Windows x86_64 portable zip + Inno Setup installer + SHA-256
```

### Android APK & Release Signing

Santhra builds Android APKs directly without Gradle (`cargo`, `kotlinc`, `d8`, `aapt2`, `zipalign`, `apksigner`):

```bash
# Debug build & install on emulator or device
scripts/android.sh --abi x86_64 --install
scripts/android.sh --abi arm64-v8a --build-only

# Reproducible signed release build (containerized via podman/docker)
source ~/.config/santhra/android-signing.env
scripts/android-container.sh --abi arm64-v8a --release --build-only
```

Release signing reads credentials exclusively from environment variables (`SANTHRA_KEYSTORE`, `SANTHRA_KEY_ALIAS`, `SANTHRA_KEYSTORE_PASS`, `SANTHRA_KEY_PASS`, and optional `SANTHRA_EXPECTED_CERT_SHA256` to guard against signing with the wrong certificate). Never commit your keystore or password file, and keep encrypted offline backups outside the repository.

### Testing & ASR Evaluation

```bash
cargo fmt --all --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all
shellcheck scripts/*.sh
python3 -m unittest scripts/test_asr_eval.py
bash scripts/test-eval.sh
```

To benchmark ASR models against Google FLEURS test speech using the production CLI pipeline:

```bash
python3 scripts/test-asr-language.py smoke --language english --samples 3
python3 scripts/test-asr-language.py screening --language indonesia --all-models --samples 25
python3 scripts/test-asr-language.py compare --latest
```

---

## Documentation & License

- [docs/INSTALL.md](docs/INSTALL.md) — per-platform installation, upgrade, and clean removal guides.
- [docs/MODELS.md](docs/MODELS.md) — model catalog, memory recommendations, verification policy, and upstream licenses.
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — system architecture, crate boundaries, and permanent `v1.0.0` contracts.
- [docs/PACKAGING.md](docs/PACKAGING.md) — Linux packaging notes and supported formats.
- [docs/OFFLINE_BUILD.md](docs/OFFLINE_BUILD.md) — offline and air-gapped builds (`sherpa-onnx` archive caching and Cargo vendoring).
- [docs/RELEASING.md](docs/RELEASING.md) — versioning policy, changelog generation, and release checklist.
- [CHANGELOG.md](CHANGELOG.md) — release history.
- [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md) — third-party runtime libraries and downloadable model attributions.
- [LICENSE](LICENSE) — **GPL-3.0-or-later**.
