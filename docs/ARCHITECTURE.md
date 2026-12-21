# Architecture

This document gives contributors a concise, up-to-date overview of how Santhra is structured, how data flows through a live captioning session, and which contracts are locked as permanent starting in `v1.0.0`. For usage and installation instructions, see [README.md](../README.md).

---

## Design Principles

1. **Offline by default**: Once models are downloaded, Santhra makes zero network calls.
2. **Non-blocking audio capture**: Capture threads push 16 kHz mono `f32` chunks into a bounded queue (`64 × 100 ms`). If inference falls behind, chunks are dropped and counted rather than stalling audio playback or freezing the UI.
3. **Isolated optional stages**: Translation runs asynchronously on a bounded worker queue and never blocks ASR. Database write failures are logged and never stop live captioning.
4. **Shared core, thin platform shells**: Desktop, CLI, and Android all share the same three Rust core crates; platform-specific code stays behind narrow module boundaries.

---

## Workspace Layout

Santhra is a single Rust workspace (`edition = "2024"`, `resolver = "3"`) with three core crates and four applications:

| Member | Role | Key Dependencies |
|---|---|---|
| `crates/santhra-models` | Model catalog (commit-pinned HF URLs, SHA-256, RAM estimates), resumable HTTPS downloader, cross-OS data directory resolution, device memory probe & model-fit recommendations | `anyhow`, `sha2`, `ureq` |
| `crates/santhra-transcript` | Caption state (`CaptionSnapshot`, `CaptionLine`), transcript domain types, SQLite + FTS5 trigram storage, and pure renderers for TXT / Markdown / JSON / SRT / WebVTT | `santhra-models`, `rusqlite` (`bundled`), `serde`, `serde_json` |
| `crates/santhra-runtime` | Audio capture abstraction (`AudioBackend` over PipeWire, WASAPI, Android JNI), `sherpa-onnx` streaming/offline ASR, start-of-session language ID, Silero VAD, presets, translation queue/providers, and `Session` orchestration | `santhra-models`, `santhra-transcript`, `sherpa-onnx`, `pipewire` (Linux), `windows` (Windows), `jni` + `ct2rs` (Android) |
| `apps/desktop` | Cross-platform desktop GUI built with Rune (`rune`, `rune-kit`, `rune-notify`, `rune-i18n`), floating overlay, tray, global shortcuts, settings, and searchable history | Core crates + Rune |
| `apps/android` | Android Rune UI shell (`android_main!`) plus minimal Kotlin host (`MainActivity`, `CaptureService`, `SystemAudio`, `CaptionOverlay`, `ControlNotification`) | Core crates + Rune + `jni` |
| `apps/cli` | Terminal interface for `live`, `transcribe`, `transcribe-batch`, `models`, `history`, and `export` | Core crates + `clap` |
| `apps/translate` | Standalone JSONL sidecar binary running CTranslate2 + SentencePiece on Linux/Windows so its C++ runtime never clashes with ONNX Runtime | `ct2rs`, `sentencepiece-rust`, `serde_json` |

---

## Live Session Pipeline

```text
System audio source (PipeWire / WASAPI / Android AudioPlaybackCapture)
  │
  ▼
santhra-runtime::audio (capture thread: F32LE, 16 kHz, mono)
  │  bounded queue (64 × 100 ms; drops & counts on overflow)
  ▼
Optional start-of-session Language ID (Whisper Tiny, 2 matching windows; replays buffered audio)
  │
  ▼
Optional Silero VAD (streaming models only; owns segment finalization when enabled)
  │
  ▼
santhra-runtime::asr (sherpa-onnx OnlineRecognizer or buffered OfflineRecognizer)
  │
  ├──► Optional TranslationQueue (16-slot bounded worker; finals prioritized over debounced previews)
  │       • Desktop / CLI: SidecarProvider -> santhra-translate process
  │       • Android: Ct2Provider -> in-process static CTranslate2
  │
  ├──► santhra-transcript::caption (partial + last N finalized lines)
  ├──► santhra-transcript::storage (dedicated SQLite writer thread; persists finals & translations)
  └──► Session messages (CaptionSnapshot, Language, Fallback, Stopped, Failed) -> UI / CLI
```

The GUI event loop never runs capture or inference; it polls `santhra_runtime::Session` and wakes on new snapshots.

---

## Core Subsystems

### Audio Capture (`santhra-runtime::audio`)
All platforms implement the `AudioBackend` trait returning normalized 16 kHz mono `f32` chunks:
- **Linux (`PipeWire`)**: Captures the default sink monitor, a named sink, or a single application stream (`Target::App(serial)`). Disconnects are detected via registry `global_remove` / stream error: app streams fall back once to the default sink, while named sinks retry twice with backoff before reporting an error. Per-app stream enumeration uses `pactl` off the UI thread.
- **Windows (`WASAPI`)**: Captures output devices in shared-mode loopback, falling back to `audio/convert.rs` resampling when a driver rejects direct 16 kHz mono format conversion.
- **Android (`AudioPlaybackCapture`)**: Kotlin owns `RECORD_AUDIO` permission, the `MediaProjection` consent flow (pinned to default display on Android 14+), and the `mediaProjection` foreground service (`CaptureService`). Rust reads interleaved PCM via JNI, downmixes/resamples in a reused buffer, and feeds the standard capture queue. Activity references are tracked in a `Mutex<Option<Global<JObject>>>` and cleared on `onDestroy` so Activity recreation never leaks or crashes.

### Speech Recognition, VAD, Language ID & Presets
- **ASR (`santhra-runtime::asr`)**: Wraps `sherpa-onnx` transducers (Zipformer, Nemotron), streaming/offline Paraformer, and offline Whisper. Segment timestamps come from token timestamps when provided, falling back to a sample-count clock (16 samples = 1 ms).
- **VAD (`santhra-runtime::vad`)**: Optional Silero INT8 endpointing for streaming models. When enabled, `sherpa-onnx`'s built-in trailing-silence endpointing is disabled so segments are never finalized twice.
- **Language ID (`santhra-runtime::language_id`)**: Optional start-of-session detection reusing any installed Whisper multilingual checkpoint (requiring two consecutive matching windows before selecting the target language's model).
- **Presets (`santhra-runtime::preset`)**: `Fast`, `Balanced`, and `Accurate` configure `chunk_ms`, `buffer_ms`, `threads`, and preferred model tier without triggering automatic downloads.

### Transcript Storage & Export (`santhra-transcript`)
- **SQLite (`storage.rs`)**: Bundled SQLite in `WAL` mode (`synchronous=NORMAL`, `foreign_keys=ON`) with one dedicated writer thread and short-lived read-only connections.
- **Search**: External-content FTS5 virtual table using the `trigram` tokenizer (supporting both Latin and CJK substrings), falling back to escaped `LIKE` for queries under 3 characters.
- **Safety**: Schema migrations (`PRAGMA user_version`) run inside `BEGIN IMMEDIATE` transactions. Databases carry `PRAGMA application_id = 0x534E5448` (`"SNTH"`) and `0o600` permissions (including `-wal`/`-shm` sidecars) on Unix.
- **Export (`export.rs`)**: Pure, I/O-free renderers for TXT, Markdown, JSON, SRT, and WebVTT.

### Translation (`santhra-runtime::translation`)
- **Shared pipeline**: Lives in `segmenter.rs`, `coordinator.rs`, `scheduler.rs`, `sidecar.rs`, and `ct2.rs` so Linux, Windows, Android, and the CLI share identical logic behind the `TranslationProvider` trait.
- **Segmentation (`segmenter.rs`)**: Sentence- and clause-aware chunking (`TRANSLATION_CHUNK_WORDS = 28`) preserves abbreviations, decimals, and version numbers, uses clause punctuation and EN/ID conjunction fallbacks without orphan tails, normalizes source text in an acronym-safe way, and exposes cross-segment incomplete-clause helpers.
- **Coordination (`coordinator.rs`)**: `TranslationCoordinator` separates preview and final lifecycles with monotonic partial token/generation invalidation so stale previews never overwrite finalized captions, plus adaptive partial debounce (500–800 ms), normalized partial deduplication, a bounded 64-entry final cache, SQLite persistence for promoted previews and cache hits, and cross-segment incomplete-clause grouping with safe standalone fallback.
- **Scheduling & decoding (`scheduler.rs`)**: Bounded priority `TranslationQueue` (16-slot jobs, 64-slot updates) with non-blocking shutdown, dynamic batching for finals (`max_batch_size = 4`, `max_batch_wait_ms = 50`), separate decode profiles (greedy `beam_size = 1` for previews; `beam_size = 2`, `no_repeat_ngram_size = 3`, `repetition_penalty = 1.05` for finals), and atomic `TranslationMetricsSnapshot` counters.
- **Providers & recovery**: `SidecarProvider` (Linux/Windows) spawns `santhra-translate` (with `CREATE_NO_WINDOW` on Windows) over a backward-compatible batched JSONL protocol (`texts: [...]`) to isolate CTranslate2 from ONNX Runtime, with bounded auto-restart recovery (`MAX_SIDECAR_RESTARTS = 2`). `Ct2Provider` (Android) links CTranslate2 statically (`ruy` backend) in-process with matching batched inference.
- **CPU profiles**: `TranslationResourceProfile` (`Low`, `Balanced`, `Performance`) coordinates CTranslate2 CPU threads (`--threads` / `num_threads_per_replica`) with ASR presets across both providers.
- **Auto-resolution**: CLI (`santhra-cli transcribe --translate`) and live sessions automatically resolve installed translation models after language detection.

### UI & Floating Overlays
- **Desktop (`apps/desktop`)**: Built with Rune (`WindowSpec::from_app`), supporting tray minimize-on-close, global shortcuts, native file save dialogs, notifications with 30 s cooldown deduplication, and EN/ID localization via `rune-i18n`. The floating overlay uses `rune::Overlay` (full-display transparent Wayland layer-shell surface with input regions so dragging and resizing stay exact, or X11 override-redirect).
- **Android (`apps/android`)**: Single Rust/Rune `App` with Material 3 styling, backed by a native Android `WindowManager` overlay (`CaptionOverlay.kt`) that continues updating via a background relay thread even when `MainActivity` is paused.

---

## Permanent `v1.0.0` Contracts

These identifiers, formats, and paths are locked as of `v1.0.0` so upgrades never break existing installations or user data:

| Contract | Locked Value |
|---|---|
| **Application ID (all platforms)** | `com.sankity.santhra` |
| **Android Clipboard Authority** | `com.sankity.santhra.rune.clipboard` |
| **Android Notification Channel ID** | `capture` |
| **Android `minSdk` / `targetSdk`** | `29` (Android 10) / `36` |
| **Android `versionCode` formula** | `major*10_000_000 + minor*100_000 + patch*1_000 + slot` (`999` final; lower slots for `alpha`/`beta`/`rc`) |
| **SQLite `PRAGMA application_id`** | `0x534E5448` (`"SNTH"`) |
| **Config schema versioning** | `schema_version = 1` in `config.toml` (atomic `.tmp` + `sync_all` + `rename` writes) |
| **Model catalog URLs** | Pinned 40-char Hugging Face commit SHAs + SHA-256 + exact byte size |
| **Data & config paths** | Linux: XDG (`~/.local/share/santhra`, `~/.config/santhra/config.toml`)<br>Windows: `%LOCALAPPDATA%\Santhra`, `%APPDATA%\Santhra\config.toml`<br>Android: `<filesDir>/santhra` |

---

## Build & Release Architecture

- **Reproducible & offline Rust builds**: Toolchain pinned in `rust-toolchain.toml` (`1.99.1`, workspace MSRV `1.98.0` for Freedesktop Flatpak SDK compatibility), builds enforce `--locked`, release profile sets `lto = "thin"`, `codegen-units = 1`, `strip = "debuginfo"`, and Windows MSVC enables `+crt-static` in `.cargo/config.toml` so binaries link `/MT` cleanly with both `sherpa-onnx` and `ct2rs` without requiring VC++ Redistributables. `scripts/fetch-sherpa-onnx.sh` downloads and SHA-256-verifies prebuilt `sherpa-onnx` archives for offline builds (`SHERPA_ONNX_ARCHIVE_DIR`, see [OFFLINE_BUILD.md](OFFLINE_BUILD.md)).
- **Linux Desktop Identity & Packaging**: `com.sankity.santhra` is used consistently across `rune::set_app_id`, `apps/desktop/com.sankity.santhra.desktop`, `apps/desktop/com.sankity.santhra.metainfo.xml`, hicolor SVG/symbolic/PNG icons, and `packaging/flatpak/com.sankity.santhra.yml`. `MimeType=` is omitted from the `.desktop` file because `santhra-desktop` captures live system audio rather than opening files from the command line (`santhra-cli transcribe` handles local WAV files). Linux packages include Flatpak (`org.freedesktop.Platform//25.08`, with PipeWire, `pactl`, and XDG portals), AUR (`packaging/aur/{santhra,santhra-bin,santhra-git}`), `.deb` (`cargo-deb`), `.rpm` (`cargo-generate-rpm`), and a portable tarball (`scripts/package-linux.sh`); see [PACKAGING.md](PACKAGING.md) for details.
- **Windows Packaging & Metadata**: Windows builds embed `packaging/windows/santhra.ico`, PE `VERSIONINFO` metadata, and `packaging/windows/santhra-desktop.manifest` (`asInvoker`, `PerMonitorV2` DPI awareness, UTF-8 code page) via `winresource` in `apps/*/build.rs`. `scripts/package-windows.ps1` produces both a portable `.zip` and a per-user Inno Setup 6 installer (`packaging/windows/santhra.iss`, setting Start Menu `AppUserModelID = com.sankity.santhra` and cleaning up runtime `Run` / `AppUserModelId` registry keys on uninstall), verified end-to-end by `scripts/test-windows-installer.ps1`.
- **Gradle-free Android pipeline**: `scripts/android.sh` compiles Rust (`aarch64-linux-android` / `x86_64-linux-android`) and Rune's Kotlin host directly with `kotlinc 2.4.21`, `d8 --min-api 29`, `aapt2`, `zipalign -P 16`, and `apksigner` (V3 signing, all `PT_LOAD` segments verified 16 KB aligned, deterministic zip timestamps via `SOURCE_DATE_EPOCH`). `docker/Containerfile.android` + `scripts/android-container.sh` provide an identical LTS container (JDK 21 + NDK `28.2.13676358`) for cross-machine reproduction.
- **CI, Releases & Docs**: `.github/workflows/ci.yml` validates Linux (including `desktop-file-validate`, `appstreamcli validate --pedantic --no-net`, AUR `PKGBUILD` syntax, documentation link checks, and release version checks) and Windows builds (including installer packaging and silent install/uninstall smoke tests); `.github/workflows/android.yml` builds and verifies Android APKs; `.github/workflows/release.yml` builds and publishes Linux (tarball, `.deb`, `.rpm`, `.flatpak`), Windows (portable `.zip` and `-setup.exe`), and signed Android packages with unified `SHA256SUMS.txt` and generated release notes (`scripts/generate-changelog.py`) on every `vX.Y.Z` tag (plus dry-run verification via `workflow_dispatch`, see [RELEASING.md](RELEASING.md)); `.github/workflows/docs.yml` validates links and deploys the mdBook site (`book.toml`) to GitHub Pages.
