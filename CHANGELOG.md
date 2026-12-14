# Changelog

All notable changes to Santhra are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and Santhra adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [1.0.0] - 2026-12-12

### Added
- **Cross-platform offline live captions**: Desktop GUI (`santhra-desktop`), terminal CLI (`santhra-cli`), and Android 10+ app (`com.sankity.santhra`) sharing core Rust runtime, model manager, and transcript crates.
- **System audio capture**: PipeWire default sink, named sink, and per-application stream capture on Linux; WASAPI loopback on Windows; `AudioPlaybackCapture` foreground service with interactive notification controls on Android.
- **10 speech languages & smart controls**: Downloadable streaming and offline ASR models (Zipformer, Paraformer, Whisper, Nemotron) with commit-pinned Hugging Face URLs and SHA-256 verification, Fast / Balanced / Accurate presets, optional Silero VAD endpointing, and start-of-session automatic language detection.
- **Floating caption overlay**: Always-on-top overlay with drag-to-move (including cross-monitor Wayland transfer), resize, click-through lock, opacity, and card or text-highlight styles on Desktop and Android.
- **Searchable transcript history & export**: Local SQLite database (`0600` on Unix) with FTS5 trigram search (Latin + CJK), inline editing, bookmarks, session notes, and export to TXT, Markdown, JSON, SRT, and WebVTT.
- **Experimental local translation**: On-device English ↔ Indonesian translation via quantized Opus-MT CTranslate2 models (`santhra-translate` sidecar on Desktop/CLI, static `ruy` backend on Android).
- **Linux desktop integration & distribution**: Reverse-DNS app identity (`com.sankity.santhra`), desktop entry, hicolor SVG/symbolic/PNG icons, AppStream metadata, Flatpak manifest and offline bundle, Arch AUR recipes (`santhra`, `santhra-bin`, `santhra-git`), `.deb`, `.rpm`, and portable tarball with `install.sh` / `uninstall.sh`.
- **Windows installer & executable metadata**: Embedded multi-resolution icon, PE `VERSIONINFO`, and `PerMonitorV2` DPI / UTF-8 manifest across desktop, CLI, and translation binaries; per-user Inno Setup installer (`-setup.exe`) with Start Menu `AppUserModelID`, optional CLI `PATH` integration, and clean Apps & Features uninstallation alongside the portable `.zip`.
- **Reproducible builds & release automation**: Pinned Rust toolchain (`--locked`), offline `sherpa-onnx` archive verification, Gradle-free reproducible Android APK pipeline (16 KB ELF alignment, V3 signing), and unified `SHA256SUMS.txt` releases.
