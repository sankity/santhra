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
        let binary = resolve_sidecar_binary(&bin_name);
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
                "start {} (ensure {bin_name} is installed beside Santhra, in /usr/libexec/santhra or /usr/lib/santhra, or set SANTHRA_TRANSLATE_BIN)",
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

fn resolve_sidecar_binary_from(
    env_override: Option<PathBuf>,
    current_exe: Option<PathBuf>,
    system_dirs: &[&Path],
    bin_name: &str,
) -> PathBuf {
    if let Some(path) = env_override.filter(|p| !p.as_os_str().is_empty()) {
        return path;
    }
    if let Some(candidate) = current_exe
        .and_then(|path| path.parent().map(|parent| parent.join(bin_name)))
        .filter(|candidate| candidate.is_file())
    {
        return candidate;
    }
    for dir in system_dirs {
        let candidate = dir.join(bin_name);
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from(bin_name)
}

fn resolve_sidecar_binary(bin_name: &str) -> PathBuf {
    #[cfg(target_os = "linux")]
    let system_dirs: &[&Path] = &[
        Path::new("/usr/libexec/santhra"),
        Path::new("/usr/lib/santhra"),
    ];
    #[cfg(not(target_os = "linux"))]
    let system_dirs: &[&Path] = &[];

    resolve_sidecar_binary_from(
        env::var_os("SANTHRA_TRANSLATE_BIN").map(PathBuf::from),
        env::current_exe().ok(),
        system_dirs,
        bin_name,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = env::temp_dir().join(format!("santhra-sidecar-{label}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn prefers_env_override_then_sibling_then_system_dir_then_path() {
        let root = make_temp_dir("resolve");
        let bin_dir = root.join("bin");
        let libexec_dir = root.join("libexec");
        let lib_dir = root.join("lib");
        fs::create_dir_all(&bin_dir).unwrap();
        fs::create_dir_all(&libexec_dir).unwrap();
        fs::create_dir_all(&lib_dir).unwrap();

        let fake_exe = bin_dir.join("santhra-desktop");
        let lib_sidecar = lib_dir.join("santhra-translate");
        fs::write(&lib_sidecar, b"").unwrap();
        let system_dirs = [libexec_dir.as_path(), lib_dir.as_path()];

        // Explicit env override wins over everything.
        let override_path = PathBuf::from("/custom/santhra-translate");
        assert_eq!(
            resolve_sidecar_binary_from(
                Some(override_path.clone()),
                Some(fake_exe.clone()),
                &system_dirs,
                "santhra-translate",
            ),
            override_path
        );

        // Without sibling or libexec binary, falls back to /usr/lib/santhra.
        assert_eq!(
            resolve_sidecar_binary_from(
                None,
                Some(fake_exe.clone()),
                &system_dirs,
                "santhra-translate",
            ),
            lib_sidecar
        );

        // /usr/libexec/santhra takes precedence over /usr/lib/santhra when present.
        let libexec_sidecar = libexec_dir.join("santhra-translate");
        fs::write(&libexec_sidecar, b"").unwrap();
        assert_eq!(
            resolve_sidecar_binary_from(
                None,
                Some(fake_exe.clone()),
                &system_dirs,
                "santhra-translate",
            ),
            libexec_sidecar
        );

        // Sibling binary beside current_exe takes precedence over system dirs.
        let sibling_sidecar = bin_dir.join("santhra-translate");
        fs::write(&sibling_sidecar, b"").unwrap();
        assert_eq!(
            resolve_sidecar_binary_from(None, Some(fake_exe), &system_dirs, "santhra-translate",),
            sibling_sidecar
        );

        // When nothing exists locally, falls back to bare binary name on PATH.
        assert_eq!(
            resolve_sidecar_binary_from(None, None, &[], "santhra-translate"),
            PathBuf::from("santhra-translate")
        );

        let _ = fs::remove_dir_all(&root);
    }
}
