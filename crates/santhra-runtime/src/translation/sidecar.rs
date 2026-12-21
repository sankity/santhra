use std::env;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use anyhow::{Context, Result};

use super::{
    PreparedTranslationBatch, TranslationDecodeOptions, TranslationError, TranslationModelMetadata,
    TranslationProvider, TranslationRequest, TranslationResourceProfile, TranslationResult,
};

const MAX_SIDECAR_RESTARTS: u8 = 2;

enum SendError {
    Ipc(String),
    Backend(TranslationError),
}

pub struct SidecarProvider {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    metadata: TranslationModelMetadata,
    binary: PathBuf,
    dir: PathBuf,
    source: String,
    target: String,
    threads: usize,
    restarts: u8,
    next_id: u64,
}

fn spawn_sidecar(
    binary: &Path,
    bin_name: &str,
    dir: &Path,
    model_id: &str,
    source: &str,
    target: &str,
    threads: usize,
) -> Result<(Child, ChildStdin, BufReader<ChildStdout>)> {
    let mut cmd = Command::new(binary);
    cmd.arg("--model-dir")
        .arg(dir)
        .arg("--model-id")
        .arg(model_id)
        .arg("--source")
        .arg(source)
        .arg("--target")
        .arg(target);
    if threads > 0 {
        cmd.arg("--threads").arg(threads.to_string());
    }
    cmd.stdin(Stdio::piped())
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
    Ok((child, stdin, stdout))
}

impl SidecarProvider {
    pub fn new(
        metadata: TranslationModelMetadata,
        dir: &Path,
        source: &str,
        target: &str,
    ) -> Result<Self> {
        Self::new_with_threads(
            metadata,
            dir,
            source,
            target,
            TranslationResourceProfile::Balanced.threads(),
        )
    }

    pub fn new_with_threads(
        metadata: TranslationModelMetadata,
        dir: &Path,
        source: &str,
        target: &str,
        threads: usize,
    ) -> Result<Self> {
        let bin_name = format!("santhra-translate{}", env::consts::EXE_SUFFIX);
        let binary = resolve_sidecar_binary(&bin_name);
        Self::new_with_binary(binary, metadata, dir, source, target, threads)
    }

    fn new_with_binary(
        binary: PathBuf,
        metadata: TranslationModelMetadata,
        dir: &Path,
        source: &str,
        target: &str,
        threads: usize,
    ) -> Result<Self> {
        let bin_name = format!("santhra-translate{}", env::consts::EXE_SUFFIX);
        let (child, stdin, stdout) = spawn_sidecar(
            &binary,
            &bin_name,
            dir,
            &metadata.id,
            source,
            target,
            threads,
        )?;
        Ok(Self {
            child,
            stdin,
            stdout,
            metadata,
            binary,
            dir: dir.to_path_buf(),
            source: source.to_owned(),
            target: target.to_owned(),
            threads,
            restarts: 0,
            next_id: 0,
        })
    }

    fn respawn(&mut self) -> Result<()> {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let bin_name = format!("santhra-translate{}", env::consts::EXE_SUFFIX);
        let (child, stdin, stdout) = spawn_sidecar(
            &self.binary,
            &bin_name,
            &self.dir,
            &self.metadata.id,
            &self.source,
            &self.target,
            self.threads,
        )?;
        self.child = child;
        self.stdin = stdin;
        self.stdout = stdout;
        Ok(())
    }

    fn send_batch(
        &mut self,
        chunks: &[String],
        options: TranslationDecodeOptions,
    ) -> std::result::Result<Vec<String>, SendError> {
        self.next_id += 1;
        let id = self.next_id;
        let payload = serde_json::json!({
            "id": id,
            "texts": chunks,
            "beam_size": options.beam_size,
            "no_repeat_ngram_size": options.no_repeat_ngram_size,
            "repetition_penalty": options.repetition_penalty,
        })
        .to_string();
        writeln!(self.stdin, "{payload}").map_err(|err| SendError::Ipc(err.to_string()))?;
        self.stdin
            .flush()
            .map_err(|err| SendError::Ipc(err.to_string()))?;
        let mut line = String::new();
        let read = self
            .stdout
            .read_line(&mut line)
            .map_err(|err| SendError::Ipc(err.to_string()))?;
        if read == 0 {
            return Err(SendError::Ipc("translation process exited".into()));
        }
        let response: serde_json::Value = serde_json::from_str(&line)
            .map_err(|err| SendError::Backend(TranslationError::Backend(err.to_string())))?;
        if response["id"].as_u64() != Some(id) {
            return Err(SendError::Backend(TranslationError::Backend(
                "translation response id mismatch".into(),
            )));
        }
        if let Some(err) = response["error"].as_str() {
            return Err(SendError::Backend(TranslationError::Backend(
                err.to_owned(),
            )));
        }
        let texts = response["texts"].as_array().ok_or_else(|| {
            SendError::Backend(TranslationError::Backend(
                "translation response has no texts array".into(),
            ))
        })?;
        if texts.len() != chunks.len() {
            return Err(SendError::Backend(TranslationError::Backend(format!(
                "translation response size mismatch: expected {}, got {}",
                chunks.len(),
                texts.len()
            ))));
        }
        texts
            .iter()
            .map(|item| {
                item.as_str().map(str::to_owned).ok_or_else(|| {
                    SendError::Backend(TranslationError::Backend(
                        "translation response contains non-string entry".into(),
                    ))
                })
            })
            .collect()
    }

    fn translate_chunks(
        &mut self,
        chunks: &[String],
        options: TranslationDecodeOptions,
    ) -> std::result::Result<Vec<String>, TranslationError> {
        match self.send_batch(chunks, options) {
            Ok(texts) => Ok(texts),
            Err(SendError::Backend(err)) => Err(err),
            Err(SendError::Ipc(err)) => {
                if self.restarts >= MAX_SIDECAR_RESTARTS {
                    return Err(TranslationError::Backend(format!(
                        "{err} (sidecar restart limit {MAX_SIDECAR_RESTARTS} reached)"
                    )));
                }
                self.restarts += 1;
                self.respawn().map_err(|respawn_err| {
                    TranslationError::Backend(format!(
                        "{err}; sidecar restart failed: {respawn_err}"
                    ))
                })?;
                self.send_batch(chunks, options)
                    .map_err(|retry_err| match retry_err {
                        SendError::Backend(err) => err,
                        SendError::Ipc(err) => TranslationError::Backend(err),
                    })
            }
        }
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
            self.translate_chunks(&batch.chunks, options)
        };
        batch.reassemble(requests, &self.metadata.id, translated)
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
    allow_release_fallback: bool,
) -> PathBuf {
    if let Some(path) = env_override.filter(|p| !p.as_os_str().is_empty()) {
        return path;
    }
    if let Some(parent) = current_exe.as_deref().and_then(Path::parent) {
        let sibling = parent.join(bin_name);
        if sibling.is_file() {
            return sibling;
        }
        if allow_release_fallback
            && parent.file_name() == Some(std::ffi::OsStr::new("debug"))
            && let Some(target_dir) = parent.parent()
        {
            let release = target_dir.join("release").join(bin_name);
            if release.is_file() {
                return release;
            }
        }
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
        cfg!(debug_assertions),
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
                false,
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
                false,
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
                false,
            ),
            libexec_sidecar
        );

        // Sibling binary beside current_exe takes precedence over system dirs.
        let sibling_sidecar = bin_dir.join("santhra-translate");
        fs::write(&sibling_sidecar, b"").unwrap();
        assert_eq!(
            resolve_sidecar_binary_from(
                None,
                Some(fake_exe),
                &system_dirs,
                "santhra-translate",
                false,
            ),
            sibling_sidecar
        );

        // When nothing exists locally, falls back to bare binary name on PATH.
        assert_eq!(
            resolve_sidecar_binary_from(None, None, &[], "santhra-translate", false),
            PathBuf::from("santhra-translate")
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn debug_build_falls_back_to_release_sibling_when_enabled() {
        let root = make_temp_dir("release-fallback");
        let debug_dir = root.join("target").join("debug");
        let release_dir = root.join("target").join("release");
        let system_dir = root.join("libexec");
        fs::create_dir_all(&debug_dir).unwrap();
        fs::create_dir_all(&release_dir).unwrap();
        fs::create_dir_all(&system_dir).unwrap();

        let fake_exe = debug_dir.join("santhra-desktop");
        let release_sidecar = release_dir.join("santhra-translate");
        let system_sidecar = system_dir.join("santhra-translate");
        fs::write(&release_sidecar, b"").unwrap();
        fs::write(&system_sidecar, b"").unwrap();
        let system_dirs = [system_dir.as_path()];

        // Fallback disabled skips target/release/santhra-translate.
        assert_eq!(
            resolve_sidecar_binary_from(
                None,
                Some(fake_exe.clone()),
                &system_dirs,
                "santhra-translate",
                false,
            ),
            system_sidecar
        );

        // Fallback enabled uses target/release/santhra-translate before system dirs.
        assert_eq!(
            resolve_sidecar_binary_from(
                None,
                Some(fake_exe.clone()),
                &system_dirs,
                "santhra-translate",
                true,
            ),
            release_sidecar
        );

        // Sibling target/debug/santhra-translate still wins when present.
        let debug_sidecar = debug_dir.join("santhra-translate");
        fs::write(&debug_sidecar, b"").unwrap();
        assert_eq!(
            resolve_sidecar_binary_from(
                None,
                Some(fake_exe),
                &system_dirs,
                "santhra-translate",
                true,
            ),
            debug_sidecar
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    fn write_mock_sidecar(dir: &Path, name: &str, script: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;

        let path = dir.join(name);
        fs::write(&path, script).unwrap();
        let mut perms = fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).unwrap();
        path
    }

    #[cfg(unix)]
    fn test_metadata() -> TranslationModelMetadata {
        TranslationModelMetadata {
            id: "mock-en-id".into(),
            pair: super::super::LanguagePair::new("en", "id"),
            size_bytes: 0,
            license: "Apache-2.0".into(),
            local_path: PathBuf::from("/tmp/mock-model"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn sidecar_batches_multiple_requests_in_one_ipc_call() {
        let root = make_temp_dir("batch");
        let log = root.join("calls.log");
        let script = format!(
            r#"#!/usr/bin/env python3
import json, sys
log_path = {log:?}
with open(log_path, "a") as f:
    f.write("SPAWN:" + " ".join(sys.argv[1:]) + "\n")
for line in sys.stdin:
    req = json.loads(line)
    with open(log_path, "a") as f:
        f.write("REQ:" + json.dumps(req) + "\n")
    texts = [f"tr({{t}})" for t in req["texts"]]
    print(json.dumps({{"id": req["id"], "texts": texts, "error": None}}), flush=True)
"#,
            log = log.to_str().unwrap()
        );
        let mock = write_mock_sidecar(&root, "mock-translate", &script);
        let mut provider =
            SidecarProvider::new_with_binary(mock, test_metadata(), &root, "en", "id", 2).unwrap();

        let pair = super::super::LanguagePair::new("en", "id");
        let requests = vec![
            TranslationRequest {
                segment_id: 10,
                pair: pair.clone(),
                text: "First sentence. Second sentence.".into(),
            },
            TranslationRequest {
                segment_id: 20,
                pair: pair.clone(),
                text: "   ".into(),
            },
            TranslationRequest {
                segment_id: 30,
                pair,
                text: "Third line! Fourth line?".into(),
            },
        ];
        let options = TranslationDecodeOptions::final_default();
        let results = provider.translate_batch_with_options(&requests, options);

        assert_eq!(results.len(), 3);
        assert_eq!(
            results[0].as_ref().unwrap().text,
            "tr(First sentence.) tr(Second sentence.)"
        );
        assert_eq!(results[0].as_ref().unwrap().segment_id, 10);
        assert_eq!(results[1].as_ref().unwrap().text, "");
        assert_eq!(results[1].as_ref().unwrap().segment_id, 20);
        assert_eq!(
            results[2].as_ref().unwrap().text,
            "tr(Third line!) tr(Fourth line?)"
        );
        assert_eq!(results[2].as_ref().unwrap().segment_id, 30);

        let lines: Vec<String> = fs::read_to_string(&log)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        let req_lines: Vec<&String> = lines.iter().filter(|l| l.starts_with("REQ:")).collect();
        assert_eq!(req_lines.len(), 1, "expected exactly 1 IPC call: {lines:?}");
        assert!(
            lines[0].contains("--threads 2"),
            "missing --threads: {lines:?}"
        );
        let recorded: serde_json::Value =
            serde_json::from_str(req_lines[0].strip_prefix("REQ:").unwrap()).unwrap();
        assert_eq!(recorded["beam_size"], 2);
        assert_eq!(recorded["no_repeat_ngram_size"], 3);
        assert_eq!(
            recorded["repetition_penalty"].as_f64().unwrap() as f32,
            1.05_f32
        );

        drop(provider);
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn sidecar_restarts_with_bounded_recovery() {
        let root = make_temp_dir("restart");
        let counter = root.join("spawns.txt");
        let script = format!(
            r#"#!/usr/bin/env python3
import json, os, sys
counter_path = {counter:?}
count = 0
if os.path.exists(counter_path):
    with open(counter_path) as f:
        count = int(f.read().strip() or "0")
count += 1
with open(counter_path, "w") as f:
    f.write(str(count))
for line in sys.stdin:
    req = json.loads(line)
    # Fail on spawn 1 (crash triggers restart 1 -> succeeds on spawn 2).
    # On spawn 2, succeed on first request, crash on second (triggers restart 2 -> succeeds on spawn 3).
    # On spawn 3, crash immediately (restart limit exhausted -> fails cleanly).
    if count in (1, 3):
        sys.exit(1)
    if count == 2 and req["texts"] == ["trigger-crash-2"]:
        sys.exit(1)
    texts = [f"ok{{count}}:{{t}}" for t in req["texts"]]
    print(json.dumps({{"id": req["id"], "texts": texts, "error": None}}), flush=True)
"#,
            counter = counter.to_str().unwrap()
        );
        let mock = write_mock_sidecar(&root, "mock-crash", &script);
        let mut provider =
            SidecarProvider::new_with_binary(mock, test_metadata(), &root, "en", "id", 1).unwrap();
        let pair = super::super::LanguagePair::new("en", "id");

        // Request 1: spawn 1 crashes, restart 1 spawns #2 and succeeds on retry.
        let r1 = provider
            .translate(&TranslationRequest {
                segment_id: 1,
                pair: pair.clone(),
                text: "hello".into(),
            })
            .unwrap();
        assert_eq!(r1.text, "ok2:hello");
        assert_eq!(provider.restarts, 1);

        // Request 2: spawn 2 crashes on trigger, restart 2 spawns #3 which crashes too -> error cleanly.
        let r2 = provider.translate(&TranslationRequest {
            segment_id: 2,
            pair: pair.clone(),
            text: "trigger-crash-2".into(),
        });
        assert!(matches!(r2, Err(TranslationError::Backend(_))));
        assert_eq!(provider.restarts, MAX_SIDECAR_RESTARTS);

        // Request 3: restarts already exhausted -> fails cleanly without spawning #4.
        let r3 = provider.translate(&TranslationRequest {
            segment_id: 3,
            pair,
            text: "after-limit".into(),
        });
        assert!(matches!(r3, Err(TranslationError::Backend(msg)) if msg.contains("restart limit")));
        assert_eq!(fs::read_to_string(&counter).unwrap().trim(), "3");

        drop(provider);
        let _ = fs::remove_dir_all(&root);
    }
}
