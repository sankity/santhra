#!/usr/bin/env python3
"""Headless real-binary E2E test runner for santhra-desktop (Layer 2).

Drives the real `santhra-desktop` binary over `rune-inspect` v2 stdin/stdout
JSON-RPC with full isolation (temp XDG dirs, private PipeWire null sink,
synthetic speech WAV, local sqlite3 verification).
"""

from __future__ import annotations

import argparse
import collections
import json
import os
import re
import select
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import wave
from pathlib import Path
from typing import Any

SINK_NAME = "santhra_e2e_sink"
SINK_DESCRIPTION = "Santhra_E2E_Sink"
SPEECH_TEXT = (
    "Welcome to Santhra live captions. "
    "Today the weather is very bright and clear."
)
DEFAULT_WINDOW_SIZE = "1280x800"
REQUIRED_MODELS = ("zipformer-en-20m", "opus-mt-en-id-ct2-int8")


class RpcError(RuntimeError):
    """Raised when a JSON-RPC call fails or returns an error payload."""


def step(msg: str) -> None:
    print(f"==> {msg}", flush=True)


def ok(msg: str) -> None:
    print(f"  [PASS] {msg}", flush=True)


def warn(msg: str) -> None:
    print(f"  [WARN] {msg}", flush=True)


def _node_strings(node: dict[str, Any]) -> list[str]:
    out: list[str] = []
    for field in ("text", "label", "value", "description", "title", "content"):
        val = node.get(field)
        if isinstance(val, str) and val:
            out.append(val)
    return out


def tree_elements(tree_resp: Any) -> list[dict[str, Any]]:
    """Return the flat element list from a `rune-inspect` `tree` response."""
    if isinstance(tree_resp, dict):
        inner = tree_resp.get("tree")
        if isinstance(inner, dict) and isinstance(inner.get("elements"), list):
            return [el for el in inner["elements"] if isinstance(el, dict)]
        if isinstance(tree_resp.get("elements"), list):
            return [el for el in tree_resp["elements"] if isinstance(el, dict)]
    if isinstance(tree_resp, list):
        return [el for el in tree_resp if isinstance(el, dict)]
    return []


def subtree_elements(tree_resp: Any, root_node: dict[str, Any]) -> list[dict[str, Any]]:
    """Return `root_node` and all descendants sharing its `path` prefix."""
    root_path = root_node.get("path")
    if not isinstance(root_path, str) or not root_path:
        return [root_node]
    prefix = root_path + "/"
    return [
        el
        for el in tree_elements(tree_resp)
        if el.get("path") == root_path
        or (isinstance(el.get("path"), str) and el["path"].startswith(prefix))
    ]


def collect_text(tree_resp: Any, root_node: dict[str, Any] | None = None) -> list[str]:
    nodes = tree_elements(tree_resp) if root_node is None else subtree_elements(tree_resp, root_node)
    texts: list[str] = []
    for n in nodes:
        texts.extend(_node_strings(n))
    return texts


def joined_text(tree_resp: Any, root_node: dict[str, Any] | None = None) -> str:
    return " ".join(collect_text(tree_resp, root_node))


def find_node_by_key(tree_resp: Any, key: str) -> dict[str, Any] | None:
    for n in tree_elements(tree_resp):
        if n.get("key") == key:
            return n
    return None


def find_nodes_by_key_prefix(
    tree_resp: Any, prefix: str, root_node: dict[str, Any] | None = None
) -> list[dict[str, Any]]:
    nodes = tree_elements(tree_resp) if root_node is None else subtree_elements(tree_resp, root_node)
    return [
        n
        for n in nodes
        if isinstance(n.get("key"), str) and n["key"].startswith(prefix)
    ]


def read_config_bool(config_path: Path, field: str, default: bool) -> bool:
    if not config_path.is_file():
        return default
    raw = config_path.read_text(encoding="utf-8")
    m = re.search(rf"^\s*{re.escape(field)}\s*=\s*(true|false)\b", raw, re.MULTILINE)
    if m:
        return m.group(1) == "true"
    return default


def node_center(node: dict[str, Any]) -> tuple[float, float] | None:
    rect = node.get("rect")
    if isinstance(rect, list) and len(rect) == 4:
        x, y, w, h = rect
        return (float(x) + float(w) / 2.0, float(y) + float(h) / 2.0)
    if isinstance(rect, dict):
        x = rect.get("x")
        y = rect.get("y")
        w = rect.get("w", rect.get("width"))
        h = rect.get("h", rect.get("height"))
        if None not in (x, y, w, h):
            return (float(x) + float(w) / 2.0, float(y) + float(h) / 2.0)
    return None


class InspectClient:
    """Newline-delimited JSON-RPC 2.0 client for `rune-inspect` v2 over stdin/stdout."""

    def __init__(self, cmd: list[str], env: dict[str, str], stderr_path: Path) -> None:
        self.cmd = cmd
        self.stderr_path = stderr_path
        self._stderr_file = stderr_path.open("w", encoding="utf-8")
        self.proc = subprocess.Popen(
            cmd,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            bufsize=1,
            env=env,
        )
        self._next_id = 1
        self._lock = threading.Lock()
        self._stderr_thread = threading.Thread(target=self._drain_stderr, daemon=True)
        self._stderr_thread.start()
        self.last_tree: dict[str, Any] | None = None

    def _drain_stderr(self) -> None:
        assert self.proc.stderr is not None
        for line in self.proc.stderr:
            self._stderr_file.write(line)
            self._stderr_file.flush()

    def call(self, method: str, params: dict[str, Any] | None = None, timeout: float = 30.0) -> dict[str, Any]:
        with self._lock:
            req_id = self._next_id
            self._next_id += 1
            payload: dict[str, Any] = {"jsonrpc": "2.0", "id": req_id, "method": method}
            if params is not None:
                payload["params"] = params
            line = json.dumps(payload, separators=(",", ":"))
            if self.proc.poll() is not None:
                raise RpcError(f"santhra-desktop exited early with code {self.proc.returncode} before {method}")
            assert self.proc.stdin is not None and self.proc.stdout is not None
            self.proc.stdin.write(line + "\n")
            self.proc.stdin.flush()

            deadline = time.monotonic() + timeout
            while True:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    raise RpcError(f"Timed out waiting for JSON-RPC response to {method} (id={req_id})")
                ready, _, _ = select.select([self.proc.stdout], [], [], remaining)
                if not ready:
                    raise RpcError(f"Timed out waiting for JSON-RPC response to {method} (id={req_id})")
                resp_line = self.proc.stdout.readline()
                if not resp_line:
                    rc = self.proc.poll()
                    raise RpcError(f"EOF from santhra-desktop during {method} (exit code {rc})")
                resp_line = resp_line.strip()
                if not resp_line:
                    continue
                try:
                    msg = json.loads(resp_line)
                except json.JSONDecodeError:
                    continue
                if msg.get("id") != req_id:
                    continue
                if "error" in msg and msg["error"] is not None:
                    raise RpcError(f"{method} failed: {json.dumps(msg['error'])}")
                result = msg.get("result")
                return result if isinstance(result, dict) else {"value": result}

    def hello(self) -> dict[str, Any]:
        return self.call("hello")

    def windows(self) -> dict[str, Any]:
        return self.call("windows")

    def find(self, window: str = "main", **kwargs: Any) -> dict[str, Any]:
        params = {"window": window, **kwargs}
        return self.call("find", params)

    def tree(self, window: str = "main") -> dict[str, Any]:
        res = self.call("tree", {"window": window})
        self.last_tree = res
        return res

    def tap_key(self, key: str, window: str = "main") -> dict[str, Any]:
        return self.call("input", {"window": window, "type": "tap", "key": key})

    def tap_xy(self, x: float, y: float, window: str = "main") -> dict[str, Any]:
        return self.call("input", {"window": window, "type": "tap", "x": round(x, 1), "y": round(y, 1)})

    def key(self, name: str, window: str = "main") -> dict[str, Any]:
        return self.call("input", {"window": window, "type": "key", "name": name})

    def type_text(self, text: str, window: str = "main") -> dict[str, Any]:
        return self.call("input", {"window": window, "type": "type", "text": text})

    def wheel(
        self, x: float, y: float, dx: float = 0.0, dy: float = -240.0, window: str = "main"
    ) -> dict[str, Any]:
        return self.call(
            "input",
            {"window": window, "type": "wheel", "x": round(x, 1), "y": round(y, 1), "dx": dx, "dy": dy},
        )

    def wait(self, window: str = "main", timeout: float = 10.0, **kwargs: Any) -> dict[str, Any]:
        params = {"window": window, "timeout": float(timeout), **kwargs}
        return self.call("wait", params, timeout=max(timeout + 10.0, 20.0))

    def snap(self, path: Path, window: str = "main") -> dict[str, Any]:
        resolved = path.resolve()
        resolved.parent.mkdir(parents=True, exist_ok=True)
        # rune-inspect `snap` refuses to overwrite existing files.
        resolved.unlink(missing_ok=True)
        return self.call("snap", {"window": window, "path": str(resolved)}, timeout=30.0)

    def a11y_audit(self, window: str = "main") -> dict[str, Any]:
        return self.call("a11y.audit", {"window": window}, timeout=20.0)

    def quit(self, timeout: float = 15.0) -> int:
        try:
            self.call("quit", {"confirm": True}, timeout=timeout)
        except RpcError as exc:
            warn(f"quit RPC returned error (checking process exit): {exc}")
        try:
            return self.proc.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            warn("santhra-desktop did not exit after quit; terminating")
            self.proc.terminate()
            try:
                return self.proc.wait(timeout=5.0)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                return self.proc.wait(timeout=5.0)

    def close(self) -> None:
        if self.proc.poll() is None:
            try:
                self.proc.terminate()
                self.proc.wait(timeout=5.0)
            except Exception:
                self.proc.kill()
        for pipe in (self.proc.stdin, self.proc.stdout, self.proc.stderr):
            if pipe is not None:
                try:
                    pipe.close()
                except Exception:
                    pass
        self._stderr_thread.join(timeout=1.0)
        self._stderr_file.close()


def resolve_translate_bin(explicit: str | None, repo_root: Path) -> Path:
    candidates: list[Path] = []
    if explicit:
        candidates.append(Path(explicit))
    env_bin = os.environ.get("SANTHRA_TRANSLATE_BIN")
    if env_bin:
        candidates.append(Path(env_bin))
    candidates.extend(
        [
            repo_root / "target" / "release" / "santhra-translate",
            repo_root / "target" / "debug" / "santhra-translate",
        ]
    )
    for cand in candidates:
        if cand.is_file() and os.access(cand, os.X_OK):
            return cand.resolve()
    searched = ", ".join(str(c) for c in candidates)
    raise FileNotFoundError(f"santhra-translate binary not found (checked: {searched})")


def create_virtual_sink() -> str:
    res = subprocess.run(
        [
            "pactl",
            "load-module",
            "module-null-sink",
            f"sink_name={SINK_NAME}",
            f"sink_properties=device.description={SINK_DESCRIPTION}",
        ],
        check=True,
        capture_output=True,
        text=True,
    )
    module_id = res.stdout.strip()
    if not module_id.isdigit():
        raise RuntimeError(f"Unexpected pactl load-module output: {res.stdout!r}")
    # Wait briefly for PipeWire to publish the node.
    deadline = time.monotonic() + 5.0
    while time.monotonic() < deadline:
        sinks = subprocess.run(
            ["pactl", "list", "short", "sinks"],
            check=True,
            capture_output=True,
            text=True,
        ).stdout
        if SINK_NAME in sinks:
            return module_id
        time.sleep(0.1)
    raise RuntimeError(f"Virtual sink {SINK_NAME} did not appear in pactl list short sinks")


def unload_virtual_sink(module_id: str) -> None:
    res = subprocess.run(
        ["pactl", "unload-module", module_id],
        capture_output=True,
        text=True,
    )
    if res.returncode != 0:
        warn(f"pactl unload-module {module_id} exited {res.returncode}: {res.stderr.strip()}")


def generate_speech_wav(dest: Path, silence_secs: float = 1.5) -> Path:
    raw = dest.with_name(dest.stem + "-raw.wav")
    subprocess.run(
        ["espeak-ng", "-v", "en-us", "-s", "130", "-w", str(raw), SPEECH_TEXT],
        check=True,
        capture_output=True,
        text=True,
    )
    with wave.open(str(raw), "rb") as reader:
        params = reader.getparams()
        frames = reader.readframes(params.nframes)
    silence_frames = int(params.framerate * silence_secs) * params.nchannels * params.sampwidth
    with wave.open(str(dest), "wb") as writer:
        writer.setparams(params)
        writer.writeframes(frames)
        writer.writeframes(b"\x00" * silence_frames)
    return dest


def tap_existing(client: InspectClient, keys: list[str], timeout: float = 5.0) -> str:
    last_err: Exception | None = None
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        for key in keys:
            try:
                res = client.find(key=key)
                if res.get("matched"):
                    client.tap_key(key)
                    return key
            except RpcError as exc:
                last_err = exc
        time.sleep(0.15)
    raise RuntimeError(f"None of keys {keys} matched within {timeout}s (last error: {last_err})")


def tap_key_scrolling(client: InspectClient, key: str, max_scrolls: int = 6) -> None:
    """Tap `key`, scrolling the main pane with wheel events if it lies below/above the fold."""
    for attempt in range(max_scrolls + 1):
        try:
            client.tap_key(key)
            return
        except RpcError as exc:
            msg = str(exc)
            if "lies outside what is drawn" not in msg or attempt == max_scrolls:
                raise
            # Scroll down inside the main settings pane (right side at 1280x800).
            client.wheel(900.0, 500.0, dx=0.0, dy=-220.0)
            time.sleep(0.2)


def ensure_toggle_state(
    client: InspectClient,
    config_path: Path,
    toggle_key: str,
    config_field: str,
    default_value: bool,
    desired: bool,
) -> None:
    current = read_config_bool(config_path, config_field, default_value)
    if current == desired:
        return
    tap_key_scrolling(client, toggle_key)
    deadline = time.monotonic() + 5.0
    while time.monotonic() < deadline:
        if read_config_bool(config_path, config_field, default_value) == desired:
            return
        time.sleep(0.1)
    raise RuntimeError(f"Toggle {toggle_key!r} did not persist {config_field}={desired} to {config_path}")


def open_combobox_and_choose(
    client: InspectClient,
    combo_key: str,
    option_ids: list[str],
    target_labels: list[str],
    timeout: float = 6.0,
) -> str:
    """Open a rune-kit Combobox and tap an option by exact key or option label."""
    trigger_key = None
    for cand in (f"{combo_key}-value-trigger", f"{combo_key}-trigger", combo_key):
        res = client.find(key=cand)
        if res.get("matched"):
            trigger_key = cand
            break
    if trigger_key is None:
        raise RuntimeError(f"Combobox trigger not found for {combo_key!r}")

    client.tap_key(trigger_key)
    time.sleep(0.25)

    # Filter the searchable combobox popup so off-screen options scroll into view.
    if target_labels:
        client.type_text(target_labels[0])
        time.sleep(0.25)

    option_keys = [f"{combo_key}-option-{oid}" for oid in option_ids]
    wanted_lower = [lbl.lower() for lbl in target_labels]
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        tree = client.tree()
        elements = tree_elements(tree)

        # Prefer exact rune-kit option keys first.
        for okey in option_keys:
            node = next((el for el in elements if el.get("key") == okey), None)
            if node is not None:
                try:
                    client.tap_key(okey)
                    time.sleep(0.3)
                    return str(node.get("label") or node.get("text") or okey)
                except RpcError:
                    # Try focusing the search box explicitly and retrying once.
                    pass

        # Fallback: match option role by label/text.
        for node in elements:
            if str(node.get("role", "")).lower() != "option":
                continue
            strings = _node_strings(node)
            for text in strings:
                tl = text.strip().lower()
                if any(want == tl or (len(want) >= 4 and want in tl) for want in wanted_lower):
                    nkey = node.get("key")
                    if isinstance(nkey, str) and nkey:
                        client.tap_key(nkey)
                        time.sleep(0.3)
                        return text
                    center = node_center(node)
                    if center is not None:
                        client.tap_xy(center[0], center[1])
                        time.sleep(0.3)
                        return text
        time.sleep(0.2)

    client.key("Escape")
    raise RuntimeError(
        f"Could not find option ids={option_ids!r} labels={target_labels!r} in combobox {combo_key!r}"
    )


def tap_segment(client: InspectClient, switch_key: str, segment_label: str) -> None:
    tree = client.tree()
    switch_node = find_node_by_key(tree, switch_key)
    if switch_node is None:
        raise RuntimeError(f"SegmentedControl {switch_key!r} not found")
    target = segment_label.lower()
    for node in subtree_elements(tree, switch_node):
        if node is switch_node:
            continue
        texts = [t.strip().lower() for t in _node_strings(node)]
        if target in texts:
            nkey = node.get("key")
            if isinstance(nkey, str) and nkey:
                try:
                    client.tap_key(nkey)
                    time.sleep(0.25)
                    return
                except RpcError:
                    pass
            center = node_center(node)
            if center is not None:
                client.tap_xy(center[0], center[1])
                time.sleep(0.25)
                return
    raise RuntimeError(f"Segment {segment_label!r} not found inside {switch_key!r}")


def wait_for_caption_and_translation(
    client: InspectClient,
    timeout: float,
) -> tuple[str, str, dict[str, Any]]:
    """Wait for `cap-1` to appear and contain both English ASR and Indonesian translation."""
    deadline = time.monotonic() + timeout
    last_src = ""
    last_tr = ""
    while time.monotonic() < deadline:
        tree = client.tree()
        banner = find_node_by_key(tree, "translation-unavailable-banner")
        if banner is not None:
            raise RuntimeError(
                f"translation-unavailable-banner appeared: {joined_text(tree, banner)}"
            )

        cap1 = find_node_by_key(tree, "cap-1")
        if cap1 is not None:
            src_nodes = find_nodes_by_key_prefix(tree, "cap-text-", cap1)
            tr_nodes = find_nodes_by_key_prefix(tree, "cap-tr-", cap1)
            last_src = " ".join(joined_text(tree, n).strip() for n in src_nodes).strip()
            last_tr = " ".join(joined_text(tree, n).strip() for n in tr_nodes).strip()
            if last_src and last_tr and last_tr not in {
                "Translating…",
                "Translating...",
                "Menerjemahkan…",
                "Menerjemahkan...",
            }:
                return last_src, last_tr, tree
        time.sleep(0.4)

    raise RuntimeError(
        f"Timed out after {timeout:.1f}s waiting for cap-1 source+translation "
        f"(last_src={last_src!r}, last_tr={last_tr!r})"
    )


def verify_sqlite(db_path: Path) -> dict[str, Any]:
    if not db_path.is_file():
        raise RuntimeError(f"SQLite database not found at {db_path}")
    conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        cur = conn.cursor()
        sessions = cur.execute("SELECT id, target_language FROM sessions ORDER BY id ASC").fetchall()
        session_count = len(sessions)
        session_targets = [r[1] for r in sessions]
        rows = cur.execute(
            "SELECT session_id, source_text, translated_text, source_language, target_language "
            "FROM transcript_segments ORDER BY id ASC"
        ).fetchall()
        both_non_empty = [
            {
                "session_id": r[0],
                "source_text": r[1],
                "translated_text": r[2],
                "source_language": r[3],
                "target_language": r[4],
            }
            for r in rows
            if isinstance(r[1], str)
            and r[1].strip()
            and isinstance(r[2], str)
            and r[2].strip()
        ]
        if session_count < 1:
            raise RuntimeError(f"Expected >= 1 session in {db_path}, found {session_count}")
        if "id" not in session_targets:
            raise RuntimeError(
                f"Expected session target_language='id' in {db_path}, found {session_targets!r}"
            )
        if not both_non_empty:
            raise RuntimeError(
                f"Expected >= 1 segment with non-empty source_text and translated_text in {db_path}; "
                f"found {len(rows)} total segments: {rows!r}"
            )
        return {
            "db_path": str(db_path),
            "session_count": session_count,
            "segment_count": len(rows),
            "translated_segment_count": len(both_non_empty),
            "segments": both_non_empty,
        }
    finally:
        conn.close()


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="Real-binary headless E2E test for santhra-desktop.")
    parser.add_argument("--bin", dest="binary", default="./target/debug/santhra-desktop", help="Path to santhra-desktop binary")
    parser.add_argument("--build", action="store_true", help="Build santhra-desktop --features headless-tooling first")
    parser.add_argument("--models-dir", default=str(Path.home() / ".local" / "share" / "santhra" / "models"), help="Models directory")
    parser.add_argument("--translate-bin", default=None, help="Path to santhra-translate sidecar binary")
    parser.add_argument("--wav", default=None, help="Optional input WAV file (default: generated via espeak-ng)")
    parser.add_argument("--artifacts-dir", default="/tmp/opencode/desktop-e2e", help="Directory for PNG screenshots and logs")
    parser.add_argument("--timeout", type=float, default=15.0, help="Timeout (seconds) for ASR/translation waits")
    parser.add_argument("--strict-a11y", action="store_true", help="Fail if a11y.audit reports any issues")
    return parser.parse_args()


def main() -> int:
    args = parse_args()
    repo_root = Path(__file__).resolve().parent.parent
    artifacts_dir = Path(args.artifacts_dir).resolve()
    artifacts_dir.mkdir(parents=True, exist_ok=True)

    summary: dict[str, Any] = {
        "started_at": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
        "screenshots": [],
        "steps": [],
    }

    if args.build:
        step("Building santhra-desktop (--features headless-tooling)")
        subprocess.run(
            ["cargo", "build", "-p", "santhra-desktop", "--features", "headless-tooling"],
            cwd=repo_root,
            check=True,
        )
        ok("Build succeeded")

    binary_path = Path(args.binary)
    if not binary_path.is_absolute():
        binary_path = (repo_root / binary_path).resolve()
    if not binary_path.is_file():
        raise FileNotFoundError(f"santhra-desktop binary not found: {binary_path}")

    models_dir = Path(args.models_dir).expanduser().resolve()
    step("Pre-checking required tools, models, and sidecar binary")
    for tool in ("pactl", "paplay"):
        if shutil.which(tool) is None:
            raise FileNotFoundError(f"Required tool not found on PATH: {tool}")
    if args.wav is None and shutil.which("espeak-ng") is None:
        raise FileNotFoundError("espeak-ng not found on PATH (pass --wav to supply audio)")

    for model_id in REQUIRED_MODELS:
        if not (models_dir / model_id).is_dir():
            raise FileNotFoundError(f"Required model missing: {models_dir / model_id}")

    translate_bin = resolve_translate_bin(args.translate_bin, repo_root)
    ok(f"binary={binary_path}")
    ok(f"models_dir={models_dir} ({', '.join(REQUIRED_MODELS)})")
    ok(f"translate_bin={translate_bin}")

    tmp_dir_obj = tempfile.TemporaryDirectory(prefix="santhra-desktop-e2e-")
    tmp_dir = Path(tmp_dir_obj.name)
    config_dir = tmp_dir / "config" / "santhra"
    data_dir = tmp_dir / "data"
    config_dir.mkdir(parents=True, exist_ok=True)
    data_dir.mkdir(parents=True, exist_ok=True)

    config_path = config_dir / "config.toml"
    # Pre-seed only UI language so labels are deterministic; audio source,
    # live translation, languages, and display mode are driven through the UI.
    config_path.write_text('ui_language = "en"\n', encoding="utf-8")

    if args.wav:
        wav_path = Path(args.wav).expanduser().resolve()
        if not wav_path.is_file():
            raise FileNotFoundError(f"Input WAV not found: {wav_path}")
    else:
        wav_path = generate_speech_wav(tmp_dir / "speech.wav", silence_secs=1.5)
    ok(f"speech_wav={wav_path}")

    module_id: str | None = None
    client: InspectClient | None = None
    screenshots: list[str] = []

    def snap(filename: str) -> Path:
        assert client is not None
        out = artifacts_dir / filename
        client.snap(out)
        screenshots.append(str(out))
        ok(f"saved screenshot {out}")
        return out

    try:
        step(f"Creating isolated PipeWire null sink ({SINK_NAME})")
        module_id = create_virtual_sink()
        ok(f"loaded module-null-sink id={module_id}")

        env = os.environ.copy()
        env["XDG_CONFIG_HOME"] = str(tmp_dir / "config")
        env["XDG_DATA_HOME"] = str(data_dir)
        env["SANTHRA_MODELS_DIR"] = str(models_dir)
        env["SANTHRA_TRANSLATE_BIN"] = str(translate_bin)

        cmd = [
            str(binary_path),
            "--inspect-socket",
            "stdin",
            "--realtime",
            "--size",
            DEFAULT_WINDOW_SIZE,
        ]
        stderr_path = artifacts_dir / "desktop.stderr.log"

        step("Step 1: Launch santhra-desktop and handshake via rune-inspect v2")
        client = InspectClient(cmd, env, stderr_path)
        hello = client.hello()
        assert hello.get("protocol") == "rune-inspect", f"Unexpected hello: {hello}"
        assert hello.get("version") == 2, f"Unexpected version: {hello}"
        wins = client.windows()
        win_keys = [w.get("key") for w in wins.get("windows", []) if isinstance(w, dict)]
        assert "main" in win_keys, f"main window not found in {wins}"
        ok(f"hello v{hello['version']} protocol={hello['protocol']} windows={win_keys}")
        summary["steps"].append("hello_and_windows")

        step("Step 2: Navigate to Recognition")
        client.tap_key("nav-recognition")
        client.wait(key="live-translation-card", timeout=10.0)
        client.wait(key="toggle-enable-translation", timeout=10.0)
        ok("Recognition view loaded (live-translation-card visible)")
        summary["steps"].append("nav_recognition")

        step("Step 2b: Select virtual sink in Audio Source combobox")
        chosen_source = open_combobox_and_choose(
            client,
            "source",
            [SINK_NAME],
            [SINK_DESCRIPTION, SINK_NAME, "Santhra E2E Sink"],
        )
        ok(f"Selected audio source option: {chosen_source!r}")
        summary["steps"].append("select_audio_source")

        step("Step 3: Enable Live translation")
        ensure_toggle_state(
            client,
            config_path,
            "toggle-enable-translation",
            "translation_enabled",
            False,
            True,
        )
        client.wait(key="target-language-value-trigger", timeout=10.0)
        tree = client.tree()
        card_node = find_node_by_key(tree, "live-translation-card")
        card_text = joined_text(tree, card_node) if card_node is not None else ""
        if "experimental" in card_text.lower():
            raise AssertionError(f"Expected no 'Experimental' label on live-translation-card, got {card_text!r}")
        ok("Enabled live translation in 1 switch (no Experimental label)")
        summary["steps"].append("enable_live_translation")

        step("Step 4: Verify JA → EN → ID pivot UI note")
        chosen_ja = open_combobox_and_choose(client, "language", ["japanese"], ["Japanese"])
        chosen_id = open_combobox_and_choose(client, "target-language", ["id"], ["Indonesian"])
        client.wait(key="translation-pivot-note", timeout=10.0)
        tree = client.tree()
        pivot_node = find_node_by_key(tree, "translation-pivot-note")
        pivot_text = joined_text(tree, pivot_node) if pivot_node is not None else ""
        if "JA → EN → ID" not in pivot_text:
            raise AssertionError(f"Expected 'JA → EN → ID' in translation-pivot-note, got {pivot_text!r}")
        ok(f"Pivot note verified (language={chosen_ja!r}, target={chosen_id!r}): {pivot_text}")
        client.wheel(900.0, 500.0, dx=0.0, dy=-260.0)
        time.sleep(0.25)
        snap("01-recognition-pivot-note.png")
        client.wheel(900.0, 500.0, dx=0.0, dy=260.0)
        time.sleep(0.25)
        summary["steps"].append("verify_pivot_note")

        step("Step 5: Configure English → Indonesian live translation")
        chosen_en = open_combobox_and_choose(client, "language", ["english"], ["English"])
        # Because Step 4 switched to a multilingual model for Japanese, explicitly
        # switch back to zipformer-en-20m and click Activate if needed.
        tree = client.tree()
        model_node = find_node_by_key(tree, "model-value-trigger")
        if model_node is None or "zipformer" not in joined_text(tree, model_node).lower():
            chosen_model = open_combobox_and_choose(
                client, "model", ["zipformer-en-20m"], ["Zipformer"]
            )
            # Model combobox sets `pending_model`; press "Activate" to apply it.
            time.sleep(0.2)
            act_tree = client.tree()
            act_btn = next(
                (
                    el
                    for el in tree_elements(act_tree)
                    if str(el.get("role", "")).lower() == "button"
                    and (el.get("label") or "").strip().lower() == "activate"
                ),
                None,
            )
            if act_btn is not None:
                center = node_center(act_btn)
                if center is not None:
                    client.tap_xy(center[0], center[1])
                    time.sleep(0.3)
            ok(f"Switched and activated recognition model: {chosen_model!r}")
        # Confirm target-language stays Indonesian; re-select only if needed.
        tree = client.tree()
        tgt_node = find_node_by_key(tree, "target-language-value-trigger") or find_node_by_key(
            tree, "target-language"
        )
        if tgt_node is None or "indonesian" not in joined_text(tree, tgt_node).lower():
            chosen_id = open_combobox_and_choose(client, "target-language", ["id"], ["Indonesian"])
        ensure_toggle_state(
            client,
            config_path,
            "toggle-enable-translation",
            "translation_enabled",
            False,
            True,
        )
        ensure_toggle_state(
            client,
            config_path,
            "toggle-partial-translation",
            "partial_translation_enabled",
            True,
            True,
        )
        ok(f"Configured {chosen_en} → {chosen_id} with translation + partial translation enabled")
        snap("02-recognition-en-id-ready.png")
        summary["steps"].append("configure_en_id")

        step("Step 6: Navigate to Captions and switch mode to Both")
        client.tap_key("nav-captions")
        client.wait(key="transport-start", timeout=10.0)
        client.wait(key="caption-mode-switch", timeout=10.0)
        tap_segment(client, "caption-mode-switch", "Both")
        ok("Captions view ready (transport-start visible, caption mode set to Both)")
        summary["steps"].append("nav_captions")

        step("Step 7: Start live listening on santhra_e2e_sink")
        client.tap_key("transport-start")
        client.wait(key="transport-stop", timeout=15.0)
        tree = client.tree()
        banner = find_node_by_key(tree, "translation-unavailable-banner")
        if banner is not None:
            raise RuntimeError(
                f"translation-unavailable-banner appeared on start: {joined_text(tree, banner)}"
            )
        ok("Live session running (transport-stop visible, no translation error banner)")
        summary["steps"].append("start_listening")

        # Give PipeWire capture stream + sidecar a moment to finish linking.
        time.sleep(1.5)

        step("Step 8: Play synthetic speech WAV into santhra_e2e_sink (silent)")
        subprocess.run(
            ["paplay", f"--device={SINK_NAME}", str(wav_path)],
            check=True,
            capture_output=True,
            text=True,
        )
        ok("Audio playback completed")
        summary["steps"].append("play_speech_wav")

        step("Step 9: Wait for cap-1 English ASR + Indonesian translation")
        client.wait(key="cap-1", timeout=args.timeout)
        cap_src, cap_tr, _ = wait_for_caption_and_translation(client, timeout=args.timeout)
        ok(f"cap-1 source: {cap_src!r}")
        ok(f"cap-1 translated: {cap_tr!r}")
        summary["captured_source"] = cap_src
        summary["captured_translation"] = cap_tr
        summary["steps"].append("capture_and_translate")

        step("Step 10: Switch caption display modes (Original / Translated / Both)")
        tap_segment(client, "caption-mode-switch", "Original")
        snap("03-captions-original.png")

        tap_segment(client, "caption-mode-switch", "Translated")
        time.sleep(0.25)
        tr_tree = client.tree()
        cap1_tr_mode = find_node_by_key(tr_tree, "cap-1")
        tr_mode_text = joined_text(tr_tree, cap1_tr_mode) if cap1_tr_mode is not None else joined_text(tr_tree)
        if cap_tr.lower() not in tr_mode_text.lower():
            raise AssertionError(
                f"Expected Indonesian translation {cap_tr!r} in Translated mode, got {tr_mode_text!r}"
            )
        ok("Translated mode displays Indonesian translation")
        snap("04-captions-translated.png")

        tap_segment(client, "caption-mode-switch", "Both")
        snap("05-captions-both.png")
        summary["steps"].append("caption_mode_switch")

        step("Step 11: Stop listening cleanly")
        client.tap_key("transport-stop")
        client.wait(key="transport-start", timeout=10.0)
        ok("Session stopped cleanly (transport-start visible)")
        summary["steps"].append("stop_listening")

        step("Step 12: Navigate to History and open recorded session")
        client.tap_key("nav-history")
        client.wait(key="session-1", timeout=10.0)
        session_key = "session-1"
        client.tap_key(session_key)
        client.wait(key="history-transcript", timeout=10.0)
        time.sleep(0.35)
        hist_tree = client.tree()
        hist_node = find_node_by_key(hist_tree, "history-segments") or find_node_by_key(
            hist_tree, "history-transcript"
        )
        hist_text = joined_text(hist_tree, hist_node) if hist_node is not None else ""
        if not hist_text.strip():
            raise AssertionError("history-transcript / history-segments rendered empty text")
        if cap_src.lower() not in hist_text.lower():
            raise AssertionError(
                f"Expected source text {cap_src!r} in history view, got {hist_text[:400]!r}"
            )
        if cap_tr.lower() not in hist_text.lower():
            raise AssertionError(
                f"Expected translated text {cap_tr!r} in history view ({session_key}), "
                f"got {hist_text[:400]!r}"
            )
        ok(f"History view opened {session_key} with both source and translated text")
        snap("06-history-session.png")
        summary["history_shows_translation"] = True
        summary["steps"].append("history_verify")

        step("Step 13: Run a11y.audit on main window")
        audit = client.a11y_audit("main")
        (artifacts_dir / "a11y-audit.json").write_text(
            json.dumps(audit, indent=2), encoding="utf-8"
        )
        issues = audit.get("issues", [])
        rule_counts = collections.Counter(
            item.get("rule", "unknown") for item in issues if isinstance(item, dict)
        )
        count = audit.get("count", len(issues))
        summary["a11y_count"] = count
        summary["a11y_rules"] = dict(rule_counts)
        if count == 0:
            ok("a11y.audit: 0 issues")
        else:
            breakdown = ", ".join(f"{k}={v}" for k, v in sorted(rule_counts.items()))
            msg = f"a11y.audit: {count} issue(s) ({breakdown}); saved a11y-audit.json"
            if args.strict_a11y:
                raise AssertionError(msg)
            warn(msg)
        summary["steps"].append("a11y_audit")

        step("Step 14: Quit app cleanly and verify isolated SQLite database")
        rc = client.quit(timeout=15.0)
        client.close()
        client = None
        if rc != 0:
            raise AssertionError(f"santhra-desktop exited with non-zero code {rc}")
        ok(f"santhra-desktop exited cleanly (code {rc})")

        db_path = data_dir / "santhra" / "santhra.db"
        db_report = verify_sqlite(db_path)
        summary["sqlite"] = db_report
        ok(
            f"SQLite verified ({db_path.name}): sessions={db_report['session_count']}, "
            f"segments={db_report['segment_count']}, "
            f"with_translation={db_report['translated_segment_count']}"
        )
        for seg in db_report["segments"]:
            print(f"    source:     {seg['source_text']}", flush=True)
            print(f"    translated: {seg['translated_text']}", flush=True)
        summary["steps"].append("quit_and_sqlite_verify")

        summary["screenshots"] = screenshots
        summary["result"] = "PASS"
        (artifacts_dir / "run-summary.json").write_text(
            json.dumps(summary, indent=2), encoding="utf-8"
        )
        print("\nALL E2E CHECKS PASSED.", flush=True)
        return 0

    except Exception as exc:
        summary["result"] = "FAIL"
        summary["error"] = str(exc)
        summary["screenshots"] = screenshots
        if client is not None and client.last_tree is not None:
            (artifacts_dir / "last-tree.json").write_text(
                json.dumps(client.last_tree, indent=2), encoding="utf-8"
            )
        (artifacts_dir / "run-summary.json").write_text(
            json.dumps(summary, indent=2), encoding="utf-8"
        )
        print(f"\n[FAIL] {exc}", file=sys.stderr, flush=True)
        return 1

    finally:
        if client is not None:
            client.close()
        if module_id is not None:
            unload_virtual_sink(module_id)
        tmp_dir_obj.cleanup()


if __name__ == "__main__":
    raise SystemExit(main())
