# Santhra

Offline live captions for system audio on **Linux**, **Windows**, and **Android**, built with
PipeWire, WASAPI, Android `AudioPlaybackCapture`, and `sherpa-onnx`. Santhra captures what your
speakers play — no virtual microphone, no cloud service — and turns it into streaming captions in
a terminal, desktop window, or floating overlay.

Linux (`x86_64`), Windows (`x86_64`), and Android 10+ (`arm64-v8a` / `x86_64`) are supported in
`v1.0.0`; macOS and microphone capture are planned for later releases.

## Features

- Real-time partial captions plus the last N finalized lines.
- Optional automatic language detection at session start, using the local Whisper model.
- Optional Silero voice activity detection to end streaming segments on speech.
- Fast / Balanced / Accurate recognition presets for processing knobs and model tier.
- Saved transcript history with offline search and filters in the desktop app.
- CLI for terminal use, desktop GUI with an optional floating overlay.
- English and Indonesian desktop UI (Settings → Appearance → Interface language, or follow the system language).
- Desktop integration: system tray with start/stop and quit, global start/stop shortcut,
  launch at login, and notifications for downloads and capture errors.
- Everything runs locally: no network calls at runtime.
- Caption/transcript state, capture, and inference live in three local crates with internal modules (`docs/ARCHITECTURE.md`).

## Requirements

- Linux with a running PipeWire session, or Windows 10/11.
- Rust 1.85+ (edition 2024; `rust-toolchain.toml` pins the toolchain used in CI).
- Linux only: PipeWire development headers, for example `pipewire` on Arch and
  `libpipewire-0.3-dev` plus `pkg-config` on Debian/Ubuntu.
- Linux only: `libxkbcommon-dev` on Debian/Ubuntu (`libxkbcommon` on Arch) — Rune's desktop
  binary links `-lxkbcommon`, so the development package is needed to build `santhra-desktop`.
- `pactl` for per-application stream enumeration: `libpulse` on Arch, `pulseaudio-utils` on
  Debian/Ubuntu (it talks to `pipewire-pulse`). Without it sink capture still works, the
  application list is hidden, and the UI shows a notice explaining why. Inside a Flatpak
  sandbox the app needs `--socket=pulseaudio` to reach PipeWire/PulseAudio.
- Windows needs no extra packages: system audio is captured with WASAPI loopback from an output
  device. There is no per-application capture and no microphone capture yet.
- Android: Android 10+ (`minSdk 29`, `targetSdk 36`), Android SDK (`ANDROID_HOME`) with
  `android-36` + `build-tools 37.0.0`, NDK `28.2.13676358`, `cmake`, `kotlinc` `2.4.21`, JDK 21 LTS,
  and Rust targets `aarch64-linux-android` + `x86_64-linux-android` (or use
  `scripts/android-container.sh` with `podman`/`docker` for a turnkey reproducible environment).
  Only media/game playback that allows capture can be recorded.
- Internet on the first build only: `sherpa-onnx-sys` downloads prebuilt native libraries and
  the speech model is fetched separately.

## Setup

```bash
git clone https://github.com/sankity/santhra.git
cd santhra
scripts/fetch-model.sh        # ~46 MB, streaming Zipformer English, Apache-2.0
cargo run -p santhra-cli -- models download silero-vad-int8  # optional, 208 KB
```

## Usage

### CLI

```bash
cargo run -p santhra-cli -- live                              # default output
cargo run -p santhra-cli -- live --target <sink-name>         # a specific sink
cargo run -p santhra-cli -- live --target app:<serial>        # one application stream
cargo run -p santhra-cli -- live --translate --target-language id  # local EN→ID translation
cargo run -p santhra-cli -- live --auto-language               # detect the spoken language
cargo run -p santhra-cli -- live --vad                         # Silero VAD endpointing
cargo run -p santhra-cli -- live --preset fast                 # recognition preset
cargo run -p santhra-cli -- transcribe path/to/file.wav       # 16 kHz mono WAV
cargo run -p santhra-cli -- transcribe-batch manifest.json    # JSONL batch
```

`--target app:<serial>` captions one PipeWire stream, so two browser tabs can be handled
separately. Find the serial with `pw-dump` or the desktop Audio source list (labelled
`App — tab title`). If the stream disappears before capture starts, Santhra falls back to the
default sink. If it disappears mid-session, an app stream falls back to the default sink once
and keeps the transcript going; a named sink is reopened twice (0.5 s / 1 s backoff) and then
the session stops with a clear error instead of hanging. Per-application capture is
Linux/PipeWire only; on Windows `--target` takes an output endpoint id from the Audio source
picker and there is no app-stream list.

Live sessions save final segments to `~/.local/share/santhra/santhra.db` (or
`$XDG_DATA_HOME/santhra/santhra.db`), file mode `0600`. Partials are never written. Use
`live --no-save` to disable persistence for a session. `transcribe` and `transcribe-batch`
never touch the database.

Other flags: `--no-partial`, `--max-lines <n>`, `--model-dir <path>`, `--threads <n>`,
`--preset <fast|balanced|accurate>`, `--language <id>`, `--model <id>`, `--buffer-ms <n>`.
Supported recognition languages: English,
Mandarin Chinese, Spanish, Hindi, Indonesian, French, German, Japanese, Portuguese, Russian.
Language IDs are passed to the selected model. `--language` and `--model` are still the fallback
when `--auto-language` is inconclusive.

Automatic language detection runs once at session start, before the ASR model loads. It needs the
Whisper Tiny multilingual model (~103 MB), which desktop users can download from **Recognition →
Detect language automatically**. Sherpa's LID is Whisper-based, so Santhra reuses that model
instead of shipping a second one. Detection requires two consecutive identical predictions over
3 s windows; the desktop slider sets the window (1–10 s). Unsupported languages, silence, a
missing target model, or 6 windows without agreement keep the configured model. Detection never
switches models mid-session; live switching is still deferred.

Voice activity detection is optional and off by default. Enable **Recognition → Voice activity
detection (Silero)** in the desktop app or pass `live --vad`; the model is a 208 KB download
(`santhra-cli models download silero-vad-int8`). When active, Silero decides when a streaming
segment ends and sherpa's trailing-silence endpointing is turned off, so a segment is never
finalized twice. All audio still reaches ASR; only partial/final text from segments without
detected speech is suppressed. The threshold (0.1–0.9) and minimum silence (300–2000 ms) are
configurable. VAD endpointing applies to streaming models only; offline Whisper/Paraformer keep
their buffer-based decoding.

### Recognition presets

Desktop **Recognition → Recognition preset** and the CLI `--preset fast|balanced|accurate` pick a
processing profile. A preset sets `chunk_ms`, `buffer_ms`, and `threads`, and prefers a matching
model tier for the current language. The active model only changes when that tier model is already
installed, so a preset never forces a download; if it is missing, Settings offers a download while
the current model keeps running. Editing **Threads** manually switches the selector to Custom.

| Preset | chunk_ms | buffer_ms | threads | Model tier | Trade-off |
|---|---:|---:|---:|---|---|
| Fast | 50 | 1000 | 2 | lightweight streaming model when available (Zipformer EN, Paraformer ZH online, Zipformer Multi 8-lang), otherwise Whisper Tiny | earliest partials and quicker offline finals, more decodes |
| Balanced (default) | 100 | 2500 | 2 | the language's default model | unchanged from before presets |
| Accurate | 200 | 4000 | 4 | Whisper Small multilingual | better accuracy, more RAM and slower offline finals; offline, so VAD is off |

`chunk_ms` only controls batch/eval event granularity — the live path feeds capture chunks as they
arrive. `buffer_ms` only affects offline models (Whisper, offline Paraformer); streaming models
ignore it. Threads is a CPU/latency trade-off, not an accuracy knob. Presets never switch models
mid-session, and language detection applies the preset tier to the detected language when that
model is installed.

`--translate` enables a bounded local translation worker using a downloaded Opus-MT CT2 model.
Desktop live translation is **experimental and off by default**; turn on **Experimental: live
translation** in Settings. The endpointing and preview limits below apply only while it is on.
`--target-language` selects the output language (`id` or `en`); the model must match the ASR source
language. Translation runs in a separate `santhra-translate` process so its C++ runtime cannot
conflict with the ASR engine; install that binary alongside the main app. Final translations take
priority over partial previews; the **Translate partial captions** toggle in Settings turns previews
off for low-resource systems. All-caps ASR text is lowercased for the translator, long captions are
translated in short chunks, and a matching preview is committed as soon as the segment is final so
translations appear sooner. Preview inference is skipped while a final is waiting, while another
preview is still running, and for partials longer than 20 words, so previews never starve a
committed line; live sessions end a segment after 0.8 s of silence and force one at 10 s. The
overlay shows the translation by itself when available.
Translation failures never stop captions, and the worker is shut down with the session.

Saved transcripts can be listed and exported from the CLI:

```bash
cargo run -p santhra-cli -- history list [--limit <n>] [--json]
cargo run -p santhra-cli -- export --session <id> --format <txt|md|json|srt|vtt> --out <path>
```

Find the session id with `history list`. TXT and Markdown include `mm:ss` timestamps; SRT and
WebVTT use full `HH:MM:SS,mmm` / `HH:MM:SS.mmm` timings. JSON contains all session metadata and
segment fields.

Model management:

```bash
cargo run -p santhra-cli -- models list [--language <id>] [--category <asr|translation|vad|all>] [--json]
cargo run -p santhra-cli -- models download <id>
cargo run -p santhra-cli -- models verify <id>
cargo run -p santhra-cli -- models uninstall <id>
cargo run -p santhra-cli -- models root
cargo run -p santhra-cli -- live --language indonesia --model whisper-tiny-id
```

Downloads come from official sherpa-onnx Hugging Face repositories and the Santhra-hosted
Opus-MT CT2 translation repos into `~/.local/share/santhra/models/<id>/` (override with
`SANTHRA_MODELS_DIR`), verified against SHA256 + size from the bundled catalog. Interrupted
downloads resume from the saved `.part` file. `models list` defaults to `--category asr` so the
evaluator never sees translation checkpoints; use `all` to inspect every model. The desktop
Settings → Model page offers the same manager with progress, cancellation, and a separate
Translation model section with uninstall.

### Desktop

```bash
cargo run -p santhra-desktop
```

Open **History** in the sidebar to browse saved sessions. Search matches both session titles and
transcript text (including Chinese/Japanese phrases); time range and language filters narrow the
list. Opening a session shows its timed segments — when opened from a search, only matching
segments appear until you choose **Show all**. Rename and Delete live in the opened transcript;
Delete asks for confirmation. Search and filtering are local and work offline.

In an opened transcript, use **Export** to save TXT, Markdown, JSON, SRT or WebVTT through the
system Save dialog. **Copy all** copies the whole transcript as timed text, and the copy icon on a
segment copies just that line.

The pencil icon edits a segment's text; its timing is never changed. Use the star to bookmark a
line and **Bookmarks only** to show just those lines. Checkboxes select multiple segments for
**Copy selected** or **Bookmark selected**; selection does not change what Export writes (always
the full transcript). **Notes** stores free-form text for the session and is included in JSON
export. Bookmarks and notes survive a restart.

Closing the window keeps Santhra in the system tray when the desktop has one
(StatusNotifierItem on Linux; GNOME needs the AppIndicator extension). The tray menu can reopen
the window, start/stop listening, toggle the overlay, or quit. `Ctrl+Alt+Space` toggles listening
globally and `Ctrl+Alt+O` toggles the overlay; the listening chord can be changed under
Recognition (applies after restart). **Launch at login** writes the desktop's autostart entry, and
notifications report finished/failed model downloads and capture errors when the desktop
supports them.

On Wayland desktops that provide the GlobalShortcuts portal (for example Umbriel + Noctalia),
global shortcuts need an app identity before they can be registered. From the repository, install
the binary on `PATH` and the shipped desktop entry once:

```bash
cargo build --locked -p santhra-desktop
ln -sf "$PWD/target/debug/santhra-desktop" ~/.local/bin/santhra-desktop
install -Dm644 apps/desktop/com.sankity.santhra.desktop ~/.local/share/applications/com.sankity.santhra.desktop
install -Dm644 apps/desktop/assets/com.sankity.santhra.svg ~/.local/share/icons/hicolor/scalable/apps/com.sankity.santhra.svg
```

The desktop entry's `Exec=` name must resolve on `PATH`, otherwise the desktop treats the entry as
invalid and the portal still rejects the request with no app id. Without the entry the shortcut
request is rejected and no approval dialog appears. With it, new shortcut IDs must be approved
once: the compositor shows a review dialog and only a physical keyboard can approve it (`Enter`;
any other key or a click cancels). After approval they are remembered and can be managed with
`umbriel global-shortcuts --json` or `umbriel global-shortcuts-configure`.

Settings live in `~/.config/santhra/config.toml` on Linux (`%APPDATA%\Santhra\config.toml` on
Windows); delete it to reset. Data and models live in `~/.local/share/santhra/` on Linux
(`%LOCALAPPDATA%\Santhra\` on Windows). An unsupported saved language falls back to English and an
incompatible/stale model id is repaired to the default for the selected language. Fonts come from
fontconfig (`~/.local/share/fonts` after `fc-cache -f`).

Recognition → **Caption display** switches between Original, Translated, and Both. In Both mode the
original line is shown muted above the translation; a small badge marks Pending, Translated, or
Failed per segment. The mode is a display preference — enable a translation model separately under
**Translation model**.

### Floating overlay

The overlay is a `rune::Overlay`: a layer-shell surface on Wayland, an override-redirect
notification window on X11. The Rune backend reports what it can do, and Settings shows that
report under **Overlay**.

| Feature | Wayland layer-shell | X11 |
|---|---|---|
| Floating above tiled windows | yes | yes |
| Drag to move | yes (saved) | yes (saved) |
| Corner grip resize | yes | yes |
| Transparent background | yes | yes |
| Click-through | yes | yes |
| Always-on-top | yes | yes |
| Restore position and size | yes | yes |

Width, height and the six anchor presets (top/bottom × left/center/right) apply live, as do the
caption line layout (Full, Compact, Last line), text shadow (Off, Soft, Strong) and opacity — so
contrast can be tuned without editing the text or background colours. The overlay is a
full-display, transparent layer surface with input limited to the caption block, so captions are
drawn at an ordinary `[x, y]` inside it rather than the surface being moved. Drag the overlay
anywhere to move it and use the grip in its bottom-right corner to resize; both are saved and
restored, and picking a preset or **Reset position** in Settings returns it to the anchor. The
overlay keeps updating when the main window is minimized or unfocused. With click-through off the
caption block takes the pointer (scroll, drag, grip); with it on, clicks reach the app below and
drag is off.

Without layer-shell (GNOME) Rune falls back to an undecorated toplevel: the overlay still shows
and updates, but placement, always-on-top and click-through report as unsupported in Settings.
No compositor window rule is needed on layer-shell compositors.

### Android

The UI is Rust/Rune; Kotlin only hosts it (`MainActivity : RuneActivity` plus the
`com.sankity.santhra.audio.SystemAudio` capture contract and its mediaProjection
foreground service). Phase 6.2 ships playback capture with live captions, on-demand
model downloads, transcript history with export, and on-device EN↔ID translation
(experimental and off by default, like on desktop).
Tapping **Start** asks for `RECORD_AUDIO`, then shows the system screen-capture
consent (pinned to the entire display on Android 14+); anything the speakers play
that allows capture is transcribed locally. Apps can opt out of capture
(`ALLOW_CAPTURE_BY_NONE`) and protected content may be excluded — those streams
simply stay silent. The diagnostics from 6.1 live under **Settings** (including an
engine test that also translates one sentence through the bundled CTranslate2).

```bash
export ANDROID_HOME=$HOME/Android/Sdk
rustup target add aarch64-linux-android x86_64-linux-android
scripts/android.sh --abi x86_64                          # APK in target/android/x86_64/
scripts/android.sh --abi x86_64 --install                 # build, adb install -r, launch
scripts/android.sh --abi arm64-v8a --release --build-only # device build
```

The app stores models and the history database in its private `filesDir/santhra`, not in a
desktop path: `MainActivity` bootstraps core before `super.onCreate`, because Rune builds its
first view (and reads the data root) from `RuneView`'s constructor. Settings live in
`filesDir/santhra/config.toml`; exports land in `filesDir/santhra/exports/`. Rune's Kotlin
host is compiled from the pinned cargo checkout, so no Gradle project is required.
Package `com.sankity.santhra`, minSdk 29 (Android 10), target 36.

The script builds without Gradle: `cargo`, `kotlinc`, `d8`, `aapt2`, `zipalign`, `apksigner` and
Python's `zipfile` (plus `cmake`, which builds CTranslate2 for the translation provider).
Debug builds get `android:debuggable` and a stripped copy of the cdylib
(the unstripped binary stays in `target/`); the APK ships every sherpa-onnx
`jniLibs/<abi>/*.so`, the NDK `libc++_shared.so` that CTranslate2 needs, and checks that
each is 16 KB aligned. Translation on Android loads the same CT2-int8 models in-process —
the desktop sidecar binary cannot run on Android.

Capture lives in the foreground service, not the activity: it keeps recording with the
screen off (verified for 5 minutes on the Tecno test device) and stops when the task is
swiped from recents. `scripts/android-perf.sh --scenario idle|silence|speech --seconds N`
measures it on a physical device from `/proc` (CPU ticks per thread, VmRSS, thermal HAL,
battery counter) and writes `summary.txt` plus the raw samples under
`/tmp/opencode/perf/<label>/`.

Emulator notes: use `-gpu host`. Under `swiftshader_indirect` Rune's Vulkan surface never
presents on this image (black screen, input ANR); live rotation is also corrupted under
gfxstream, while a fresh launch lays out landscape correctly. Both need checking on hardware.
The consent dialogs can be driven with `adb shell input tap` (dump bounds with
`uiautomator` first). The emulator has no reliable speech source, so capture verification
there covers the permission/consent flow and a silent stream; real-audio caption quality
was verified on a Tecno Camon 40 Pro 5G (Android 16).

#### Android release

Distribution is GitHub Releases + Obtainium (per-ABI APK + SHA-256, tag `vX.Y.Z`).
Google Play is deferred: it requires an App Bundle (which needs a Gradle/AGP project,
a separate task), target API 36, a Play Console account, a privacy policy and
declarations for the capture foreground service. F-Droid is deferred too: it builds
from source, while sherpa-onnx ships prebuilt and CTranslate2 is built locally.

Versioning has one source of truth: `[workspace.package] version` in `Cargo.toml`,
the same version the desktop shows (`vX.Y.Z` in About and in Android Settings →
Diagnostics). `versionName` is that version; `versionCode = major*10_000_000 +
minor*100_000 + patch*1_000 + slot` (`999` for final releases, lower slots for prereleases; e.g.
`1.0.0` → `10_000_999`) is injected by `aapt2 link`. Bump the version in `Cargo.toml`, then tag.

Release builds are pinned so the same commit rebuilds byte-identically across machines and CI
(verified by building twice and comparing SHA-256 of the aligned-unsigned and the signed APK):
Rust 1.99.1 (`rust-toolchain.toml`, `--locked`), build-tools 37.0.0, platform `android-36`,
NDK 28.2.13676358, kotlinc 2.4.21, JDK 21 LTS — or run `scripts/android-container.sh` via
`podman`/`docker` (`docker/Containerfile.android`). `--release` fails on a mismatch;
override with `SANTHRA_BUILD_TOOLS`, `SANTHRA_PLATFORM`, `SANTHRA_ANDROID_NDK`, `SANTHRA_JAVA_MAJOR`,
or downgrade to a warning with `SANTHRA_SKIP_PIN_CHECK=1`. Zip entries get fixed timestamps from
`SOURCE_DATE_EPOCH` (the commit time), `.so` files are stored uncompressed, Rust/C++ build paths
are remapped, and every build writes `target/android/<abi>/build-info.txt` with all versions and hashes.

Signing: debug builds keep using the auto-generated debug keystore. Release builds
sign with the keystore outside the repo (`~/.config/santhra/android-release.jks`,
alias `santhra`) and fail without credentials, read from the environment
(`SANTHRA_KEYSTORE`, `SANTHRA_KEY_ALIAS`, `SANTHRA_KEYSTORE_PASS`,
`SANTHRA_KEY_PASS`; source `~/.config/santhra/android-signing.env`, mode 600).
Never commit the keystore or its passwords — losing the keystore means no updates
can ever be signed for that install again, so back both up outside the repo.
`apksigner verify` runs on every build.

```bash
source ~/.config/santhra/android-signing.env
export ANDROID_HOME=$HOME/Android/Sdk
scripts/android.sh --abi arm64-v8a --release --build-only
# -> target/android/arm64-v8a/santhra-<version>-arm64-v8a.apk (+ .sha256)
adb install -r target/android/arm64-v8a/santhra-<version>-arm64-v8a.apk
```

Switching from a debug-signed install to the release key requires one uninstall
(Android rejects the signature change); after that, `adb install -r` upgrades in
place and keeps data. Do not downgrade (`adb install` without `-d` rejects it).

## Models and licenses

| Model | Source | License | Size | Est. RAM | Files |
|---|---|---|---:|---:|---|
| Streaming Zipformer English 20M INT8 | [sherpa-onnx releases](https://github.com/k2-fsa/sherpa-onnx/releases/tag/asr-models) (HF mirror `csukuangfj/sherpa-onnx-streaming-zipformer-en-20M-2023-02-17`) | Apache-2.0 | ~46 MB | ~112 MB | `encoder-epoch-99-avg-1.int8.onnx`, `decoder-epoch-99-avg-1.onnx`, `joiner-epoch-99-avg-1.int8.onnx`, `tokens.txt` |
| Streaming Zipformer Multi 8-lang INT8 | [HF](https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-ar_en_id_ja_ru_th_vi_zh-2025-02-10) | Apache-2.0 | ~339 MB | ~512 MB | `encoder-epoch-75-avg-11-chunk-16-left-128.int8.onnx`, `decoder-epoch-75-avg-11-chunk-16-left-128.onnx`, `joiner-epoch-75-avg-11-chunk-16-left-128.int8.onnx`, `tokens.txt` |
| Offline Paraformer Chinese INT8 | [HF](https://huggingface.co/csukuangfj/sherpa-onnx-paraformer-zh-2023-03-28) | MIT | ~223 MB | ~416 MB | `model.int8.onnx`, `tokens.txt` |
| Streaming Paraformer Chinese INT8 | [HF](https://huggingface.co/csukuangfj/sherpa-onnx-streaming-paraformer-zh) | Apache-2.0 | ~237 MB | ~400 MB | `encoder.int8.onnx`, `decoder.int8.onnx`, `tokens.txt` |
| Whisper Tiny multilingual INT8 | [HF](https://huggingface.co/csukuangfj/sherpa-onnx-whisper-tiny) | MIT | ~103 MB | ~272 MB | `tiny-encoder.int8.onnx`, `tiny-decoder.int8.onnx`, `tiny-tokens.txt` |
| Whisper Base multilingual INT8 | [HF](https://huggingface.co/csukuangfj/sherpa-onnx-whisper-base) | MIT | ~161 MB | ~384 MB | `base-encoder.int8.onnx`, `base-decoder.int8.onnx`, `base-tokens.txt` |
| Whisper Small multilingual INT8 | [HF](https://huggingface.co/csukuangfj/sherpa-onnx-whisper-small) | MIT | ~375 MB | ~848 MB | `small-encoder.int8.onnx`, `small-decoder.int8.onnx`, `small-tokens.txt` |
| Whisper Tiny Indonesian fp32 | upstream [maleo-ai/whisper-tiny-id](https://huggingface.co/maleo-ai/whisper-tiny-id), export [sankity/sherpa-onnx-whisper-tiny-id](https://huggingface.co/sankity/sherpa-onnx-whisper-tiny-id) | Apache-2.0 | ~153 MB | ~320 MB | `tiny-id-encoder.onnx`, `tiny-id-decoder.onnx`, `tiny-id-tokens.txt` |
| Nemotron 3.5 ASR 0.6B streaming INT8 | upstream [nvidia/nemotron-3.5-asr-streaming-0.6b](https://huggingface.co/nvidia/nemotron-3.5-asr-streaming-0.6b), export [csukuangfj2](https://huggingface.co/csukuangfj2/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11) | OpenMDW-1.1 | ~682 MB | ~1024 MB | `encoder.int8.onnx`, `decoder.int8.onnx`, `joiner.int8.onnx`, `tokens.txt` |
| FLEURS test split (evaluation audio) | [google/fleurs](https://huggingface.co/datasets/google/fleurs) | CC-BY-4.0 | — | — | per-language test archives, cached locally |

Whisper Tiny/Base/Small cover all supported languages; `whisper-tiny-id` is Indonesian-only
(fp32; the int8 export measured worse); Nemotron covers 39 locales but not Indonesian.
Streaming Zipformer Multi 8-lang is the default for Indonesian: it is streaming (~339 MB) and
covers ar/en/id/ja/ru/th/vi/zh, while `whisper-tiny-id` remains selectable manually.
Offline Whisper/Paraformer models buffer about 2.5 s and emit finals only. Licences and source
cards must be re-verified before public redistribution.

**Est. RAM** is the resident memory of the loaded model, measured once on the reference machine
and rounded up (the translation sidecar adds ~160 MB in its own process; Silero VAD ~16 MB). The
desktop and `models list` compare it against the device's free memory minus a reserve for the OS
and UI: a model over that budget is flagged, not blocked. `models list --language <id>` marks the
cheapest installed streaming model that fits.

## Testing and CI

```bash
cargo fmt --all --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all
python3 -m unittest scripts/test_asr_eval.py       # 44 Python tests
bash scripts/test-eval.sh                          # level 0 + 1 ASR checks, no network
bash scripts/live-smoke.sh                         # plays a sample WAV through the default sink
```

GitHub Actions runs the Rust checks (`--locked`), `shellcheck`, and Python unit tests on
`ubuntu-latest`, full non-Android workspace clippy & tests on `windows-latest`, and Android
`arm64-v8a` builds on `ubuntu-latest`. Tagged releases (`vX.Y.Z`) run `.github/workflows/release.yml`
to build and publish Linux, Windows, and signed Android packages with `SHA256SUMS.txt`.

## ASR evaluation

`scripts/test-asr-language.py` measures the catalog on Google FLEURS read speech. Every sample
goes through the production `santhra-cli transcribe-batch` path, which loads a model once per
batch and uses the same `santhra-runtime` ASR code as the live session. Python 3.10+, standard library
only.

| Stage | Samples per model/language | Purpose |
|---|---|---|
| `smoke` | 3 | model loads, produces text, no crash (compatibility check, not a ranking) |
| `screening` | 25 | quick CER/WER/RTF shortlisting |
| `accuracy` | 150 | repeatable run with a fixed manifest |
| `streaming` | 25 | streaming metrics: partial latency, partial rate, finalization, CPU, RSS, drops |
| `compare` | — | accuracy / efficiency / live-caption views from a finished run |

```bash
cargo build -p santhra-cli
python3 scripts/test-asr-language.py smoke --language english --samples 3
python3 scripts/test-asr-language.py smoke --all-languages --all-models --samples 3
python3 scripts/test-asr-language.py screening --language indonesia --all-models --samples 25
python3 scripts/test-asr-language.py accuracy --language indonesia --model whisper-small-multilingual --samples 150
python3 scripts/test-asr-language.py streaming --manifest fixtures.json --model zipformer-en-20m
python3 scripts/test-asr-language.py compare --latest
```

Other options: `--seed`, `--manifest`, `--output-dir`, `--cache-dir`, `--force-download`,
`--timeout`, `--threads`, `--provider`, `--chunk-ms`, `--buffer-ms`, `--no-partial`,
`--bucket-short`, `--bucket-medium`, `--max-cer`, `--min-success-rate`. Only catalog models
listed for a language are evaluated; downloads and dataset fetches are opt-in
(`--download-missing-models`, `--yes-download-large`). Models run one batch at a time on CPU.
Batch sample records also carry `segments` with `start_ms`/`end_ms`; the legacy `finals` key
stays an array of strings so the evaluator is unaffected.

The `streaming` stage runs only streaming models and writes
`evaluation/runs/<id>/reports/streaming.csv`. It adds first-partial latency
(`mean/median/max_first_partial_ms`), partial update frequency (`mean_partial_rate_hz`),
finalization latency (`mean/median/max_finalize_ms`, the time in `finish()` after the last
chunk), CPU time/percent for the whole batch process, peak RSS, and `dropped_chunks`. The batch
path feeds audio as fast as it can and has no capture queue, so first-partial/finalization values
are **decode latency**, not live wall-clock latency, and `dropped_chunks` is always 0 there; live
sessions report their own drop count. Use `--manifest` for deterministic fixtures; the report
records `paced: false` and the drop-source note.

FLEURS is pinned to revision `4683b04af03d2d9549064c7d72060a9a94bb6046` (CC-BY-4.0).
Archives can be hundreds of MB; the first run needs `--yes-download-large`. Cache layout:

```text
~/.cache/santhra/fleurs/<config>/{test.tsv,test.tar.gz,manifest.json,audio/<sample>.wav}
```

Selection is deterministic (`sha256("<seed>:<sample_id>")`) and duration-bucketed
(`<5 s`, `5–10 s`, `>10 s`), with duplicates dropped and the actual distribution recorded in
`manifest.json`. Every model in a language shares the same manifest. Cache is reused only when
revision, config, seed, bucket settings and every SHA256 still match; `--force-download`
overrides it and `--manifest <path>` runs with no download at all.

Results land in `evaluation/runs/<timestamp>-<stage>/` (`config.json`, `environment.json`,
`manifest.json`, `results.jsonl`, `summary.json`, `failures.json`, transcripts, batch JSONL) and
`evaluation/reports/*.csv`. Run ids are timestamps and existing runs are never overwritten.

Metrics: CER/WER (edits / reference units; WER is `n/a` for Chinese and Japanese), Exact Match,
SER, success rate, RTF, model load time, peak RSS, model size. Text is normalized with NFKC +
casefold + Unicode punctuation/whitespace removal; raw text is preserved next to normalized
text. Failed inferences are reported as failures, never as empty successful transcripts; a
model below `--min-success-rate` (default 0.9) is marked `recommendable: false`. The
`streaming` stage adds first-partial latency, partial update frequency, finalization latency,
CPU time/percent, and dropped chunks, and writes `reports/streaming.csv` inside the run.

Limitations: FLEURS is read speech, not music or lyrics; offline models are evaluated through
the ~2.5 s buffering live path, not a full-file decode; `--timeout` is a batch wall-clock limit;
peak RSS is Linux-only and process-wide; no bootstrap confidence intervals yet. Streaming
latency is decode-time from the unpaced batch path, not live wall-clock latency; live drop
counts come from `Message::Stopped`, while the batch reports `dropped_chunks = 0` with its
source recorded in `summary.json`.

## Documentation

- `README.md` — usage, models, evaluation, licenses.
- `docs/ARCHITECTURE.md` — crate boundaries, dependencies, contracts, decisions.
- `CHANGELOG.md` — release history.
- `THIRD_PARTY_LICENSES.md` — bundled library licenses and downloadable model attributions.

## License

GPL-3.0-or-later. See `LICENSE` and `THIRD_PARTY_LICENSES.md`.
