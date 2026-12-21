# Third-Party Licenses & Model Attributions

Santhra's source code is free software licensed under the **GNU General Public License v3.0 or later (`GPL-3.0-or-later`)**. See [LICENSE](LICENSE) for the full text.

---

## Runtime & Bundled Libraries

Santhra builds on the following open-source libraries:

| Component | License | Usage |
|---|---|---|
| `sherpa-onnx` / `onnxruntime` | Apache-2.0 / MIT | Speech recognition & VAD engine (statically linked on Linux/Windows; shared `.so` on Android) |
| `CTranslate2` (`ct2rs`) | MIT | Local neural translation (`santhra-translate` sidecar on Desktop/CLI; statically linked on Android) |
| `sentencepiece-rust` | Apache-2.0 / MIT | Pure-Rust SentencePiece tokenizer for translation models |
| `rusqlite` / SQLite | MIT / Public Domain | Bundled SQLite database with FTS5 search |
| `rune`, `rune-kit`, `rune-notify`, `rune-i18n` | Apache-2.0 / MIT | Cross-platform UI, notifications, and localization |
| `pipewire-rs` | MIT | Linux PipeWire system audio capture |
| `windows-rs` | MIT / Apache-2.0 | Windows WASAPI loopback audio capture |

---

## Downloadable Models (Not Bundled)

Speech, VAD, and translation model weights are **not bundled** inside Santhra's executables or APKs. They are downloaded on demand by users directly from their upstream hosts and remain governed by their respective licenses:

| Model ID | Upstream Source | License & Attribution |
|---|---|---|
| `zipformer-en-20m` | `csukuangfj/sherpa-onnx-streaming-zipformer-en-20M-2023-02-17` | Apache-2.0 |
| `zipformer-multilingual-2025-02-10` | `csukuangfj/sherpa-onnx-streaming-zipformer-ar_en_id_ja_ru_th_vi_zh-2025-02-10` | Apache-2.0 |
| `paraformer-zh-online` | `csukuangfj/sherpa-onnx-streaming-paraformer-zh` | Apache-2.0 |
| `paraformer-zh-offline` | `csukuangfj/sherpa-onnx-paraformer-zh-2023-03-28` | MIT |
| `whisper-tiny-multilingual` | `csukuangfj/sherpa-onnx-whisper-tiny` | MIT |
| `whisper-base-multilingual` | `csukuangfj/sherpa-onnx-whisper-base` | MIT |
| `whisper-small-multilingual` | `csukuangfj/sherpa-onnx-whisper-small` | MIT |
| `whisper-tiny-id` | `maleo-ai/whisper-tiny-id` (ONNX export at `sankity/sherpa-onnx-whisper-tiny-id`) | Apache-2.0 |
| `nemotron-3-5-asr-560ms` | `nvidia/nemotron-3.5-asr-streaming-0.6b` (export at `csukuangfj2/...`) | OpenMDW-1.1 (NVIDIA); downloaded on demand at runtime, never bundled in GPL binaries |
| `silero-vad-int8` | `k2-fsa/sherpa-onnx` (`silero_vad.int8.onnx`) | MIT |
| `opus-mt-en-id-ct2-int8` | `Helsinki-NLP/opus-mt-en-id` (CT2 int8 at `sankity/opus-mt-en-id-ct2-int8`) | Apache-2.0 / CC BY 4.0 — Attribution: Language Technology Research Group, University of Helsinki (OPUS-MT) |
| `opus-mt-id-en-ct2-int8` | `Helsinki-NLP/opus-mt-id-en` (CT2 int8 at `sankity/opus-mt-id-en-ct2-int8`) | Apache-2.0 / CC BY 4.0 — Attribution: Language Technology Research Group, University of Helsinki (OPUS-MT) |
| `opus-mt-en-zh-ct2-int8` | `Helsinki-NLP/opus-mt-en-zh` (CT2 int8 at `sankity/opus-mt-en-zh-ct2-int8`) | Apache-2.0 / CC BY 4.0 — Attribution: Language Technology Research Group, University of Helsinki (OPUS-MT) |
| `opus-mt-zh-en-ct2-int8` | `Helsinki-NLP/opus-mt-zh-en` (CT2 int8 at `sankity/opus-mt-zh-en-ct2-int8`) | CC BY 4.0 — Attribution: Language Technology Research Group, University of Helsinki (OPUS-MT) |
| `opus-mt-en-es-ct2-int8` | `Helsinki-NLP/opus-mt-en-es` (CT2 int8 at `sankity/opus-mt-en-es-ct2-int8`) | Apache-2.0 / CC BY 4.0 — Attribution: Language Technology Research Group, University of Helsinki (OPUS-MT) |
| `opus-mt-es-en-ct2-int8` | `Helsinki-NLP/opus-mt-es-en` (CT2 int8 at `sankity/opus-mt-es-en-ct2-int8`) | Apache-2.0 / CC BY 4.0 — Attribution: Language Technology Research Group, University of Helsinki (OPUS-MT) |
| `opus-mt-en-hi-ct2-int8` | `Helsinki-NLP/opus-mt-en-hi` (CT2 int8 at `sankity/opus-mt-en-hi-ct2-int8`) | Apache-2.0 / CC BY 4.0 — Attribution: Language Technology Research Group, University of Helsinki (OPUS-MT) |
| `opus-mt-hi-en-ct2-int8` | `Helsinki-NLP/opus-mt-hi-en` (CT2 int8 at `sankity/opus-mt-hi-en-ct2-int8`) | Apache-2.0 / CC BY 4.0 — Attribution: Language Technology Research Group, University of Helsinki (OPUS-MT) |
| `opus-mt-en-fr-ct2-int8` | `Helsinki-NLP/opus-mt-en-fr` (CT2 int8 at `sankity/opus-mt-en-fr-ct2-int8`) | Apache-2.0 / CC BY 4.0 — Attribution: Language Technology Research Group, University of Helsinki (OPUS-MT) |
| `opus-mt-fr-en-ct2-int8` | `Helsinki-NLP/opus-mt-fr-en` (CT2 int8 at `sankity/opus-mt-fr-en-ct2-int8`) | Apache-2.0 / CC BY 4.0 — Attribution: Language Technology Research Group, University of Helsinki (OPUS-MT) |
| `opus-mt-en-de-ct2-int8` | `Helsinki-NLP/opus-mt-en-de` (CT2 int8 at `sankity/opus-mt-en-de-ct2-int8`) | CC BY 4.0 — Attribution: Language Technology Research Group, University of Helsinki (OPUS-MT) |
| `opus-mt-de-en-ct2-int8` | `Helsinki-NLP/opus-mt-de-en` (CT2 int8 at `sankity/opus-mt-de-en-ct2-int8`) | Apache-2.0 / CC BY 4.0 — Attribution: Language Technology Research Group, University of Helsinki (OPUS-MT) |
| `opus-mt-en-ja-ct2-int8` | `Helsinki-NLP/opus-tatoeba-en-ja` (CT2 int8 at `sankity/opus-mt-en-ja-ct2-int8`) | Apache-2.0 / CC BY 4.0 — Attribution: Language Technology Research Group, University of Helsinki (OPUS-MT) |
| `opus-mt-ja-en-ct2-int8` | `Helsinki-NLP/opus-mt-ja-en` (CT2 int8 at `sankity/opus-mt-ja-en-ct2-int8`) | Apache-2.0 / CC BY 4.0 — Attribution: Language Technology Research Group, University of Helsinki (OPUS-MT) |
| `opus-mt-en-pt-ct2-int8` | `Helsinki-NLP/opus-mt-en-ROMANCE` (CT2 int8 at `sankity/opus-mt-en-pt-ct2-int8`) | Apache-2.0 / CC BY 4.0 — Attribution: Language Technology Research Group, University of Helsinki (OPUS-MT) |
| `opus-mt-pt-en-ct2-int8` | `Helsinki-NLP/opus-mt-ROMANCE-en` (CT2 int8 at `sankity/opus-mt-pt-en-ct2-int8`) | Apache-2.0 / CC BY 4.0 — Attribution: Language Technology Research Group, University of Helsinki (OPUS-MT) |
| `opus-mt-en-ru-ct2-int8` | `Helsinki-NLP/opus-mt-en-ru` (CT2 int8 at `sankity/opus-mt-en-ru-ct2-int8`) | Apache-2.0 / CC BY 4.0 — Attribution: Language Technology Research Group, University of Helsinki (OPUS-MT) |
| `opus-mt-ru-en-ct2-int8` | `Helsinki-NLP/opus-mt-ru-en` (CT2 int8 at `sankity/opus-mt-ru-en-ct2-int8`) | CC BY 4.0 — Attribution: Language Technology Research Group, University of Helsinki (OPUS-MT) |
