# Architecture

Status: `v1.0.0` stable implementation (Linux, Windows, Android). User-facing
documentation is in `README.md`. This is the only developer document.

## 1. Current structure

| Crate | LOC | Owns / public API | Consumers | Depends on | Tests |
|---|---:|---|---|---|---:|
| `santhra-models` | 1696 | Modules `catalog` + `download` + `device`: catalog with RAM estimates, language metadata, language-ID/VAD helpers, device probe + model-fit recommendations, data-dir resolution, SHA256 verification, HTTPS downloads (`download_all`, `Progress`) | `santhra-runtime`, `santhra-transcript`, CLI, desktop | `anyhow`, `sha2`, `ureq` | 19 |
| `santhra-transcript` | 1973 | Modules `caption`, `domain`, `export`, `storage`: timed captions + translation fields, transcript types, `Storage`/FTS5, 5 export formats | `santhra-runtime`, CLI, desktop | `santhra-models`, `serde`, `serde_json`, `rusqlite` (bundled) | 39 |
| `santhra-runtime` | 4766 | Modules `audio`, `asr`, `language_id`, `preset`, `vad`, `session`, `translation`: Audio Core boundary (`AudioBackend`, `AudioCapabilities`, `AudioFormat`, `AudioSourceInfo`) over PipeWire (Linux), WASAPI loopback (Windows) and AudioPlaybackCapture (Android) backends, sherpa-onnx ASR, start-of-session language detection, recognition presets (knobs + model tier), Silero VAD endpointing, translation queue/sidecar client, session threading, `Session`, `SessionOptions`, `Message` | CLI, desktop | `santhra-models`, `santhra-transcript`, `pipewire` (Linux), `windows` (Windows), `jni` + `ct2rs`/`sentencepiece-rust` (Android), `sherpa-onnx` | 59 |
| `santhra-cli` | 951 | `live` (with `--no-save`, `--auto-language`, `--vad`, `--preset`), `transcribe`, `transcribe-batch` (timing + streaming fields), `models *` (RAM + device fit), `history list`, `export` | end users | all three crates, `clap`, `serde_json` | via scripts |
| `santhra-desktop` | 4877 | Rune UI, settings, recognition presets, device-fit warnings, overlay, pickers, history/search, export/copy, edit/bookmark/selection/notes, tray + close-to-tray, global shortcuts, notifications, launch-at-login | end users | all three crates, `rune` (`native-file-dialog`), `rune-kit`, `rune-notify`, `toml` | 27 |
| `santhra-android` | 1978 | Rune app (`MainActivity`, `android_main!`): captions, models, history/export, settings + diagnostics; capture consent bridge to `SystemAudio` | Android APK | all three crates, `rune`, `jni` + `ct2rs`/`sentencepiece-rust` (Android, via runtime) | 4 |

The former nine crates are now internal modules: `caption`, `domain`, `export`, `storage`, `audio`,
`asr`, `download`, `session`. Public types are re-exported at each crate root, so call sites keep
the same names. A separate binary `santhra-translate` owns CTranslate2 and SentencePiece; both
binaries must be shipped together.

Live path:

```text
target (default sink monitor, named sink monitor, or one app stream by object.serial)
  -> santhra-runtime::audio capture thread: F32LE/16 kHz/mono negotiated by the graph
  -> bounded channel (64 x 100 ms)          drop + count on overflow
  -> optional santhra-runtime::language_id: Whisper tiny int8, 3 s windows, 2 matching
     predictions; detector unloaded before the ASR model loads, audio replayed
  -> optional santhra-runtime::vad: Silero int8, ends streaming segments on speech end
  -> optional santhra-runtime::preset: Fast/Balanced/Accurate set chunk_ms/buffer_ms/threads and
     prefer an installed model tier for the configured or detected language
  -> santhra-runtime::asr ASR thread: sherpa-onnx OnlineRecognizer (greedy, endpointing on)
  -> santhra-transcript::caption: partial + last N finals
  -> santhra-transcript::storage: one session row + one row per accepted final
  -> CaptionSnapshot messages (GUI) or printed text (CLI)
```

Capture never blocks on inference; inference is only on the consumer side of the bounded
queue. The GUI polls `santhra_runtime::Session`, so the event loop runs neither capture nor
inference. Streaming models are transducers; Nemotron takes a per-stream `language` option which
`santhra-runtime::asr` applies on every stream creation.

Automatic language detection is optional and runs only at session start. It reuses the installed
Whisper multilingual checkpoint (sherpa's LID is Whisper-based; no duplicate model entry) and
requires two consecutive identical predictions over 3 s windows. Unsupported languages, missing
target models, silence, and the 6-window limit all keep the configured model. There is no
mid-session model switching; live switching is still deferred after Phase 3.2.

Voice activity detection is optional and streaming-only. When enabled, Silero VAD owns
finalization: sherpa's own endpointing is turned off (`enable_endpoint = false`) so a segment
cannot be ended twice. All audio still reaches the recognizer; VAD only decides when to finalize
and suppresses partial/final text when no speech was detected. Offline models keep their
buffer-based decoding.

Recognition presets are a thin policy layer over existing knobs: `RecognitionPreset::profile()`
returns `chunk_ms`, `buffer_ms`, and `threads`, and `model_for(language)` returns a catalog tier
model (Fast prefers streaming, Balanced follows `default_for_id`, Accurate is Whisper Small).
`installed_model_for` only returns a tier model that is on disk, so a preset never triggers a
download; when the tier is missing the active model is kept and the UI offers the download.
`chunk_ms` is consumed by the batch path only; the live path feeds capture chunks as they arrive.
`SessionOptions.preset` lets start-of-session language detection apply the tier to the detected
language, falling back to the 3.1 default model when the tier is not installed.

Model resource estimates live on the catalog (`ModelEntry::ram_mb`, measured once and rounded up).
`santhra_models::device` probes memory (`/proc/meminfo`, cgroup limits) and CPU count, then
`fit` compares a model's estimate with `available - min(1024 MB, available/3)` and
`recommended_model` returns the cheapest installed streaming model that fits. This is advisory:
the desktop warns about an over-budget model and suggests a fitting one, and `models list` marks
them, but neither switches nor blocks.

Reference measurements (Intel i5-8250U, 2 threads, one 6.625 s 16 kHz WAV via
`santhra-cli transcribe-batch --model <id>`; peak `VmHWM`; translation via one sidecar request):

| Model | Load ms | RTF | CPU s | Peak RSS MB |
|---|---:|---:|---:|---:|
| `zipformer-en-20m` | 659 | 0.032 | 1.55 | 108 |
| `zipformer-multilingual-2025-02-10` | 5227 | 0.151 | 8.75 | 503 |
| `paraformer-zh-online` | 1772 | 0.081 | 3.02 | 395 |
| `paraformer-zh-offline` | 1782 | 0.045 | 2.12 | 414 |
| `whisper-tiny-multilingual` | 517 | 0.112 | 2.29 | 265 |
| `whisper-base-multilingual` | 917 | 0.229 | 4.12 | 377 |
| `whisper-small-multilingual` | 2139 | 0.800 | 12.81 | 841 |
| `whisper-tiny-id` | 635 | 0.126 | 2.54 | 316 |
| `nemotron-3-5-asr-560ms` | 2865 | 0.334 | 8.56 | 960 |
| `opus-mt-*-ct2-int8` (sidecar) | — | — | — | 153 |
| `silero-vad-int8` | — | — | — | ~16 |

CPU s is process time (`utime+stime`, USER_HZ 100) for load plus the whole 6.625 s decode, so it
can exceed the audio duration when threads run in parallel.

## 2. Dependency graph

```text
santhra-desktop ──> santhra-runtime ──> santhra-transcript ──> santhra-models
       │                  │                    │                    │
       │                  ├──> pipewire        ├──> rusqlite        └──> ureq
       │                  └──> sherpa-onnx     └──> serde/serde_json
       ├──> santhra-transcript
       ├──> santhra-models
       └──> rune + rune-kit (git rev 89c91cd)

santhra-cli ──> santhra-runtime, santhra-transcript, santhra-models,
                sherpa-onnx, clap
```

Platform-specific dependencies:

| Dependency | Scope | Notes |
|---|---|---|
| `pipewire` / `pipewire-sys` | Linux only | bindgen at build time |
| `windows` | Windows only | WASAPI loopback via `windows-rs` 0.62 |
| `jni` | Android only | JNI bridge to the Android host shell |
| `pactl` | Linux runtime | app enumeration; missing binary → notice, sinks still listed |
| `rune`, `rune-kit` | desktop + Android host | git rev `89c91cd`; desktop links `-lxkbcommon` |
| `sherpa-onnx-sys` | all ASR consumers | downloads native libs into `target/sherpa-onnx-prebuilt` |
| `ureq` | `santhra-models::download` | HTTPS model downloads |

## 3. Target architecture

Layers: presentation (desktop, CLI, Android), application core (session/orchestration/events),
audio, speech, translation, transcript, platform adapters. Core crates must not depend on
desktop UI; platform code stays isolated; translation must not block ASR; capture must not
block on inference.

Workspace additions, in phase order:

| Crate | Phase | Trigger |
|---|---|---|
| `santhra-transcript` | 1 | transcript domain, caption state, export and SQLite persistence |
| `translation` module in `santhra-runtime` | 2 | translation provider + queue |
| `audio-windows`, `audio-macos`, `audio-android` modules | 4–6 | second audio backend; `audio-windows` landed in 4.3 (SAN-12), `audio-android` adapter in 4.5 (SAN-11, host app still Phase 6) |
| `santhra-settings` | 5+ | see Decisions |

Not created: a crate whose only content is an unused trait, and `speech-language-id` (sherpa-onnx
already ships LID). The nine original crates were consolidated into three on 2026-11-29; their
boundaries remain as modules.

## 4. Pinned dependency capabilities

Verified against `Cargo.lock` and `apps/desktop/Cargo.toml`; later phases reuse these APIs.

### Rune `rune` / `rune-kit` rev `89c91cd`

| Capability | API | Used | Phase |
|---|---|---|---|
| Floating overlay | `rune::Overlay`, `OverlaySpec`, `OverlayOptions`, `OverlayHandle` | yes (Phase 5.2) | 5 |
| Overlay placement/level/resize | `OverlayHandle::{set_placement, resize, show, hide}`, `OverlayPlacement`, `WaylandLayer` | yes | 5 |
| Overlay capability reporting | `OverlaySupport`, `Availability`, `OverlayCapabilities` | yes | 5 |
| Tray | `rune::Tray`, `TraySpec`, `TrayEvent` | yes | 5 |
| Global shortcuts | `El::global_shortcut`, `global_shortcut_named` | yes | 5 |
| Notifications / i18n | `rune-notify`, `rune-i18n` (separate crates, same rev) | yes (notify 5.1, i18n 5.3) | 5 |
| List virtualization | `El::virtualize`, `El::virtual_rows`, `El::virtual_items` | yes (transcript segments) | 1.3 |
| Android host | `rune::android_main!`, `dev.rune.RuneActivity`/`RuneView`, `LayerHost` over `ANativeWindow` | yes (`apps/android`) | 6 |

Caveats: `drag_resize_window` is ignored in overlays; `OverlayHandle::resize` works
programmatically. Wayland layer-shell overlays cannot be dragged natively (`.window_drag()` is
ignored), so Santhra spawns the overlay full-display with `OverlayInput::Regions` and draws the
caption block at an absolute `[x, y]` inside it: dragging and the corner grip change that layout
position and size, and the surface never moves, so pointer deltas stay exact. Position and size
are persisted (`overlay_pos`, `overlay_height`). Without layer-shell (GNOME) the overlay degrades
to a plain toplevel whose `placement`, `always_on_top` and `click_through` capabilities report
`Unsupported`. Rune also ships the Android host (`dev.rune.RuneActivity`/`RuneView`); `apps/android`
uses it since 6.1.

### sherpa-onnx 2.0.3

| Capability | API | Used | Phase |
|---|---|---|---|
| Streaming/offline ASR | `OnlineRecognizer`, `OfflineRecognizer`, `RecognizerResult` | yes | 0 |
| Segment timestamps | `RecognizerResult::{timestamps, start_time, is_final, segment}`, `enable_token_timestamps` | yes (Phase 0.5) | 0.5 |
| VAD | `VoiceActivityDetector`, `VadModelConfig` (Silero, TEN-VAD) | yes | 3.2 |
| Language ID | `SpokenLanguageIdentification` (result: `lang` only, **no confidence**) | yes | 3.1 |
| Punctuation / resampling | `OfflinePunctuation`, `LinearResampler` | no | 3 |
| Diarization | `OfflineSpeakerDiarization` (offline only) | no | 3 (P2) |

`sherpa-onnx-sys` downloads prebuilt archives into `target/sherpa-onnx-prebuilt` at build
time (including Android JNI libs), so CI needs network on a cold cache. `DOCS_RS=1` skips it.

### rusqlite 0.43

| Capability | API | Used | Phase |
|---|---|---|---|
| Bundled SQLite | `features = ["bundled", "fallible_uint"]` | yes | 1.2 |
| WAL / pragmas | `PRAGMA journal_mode=WAL`, `synchronous=NORMAL`, `foreign_keys=ON` | yes | 1.2 |
| Backup | `VACUUM INTO` | yes | 1.2 |
| Migrations | `PRAGMA user_version` (no migration crate) | yes | 1.2 |
| FTS5 (`unicode61`, `trigram`) | bundled build defines `SQLITE_ENABLE_FTS5` | yes (`trigram`) | 1.3 |

MSRV 1.89 (workspace pins 1.99.1). `bundled` compiles SQLite from source in ~30–60 s on a cold
cache and needs no system SQLite package; CI already has a C compiler.

## 5. Contracts

### Events

```rust
// santhra-transcript::caption (also re-exported from santhra-runtime::asr)
pub enum SegmentStatus { Partial, Final }
pub struct Segment {
    pub text: String,
    pub start_ms: u64,
    pub end_ms: Option<u64>,
    pub status: SegmentStatus,
    pub confidence: Option<f32>, // None: greedy sherpa does not expose a score
}

// santhra-runtime::asr
pub struct Events { pub partial: Option<String>, pub finals: Vec<Segment> }

// santhra-transcript::caption
pub enum CaptionEvent { Partial(String), Final { id: u64, segment: Segment } }
pub struct CaptionLine {
    pub id: u64,
    pub text: String,
    pub start_ms: u64,
    pub end_ms: Option<u64>,
    pub status: SegmentStatus,
    pub confidence: Option<f32>,
}
pub struct CaptionSnapshot {
    pub partial: String,
    pub finals: Vec<CaptionLine>,
    pub partial_translation: Option<String>,
}
pub struct CaptionLine { /* ..., translated_text: Option<String>, translation_status: TranslationStatus */ }

// santhra-runtime::session
pub enum Message {
    Captions(CaptionSnapshot),
    Language { code: Option<String>, model_id: String, note: Option<String>, matches: u32 },
    Stopped { dropped: u64 },
    Failed(String),
}
```

Times are milliseconds from session start (from each sample in batch runs). The CLI keeps its
legacy `finals` array of strings and adds a `segments` array of the objects above; the
evaluator ignores the new key. Batch samples also carry `finalize_ms` (time in
`Transcriber::finish()`) and `dropped_chunks` (always 0 on the batch path); the `streaming`
evaluation stage turns these plus `first_partial_ms`/`partial_count` into
`reports/streaming.csv`.

### ASR boundary (current)

```rust
pub struct AsrOptions {
    pub chunk_ms: u32,          // from SessionOptions/Settings (default 100), not hardcoded
    pub threads: i32,
    pub provider: String,
    pub buffer_ms: u32,
    pub language: Option<String>,
}
impl Transcriber {
    pub fn new(model: &ModelFiles, opts: &AsrOptions) -> anyhow::Result<Self>;
    pub fn push(&mut self, samples: &[f32]) -> Events;
    pub fn finish(&mut self) -> Events;
}
```

### Design sketches (not compiled; implemented with their phase)

```rust
// Audio — implemented in Phase 4.1 (SAN-28); backends are modules, not crates
pub trait AudioBackend {
    fn capabilities(&self) -> AudioCapabilities;
    fn format(&self) -> AudioFormat;
    fn sources(&self) -> Vec<AudioSourceInfo>;
    fn open(&self, source: &AudioSource, stop: Arc<AtomicBool>) -> anyhow::Result<AudioStream>;
}
pub struct AudioCapabilities {
    pub platform: &'static str,
    pub default_sink: bool,
    pub sinks: bool,
    pub app_streams: bool,
    pub microphone: bool,
}
// AudioFormat::WIRE is 16 kHz mono f32. AudioStream is a bounded queue (64 chunks)
// plus a dropped-chunk counter; the source label is computed by the backend.
```

`santhra-runtime::translation` (compiled in Phase 2.1):

```rust
pub struct LanguagePair { pub source: String, pub target: String }
pub struct TranslationRequest { pub segment_id: i64, pub pair: LanguagePair, pub text: String }
pub struct TranslationResult {
    pub segment_id: i64, pub pair: LanguagePair, pub text: String,
    pub model_id: String, pub confidence: Option<f32>,
}
pub struct TranslationModelMetadata {
    pub id: String, pub pair: LanguagePair, pub size_bytes: u64,
    pub license: String, pub local_path: std::path::PathBuf,
}
pub enum TranslationLifecycle { Disabled, Loading, Ready, Failed }
pub enum TranslationError {
    Disabled, UnsupportedPair(LanguagePair), ModelNotFound(String),
    InvalidModel(String), Backend(String),
}
pub trait TranslationProvider {
    fn metadata(&self) -> &TranslationModelMetadata;
    fn supports(&self, pair: &LanguagePair) -> bool;
    fn translate(&mut self, request: &TranslationRequest)
        -> Result<TranslationResult, TranslationError>;
}
```

`TranslationStatus` lives in `santhra-transcript::domain`; the lifecycle enum above is only for
provider availability. The provider trait is the replacement seam required by decision 12.

Validated initial models (Phase 2.3, hashes verified after roundtrip download):

| ID | Pair | Hub repo | Licence | Bytes | SHA256 (`model.bin`) |
|---|---|---|---|---:|---|
| `opus-mt-en-id-ct2-int8` | en→id | `sankity/opus-mt-en-id-ct2-int8` | Apache-2.0 / CC BY 4.0 attribution | 74_261_035 | `2b9dc8ce6b00b40a9f1b08457fe0c8abe83b116eb88be5049d26242a41624a1b` |
| `opus-mt-id-en-ct2-int8` | id→en | `sankity/opus-mt-id-en-ct2-int8` | Apache-2.0 / CC BY 4.0 attribution | 74_261_035 | `0ccbb875f6544b2b17d76646902cf0e84915a0ecd7b3de0e115f63de19205c44` |

Both were converted from the `Helsinki-NLP/opus-mt-{en,id}` checkpoints with
`ct2-transformers-converter --quantization int8` (CTranslate2 4.9.1) and published with a model
card recording upstream provenance, conversion command, and checksums. The Helsinki-NLP cards
declare Apache-2.0 while OPUS-MT upstream describes CC BY 4.0; both are recorded and attribution
to the University of Helsinki is retained. Both ship `source.spm`/`target.spm` and
`shared_vocabulary.json`; quality and latency exceed the Phase 2.0 thresholds (chrF 87.9/87.4,
47/52 ms per sentence in the Rust converter validation). These descriptors map directly to
`TranslationModelMetadata`; the catalogue and downloader are implemented in 2.4.

### Model manager (Phase 2.4)

`santhra-models` now exposes `ModelCategory { Asr, Translation }`, `FileKind { Weights, Tokenizer,
Config }`, `for_category`, `verify_model`, and `uninstall_model`. `ModelEntry` carries its category,
optional `translation_source`/`translation_target`, and each `RemoteFile` declares its kind.
The catalogue has 9 ASR and 2 translation entries. `download_all` resumes from `.tmp/<file>.part`
with an HTTP `Range` request; a `200` response restarts from zero, and every completed file is
rechecked for size and SHA256. Cancellation keeps the `.part` file for a later resume.

CLI: `models list [--language] [--category asr|translation|all] [--json]` defaults to `asr`;
`models uninstall <id>` removes a downloaded model. Desktop Settings shows an ASR picker plus a
separate Translation model section with download/cancel/uninstall and licence/size/language info.

### Translation pipeline (Phase 2.5)

`SidecarProvider` implements `TranslationProvider` by spawning the `santhra-translate` binary and
exchanging one JSONL request/response per job. The sidecar alone links `ct2rs` with a pure-Rust
SentencePiece tokenizer; the main binary never loads CTranslate2, avoiding a C++ ABI clash with
ONNX Runtime (sherpa-onnx). `TranslationQueue` owns the provider in a worker thread behind a 16-slot
bounded channel; the ASR thread only calls `try_send`, so capture never blocks. The worker drains
every ready job on each wake-up, runs queued finals before any partial, and collapses a partial burst
to its newest token, so display-only previews can never delay or evict committed segments. Final
segments use the caption id. Partial previews use a monotonic token with 500 ms debounce, are
skipped while a final is pending or a preview is still in flight, and are capped at 20 words; they
can be disabled with `Settings.partial_translation_enabled`. Input that is mostly uppercase (typical for
sherpa-onnx output) is lowercased before inference; the displayed source is unchanged. The sidecar
splits long segments into 20-word chunks so CT2 does not degrade into repetition on unpunctuated ASR
output; chunk translations are joined into one result. Results are normalized (whitespace and
duplicate punctuation) and merged into `Captions` before each snapshot. A preview is tied to its
source text: when a final segment matches that source, the preview is committed immediately without
another inference; when it does not match, the final job is queued instead of showing a misleading
preview. Provider failures mark the line `Failed` and are logged without stopping ASR.
Translation is disabled unless a matching model and target language are configured and installed.

CLI: `live --translate --target-language <id>` prints translations under original captions.
Desktop stores translation data in `CaptionSnapshot`; bilingual rendering is implemented in 2.6.

Live sessions use caption-oriented endpointing: a segment ends after 0.8 s of trailing silence and is
force-finalized at 10 s, which keeps translation units short enough for a CPU Opus-MT model. The
values live in `Session::asr_options` and apply only when translation is enabled; the desktop gates
translation behind the experimental `Settings.experimental_translation` flag. `transcribe-batch` and
the evaluator keep the sherpa defaults (1.2 s / 20 s) and byte-identical `finals`.

### Bilingual rendering (Phase 2.6)

`Settings.caption_mode` is `Original | Translated | Both`, selected with a `SegmentedControl` in the
Recognition page. `captions_body` builds each line from a `CaptionContent` value; Original keeps the
existing appearance, Translated promotes the translated text (falling back to the original with a
Pending badge), and Both stacks a muted original above the primary translated line. A small
per-segment badge reports `Pending`, `Translated`, or `Failed`; partial translations follow the same
mode. Caption text elements use `shrink`/`min_w(0)`/`grow` so word wrapping stays inside the viewport,
and the translated line uses a slightly smaller font. The overlay shows the translation alone when
one is available and falls back to the source otherwise; it draws no badges. The
`captions-translated` headless scene seeds translated data for visual inspection. Caption mode is
UI-only and never affects ASR or the translation queue.

```rust
// santhra-transcript::domain
pub struct TranscriptSession {
    pub id: i64, pub title: String,
    pub created_at_ms: i64, pub updated_at_ms: i64, pub ended_at_ms: Option<i64>,
    pub source_language: Option<String>, pub target_language: Option<String>,
    pub model_id: String, pub source_id: String,
}
pub struct Speaker {
    pub id: i64, pub session_id: i64,
    pub label: String, pub display_name: Option<String>,
}
pub struct TranscriptSegment {
    pub id: i64, pub session_id: i64,
    pub source_text: String, pub translated_text: Option<String>,
    pub source_language: Option<String>, pub target_language: Option<String>,
    pub start_ms: u64, pub end_ms: Option<u64>, pub speaker_id: Option<i64>,
    pub status: SegmentStatus, pub confidence: Option<f32>,
    pub translation_status: TranslationStatus,
    pub updated_at_ms: i64, pub revision: u32,
}
// SegmentStatus is re-exported from santhra-transcript::caption — one definition in the workspace.
pub enum TranslationStatus { NotRequested, Pending, Completed, Failed }
pub enum TranscriptEvent {
    SessionStarted(TranscriptSession), SessionUpdated(TranscriptSession),
    SessionEnded { session_id: i64, ended_at_ms: i64 },
    SessionDeleted { session_id: i64 },
    SegmentAdded(TranscriptSegment), SegmentUpdated(TranscriptSegment),
    SegmentDeleted { session_id: i64, segment_id: i64 },
    SpeakerUpdated(Speaker),
}
```

Partials stay in memory; only finals are persisted. `TranscriptSegment::from_segment`
maps the Phase 0.5 ASR `Segment` without losing time, status or confidence.

### Storage (Phase 1.2)

```rust
// santhra-transcript::storage
pub fn db_path() -> PathBuf;                 // <data-root>/santhra.db
pub struct Storage { /* one writer thread + read-only connections */ }
impl Storage {
    pub fn open(path: &Path) -> Result<Self>;
    pub fn open_default() -> Result<Self>;
    pub fn create_session(&self, title: &str, model_id: &str, source_id: &str,
                          language: Option<String>) -> Result<TranscriptSession>;
    pub fn append_final(&self, session_id: i64, segment: &Segment) -> Result<i64>;
    pub fn end_session(&self, session_id: i64, ended_at_ms: i64) -> Result<()>;
    pub fn rename_session(&self, session_id: i64, title: &str) -> Result<()>;
    pub fn delete_session(&self, session_id: i64) -> Result<()>;
    pub fn update_segment_text(&self, segment_id: i64, text: &str) -> Result<()>;
    pub fn set_session_notes(&self, session_id: i64, notes: &str) -> Result<()>;
    pub fn add_bookmark(&self, session_id: i64, segment_id: i64) -> Result<()>;
    pub fn remove_bookmark(&self, session_id: i64, segment_id: i64) -> Result<()>;
    pub fn bookmarks(&self, session_id: i64) -> Result<Vec<Bookmark>>;
    pub fn recover_interrupted(&self) -> Result<usize>;
    pub fn backup_to(&self, path: &Path) -> Result<()>;   // VACUUM INTO
    pub fn session(&self, id: i64) -> Result<Option<TranscriptSession>>;
    pub fn sessions(&self, limit: u32) -> Result<Vec<TranscriptSession>>;
    pub fn find_sessions(&self, query: &SessionQuery) -> Result<Vec<TranscriptSession>>;
    pub fn segments(&self, session_id: i64) -> Result<Vec<TranscriptSegment>>;
}

pub struct SessionQuery {           // Default = all sessions, limit 200
    pub search: Option<String>,    // titles + transcript text
    pub language: Option<String>,
    pub from_ms: Option<i64>,      // inclusive, over updated_at_ms
    pub to_ms: Option<i64>,        // exclusive
    pub limit: u32,
}
```

DB at `~/.local/share/santhra/santhra.db` (or `XDG_DATA_HOME`), mode `0600`, WAL, schema v3
(`sessions` with `notes`, `transcript_segments`, `speakers`, `transcript_fts` + triggers,
`bookmarks`). v2 added an FTS5 external-content table tokenized with `trigram` (Latin and CJK
substrings); terms under three characters fall back to `LIKE`, and titles always use `LIKE`.
v3 added `sessions.notes` and the unique `(session_id, segment_id)` bookmark table. Older
databases upgrade in order and rebuild the index on open. Editing a segment updates only
`source_text`, bumps `revision` and `updated_at_ms`, and leaves timing/status untouched; the v2
update trigger keeps FTS in sync. `santhra-runtime::session` creates a session after the model
loads and appends only finals that `santhra-transcript::caption` accepted; `CLI live --no-save`
opts out. `transcribe`/
`transcribe-batch` never touch the DB.

### History UI (Phase 1.3)

`apps/desktop/src/history_view.rs` owns `HistoryState` and both views. The session list is capped
at 200 rows (eager); opening a session loads its segments and renders them with
`El::virtual_rows` inside a `.scroll()` viewport, so long transcripts only build visible rows.
Search, time-range (all / 24 h / 7 d / 30 d) and language filters set `dirty`; `poll_main` runs
`find_sessions` on the next frame and views stay read-only. Rename is inline; Delete uses a
`Dialog` confirmation. The desktop lazily opens its own `Storage` handle in `Shared::history_db`
for reads and these two writes (the ASR thread keeps its own handle).

### Export (Phase 1.4)

```rust
// santhra-transcript::export
pub enum ExportFormat { Txt, Markdown, Json, Srt, Vtt }
impl ExportFormat {
    pub fn parse(value: &str) -> Option<Self>;
    pub fn extension(self) -> &'static str;
}
pub fn render(
    format: ExportFormat,
    session: &TranscriptSession,
    segments: &[TranscriptSegment],
) -> String;
```

Pure rendering, no I/O. TXT/Markdown include `[mm:ss]` per segment; JSON is pretty-printed from
`serde::Serialize` on the domain types (all session and segment fields, enum statuses as
snake_case strings). SRT uses `HH:MM:SS,mmm` with 1-based indices; WebVTT starts with `WEBVTT`
and uses `HH:MM:SS.mmm` without indices. A missing `end_ms` falls back to the next segment's
`start_ms`, then to `start_ms + 1 ms`, so both subtitles formats always have `end > start`.

CLI: `history list [--limit n] [--json]` and `export --session id --format fmt --out path`.
Desktop: a `Select` picks the format, `Tx::save_file` writes through the native Save dialog
(Rune feature `native-file-dialog`, transitive `rfd`, XDG portal on Linux), `Tx::copy` backs
Copy all and the per-segment copy icon. The `caption` and `domain` modules of `santhra-transcript` gained `serde` derives;
the evaluator's `transcribe-batch` path is unchanged.

### Editing and bookmarks (Phase 1.5)

The opened transcript keeps `editing: Option<(i64, TextEdit)>`, `selected: HashSet<i64>` and
`bookmarks: HashSet<i64>` in `HistoryState`. Inline editing changes only `source_text`; Save
updates the local row and revision and re-runs `apply_filter`, so an active search can drop a row
whose new text no longer matches. Every virtual-row handler carries the segment **id**, not its
index, and looks the row up by id. Star toggles a persisted bookmark; **Bookmarks only** adds a
second filter on top of the search filter. Checkboxes select visible rows for bulk Copy and
Bookmark; Export still renders the entire transcript. Session notes are edited in a `Dialog` with
`TextArea` and are serialised into JSON export by the existing `serde` derive.

## 6. Known coupling and gaps

| Coupling | Impact | Disposition |
|---|---|---|
| `santhra-runtime::audio` has Linux (PipeWire), Windows (WASAPI) and Android (AudioPlaybackCapture adapter) backends | macOS compiles against the `unsupported` backend; Android capture, captions and translation are verified on a physical device (Tecno Camon 40 Pro 5G), opt-out sources remain platform-silent by design | Phase 4–6 (SAN-21, SAN-11 capture) |
| Windows backend captures an output device, not per-app streams | `App` targets resolve to the default sink | accepted; WASAPI classic has no per-app loopback |
| Windows endpoint ids are machine-specific | a settings file copied from another PC points at a missing device → clear startup error | accepted |
| `settings.rs` → `rune::Color`, `rune_kit::Hsv`, `santhra_runtime::Target`, `santhra_runtime::SessionOptions` | settings not reusable by CLI/Android | phase 5+, see Decisions |
| Legacy `Language` (4) beside `SpeechLanguage` (10) in the catalog | registry refactor for categories/translation | Phase 2/3 |
| `chunk_ms` now flows from `SessionOptions`/`Settings` | presets set it together with `buffer_ms` and `threads` | done in 3.3 |
| `santhra-runtime::session` writes through `santhra-transcript::storage` | live sessions write to SQLite on every final | accepted in 1.2 |
| No DB path setting | DB location follows `data_root()`; CLI can only opt out with `live --no-save` | phase 5+ |
| Desktop opens a second `Storage` handle | two writer connections in one process; WAL + `busy_timeout` cover normal use | share one `Arc<Storage>` if contention appears |
| Downloads resume from `.part` | server ignoring `Range` restarts cleanly; hash is always rechecked | accepted in 2.4 |
| Save dialog needs Rune `native-file-dialog` | transitive `rfd` and an XDG portal FileChooser on Linux | accepted in 1.4 |
| Translation uses a sidecar binary | packaging must ship `santhra-translate` beside the main app | accepted in 2.5 fix |

Still missing: punctuation and speaker diarization. Translation is implemented but experimental.
Live mid-session model switching is deferred. Mac/Windows/Android audio is Phase 4–6.

`list_sources()` still blocks up to 2 s
for CLI/session callers (the desktop enumerates off the UI thread). The overlay is a
`rune::Overlay` (layer-shell on Wayland).
`models list` defaults to `--category asr`, so translation checkpoints cannot break the evaluator.

## 7. Decisions

Historic crate names below refer to modules of the three consolidated crates since 2026-11-29:
`caption`, `domain`, `export`, `storage` live in `santhra-transcript`; `audio`, `asr`, `session`
live in `santhra-runtime`; `catalog`, `download` live in `santhra-models`.

1. **Modular core, platform adapters, pluggable engines (Phase 0).** Adopt the target layering,
   but no rewrite and no new crate in Phase 0. Modules are preferred to new crates: the nine
   Phase-0/1 crates were consolidated into three on 2026-11-29. Translation arrives as a module
   in Phase 2, additional audio backends as modules in Phase 4–6. Interface sketches above are
   design notes, not compiled code.
2. **Provider boundaries (Phase 0).** The current concrete types are the boundary: ASR =
   `santhra-runtime::asr`, audio = `santhra-runtime::audio`. Add `TranslationProvider`, `AudioBackend`, and
   transcript traits only with their phases and first consumer. No single-implementation traits:
   `AudioBackend` landed in 4.1 with the PipeWire backend, an `unsupported` platform backend and
   a test-only fake stream.
3. **Settings stay in `santhra-desktop` (Phase 0).** Extraction requires: colours handled as
   plain hex outside the UI (already persisted as hex), `SessionOptions` moved to
   `santhra-runtime`, and a real second reader of the config file.
4. **`rune::Overlay` is the overlay backend (Phase 5.2, decided Phase 0).** One overlay is
   created hidden at startup by the main app and shown/hidden by the toggle, so it shares the
   app's event loop, fonts and wakers. On Wayland layer-shell it gets placement, stacking and
   click-through; elsewhere `OverlayCapabilities` reports what degraded and the Settings card
   shows it. Layer-shell surfaces cannot be dragged natively, so the overlay is a full-display
   surface with input regions and the caption block is positioned, dragged and grip-resized
   inside it (`overlay_pos`, `overlay_height`); anchor presets remain the quick path. This keeps
   pointer deltas exact because the surface never moves. `OverlayHandle::resize` is the live
   surface-size path where an overlay is not full-screen.
5. **CI is Linux-only until the audio abstraction exists (Phase 0).** `santhra-runtime` depends on
   platform audio libraries, so platform jobs arrive with the adapters. Linux CI installs
   `libpipewire-0.3-dev`, `libspa-0.2-dev`, `libclang-dev`, `libxkbcommon-dev`, `pkg-config`.
   Since SAN-12 the `windows` job covers `santhra-runtime` only (`clippy` + `test`);
   desktop/CLI on Windows are still unverified.
6. **Timing source (Phase 0.5).** Use sherpa token timestamps when present: Zipformer and
   Nemotron emit non-empty `timestamps`; `start_time` is always `0` and `is_final` stays false,
   so neither is used. Paraformer online and the installed Whisper export have empty timestamps
   (the latter warns that the decoder lacks cross-attention outputs), so those models fall back
   to a sample-count clock (16 kHz → 1 ms per 16 samples). The clock keeps a session offset
   across endpoint resets; `reset()` restarts it for per-sample batch runs. Confidence stays
   `None`.
7. **Transcript domain (Phase 1.1).** Put persisted types in `santhra-transcript::domain` and
   reuse `SegmentStatus` from `santhra-transcript::caption` rather than duplicating it. IDs are `i64` because
   the only store is a local SQLite database; add an external id only if sync appears. Epoch
   times are `i64` milliseconds; segment offsets stay `u64` milliseconds from session start.
   `serde` derives wait for JSON export (1.4); `updated_at_ms` and `revision` are in the domain
   now so the 1.2 schema does not need a later migration.
8. **Storage (Phase 1.2).** `rusqlite` with `bundled` avoids system SQLite differences and a new
   CI package; `fallible_uint` keeps `u64` timestamps checked. One dedicated writer thread owns
   the connection; reads open short-lived read-only connections. WAL + `synchronous=NORMAL`,
   schema migrations via `PRAGMA user_version`, backups via `VACUUM INTO`, DB mode `0600`.
   Only final segments accepted by `santhra-transcript::caption` are written; a DB error is logged but never
   stops captioning. Interrupted sessions are closed on the next session start, not deleted.
9. **History search (Phase 1.3).** FTS5 uses `trigram` because bundled `unicode61` does not
   tokenize CJK; queries under three characters use `LIKE` with escaped wildcards. Search filters
   the session list; opening a session from a search shows only matching segments until the user
   asks for all of them. Session times are relative (`SystemTime` only), so no date crate is
   needed. The desktop accepts a second writer connection rather than refactoring `santhra-runtime::session`;
   revisit only if SQLite ever reports contention.
10. **Export (Phase 1.4).** Rendering lives in `santhra-transcript::export` because both CLI and desktop
    consume it. `serde` derives stay on the domain types instead of a parallel DTO, so later edits
    do not need a second field list. The native Save dialog is worth one transitive dependency
    (`rfd`) and an XDG portal requirement; the previous Rune default cannot show file dialogs at
    all. No translated-text column is added: JSON already carries one if Phase 2 fills it.
    Code added in this phase has no comments.
11. **Editing (Phase 1.5).** Users edit text only: timing, status and confidence are ASR output and
    stay immutable, matching the roadmap's "preserve original timestamps". `revision` is the only
    audit trail; full undo/diff is deferred until there is a real request. Selection means a set
    of segment ids with bulk actions, not Rune's native text selection, because a view cannot read
    the selected text. Bookmarks and notes live in SQLite (v3) so they survive restarts. Code
    added in this phase has no comments.
12. **Translation runtime (Phase 2.0).** Production translation uses CTranslate2 (`ct2rs`, MIT)
    behind a mandatory `TranslationProvider` trait in `santhra-runtime`, so ONNX Runtime can be
    added later without touching the pipeline. A 30-pair EN↔ID CPU benchmark (beam 1, 4 threads)
    measured 66/70 ms per sentence for CTranslate2 int8 versus 507/565 ms for ONNX Runtime q8,
    with comparable chrF (87.9/87.4 versus 85.6/89.8); models are 74 MB versus 103 MB. Models
    must be Opus-MT CT2 converted from Helsinki-NLP checkpoints and self-published on the Santhra
    HF account; NLLB is CC BY-NC 4.0 and is rejected for GPL-3.0-or-later. The benchmark was directional (Python bindings, hand-curated fixture)
    and its harness was temporary, not a dependency. Translation is a module, not a new crate.
    Rust integration was verified separately in a scratch crate: `ct2rs 0.11.3` compiled and
    translated a sample with its SentencePiece tokenizer (`sentencepiece 0.14`, Apache-2.0) in a
    ~5 min cold build with no extra system packages; no dependency entered the workspace.
13. **Audio source lifecycle (Phase 4.2).** Disconnect is detected from the PipeWire registry
    (`global_remove` of the target node), not from a data watchdog: a removed node leaves the
    capture stream `Paused`, and silence is legal, so "no buffers for N seconds" is not a
    disconnect. `StreamState::Error` is the secondary signal. The target node is resolved once
    before connecting, so a missing source fails immediately instead of waiting for the 5 s
    handshake. Mid-session recovery: an app stream falls back once to the default sink and the
    transcript continues; a named sink is reopened twice (0.5 s / 1 s backoff) and then the
    session reports `Failed` with the last error. `Message::Fallback` carries the mid-session
    fallback, while `Session::fell_back()` remains about start-time resolution. Each reopen gets
    a fresh capture queue and drop counter.
14. **Audio enumeration and capabilities (Phase 4.2).** `pactl` is a declared runtime dependency
    (`libpulse` on Arch, `pulseaudio-utils` on Debian, Flatpak `--socket=pulseaudio`): a missing
    or failing `pactl` hides app streams but keeps sinks, and the reason is surfaced through
    `AudioBackend::notices()` instead of an unexplained empty list. `capabilities()` describes
    what the backend supports; `notices()` describes what is broken right now. Desktop
    enumeration runs off the UI thread (`refresh_sources`, guarded by `sources_loading`) and
    keeps the previous list while refreshing; it refreshes whenever the Recognition page or
    model check is opened. `spawn()` only enumerates for `Target::App`, so Start no longer waits
    up to 2 s for default/sink targets. Probe result: a paused `pw-play` stream stays listed in
    `pactl -f json list sink-inputs`, so the picker shows paused app streams too.
15. **Windows WASAPI loopback (Phase 4.3).** The Windows backend asks the shared-mode engine
    for 16 kHz mono f32 with `LOOPBACK | AUTOCONVERTPCM | SRC_DEFAULT_QUALITY`; when a driver
    rejects that, it takes the mix format and resamples in `audio/convert.rs` (linear
    interpolation with phase carried across packets). Capture polls
    `GetNextPacketSize`/`GetBuffer` every 10 ms instead of using an event handle, because
    event-driven loopback is not available on every supported Windows version. Device loss is
    detected with `GetState()` once per second (or ~1 s of consecutive packet failures), and
    the backend then closes the stream: recovery belongs to `session` (SAN-16), so there is no
    double retry. WASAPI classic has no per-app loopback, so `App` targets resolve to the
    default output device; endpoint ids are machine-specific and a missing one fails at open.
    `capabilities()` reports `app_streams: false` and `microphone: false`.
16. **Android playback capture (Phase 4.5).** `AudioPlaybackCapture` is a Java framework API
    (`AudioRecord` + `AudioPlaybackCaptureConfiguration`), not NDK, so `audio/android.rs`
    implements `AudioBackend` as a JNI client of the Android host shell: the host owns
    `RECORD_AUDIO`, the `MediaProjection` consent prompt, the `mediaProjection` foreground
    service and the `AudioRecord`; Rust owns the blocking read loop, i16 downmix/resample via
    `audio/convert.rs`, the bounded queue and `dropped`. The host contract is
    `com.sankity.santhra.audio.SystemAudio` with `acquire()`, `sampleRate()`, `channelCount()`
    and `release()`. `sources()` exposes one `Target::Default` ("System playback") because
    playback capture has no device or per-app selection. `ndk_context` was never initialized by
    Rune and `FindClass` from a Rust thread uses the system loader, so the shell calls
    `audio::init_host` from `MainActivity.initCore`; the runtime caches the Activity
    `ClassLoader` and resolves the host class through `LoaderContext::Loader` on the capture
    thread. `probe_host()` exercises the same path in the 6.1 self-test. Platform limits are
    inherent: only `USAGE_MEDIA`/`GAME`/`UNKNOWN`, source apps may opt out
    (`ALLOW_CAPTURE_BY_NONE`), DRM/protected content may be excluded, capture needs the same
    user profile, and the projection can be stopped by the user or system at any time
    (`onStop` → `release()`; `AudioRecord.read` then fails and the stream closes for session
    recovery). Battery measurement and device-level capture tests wait for Phase 6.2.
17. **Desktop system integration (Phase 5.1).** The main window is an `App` wrapped by
    `WindowSpec::from_app`, because tray, `keep_running`, close interception and global
    shortcuts are `App`-level hooks. Close hides the window and defers the close only while a
    tray exists; without one it quits, so the app can never be left running invisibly. The tray
    icon is drawn in code (no binary asset) and tray failures are logged, never fatal. Launch at
    login uses `rune::login_item` (XDG autostart on Linux) instead of a hand-written
    `.desktop` file, and the old `start_on_launch` setting is reused but relabelled: it opens
    the app, it does not start listening. Global chords are registered at startup from the
    saved setting; changing the chord applies after restart, which avoids opening a
    GlobalShortcuts portal session from the event thread. Registration conflicts are drained
    from `AppHandle::take_shortcut_errors` and shown in the status line. The portal only accepts
    shortcuts from apps it can identify, so the shipped `com.sankity.santhra.desktop` must be installed and
    its `Exec=` name must resolve on `PATH`; otherwise `set_app_id` registration fails, the
    portal answers `NotAllowed`, and no approval dialog ever opens (the app id check happens
    before the compositor is called). Notifications go through `rune-notify` on a background
    thread (first Linux post can take ~2.5 s), are deduplicated by event id, and are skipped
    while the window is focused.
18. **Android host and core API (Phase 6.1).** The app is Rust and Rune: one `App` in
    `apps/android`; Kotlin is only the host Rune requires (`MainActivity : RuneActivity`) plus
    the `SystemAudio` capture contract. No Compose or Kotlin UI. Core is called in-process as
    the same three crates, so there is no UniFFI layer and no Kotlin binding to maintain; JNI is
    limited to `MainActivity.initCore(filesDir, cacheDir)` and the audio host. Storage moves to
    `filesDir/santhra` through `santhra_models::set_data_root` (first call wins), which also
    redirects `santhra_transcript::db_path`; no desktop path is touched. `initCore` runs before
    `super.onCreate`: `RuneView`'s constructor starts the Rust `init`, which already reads the
    data root for the first view. The engine test runs on `rune::Latest`, so downloads and
    sherpa work never block the UI thread.
    The APK is built without Gradle (`scripts/android.sh`: cargo, `kotlinc`, `d8`, `aapt2`,
    `zipalign`, `apksigner`), compiling Rune's Kotlin host from the pinned cargo checkout.
    `aapt2 merge` never runs, so debug builds pass `--debug-mode` explicitly; debug cdylibs are
    copy-stripped (700 MB → 150 MB) and the unstripped binary stays in `target/` for
    symbolication. Kotlin 2.5 output crashes `d8` 9.2, so the script's documented toolchain is
    `kotlinc` 2.4. All `jniLibs/<abi>/*.so` from `sherpa-onnx-sys` (c-api, cxx-api, jni,
    onnxruntime) ship inside `lib/<abi>/` and must be 16 KB aligned. On the emulator use
    `-gpu host`: `swiftshader_indirect` creates the wgpu Vulkan instances but never presents a
    frame (black window, input ANR), and live rotation corrupts the surface under gfxstream
    while a fresh launch lays out landscape correctly.
19. **Android features (Phase 6.2).** Capture preparation is async and consent-gated, so the
    Start button only calls `SystemAudio.prepareCapture(activity)`; Kotlin runs
    `RECORD_AUDIO` permission, then the consent intent — pinned to the entire display via
    `MediaProjectionConfig.createConfigForDefaultDisplay()` on API 34+ (the default intent
    shows a single-app selector, which would scope the projection wrongly for system
    playback). `CaptureService` (foreground service, type `mediaProjection`) starts
    foreground first and only then calls `getMediaProjection()`, as Android 14 requires,
    builds the playback-capture `AudioRecord` (media/game/unknown usages), and reports
    `RECORDING` back through the `nativeCaptureState` JNI callback; Rust starts `Session`
    only then, and `capture_loop`'s `acquire()` returns the ready record. Denial paths land
    in the UI as a message, never a crash; a projection stopped by the system surfaces as
    `Message::Failed` through the normal capture error path. Translation runs in-process:
    the desktop sidecar binary cannot exec on Android, so `translation/ct2.rs` links
    CTranslate2 statically via ct2rs (`ruy` backend, same CT2-int8 models, same
    chunking/tokenizer as `apps/translate`) and `build_translation()` picks it on Android
    only. Building it needs two accommodations in `scripts/android.sh`: an NDK toolchain
    wrapper that presets `ANDROID_ABI` (the stock toolchain defaults to `armeabi-v7a`,
    which breaks CT2's ISA detection) and a force-included header no-oping
    `pthread_setaffinity_np` (bionic gained it in API 36; affinity is a perf hint).
    Compilers are pinned to the API 26 wrappers so native deps cannot pick up symbols
    newer than minSdk, and the APK ships the NDK `libc++_shared.so` CT2 needs (the
    `-static-libstdc++` link-arg did not drop the DT_NEEDED). Settings are an Android-local
    TOML subset under the data root; history and export reuse `santhra-transcript`
    unchanged, with exports written to `filesDir/santhra/exports/`. Emulator verification
    covers consent, the foreground service and a silent stream plus an in-process CT2
    translation. Device verification (Tecno Camon 40 Pro 5G, Android 16) caught two things
    the emulator masked: the `AudioRecord` must be explicitly started with
    `startRecording()` (the emulator's audio stack tolerated reads without it; real
    hardware returns ERROR_INVALID_OPERATION), and playback capture stops delivering
    frames while nothing plays, so VAD endpointing waits for the next sound. Live
    translations are now also persisted (`Storage::set_segment_translation`); previously
    they were display-only on every platform.


20. **Android performance budget (Phase 6.3).** Measured on a Tecno Camon 40 Pro 5G
    (Android 16, arm64-v8a, 8 GB) with `scripts/android-perf.sh`, which samples
    `/proc/<pid>/stat` CPU ticks per thread and `status` VmRSS once per second, thermal
    HAL and battery counter alongside, and reads PSS at the end. `dumpsys cpuinfo` is not
    used (its window covers roughly five minutes, so the numbers are stale), and neither is
    `uiautomator` polling inside the measurement loop.
    The capture path had a unit bug: `READ_SAMPLES = 1600` assumed 16 kHz mono, but
    playback capture records at 48 kHz stereo, so every `AudioRecord.read` returned
    16.7 ms and the shell pushed 60 blocks/s through a fresh byte vector and f32 vector per
    block. Reading 100 ms of interleaved device frames (`rate/10 × channels`), converting
    i16 to f32 mono in a reused buffer and calling `Converter::push_mono` directly cut the
    capture thread from 22.8% to 9.7% CPU and ASR from 23.5% to 10.4%. `threads` moved from
    2 to 1: a desktop `transcribe-batch` sweep over 23.3 s of audio gives RTF
    0.108–0.116 / 0.102–0.123 / 0.131–0.142 for 1 / 2 / 4 threads, so two threads buy
    nothing and four cost more.
    Budget for ASR only (translation is experimental and off by default, so it is not
    covered here): PSS ≤ 350 MB; CPU sustained ≤ 150% of one core; battery ≤ 10%/h while
    transcribing speech and ≤ 5%/h in silence; battery temperature ≤ 40 °C after 30
    minutes.

    | scenario | CPU | PSS | battery |
    |---|---|---|---|
    | idle | 0–3% | 199 MB | — |
    | silence, screen on, 90 s | 43% (was 70%) | 206 MB | — |
    | speech, screen on, 90 s | 24% (was 54%) | 259 MB | — |
    | speech, 15 min soak | 24% median, 35% max | 291 MB | 209 mAh/h = 4.0%/h |
    | silence, screen off, 5 min | 24% | 224 MB | — |

    All measured values are inside the budget. The soak was cut from 30 to 15 minutes
    because the device was needed elsewhere; the battery temperature stayed flat
    (31.9 °C → 31.5 °C, max 32.2 °C, CPU 43.3 °C, skin 34.1 °C), so the 40 °C limit has
    margin. A 20 s Perfetto trace of speech attributes 11.4% of wall time to the ASR thread
    and 11.2% to capture; capture wakes about 112 times per second for about 1 ms, which is
    the audio HAL period and is not coalescible by the app because it already reads 100 ms
    blocks. Lifecycle: the foreground service owns capture, so it survives the screen
    being off (5 minutes, process and service alive, PSS 224 MB), while swiping the task
    from recents stops it and the next launch starts from Idle with no stale session.
21. **Android packaging, signing, versioning (Phase 6.4).** Still no Gradle: upstream Rune
    builds its Android host without Gradle (`scripts/android-run.sh`), and the acceptance
    criteria (reproducible signed APK, version policy, install/upgrade test) need nothing
    AGP does. An App Bundle is the only strong reason for Gradle — `bundletool` consumes
    module zips that AGP produces — so Play submission stays a separate future task that
    reuses the same version source and signing env. Distribution for now is GitHub
    Releases + Obtainium (per-ABI APK + SHA-256, tag `vX.Y.Z`); F-Droid is deferred
    because it builds from source while sherpa-onnx ships prebuilt and CTranslate2 is
    built locally via CMake/NDK.
    Versioning has one source: `[workspace.package] version`, shared with desktop.
    `versionName` is that version verbatim (shown as `vX.Y.Z` in desktop About and in
    Android Settings → Diagnostics); `versionCode = major*1_000_000 + minor*1_000 +
    patch` is computed by `scripts/android.sh` and injected via `aapt2 link
    --version-code/--version-name`; the manifest carries no version fields. Release
    signing uses a keystore outside the repo (`~/.config/santhra/android-release.jks`)
    with credentials from env (`SANTHRA_KEYSTORE*`), never command-line args; `--release`
    fails without them and never falls back to the debug key. Debug builds keep the
    auto-generated `target/android/debug.keystore`. Every build ends with
    `apksigner verify` (v2+v3 at minSdk 26, v4 off) and `zipalign -c -P 16 4`.
    Packaging hardening: adaptive vector icon (no PNGs; minSdk 26), `allowBackup=false`
    (transcript DB must not enter cloud backup), `extractNativeLibs=false` with `.so`
    entries stored uncompressed, targetSdk 36 (Play requires API 36 since 2026-08-31;
    the Tecno test device is Android 16, and predictive back / edge-to-edge are already
    handled by the Rune host). Switching the signing key once costs an uninstall; there
    is no released install yet.
    Reproducibility is pinned, not emergent: Rust 1.99.1 (`rust-toolchain.toml`),
    build-tools 37.0.0, platform `android-36`, NDK 30.0.14904198, kotlinc 2.4.21,
    JDK 27.0.1.1; `--release` fails on mismatch (overrides `SANTHRA_BUILD_TOOLS`,
    `SANTHRA_PLATFORM`, `SANTHRA_ANDROID_NDK`, `SANTHRA_SKIP_PIN_CHECK=1`).
    `SOURCE_DATE_EPOCH` defaults to the commit time; the Python packer rewrites every
    zip entry with that timestamp, fixed permissions and sorted order (`.so` stored,
    others deflated at level 9); Rust gets `--remap-path-prefix` for `$ROOT`/`$HOME`
    and C/C++ get `-ffile-prefix-map` + `-Wdate-time`. Each build records
    `target/android/<abi>/build-info.txt` (commit, versions, toolchain, SHA-256 of
    `classes.dex`, each `.so`, and both APK stages). Verified: two releases from the
    same commit/machine produce identical SHA-256 for the aligned-unsigned and the
    signed APK. Cross-machine byte-identity is not claimed.
22. **Rune update afd6ec0 → 89c91cd (2026-12-11, before UI/UX work).** 704 upstream commits
    (2026-12-10 → 2026-12-11), mostly perf/refactor churn including the motion fix for
    `live_w_frac`/`live_h_frac` on exiting elements. No public API break for our usage:
    `cargo check/clippy -D warnings/test --all` pass unchanged on desktop and Android.
    The vendored patch set shrinks from nine to five, mirroring upstream: accesskit
    patches were dropped (the vendored crates were renamed `rune-accesskit-*`), while
    wgpu-hal/naga/winit/sctk-adwaita/parley_engine stay patched at wgpu 30.0.1.
    `symphonia` leaves the lockfile with upstream's media changes; our audio path
    (sherpa-onnx, cpal/PipeWire, Android AudioRecord) is unaffected. Toolchain pins from
    ADR 21 are unchanged (upstream still on Rust 1.99.1). The Android release APK was
    rebuilt on the new rev and two-build reproducibility re-verified (new baseline:
    aligned-unsigned `d16253ab…`, signed `0c8a99be…`); on-device install smoke was
    pending at execution because no device was connected. Order matters: UI/UX
    improvement (SAN-55) is built on this API, not the previous one.
