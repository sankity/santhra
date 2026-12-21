use std::env;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::str::FromStr;

use anyhow::{Context, Result, bail};
use ct2rs::{Config, Tokenizer as Ct2Tokenizer, TranslationOptions, Translator};
use sentencepiece_rust::SentencePieceProcessor;
use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq)]
struct CliArgs {
    model_dir: PathBuf,
    model_id: String,
    source: String,
    target: String,
    target_prefix: Option<String>,
    threads: usize,
    beam_size: usize,
    no_repeat_ngram: usize,
    repetition_penalty: f32,
}

#[derive(Debug, Deserialize)]
struct Request {
    id: u64,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    texts: Option<Vec<String>>,
    #[serde(default)]
    beam_size: Option<usize>,
    #[serde(default)]
    no_repeat_ngram_size: Option<usize>,
    #[serde(default)]
    repetition_penalty: Option<f32>,
}

#[derive(Debug, PartialEq, Serialize)]
struct Response {
    id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    texts: Option<Vec<String>>,
    error: Option<String>,
}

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

fn next_arg<T: FromStr>(args: &mut impl Iterator<Item = String>, flag: &str) -> Result<T>
where
    T::Err: std::error::Error + Send + Sync + 'static,
{
    let value = args
        .next()
        .with_context(|| format!("missing value for {flag}"))?;
    value
        .parse::<T>()
        .with_context(|| format!("invalid value for {flag}: {value}"))
}

fn parse_args_from(mut args: impl Iterator<Item = String>) -> Result<CliArgs> {
    let mut model_dir = None;
    let mut model_id = None;
    let mut source = None;
    let mut target = None;
    let mut target_prefix = None;
    let mut threads = 0usize;
    let mut beam_size = 1usize;
    let mut no_repeat_ngram = 0usize;
    let mut repetition_penalty = 1.0f32;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--model-dir" => model_dir = args.next(),
            "--model-id" => model_id = args.next(),
            "--source" => source = args.next(),
            "--target" => target = args.next(),
            "--target-prefix" => target_prefix = args.next().filter(|v| !v.is_empty()),
            "--threads" => threads = next_arg(&mut args, "--threads")?,
            "--beam-size" => beam_size = next_arg(&mut args, "--beam-size")?,
            "--no-repeat-ngram" => no_repeat_ngram = next_arg(&mut args, "--no-repeat-ngram")?,
            "--repetition-penalty" => {
                repetition_penalty = next_arg(&mut args, "--repetition-penalty")?;
            }
            _ => bail!("unknown argument: {arg}"),
        }
    }
    Ok(CliArgs {
        model_dir: PathBuf::from(model_dir.context("missing --model-dir")?),
        model_id: model_id.context("missing --model-id")?,
        source: source.context("missing --source")?,
        target: target.context("missing --target")?,
        target_prefix,
        threads,
        beam_size,
        no_repeat_ngram,
        repetition_penalty,
    })
}

fn decode_options(defaults: &CliArgs, request: &Request) -> TranslationOptions<String, String> {
    TranslationOptions {
        beam_size: request.beam_size.unwrap_or(defaults.beam_size),
        no_repeat_ngram_size: request
            .no_repeat_ngram_size
            .unwrap_or(defaults.no_repeat_ngram),
        repetition_penalty: request
            .repetition_penalty
            .unwrap_or(defaults.repetition_penalty),
        ..Default::default()
    }
}

fn handle_request(
    request: Request,
    defaults: &CliArgs,
    mut translate_fn: impl FnMut(
        &[&str],
        &TranslationOptions<String, String>,
    ) -> Result<Vec<(String, Option<f32>)>>,
) -> Response {
    let options = decode_options(defaults, &request);
    if let Some(batch) = request.texts {
        if batch.is_empty() {
            return Response {
                id: request.id,
                text: None,
                texts: Some(Vec::new()),
                error: None,
            };
        }
        let refs: Vec<&str> = batch.iter().map(String::as_str).collect();
        return match translate_fn(&refs, &options) {
            Ok(results) => Response {
                id: request.id,
                text: None,
                texts: Some(results.into_iter().map(|(text, _)| text).collect()),
                error: None,
            },
            Err(err) => Response {
                id: request.id,
                text: None,
                texts: None,
                error: Some(err.to_string()),
            },
        };
    }
    if let Some(single) = request.text {
        return match translate_fn(&[single.as_str()], &options) {
            Ok(mut results) => Response {
                id: request.id,
                text: results.first_mut().map(|(text, _)| std::mem::take(text)),
                texts: None,
                error: None,
            },
            Err(err) => Response {
                id: request.id,
                text: None,
                texts: None,
                error: Some(err.to_string()),
            },
        };
    }
    Response {
        id: request.id,
        text: None,
        texts: None,
        error: Some("request must include text or texts".into()),
    }
}

fn process_jsonl_line(
    line: &str,
    defaults: &CliArgs,
    translate_fn: impl FnMut(
        &[&str],
        &TranslationOptions<String, String>,
    ) -> Result<Vec<(String, Option<f32>)>>,
) -> Response {
    match serde_json::from_str::<Request>(line) {
        Ok(request) => handle_request(request, defaults, translate_fn),
        Err(err) => Response {
            id: 0,
            text: None,
            texts: None,
            error: Some(format!("invalid translation request: {err}")),
        },
    }
}

fn main() -> Result<()> {
    let args = parse_args_from(env::args().skip(1))?;
    let tokenizer = SpTokenizer {
        encoder: SentencePieceProcessor::open(args.model_dir.join("source.spm"))?,
        decoder: SentencePieceProcessor::open(args.model_dir.join("target.spm"))?,
        target_prefix: args.target_prefix.clone(),
    };
    let config = Config {
        num_threads_per_replica: args.threads,
        ..Config::default()
    };
    let translator = Translator::with_tokenizer(&args.model_dir, tokenizer, &config)?;
    eprintln!(
        "santhra-translate ready: {} ({}→{})",
        args.model_id, args.source, args.target
    );

    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let response = process_jsonl_line(&line, &args, |refs, options| {
            translator.translate_batch(refs, options, None)
        });
        writeln!(out, "{}", serde_json::to_string(&response)?)?;
        out.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_args() -> CliArgs {
        parse_args_from(
            [
                "--model-dir",
                "/tmp/model",
                "--model-id",
                "m",
                "--source",
                "en",
                "--target",
                "id",
            ]
            .into_iter()
            .map(String::from),
        )
        .unwrap()
    }

    #[test]
    fn parse_args_supports_defaults_and_overrides() {
        let defaults = default_args();
        assert_eq!(defaults.threads, 0);
        assert_eq!(defaults.beam_size, 1);
        assert_eq!(defaults.no_repeat_ngram, 0);
        assert_eq!(defaults.repetition_penalty, 1.0);
        assert_eq!(defaults.target_prefix, None);

        let custom = parse_args_from(
            [
                "--model-dir",
                "/tmp/model",
                "--model-id",
                "m",
                "--source",
                "en",
                "--target",
                "id",
                "--threads",
                "2",
                "--beam-size",
                "3",
                "--no-repeat-ngram",
                "3",
                "--repetition-penalty",
                "1.05",
            ]
            .into_iter()
            .map(String::from),
        )
        .unwrap();
        assert_eq!(custom.threads, 2);
        assert_eq!(custom.beam_size, 3);
        assert_eq!(custom.no_repeat_ngram, 3);
        assert_eq!(custom.repetition_penalty, 1.05);
        assert_eq!(custom.target_prefix, None);
    }

    #[test]
    fn parse_args_handles_optional_target_prefix() {
        let with_prefix = parse_args_from(
            [
                "--model-dir",
                "/tmp/model",
                "--model-id",
                "opus-mt-en-zh",
                "--source",
                "en",
                "--target",
                "zh",
                "--target-prefix",
                ">>cmn_Hans<<",
            ]
            .into_iter()
            .map(String::from),
        )
        .unwrap();
        assert_eq!(with_prefix.target_prefix.as_deref(), Some(">>cmn_Hans<<"));

        let empty_prefix = parse_args_from(
            [
                "--model-dir",
                "/tmp/model",
                "--model-id",
                "opus-mt-en-zh",
                "--source",
                "en",
                "--target",
                "zh",
                "--target-prefix",
                "",
            ]
            .into_iter()
            .map(String::from),
        )
        .unwrap();
        assert_eq!(empty_prefix.target_prefix, None);
        assert_eq!(default_args().target_prefix, None);
    }

    #[test]
    fn jsonl_handles_single_and_batched_requests_with_option_overrides() {
        let defaults = default_args();

        let single: Request = serde_json::from_str(r#"{"id":1,"text":"hello"}"#).unwrap();
        let resp = handle_request(single, &defaults, |refs, opts| {
            assert_eq!(refs, ["hello"]);
            assert_eq!(opts.beam_size, 1);
            assert_eq!(opts.no_repeat_ngram_size, 0);
            assert_eq!(opts.repetition_penalty, 1.0);
            Ok(vec![("halo".into(), None)])
        });
        assert_eq!(
            serde_json::to_string(&resp).unwrap(),
            r#"{"id":1,"text":"halo","error":null}"#
        );

        let batch: Request = serde_json::from_str(
            r#"{"id":2,"texts":["one","two"],"beam_size":2,"no_repeat_ngram_size":3,"repetition_penalty":1.05}"#,
        )
        .unwrap();
        let resp = handle_request(batch, &defaults, |refs, opts| {
            assert_eq!(refs, ["one", "two"]);
            assert_eq!(opts.beam_size, 2);
            assert_eq!(opts.no_repeat_ngram_size, 3);
            assert_eq!(opts.repetition_penalty, 1.05);
            Ok(vec![("satu".into(), None), ("dua".into(), None)])
        });
        assert_eq!(
            serde_json::to_string(&resp).unwrap(),
            r#"{"id":2,"texts":["satu","dua"],"error":null}"#
        );

        let empty: Request = serde_json::from_str(r#"{"id":3,"texts":[]}"#).unwrap();
        let resp = handle_request(empty, &defaults, |_, _| panic!("should not translate"));
        assert_eq!(
            serde_json::to_string(&resp).unwrap(),
            r#"{"id":3,"texts":[],"error":null}"#
        );

        let missing: Request = serde_json::from_str(r#"{"id":4}"#).unwrap();
        let resp = handle_request(missing, &defaults, |_, _| panic!("should not translate"));
        assert_eq!(
            serde_json::to_string(&resp).unwrap(),
            r#"{"id":4,"error":"request must include text or texts"}"#
        );
    }

    #[test]
    fn invalid_jsonl_line_returns_error_response_without_failing() {
        let defaults = default_args();

        let bad = process_jsonl_line("{not json", &defaults, |_, _| {
            panic!("should not translate malformed json")
        });
        assert_eq!(bad.id, 0);
        assert!(bad.text.is_none());
        assert!(bad.texts.is_none());
        assert!(
            bad.error
                .as_deref()
                .is_some_and(|msg| msg.contains("invalid translation request")),
            "unexpected error: {:?}",
            bad.error
        );

        let good = process_jsonl_line(r#"{"id":5,"text":"hello"}"#, &defaults, |refs, _| {
            assert_eq!(refs, ["hello"]);
            Ok(vec![("halo".into(), None)])
        });
        assert_eq!(
            serde_json::to_string(&good).unwrap(),
            r#"{"id":5,"text":"halo","error":null}"#
        );
    }
}
