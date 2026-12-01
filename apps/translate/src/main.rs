use std::env;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use ct2rs::{Config, Tokenizer as Ct2Tokenizer, TranslationOptions, Translator};
use sentencepiece_rust::SentencePieceProcessor;
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
struct Request {
    id: u64,
    text: String,
}

#[derive(Serialize)]
struct Response {
    id: u64,
    text: Option<String>,
    error: Option<String>,
}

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

fn parse_args() -> Result<(PathBuf, String, String, String)> {
    let mut model_dir = None;
    let mut model_id = None;
    let mut source = None;
    let mut target = None;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--model-dir" => model_dir = args.next(),
            "--model-id" => model_id = args.next(),
            "--source" => source = args.next(),
            "--target" => target = args.next(),
            _ => bail!("unknown argument: {arg}"),
        }
    }
    Ok((
        PathBuf::from(model_dir.context("missing --model-dir")?),
        model_id.context("missing --model-id")?,
        source.context("missing --source")?,
        target.context("missing --target")?,
    ))
}

fn main() -> Result<()> {
    let (dir, model_id, source, target) = parse_args()?;
    let tokenizer = SpTokenizer {
        encoder: SentencePieceProcessor::open(dir.join("source.spm"))?,
        decoder: SentencePieceProcessor::open(dir.join("target.spm"))?,
    };
    let translator = Translator::with_tokenizer(&dir, tokenizer, &Config::default())?;
    let options = TranslationOptions {
        beam_size: 1,
        ..Default::default()
    };
    eprintln!("santhra-translate ready: {model_id} ({source}→{target})");

    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let request: Request =
            serde_json::from_str(&line).context("invalid translation request")?;
        let response = match translator.translate_batch(&[request.text.as_str()], &options, None) {
            Ok(mut results) => Response {
                id: request.id,
                text: results.first_mut().map(|(text, _)| std::mem::take(text)),
                error: None,
            },
            Err(err) => Response {
                id: request.id,
                text: None,
                error: Some(err.to_string()),
            },
        };
        writeln!(out, "{}", serde_json::to_string(&response)?)?;
        out.flush()?;
    }
    Ok(())
}
