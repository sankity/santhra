# Architecture

Status: current implementation + target direction (Phase 0 baseline). User-facing documentation
is in `README.md`. This is the only developer document.

## 1. Current structure

| Crate | LOC | Owns / public API | Consumers | Depends on | Tests |
|---|---:|---|---|---|---:|
| `santhra-models` | 744 | Catalog, language metadata, data-dir resolution, SHA256/size verification: `catalog`, `entry`, `ModelKind`, `SpeechLanguage`, `matches_language_id`, `default_for_id`, `data_root`, `models_root`, `model_dir`, `verify_file`, `resolve` | `speech-sherpa`, `santhra-download`, `santhra-storage`, CLI, desktop | `anyhow`, `sha2` | 7 |
| `speech-sherpa` | 712 | sherpa-onnx loading, streaming/offline ASR: `ModelFiles`, `AsrOptions`, `Transcriber`, `Events`, `transcribe` | `app-core`, CLI, desktop | `sherpa-onnx`, `santhra-models`, `caption-core` | 7 |
| `audio-linux` | 498 | PipeWire capture, sink/app enumeration, mono downmix: `Target`, `Capture`, `spawn`, `list_targets`, `resolve_target`, `to_mono` | `app-core`, CLI, desktop | `pipewire`, `serde_json` | 8 |
| `caption-core` | 269 | Partial + last-N timed finals: `Captions`, `CaptionSnapshot`, `CaptionLine`, `CaptionEvent`, `Segment`, `SegmentStatus` | `app-core`, CLI, desktop, `speech-sherpa`, `transcript-core`, `transcript-export` | `serde` | 9 |
| `transcript-core` | 163 | Persistable transcript domain: `TranscriptSession`, `TranscriptSegment`, `Bookmark`, `Speaker`, `TranslationStatus`, `TranscriptEvent`, re-exports `Segment` | `santhra-storage`, `transcript-export` | `caption-core`, `serde` | 4 |
| `santhra-storage` | 1179 | SQLite persistence: `Storage`, `db_path`, session CRUD, `append_final`, `find_sessions` (FTS5), segment edit, notes, bookmarks, `recover_interrupted`, `backup_to` | `app-core`, desktop, CLI | `rusqlite` (bundled), `transcript-core`, `santhra-models` | 18 |
| `transcript-export` | 271 | Offline rendering: `ExportFormat`, `render` (TXT, Markdown, JSON, SRT, WebVTT) | CLI, desktop | `transcript-core`, `serde`, `serde_json` | 7 |
| `app-core` | 264 | Capture + ASR threads, session lifecycle, messages, transcript writes: `Session`, `SessionOptions`, `Message` | CLI, desktop | `audio-linux`, `caption-core`, `speech-sherpa`, `santhra-storage` | 2 |
| `santhra-download` | 151 | Downloads with progress/cancel: `download_all`, `Progress` | CLI, desktop | `santhra-models`, `ureq`, `sha2` | 2 |
| `santhra-cli` | 716 | `live` (with `--no-save`), `transcribe`, `transcribe-batch`, `models *`, `history list`, `export` | end users | all core crates, `clap`, `serde_json` | via scripts |
| `santhra-desktop` | 3192 | Rune UI, settings, overlay, pickers, history/search, export/copy, edit/bookmark/selection/notes | end users | all core crates, `rune` (`native-file-dialog`), `rune-kit`, `toml` | 16 |

Live path:

```text
target (default sink monitor, named sink monitor, or one app stream by object.serial)
  -> audio-linux capture thread: F32LE/16 kHz/mono negotiated by the graph
  -> bounded channel (64 x 100 ms)          drop + count on overflow
  -> app-core ASR thread: speech-sherpa OnlineRecognizer (greedy, endpointing on)
  -> caption-core: partial + last N finals
  -> santhra-storage: one session row + one row per accepted final
  -> CaptionSnapshot messages (GUI) or printed text (CLI)
```

Capture never blocks on inference; inference is only on the consumer side of the bounded
queue. The GUI polls `app-core::Session`, so the event loop runs neither capture nor inference.
Streaming models are transducers; Nemotron takes a per-stream `language` option which
`speech-sherpa` applies on every stream creation.

## 2. Dependency graph

```text
santhra-desktop ──> app-core ──> audio-linux (pipewire)
       │              │            caption-core
       │              ├──────────> speech-sherpa ──> santhra-models
       │              │                  │
       │              ├──────────> santhra-storage ──> transcript-core ──> caption-core
       │              │                             └──> santhra-models, rusqlite (bundled)
       │              │
       ├──> caption-core                  └──> sherpa-onnx 2.0.3
       ├──> speech-sherpa                       (sherpa-onnx-sys downloads prebuilt libs)
       ├──> santhra-models
       ├──> santhra-download ──> santhra-models, ureq
       └──> rune + rune-kit (git rev 4918969)

santhra-cli ──> app-core, audio-linux, caption-core, speech-sherpa,
                santhra-models, santhra-download, sherpa-onnx, clap
```

Platform-specific dependencies:

| Dependency | Scope | Notes |
|---|---|---|
| `pipewire` / `pipewire-sys` | Linux only | bindgen at build time |
| `pactl` | Linux runtime | app enumeration; missing binary → silently empty list |
| `rune`, `rune-kit` | desktop only | git rev `4918969`; desktop links `-lxkbcommon` |
| `sherpa-onnx-sys` | all ASR consumers | downloads native libs into `target/sherpa-onnx-prebuilt` |
| `ureq` | `santhra-download` | HTTPS model downloads |

## 3. Target architecture

Layers: presentation (desktop, CLI, Android), application core (session/orchestration/events),
audio, speech, translation, transcript, platform adapters. Core crates must not depend on
desktop UI; platform code stays isolated; translation must not block ASR; capture must not
block on inference.

Workspace additions, in phase order:

| Crate | Phase | Trigger |
|---|---|---|
| `transcript-core`, `santhra-storage` | 1 | transcript domain + SQLite persistence |
| `translation-core` | 2 | translation provider + queue |
| `audio-core`, `audio-windows`, `audio-macos`, `audio-android` | 4–6 | second audio backend |
| `santhra-export` | 1+ | only if export outgrows `transcript-core` |
| `santhra-settings` | 5+ | see Decisions |

Not created: `santhra-core` (collides with `app-core`), `speech-language-id` (sherpa-onnx
already ships LID), or any crate whose only content is an unused trait.

## 4. Pinned dependency capabilities

Verified against `Cargo.lock` and `apps/desktop/Cargo.toml`; later phases reuse these APIs.

### Rune `rune` / `rune-kit` rev `4918969`

| Capability | API | Used | Phase |
|---|---|---|---|
| Floating overlay | `rune::Overlay`, `OverlaySpec`, `OverlayOptions`, `OverlayHandle` | no (current: `WindowSpec`) | 5 |
| Overlay placement/level/resize | `OverlayHandle::{place, resize, show, hide}`, `OverlayLevel`, `ContentSizing` | no | 5 |
| Overlay capability reporting | `OverlaySupport`, `Availability`, `OverlayCapabilities` | no | 5 |
| Tray | `rune::Tray`, `TraySpec`, `TrayEvent` | no | 5 |
| Global shortcuts | `El::global_shortcut`, `global_shortcut_named` | no | 5 |
| Notifications / i18n | `rune-notify`, `rune-i18n` (separate crates, same rev) | no | 5 |
| List virtualization | `El::virtualize`, `El::virtual_rows`, `El::virtual_items` | yes (transcript segments) | 1.3 |

Caveats: `drag_resize_window` is ignored in overlays; `OverlayHandle::resize` works
programmatically. No verified Rune UI path for Android exists in this rev.

### sherpa-onnx 2.0.3

| Capability | API | Used | Phase |
|---|---|---|---|
| Streaming/offline ASR | `OnlineRecognizer`, `OfflineRecognizer`, `RecognizerResult` | yes | 0 |
| Segment timestamps | `RecognizerResult::{timestamps, start_time, is_final, segment}`, `enable_token_timestamps` | yes (Phase 0.5) | 0.5 |
| VAD | `VoiceActivityDetector`, `VadModelConfig` (Silero, TEN-VAD) | no | 3.2 |
| Language ID | `SpokenLanguageIdentification` (result: `lang` only, **no confidence**) | no | 3.1 |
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
// caption-core (also re-exported from speech-sherpa)
pub enum SegmentStatus { Partial, Final }
pub struct Segment {
    pub text: String,
    pub start_ms: u64,
    pub end_ms: Option<u64>,
    pub status: SegmentStatus,
    pub confidence: Option<f32>, // None: greedy sherpa does not expose a score
}

// speech-sherpa
pub struct Events { pub partial: Option<String>, pub finals: Vec<Segment> }

// caption-core
pub enum CaptionEvent { Partial(String), Final { id: u64, segment: Segment } }
pub struct CaptionLine {
    pub id: u64,
    pub text: String,
    pub start_ms: u64,
    pub end_ms: Option<u64>,
    pub status: SegmentStatus,
    pub confidence: Option<f32>,
}
pub struct CaptionSnapshot { pub partial: String, pub finals: Vec<CaptionLine> }

// app-core
pub enum Message {
    Captions(CaptionSnapshot),
    Stopped { dropped: u64 },
    Failed(String),
}
```

Times are milliseconds from session start (from each sample in batch runs). The CLI keeps its
legacy `finals` array of strings and adds a `segments` array of the objects above; the
evaluator ignores the new key.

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
// Audio — Phase 4, with audio-core
pub trait AudioBackend {
    fn capabilities(&self) -> AudioCapabilities;
    fn sources(&self) -> anyhow::Result<Vec<AudioSourceInfo>>;
    fn open(&self, source: &AudioSourceInfo) -> anyhow::Result<AudioStream>;
}
pub struct AudioCapabilities {
    pub system_audio: bool,
    pub per_application: bool,
    pub microphone: bool,
    pub resampling: bool,
}
// AudioStream must use a bounded queue and expose a dropped-frame counter.

// Translation — Phase 2, with translation-core
pub trait TranslationProvider {
    fn metadata(&self) -> &TranslationModelMetadata;
    fn translate(&mut self, request: TranslationRequest) -> anyhow::Result<TranslationResult>;
}
pub struct TranslationRequest {
    pub segment_id: String,
    pub source_language: String,
    pub target_language: String,
    pub text: String,
}

// transcript-core (compiled in Phase 1.1; consumer: santhra-storage in 1.2)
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
// SegmentStatus is re-exported from caption-core — one definition in the workspace.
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
// santhra-storage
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
update trigger keeps FTS in sync. `app-core` creates a session after the model loads and appends
only finals that `caption-core` accepted; `CLI live --no-save` opts out. `transcribe`/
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
// transcript-export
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
Copy all and the per-segment copy icon. `caption-core`/`transcript-core` gained `serde` derives;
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
| `app-core` → `audio-linux` unconditional | workspace cannot compile on Windows/macOS | Phase 4 |
| `settings.rs` → `rune::Color`, `rune_kit::Hsv`, `audio_linux::Target`, `app_core::SessionOptions` | settings not reusable by CLI/Android | phase 5+, see Decisions |
| Legacy `Language` (4) beside `SpeechLanguage` (10) in the catalog | registry refactor for categories/translation | Phase 2/3 |
| `chunk_ms` now flows from `SessionOptions`/`Settings` | latency presets still need UI knobs | Phase 3.3 |
| `app-core` now depends on `santhra-storage` | live sessions write to SQLite on every final | accepted in 1.2 |
| No DB path setting | DB location follows `data_root()`; CLI can only opt out with `live --no-save` | phase 5+ |
| Desktop opens a second `Storage` handle | two writer connections in one process; WAL + `busy_timeout` cover normal use | share one `Arc<Storage>` if contention appears |
| Downloads have no HTTP range resume | interrupted file restarts at byte 0 | Phase 2.4 |
| Save dialog needs Rune `native-file-dialog` | transitive `rfd` and an XDG portal FileChooser on Linux | accepted in 1.4 |

Also missing: translation (Phase 2), VAD/LID/punctuation/diarization integration (Phase 3),
Mac/Windows/Android audio (Phase 4–6).
`start_on_launch` is stored and toggled but never read. `list_targets()` blocks up to 2 s on
the UI thread. The overlay uses a transparent `WindowSpec`, not `rune::Overlay`.
`models list --json` has no category filter, so non-ASR models would break the evaluator.

## 7. Decisions

1. **Modular core, platform adapters, pluggable engines (Phase 0).** Adopt the target layering,
   but no rewrite and no new crate in Phase 0. A crate appears only with a real second consumer:
   transcript/storage in Phase 1, translation in Phase 2, audio-core in Phase 4. Interface
   sketches above are design notes, not compiled code.
2. **Provider boundaries (Phase 0).** The current concrete types are the boundary: ASR =
   `speech-sherpa`, audio = `audio-linux`. Add `TranslationProvider`, `AudioBackend`, and
   transcript traits only with their phases and first consumer. No single-implementation traits.
3. **Settings stay in `santhra-desktop` (Phase 0).** Extraction requires: colours handled as
   plain hex outside the UI (already persisted as hex), `SessionOptions` moved to a UI-free
   domain crate, and a real second reader of the config file.
4. **Adopt `rune::Overlay` as the overlay target (decided Phase 0, migrate Phase 5).** It gives
   layer-shell Wayland placement, level/click-through and capability reporting. Keep the
   current `WindowSpec` overlay until then; drag-resize is ignored in overlays, programmatic
   `OverlayHandle::resize` works.
5. **CI is Linux-only until the audio abstraction exists (Phase 0).** `app-core` depends on
   `audio-linux`, so Windows/macOS jobs move to Phase 4 with the platform adapters. Linux CI
   installs `libpipewire-0.3-dev`, `libspa-0.2-dev`, `libclang-dev`, `libxkbcommon-dev`,
   `pkg-config`.
6. **Timing source (Phase 0.5).** Use sherpa token timestamps when present: Zipformer and
   Nemotron emit non-empty `timestamps`; `start_time` is always `0` and `is_final` stays false,
   so neither is used. Paraformer online and the installed Whisper export have empty timestamps
   (the latter warns that the decoder lacks cross-attention outputs), so those models fall back
   to a sample-count clock (16 kHz → 1 ms per 16 samples). The clock keeps a session offset
   across endpoint resets; `reset()` restarts it for per-sample batch runs. Confidence stays
   `None`.
7. **Transcript domain (Phase 1.1).** Put persisted types in a new `transcript-core` crate and
   reuse `SegmentStatus` from `caption-core` rather than duplicating it. IDs are `i64` because
   the only store is a local SQLite database; add an external id only if sync appears. Epoch
   times are `i64` milliseconds; segment offsets stay `u64` milliseconds from session start.
   `serde` derives wait for JSON export (1.4); `updated_at_ms` and `revision` are in the domain
   now so the 1.2 schema does not need a later migration.
8. **Storage (Phase 1.2).** `rusqlite` with `bundled` avoids system SQLite differences and a new
   CI package; `fallible_uint` keeps `u64` timestamps checked. One dedicated writer thread owns
   the connection; reads open short-lived read-only connections. WAL + `synchronous=NORMAL`,
   schema migrations via `PRAGMA user_version`, backups via `VACUUM INTO`, DB mode `0600`.
   Only final segments accepted by `caption-core` are written; a DB error is logged but never
   stops captioning. Interrupted sessions are closed on the next session start, not deleted.
9. **History search (Phase 1.3).** FTS5 uses `trigram` because bundled `unicode61` does not
   tokenize CJK; queries under three characters use `LIKE` with escaped wildcards. Search filters
   the session list; opening a session from a search shows only matching segments until the user
   asks for all of them. Session times are relative (`SystemTime` only), so no date crate is
   needed. The desktop accepts a second writer connection rather than refactoring `app-core`;
   revisit only if SQLite ever reports contention.
10. **Export (Phase 1.4).** Rendering lives in `transcript-export` because both CLI and desktop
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
