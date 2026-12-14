# Santhra

**Offline live captions for whatever plays through your speakers.**

Santhra captures system playback audio locally — without a virtual microphone, cloud account, or external server — and renders real-time captions in a desktop window, a floating overlay, an Android app, or your terminal.

![Santhra desktop live captions workspace](screenshots/desktop-captions-dark.png)

## Supported Platforms

| Platform | Audio Backend | Status |
|---|---|---|
| **Linux** (`x86_64`) | PipeWire (default output, specific sink, or single app/tab) | Supported |
| **Windows** (`x86_64`) | WASAPI loopback (default or specific output device) | Supported |
| **Android** (10+ / API 29+, `arm64-v8a` & `x86_64`) | `AudioPlaybackCapture` foreground service | Supported |
| **macOS** | — | Planned |

## Where to Start

- **[Installation & Removal](INSTALL.md)** — install, upgrade, or cleanly uninstall Santhra on Linux, Windows, and Android.
- **[Speech & Translation Models](MODELS.md)** — model catalog, memory guidance, integrity verification, and upstream licenses.
- **[Architecture](ARCHITECTURE.md)** — workspace crates, audio/ASR pipeline, and permanent `v1.0.0` contracts.
- **[Linux Packaging](PACKAGING.md)** — how Flatpak, AUR, `.deb`, `.rpm`, and tarball builds work.
- **[Offline & Reproducible Builds](OFFLINE_BUILD.md)** — building without internet access using pre-verified `sherpa-onnx` archives and vendored crates.
- **[Versioning & Releasing](RELEASING.md)** — SemVer policy, changelog automation, and release workflow.
