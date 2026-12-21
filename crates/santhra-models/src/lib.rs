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
    ModelEntry {
        category: ModelCategory::Translation,
        id: "opus-mt-en-zh-ct2-int8",
        label: "Opus-MT EN→ZH (CT2 int8)",
        language: Language::English,
        language_support: LanguageSupport::Languages(&["english"]),
        translation_source: Some("en"),
        translation_target: Some("zh"),
        translation_target_prefix: Some(">>cmn_Hans<<"),
        kind: ModelKind::Translation,
        license: "Apache-2.0 / CC BY 4.0 attribution",
        source: "sankity/opus-mt-en-zh-ct2-int8",
        ram_mb: 160,
        files: &[
            RemoteFile {
                name: "model.bin",
                url: "https://huggingface.co/sankity/opus-mt-en-zh-ct2-int8/resolve/c0e4249e268c25d78771f0e9784665c7f03c94f3/model.bin",
                sha256: "327584c20bb83c7e89d595bcfa30b6ef3771c10816f707e892c4bbb1f808a8fb",
                kind: FileKind::Weights,
                bytes: 79_567_635,
            },
            RemoteFile {
                name: "source.spm",
                url: "https://huggingface.co/sankity/opus-mt-en-zh-ct2-int8/resolve/c0e4249e268c25d78771f0e9784665c7f03c94f3/source.spm",
                sha256: "5775ddc9e3ff2fae91554da56468ad35ff56edaba870fea74447bc7234bfdaa8",
                kind: FileKind::Tokenizer,
                bytes: 806_435,
            },
            RemoteFile {
                name: "target.spm",
                url: "https://huggingface.co/sankity/opus-mt-en-zh-ct2-int8/resolve/c0e4249e268c25d78771f0e9784665c7f03c94f3/target.spm",
                sha256: "81dc94efa84e4025ef38d25d5d07429fe41e3eb29d44003f1db6fe98487b0052",
                kind: FileKind::Tokenizer,
                bytes: 804_600,
            },
            RemoteFile {
                name: "shared_vocabulary.json",
                url: "https://huggingface.co/sankity/opus-mt-en-zh-ct2-int8/resolve/c0e4249e268c25d78771f0e9784665c7f03c94f3/shared_vocabulary.json",
                sha256: "37314a6abb25ed8f8497498aeeb31fcea98de892bf00ff7c2e8c966b26fe0b82",
                kind: FileKind::Config,
                bytes: 1_303_887,
            },
            RemoteFile {
                name: "vocab.json",
                url: "https://huggingface.co/sankity/opus-mt-en-zh-ct2-int8/resolve/c0e4249e268c25d78771f0e9784665c7f03c94f3/vocab.json",
                sha256: "f1832ca38f7aa158b9a944ff583e4901e6b37d9d4ad9241f03838e636e9cfb03",
                kind: FileKind::Config,
                bytes: 1_617_791,
            },
            RemoteFile {
                name: "config.json",
                url: "https://huggingface.co/sankity/opus-mt-en-zh-ct2-int8/resolve/c0e4249e268c25d78771f0e9784665c7f03c94f3/config.json",
                sha256: "8aea4e5df7a25e824bdeb73b97f969c56ef13e1cd6ff74cd64f886311099daa8",
                kind: FileKind::Config,
                bytes: 287,
            },
        ],
    },
    ModelEntry {
        category: ModelCategory::Translation,
        id: "opus-mt-zh-en-ct2-int8",
        label: "Opus-MT ZH→EN (CT2 int8)",
        language: Language::Chinese,
        language_support: LanguageSupport::Languages(&["chinese"]),
        translation_source: Some("zh"),
        translation_target: Some("en"),
        translation_target_prefix: None,
        kind: ModelKind::Translation,
        license: "CC BY 4.0 attribution",
        source: "sankity/opus-mt-zh-en-ct2-int8",
        ram_mb: 160,
        files: &[
            RemoteFile {
                name: "model.bin",
                url: "https://huggingface.co/sankity/opus-mt-zh-en-ct2-int8/resolve/f3fc5a7b4c5c4775ae881b32a89642e765ff591f/model.bin",
                sha256: "e4955858cae9542bef37424a9b79720e3db2f32501fe62264c0cd3eac6319777",
                kind: FileKind::Weights,
                bytes: 79_567_635,
            },
            RemoteFile {
                name: "source.spm",
                url: "https://huggingface.co/sankity/opus-mt-zh-en-ct2-int8/resolve/f3fc5a7b4c5c4775ae881b32a89642e765ff591f/source.spm",
                sha256: "e27a3a1b539f4959ec72ea60e453f49156289f95d4e6000b29332efc45616203",
                kind: FileKind::Tokenizer,
                bytes: 804_677,
            },
            RemoteFile {
                name: "target.spm",
                url: "https://huggingface.co/sankity/opus-mt-zh-en-ct2-int8/resolve/f3fc5a7b4c5c4775ae881b32a89642e765ff591f/target.spm",
                sha256: "6a881f4717cd7265f53fea54fd3dc689c767c05338fac7a4590f3088cb2d7855",
                kind: FileKind::Tokenizer,
                bytes: 806_530,
            },
            RemoteFile {
                name: "shared_vocabulary.json",
                url: "https://huggingface.co/sankity/opus-mt-zh-en-ct2-int8/resolve/f3fc5a7b4c5c4775ae881b32a89642e765ff591f/shared_vocabulary.json",
                sha256: "acbf13516c56af2bb78ebdb770c2e4648fd8232ddd17af75298119cbfa7ee33d",
                kind: FileKind::Config,
                bytes: 1_303_998,
            },
            RemoteFile {
                name: "vocab.json",
                url: "https://huggingface.co/sankity/opus-mt-zh-en-ct2-int8/resolve/f3fc5a7b4c5c4775ae881b32a89642e765ff591f/vocab.json",
                sha256: "c0f79ee4c413ccb24cd808a0c727eec85b2130f23c82802cc1caeb07b5f0d458",
                kind: FileKind::Config,
                bytes: 1_617_902,
            },
            RemoteFile {
                name: "config.json",
                url: "https://huggingface.co/sankity/opus-mt-zh-en-ct2-int8/resolve/f3fc5a7b4c5c4775ae881b32a89642e765ff591f/config.json",
                sha256: "8aea4e5df7a25e824bdeb73b97f969c56ef13e1cd6ff74cd64f886311099daa8",
                kind: FileKind::Config,
                bytes: 287,
            },
        ],
    },
    ModelEntry {
        category: ModelCategory::Translation,
        id: "opus-mt-en-es-ct2-int8",
        label: "Opus-MT EN→ES (CT2 int8)",
        language: Language::English,
        language_support: LanguageSupport::Languages(&["english"]),
        translation_source: Some("en"),
        translation_target: Some("es"),
        translation_target_prefix: None,
        kind: ModelKind::Translation,
        license: "Apache-2.0 / CC BY 4.0 attribution",
        source: "sankity/opus-mt-en-es-ct2-int8",
        ram_mb: 160,
        files: &[
            RemoteFile {
                name: "model.bin",
                url: "https://huggingface.co/sankity/opus-mt-en-es-ct2-int8/resolve/6f8c7309ba3d99da6650c42dcff3fc1196d32494/model.bin",
                sha256: "30c5c2de08329c61860777fbe471e2dd413f64adbde543b2848b5ac3b5d6f865",
                kind: FileKind::Weights,
                bytes: 79_567_635,
            },
            RemoteFile {
                name: "source.spm",
                url: "https://huggingface.co/sankity/opus-mt-en-es-ct2-int8/resolve/6f8c7309ba3d99da6650c42dcff3fc1196d32494/source.spm",
                sha256: "4dd547c24816a335e7b0b2e63376a8f1b3cbfc671eda5ab808dd44fdadaa8791",
                kind: FileKind::Tokenizer,
                bytes: 801_636,
            },
            RemoteFile {
                name: "target.spm",
                url: "https://huggingface.co/sankity/opus-mt-en-es-ct2-int8/resolve/6f8c7309ba3d99da6650c42dcff3fc1196d32494/target.spm",
                sha256: "e236ee6d866b635c0142114f8647f39831f9d92534aa2aad75c942f6a78ad0e3",
                kind: FileKind::Tokenizer,
                bytes: 825_924,
            },
            RemoteFile {
                name: "shared_vocabulary.json",
                url: "https://huggingface.co/sankity/opus-mt-en-es-ct2-int8/resolve/6f8c7309ba3d99da6650c42dcff3fc1196d32494/shared_vocabulary.json",
                sha256: "040e48c9d00734f48506e052695837720bd1f6aa01c70636cde83038362baf19",
                kind: FileKind::Config,
                bytes: 1_276_136,
            },
            RemoteFile {
                name: "vocab.json",
                url: "https://huggingface.co/sankity/opus-mt-en-es-ct2-int8/resolve/6f8c7309ba3d99da6650c42dcff3fc1196d32494/vocab.json",
                sha256: "257f346d7a6b2ecceafcca8ba05648ce2fd68dfaf105fb0e913dca7198f3f6d5",
                kind: FileKind::Config,
                bytes: 1_590_040,
            },
            RemoteFile {
                name: "config.json",
                url: "https://huggingface.co/sankity/opus-mt-en-es-ct2-int8/resolve/6f8c7309ba3d99da6650c42dcff3fc1196d32494/config.json",
                sha256: "8aea4e5df7a25e824bdeb73b97f969c56ef13e1cd6ff74cd64f886311099daa8",
                kind: FileKind::Config,
                bytes: 287,
            },
        ],
    },
    ModelEntry {
        category: ModelCategory::Translation,
        id: "opus-mt-es-en-ct2-int8",
        label: "Opus-MT ES→EN (CT2 int8)",
        language: Language::Multilingual,
        language_support: LanguageSupport::Languages(&["spanish"]),
        translation_source: Some("es"),
        translation_target: Some("en"),
        translation_target_prefix: None,
        kind: ModelKind::Translation,
        license: "Apache-2.0 / CC BY 4.0 attribution",
        source: "sankity/opus-mt-es-en-ct2-int8",
        ram_mb: 160,
        files: &[
            RemoteFile {
                name: "model.bin",
                url: "https://huggingface.co/sankity/opus-mt-es-en-ct2-int8/resolve/ea4b5c4064a2a70cb1fb92bb5613a9bac3e0c938/model.bin",
                sha256: "44c5adc2c680f27c14c991e5ab7f74f38b41597153f7123bc8f6455f09a3b38b",
                kind: FileKind::Weights,
                bytes: 79_567_635,
            },
            RemoteFile {
                name: "source.spm",
                url: "https://huggingface.co/sankity/opus-mt-es-en-ct2-int8/resolve/ea4b5c4064a2a70cb1fb92bb5613a9bac3e0c938/source.spm",
                sha256: "e236ee6d866b635c0142114f8647f39831f9d92534aa2aad75c942f6a78ad0e3",
                kind: FileKind::Tokenizer,
                bytes: 825_924,
            },
            RemoteFile {
                name: "target.spm",
                url: "https://huggingface.co/sankity/opus-mt-es-en-ct2-int8/resolve/ea4b5c4064a2a70cb1fb92bb5613a9bac3e0c938/target.spm",
                sha256: "4dd547c24816a335e7b0b2e63376a8f1b3cbfc671eda5ab808dd44fdadaa8791",
                kind: FileKind::Tokenizer,
                bytes: 801_636,
            },
            RemoteFile {
                name: "shared_vocabulary.json",
                url: "https://huggingface.co/sankity/opus-mt-es-en-ct2-int8/resolve/ea4b5c4064a2a70cb1fb92bb5613a9bac3e0c938/shared_vocabulary.json",
                sha256: "040e48c9d00734f48506e052695837720bd1f6aa01c70636cde83038362baf19",
                kind: FileKind::Config,
                bytes: 1_276_136,
            },
            RemoteFile {
                name: "vocab.json",
                url: "https://huggingface.co/sankity/opus-mt-es-en-ct2-int8/resolve/ea4b5c4064a2a70cb1fb92bb5613a9bac3e0c938/vocab.json",
                sha256: "257f346d7a6b2ecceafcca8ba05648ce2fd68dfaf105fb0e913dca7198f3f6d5",
                kind: FileKind::Config,
                bytes: 1_590_040,
            },
            RemoteFile {
                name: "config.json",
                url: "https://huggingface.co/sankity/opus-mt-es-en-ct2-int8/resolve/ea4b5c4064a2a70cb1fb92bb5613a9bac3e0c938/config.json",
                sha256: "8aea4e5df7a25e824bdeb73b97f969c56ef13e1cd6ff74cd64f886311099daa8",
                kind: FileKind::Config,
                bytes: 287,
            },
        ],
    },
    ModelEntry {
        category: ModelCategory::Translation,
        id: "opus-mt-en-hi-ct2-int8",
        label: "Opus-MT EN→HI (CT2 int8)",
        language: Language::English,
        language_support: LanguageSupport::Languages(&["english"]),
        translation_source: Some("en"),
        translation_target: Some("hi"),
        translation_target_prefix: None,
        kind: ModelKind::Translation,
        license: "Apache-2.0 / CC BY 4.0 attribution",
        source: "sankity/opus-mt-en-hi-ct2-int8",
        ram_mb: 160,
        files: &[
            RemoteFile {
                name: "model.bin",
                url: "https://huggingface.co/sankity/opus-mt-en-hi-ct2-int8/resolve/98f5561af4baa776d877c0efe4691a972d50ff5a/model.bin",
                sha256: "29c1207b3ee52185d4e2cc8333d7a1d9b277b103747b9e0c1efbfc29828f6250",
                kind: FileKind::Weights,
                bytes: 77_981_115,
            },
            RemoteFile {
                name: "source.spm",
                url: "https://huggingface.co/sankity/opus-mt-en-hi-ct2-int8/resolve/98f5561af4baa776d877c0efe4691a972d50ff5a/source.spm",
                sha256: "fd4e951487aed00bae6a6c2ee4ef5d8d1db05fd098b19b608046c9334b58d24d",
                kind: FileKind::Tokenizer,
                bytes: 812_240,
            },
            RemoteFile {
                name: "target.spm",
                url: "https://huggingface.co/sankity/opus-mt-en-hi-ct2-int8/resolve/98f5561af4baa776d877c0efe4691a972d50ff5a/target.spm",
                sha256: "f5529d3a72f8c1d5f7e357f1b6fd30e3cf58f6e1ba0401db135a118ac92f4a76",
                kind: FileKind::Tokenizer,
                bytes: 1_067_935,
            },
            RemoteFile {
                name: "shared_vocabulary.json",
                url: "https://huggingface.co/sankity/opus-mt-en-hi-ct2-int8/resolve/98f5561af4baa776d877c0efe4691a972d50ff5a/shared_vocabulary.json",
                sha256: "076550916e3005e2d5d2255b918d56b77b0b125f837f92a927c972a7d532defb",
                kind: FileKind::Config,
                bytes: 1_799_187,
            },
            RemoteFile {
                name: "vocab.json",
                url: "https://huggingface.co/sankity/opus-mt-en-hi-ct2-int8/resolve/98f5561af4baa776d877c0efe4691a972d50ff5a/vocab.json",
                sha256: "4126cbe0acd618982d6fe0c4f7866b6545617b0dfe0ebdd17b8a2dcd4d9a3a40",
                kind: FileKind::Config,
                bytes: 2_097_836,
            },
            RemoteFile {
                name: "config.json",
                url: "https://huggingface.co/sankity/opus-mt-en-hi-ct2-int8/resolve/98f5561af4baa776d877c0efe4691a972d50ff5a/config.json",
                sha256: "8aea4e5df7a25e824bdeb73b97f969c56ef13e1cd6ff74cd64f886311099daa8",
                kind: FileKind::Config,
                bytes: 287,
            },
        ],
    },
    ModelEntry {
        category: ModelCategory::Translation,
        id: "opus-mt-hi-en-ct2-int8",
        label: "Opus-MT HI→EN (CT2 int8)",
        language: Language::Multilingual,
        language_support: LanguageSupport::Languages(&["hindi"]),
        translation_source: Some("hi"),
        translation_target: Some("en"),
        translation_target_prefix: None,
        kind: ModelKind::Translation,
        license: "Apache-2.0 / CC BY 4.0 attribution",
        source: "sankity/opus-mt-hi-en-ct2-int8",
        ram_mb: 160,
        files: &[
            RemoteFile {
                name: "model.bin",
                url: "https://huggingface.co/sankity/opus-mt-hi-en-ct2-int8/resolve/b13176e5d180689a8fa0361f690de7ba6eed8dd9/model.bin",
                sha256: "d6230c2d1789548608efcc79e93fd34e04e8b3204c61e2ddd8e14c15c12d10f9",
                kind: FileKind::Weights,
                bytes: 77_553_155,
            },
            RemoteFile {
                name: "source.spm",
                url: "https://huggingface.co/sankity/opus-mt-hi-en-ct2-int8/resolve/b13176e5d180689a8fa0361f690de7ba6eed8dd9/source.spm",
                sha256: "dd20c408ec4568361d32b41080e3f6fa5b82895135bd25c2747b2c145e42d07b",
                kind: FileKind::Tokenizer,
                bytes: 1_057_690,
            },
            RemoteFile {
                name: "target.spm",
                url: "https://huggingface.co/sankity/opus-mt-hi-en-ct2-int8/resolve/b13176e5d180689a8fa0361f690de7ba6eed8dd9/target.spm",
                sha256: "5e29ae4dc88885934c6c9de3aa93755484485d8b4eb545ee5f46821621c11671",
                kind: FileKind::Tokenizer,
                bytes: 813_128,
            },
            RemoteFile {
                name: "shared_vocabulary.json",
                url: "https://huggingface.co/sankity/opus-mt-hi-en-ct2-int8/resolve/b13176e5d180689a8fa0361f690de7ba6eed8dd9/shared_vocabulary.json",
                sha256: "8a3899651f1e77c19851fb9981981b7fc02c72e7e53cbed6458d1be051cdd581",
                kind: FileKind::Config,
                bytes: 1_762_919,
            },
            RemoteFile {
                name: "vocab.json",
                url: "https://huggingface.co/sankity/opus-mt-hi-en-ct2-int8/resolve/b13176e5d180689a8fa0361f690de7ba6eed8dd9/vocab.json",
                sha256: "bbc167fda76fc7c321331b91024aad4ea1132bed7fab4246ba9819b7cab5ad97",
                kind: FileKind::Config,
                bytes: 2_057_453,
            },
            RemoteFile {
                name: "config.json",
                url: "https://huggingface.co/sankity/opus-mt-hi-en-ct2-int8/resolve/b13176e5d180689a8fa0361f690de7ba6eed8dd9/config.json",
                sha256: "8aea4e5df7a25e824bdeb73b97f969c56ef13e1cd6ff74cd64f886311099daa8",
                kind: FileKind::Config,
                bytes: 287,
            },
        ],
    },
    ModelEntry {
        category: ModelCategory::Translation,
        id: "opus-mt-en-fr-ct2-int8",
        label: "Opus-MT EN→FR (CT2 int8)",
        language: Language::English,
        language_support: LanguageSupport::Languages(&["english"]),
        translation_source: Some("en"),
        translation_target: Some("fr"),
        translation_target_prefix: None,
        kind: ModelKind::Translation,
        license: "Apache-2.0 / CC BY 4.0 attribution",
        source: "sankity/opus-mt-en-fr-ct2-int8",
        ram_mb: 160,
        files: &[
            RemoteFile {
                name: "model.bin",
                url: "https://huggingface.co/sankity/opus-mt-en-fr-ct2-int8/resolve/c049e976133ad4d463b28ae2a3bcd76a721c9664/model.bin",
                sha256: "236b63e3029611a328693d704067ebdd75b800e5b3011cdec3dad4287fd29a36",
                kind: FileKind::Weights,
                bytes: 76_714_395,
            },
            RemoteFile {
                name: "source.spm",
                url: "https://huggingface.co/sankity/opus-mt-en-fr-ct2-int8/resolve/c049e976133ad4d463b28ae2a3bcd76a721c9664/source.spm",
                sha256: "173e9f493a668fe396d599e28d414a201193094e6ffd7a4678e5aab0f6d3d838",
                kind: FileKind::Tokenizer,
                bytes: 778_395,
            },
            RemoteFile {
                name: "target.spm",
                url: "https://huggingface.co/sankity/opus-mt-en-fr-ct2-int8/resolve/c049e976133ad4d463b28ae2a3bcd76a721c9664/target.spm",
                sha256: "78d0e717c77053f1c4b856d8661d9cb87c64f083a35418c087b9146300e4f585",
                kind: FileKind::Tokenizer,
                bytes: 802_397,
            },
            RemoteFile {
                name: "shared_vocabulary.json",
                url: "https://huggingface.co/sankity/opus-mt-en-fr-ct2-int8/resolve/c049e976133ad4d463b28ae2a3bcd76a721c9664/shared_vocabulary.json",
                sha256: "a157eb51a42817dd1ae4bc46cecf66e591ab32641df936da292bd09f2728631b",
                kind: FileKind::Config,
                bytes: 1_052_697,
            },
            RemoteFile {
                name: "vocab.json",
                url: "https://huggingface.co/sankity/opus-mt-en-fr-ct2-int8/resolve/c049e976133ad4d463b28ae2a3bcd76a721c9664/vocab.json",
                sha256: "945c604346ce15ce4aff9001001e7f925e336d942c4087017f191871162cbdc4",
                kind: FileKind::Config,
                bytes: 1_339_166,
            },
            RemoteFile {
                name: "config.json",
                url: "https://huggingface.co/sankity/opus-mt-en-fr-ct2-int8/resolve/c049e976133ad4d463b28ae2a3bcd76a721c9664/config.json",
                sha256: "8aea4e5df7a25e824bdeb73b97f969c56ef13e1cd6ff74cd64f886311099daa8",
                kind: FileKind::Config,
                bytes: 287,
            },
        ],
    },
    ModelEntry {
        category: ModelCategory::Translation,
        id: "opus-mt-fr-en-ct2-int8",
        label: "Opus-MT FR→EN (CT2 int8)",
        language: Language::Multilingual,
        language_support: LanguageSupport::Languages(&["french"]),
        translation_source: Some("fr"),
        translation_target: Some("en"),
        translation_target_prefix: None,
        kind: ModelKind::Translation,
        license: "Apache-2.0 / CC BY 4.0 attribution",
        source: "sankity/opus-mt-fr-en-ct2-int8",
        ram_mb: 160,
        files: &[
            RemoteFile {
                name: "model.bin",
                url: "https://huggingface.co/sankity/opus-mt-fr-en-ct2-int8/resolve/c76f558092a818f63635f586becc9ef4e9938bfc/model.bin",
                sha256: "8c070c110a94dca4693be7c93ecbfdd09bce99eefbf902b1e7b45cbea2a10fd4",
                kind: FileKind::Weights,
                bytes: 76_714_395,
            },
            RemoteFile {
                name: "source.spm",
                url: "https://huggingface.co/sankity/opus-mt-fr-en-ct2-int8/resolve/c76f558092a818f63635f586becc9ef4e9938bfc/source.spm",
                sha256: "78d0e717c77053f1c4b856d8661d9cb87c64f083a35418c087b9146300e4f585",
                kind: FileKind::Tokenizer,
                bytes: 802_397,
            },
            RemoteFile {
                name: "target.spm",
                url: "https://huggingface.co/sankity/opus-mt-fr-en-ct2-int8/resolve/c76f558092a818f63635f586becc9ef4e9938bfc/target.spm",
                sha256: "173e9f493a668fe396d599e28d414a201193094e6ffd7a4678e5aab0f6d3d838",
                kind: FileKind::Tokenizer,
                bytes: 778_395,
            },
            RemoteFile {
                name: "shared_vocabulary.json",
                url: "https://huggingface.co/sankity/opus-mt-fr-en-ct2-int8/resolve/c76f558092a818f63635f586becc9ef4e9938bfc/shared_vocabulary.json",
                sha256: "a157eb51a42817dd1ae4bc46cecf66e591ab32641df936da292bd09f2728631b",
                kind: FileKind::Config,
                bytes: 1_052_697,
            },
            RemoteFile {
                name: "vocab.json",
                url: "https://huggingface.co/sankity/opus-mt-fr-en-ct2-int8/resolve/c76f558092a818f63635f586becc9ef4e9938bfc/vocab.json",
                sha256: "945c604346ce15ce4aff9001001e7f925e336d942c4087017f191871162cbdc4",
                kind: FileKind::Config,
                bytes: 1_339_166,
            },
            RemoteFile {
                name: "config.json",
                url: "https://huggingface.co/sankity/opus-mt-fr-en-ct2-int8/resolve/c76f558092a818f63635f586becc9ef4e9938bfc/config.json",
                sha256: "8aea4e5df7a25e824bdeb73b97f969c56ef13e1cd6ff74cd64f886311099daa8",
                kind: FileKind::Config,
                bytes: 287,
            },
        ],
    },
    ModelEntry {
        category: ModelCategory::Translation,
        id: "opus-mt-en-de-ct2-int8",
        label: "Opus-MT EN→DE (CT2 int8)",
        language: Language::English,
        language_support: LanguageSupport::Languages(&["english"]),
        translation_source: Some("en"),
        translation_target: Some("de"),
        translation_target_prefix: None,
        kind: ModelKind::Translation,
        license: "CC BY 4.0 attribution",
        source: "sankity/opus-mt-en-de-ct2-int8",
        ram_mb: 160,
        files: &[
            RemoteFile {
                name: "model.bin",
                url: "https://huggingface.co/sankity/opus-mt-en-de-ct2-int8/resolve/624affa065979893e8bbc2e6dab0356e00e727e4/model.bin",
                sha256: "3cad348e65aa400a0fce83b2b89a876030092e108ebc5a824ac1def6c76957b2",
                kind: FileKind::Weights,
                bytes: 75_979_635,
            },
            RemoteFile {
                name: "source.spm",
                url: "https://huggingface.co/sankity/opus-mt-en-de-ct2-int8/resolve/624affa065979893e8bbc2e6dab0356e00e727e4/source.spm",
                sha256: "678f2a1177d8389f67b66299762dcc4fc567e89b07e212ba91b0c56daecf47ce",
                kind: FileKind::Tokenizer,
                bytes: 768_489,
            },
            RemoteFile {
                name: "target.spm",
                url: "https://huggingface.co/sankity/opus-mt-en-de-ct2-int8/resolve/624affa065979893e8bbc2e6dab0356e00e727e4/target.spm",
                sha256: "bbd1f495eea99c8e21ae086d9146e0fa7b096c3dfdd9ba07ab8b631889df5c9b",
                kind: FileKind::Tokenizer,
                bytes: 796_845,
            },
            RemoteFile {
                name: "shared_vocabulary.json",
                url: "https://huggingface.co/sankity/opus-mt-en-de-ct2-int8/resolve/624affa065979893e8bbc2e6dab0356e00e727e4/shared_vocabulary.json",
                sha256: "fa4c8d666c582ad39892a2ae5d4ded1b0ddde4b49dc784a7fcbd73940f9fa13e",
                kind: FileKind::Config,
                bytes: 993_828,
            },
            RemoteFile {
                name: "vocab.json",
                url: "https://huggingface.co/sankity/opus-mt-en-de-ct2-int8/resolve/624affa065979893e8bbc2e6dab0356e00e727e4/vocab.json",
                sha256: "0d70d89fee4a8b4ef99a56d712163baadcabd5600a597f71515547ee70306329",
                kind: FileKind::Config,
                bytes: 1_273_232,
            },
            RemoteFile {
                name: "config.json",
                url: "https://huggingface.co/sankity/opus-mt-en-de-ct2-int8/resolve/624affa065979893e8bbc2e6dab0356e00e727e4/config.json",
                sha256: "8aea4e5df7a25e824bdeb73b97f969c56ef13e1cd6ff74cd64f886311099daa8",
                kind: FileKind::Config,
                bytes: 287,
            },
        ],
    },
    ModelEntry {
        category: ModelCategory::Translation,
        id: "opus-mt-de-en-ct2-int8",
        label: "Opus-MT DE→EN (CT2 int8)",
        language: Language::Multilingual,
        language_support: LanguageSupport::Languages(&["german"]),
        translation_source: Some("de"),
        translation_target: Some("en"),
        translation_target_prefix: None,
        kind: ModelKind::Translation,
        license: "Apache-2.0 / CC BY 4.0 attribution",
        source: "sankity/opus-mt-de-en-ct2-int8",
        ram_mb: 160,
        files: &[
            RemoteFile {
                name: "model.bin",
                url: "https://huggingface.co/sankity/opus-mt-de-en-ct2-int8/resolve/158b1aaa26f306fdc1764ec2e57ed979be29f89e/model.bin",
                sha256: "399ce16d36b721cd166fe973b31c1f1195b92af200665eccd9a7fc62263e02ec",
                kind: FileKind::Weights,
                bytes: 75_979_635,
            },
            RemoteFile {
                name: "source.spm",
                url: "https://huggingface.co/sankity/opus-mt-de-en-ct2-int8/resolve/158b1aaa26f306fdc1764ec2e57ed979be29f89e/source.spm",
                sha256: "bbd1f495eea99c8e21ae086d9146e0fa7b096c3dfdd9ba07ab8b631889df5c9b",
                kind: FileKind::Tokenizer,
                bytes: 796_845,
            },
            RemoteFile {
                name: "target.spm",
                url: "https://huggingface.co/sankity/opus-mt-de-en-ct2-int8/resolve/158b1aaa26f306fdc1764ec2e57ed979be29f89e/target.spm",
                sha256: "678f2a1177d8389f67b66299762dcc4fc567e89b07e212ba91b0c56daecf47ce",
                kind: FileKind::Tokenizer,
                bytes: 768_489,
            },
            RemoteFile {
                name: "shared_vocabulary.json",
                url: "https://huggingface.co/sankity/opus-mt-de-en-ct2-int8/resolve/158b1aaa26f306fdc1764ec2e57ed979be29f89e/shared_vocabulary.json",
                sha256: "fa4c8d666c582ad39892a2ae5d4ded1b0ddde4b49dc784a7fcbd73940f9fa13e",
                kind: FileKind::Config,
                bytes: 993_828,
            },
            RemoteFile {
                name: "vocab.json",
                url: "https://huggingface.co/sankity/opus-mt-de-en-ct2-int8/resolve/158b1aaa26f306fdc1764ec2e57ed979be29f89e/vocab.json",
                sha256: "0d70d89fee4a8b4ef99a56d712163baadcabd5600a597f71515547ee70306329",
                kind: FileKind::Config,
                bytes: 1_273_232,
            },
            RemoteFile {
                name: "config.json",
                url: "https://huggingface.co/sankity/opus-mt-de-en-ct2-int8/resolve/158b1aaa26f306fdc1764ec2e57ed979be29f89e/config.json",
                sha256: "8aea4e5df7a25e824bdeb73b97f969c56ef13e1cd6ff74cd64f886311099daa8",
                kind: FileKind::Config,
                bytes: 287,
            },
        ],
    },
    ModelEntry {
        category: ModelCategory::Translation,
        id: "opus-mt-en-ja-ct2-int8",
        label: "Opus-MT EN→JA (CT2 int8)",
        language: Language::English,
        language_support: LanguageSupport::Languages(&["english"]),
        translation_source: Some("en"),
        translation_target: Some("ja"),
        translation_target_prefix: None,
        kind: ModelKind::Translation,
        license: "Apache-2.0 / CC BY 4.0 attribution",
        source: "sankity/opus-mt-en-ja-ct2-int8",
        ram_mb: 160,
        files: &[
            RemoteFile {
                name: "model.bin",
                url: "https://huggingface.co/sankity/opus-mt-en-ja-ct2-int8/resolve/2848d6bc0a0263d7329533ab2e39052393c23dcd/model.bin",
                sha256: "c414da06081a520f171120a9f6e76ad5b752d31abefb76925f4f9dee88188718",
                kind: FileKind::Weights,
                bytes: 79_567_635,
            },
            RemoteFile {
                name: "source.spm",
                url: "https://huggingface.co/sankity/opus-mt-en-ja-ct2-int8/resolve/2848d6bc0a0263d7329533ab2e39052393c23dcd/source.spm",
                sha256: "e3fd0f2a618eaf9d0216d869b5904af7af2db87d2c561745f4cc21e363be4a75",
                kind: FileKind::Tokenizer,
                bytes: 807_923,
            },
            RemoteFile {
                name: "target.spm",
                url: "https://huggingface.co/sankity/opus-mt-en-ja-ct2-int8/resolve/2848d6bc0a0263d7329533ab2e39052393c23dcd/target.spm",
                sha256: "c157a6b3846478cfbf2b1e2f652e6b62b6f0e9c667fda108ba8bf0ff67d75317",
                kind: FileKind::Tokenizer,
                bytes: 834_449,
            },
            RemoteFile {
                name: "shared_vocabulary.json",
                url: "https://huggingface.co/sankity/opus-mt-en-ja-ct2-int8/resolve/2848d6bc0a0263d7329533ab2e39052393c23dcd/shared_vocabulary.json",
                sha256: "c8e4ca67c1d501ec734ed5613ac3e829afb80632c10e4f1c3364a2cf46adc5e1",
                kind: FileKind::Config,
                bytes: 1_387_549,
            },
            RemoteFile {
                name: "vocab.json",
                url: "https://huggingface.co/sankity/opus-mt-en-ja-ct2-int8/resolve/2848d6bc0a0263d7329533ab2e39052393c23dcd/vocab.json",
                sha256: "aec76f234028f99a5074d2d77f75a4a7c88735cef6ad39ce6a86ad52b5add3b0",
                kind: FileKind::Config,
                bytes: 1_831_457,
            },
            RemoteFile {
                name: "config.json",
                url: "https://huggingface.co/sankity/opus-mt-en-ja-ct2-int8/resolve/2848d6bc0a0263d7329533ab2e39052393c23dcd/config.json",
                sha256: "8aea4e5df7a25e824bdeb73b97f969c56ef13e1cd6ff74cd64f886311099daa8",
                kind: FileKind::Config,
                bytes: 287,
            },
        ],
    },
    ModelEntry {
        category: ModelCategory::Translation,
        id: "opus-mt-ja-en-ct2-int8",
        label: "Opus-MT JA→EN (CT2 int8)",
        language: Language::Multilingual,
        language_support: LanguageSupport::Languages(&["japanese"]),
        translation_source: Some("ja"),
        translation_target: Some("en"),
        translation_target_prefix: None,
        kind: ModelKind::Translation,
        license: "Apache-2.0 / CC BY 4.0 attribution",
        source: "sankity/opus-mt-ja-en-ct2-int8",
        ram_mb: 160,
        files: &[
            RemoteFile {
                name: "model.bin",
                url: "https://huggingface.co/sankity/opus-mt-ja-en-ct2-int8/resolve/8800c7ba8fa01d2f86fccaa82f7a84916f0a08e3/model.bin",
                sha256: "94ea549b9aaca8b4899d8406f8323c1c558874534ba629659af9874c63bbdf63",
                kind: FileKind::Weights,
                bytes: 77_339_435,
            },
            RemoteFile {
                name: "source.spm",
                url: "https://huggingface.co/sankity/opus-mt-ja-en-ct2-int8/resolve/8800c7ba8fa01d2f86fccaa82f7a84916f0a08e3/source.spm",
                sha256: "d0b5c3b10b5959f056ff2c86e2f2356129242ff1fc72d3a4a34d6a8c0eee4e57",
                kind: FileKind::Tokenizer,
                bytes: 781_853,
            },
            RemoteFile {
                name: "target.spm",
                url: "https://huggingface.co/sankity/opus-mt-ja-en-ct2-int8/resolve/8800c7ba8fa01d2f86fccaa82f7a84916f0a08e3/target.spm",
                sha256: "35d89c704e270d441fade716a3931d49c43179400682edcca7f180694982a2f6",
                kind: FileKind::Tokenizer,
                bytes: 801_883,
            },
            RemoteFile {
                name: "shared_vocabulary.json",
                url: "https://huggingface.co/sankity/opus-mt-ja-en-ct2-int8/resolve/8800c7ba8fa01d2f86fccaa82f7a84916f0a08e3/shared_vocabulary.json",
                sha256: "c6e7f9988e5fe15c59ed331ce2d7c3dd551e70add8efc09f839f5a48168da4d6",
                kind: FileKind::Config,
                bytes: 1_208_862,
            },
            RemoteFile {
                name: "vocab.json",
                url: "https://huggingface.co/sankity/opus-mt-ja-en-ct2-int8/resolve/8800c7ba8fa01d2f86fccaa82f7a84916f0a08e3/vocab.json",
                sha256: "0483c9c2b3deade6d6fbfe149eccf9cd3c44c77b348232030ae2d81400d65b61",
                kind: FileKind::Config,
                bytes: 1_501_341,
            },
            RemoteFile {
                name: "config.json",
                url: "https://huggingface.co/sankity/opus-mt-ja-en-ct2-int8/resolve/8800c7ba8fa01d2f86fccaa82f7a84916f0a08e3/config.json",
                sha256: "8aea4e5df7a25e824bdeb73b97f969c56ef13e1cd6ff74cd64f886311099daa8",
                kind: FileKind::Config,
                bytes: 287,
            },
        ],
    },
    ModelEntry {
        category: ModelCategory::Translation,
        id: "opus-mt-en-pt-ct2-int8",
        label: "Opus-MT EN→PT (CT2 int8)",
        language: Language::English,
        language_support: LanguageSupport::Languages(&["english"]),
        translation_source: Some("en"),
        translation_target: Some("pt"),
        translation_target_prefix: Some(">>pt<<"),
        kind: ModelKind::Translation,
        license: "Apache-2.0 / CC BY 4.0 attribution",
        source: "sankity/opus-mt-en-pt-ct2-int8",
        ram_mb: 160,
        files: &[
            RemoteFile {
                name: "model.bin",
                url: "https://huggingface.co/sankity/opus-mt-en-pt-ct2-int8/resolve/4613df9cba0c1c8e84d8713ffead9b7465fe3d58/model.bin",
                sha256: "3a9e867591ef1b801028dd0692e29cd94a689b32738b5556be2e741e2d700211",
                kind: FileKind::Weights,
                bytes: 79_567_635,
            },
            RemoteFile {
                name: "source.spm",
                url: "https://huggingface.co/sankity/opus-mt-en-pt-ct2-int8/resolve/4613df9cba0c1c8e84d8713ffead9b7465fe3d58/source.spm",
                sha256: "b1f89e7b05828846baf19109a61029a36838f1c4f3defc218e6aee0ee2787864",
                kind: FileKind::Tokenizer,
                bytes: 779_155,
            },
            RemoteFile {
                name: "target.spm",
                url: "https://huggingface.co/sankity/opus-mt-en-pt-ct2-int8/resolve/4613df9cba0c1c8e84d8713ffead9b7465fe3d58/target.spm",
                sha256: "5e54632fe5ce5ef4108a827daccc121b7cd4ea589fbb4bd856b8dd06086166b2",
                kind: FileKind::Tokenizer,
                bytes: 799_001,
            },
            RemoteFile {
                name: "shared_vocabulary.json",
                url: "https://huggingface.co/sankity/opus-mt-en-pt-ct2-int8/resolve/4613df9cba0c1c8e84d8713ffead9b7465fe3d58/shared_vocabulary.json",
                sha256: "b8878cc17df957b360ad7c7970ac34479cafb1e9bf03b3bb0c9f7de82ec674f5",
                kind: FileKind::Config,
                bytes: 1_143_456,
            },
            RemoteFile {
                name: "vocab.json",
                url: "https://huggingface.co/sankity/opus-mt-en-pt-ct2-int8/resolve/4613df9cba0c1c8e84d8713ffead9b7465fe3d58/vocab.json",
                sha256: "f2ce5a92734a7859cb4e91dc9ccd823e4a71585efbe4bbfe25e96e3d4bf48f34",
                kind: FileKind::Config,
                bytes: 1_457_360,
            },
            RemoteFile {
                name: "config.json",
                url: "https://huggingface.co/sankity/opus-mt-en-pt-ct2-int8/resolve/4613df9cba0c1c8e84d8713ffead9b7465fe3d58/config.json",
                sha256: "8aea4e5df7a25e824bdeb73b97f969c56ef13e1cd6ff74cd64f886311099daa8",
                kind: FileKind::Config,
                bytes: 287,
            },
        ],
    },
    ModelEntry {
        category: ModelCategory::Translation,
        id: "opus-mt-pt-en-ct2-int8",
        label: "Opus-MT PT→EN (CT2 int8)",
        language: Language::Multilingual,
        language_support: LanguageSupport::Languages(&["portuguese"]),
        translation_source: Some("pt"),
        translation_target: Some("en"),
        translation_target_prefix: None,
        kind: ModelKind::Translation,
        license: "Apache-2.0 / CC BY 4.0 attribution",
        source: "sankity/opus-mt-pt-en-ct2-int8",
        ram_mb: 160,
        files: &[
            RemoteFile {
                name: "model.bin",
                url: "https://huggingface.co/sankity/opus-mt-pt-en-ct2-int8/resolve/e01a16fec3005ffe783b4753669608aa2e9c68ac/model.bin",
                sha256: "a272e9946142e12dc7eb52050977bd480b19e47381f6024eee995f3df05b0412",
                kind: FileKind::Weights,
                bytes: 79_567_635,
            },
            RemoteFile {
                name: "source.spm",
                url: "https://huggingface.co/sankity/opus-mt-pt-en-ct2-int8/resolve/e01a16fec3005ffe783b4753669608aa2e9c68ac/source.spm",
                sha256: "baeab21ec00d0b490382b82499ef0348235c5a8e75de28aec8290adf62b007c4",
                kind: FileKind::Tokenizer,
                bytes: 800_087,
            },
            RemoteFile {
                name: "target.spm",
                url: "https://huggingface.co/sankity/opus-mt-pt-en-ct2-int8/resolve/e01a16fec3005ffe783b4753669608aa2e9c68ac/target.spm",
                sha256: "121d4e0a20cda2052945d790d335f421f7bea7fa6b0ff7fbc9112eed5f12036f",
                kind: FileKind::Tokenizer,
                bytes: 779_494,
            },
            RemoteFile {
                name: "shared_vocabulary.json",
                url: "https://huggingface.co/sankity/opus-mt-pt-en-ct2-int8/resolve/e01a16fec3005ffe783b4753669608aa2e9c68ac/shared_vocabulary.json",
                sha256: "c48177ccac49fd66ede777976c372d5c0cbae351c5b6676c5ae7957f59e9d646",
                kind: FileKind::Config,
                bytes: 1_146_400,
            },
            RemoteFile {
                name: "vocab.json",
                url: "https://huggingface.co/sankity/opus-mt-pt-en-ct2-int8/resolve/e01a16fec3005ffe783b4753669608aa2e9c68ac/vocab.json",
                sha256: "1ffaf15a0b51f0774c1dc24a1a675859dc18fc7705ebe6a0ac45a9c560457c29",
                kind: FileKind::Config,
                bytes: 1_460_304,
            },
            RemoteFile {
                name: "config.json",
                url: "https://huggingface.co/sankity/opus-mt-pt-en-ct2-int8/resolve/e01a16fec3005ffe783b4753669608aa2e9c68ac/config.json",
                sha256: "8aea4e5df7a25e824bdeb73b97f969c56ef13e1cd6ff74cd64f886311099daa8",
                kind: FileKind::Config,
                bytes: 287,
            },
        ],
    },
    ModelEntry {
        category: ModelCategory::Translation,
        id: "opus-mt-en-ru-ct2-int8",
        label: "Opus-MT EN→RU (CT2 int8)",
        language: Language::English,
        language_support: LanguageSupport::Languages(&["english"]),
        translation_source: Some("en"),
        translation_target: Some("ru"),
        translation_target_prefix: None,
        kind: ModelKind::Translation,
        license: "Apache-2.0 / CC BY 4.0 attribution",
        source: "sankity/opus-mt-en-ru-ct2-int8",
        ram_mb: 160,
        files: &[
            RemoteFile {
                name: "model.bin",
                url: "https://huggingface.co/sankity/opus-mt-en-ru-ct2-int8/resolve/f415671a45be9453962e7c03d64a9c4c837c41d3/model.bin",
                sha256: "f5ae1da30bcb61e877c549be8fb5a434193893eb97509ccd0b954465f9a8f80c",
                kind: FileKind::Weights,
                bytes: 78_276_475,
            },
            RemoteFile {
                name: "source.spm",
                url: "https://huggingface.co/sankity/opus-mt-en-ru-ct2-int8/resolve/f415671a45be9453962e7c03d64a9c4c837c41d3/source.spm",
                sha256: "16bebef1389a0b8ab452772c4e35b9e605e5713f8ac7baa71ca701394eaa086d",
                kind: FileKind::Tokenizer,
                bytes: 802_781,
            },
            RemoteFile {
                name: "target.spm",
                url: "https://huggingface.co/sankity/opus-mt-en-ru-ct2-int8/resolve/f415671a45be9453962e7c03d64a9c4c837c41d3/target.spm",
                sha256: "745998e51ba5b058e38b7ac7765c25c43ed5c1c39cc92b27163b9b2e323c9d7c",
                kind: FileKind::Tokenizer,
                bytes: 1_080_169,
            },
            RemoteFile {
                name: "shared_vocabulary.json",
                url: "https://huggingface.co/sankity/opus-mt-en-ru-ct2-int8/resolve/f415671a45be9453962e7c03d64a9c4c837c41d3/shared_vocabulary.json",
                sha256: "bf1812383ed402163a2ed1b553e175e7db96a54ed68b6c15566018fdf945ed99",
                kind: FileKind::Config,
                bytes: 2_300_269,
            },
            RemoteFile {
                name: "vocab.json",
                url: "https://huggingface.co/sankity/opus-mt-en-ru-ct2-int8/resolve/f415671a45be9453962e7c03d64a9c4c837c41d3/vocab.json",
                sha256: "33e95da3be3fa3b50169c4c46693ba2f29fbf4cb29d99044bd07d72d181fa1e9",
                kind: FileKind::Config,
                bytes: 2_601_758,
            },
            RemoteFile {
                name: "config.json",
                url: "https://huggingface.co/sankity/opus-mt-en-ru-ct2-int8/resolve/f415671a45be9453962e7c03d64a9c4c837c41d3/config.json",
                sha256: "8aea4e5df7a25e824bdeb73b97f969c56ef13e1cd6ff74cd64f886311099daa8",
                kind: FileKind::Config,
                bytes: 287,
            },
        ],
    },
    ModelEntry {
        category: ModelCategory::Translation,
        id: "opus-mt-ru-en-ct2-int8",
        label: "Opus-MT RU→EN (CT2 int8)",
        language: Language::Multilingual,
        language_support: LanguageSupport::Languages(&["russian"]),
        translation_source: Some("ru"),
        translation_target: Some("en"),
        translation_target_prefix: None,
        kind: ModelKind::Translation,
        license: "CC BY 4.0 attribution",
        source: "sankity/opus-mt-ru-en-ct2-int8",
        ram_mb: 160,
        files: &[
            RemoteFile {
                name: "model.bin",
                url: "https://huggingface.co/sankity/opus-mt-ru-en-ct2-int8/resolve/414324ea25bfde79f656e5ee2b7e36ca6acb6436/model.bin",
                sha256: "0efde44155f1d73b07d81bae640d9cca79657c6ade8e338d0862e34c30ffeee9",
                kind: FileKind::Weights,
                bytes: 78_276_475,
            },
            RemoteFile {
                name: "source.spm",
                url: "https://huggingface.co/sankity/opus-mt-ru-en-ct2-int8/resolve/414324ea25bfde79f656e5ee2b7e36ca6acb6436/source.spm",
                sha256: "745998e51ba5b058e38b7ac7765c25c43ed5c1c39cc92b27163b9b2e323c9d7c",
                kind: FileKind::Tokenizer,
                bytes: 1_080_169,
            },
            RemoteFile {
                name: "target.spm",
                url: "https://huggingface.co/sankity/opus-mt-ru-en-ct2-int8/resolve/414324ea25bfde79f656e5ee2b7e36ca6acb6436/target.spm",
                sha256: "16bebef1389a0b8ab452772c4e35b9e605e5713f8ac7baa71ca701394eaa086d",
                kind: FileKind::Tokenizer,
                bytes: 802_781,
            },
            RemoteFile {
                name: "shared_vocabulary.json",
                url: "https://huggingface.co/sankity/opus-mt-ru-en-ct2-int8/resolve/414324ea25bfde79f656e5ee2b7e36ca6acb6436/shared_vocabulary.json",
                sha256: "bf1812383ed402163a2ed1b553e175e7db96a54ed68b6c15566018fdf945ed99",
                kind: FileKind::Config,
                bytes: 2_300_269,
            },
            RemoteFile {
                name: "vocab.json",
                url: "https://huggingface.co/sankity/opus-mt-ru-en-ct2-int8/resolve/414324ea25bfde79f656e5ee2b7e36ca6acb6436/vocab.json",
                sha256: "33e95da3be3fa3b50169c4c46693ba2f29fbf4cb29d99044bd07d72d181fa1e9",
                kind: FileKind::Config,
                bytes: 2_601_758,
            },
            RemoteFile {
                name: "config.json",
                url: "https://huggingface.co/sankity/opus-mt-ru-en-ct2-int8/resolve/414324ea25bfde79f656e5ee2b7e36ca6acb6436/config.json",
                sha256: "8aea4e5df7a25e824bdeb73b97f969c56ef13e1cd6ff74cd64f886311099daa8",
                kind: FileKind::Config,
                bytes: 287,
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
        assert_eq!(french_models.len(), 5);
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
        assert!(
            french_models
                .iter()
                .any(|model| model.id == "opus-mt-fr-en-ct2-int8")
        );
        let chinese_models = for_language_id("chinese");
        assert_eq!(chinese_models.len(), 8);
        assert!(
            chinese_models
                .iter()
                .any(|model| model.id == "opus-mt-zh-en-ct2-int8")
        );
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
        assert_eq!(translations.len(), 18);
        for model in translations {
            assert_eq!(model.kind, ModelKind::Translation);
            assert!(model.translation_source.is_some());
            assert!(model.translation_target.is_some());
            assert!(model.files.iter().any(|f| f.kind == FileKind::Weights));
            assert!(model.files.iter().any(|f| f.kind == FileKind::Tokenizer));
            for file in model.files {
                let commit = file
                    .url
                    .split("/resolve/")
                    .nth(1)
                    .and_then(|rest| rest.split('/').next())
                    .unwrap_or("");
                assert_eq!(
                    commit.len(),
                    40,
                    "expected 40-char commit SHA in URL {} for {}",
                    file.url,
                    model.id
                );
                assert!(
                    commit.chars().all(|c| c.is_ascii_hexdigit()),
                    "commit SHA is not hex in URL {} for {}",
                    file.url,
                    model.id
                );
                assert_eq!(
                    file.sha256.len(),
                    64,
                    "expected 64-char sha256 for {}/{}",
                    model.id,
                    file.name
                );
                assert!(
                    file.sha256.chars().all(|c| c.is_ascii_hexdigit()),
                    "sha256 is not hex for {}/{}",
                    model.id,
                    file.name
                );
                assert!(
                    file.bytes > 0,
                    "expected bytes > 0 for {}/{}",
                    model.id,
                    file.name
                );
            }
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

    #[test]
    fn all_90_speech_language_pairs_have_direct_or_pivot_route() {
        let codes: Vec<_> = speech_languages()
            .iter()
            .map(|lang| lang.whisper_code.expect("speech language has whisper_code"))
            .collect();
        assert_eq!(codes.len(), 10);

        let mut direct = 0usize;
        let mut pivot = 0usize;
        for &src in &codes {
            for &tgt in &codes {
                if src == tgt {
                    continue;
                }
                let route = translation_route(src, tgt)
                    .unwrap_or_else(|| panic!("missing route for {src} -> {tgt}"));
                match route {
                    TranslationRoute::Direct(_) => direct += 1,
                    TranslationRoute::Pivot { .. } => pivot += 1,
                }
            }
        }
        assert_eq!(direct, 18);
        assert_eq!(pivot, 72);

        assert_eq!(
            entry("opus-mt-en-zh-ct2-int8")
                .unwrap()
                .translation_target_prefix,
            Some(">>cmn_Hans<<")
        );
        assert_eq!(
            entry("opus-mt-en-pt-ct2-int8")
                .unwrap()
                .translation_target_prefix,
            Some(">>pt<<")
        );
        assert!(matches!(
            translation_route("ja", "id"),
            Some(TranslationRoute::Pivot { first, second })
                if first.id == "opus-mt-ja-en-ct2-int8" && second.id == "opus-mt-en-id-ct2-int8"
        ));
    }
}
