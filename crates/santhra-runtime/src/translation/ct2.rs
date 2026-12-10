//! In-process CTranslate2 provider for Android.
//!
//! The desktop sidecar binary cannot run on Android (no exec from the app
//! data dir), so Android links CTranslate2 statically via ct2rs and shares
//! the same CT2-int8 model files. Tokenization mirrors `apps/translate`.

use std::path::Path;

use anyhow::Result;
use ct2rs::{Config, Tokenizer as Ct2Tokenizer, TranslationOptions, Translator};
use sentencepiece_rust::SentencePieceProcessor;

use super::{
    TRANSLATION_CHUNK_WORDS, TranslationError, TranslationModelMetadata, TranslationProvider,
    TranslationRequest, TranslationResult, normalize_source_for_mt, split_for_translation,
};

struct SpTokenizer {
    encoder: SentencePieceProcessor,
    decoder: SentencePieceProcessor,
}

impl Ct2Tokenizer for SpTokenizer {
    fn encode(&self, input: &str) -> Result<Vec<String>> {
        let mut pieces = self.encoder.encode_pieces(input)?;
        pieces.push("</s>".to_string());
        Ok(pieces)
    }

    fn decode(&self, tokens: Vec<String>) -> Result<String> {
        let ids = tokens
            .iter()
            .filter_map(|piece| self.decoder.vocab().piece_to_id(piece.as_bytes()))
            .collect::<Vec<_>>();
        Ok(self.decoder.decode(&ids)?)
    }
}

pub struct Ct2Provider {
    translator: Translator<SpTokenizer>,
    metadata: TranslationModelMetadata,
}

impl Ct2Provider {
    pub fn new(metadata: TranslationModelMetadata, dir: &Path) -> Result<Self> {
        let tokenizer = SpTokenizer {
            encoder: SentencePieceProcessor::open(dir.join("source.spm"))?,
            decoder: SentencePieceProcessor::open(dir.join("target.spm"))?,
        };
        let translator = Translator::with_tokenizer(dir, tokenizer, &Config::default())?;
        Ok(Self {
            translator,
            metadata,
        })
    }
}

impl TranslationProvider for Ct2Provider {
    fn metadata(&self) -> &TranslationModelMetadata {
        &self.metadata
    }

    fn translate(
        &mut self,
        request: &TranslationRequest,
    ) -> Result<TranslationResult, TranslationError> {
        if !self.supports(&request.pair) {
            return Err(TranslationError::UnsupportedPair(request.pair.clone()));
        }
        let source = normalize_source_for_mt(&request.text);
        let options = TranslationOptions {
            beam_size: 1,
            ..Default::default()
        };
        let mut translated = Vec::new();
        for chunk in split_for_translation(&source, TRANSLATION_CHUNK_WORDS) {
            let out = self
                .translator
                .translate_batch(&[chunk.as_str()], &options, None)
                .map_err(|err| TranslationError::Backend(err.to_string()))?;
            translated.push(
                out.first()
                    .map(|(text, _)| text.clone())
                    .unwrap_or_default(),
            );
        }
        Ok(TranslationResult {
            segment_id: request.segment_id,
            pair: request.pair.clone(),
            text: translated.join(" "),
            model_id: self.metadata.id.clone(),
            confidence: None,
        })
    }
}
