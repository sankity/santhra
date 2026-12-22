# Changelog

All notable changes to Santhra are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and Santhra adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed
- **Local offline translation**: Promoted on-device translation from experimental to stable, powered by quantized Opus-MT CTranslate2 models with support for all 10 languages and English pivot routing, plus Original / Translated / Both display modes.

## [1.0.0] - 2026-12-17

Initial stable release of **Santhra** — offline, privacy-first live captions for system audio across Linux, Windows, and Android.

### Highlights
- **Cross-platform offline live captions**: Desktop GUI (`santhra-desktop`), terminal CLI (`santhra-cli`), and Android 10+ app (`com.sankity.santhra`) sharing core Rust runtime, model manager, and transcript crates.
- **Native system audio capture (no virtual microphone)**:
  - **Linux**: PipeWire default output, specific sink, or individual application/tab stream capture.
  - **Windows**: WASAPI shared-mode loopback on default or selected output device.
  - **Android (10+ / API 29+)**: `AudioPlaybackCapture` foreground service with interactive notification controls.
- **10 speech languages & smart recognition controls**: On-demand downloadable streaming and offline ASR models (Zipformer, Paraformer, Whisper, Nemotron) verified against commit-pinned Hugging Face URLs and SHA-256 checksums, Fast / Balanced / Accurate presets, optional Silero VAD endpointing, and start-of-session automatic language detection.
- **Floating caption overlay**: Always-on-top overlay with drag-to-move (including cross-monitor Wayland transfer), resize, click-through lock, adjustable opacity, and card or text-highlight styles on Desktop and Android.
- **Searchable transcript history & export**: Private local SQLite storage (`0600` on Unix) with FTS5 trigram search (Latin + CJK), inline editing, bookmarks, session notes, and export to **TXT**, **Markdown**, **JSON**, **SRT**, and **WebVTT**.
- **Experimental local translation**: On-device English ↔ Indonesian translation powered by quantized Opus-MT CTranslate2 models (`santhra-translate` helper on Desktop/CLI, static `ruy` backend on Android) with Original / Translated / Both display modes.
- **Desktop & mobile polish**: English & Indonesian UI, light/dark/system themes, system tray with close-to-tray, global keyboard shortcuts, launch at login, and custom reverse-DNS desktop integration (`com.sankity.santhra`).

### Packages & Distribution
- **Linux (`x86_64`)**:
  - Flatpak offline bundle (`santhra-1.0.0-linux-x86_64.flatpak`, embedded Flathub `--runtime-repo`)
  - Debian / Ubuntu / Mint `.deb` (`santhra_1.0.0-1_amd64.deb`, Debian 12 / `t64`-compatible)
  - Fedora / RHEL / openSUSE `.rpm` (`santhra-1.0.0-1.x86_64.rpm`, EL9 baseline)
  - Arch Linux `.pkg.tar.zst` (`santhra-1.0.0-1-x86_64.pkg.tar.zst`) + AUR recipes (`santhra`, `santhra-bin`, `santhra-git`)
  - Portable tarball (`santhra-1.0.0-linux-x86_64.tar.gz`) with `install.sh` / `uninstall.sh`
- **Windows (`x86_64`)**:
  - Per-user Inno Setup installer (`santhra-1.0.0-windows-x86_64-setup.exe`, static MSVC `/MT` — no VC++ Redistributable required)
  - Portable archive (`santhra-1.0.0-windows-x86_64.zip`)
- **Android (`arm64-v8a`)**:
  - Release-signed APK (`santhra-1.0.0-arm64-v8a.apk`, V3 signature, 16 KB ELF alignment, Gradle-free reproducible build)

### Verification & Upgrade Notes
- Verify downloaded files against `SHA256SUMS.txt` (`sha256sum --ignore-missing -c SHA256SUMS.txt`).
- **Android**: If you previously installed a debug APK, uninstall it once before installing the release-signed `v1.0.0` APK. All subsequent `v1.x` releases upgrade in place.
