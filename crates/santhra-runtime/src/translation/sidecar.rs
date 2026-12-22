use std::collections::VecDeque;
use std::env;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

use anyhow::{Context, Result, bail};

use super::{
    PreparedTranslationBatch, TranslationDecodeOptions, TranslationError, TranslationModelMetadata,
    TranslationProvider, TranslationRequest, TranslationResourceProfile, TranslationResult,
};

const MAX_SIDECAR_RESTARTS: u8 = 2;
const SIDECAR_READY_PREFIX: &str = "santhra-translate ready:";
const SIDECAR_READY_TIMEOUT: Duration = Duration::from_secs(15);
const SIDECAR_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_STDERR_TAIL_LINES: usize = 4;

enum SendError {
    Ipc(String),
    Desync(TranslationError),
    Backend(TranslationError),
}

pub struct SidecarProvider {
    child: Child,
    stdin: ChildStdin,
    stdout_rx: Receiver<io::Result<String>>,
    metadata: TranslationModelMetadata,
    binary: PathBuf,
    dir: PathBuf,
    source: String,
    target: String,
    target_prefix: Option<String>,
    threads: usize,
    ready_timeout: Duration,
    request_timeout: Duration,
    restarts: u8,
    desynced: bool,
    next_id: u64,
}

struct SidecarLaunch<'a> {
    binary: &'a Path,
    dir: &'a Path,
    model_id: &'a str,
    source: &'a str,
    target: &'a str,
    target_prefix: Option<&'a str>,
    threads: usize,
    ready_timeout: Duration,
}

fn kill_and_reap(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn spawn_sidecar(
    launch: &SidecarLaunch<'_>,
) -> Result<(Child, ChildStdin, Receiver<io::Result<String>>)> {
    let bin_name = format!("santhra-translate{}", env::consts::EXE_SUFFIX);
    let mut cmd = Command::new(launch.binary);
    cmd.arg("--model-dir")
        .arg(launch.dir)
        .arg("--model-id")
        .arg(launch.model_id)
        .arg("--source")
        .arg(launch.source)
        .arg("--target")
        .arg(launch.target);
    if let Some(prefix) = launch.target_prefix.filter(|p| !p.is_empty()) {
        cmd.arg("--target-prefix").arg(prefix);
    }
    if launch.threads > 0 {
        cmd.arg("--threads").arg(launch.threads.to_string());
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().with_context(|| {
        format!(
            "start {} (ensure {bin_name} is installed beside Santhra, in /usr/libexec/santhra or /usr/lib/santhra, or set SANTHRA_TRANSLATE_BIN)",
            launch.binary.display()
        )
    })?;
    let ready_rx = match child.stderr.take() {
        Some(stderr) => {
            let (ready_tx, ready_rx) = mpsc::sync_channel::<std::result::Result<(), String>>(1);
            let mut stderr_reader = BufReader::new(stderr);
            if let Err(err) = std::thread::Builder::new()
                .name("santhra-translate-stderr".into())
                .spawn(move || {
                    let mut tail = VecDeque::with_capacity(MAX_STDERR_TAIL_LINES);
                    let mut signaled = false;
                    let mut buf = Vec::new();
                    loop {
                        buf.clear();
                        match stderr_reader.read_until(b'\n', &mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {
                                let line = String::from_utf8_lossy(&buf);
                                let line = line.trim_end_matches(['\r', '\n']);
                                eprintln!("{line}");
                                if !signaled {
                                    if line.contains(SIDECAR_READY_PREFIX) {
                                        let _ = ready_tx.send(Ok(()));
                                        signaled = true;
                                    } else if !line.is_empty() {
                                        if tail.len() == MAX_STDERR_TAIL_LINES {
                                            tail.pop_front();
                                        }
                                        tail.push_back(line.to_owned());
                                    }
                                }
                            }
                        }
                    }
                    if !signaled {
                        let summary = if tail.is_empty() {
                            "process exited before reporting ready".to_owned()
                        } else {
                            tail.into_iter().collect::<Vec<_>>().join(" | ")
                        };
                        let _ = ready_tx.send(Err(summary));
                    }
                })
            {
                kill_and_reap(&mut child);
                return Err(err).context("spawn translation stderr reader thread");
            }
            ready_rx
        }
        None => {
            kill_and_reap(&mut child);
            bail!("translation process stderr is unavailable");
        }
    };
    let (stdin, stdout) = match (child.stdin.take(), child.stdout.take()) {
        (Some(stdin), Some(stdout)) => (stdin, stdout),
        (None, _) => {
            kill_and_reap(&mut child);
            bail!("translation process stdin is unavailable");
        }
        (_, None) => {
            kill_and_reap(&mut child);
            bail!("translation process stdout is unavailable");
        }
    };
    let (stdout_tx, stdout_rx) = mpsc::sync_channel::<io::Result<String>>(1);
    let mut stdout_reader = BufReader::new(stdout);
    if let Err(err) = std::thread::Builder::new()
        .name("santhra-translate-stdout".into())
        .spawn(move || {
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match stdout_reader.read_until(b'\n', &mut buf) {
                    Ok(0) => break,
                    Ok(_) => {
                        let line = String::from_utf8_lossy(&buf).into_owned();
                        if stdout_tx.send(Ok(line)).is_err() {
                            break;
                        }
                    }
                    Err(err) => {
                        let _ = stdout_tx.send(Err(err));
                        break;
                    }
                }
            }
        })
    {
        kill_and_reap(&mut child);
        return Err(err).context("spawn translation stdout reader thread");
    }
    match ready_rx.recv_timeout(launch.ready_timeout) {
        Ok(Ok(())) => Ok((child, stdin, stdout_rx)),
        Ok(Err(summary)) => {
            kill_and_reap(&mut child);
            bail!("{} failed to start: {summary}", launch.binary.display());
        }
        Err(RecvTimeoutError::Timeout) => {
            kill_and_reap(&mut child);
            bail!(
                "{} timed out after {:.1}s waiting for startup readiness",
                launch.binary.display(),
                launch.ready_timeout.as_secs_f32()
            );
        }
        Err(RecvTimeoutError::Disconnected) => {
            kill_and_reap(&mut child);
            bail!(
                "{} stderr reader stopped before startup readiness",
                launch.binary.display()
            );
        }
    }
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
        Self::new_with_options(metadata, dir, source, target, threads, None)
    }

    pub fn new_with_options(
        metadata: TranslationModelMetadata,
        dir: &Path,
        source: &str,
        target: &str,
        threads: usize,
        target_prefix: Option<&str>,
    ) -> Result<Self> {
        let bin_name = format!("santhra-translate{}", env::consts::EXE_SUFFIX);
        let binary = resolve_sidecar_binary(&bin_name);
        Self::new_with_binary_options(
            binary,
            metadata,
            dir,
            source,
            target,
            threads,
            target_prefix,
        )
    }

    #[cfg(all(test, unix))]
    fn new_with_binary(
        binary: PathBuf,
        metadata: TranslationModelMetadata,
        dir: &Path,
        source: &str,
        target: &str,
        threads: usize,
    ) -> Result<Self> {
        Self::new_with_binary_options(binary, metadata, dir, source, target, threads, None)
    }

    fn new_with_binary_options(
        binary: PathBuf,
        metadata: TranslationModelMetadata,
        dir: &Path,
        source: &str,
        target: &str,
        threads: usize,
        target_prefix: Option<&str>,
    ) -> Result<Self> {
        Self::new_with_binary_inner(
            binary,
            metadata,
            dir,
            source,
            target,
            target_prefix,
            threads,
            SIDECAR_READY_TIMEOUT,
            SIDECAR_REQUEST_TIMEOUT,
        )
    }

    #[cfg(all(test, unix))]
    #[allow(clippy::too_many_arguments)]
    fn new_with_binary_timeouts(
        binary: PathBuf,
        metadata: TranslationModelMetadata,
        dir: &Path,
        source: &str,
        target: &str,
        threads: usize,
        ready_timeout: Duration,
        request_timeout: Duration,
    ) -> Result<Self> {
        Self::new_with_binary_inner(
            binary,
            metadata,
            dir,
            source,
            target,
            None,
            threads,
            ready_timeout,
            request_timeout,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn new_with_binary_inner(
        binary: PathBuf,
        metadata: TranslationModelMetadata,
        dir: &Path,
        source: &str,
        target: &str,
        target_prefix: Option<&str>,
        threads: usize,
        ready_timeout: Duration,
        request_timeout: Duration,
    ) -> Result<Self> {
        let target_prefix = target_prefix.filter(|p| !p.is_empty()).map(str::to_owned);
        let launch = SidecarLaunch {
            binary: &binary,
            dir,
            model_id: &metadata.id,
            source,
            target,
            target_prefix: target_prefix.as_deref(),
            threads,
            ready_timeout,
        };
        let (child, stdin, stdout_rx) = spawn_sidecar(&launch)?;
        Ok(Self {
            child,
            stdin,
            stdout_rx,
            metadata,
            binary,
            dir: dir.to_path_buf(),
            source: source.to_owned(),
            target: target.to_owned(),
            target_prefix,
            threads,
            ready_timeout,
            request_timeout,
            restarts: 0,
            desynced: false,
            next_id: 0,
        })
    }

    fn respawn(&mut self) -> Result<()> {
        kill_and_reap(&mut self.child);
        let launch = SidecarLaunch {
            binary: &self.binary,
            dir: &self.dir,
            model_id: &self.metadata.id,
            source: &self.source,
            target: &self.target,
            target_prefix: self.target_prefix.as_deref(),
            threads: self.threads,
            ready_timeout: self.ready_timeout,
        };
        let (child, stdin, stdout_rx) = spawn_sidecar(&launch)?;
        self.child = child;
        self.stdin = stdin;
        self.stdout_rx = stdout_rx;
        self.desynced = false;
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
        let line = match self.stdout_rx.recv_timeout(self.request_timeout) {
            Ok(Ok(line)) => line,
            Ok(Err(err)) => return Err(SendError::Ipc(err.to_string())),
            Err(RecvTimeoutError::Timeout) => {
                return Err(SendError::Ipc("translation request timed out".into()));
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(SendError::Ipc("translation process exited".into()));
            }
        };
        let response: serde_json::Value = serde_json::from_str(&line)
            .map_err(|err| SendError::Desync(TranslationError::Backend(err.to_string())))?;
        if response["id"].as_u64() != Some(id) {
            return Err(SendError::Desync(TranslationError::Backend(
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
        if self.desynced {
            if self.restarts >= MAX_SIDECAR_RESTARTS {
                return Err(TranslationError::Backend(format!(
                    "sidecar desynchronized (sidecar restart limit {MAX_SIDECAR_RESTARTS} reached)"
                )));
            }
            self.restarts += 1;
            self.respawn().map_err(|respawn_err| {
                TranslationError::Backend(format!(
                    "sidecar desynchronized; sidecar restart failed: {respawn_err}"
                ))
            })?;
        }
        match self.send_batch(chunks, options) {
            Ok(texts) => Ok(texts),
            Err(SendError::Backend(err)) => Err(err),
            Err(SendError::Desync(err)) => {
                self.desynced = true;
                Err(err)
            }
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
                        SendError::Desync(err) => {
                            self.desynced = true;
                            err
                        }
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
        kill_and_reap(&mut self.child);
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

    // Serializes mock script writes and fork/exec so parallel tests don't hit ETXTBSY on Linux.
    #[cfg(unix)]
    static MOCK_SIDECAR_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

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
        let _guard = MOCK_SIDECAR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = make_temp_dir("batch");
        let log = root.join("calls.log");
        let script = format!(
            r#"#!/usr/bin/env python3
import json, sys
log_path = {log:?}
with open(log_path, "a") as f:
    f.write("SPAWN:" + " ".join(sys.argv[1:]) + "\n")
print("santhra-translate ready: mock-en-id (en→id)", file=sys.stderr, flush=True)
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
        let _guard = MOCK_SIDECAR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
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
print("santhra-translate ready: mock", file=sys.stderr, flush=True)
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

    #[cfg(unix)]
    #[test]
    fn sidecar_fails_immediately_when_process_exits_before_ready() {
        let _guard = MOCK_SIDECAR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = make_temp_dir("exit-before-ready");
        let script = r#"#!/usr/bin/env python3
import sys
print("Error: corrupt source.spm", file=sys.stderr, flush=True)
sys.exit(1)
"#;
        let mock = write_mock_sidecar(&root, "mock-fail", script);
        let err = SidecarProvider::new_with_binary(mock, test_metadata(), &root, "en", "id", 1)
            .err()
            .expect("expected startup error when sidecar exits before ready");
        let msg = err.to_string();
        assert!(
            msg.contains("corrupt source.spm"),
            "missing stderr reason in error: {msg}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn sidecar_times_out_when_never_ready() {
        let _guard = MOCK_SIDECAR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = make_temp_dir("ready-timeout");
        let script = r#"#!/usr/bin/env python3
import time
time.sleep(5)
"#;
        let mock = write_mock_sidecar(&root, "mock-hang", script);
        let err = SidecarProvider::new_with_binary_timeouts(
            mock,
            test_metadata(),
            &root,
            "en",
            "id",
            1,
            Duration::from_millis(150),
            SIDECAR_REQUEST_TIMEOUT,
        )
        .err()
        .expect("expected timeout error when sidecar never reports ready");
        let msg = err.to_string();
        assert!(msg.contains("timed out"), "unexpected error: {msg}");
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn sidecar_handles_malformed_json_without_panicking() {
        let _guard = MOCK_SIDECAR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = make_temp_dir("malformed-json");
        let script = r#"#!/usr/bin/env python3
import sys
print("santhra-translate ready: mock", file=sys.stderr, flush=True)
for _ in sys.stdin:
    print("{not valid json", flush=True)
"#;
        let mock = write_mock_sidecar(&root, "mock-bad-json", script);
        let mut provider =
            SidecarProvider::new_with_binary(mock, test_metadata(), &root, "en", "id", 1).unwrap();
        let res = provider.translate(&TranslationRequest {
            segment_id: 1,
            pair: super::super::LanguagePair::new("en", "id"),
            text: "hello".into(),
        });
        assert!(matches!(res, Err(TranslationError::Backend(_))));
        assert_eq!(provider.restarts, 0);
        drop(provider);
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn sidecar_rejects_response_id_mismatch() {
        let _guard = MOCK_SIDECAR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = make_temp_dir("id-mismatch");
        let script = r#"#!/usr/bin/env python3
import json, sys
print("santhra-translate ready: mock", file=sys.stderr, flush=True)
for line in sys.stdin:
    req = json.loads(line)
    print(json.dumps({"id": req["id"] + 99, "texts": req["texts"], "error": None}), flush=True)
"#;
        let mock = write_mock_sidecar(&root, "mock-bad-id", script);
        let mut provider =
            SidecarProvider::new_with_binary(mock, test_metadata(), &root, "en", "id", 1).unwrap();
        let res = provider.translate(&TranslationRequest {
            segment_id: 1,
            pair: super::super::LanguagePair::new("en", "id"),
            text: "hello".into(),
        });
        assert!(matches!(res, Err(TranslationError::Backend(msg)) if msg.contains("id mismatch")));
        assert_eq!(provider.restarts, 0);
        drop(provider);
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn sidecar_rejects_batch_length_mismatch() {
        let _guard = MOCK_SIDECAR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = make_temp_dir("len-mismatch");
        let script = r#"#!/usr/bin/env python3
import json, sys
print("santhra-translate ready: mock", file=sys.stderr, flush=True)
for line in sys.stdin:
    req = json.loads(line)
    print(json.dumps({"id": req["id"], "texts": ["only-one"], "error": None}), flush=True)
"#;
        let mock = write_mock_sidecar(&root, "mock-bad-len", script);
        let mut provider =
            SidecarProvider::new_with_binary(mock, test_metadata(), &root, "en", "id", 1).unwrap();
        let pair = super::super::LanguagePair::new("en", "id");
        let results = provider.translate_batch(&[
            TranslationRequest {
                segment_id: 1,
                pair: pair.clone(),
                text: "First.".into(),
            },
            TranslationRequest {
                segment_id: 2,
                pair,
                text: "Second.".into(),
            },
        ]);
        assert_eq!(results.len(), 2);
        for res in results {
            assert!(
                matches!(res, Err(TranslationError::Backend(msg)) if msg.contains("size mismatch"))
            );
        }
        assert_eq!(provider.restarts, 0);
        drop(provider);
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn sidecar_rejects_batch_with_too_many_results() {
        let _guard = MOCK_SIDECAR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = make_temp_dir("too-many-results");
        let script = r#"#!/usr/bin/env python3
import json, sys
print("santhra-translate ready: mock", file=sys.stderr, flush=True)
for line in sys.stdin:
    req = json.loads(line)
    print(json.dumps({"id": req["id"], "texts": ["one", "two", "three"], "error": None}), flush=True)
"#;
        let mock = write_mock_sidecar(&root, "mock-too-many", script);
        let mut provider =
            SidecarProvider::new_with_binary(mock, test_metadata(), &root, "en", "id", 1).unwrap();
        let pair = super::super::LanguagePair::new("en", "id");
        let results = provider.translate_batch(&[
            TranslationRequest {
                segment_id: 1,
                pair: pair.clone(),
                text: "First.".into(),
            },
            TranslationRequest {
                segment_id: 2,
                pair,
                text: "Second.".into(),
            },
        ]);
        assert_eq!(results.len(), 2);
        for res in results {
            assert!(
                matches!(res, Err(TranslationError::Backend(msg)) if msg.contains("size mismatch"))
            );
        }
        assert_eq!(provider.restarts, 0);
        drop(provider);
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn sidecar_recovers_from_mid_request_hang_timeout() {
        let _guard = MOCK_SIDECAR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = make_temp_dir("hang-recover");
        let counter = root.join("spawns.txt");
        let script = format!(
            r#"#!/usr/bin/env python3
import json, os, sys, time
counter_path = {counter:?}
count = 0
if os.path.exists(counter_path):
    with open(counter_path) as f:
        count = int(f.read().strip() or "0")
count += 1
with open(counter_path, "w") as f:
    f.write(str(count))
print("santhra-translate ready: mock", file=sys.stderr, flush=True)
for line in sys.stdin:
    req = json.loads(line)
    if count == 1:
        time.sleep(10)
        continue
    texts = [f"ok{{count}}:{{t}}" for t in req["texts"]]
    print(json.dumps({{"id": req["id"], "texts": texts, "error": None}}), flush=True)
"#,
            counter = counter.to_str().unwrap()
        );
        let mock = write_mock_sidecar(&root, "mock-hang-once", &script);
        let mut provider = SidecarProvider::new_with_binary_timeouts(
            mock,
            test_metadata(),
            &root,
            "en",
            "id",
            1,
            SIDECAR_READY_TIMEOUT,
            Duration::from_millis(150),
        )
        .unwrap();

        let started = std::time::Instant::now();
        let res = provider
            .translate(&TranslationRequest {
                segment_id: 1,
                pair: super::super::LanguagePair::new("en", "id"),
                text: "hello".into(),
            })
            .unwrap();
        let elapsed = started.elapsed();

        assert_eq!(res.text, "ok2:hello");
        assert_eq!(provider.restarts, 1);
        assert!(
            elapsed < Duration::from_secs(2),
            "hang recovery took too long: {elapsed:?}"
        );
        assert_eq!(fs::read_to_string(&counter).unwrap().trim(), "2");

        drop(provider);
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn sidecar_fails_cleanly_when_hang_exhausts_restarts() {
        let _guard = MOCK_SIDECAR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = make_temp_dir("hang-exhaust");
        let counter = root.join("spawns.txt");
        let script = format!(
            r#"#!/usr/bin/env python3
import os, sys, time
counter_path = {counter:?}
count = 0
if os.path.exists(counter_path):
    with open(counter_path) as f:
        count = int(f.read().strip() or "0")
count += 1
with open(counter_path, "w") as f:
    f.write(str(count))
print("santhra-translate ready: mock", file=sys.stderr, flush=True)
for _ in sys.stdin:
    time.sleep(10)
"#,
            counter = counter.to_str().unwrap()
        );
        let mock = write_mock_sidecar(&root, "mock-hang-always", &script);
        let mut provider = SidecarProvider::new_with_binary_timeouts(
            mock,
            test_metadata(),
            &root,
            "en",
            "id",
            1,
            SIDECAR_READY_TIMEOUT,
            Duration::from_millis(150),
        )
        .unwrap();
        let pair = super::super::LanguagePair::new("en", "id");

        let started = std::time::Instant::now();
        let r1 = provider.translate(&TranslationRequest {
            segment_id: 1,
            pair: pair.clone(),
            text: "one".into(),
        });
        assert!(matches!(r1, Err(TranslationError::Backend(msg)) if msg.contains("timed out")));
        assert_eq!(provider.restarts, 1);

        let r2 = provider.translate(&TranslationRequest {
            segment_id: 2,
            pair: pair.clone(),
            text: "two".into(),
        });
        assert!(matches!(r2, Err(TranslationError::Backend(msg)) if msg.contains("timed out")));
        assert_eq!(provider.restarts, MAX_SIDECAR_RESTARTS);

        let r3 = provider.translate(&TranslationRequest {
            segment_id: 3,
            pair,
            text: "three".into(),
        });
        assert!(
            matches!(r3, Err(TranslationError::Backend(msg)) if msg.contains("timed out") && msg.contains("restart limit"))
        );
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "hang exhaustion took too long: {:?}",
            started.elapsed()
        );
        assert_eq!(fs::read_to_string(&counter).unwrap().trim(), "3");

        drop(provider);
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn sidecar_recovers_from_unexpected_stdout_eof() {
        let _guard = MOCK_SIDECAR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = make_temp_dir("stdout-eof");
        let counter = root.join("spawns.txt");
        let script = format!(
            r#"#!/usr/bin/env python3
import json, os, sys, time
counter_path = {counter:?}
count = 0
if os.path.exists(counter_path):
    with open(counter_path) as f:
        count = int(f.read().strip() or "0")
count += 1
with open(counter_path, "w") as f:
    f.write(str(count))
print("santhra-translate ready: mock", file=sys.stderr, flush=True)
while True:
    line = sys.stdin.readline()
    if not line:
        break
    if count == 1:
        sys.stdout.flush()
        os.close(1)
        time.sleep(5)
        break
    req = json.loads(line)
    texts = [f"ok{{count}}:{{t}}" for t in req["texts"]]
    print(json.dumps({{"id": req["id"], "texts": texts, "error": None}}), flush=True)
"#,
            counter = counter.to_str().unwrap()
        );
        let mock = write_mock_sidecar(&root, "mock-stdout-eof", &script);
        let mut provider = SidecarProvider::new_with_binary_timeouts(
            mock,
            test_metadata(),
            &root,
            "en",
            "id",
            1,
            SIDECAR_READY_TIMEOUT,
            Duration::from_secs(5),
        )
        .unwrap();

        let started = std::time::Instant::now();
        let res = provider
            .translate(&TranslationRequest {
                segment_id: 1,
                pair: super::super::LanguagePair::new("en", "id"),
                text: "hello".into(),
            })
            .unwrap();
        let elapsed = started.elapsed();

        assert_eq!(res.text, "ok2:hello");
        assert_eq!(provider.restarts, 1);
        assert!(
            elapsed < Duration::from_secs(2),
            "stdout EOF recovery should not wait for timeout: {elapsed:?}"
        );
        assert_eq!(fs::read_to_string(&counter).unwrap().trim(), "2");

        drop(provider);
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn queue_shutdown_with_pending_hung_sidecar_does_not_deadlock() {
        let _guard = MOCK_SIDECAR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = make_temp_dir("queue-shutdown-hang");
        let script = r#"#!/usr/bin/env python3
import sys, time
print("santhra-translate ready: mock", file=sys.stderr, flush=True)
for _ in sys.stdin:
    time.sleep(10)
"#;
        let mock = write_mock_sidecar(&root, "mock-queue-hang", script);
        let provider = SidecarProvider::new_with_binary_timeouts(
            mock,
            test_metadata(),
            &root,
            "en",
            "id",
            1,
            SIDECAR_READY_TIMEOUT,
            Duration::from_millis(150),
        )
        .unwrap();

        let mut queue = super::super::TranslationQueue::new(provider);
        queue
            .submit(super::super::TranslationJob::Final {
                segment_id: 42,
                text: "hello".into(),
                pair: super::super::LanguagePair::new("en", "id"),
            })
            .unwrap();

        let started = std::time::Instant::now();
        queue.shutdown();
        let elapsed = started.elapsed();

        assert!(
            elapsed < Duration::from_secs(2),
            "queue shutdown waited too long on hung sidecar: {elapsed:?}"
        );
        let update = queue
            .updates()
            .recv_timeout(Duration::from_secs(1))
            .unwrap();
        assert!(matches!(
            update,
            super::super::TranslationUpdate::Failed {
                segment_id: Some(42),
                message,
            } if message.contains("timed out")
        ));
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn sidecar_recovers_on_next_request_after_protocol_id_desync() {
        let _guard = MOCK_SIDECAR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = make_temp_dir("id-desync-recover");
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
print("santhra-translate ready: mock", file=sys.stderr, flush=True)
for line in sys.stdin:
    req = json.loads(line)
    if count == 1:
        print(json.dumps({{"id": 999, "texts": req["texts"], "error": None}}), flush=True)
    else:
        texts = [f"ok{{count}}:{{t}}" for t in req["texts"]]
        print(json.dumps({{"id": req["id"], "texts": texts, "error": None}}), flush=True)
"#,
            counter = counter.to_str().unwrap()
        );
        let mock = write_mock_sidecar(&root, "mock-id-desync", &script);
        let mut provider =
            SidecarProvider::new_with_binary(mock, test_metadata(), &root, "en", "id", 1).unwrap();
        let pair = super::super::LanguagePair::new("en", "id");

        let r1 = provider.translate(&TranslationRequest {
            segment_id: 1,
            pair: pair.clone(),
            text: "first".into(),
        });
        assert!(matches!(r1, Err(TranslationError::Backend(msg)) if msg.contains("id mismatch")));
        assert_eq!(provider.restarts, 0);
        assert!(provider.desynced);

        let r2 = provider
            .translate(&TranslationRequest {
                segment_id: 2,
                pair,
                text: "second".into(),
            })
            .unwrap();
        assert_eq!(r2.text, "ok2:second");
        assert_eq!(provider.restarts, 1);
        assert!(!provider.desynced);
        assert_eq!(fs::read_to_string(&counter).unwrap().trim(), "2");

        drop(provider);
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn sidecar_forwards_target_prefix_when_configured_and_omits_when_none() {
        let _guard = MOCK_SIDECAR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = make_temp_dir("target-prefix");
        let log = root.join("argv.log");
        let script = format!(
            r#"#!/usr/bin/env python3
import json, sys
with open({log:?}, "a") as f:
    f.write(json.dumps(sys.argv[1:]) + "\n")
print("santhra-translate ready: mock-en-zh (en→zh)", file=sys.stderr, flush=True)
for _ in sys.stdin:
    break
"#,
            log = log.to_str().unwrap()
        );
        let mock = write_mock_sidecar(&root, "mock-prefix", &script);

        let mut with_prefix = SidecarProvider::new_with_binary_options(
            mock.clone(),
            test_metadata(),
            &root,
            "en",
            "zh",
            1,
            Some(">>cmn_Hans<<"),
        )
        .unwrap();
        with_prefix.respawn().unwrap();
        drop(with_prefix);

        let without_prefix = SidecarProvider::new_with_binary_options(
            mock.clone(),
            test_metadata(),
            &root,
            "en",
            "zh",
            1,
            None,
        )
        .unwrap();
        drop(without_prefix);

        let empty_prefix = SidecarProvider::new_with_binary_options(
            mock,
            test_metadata(),
            &root,
            "en",
            "zh",
            1,
            Some(""),
        )
        .unwrap();
        drop(empty_prefix);

        let lines: Vec<Vec<String>> = fs::read_to_string(&log)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 4);
        for argv in &lines[..2] {
            let pos = argv
                .iter()
                .position(|a| a == "--target-prefix")
                .expect("expected --target-prefix in argv");
            assert_eq!(argv.get(pos + 1).map(String::as_str), Some(">>cmn_Hans<<"));
        }
        assert!(!lines[2].iter().any(|a| a == "--target-prefix"));
        assert!(!lines[3].iter().any(|a| a == "--target-prefix"));

        let _ = fs::remove_dir_all(&root);
    }
}
