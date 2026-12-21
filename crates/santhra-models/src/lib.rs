pub mod device;
pub mod download;

pub use device::{DeviceResources, Fit, fit, probe, recommended_model};
pub use download::{Progress, download_all};

use std::fmt;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    English,
    Chinese,
    Indonesia,
    Multilingual,
}

impl Language {
    pub const ALL: [Language; 4] = [
        Language::English,
        Language::Chinese,
        Language::Indonesia,
        Language::Multilingual,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            Language::English => "english",
            Language::Chinese => "chinese",
            Language::Indonesia => "indonesia",
            Language::Multilingual => "multilingual",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Language::English => "English",
            Language::Chinese => "Chinese",
            Language::Indonesia => "Indonesia",
            Language::Multilingual => "Multilingual",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|lang| lang.as_str() == value)
    }
}

impl fmt::Display for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Recognition languages currently exposed by Santhra.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpeechLanguage {
    pub id: &'static str,
    pub label: &'static str,
    pub whisper_code: Option<&'static str>,
}

const SPEECH_LANGUAGES: &[SpeechLanguage] = &[
    SpeechLanguage {
        id: "english",
        label: "English",
        whisper_code: Some("en"),
    },
    SpeechLanguage {
        id: "chinese",
        label: "Mandarin Chinese",
        whisper_code: Some("zh"),
    },
    SpeechLanguage {
        id: "spanish",
        label: "Spanish",
        whisper_code: Some("es"),
    },
    SpeechLanguage {
        id: "hindi",
        label: "Hindi",
        whisper_code: Some("hi"),
    },
    SpeechLanguage {
        id: "indonesia",
        label: "Indonesian",
        whisper_code: Some("id"),
    },
    SpeechLanguage {
        id: "french",
        label: "French",
        whisper_code: Some("fr"),
    },
    SpeechLanguage {
        id: "german",
        label: "German",
        whisper_code: Some("de"),
    },
    SpeechLanguage {
        id: "japanese",
        label: "Japanese",
        whisper_code: Some("ja"),
    },
    SpeechLanguage {
        id: "portuguese",
        label: "Portuguese",
        whisper_code: Some("pt"),
    },
    SpeechLanguage {
        id: "russian",
        label: "Russian",
        whisper_code: Some("ru"),
    },
];

pub fn speech_languages() -> &'static [SpeechLanguage] {
    SPEECH_LANGUAGES
}

pub fn speech_language(id: &str) -> Option<&'static SpeechLanguage> {
    SPEECH_LANGUAGES.iter().find(|language| language.id == id)
}

pub fn whisper_language_code(id: &str) -> Option<&'static str> {
    speech_language(id).and_then(|language| language.whisper_code)
}

/// Reverse of [`whisper_language_code`], for spoken language identification results.
pub fn speech_language_by_whisper_code(code: &str) -> Option<&'static SpeechLanguage> {
    SPEECH_LANGUAGES
        .iter()
        .find(|language| language.whisper_code == Some(code))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelKind {
    ZipformerTransducer,
    ParaformerOnline,
    ParaformerOffline,
    WhisperOffline,
    NemoStreamingTransducer,
    Translation,
    Vad,
}

impl ModelKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ModelKind::ZipformerTransducer => "zipformer",
            ModelKind::ParaformerOnline => "paraformer-online",
            ModelKind::ParaformerOffline => "paraformer-offline",
            ModelKind::WhisperOffline => "whisper-offline",
            ModelKind::NemoStreamingTransducer => "nemo-streaming",
            ModelKind::Translation => "translation",
            ModelKind::Vad => "vad",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        [
            ModelKind::ZipformerTransducer,
            ModelKind::ParaformerOnline,
            ModelKind::ParaformerOffline,
            ModelKind::WhisperOffline,
            ModelKind::NemoStreamingTransducer,
            ModelKind::Translation,
            ModelKind::Vad,
        ]
        .into_iter()
        .find(|kind| kind.as_str() == value)
    }

    /// True for models that decode a continuous stream and can be finalized by VAD.
    pub fn is_streaming(self) -> bool {
        matches!(
            self,
            ModelKind::ZipformerTransducer
                | ModelKind::ParaformerOnline
                | ModelKind::NemoStreamingTransducer
        )
    }
}

/// Per-checkpoint language claims. Whisper multilingual support is backed by its tokenizer's
/// language table; other architectures list only languages confirmed for that checkpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LanguageSupport {
    Languages(&'static [&'static str]),
    WhisperMultilingual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelCategory {
    Asr,
    Translation,
    Vad,
}

impl ModelCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Asr => "asr",
            Self::Translation => "translation",
            Self::Vad => "vad",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "asr" => Some(Self::Asr),
            "translation" => Some(Self::Translation),
            "vad" => Some(Self::Vad),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Weights,
    Tokenizer,
    Config,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemoteFile {
    pub name: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
    pub kind: FileKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelEntry {
    pub id: &'static str,
    pub label: &'static str,
    pub category: ModelCategory,
    pub language: Language,
    pub language_support: LanguageSupport,
    pub translation_source: Option<&'static str>,
    pub translation_target: Option<&'static str>,
    pub translation_target_prefix: Option<&'static str>,
    pub kind: ModelKind,
    pub license: &'static str,
    pub source: &'static str,
    /// Estimated resident memory in MB when loaded. Measured once on the reference machine and
    /// rounded up; translation models run in a separate sidecar process.
    pub ram_mb: u32,
    pub files: &'static [RemoteFile],
}

impl ModelEntry {
    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|file| file.bytes).sum()
    }
}

static CATALOG: &[ModelEntry] = &[
    ModelEntry {
        category: ModelCategory::Asr,
        id: "zipformer-en-20m",
        label: "Zipformer EN 20M (streaming)",
        language: Language::English,
        language_support: LanguageSupport::Languages(&["english"]),
        translation_source: None,
        translation_target: None,
        translation_target_prefix: None,
        kind: ModelKind::ZipformerTransducer,
        license: "Apache-2.0",
        source: "csukuangfj/sherpa-onnx-streaming-zipformer-en-20M-2023-02-17",
        ram_mb: 112,
        files: &[
            RemoteFile {
                name: "encoder-epoch-99-avg-1.int8.onnx",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-en-20M-2023-02-17/resolve/d42f2d9f7ca24806fb667456a18a9f1b60f70d16/encoder-epoch-99-avg-1.int8.onnx",
                sha256: "3810755ce7c3ab26b42a8bcf39d191308fa27fb0f53358823ba46141d03b7eb3",
                kind: FileKind::Weights,
                bytes: 42_845_182,
            },
            RemoteFile {
                name: "decoder-epoch-99-avg-1.int8.onnx",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-en-20M-2023-02-17/resolve/d42f2d9f7ca24806fb667456a18a9f1b60f70d16/decoder-epoch-99-avg-1.int8.onnx",
                sha256: "21e2a2acd961b3ac72f55be2f10f1a285e1b0b0ba010d7c0b6eab141411b163c",
                kind: FileKind::Weights,
                bytes: 539_499,
            },
            RemoteFile {
                name: "joiner-epoch-99-avg-1.int8.onnx",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-en-20M-2023-02-17/resolve/d42f2d9f7ca24806fb667456a18a9f1b60f70d16/joiner-epoch-99-avg-1.int8.onnx",
                sha256: "e085d73b593cf9b0707f370dbd656d58327d3fe36d80d849202ef81df02cb01e",
                kind: FileKind::Weights,
                bytes: 259_572,
            },
            RemoteFile {
                name: "tokens.txt",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-en-20M-2023-02-17/resolve/d42f2d9f7ca24806fb667456a18a9f1b60f70d16/tokens.txt",
                sha256: "49e3c2646595fd907228b3c6787069658f67b17377c60aeb8619c4551b2316fb",
                kind: FileKind::Tokenizer,
                bytes: 5_048,
            },
        ],
    },
    ModelEntry {
        category: ModelCategory::Asr,
        id: "paraformer-zh-offline",
        label: "Paraformer ZH (offline, int8)",
        language: Language::Chinese,
        language_support: LanguageSupport::Languages(&["chinese"]),
        translation_source: None,
        translation_target: None,
        translation_target_prefix: None,
        kind: ModelKind::ParaformerOffline,
        license: "MIT",
        source: "csukuangfj/sherpa-onnx-paraformer-zh-2023-03-28",
        ram_mb: 416,
        files: &[
            RemoteFile {
                name: "model.int8.onnx",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-paraformer-zh-2023-03-28/resolve/fe3e2bbfa0a0d3789b653c4b6cf3f87a5dbf2b94/model.int8.onnx",
                sha256: "9ada9127ca5b82320385ac12340eb8b05dee64fd45cf8cf593ec693826ec2fd7",
                kind: FileKind::Weights,
                bytes: 223_385_835,
            },
            RemoteFile {
                name: "tokens.txt",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-paraformer-zh-2023-03-28/resolve/fe3e2bbfa0a0d3789b653c4b6cf3f87a5dbf2b94/tokens.txt",
                sha256: "59aba8873a2ed1e122c25fee421e25f283b63290efbde85c1f01a853d83cb6e6",
                kind: FileKind::Tokenizer,
                bytes: 75_756,
            },
        ],
    },
    ModelEntry {
        category: ModelCategory::Asr,
        id: "paraformer-zh-online",
        label: "Paraformer ZH (streaming, int8)",
        language: Language::Chinese,
        language_support: LanguageSupport::Languages(&["chinese"]),
        translation_source: None,
        translation_target: None,
        translation_target_prefix: None,
        kind: ModelKind::ParaformerOnline,
        license: "Apache-2.0",
        source: "csukuangfj/sherpa-onnx-streaming-paraformer-zh",
        ram_mb: 400,
        files: &[
            RemoteFile {
                name: "encoder.int8.onnx",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-paraformer-zh/resolve/2a7f71bb58885c1b522ed4e683abd397355d9fc4/encoder.int8.onnx",
                sha256: "81a70226a8934e6ed92aa1d4fc486b428b5398e2f2619ed4897b7294cab90e9a",
                kind: FileKind::Weights,
                bytes: 165_462_184,
            },
            RemoteFile {
                name: "decoder.int8.onnx",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-paraformer-zh/resolve/2a7f71bb58885c1b522ed4e683abd397355d9fc4/decoder.int8.onnx",
                sha256: "f3cca9f77bb9d93c8fcbfb63ae617b6b1ee96818df3aa3b151c40658fe38594f",
                kind: FileKind::Weights,
                bytes: 71_664_561,
            },
            RemoteFile {
                name: "tokens.txt",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-paraformer-zh/resolve/2a7f71bb58885c1b522ed4e683abd397355d9fc4/tokens.txt",
                sha256: "59aba8873a2ed1e122c25fee421e25f283b63290efbde85c1f01a853d83cb6e6",
                kind: FileKind::Tokenizer,
                bytes: 75_756,
            },
        ],
    },
    ModelEntry {
        category: ModelCategory::Asr,
        id: "whisper-tiny-multilingual",
        label: "Whisper Tiny (multilingual, int8)",
        language: Language::Multilingual,
        language_support: LanguageSupport::WhisperMultilingual,
        translation_source: None,
        translation_target: None,
        translation_target_prefix: None,
        kind: ModelKind::WhisperOffline,
        license: "MIT",
        source: "csukuangfj/sherpa-onnx-whisper-tiny",
        ram_mb: 272,
        files: &[
            RemoteFile {
                name: "tiny-encoder.int8.onnx",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-whisper-tiny/resolve/65176e2deb88badc814a94058666cadccc29b61c/tiny-encoder.int8.onnx",
                sha256: "d24fb083ae3b1041fc24e97971d60e280c9342201fbb67b0ab428a8b4a51a434",
                kind: FileKind::Weights,
                bytes: 12_937_772,
            },
            RemoteFile {
                name: "tiny-decoder.int8.onnx",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-whisper-tiny/resolve/65176e2deb88badc814a94058666cadccc29b61c/tiny-decoder.int8.onnx",
                sha256: "d2fece8dd42771f1df975c6c0445770d0c292bf7547c2cae04a6c0cc57540925",
                kind: FileKind::Weights,
                bytes: 89_855_401,
            },
            RemoteFile {
                name: "tiny-tokens.txt",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-whisper-tiny/resolve/65176e2deb88badc814a94058666cadccc29b61c/tiny-tokens.txt",
                sha256: "b34b360dbb493e781e479794586d661700670d65564001f23024971d1f2fa126",
                kind: FileKind::Tokenizer,
                bytes: 816_730,
            },
        ],
    },
    ModelEntry {
        category: ModelCategory::Asr,
        id: "whisper-base-multilingual",
        label: "Whisper Base (multilingual, int8)",
        language: Language::Multilingual,
        language_support: LanguageSupport::WhisperMultilingual,
        translation_source: None,
        translation_target: None,
        translation_target_prefix: None,
        kind: ModelKind::WhisperOffline,
        license: "MIT",
        source: "csukuangfj/sherpa-onnx-whisper-base",
        ram_mb: 384,
        files: &[
            RemoteFile {
                name: "base-encoder.int8.onnx",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-whisper-base/resolve/bb53ee204431c90d314c1cc08d28d23e5b7927cc/base-encoder.int8.onnx",
                sha256: "0b8fb1304b6109976038efff5ace81720e00386f3ff6b54ee8c75291ca0a1e11",
                kind: FileKind::Weights,
                bytes: 29_120_534,
            },
            RemoteFile {
                name: "base-decoder.int8.onnx",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-whisper-base/resolve/bb53ee204431c90d314c1cc08d28d23e5b7927cc/base-decoder.int8.onnx",
                sha256: "9759d217388a01b3a4c7c15533201067b48ae819c4daafc8624e64b9409dc02d",
                kind: FileKind::Weights,
                bytes: 130_672_026,
            },
            RemoteFile {
                name: "base-tokens.txt",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-whisper-base/resolve/bb53ee204431c90d314c1cc08d28d23e5b7927cc/base-tokens.txt",
                sha256: "b34b360dbb493e781e479794586d661700670d65564001f23024971d1f2fa126",
                kind: FileKind::Tokenizer,
                bytes: 816_730,
            },
        ],
    },
    ModelEntry {
        category: ModelCategory::Asr,
        id: "whisper-small-multilingual",
        label: "Whisper Small (multilingual, int8)",
        language: Language::Multilingual,
        language_support: LanguageSupport::WhisperMultilingual,
        translation_source: None,
        translation_target: None,
        translation_target_prefix: None,
        kind: ModelKind::WhisperOffline,
        license: "MIT",
        source: "csukuangfj/sherpa-onnx-whisper-small",
        ram_mb: 848,
        files: &[
            RemoteFile {
                name: "small-encoder.int8.onnx",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-whisper-small/resolve/8f3c18b358db4d1f2fc1eae49d75cd20989e4309/small-encoder.int8.onnx",
                sha256: "4cbe7b22fa9026b843b60a68640c747de05bafb1a11b57edc0e66c232d9f33a9",
                kind: FileKind::Weights,
                bytes: 112_442_483,
            },
            RemoteFile {
                name: "small-decoder.int8.onnx",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-whisper-small/resolve/8f3c18b358db4d1f2fc1eae49d75cd20989e4309/small-decoder.int8.onnx",
                sha256: "acad50b5c782696e91b55914cc5ab4f756f1532f76e22aa6fc615f39fb69a8ee",
                kind: FileKind::Weights,
                bytes: 262_226_114,
            },
            RemoteFile {
                name: "small-tokens.txt",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-whisper-small/resolve/8f3c18b358db4d1f2fc1eae49d75cd20989e4309/small-tokens.txt",
                sha256: "b34b360dbb493e781e479794586d661700670d65564001f23024971d1f2fa126",
                kind: FileKind::Tokenizer,
                bytes: 816_730,
            },
        ],
    },
    // Whisper tiny fine-tune for Indonesian (maleo-ai/whisper-tiny-id), Apache-2.0.
    // Monolingual Indonesian. Offline Whisper -> final text only (no partials).
    // fp32 ONNX re-hosted from the sherpa-onnx export; int8 measured ~10 WER points worse here.
    ModelEntry {
        category: ModelCategory::Asr,
        id: "whisper-tiny-id",
        label: "Whisper Tiny ID (Indonesian, offline, fp32)",
        language: Language::Indonesia,
        language_support: LanguageSupport::Languages(&["indonesia"]),
        translation_source: None,
        translation_target: None,
        translation_target_prefix: None,
        kind: ModelKind::WhisperOffline,
        license: "Apache-2.0",
        source: "maleo-ai/whisper-tiny-id",
        ram_mb: 320,
        files: &[
            RemoteFile {
                name: "tiny-id-encoder.onnx",
                url: "https://huggingface.co/sankity/sherpa-onnx-whisper-tiny-id/resolve/33981a643a46d75039a6929d7f0da930f204cdba/tiny-id-encoder.onnx",
                sha256: "6f26efab2fbe9d88bb00f8a72e8fd9b57baf4209c0b2662d35169a59e907bcdc",
                kind: FileKind::Weights,
                bytes: 37_634_686,
            },
            RemoteFile {
                name: "tiny-id-decoder.onnx",
                url: "https://huggingface.co/sankity/sherpa-onnx-whisper-tiny-id/resolve/33981a643a46d75039a6929d7f0da930f204cdba/tiny-id-decoder.onnx",
                sha256: "2a445dae36318dc462091acf540a117e950ea9c7cfb6ee5731dfd99ac42f06ef",
                kind: FileKind::Weights,
                bytes: 114_492_417,
            },
            RemoteFile {
                name: "tiny-id-tokens.txt",
                url: "https://huggingface.co/sankity/sherpa-onnx-whisper-tiny-id/resolve/33981a643a46d75039a6929d7f0da930f204cdba/tiny-id-tokens.txt",
                sha256: "b34b360dbb493e781e479794586d661700670d65564001f23024971d1f2fa126",
                kind: FileKind::Tokenizer,
                bytes: 816_730,
            },
        ],
    },
    // Streaming multilingual zipformer (PengChengStarling), Apache-2.0.
    // Supports ar/en/id/ja/ru/th/vi/zh; only the 5 ids present in SPEECH_LANGUAGES are listed.
    ModelEntry {
        category: ModelCategory::Asr,
        id: "zipformer-multilingual-2025-02-10",
        label: "Zipformer Multi 8-lang (streaming, int8)",
        language: Language::Multilingual,
        language_support: LanguageSupport::Languages(&[
            "english",
            "chinese",
            "indonesia",
            "japanese",
            "russian",
        ]),
        translation_source: None,
        translation_target: None,
        translation_target_prefix: None,
        kind: ModelKind::ZipformerTransducer,
        license: "Apache-2.0",
        source: "csukuangfj/sherpa-onnx-streaming-zipformer-ar_en_id_ja_ru_th_vi_zh-2025-02-10",
        ram_mb: 512,
        files: &[
            RemoteFile {
                name: "encoder-epoch-75-avg-11-chunk-16-left-128.int8.onnx",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-ar_en_id_ja_ru_th_vi_zh-2025-02-10/resolve/c6726c1147387ad2a11148b33973135d92a55e6c/encoder-epoch-75-avg-11-chunk-16-left-128.int8.onnx",
                sha256: "f9001ed7a9e46d0294438c1a30cd7c72d1cc4bdd4e7880edbcda36f67081e32e",
                kind: FileKind::Weights,
                bytes: 296_583_597,
            },
            RemoteFile {
                name: "decoder-epoch-75-avg-11-chunk-16-left-128.onnx",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-ar_en_id_ja_ru_th_vi_zh-2025-02-10/resolve/c6726c1147387ad2a11148b33973135d92a55e6c/decoder-epoch-75-avg-11-chunk-16-left-128.onnx",
                sha256: "7ebc63f34b21c8efb4a41a5a2eee7fe1448829ce0230ecc5369e67fc14d90d48",
                kind: FileKind::Weights,
                bytes: 33_837_085,
            },
            RemoteFile {
                name: "joiner-epoch-75-avg-11-chunk-16-left-128.int8.onnx",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-ar_en_id_ja_ru_th_vi_zh-2025-02-10/resolve/c6726c1147387ad2a11148b33973135d92a55e6c/joiner-epoch-75-avg-11-chunk-16-left-128.int8.onnx",
                sha256: "db88e3172323551abaa99b91b18fb422a27ea4a834fd0db10389f9478816f917",
                kind: FileKind::Weights,
                bytes: 8_257_421,
            },
            RemoteFile {
                name: "tokens.txt",
                url: "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-ar_en_id_ja_ru_th_vi_zh-2025-02-10/resolve/c6726c1147387ad2a11148b33973135d92a55e6c/tokens.txt",
                sha256: "784f24950f6bcce1b0021035632dd60fd4617ecd8ca0581ab57d7b39d77ba5ab",
                kind: FileKind::Tokenizer,
                bytes: 195_244,
            },
        ],
    },
    // NVIDIA Nemotron 3.5 ASR: cache-aware FastConformer-RNNT with a language-ID prompt.
    // sherpa-onnx picks its NeMo streaming implementation from the decoder ONNX itself; the
    // language is a per-stream option (see speech-sherpa). Indonesian is absent from the model's
    // 39 locale tags, so it is deliberately not listed in language_support.
    ModelEntry {
        category: ModelCategory::Asr,
        id: "nemotron-3-5-asr-560ms",
        label: "Nemotron 3.5 ASR 0.6B (streaming, multilingual, int8)",
        language: Language::Multilingual,
        language_support: LanguageSupport::Languages(&[
            "english",
            "chinese",
            "spanish",
            "hindi",
            "french",
            "german",
            "japanese",
            "portuguese",
            "russian",
        ]),
        translation_source: None,
        translation_target: None,
        translation_target_prefix: None,
        kind: ModelKind::NemoStreamingTransducer,
        license: "OpenMDW-1.1",
        source: "csukuangfj2/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11",
        ram_mb: 1024,
        files: &[
            RemoteFile {
                name: "encoder.int8.onnx",
                url: "https://huggingface.co/csukuangfj2/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11/resolve/ab43d895f5985b1bbab8b6eac8607fcdc05343f3/encoder.int8.onnx",
                sha256: "012e9321373af99021415e0b0eb3ec827b4be3153be6f30d9b448fe65e896e68",
                kind: FileKind::Weights,
                bytes: 657_601_403,
            },
            RemoteFile {
                name: "decoder.int8.onnx",
                url: "https://huggingface.co/csukuangfj2/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11/resolve/ab43d895f5985b1bbab8b6eac8607fcdc05343f3/decoder.int8.onnx",
                sha256: "19f9c98fc6d0a2c33a65a43b36fdb2e914c26c0aa9764be3aebc502a1e982fb0",
                kind: FileKind::Weights,
                bytes: 14_978_075,
            },
            RemoteFile {
                name: "joiner.int8.onnx",
                url: "https://huggingface.co/csukuangfj2/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11/resolve/ab43d895f5985b1bbab8b6eac8607fcdc05343f3/joiner.int8.onnx",
                sha256: "4101c7c679a0bc30483794b27a059e34e79232aa2068d78d51231a22c8b0d7ce",
                kind: FileKind::Weights,
                bytes: 9_504_438,
            },
            RemoteFile {
                name: "tokens.txt",
                url: "https://huggingface.co/csukuangfj2/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11/resolve/ab43d895f5985b1bbab8b6eac8607fcdc05343f3/tokens.txt",
                sha256: "729cc103155bafa785f9cd45746cd41cabe97eab7182fc04d594129587958f8a",
                kind: FileKind::Tokenizer,
                bytes: 131_440,
            },
        ],
    },
    // Silero VAD: the speech boundary model used by the live streaming path. Same export that
    // sherpa-onnx's own Rust example uses; 16 kHz only.
    ModelEntry {
        category: ModelCategory::Vad,
        id: "silero-vad-int8",
        label: "Silero VAD (int8)",
        language: Language::Multilingual,
        language_support: LanguageSupport::Languages(&[]),
        translation_source: None,
        translation_target: None,
        translation_target_prefix: None,
        kind: ModelKind::Vad,
        license: "MIT",
        source: "k2-fsa/sherpa-onnx (silero-vad)",
        ram_mb: 16,
        files: &[RemoteFile {
            name: "silero_vad.int8.onnx",
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.int8.onnx",
            sha256: "c36d490aff5ab924ca6c7aeec4d8f6bd3d22db6fa17611b9c5b17eae58ac3a20",
            kind: FileKind::Weights,
            bytes: 212_860,
        }],
    },
    ModelEntry {
        category: ModelCategory::Translation,
        id: "opus-mt-en-id-ct2-int8",
        label: "Opus-MT EN→ID (CT2 int8)",
        language: Language::English,
        language_support: LanguageSupport::Languages(&["english"]),
        translation_source: Some("en"),
        translation_target: Some("id"),
        translation_target_prefix: None,
        kind: ModelKind::Translation,
        license: "Apache-2.0 / CC BY 4.0 attribution",
        source: "sankity/opus-mt-en-id-ct2-int8",
        ram_mb: 160,
        files: &[
            RemoteFile {
                name: "model.bin",
                url: "https://huggingface.co/sankity/opus-mt-en-id-ct2-int8/resolve/4b29d6dfdee6bb89d533908b1dc0bfb2d9d6acf4/model.bin",
                sha256: "2b9dc8ce6b00b40a9f1b08457fe0c8abe83b116eb88be5049d26242a41624a1b",
                kind: FileKind::Weights,
                bytes: 74_261_035,
            },
            RemoteFile {
                name: "source.spm",
                url: "https://huggingface.co/sankity/opus-mt-en-id-ct2-int8/resolve/4b29d6dfdee6bb89d533908b1dc0bfb2d9d6acf4/source.spm",
                sha256: "e88300911c2c573ec5526777a1e84bae698d20925b82dcef9c7248bb0e537ed0",
                kind: FileKind::Tokenizer,
                bytes: 795_925,
            },
            RemoteFile {
                name: "target.spm",
                url: "https://huggingface.co/sankity/opus-mt-en-id-ct2-int8/resolve/4b29d6dfdee6bb89d533908b1dc0bfb2d9d6acf4/target.spm",
                sha256: "2a8fefe71c7f26cb0c6aa1b9f0cc0f8d18006b20fe41c547af7f25b9c8333465",
                kind: FileKind::Tokenizer,
                bytes: 800_687,
            },
            RemoteFile {
                name: "shared_vocabulary.json",
                url: "https://huggingface.co/sankity/opus-mt-en-id-ct2-int8/resolve/4b29d6dfdee6bb89d533908b1dc0bfb2d9d6acf4/shared_vocabulary.json",
                sha256: "847ee565009741a6334e25486f5d17606505d387ab8f631a2c3752e165433c96",
                kind: FileKind::Config,
                bytes: 994_511,
            },
            RemoteFile {
                name: "vocab.json",
                url: "https://huggingface.co/sankity/opus-mt-en-id-ct2-int8/resolve/4b29d6dfdee6bb89d533908b1dc0bfb2d9d6acf4/vocab.json",
                sha256: "efb902a7e49901c3dcdd4b2e079419a0b6ccead3fa2cabfc90820ce1ba66e157",
                kind: FileKind::Config,
                bytes: 1_257_390,
            },
            RemoteFile {
                name: "config.json",
                url: "https://huggingface.co/sankity/opus-mt-en-id-ct2-int8/resolve/4b29d6dfdee6bb89d533908b1dc0bfb2d9d6acf4/config.json",
                sha256: "8f6496adfc930cbfecbe8281112197705c488fab47d34b4829b06d7f478909af",
                kind: FileKind::Config,
                bytes: 223,
            },
        ],
    },
    ModelEntry {
        category: ModelCategory::Translation,
        id: "opus-mt-id-en-ct2-int8",
        label: "Opus-MT ID→EN (CT2 int8)",
        language: Language::Indonesia,
        language_support: LanguageSupport::Languages(&["indonesia"]),
        translation_source: Some("id"),
        translation_target: Some("en"),
        translation_target_prefix: None,
        kind: ModelKind::Translation,
        license: "Apache-2.0 / CC BY 4.0 attribution",
        source: "sankity/opus-mt-id-en-ct2-int8",
        ram_mb: 160,
        files: &[
            RemoteFile {
                name: "model.bin",
                url: "https://huggingface.co/sankity/opus-mt-id-en-ct2-int8/resolve/ff748a8648ab95dcb635a50639c95c3e5ec144cc/model.bin",
                sha256: "0ccbb875f6544b2b17d76646902cf0e84915a0ecd7b3de0e115f63de19205c44",
                kind: FileKind::Weights,
                bytes: 74_261_035,
            },
            RemoteFile {
                name: "source.spm",
                url: "https://huggingface.co/sankity/opus-mt-id-en-ct2-int8/resolve/ff748a8648ab95dcb635a50639c95c3e5ec144cc/source.spm",
                sha256: "2a8fefe71c7f26cb0c6aa1b9f0cc0f8d18006b20fe41c547af7f25b9c8333465",
                kind: FileKind::Tokenizer,
                bytes: 800_687,
            },
            RemoteFile {
                name: "target.spm",
                url: "https://huggingface.co/sankity/opus-mt-id-en-ct2-int8/resolve/ff748a8648ab95dcb635a50639c95c3e5ec144cc/target.spm",
                sha256: "e88300911c2c573ec5526777a1e84bae698d20925b82dcef9c7248bb0e537ed0",
                kind: FileKind::Tokenizer,
                bytes: 795_925,
            },
            RemoteFile {
                name: "shared_vocabulary.json",
                url: "https://huggingface.co/sankity/opus-mt-id-en-ct2-int8/resolve/ff748a8648ab95dcb635a50639c95c3e5ec144cc/shared_vocabulary.json",
                sha256: "847ee565009741a6334e25486f5d17606505d387ab8f631a2c3752e165433c96",
                kind: FileKind::Config,
                bytes: 994_511,
            },
            RemoteFile {
                name: "vocab.json",
                url: "https://huggingface.co/sankity/opus-mt-id-en-ct2-int8/resolve/ff748a8648ab95dcb635a50639c95c3e5ec144cc/vocab.json",
                sha256: "efb902a7e49901c3dcdd4b2e079419a0b6ccead3fa2cabfc90820ce1ba66e157",
                kind: FileKind::Config,
                bytes: 1_257_390,
            },
            RemoteFile {
                name: "config.json",
                url: "https://huggingface.co/sankity/opus-mt-id-en-ct2-int8/resolve/ff748a8648ab95dcb635a50639c95c3e5ec144cc/config.json",
                sha256: "8f6496adfc930cbfecbe8281112197705c488fab47d34b4829b06d7f478909af",
                kind: FileKind::Config,
                bytes: 223,
            },
        ],
    },
];

pub fn catalog() -> &'static [ModelEntry] {
    CATALOG
}

pub fn entry(id: &str) -> Option<&'static ModelEntry> {
    CATALOG.iter().find(|entry| entry.id == id)
}

pub fn matches_language(model: &ModelEntry, selected: Language) -> bool {
    matches_language_id(model, selected.as_str())
}

pub fn matches_language_id(model: &ModelEntry, selected: &str) -> bool {
    match model.language_support {
        LanguageSupport::Languages(languages) => languages.contains(&selected),
        LanguageSupport::WhisperMultilingual => {
            speech_language(selected).is_some_and(|language| language.whisper_code.is_some())
        }
    }
}

pub fn for_language(language: Language) -> Vec<&'static ModelEntry> {
    CATALOG
        .iter()
        .filter(|model| matches_language(model, language))
        .collect()
}

pub fn for_language_id(language: &str) -> Vec<&'static ModelEntry> {
    CATALOG
        .iter()
        .filter(|model| matches_language_id(model, language))
        .collect()
}

pub fn for_category(category: ModelCategory) -> Vec<&'static ModelEntry> {
    CATALOG
        .iter()
        .filter(|model| model.category == category)
        .collect()
}

/// How a `(source, target)` translation pair is fulfilled by catalog models.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranslationRoute {
    /// Single direct model `source -> target`.
    Direct(&'static ModelEntry),
    /// Two-hop pivot through English (`source -> en`, then `en -> target`).
    Pivot {
        first: &'static ModelEntry,
        second: &'static ModelEntry,
    },
}

impl TranslationRoute {
    pub fn is_pivot(self) -> bool {
        matches!(self, Self::Pivot { .. })
    }

    pub fn models(self) -> Vec<&'static ModelEntry> {
        match self {
            Self::Direct(entry) => vec![entry],
            Self::Pivot { first, second } => vec![first, second],
        }
    }
}

fn find_pair_in<'a>(
    entries: &'a [ModelEntry],
    source: &str,
    target: &str,
) -> Option<&'a ModelEntry> {
    entries.iter().find(|model| {
        model.category == ModelCategory::Translation
            && model
                .translation_source
                .is_some_and(|value| value.eq_ignore_ascii_case(source))
            && model
                .translation_target
                .is_some_and(|value| value.eq_ignore_ascii_case(target))
    })
}

fn find_route_in<'a>(
    entries: &'a [ModelEntry],
    source: &str,
    target: &str,
) -> Option<(&'a ModelEntry, Option<&'a ModelEntry>)> {
    if source.is_empty() || target.is_empty() || source.eq_ignore_ascii_case(target) {
        return None;
    }
    if let Some(direct) = find_pair_in(entries, source, target) {
        return Some((direct, None));
    }
    if !source.eq_ignore_ascii_case("en")
        && !target.eq_ignore_ascii_case("en")
        && let (Some(first), Some(second)) = (
            find_pair_in(entries, source, "en"),
            find_pair_in(entries, "en", target),
        )
    {
        return Some((first, Some(second)));
    }
    None
}

pub fn translation_model_for_pair(source: &str, target: &str) -> Option<&'static ModelEntry> {
    find_pair_in(CATALOG, source, target)
}

pub fn translation_route(source: &str, target: &str) -> Option<TranslationRoute> {
    match find_route_in(CATALOG, source, target)? {
        (entry, None) => Some(TranslationRoute::Direct(entry)),
        (first, Some(second)) => Some(TranslationRoute::Pivot { first, second }),
    }
}

pub fn default_for(language: Language) -> &'static ModelEntry {
    match language {
        Language::English => entry("zipformer-en-20m").unwrap(),
        Language::Chinese => entry("paraformer-zh-offline").unwrap(),

        Language::Indonesia => entry("zipformer-multilingual-2025-02-10").unwrap(),
        Language::Multilingual => entry("whisper-tiny-multilingual").unwrap(),
    }
}

pub fn default_for_id(language: &str) -> Option<&'static ModelEntry> {
    let option = speech_language(language)?;
    Some(match Language::parse(option.id) {
        Some(Language::English) => default_for(Language::English),
        Some(Language::Chinese) => default_for(Language::Chinese),

        Some(Language::Indonesia) => default_for(Language::Indonesia),
        Some(Language::Multilingual) => default_for(Language::Multilingual),
        None => default_for(Language::Multilingual),
    })
}

/// Whisper multilingual models sherpa-onnx accepts for spoken language identification, smallest
/// first. The language ID model is the same Whisper checkpoint used for ASR, so no separate
/// download is needed.
pub const LID_MODEL_IDS: [&str; 3] = [
    "whisper-tiny-multilingual",
    "whisper-base-multilingual",
    "whisper-small-multilingual",
];

/// The ASR model a detected Whisper language code maps to, before checking the disk.
pub fn model_for_whisper_code(code: &str) -> Option<&'static ModelEntry> {
    default_for_id(speech_language_by_whisper_code(code)?.id)
}

/// The installed ASR model for a detected code: the language default when present, otherwise any
/// installed model that supports the language.
pub fn installed_model_for_whisper_code(code: &str) -> Option<(&'static ModelEntry, PathBuf)> {
    let language = speech_language_by_whisper_code(code)?.id;
    if let Some(default) = default_for_id(language)
        && let Some(found) = installed(default)
    {
        return Some((default, found));
    }
    for_language_id(language)
        .into_iter()
        .find_map(|model| installed(model).map(|dir| (model, dir)))
}

/// The first installed Whisper multilingual model, used to detect the spoken language.
pub fn installed_lid_model() -> Option<(&'static ModelEntry, PathBuf)> {
    LID_MODEL_IDS
        .iter()
        .filter_map(|id| entry(id))
        .find_map(|model| installed(model).map(|dir| (model, dir)))
}

/// The Silero VAD model used by the live streaming endpoint.
pub const VAD_MODEL_ID: &str = "silero-vad-int8";

pub fn installed_vad_model() -> Option<(&'static ModelEntry, PathBuf)> {
    let model = entry(VAD_MODEL_ID)?;
    let dir = model_dir(model.id).ok()?;
    files_present(model, &dir).then_some((model, dir))
}

fn installed(entry: &'static ModelEntry) -> Option<PathBuf> {
    if entry.category != ModelCategory::Asr {
        return None;
    }
    let dir = model_dir(entry.id).ok()?;
    files_present(entry, &dir).then_some(dir)
}

static DATA_ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Point storage at a platform-specific directory (the Android app's `filesDir`).
/// The first call wins; later calls are ignored so activity recreation is harmless.
pub fn set_data_root(path: impl Into<PathBuf>) {
    let _ = DATA_ROOT.set(path.into());
}

pub fn data_root() -> PathBuf {
    if let Some(root) = DATA_ROOT.get() {
        return root.clone();
    }
    #[cfg(windows)]
    {
        if let Some(base) = std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("APPDATA"))
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
        {
            return base.join("Santhra");
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
        {
            return home
                .join("Library")
                .join("Application Support")
                .join("Santhra");
        }
    }
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("share"))
        })
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("santhra")
}

pub fn models_root() -> PathBuf {
    if let Some(dir) = std::env::var_os("SANTHRA_MODELS_DIR") {
        return PathBuf::from(dir);
    }
    data_root().join("models")
}

pub fn model_dir(id: &str) -> Result<PathBuf> {
    if id.is_empty() || id.contains('/') || id.contains('\\') || id == "." || id == ".." {
        bail!("invalid model id: {id}");
    }
    Ok(models_root().join(id))
}

pub fn verify_file(path: &Path, expected: &RemoteFile) -> Result<()> {
    let meta = std::fs::metadata(path).with_context(|| format!("missing {}", path.display()))?;
    if !meta.is_file() {
        bail!("{} is not a regular file", path.display());
    }
    if meta.len() != expected.bytes {
        bail!(
            "{} has {} bytes, expected {}",
            path.display(),
            meta.len(),
            expected.bytes
        );
    }
    let mut file = File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = format!("{:x}", hasher.finalize());
    if digest != expected.sha256 {
        bail!("checksum mismatch for {}", path.display());
    }
    Ok(())
}

/// Cheap UI check: files exist and have the expected size. No hashing.
pub fn files_present(entry: &ModelEntry, dir: &Path) -> bool {
    entry.files.iter().all(|file| {
        std::fs::metadata(dir.join(file.name))
            .map(|meta| meta.is_file() && meta.len() == file.bytes)
            .unwrap_or(false)
    })
}

pub struct ResolvedModel {
    pub entry: &'static ModelEntry,
    pub dir: PathBuf,
}

pub fn resolve(entry: &'static ModelEntry, dir: &Path) -> Result<ResolvedModel> {
    for file in entry.files {
        verify_file(&dir.join(file.name), file)?;
    }
    Ok(ResolvedModel {
        entry,
        dir: dir.to_path_buf(),
    })
}

pub fn verify_model(entry: &ModelEntry, dir: &Path) -> Result<()> {
    for file in entry.files {
        verify_file(&dir.join(file.name), file)?;
    }
    Ok(())
}

pub fn uninstall_model(id: &str) -> Result<()> {
    let dir = model_dir(id)?;
    if dir.exists() {
        fs::remove_dir_all(&dir).with_context(|| format!("remove {}", dir.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_is_consistent() {
        for item in catalog() {
            assert!(
                item.id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-')
            );
            assert!(item.source.split_once('/').is_some());
            assert!(!item.files.is_empty());
            for file in item.files {
                let hosted = file.url.starts_with("https://huggingface.co/")
                    || (item.category == ModelCategory::Vad
                        && file.url.starts_with(
                            "https://github.com/k2-fsa/sherpa-onnx/releases/download/",
                        ));
                assert!(hosted, "unexpected URL for {}: {}", item.id, file.url);
                if let Some(rest) = file.url.strip_prefix("https://huggingface.co/") {
                    assert!(
                        !rest.contains("/resolve/main/"),
                        "Hugging Face URL for {} must pin a 40-char commit SHA, not main: {}",
                        item.id,
                        file.url
                    );
                    let rev = rest
                        .split("/resolve/")
                        .nth(1)
                        .and_then(|tail| tail.split('/').next())
                        .unwrap_or("");
                    assert!(
                        rev.len() == 40 && rev.bytes().all(|b| b.is_ascii_hexdigit()),
                        "Hugging Face URL for {} must use a 40-char hex commit SHA (got {rev:?})",
                        item.id
                    );
                }
                assert_eq!(file.sha256.len(), 64);
                assert!(file.bytes > 0);
            }
            assert!(
                u64::from(item.ram_mb) >= item.total_bytes() / 1_000_000,
                "{}: ram_mb {} is below its file size",
                item.id,
                item.ram_mb
            );
        }
    }

    #[test]
    fn language_and_kind_roundtrip() {
        for language in Language::ALL {
            assert_eq!(Language::parse(language.as_str()), Some(language));
        }
        for option in speech_languages() {
            assert_eq!(speech_language(option.id), Some(option));
        }
        for entry in catalog() {
            assert_eq!(ModelKind::parse(entry.kind.as_str()), Some(entry.kind));
        }
    }

    #[test]
    fn whisper_codes_map_to_speech_languages() {
        assert_eq!(
            speech_language_by_whisper_code("en").map(|l| l.id),
            Some("english")
        );
        assert_eq!(
            speech_language_by_whisper_code("zh").map(|l| l.id),
            Some("chinese")
        );
        assert_eq!(
            speech_language_by_whisper_code("id").map(|l| l.id),
            Some("indonesia")
        );
        assert!(speech_language_by_whisper_code("jw").is_none());
        assert!(speech_language_by_whisper_code("").is_none());
    }

    #[test]
    fn detected_code_prefers_the_language_default_model() {
        assert_eq!(
            model_for_whisper_code("id").unwrap().id,
            "zipformer-multilingual-2025-02-10"
        );
        assert_eq!(model_for_whisper_code("en").unwrap().id, "zipformer-en-20m");
        assert_eq!(
            model_for_whisper_code("fr").unwrap().id,
            "whisper-tiny-multilingual"
        );
        assert!(model_for_whisper_code("jw").is_none());
    }

    #[test]
    fn language_id_models_are_the_whisper_multilingual_ones() {
        assert_eq!(LID_MODEL_IDS.len(), 3);
        for id in LID_MODEL_IDS {
            let model = entry(id).unwrap();
            assert_eq!(model.category, ModelCategory::Asr);
            assert_eq!(model.kind, ModelKind::WhisperOffline);
            assert!(matches!(
                model.language_support,
                LanguageSupport::WhisperMultilingual
            ));
        }
    }

    #[test]
    fn vad_model_is_registered_for_streaming() {
        let vad = entry(VAD_MODEL_ID).unwrap();
        assert_eq!(vad.category, ModelCategory::Vad);
        assert_eq!(vad.kind, ModelKind::Vad);
        assert_eq!(vad.files[0].name, "silero_vad.int8.onnx");
        assert_eq!(vad.files[0].bytes, 212_860);
        assert!(!vad.kind.is_streaming());
        assert!(ModelKind::ZipformerTransducer.is_streaming());
        assert!(ModelKind::ParaformerOnline.is_streaming());
        assert!(ModelKind::NemoStreamingTransducer.is_streaming());
        assert!(!ModelKind::WhisperOffline.is_streaming());
        assert!(!ModelKind::ParaformerOffline.is_streaming());
        assert!(!ModelKind::Translation.is_streaming());
    }

    #[test]
    fn model_language_capabilities_are_explicit() {
        let whisper_tiny = entry("whisper-tiny-multilingual").unwrap();
        let whisper_base = entry("whisper-base-multilingual").unwrap();
        let whisper_small = entry("whisper-small-multilingual").unwrap();
        let zipformer_english = entry("zipformer-en-20m").unwrap();
        let paraformer_chinese = entry("paraformer-zh-offline").unwrap();
        let nemotron = entry("nemotron-3-5-asr-560ms").unwrap();
        let zipformer_multilingual = entry("zipformer-multilingual-2025-02-10").unwrap();

        for model in [whisper_tiny, whisper_base, whisper_small] {
            assert!(matches_language_id(model, "french"));
            assert!(matches_language_id(model, "japanese"));
            assert!(matches_language_id(model, "indonesia"));
            assert!(!matches_language_id(model, "multilingual"));
            assert!(!matches_language_id(model, "afrikaans"));
            assert!(!matches_language_id(model, "not-a-language"));
        }
        assert!(matches_language_id(zipformer_english, "english"));
        assert!(!matches_language_id(zipformer_english, "french"));
        assert!(matches_language_id(paraformer_chinese, "chinese"));
        assert!(!matches_language_id(paraformer_chinese, "english"));
        for language in [
            "english",
            "chinese",
            "spanish",
            "hindi",
            "french",
            "german",
            "japanese",
            "portuguese",
            "russian",
        ] {
            assert!(matches_language_id(nemotron, language));
        }
        assert!(!matches_language_id(nemotron, "indonesia"));
        assert!(!matches_language_id(nemotron, "multilingual"));
        for language in ["english", "chinese", "indonesia", "japanese", "russian"] {
            assert!(matches_language_id(zipformer_multilingual, language));
        }
        assert!(!matches_language_id(zipformer_multilingual, "french"));
        assert!(!matches_language_id(zipformer_multilingual, "multilingual"));
        let whisper_tiny_id = entry("whisper-tiny-id").unwrap();
        assert!(matches_language_id(whisper_tiny_id, "indonesia"));
        assert!(!matches_language_id(whisper_tiny_id, "english"));
        assert!(!matches_language_id(whisper_tiny_id, "multilingual"));
        assert_eq!(
            default_for_id("french").unwrap().id,
            "whisper-tiny-multilingual"
        );
        assert_eq!(default_for_id("english").unwrap().id, "zipformer-en-20m");
        assert_eq!(
            default_for_id("indonesia").unwrap().id,
            "zipformer-multilingual-2025-02-10"
        );
        assert!(default_for_id("afrikaans").is_none());
        assert!(default_for_id("multilingual").is_none());
    }

    #[test]
    fn selectable_languages_are_limited_to_the_supported_set() {
        let ids: Vec<_> = speech_languages()
            .iter()
            .map(|language| language.id)
            .collect();
        assert_eq!(
            ids,
            [
                "english",
                "chinese",
                "spanish",
                "hindi",
                "indonesia",
                "french",
                "german",
                "japanese",
                "portuguese",
                "russian",
            ]
        );
        assert_eq!(
            speech_language("chinese").unwrap().label,
            "Mandarin Chinese"
        );
        assert!(speech_language("multilingual").is_none());
    }

    #[test]
    fn language_filter_lists_every_compatible_model() {
        let french_models = for_language_id("french");
        assert_eq!(french_models.len(), 4);
        assert!(
            french_models
                .iter()
                .any(|model| model.id == "nemotron-3-5-asr-560ms")
        );
        assert!(
            french_models
                .iter()
                .any(|model| model.id == "whisper-tiny-multilingual")
        );
        assert!(
            french_models
                .iter()
                .any(|model| model.id == "whisper-base-multilingual")
        );
        assert!(
            french_models
                .iter()
                .any(|model| model.id == "whisper-small-multilingual")
        );
        assert_eq!(for_language_id("chinese").len(), 7);
        let indonesia_models = for_language_id("indonesia");
        assert_eq!(indonesia_models.len(), 6);
        assert!(
            indonesia_models
                .iter()
                .any(|model| model.id == "opus-mt-id-en-ct2-int8")
        );
        assert!(
            indonesia_models
                .iter()
                .any(|model| model.id == "whisper-tiny-id")
        );
        assert!(
            indonesia_models
                .iter()
                .any(|model| model.id == "zipformer-multilingual-2025-02-10")
        );
        assert!(for_language_id("unknown").is_empty());
    }

    #[test]
    fn whisper_language_codes_are_available_for_multilingual_choices() {
        assert_eq!(whisper_language_code("spanish"), Some("es"));
        assert_eq!(whisper_language_code("indonesia"), Some("id"));
        assert_eq!(whisper_language_code("multilingual"), None);
        assert_eq!(whisper_language_code("unknown"), None);
    }

    #[test]
    fn model_ids_cannot_escape_root() {
        assert!(model_dir("../evil").is_err());
        assert!(model_dir("a/b").is_err());
        assert!(model_dir("good-id").is_ok());
    }

    #[test]
    fn catalog_categories_and_translation_entries() {
        assert_eq!(for_category(ModelCategory::Asr).len(), 9);
        let translations = for_category(ModelCategory::Translation);
        assert_eq!(translations.len(), 2);
        for model in translations {
            assert_eq!(model.kind, ModelKind::Translation);
            assert!(model.translation_source.is_some());
            assert!(model.translation_target.is_some());
            assert!(model.files.iter().any(|f| f.kind == FileKind::Weights));
            assert!(model.files.iter().any(|f| f.kind == FileKind::Tokenizer));
        }
        assert_eq!(ModelCategory::parse("asr"), Some(ModelCategory::Asr));
        assert!(ModelCategory::parse("unknown").is_none());
        assert_eq!(
            ModelKind::parse("translation"),
            Some(ModelKind::Translation)
        );
    }

    #[test]
    fn translation_model_checksums_match_published_artifacts() {
        let en_id = entry("opus-mt-en-id-ct2-int8").unwrap();
        assert_eq!(en_id.translation_source, Some("en"));
        assert_eq!(en_id.translation_target, Some("id"));
        assert_eq!(en_id.total_bytes(), 78_109_771);
        assert_eq!(
            en_id
                .files
                .iter()
                .find(|f| f.name == "model.bin")
                .unwrap()
                .sha256,
            "2b9dc8ce6b00b40a9f1b08457fe0c8abe83b116eb88be5049d26242a41624a1b"
        );
        let id_en = entry("opus-mt-id-en-ct2-int8").unwrap();
        assert_eq!(id_en.translation_source, Some("id"));
        assert_eq!(id_en.translation_target, Some("en"));
    }

    #[test]
    fn translation_routing_supports_direct_pivot_and_rejects_invalid_pairs() {
        let en_id = entry("opus-mt-en-id-ct2-int8").unwrap();
        let id_en = entry("opus-mt-id-en-ct2-int8").unwrap();

        assert_eq!(
            translation_model_for_pair("EN", "ID").map(|m| m.id),
            Some("opus-mt-en-id-ct2-int8")
        );
        assert!(translation_model_for_pair("xx", "yy").is_none());

        let direct = translation_route("en", "id").unwrap();
        assert_eq!(direct, TranslationRoute::Direct(en_id));
        assert!(!direct.is_pivot());
        assert_eq!(direct.models(), vec![en_id]);

        assert_eq!(
            translation_route("ID", "en"),
            Some(TranslationRoute::Direct(id_en))
        );
        assert_eq!(translation_route("en", "en"), None);
        assert_eq!(translation_route("", "en"), None);
        assert_eq!(translation_route("en", ""), None);
        assert_eq!(translation_route("xx", "yy"), None);

        let pivot = TranslationRoute::Pivot {
            first: id_en,
            second: en_id,
        };
        assert!(pivot.is_pivot());
        assert_eq!(pivot.models(), vec![id_en, en_id]);

        let sample = [
            ModelEntry {
                id: "ja-en",
                label: "JA->EN",
                category: ModelCategory::Translation,
                language: Language::Multilingual,
                language_support: LanguageSupport::Languages(&["japanese"]),
                translation_source: Some("ja"),
                translation_target: Some("en"),
                translation_target_prefix: None,
                kind: ModelKind::Translation,
                license: "Apache-2.0",
                source: "test/ja-en",
                ram_mb: 100,
                files: &[],
            },
            ModelEntry {
                id: "en-id",
                label: "EN->ID",
                category: ModelCategory::Translation,
                language: Language::English,
                language_support: LanguageSupport::Languages(&["english"]),
                translation_source: Some("en"),
                translation_target: Some("id"),
                translation_target_prefix: Some(">>ind<<"),
                kind: ModelKind::Translation,
                license: "Apache-2.0",
                source: "test/en-id",
                ram_mb: 100,
                files: &[],
            },
        ];

        assert_eq!(
            find_route_in(&sample, "JA", "ID").map(|(a, b)| (a.id, b.map(|m| m.id))),
            Some(("ja-en", Some("en-id")))
        );
        assert_eq!(
            find_route_in(&sample, "ja", "en").map(|(a, b)| (a.id, b.map(|m| m.id))),
            Some(("ja-en", None))
        );
        assert_eq!(find_route_in(&sample, "ja", "ja"), None);
        assert_eq!(find_route_in(&sample, "ja", "fr"), None);
        assert_eq!(find_route_in(&sample, "en", "fr"), None);
    }
}
