use super::{
    TranslationDecodeOptions, TranslationError, TranslationModelMetadata, TranslationProvider,
    TranslationRequest, TranslationResult,
};

pub struct PivotProvider {
    first: Box<dyn TranslationProvider + Send>,
    second: Box<dyn TranslationProvider + Send>,
    metadata: TranslationModelMetadata,
}

impl PivotProvider {
    pub fn new(
        first: Box<dyn TranslationProvider + Send>,
        second: Box<dyn TranslationProvider + Send>,
        metadata: TranslationModelMetadata,
    ) -> Self {
        Self {
            first,
            second,
            metadata,
        }
    }
}

impl TranslationProvider for PivotProvider {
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
        if requests.is_empty() {
            return Vec::new();
        }

        let mut results: Vec<Option<Result<TranslationResult, TranslationError>>> =
            vec![None; requests.len()];
        let first_pair = self.first.metadata().pair.clone();
        let second_pair = self.second.metadata().pair.clone();
        let mut hop1_indices = Vec::with_capacity(requests.len());
        let mut hop1_reqs = Vec::with_capacity(requests.len());

        for (idx, req) in requests.iter().enumerate() {
            if !self.supports(&req.pair) {
                results[idx] = Some(Err(TranslationError::UnsupportedPair(req.pair.clone())));
                continue;
            }
            hop1_indices.push(idx);
            hop1_reqs.push(TranslationRequest {
                segment_id: req.segment_id,
                pair: first_pair.clone(),
                text: req.text.clone(),
            });
        }

        if hop1_reqs.is_empty() {
            return results
                .into_iter()
                .map(|slot| {
                    slot.unwrap_or_else(|| {
                        Err(TranslationError::Backend(
                            "missing translation result".into(),
                        ))
                    })
                })
                .collect();
        }

        let hop1_options = TranslationDecodeOptions {
            beam_size: 1,
            ..options
        };
        let mut hop1_out = self
            .first
            .translate_batch_with_options(&hop1_reqs, hop1_options)
            .into_iter();
        let mut hop2_indices = Vec::with_capacity(hop1_indices.len());
        let mut hop2_reqs = Vec::with_capacity(hop1_indices.len());

        for idx in hop1_indices {
            let req = &requests[idx];
            match hop1_out.next() {
                Some(Ok(res)) if res.text.trim().is_empty() => {
                    results[idx] = Some(Ok(TranslationResult {
                        segment_id: req.segment_id,
                        pair: req.pair.clone(),
                        text: String::new(),
                        model_id: self.metadata.id.clone(),
                        confidence: res.confidence,
                    }));
                }
                Some(Ok(res)) => {
                    hop2_indices.push(idx);
                    hop2_reqs.push(TranslationRequest {
                        segment_id: req.segment_id,
                        pair: second_pair.clone(),
                        text: res.text,
                    });
                }
                Some(Err(err)) => {
                    results[idx] = Some(Err(err));
                }
                None => {
                    results[idx] = Some(Err(TranslationError::Backend(
                        "missing translation result".into(),
                    )));
                }
            }
        }

        if !hop2_reqs.is_empty() {
            let mut hop2_out = self
                .second
                .translate_batch_with_options(&hop2_reqs, options)
                .into_iter();
            for idx in hop2_indices {
                let req = &requests[idx];
                results[idx] = Some(match hop2_out.next() {
                    Some(Ok(res)) => Ok(TranslationResult {
                        segment_id: req.segment_id,
                        pair: req.pair.clone(),
                        text: res.text,
                        model_id: self.metadata.id.clone(),
                        confidence: res.confidence,
                    }),
                    Some(Err(err)) => Err(err),
                    None => Err(TranslationError::Backend(
                        "missing translation result".into(),
                    )),
                });
            }
        }

        results
            .into_iter()
            .map(|slot| {
                slot.unwrap_or_else(|| {
                    Err(TranslationError::Backend(
                        "missing translation result".into(),
                    ))
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use super::super::LanguagePair;
    use super::*;

    type CallLog = Arc<Mutex<Vec<(Vec<TranslationRequest>, TranslationDecodeOptions)>>>;
    type BatchHandler = dyn FnMut(
            &[TranslationRequest],
            TranslationDecodeOptions,
        ) -> Vec<Result<TranslationResult, TranslationError>>
        + Send;

    struct StubProvider {
        metadata: TranslationModelMetadata,
        calls: CallLog,
        handler: Box<BatchHandler>,
    }

    impl StubProvider {
        fn new(
            id: &str,
            source: &str,
            target: &str,
            calls: CallLog,
            handler: impl FnMut(
                &[TranslationRequest],
                TranslationDecodeOptions,
            ) -> Vec<Result<TranslationResult, TranslationError>>
            + Send
            + 'static,
        ) -> Self {
            Self {
                metadata: TranslationModelMetadata {
                    id: id.into(),
                    pair: LanguagePair::new(source, target),
                    size_bytes: 0,
                    license: "Apache-2.0".into(),
                    local_path: PathBuf::from("/tmp/stub"),
                },
                calls,
                handler: Box::new(handler),
            }
        }
    }

    impl TranslationProvider for StubProvider {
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
            .expect("single result")
        }

        fn translate_batch_with_options(
            &mut self,
            requests: &[TranslationRequest],
            options: TranslationDecodeOptions,
        ) -> Vec<Result<TranslationResult, TranslationError>> {
            self.calls
                .lock()
                .unwrap()
                .push((requests.to_vec(), options));
            (self.handler)(requests, options)
        }
    }

    fn pivot_metadata(id: &str, source: &str, target: &str) -> TranslationModelMetadata {
        TranslationModelMetadata {
            id: id.into(),
            pair: LanguagePair::new(source, target),
            size_bytes: 0,
            license: "Apache-2.0".into(),
            local_path: PathBuf::from("/tmp/pivot"),
        }
    }

    fn make_ok(req: &TranslationRequest, model_id: &str, text: String) -> TranslationResult {
        TranslationResult {
            segment_id: req.segment_id,
            pair: req.pair.clone(),
            text,
            model_id: model_id.into(),
            confidence: Some(0.9),
        }
    }

    #[test]
    fn pivot_translates_batch_through_intermediate_language() {
        let hop1_calls = Arc::new(Mutex::new(Vec::new()));
        let hop2_calls = Arc::new(Mutex::new(Vec::new()));
        let hop1 = StubProvider::new("id-en", "id", "en", hop1_calls.clone(), |reqs, _| {
            reqs.iter()
                .map(|r| Ok(make_ok(r, "id-en", format!("en({})", r.text))))
                .collect()
        });
        let hop2 = StubProvider::new("en-ja", "en", "ja", hop2_calls.clone(), |reqs, _| {
            reqs.iter()
                .map(|r| Ok(make_ok(r, "en-ja", format!("ja({})", r.text))))
                .collect()
        });
        let mut pivot = PivotProvider::new(
            Box::new(hop1),
            Box::new(hop2),
            pivot_metadata("pivot-id-ja", "id", "ja"),
        );

        let pair = LanguagePair::new("id", "ja");
        let requests = vec![
            TranslationRequest {
                segment_id: 1,
                pair: pair.clone(),
                text: "selamat pagi".into(),
            },
            TranslationRequest {
                segment_id: 2,
                pair: pair.clone(),
                text: "terima kasih".into(),
            },
        ];
        let opts = TranslationDecodeOptions::final_default();
        let results = pivot.translate_batch_with_options(&requests, opts);

        assert_eq!(results.len(), 2);
        let r0 = results[0].as_ref().unwrap();
        assert_eq!(r0.segment_id, 1);
        assert_eq!(r0.pair, pair);
        assert_eq!(r0.text, "ja(en(selamat pagi))");
        assert_eq!(r0.model_id, "pivot-id-ja");
        assert_eq!(r0.confidence, Some(0.9));

        let r1 = results[1].as_ref().unwrap();
        assert_eq!(r1.segment_id, 2);
        assert_eq!(r1.pair, pair);
        assert_eq!(r1.text, "ja(en(terima kasih))");
        assert_eq!(r1.model_id, "pivot-id-ja");

        let c1 = hop1_calls.lock().unwrap();
        assert_eq!(c1.len(), 1);
        assert_eq!(c1[0].1.beam_size, 1);
        assert_eq!(c1[0].1.no_repeat_ngram_size, opts.no_repeat_ngram_size);
        assert_eq!(c1[0].1.repetition_penalty, opts.repetition_penalty);
        assert!(
            c1[0]
                .0
                .iter()
                .all(|r| r.pair == LanguagePair::new("id", "en"))
        );

        let c2 = hop2_calls.lock().unwrap();
        assert_eq!(c2.len(), 1);
        assert_eq!(c2[0].1, opts);
        assert!(
            c2[0]
                .0
                .iter()
                .all(|r| r.pair == LanguagePair::new("en", "ja"))
        );
    }

    #[test]
    fn pivot_propagates_partial_hop1_and_hop2_errors_without_misaligning_batch() {
        let hop1_calls = Arc::new(Mutex::new(Vec::new()));
        let hop2_calls = Arc::new(Mutex::new(Vec::new()));
        let hop1 = StubProvider::new("id-en", "id", "en", hop1_calls, |reqs, _| {
            assert_eq!(reqs.len(), 4);
            vec![
                Ok(make_ok(&reqs[0], "id-en", "one".into())),
                Err(TranslationError::Backend("hop1 boom".into())),
                Ok(make_ok(&reqs[2], "id-en", "three".into())),
                Ok(make_ok(&reqs[3], "id-en", "four".into())),
            ]
        });
        let hop2 = StubProvider::new("en-zh", "en", "zh", hop2_calls, |reqs, _| {
            assert_eq!(reqs.len(), 3);
            assert_eq!(reqs[0].text, "one");
            assert_eq!(reqs[1].text, "three");
            assert_eq!(reqs[2].text, "four");
            // Intentionally return only 2 items to also verify short-vector guard.
            vec![
                Ok(make_ok(&reqs[0], "en-zh", "一".into())),
                Err(TranslationError::Backend("hop2 boom".into())),
            ]
        });
        let mut pivot = PivotProvider::new(
            Box::new(hop1),
            Box::new(hop2),
            pivot_metadata("pivot-id-zh", "id", "zh"),
        );

        let pair = LanguagePair::new("id", "zh");
        let requests: Vec<TranslationRequest> = (1..=4)
            .map(|id| TranslationRequest {
                segment_id: id,
                pair: pair.clone(),
                text: format!("src-{id}"),
            })
            .collect();
        let results = pivot.translate_batch(&requests);

        assert_eq!(results.len(), 4);
        assert_eq!(results[0].as_ref().unwrap().text, "一");
        assert_eq!(results[0].as_ref().unwrap().segment_id, 1);
        assert_eq!(
            results[1],
            Err(TranslationError::Backend("hop1 boom".into()))
        );
        assert_eq!(
            results[2],
            Err(TranslationError::Backend("hop2 boom".into()))
        );
        assert_eq!(
            results[3],
            Err(TranslationError::Backend(
                "missing translation result".into()
            ))
        );
    }

    #[test]
    fn pivot_rejects_unsupported_pair_without_calling_hops() {
        let hop1_calls = Arc::new(Mutex::new(Vec::new()));
        let hop2_calls = Arc::new(Mutex::new(Vec::new()));
        let hop1 = StubProvider::new("id-en", "id", "en", hop1_calls.clone(), |_, _| {
            panic!("hop1 must not be called")
        });
        let hop2 = StubProvider::new("en-ja", "en", "ja", hop2_calls.clone(), |_, _| {
            panic!("hop2 must not be called")
        });
        let mut pivot = PivotProvider::new(
            Box::new(hop1),
            Box::new(hop2),
            pivot_metadata("pivot-id-ja", "id", "ja"),
        );

        let bad_pair = LanguagePair::new("fr", "de");
        let result = pivot.translate(&TranslationRequest {
            segment_id: 9,
            pair: bad_pair.clone(),
            text: "bonjour".into(),
        });
        assert_eq!(result, Err(TranslationError::UnsupportedPair(bad_pair)));
        assert!(hop1_calls.lock().unwrap().is_empty());
        assert!(hop2_calls.lock().unwrap().is_empty());
    }

    #[test]
    fn pivot_handles_empty_input_and_empty_intermediate_text() {
        let hop1_calls = Arc::new(Mutex::new(Vec::new()));
        let hop2_calls = Arc::new(Mutex::new(Vec::new()));
        let hop1 = StubProvider::new("id-en", "id", "en", hop1_calls.clone(), |reqs, _| {
            reqs.iter()
                .map(|r| Ok(make_ok(r, "id-en", "   ".into())))
                .collect()
        });
        let hop2 = StubProvider::new("en-ja", "en", "ja", hop2_calls.clone(), |_, _| {
            panic!("hop2 must not be called when intermediate text is empty")
        });
        let mut pivot = PivotProvider::new(
            Box::new(hop1),
            Box::new(hop2),
            pivot_metadata("pivot-id-ja", "id", "ja"),
        );

        assert!(pivot.translate_batch(&[]).is_empty());
        assert!(hop1_calls.lock().unwrap().is_empty());
        assert!(hop2_calls.lock().unwrap().is_empty());

        let pair = LanguagePair::new("id", "ja");
        let res = pivot
            .translate(&TranslationRequest {
                segment_id: 42,
                pair: pair.clone(),
                text: "halo".into(),
            })
            .unwrap();
        assert_eq!(res.segment_id, 42);
        assert_eq!(res.pair, pair);
        assert_eq!(res.text, "");
        assert_eq!(res.model_id, "pivot-id-ja");
        assert_eq!(res.confidence, Some(0.9));
        assert_eq!(hop1_calls.lock().unwrap().len(), 1);
        assert!(hop2_calls.lock().unwrap().is_empty());
    }
}
