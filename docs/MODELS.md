# Speech & Translation Models

Santhra ships without bundled model weights so installers stay small and users only download the languages they need. Once a model is downloaded, inference is completely offline and Santhra makes zero runtime network calls.

---

## Download Security & Storage

Every downloadable model file in `crates/santhra-models` is pinned to:
- An exact 40-character Hugging Face commit SHA
- Exact expected file size in bytes
- SHA-256 checksum verified before the model is marked ready

Interrupted downloads resume automatically. Models are stored in:

| Platform | Default Models Directory |
|---|---|
| **Linux (native)** | `~/.local/share/santhra/models/` *(or `$XDG_DATA_HOME/santhra/models/`)* |
| **Linux (Flatpak)** | `~/.var/app/com.sankity.santhra/data/santhra/models/` |
| **Windows** | `%LOCALAPPDATA%\Santhra\models\` |
| **Android** | `<app filesDir>/santhra/models/` |

On Desktop and CLI, you can override the models folder with `SANTHRA_MODELS_DIR`.

### Managing Models from the CLI

```bash
santhra-cli models list
santhra-cli models list --language english
santhra-cli models download zipformer-en-20m
santhra-cli models verify zipformer-en-20m
santhra-cli models uninstall zipformer-en-20m
```

---

## Recognition Presets

| Preset | Latency & Buffering | Preferred Model Tier |
|---|---|---|
| **Fast** | Lowest latency, earliest partials, 1 s offline buffer | Lightweight streaming model if installed, otherwise Whisper Tiny |
| **Balanced** *(default)* | Balanced latency and accuracy, 2.5 s offline buffer | Default model for the selected language |
| **Accurate** | Highest accuracy, higher RAM usage, 4 s offline buffer | Whisper Small (multilingual) |

Switching presets never triggers unexpected background downloads; if the preferred model is not installed, Santhra keeps using your active model and shows a download option in **Recognition** settings.

---

## Model Catalog & Licenses

Downloadable models remain governed by their respective upstream licenses and are never bundled inside Santhra's GPL-3.0-or-later binaries.

| Model ID | Category | Languages | Download Size | Est. RAM | Upstream Source | License & Attribution |
|---|---|---|---:|---:|---|---|
| `zipformer-en-20m` | Streaming ASR | English | ~44 MB | ~112 MB | `csukuangfj/sherpa-onnx-streaming-zipformer-en-20M-2023-02-17` | Apache-2.0 |
| `zipformer-multilingual-2025-02-10` | Streaming ASR | EN, ID, ZH, JA, RU (+ AR, TH, VI) | ~339 MB | ~512 MB | `csukuangfj/sherpa-onnx-streaming-zipformer-ar_en_id_ja_ru_th_vi_zh-2025-02-10` | Apache-2.0 |
| `paraformer-zh-online` | Streaming ASR | Mandarin Chinese | ~237 MB | ~400 MB | `csukuangfj/sherpa-onnx-streaming-paraformer-zh` | Apache-2.0 |
| `paraformer-zh-offline` | Offline ASR | Mandarin Chinese | ~223 MB | ~416 MB | `csukuangfj/sherpa-onnx-paraformer-zh-2023-03-28` | MIT |
| `whisper-tiny-multilingual` | Offline ASR & Language ID | All 10 supported languages | ~103 MB | ~272 MB | `csukuangfj/sherpa-onnx-whisper-tiny` | MIT |
| `whisper-base-multilingual` | Offline ASR & Language ID | All 10 supported languages | ~161 MB | ~384 MB | `csukuangfj/sherpa-onnx-whisper-base` | MIT |
| `whisper-small-multilingual` | Offline ASR & Language ID | All 10 supported languages | ~375 MB | ~848 MB | `csukuangfj/sherpa-onnx-whisper-small` | MIT |
| `whisper-tiny-id` | Offline ASR | Indonesian | ~153 MB | ~320 MB | `maleo-ai/whisper-tiny-id` (ONNX export: `sankity/sherpa-onnx-whisper-tiny-id`) | Apache-2.0 |
| `nemotron-3-5-asr-560ms` | Streaming ASR | 9 languages (all except ID) | ~682 MB | ~1024 MB | `nvidia/nemotron-3.5-asr-streaming-0.6b` (export: `csukuangfj2/...`) | OpenMDW-1.1 (NVIDIA); downloaded on demand at runtime |
| `silero-vad-int8` | Voice Activity Detection | Language-agnostic | ~208 KB | ~16 MB | `k2-fsa/sherpa-onnx` (`silero_vad.int8.onnx`) | MIT |
| `opus-mt-en-id-ct2-int8` | Translation | English -> Indonesian | ~78 MB | ~160 MB | `Helsinki-NLP/opus-mt-en-id` (CT2 int8: `sankity/opus-mt-en-id-ct2-int8`) | Apache-2.0 / CC BY 4.0 — Language Technology Research Group, University of Helsinki (OPUS-MT) |
| `opus-mt-id-en-ct2-int8` | Translation | Indonesian -> English | ~78 MB | ~160 MB | `Helsinki-NLP/opus-mt-id-en` (CT2 int8: `sankity/opus-mt-id-en-ct2-int8`) | Apache-2.0 / CC BY 4.0 — Language Technology Research Group, University of Helsinki (OPUS-MT) |

See [THIRD_PARTY_LICENSES.md](https://github.com/sankity/santhra/blob/main/THIRD_PARTY_LICENSES.md) for the full list of runtime libraries and model attributions.
