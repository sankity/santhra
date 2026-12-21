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
    PreparedTranslationBatch, TranslationDecodeOptions, TranslationError, TranslationModelMetadata,
    TranslationProvider, TranslationRequest, TranslationResourceProfile, TranslationResult,
};

struct SpTokenizer {
    encoder: SentencePieceProcessor,
    decoder: SentencePieceProcessor,
    target_prefix: Option<String>,
}

impl Ct2Tokenizer for SpTokenizer {
    fn encode(&self, input: &str) -> Result<Vec<String>> {
        let mut pieces = Vec::new();
        if let Some(prefix) = &self.target_prefix {
            pieces.push(prefix.clone());
        }
        pieces.extend(self.encoder.encode_pieces(input)?);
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
        Self::new_with_threads(metadata, dir, TranslationResourceProfile::Low.threads())
    }

    pub fn new_with_threads(
        metadata: TranslationModelMetadata,
        dir: &Path,
        threads: usize,
    ) -> Result<Self> {
        Self::new_with_options(metadata, dir, threads, None)
    }

    pub fn new_with_options(
        metadata: TranslationModelMetadata,
        dir: &Path,
        threads: usize,
        target_prefix: Option<&str>,
    ) -> Result<Self> {
        let tokenizer = SpTokenizer {
            encoder: SentencePieceProcessor::open(dir.join("source.spm"))?,
            decoder: SentencePieceProcessor::open(dir.join("target.spm"))?,
            target_prefix: target_prefix.filter(|p| !p.is_empty()).map(str::to_owned),
        };
        let config = Config {
            num_threads_per_replica: threads,
            ..Config::default()
        };
        let translator = Translator::with_tokenizer(dir, tokenizer, &config)?;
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
        self.translate_batch_with_options(
            std::slice::from_ref(request),
            TranslationDecodeOptions::default(),
        )
        .into_iter()
        .next()
        .expect("single-request batch returns one result")
    }

    fn translate_batch(
        &mut self,
        requests: &[TranslationRequest],
    ) -> Vec<Result<TranslationResult, TranslationError>> {
        self.translate_batch_with_options(requests, TranslationDecodeOptions::default())
    }

    fn translate_batch_with_options(
        &mut self,
        requests: &[TranslationRequest],
        options: TranslationDecodeOptions,
    ) -> Vec<Result<TranslationResult, TranslationError>> {
        let batch = PreparedTranslationBatch::prepare(requests, |pair| self.supports(pair));
        let translated = if batch.chunks.is_empty() {
            Ok(Vec::new())
        } else {
            let ct2_options = TranslationOptions {
                beam_size: options.beam_size,
                no_repeat_ngram_size: options.no_repeat_ngram_size,
                repetition_penalty: options.repetition_penalty,
                ..Default::default()
            };
            let refs: Vec<&str> = batch.chunks.iter().map(String::as_str).collect();
            self.translator
                .translate_batch(&refs, &ct2_options, None)
                .map(|results| results.into_iter().map(|(text, _)| text).collect())
                .map_err(|err| TranslationError::Backend(err.to_string()))
        };
        batch.reassemble(requests, &self.metadata.id, translated)
    }
}
