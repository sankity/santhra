use std::env;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use anyhow::{Context, Result};

use super::{
    TRANSLATION_CHUNK_WORDS, TranslationError, TranslationModelMetadata, TranslationProvider,
    TranslationRequest, TranslationResult, normalize_source_for_mt, split_for_translation,
};

pub struct SidecarProvider {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    metadata: TranslationModelMetadata,
    next_id: u64,
}

impl SidecarProvider {
    pub fn new(
        metadata: TranslationModelMetadata,
        dir: &Path,
        source: &str,
        target: &str,
    ) -> Result<Self> {
        let bin_name = format!("santhra-translate{}", env::consts::EXE_SUFFIX);
        let binary = env::var_os("SANTHRA_TRANSLATE_BIN")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                env::current_exe()
                    .ok()
                    .and_then(|path| path.parent().map(|parent| parent.join(&bin_name)))
                    .filter(|candidate| candidate.is_file())
                    .unwrap_or_else(|| PathBuf::from(&bin_name))
            });
        let mut cmd = Command::new(&binary);
        cmd.arg("--model-dir")
            .arg(dir)
            .arg("--model-id")
            .arg(&metadata.id)
            .arg("--source")
            .arg(source)
            .arg("--target")
            .arg(target)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd.spawn().with_context(|| {
            format!(
                "start {} (ensure {bin_name} is installed beside Santhra or set SANTHRA_TRANSLATE_BIN)",
                binary.display()
            )
        })?;
        let stdin = child
            .stdin
            .take()
            .context("translation process stdin is unavailable")?;
        let stdout = BufReader::new(
            child
                .stdout
                .take()
                .context("translation process stdout is unavailable")?,
        );
        Ok(Self {
            child,
            stdin,
            stdout,
            metadata,
            next_id: 0,
        })
    }
}

impl TranslationProvider for SidecarProvider {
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
        let mut translated = Vec::new();
        for chunk in split_for_translation(&source, TRANSLATION_CHUNK_WORDS) {
            self.next_id += 1;
            let id = self.next_id;
            let payload = serde_json::json!({ "id": id, "text": chunk }).to_string();
            writeln!(self.stdin, "{payload}")
                .map_err(|err| TranslationError::Backend(err.to_string()))?;
            self.stdin
                .flush()
                .map_err(|err| TranslationError::Backend(err.to_string()))?;
            let mut line = String::new();
            let read = self
                .stdout
                .read_line(&mut line)
                .map_err(|err| TranslationError::Backend(err.to_string()))?;
            if read == 0 {
                return Err(TranslationError::Backend(
                    "translation process exited".into(),
                ));
            }
            let response: serde_json::Value = serde_json::from_str(&line)
                .map_err(|err| TranslationError::Backend(err.to_string()))?;
            if response["id"].as_u64() != Some(id) {
                return Err(TranslationError::Backend(
                    "translation response id mismatch".into(),
                ));
            }
            if let Some(err) = response["error"].as_str() {
                return Err(TranslationError::Backend(err.to_owned()));
            }
            let text = response["text"].as_str().ok_or_else(|| {
                TranslationError::Backend("translation response has no text".into())
            })?;
            translated.push(text.to_owned());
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

impl Drop for SidecarProvider {
    fn drop(&mut self) {
        let _ = self.stdin.flush();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
