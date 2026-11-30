use std::path::Path;

use anyhow::Result;
use ct2rs::{Config, Tokenizer as Ct2Tokenizer, TranslationOptions, Translator};
use sentencepiece_rust::SentencePieceProcessor;

use super::{
    TranslationError, TranslationModelMetadata, TranslationProvider, TranslationRequest,
    TranslationResult,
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
    metadata: TranslationModelMetadata,
    translator: Translator<SpTokenizer>,
}

impl Ct2Provider {
    pub fn from_model_dir(metadata: TranslationModelMetadata, dir: &Path) -> Result<Self> {
        let tokenizer = SpTokenizer {
            encoder: SentencePieceProcessor::open(dir.join("source.spm"))?,
            decoder: SentencePieceProcessor::open(dir.join("target.spm"))?,
        };
        let translator = Translator::with_tokenizer(dir, tokenizer, &Config::default())?;
        Ok(Self {
            metadata,
            translator,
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
        let options = TranslationOptions {
            beam_size: 1,
            ..Default::default()
        };
        let results = self
            .translator
            .translate_batch(&[request.text.as_str()], &options, None)
            .map_err(|err| TranslationError::Backend(err.to_string()))?;
        let (text, _) = results
            .into_iter()
            .next()
            .ok_or_else(|| TranslationError::Backend("no translation returned".into()))?;
        Ok(TranslationResult {
            segment_id: request.segment_id,
            pair: request.pair.clone(),
            text,
            model_id: self.metadata.id.clone(),
            confidence: None,
        })
    }
}
