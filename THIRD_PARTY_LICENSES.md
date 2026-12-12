# Third-Party Licenses & Model Attributions

Santhra's source code is licensed under the **GNU General Public License v3.0 or later (`GPL-3.0-or-later`)** — see [LICENSE](LICENSE).

## Runtime & Bundled Libraries

| Component | License | Notes |
|---|---|---|
| `sherpa-onnx` / `onnxruntime` | Apache-2.0 / MIT | Statically linked on Linux & Windows; shared `.so` bundled on Android |
| `CTranslate2` (`ct2rs`) | MIT | Isolated `santhra-translate` sidecar on Desktop/CLI; statically linked on Android |
| `sentencepiece-rust` | Apache-2.0 / MIT | Pure-Rust SentencePiece tokenizer for Opus-MT models |
| `rusqlite` / SQLite (`bundled`) | MIT / Public Domain | Bundled SQLite with FTS5 enabled |
| `rune`, `rune-kit`, `rune-notify`, `rune-i18n` | Apache-2.0 / MIT | Cross-platform UI framework |
| `pipewire-rs` | MIT | Linux PipeWire audio capture bindings |
| `windows-rs` | MIT / Apache-2.0 | Windows WASAPI audio capture bindings |

## Downloadable Runtime Models (Not Bundled in Binaries)

Speech recognition, VAD, and translation model weights are **not bundled** inside Santhra's binaries or APKs. Users download them on demand from their upstream hosts; each model retains its own license and attribution:

| Model ID | Upstream Source | License & Attribution |
|---|---|---|
| `zipformer-en-20m` | `csukuangfj/sherpa-onnx-streaming-zipformer-en-20M-2023-02-17` | Apache-2.0 |
| `zipformer-multilingual-2025-02-10` | `csukuangfj/sherpa-onnx-streaming-zipformer-ar_en_id_ja_ru_th_vi_zh-2025-02-10` | Apache-2.0 |
| `paraformer-zh-offline` | `csukuangfj/sherpa-onnx-paraformer-zh-2023-03-28` | MIT |
| `paraformer-zh-online` | `csukuangfj/sherpa-onnx-streaming-paraformer-zh` | Apache-2.0 |
| `whisper-tiny-multilingual` | `csukuangfj/sherpa-onnx-whisper-tiny` | MIT |
| `whisper-base-multilingual` | `csukuangfj/sherpa-onnx-whisper-base` | MIT |
| `whisper-small-multilingual` | `csukuangfj/sherpa-onnx-whisper-small` | MIT |
| `whisper-tiny-id` | `maleo-ai/whisper-tiny-id` (exported at `sankity/sherpa-onnx-whisper-tiny-id`) | Apache-2.0 |
| `nemotron-3-5-asr-560ms` | `nvidia/nemotron-3.5-asr-streaming-0.6b` (exported at `csukuangfj2/...`) | OpenMDW-1.1 (NVIDIA). Downloaded on demand at runtime; never bundled in GPL binaries. |
| `silero-vad-int8` | `k2-fsa/sherpa-onnx` (`silero_vad.int8.onnx`) | MIT |
| `opus-mt-en-id-ct2-int8` | `Helsinki-NLP/opus-mt-en-id` (converted at `sankity/opus-mt-en-id-ct2-int8`) | Apache-2.0 / CC BY 4.0 — Attribution: Language Technology Research Group, University of Helsinki (OPUS-MT) |
| `opus-mt-id-en-ct2-int8` | `Helsinki-NLP/opus-mt-id-en` (converted at `sankity/opus-mt-id-en-ct2-int8`) | Apache-2.0 / CC BY 4.0 — Attribution: Language Technology Research Group, University of Helsinki (OPUS-MT) |
