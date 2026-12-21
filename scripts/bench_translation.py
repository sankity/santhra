#!/usr/bin/env python3
"""Offline, reproducible translation benchmark harness for Santhra.

Spawns `santhra-translate` over its JSONL stdin/stdout protocol, replicates
`SidecarProvider` preprocessing/chunking/postprocessing, and records quality
(corpus BLEU-4, chrF), latency/queue/throughput, and CPU/memory metrics.
"""
from __future__ import annotations

import argparse
import importlib.util
import json
import math
import os
import platform
import re
import socket
import statistics
import subprocess
import sys
import threading
import time
from collections import Counter, defaultdict, deque
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

import psutil

DEFAULT_MODELS = {
    "en-id": ("opus-mt-en-id-ct2-int8", "en", "id"),
    "id-en": ("opus-mt-id-en-ct2-int8", "id", "en"),
}

_DEDUP_PUNCT = frozenset(",;!?:")
_SENTENCE_SPLIT_RE = re.compile(r"(?<=[.!?])\s+")
_LABEL_SAFE_RE = re.compile(r"[^A-Za-z0-9._-]+")
_HAS_SACREBLEU = importlib.util.find_spec("sacrebleu") is not None

SEGMENTER_CHUNK_WORDS = 28
TRANSLATION_QUEUE_CAPACITY = 16
MAX_DEFERRED_FINALS = 32
PARTIAL_MAX_WORDS = 20
_OPENING_WRAP = "\"'\u201c\u2018("
_CLOSING_WRAP = "\"'\u201d\u2019)"
_CLAUSE_TRIM_END = ",.;:!?\u2014\u2013\"'\u201d\u2019)"
_CLAUSE_PUNCT = frozenset(",;:\u2014\u2013")
_ASCII_LOWER = str.maketrans("ABCDEFGHIJKLMNOPQRSTUVWXYZ", "abcdefghijklmnopqrstuvwxyz")
_ABBREVIATIONS = frozenset(
    {
        "dr.",
        "mr.",
        "mrs.",
        "ms.",
        "prof.",
        "sr.",
        "jr.",
        "st.",
        "vs.",
        "etc.",
        "e.g.",
        "i.e.",
        "no.",
        "rp.",
        "a.m.",
        "p.m.",
    }
)
_CONJUNCTIONS = frozenset(
    {
        "and",
        "but",
        "or",
        "so",
        "because",
        "although",
        "though",
        "while",
        "when",
        "where",
        "if",
        "unless",
        "otherwise",
        "however",
        "then",
        "that",
        "which",
        "dan",
        "tetapi",
        "tapi",
        "atau",
        "karena",
        "soalnya",
        "meskipun",
        "walaupun",
        "ketika",
        "saat",
        "sementara",
        "kalau",
        "jika",
        "sehingga",
        "lalu",
        "kemudian",
    }
)


# --- Production parity helpers (crates/santhra-runtime/src/translation.rs, segmenter.rs) ---


def normalize_source_for_mt(text: str) -> str:
    """Lowercase text when at least 60% of alphabetic characters are uppercase."""
    letters = [ch for ch in text if ch.isalpha()]
    if letters and sum(ch.isupper() for ch in letters) * 10 >= len(letters) * 6:
        return text.lower()
    return text


def normalize_source_for_mt_v2(text: str) -> str:
    """Lowercase all-caps multi-word text while preserving short acronyms (segmenter.rs)."""
    word_count = len(text.split())
    letters = 0
    uppercase = 0
    for ch in text:
        if ch.isalpha():
            letters += 1
            if ch.isupper():
                uppercase += 1
    if word_count >= 2 and letters >= 8 and uppercase * 10 >= letters * 6:
        return text.lower()
    return text


def _starts_sentence(word: str) -> bool:
    trimmed = word.lstrip(_OPENING_WRAP)
    return bool(trimmed) and trimmed[0].isupper()


def _is_sentence_boundary(word: str, next_word: str) -> bool:
    stripped = word.rstrip(_CLOSING_WRAP)
    if not stripped:
        return False
    last = stripped[-1]
    if last in ("?", "!"):
        return True
    if last == "\u2026":
        return _starts_sentence(next_word)
    if last == ".":
        if stripped.endswith(".."):
            return _starts_sentence(next_word)
        core = stripped.lstrip(_OPENING_WRAP).translate(_ASCII_LOWER)
        return core not in _ABBREVIATIONS
    return False


def _ends_with_clause_punct(word: str) -> bool:
    stripped = word.rstrip(_CLOSING_WRAP)
    return bool(stripped) and stripped[-1] in _CLAUSE_PUNCT


def _is_conjunction(word: str) -> bool:
    core = word.lstrip(_OPENING_WRAP).rstrip(_CLAUSE_TRIM_END).translate(_ASCII_LOWER)
    return core in _CONJUNCTIONS


def _best_split(lo: int, hi: int, target: int, predicate: Any) -> int | None:
    if lo > hi:
        return None
    candidates = [i for i in range(lo, hi + 1) if predicate(i)]
    if not candidates:
        return None
    return min(candidates, key=lambda i: (abs(i - target), -i))


def _choose_split(words: list[str], max_words: int) -> int:
    length = len(words)
    n_chunks = (length + max_words - 1) // max_words
    balanced = (length + n_chunks - 1) // n_chunks
    min_side = max(1, min(5, max_words // 2))
    min_for_count = max(0, length - (n_chunks - 1) * max_words)
    hi = min(max_words, max(0, length - min_side))
    target = balanced if n_chunks == 2 else max((max_words * 3) // 4, balanced)

    punct_lo = max(max_words // 3, min_side, min_for_count)
    idx = _best_split(punct_lo, hi, target, lambda i: _ends_with_clause_punct(words[i - 1]))
    if idx is not None:
        return idx

    conj_lo = max(max_words // 2, min_side, min_for_count)
    idx = _best_split(conj_lo, hi, target, lambda i: _is_conjunction(words[i]))
    if idx is not None:
        return idx

    return balanced


def _split_long_sentence(words: list[str], max_words: int, out: list[str]) -> None:
    while len(words) > max_words:
        split_at = _choose_split(words, max_words)
        out.append(" ".join(words[:split_at]))
        words = words[split_at:]
    if words:
        out.append(" ".join(words))


def split_segmenter(text: str, max_words: int = SEGMENTER_CHUNK_WORDS) -> list[str]:
    """Split text on sentence and clause boundaries mirroring segmenter.rs."""
    trimmed = text.strip()
    if not trimmed:
        return []
    if max_words == 0:
        return [trimmed]
    if max_words < 0:
        raise ValueError("max_words must be non-negative")

    words = trimmed.split()
    out: list[str] = []
    start = 0
    for idx in range(len(words)):
        if idx + 1 < len(words) and _is_sentence_boundary(words[idx], words[idx + 1]):
            _split_long_sentence(words[start : idx + 1], max_words, out)
            start = idx + 1
    _split_long_sentence(words[start:], max_words, out)
    return out


def default_chunk_words(chunk_mode: str) -> int:
    return SEGMENTER_CHUNK_WORDS if chunk_mode == "segmenter" else 20


def split_for_translation(text: str, max_words: int = 20) -> list[str]:
    """Split text into chunks of at most `max_words` whitespace-delimited words."""
    if max_words <= 0:
        raise ValueError("max_words must be positive")
    words = text.split()
    if len(words) <= max_words:
        trimmed = text.strip()
        return [trimmed] if trimmed else []
    return [" ".join(words[i : i + max_words]) for i in range(0, len(words), max_words)]


def split_sentences(text: str) -> list[str]:
    trimmed = text.strip()
    if not trimmed:
        return []
    parts = [part.strip() for part in _SENTENCE_SPLIT_RE.split(trimmed) if part.strip()]
    return parts or [trimmed]


def prepare_chunks(text: str, chunk_mode: str, chunk_words: int | None = None) -> list[str]:
    """Apply source normalization and chunking according to `chunk_mode`."""
    resolved_words = default_chunk_words(chunk_mode) if chunk_words is None else chunk_words
    if chunk_mode == "segmenter":
        normalized = normalize_source_for_mt_v2(text)
        return split_segmenter(normalized, resolved_words)
    normalized = normalize_source_for_mt(text)
    if chunk_mode == "fixed20":
        return split_for_translation(normalized, resolved_words)
    if chunk_mode == "sentence":
        return split_sentences(normalized)
    if chunk_mode == "none":
        trimmed = normalized.strip()
        return [trimmed] if trimmed else []
    raise ValueError(f"unknown chunk_mode: {chunk_mode}")


def build_partial_prefixes(
    text: str, chunk_mode: str, max_words: int = PARTIAL_MAX_WORDS
) -> list[str]:
    """Build 2 progressive partial prefixes (~40% and ~75% of words, capped at max_words)."""
    normalized = (
        normalize_source_for_mt_v2(text)
        if chunk_mode == "segmenter"
        else normalize_source_for_mt(text)
    )
    words = normalized.split()
    if not words:
        return []
    p40 = max(1, min(max_words, round(len(words) * 0.40)))
    p75 = max(1, min(max_words, round(len(words) * 0.75)))
    return [" ".join(words[:p40]), " ".join(words[:p75])]


def normalize_translation(text: str) -> str:
    """Collapse whitespace and deduplicate repeated punctuation except '.'."""
    out: list[str] = []
    pending_space = False
    previous: str | None = None
    for ch in text:
        if ch.isspace():
            pending_space = bool(out)
            continue
        if previous == ch and ch in _DEDUP_PUNCT:
            continue
        if pending_space:
            out.append(" ")
            pending_space = False
        out.append(ch)
        previous = ch
    return "".join(out)


# --- Quality metrics (pure Python, optional sacrebleu) ---


def tokenize_13a(text: str) -> list[str]:
    """mteval-v13a / SacreBLEU-style tokenizer using stdlib regex."""
    s = text.strip()
    if not s:
        return []
    s = s.replace("<skipped>", "").replace("-\n", "").replace("\n", " ")
    s = re.sub(r"([\{-\~\[-\` -\&\(-\+\:-\@\/])", r" \1 ", s)
    s = re.sub(r"([^0-9])([\.,])", r"\1 \2 ", s)
    s = re.sub(r"([\.,])([^0-9])", r" \1 \2", s)
    s = re.sub(r"([0-9])(-)", r"\1 \2 ", s)
    return s.split()


def _ngrams(tokens: list[str] | str, n: int) -> Counter[Any]:
    if len(tokens) < n:
        return Counter()
    return Counter(tuple(tokens[i : i + n]) for i in range(len(tokens) - n + 1))


def corpus_bleu_pure(pairs: list[tuple[str, str]], max_order: int = 4) -> float:
    """Corpus BLEU-4 (0..100) with 13a tokenization, BP, and exp smoothing."""
    if not pairs:
        return 0.0
    clipped = [0] * max_order
    totals = [0] * max_order
    hyp_len = 0
    ref_len = 0
    for ref, hyp in pairs:
        ref_tok = tokenize_13a(ref)
        hyp_tok = tokenize_13a(hyp)
        ref_len += len(ref_tok)
        hyp_len += len(hyp_tok)
        for order in range(1, max_order + 1):
            hyp_ng = _ngrams(hyp_tok, order)
            if not hyp_ng:
                continue
            ref_ng = _ngrams(ref_tok, order)
            totals[order - 1] += sum(hyp_ng.values())
            clipped[order - 1] += sum(min(count, ref_ng[ng]) for ng, count in hyp_ng.items())
    if hyp_len == 0 or ref_len == 0:
        return 0.0
    precisions: list[float] = []
    smooth_mteval = 1.0
    for match, total in zip(clipped, totals):
        if total == 0:
            continue
        if match == 0:
            smooth_mteval *= 2.0
            precisions.append(1.0 / (smooth_mteval * total))
        else:
            precisions.append(match / total)
    if not precisions:
        return 0.0
    bp = 1.0 if hyp_len > ref_len else math.exp(1.0 - ref_len / hyp_len)
    score = bp * math.exp(sum(math.log(p) for p in precisions) / len(precisions))
    return round(100.0 * score, 4)


def corpus_chrf_pure(
    pairs: list[tuple[str, str]], char_order: int = 6, beta: float = 2.0
) -> float:
    """Corpus chrF (0..100) over character n-grams 1..6 with whitespace removed."""
    if not pairs:
        return 0.0
    matches = [0] * char_order
    hyp_totals = [0] * char_order
    ref_totals = [0] * char_order
    for ref, hyp in pairs:
        ref_c = "".join(ref.split())
        hyp_c = "".join(hyp.split())
        for order in range(1, char_order + 1):
            ref_ng = _ngrams(ref_c, order)
            hyp_ng = _ngrams(hyp_c, order)
            if not ref_ng and not hyp_ng:
                continue
            ref_totals[order - 1] += sum(ref_ng.values())
            hyp_totals[order - 1] += sum(hyp_ng.values())
            matches[order - 1] += sum(min(count, ref_ng[ng]) for ng, count in hyp_ng.items())
    precisions: list[float] = []
    recalls: list[float] = []
    for match, hyp_t, ref_t in zip(matches, hyp_totals, ref_totals):
        if ref_t == 0 and hyp_t == 0:
            continue
        precisions.append(match / hyp_t if hyp_t else 0.0)
        recalls.append(match / ref_t if ref_t else 0.0)
    if not precisions:
        return 0.0
    avg_p = sum(precisions) / len(precisions)
    avg_r = sum(recalls) / len(recalls)
    beta_sq = beta * beta
    denom = beta_sq * avg_p + avg_r
    if denom == 0.0:
        return 0.0
    return round(100.0 * (1.0 + beta_sq) * (avg_p * avg_r) / denom, 4)


def score_corpus(pairs: list[tuple[str, str]]) -> dict[str, Any]:
    """Compute corpus BLEU-4 and chrF using sacrebleu if installed, else pure Python."""
    if not pairs:
        return {
            "bleu": 0.0,
            "chrf": 0.0,
            "metric_backend": "sacrebleu" if _HAS_SACREBLEU else "pure-python",
        }
    if _HAS_SACREBLEU:
        import sacrebleu  # type: ignore[import-not-found]

        refs = [[ref for ref, _ in pairs]]
        hyps = [hyp for _, hyp in pairs]
        bleu = round(float(sacrebleu.corpus_bleu(hyps, refs).score), 4)
        chrf = round(float(sacrebleu.corpus_chrf(hyps, refs, beta=2.0).score), 4)
        return {"bleu": bleu, "chrf": chrf, "metric_backend": "sacrebleu"}
    return {
        "bleu": corpus_bleu_pure(pairs),
        "chrf": corpus_chrf_pure(pairs),
        "metric_backend": "pure-python",
    }


def percentile(values: list[float], pct: float) -> float:
    if not values:
        return 0.0
    ordered = sorted(values)
    if len(ordered) == 1:
        return ordered[0]
    rank = (pct / 100.0) * (len(ordered) - 1)
    lo = int(math.floor(rank))
    hi = min(lo + 1, len(ordered) - 1)
    return ordered[lo] + (ordered[hi] - ordered[lo]) * (rank - lo)


# --- Environment & process helpers ---


def _read_cpu_model() -> str:
    cpuinfo = Path("/proc/cpuinfo")
    if cpuinfo.is_file():
        for line in cpuinfo.read_text(encoding="utf-8", errors="ignore").splitlines():
            if line.lower().startswith("model name") and ":" in line:
                return line.split(":", 1)[1].strip()
    return platform.processor() or platform.machine()


def _git_output(args: list[str]) -> str | None:
    try:
        res = subprocess.run(
            ["git", *args],
            capture_output=True,
            text=True,
            timeout=5,
            check=True,
        )
        return res.stdout.strip() or None
    except (OSError, subprocess.SubprocessError):
        return None


def collect_environment(cli_options: dict[str, Any]) -> dict[str, Any]:
    return {
        "timestamp": datetime.now(timezone.utc).isoformat(),
        "hostname": socket.gethostname(),
        "os": platform.platform(),
        "python_version": platform.python_version(),
        "cpu_model": _read_cpu_model(),
        "cpu_cores_physical": psutil.cpu_count(logical=False),
        "cpu_cores_logical": psutil.cpu_count(logical=True) or os.cpu_count(),
        "total_ram_gb": round(psutil.virtual_memory().total / (1024**3), 2),
        "git_commit": _git_output(["rev-parse", "HEAD"]),
        "git_branch": _git_output(["rev-parse", "--abbrev-ref", "HEAD"]),
        "cli_options": cli_options,
    }


def _read_vmhwm_mb(pid: int) -> float:
    status_path = Path(f"/proc/{pid}/status")
    try:
        for line in status_path.read_text(encoding="utf-8").splitlines():
            if line.startswith("VmHWM:"):
                parts = line.split()
                if len(parts) >= 2:
                    return int(parts[1]) / 1024.0
    except (OSError, ValueError):
        pass
    return 0.0


def _sample_rss_mb(ps_proc: psutil.Process) -> float:
    try:
        return ps_proc.memory_info().rss / (1024.0 * 1024.0)
    except (psutil.NoSuchProcess, psutil.AccessDenied):
        return 0.0


def _cpu_time_s(ps_proc: psutil.Process) -> float | None:
    try:
        times = ps_proc.cpu_times()
        return float(times.user + times.system)
    except (psutil.NoSuchProcess, psutil.AccessDenied):
        return None


# --- Dataset loading ---


def default_models_dir() -> Path:
    env_dir = os.environ.get("SANTHRA_MODELS_DIR")
    if env_dir:
        return Path(env_dir)
    return Path.home() / ".local" / "share" / "santhra" / "models"


def load_dataset(path: Path, direction: str) -> dict[str, list[dict[str, Any]]]:
    """Load JSONL dataset grouped by direction ('en-id' / 'id-en')."""
    wanted = ("en-id", "id-en") if direction == "both" else (direction,)
    grouped: dict[str, list[dict[str, Any]]] = {d: [] for d in wanted}
    with path.open("r", encoding="utf-8") as fh:
        for line_no, raw in enumerate(fh, 1):
            line = raw.strip()
            if not line:
                continue
            item = json.loads(line)
            item_dir = item.get("direction")
            if not item_dir:
                src_lang = item.get("source_lang") or item.get("src_lang")
                tgt_lang = item.get("target_lang") or item.get("tgt_lang")
                if src_lang and tgt_lang:
                    item_dir = f"{src_lang}-{tgt_lang}".lower()
                elif len(wanted) == 1:
                    item_dir = wanted[0]
            if item_dir not in grouped:
                continue
            source = item.get("source")
            if source is None:
                source = item.get("src", item.get("text", ""))
            reference = item.get("reference")
            if reference is None:
                reference = item.get("ref", item.get("target", ""))
            grouped[item_dir].append(
                {
                    "id": item.get("id", line_no),
                    "direction": item_dir,
                    "category": str(item.get("category") or "general"),
                    "source": str(source),
                    "reference": str(reference),
                }
            )
    return grouped


# --- Sidecar runner ---


class _SidecarRunner:
    def __init__(
        self,
        bin_path: Path,
        model_dir: Path,
        model_id: str,
        source_lang: str,
        target_lang: str,
        threads: int | None = None,
        init_timeout_s: float = 120.0,
    ) -> None:
        cmd = [
            str(bin_path),
            "--model-dir",
            str(model_dir),
            "--model-id",
            model_id,
            "--source",
            source_lang,
            "--target",
            target_lang,
        ]
        if threads is not None:
            cmd.extend(["--threads", str(threads)])

        self._next_id = 0
        self._ready = threading.Event()
        self._stderr_lines: list[str] = []
        self._init_done_t: float | None = None
        self._stop_monitor = threading.Event()
        self.peak_rss_mb = 0.0

        self._spawn_t = time.monotonic()
        self.proc = subprocess.Popen(
            cmd,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            bufsize=1,
        )
        self._ps = psutil.Process(self.proc.pid)
        self._stderr_thread = threading.Thread(target=self._read_stderr, daemon=True)
        self._stderr_thread.start()
        self._rss_thread = threading.Thread(target=self._monitor_rss, daemon=True)
        self._rss_thread.start()

        deadline = self._spawn_t + init_timeout_s
        while not self._ready.is_set():
            if self.proc.poll() is not None:
                self.close()
                detail = "\n".join(self._stderr_lines[-20:])
                raise RuntimeError(
                    f"sidecar exited before ready (code {self.proc.returncode}): {detail}"
                )
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                self.close()
                raise TimeoutError(f"sidecar did not report ready within {init_timeout_s}s")
            self._ready.wait(timeout=min(0.05, remaining))

        self.model_init_ms = ((self._init_done_t or time.monotonic()) - self._spawn_t) * 1000.0
        self._record_peak_rss()

    def _read_stderr(self) -> None:
        assert self.proc.stderr is not None
        for line in self.proc.stderr:
            stripped = line.rstrip("\n")
            self._stderr_lines.append(stripped)
            if "santhra-translate ready:" in stripped and self._init_done_t is None:
                self._init_done_t = time.monotonic()
                self._ready.set()

    def _record_peak_rss(self) -> None:
        rss = max(_sample_rss_mb(self._ps), _read_vmhwm_mb(self.proc.pid))
        if rss > self.peak_rss_mb:
            self.peak_rss_mb = rss

    def _monitor_rss(self) -> None:
        while not self._stop_monitor.is_set():
            self._record_peak_rss()
            self._stop_monitor.wait(0.01)

    def cpu_time_s(self) -> float | None:
        return _cpu_time_s(self._ps)

    @staticmethod
    def _apply_decode_options(
        payload: dict[str, Any],
        beam_size: int | None,
        no_repeat_ngram_size: int | None,
        repetition_penalty: float | None,
    ) -> None:
        if beam_size is not None:
            payload["beam_size"] = beam_size
        if no_repeat_ngram_size is not None:
            payload["no_repeat_ngram_size"] = no_repeat_ngram_size
        if repetition_penalty is not None:
            payload["repetition_penalty"] = repetition_penalty

    def translate_one(
        self,
        text: str,
        beam_size: int | None = None,
        no_repeat_ngram_size: int | None = None,
        repetition_penalty: float | None = None,
    ) -> str:
        assert self.proc.stdin is not None and self.proc.stdout is not None
        self._next_id += 1
        req_id = self._next_id
        payload: dict[str, Any] = {"id": req_id, "text": text}
        self._apply_decode_options(payload, beam_size, no_repeat_ngram_size, repetition_penalty)
        self.proc.stdin.write(json.dumps(payload) + "\n")
        self.proc.stdin.flush()
        raw = self.proc.stdout.readline()
        if not raw:
            raise RuntimeError("sidecar exited unexpectedly during translation")
        resp = json.loads(raw)
        if resp.get("id") != req_id:
            raise RuntimeError(f"sidecar id mismatch: expected {req_id}, got {resp.get('id')}")
        if resp.get("error"):
            raise RuntimeError(f"sidecar error: {resp['error']}")
        result = resp.get("text")
        if not isinstance(result, str):
            raise RuntimeError(f"sidecar response missing text: {resp}")
        return result

    def translate_batch(
        self,
        texts: list[str],
        beam_size: int | None = None,
        no_repeat_ngram_size: int | None = None,
        repetition_penalty: float | None = None,
    ) -> list[str]:
        assert self.proc.stdin is not None and self.proc.stdout is not None
        self._next_id += 1
        req_id = self._next_id
        payload: dict[str, Any] = {"id": req_id, "texts": texts}
        self._apply_decode_options(payload, beam_size, no_repeat_ngram_size, repetition_penalty)
        self.proc.stdin.write(json.dumps(payload) + "\n")
        self.proc.stdin.flush()
        raw = self.proc.stdout.readline()
        if not raw:
            raise RuntimeError("sidecar exited unexpectedly during batched translation")
        resp = json.loads(raw)
        if resp.get("id") != req_id:
            raise RuntimeError(f"sidecar id mismatch: expected {req_id}, got {resp.get('id')}")
        if resp.get("error"):
            raise RuntimeError(f"sidecar error: {resp['error']}")
        results = resp.get("texts")
        if not isinstance(results, list) or len(results) != len(texts):
            raise RuntimeError(
                f"sidecar batch response length mismatch: expected {len(texts)}, got {resp}"
            )
        return [str(item) for item in results]

    def close(self) -> None:
        self._record_peak_rss()
        self._stop_monitor.set()
        if self.proc.stdin and not self.proc.stdin.closed:
            try:
                self.proc.stdin.close()
            except OSError:
                pass
        try:
            self.proc.wait(timeout=3.0)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            self.proc.wait(timeout=3.0)
        self._rss_thread.join(timeout=1.0)
        self._stderr_thread.join(timeout=1.0)
        for pipe in (self.proc.stdout, self.proc.stderr):
            if pipe and not pipe.closed:
                try:
                    pipe.close()
                except OSError:
                    pass


def _select_human_eval_samples(records: list[dict[str, Any]]) -> list[dict[str, Any]]:
    seen: set[str] = set()
    samples: list[dict[str, Any]] = []
    for rec in records:
        cat = rec["category"]
        if cat in seen:
            continue
        seen.add(cat)
        samples.append(
            {
                "id": rec["id"],
                "category": cat,
                "source": rec["source"],
                "reference": rec["reference"],
                "hypothesis": rec["hypothesis"],
            }
        )
    return samples


def _execute_final_batch(
    runner: _SidecarRunner,
    batch: list[tuple[int, int, str]],
    *,
    batch_size: int,
    beam_size: int | None,
    no_repeat_ngram: int | None,
    repetition_penalty: float | None,
    seg_translated: list[list[str]],
    seg_inference_ms: list[float],
    seg_finish_t: list[float | None],
    batch_counts: Counter[int],
) -> None:
    texts = [entry[2] for entry in batch]
    batch_counts[len(batch)] += 1
    t_req_start = time.monotonic()
    if batch_size == 1:
        outputs = [
            runner.translate_one(
                texts[0],
                beam_size=beam_size,
                no_repeat_ngram_size=no_repeat_ngram,
                repetition_penalty=repetition_penalty,
            )
        ]
    else:
        outputs = runner.translate_batch(
            texts,
            beam_size=beam_size,
            no_repeat_ngram_size=no_repeat_ngram,
            repetition_penalty=repetition_penalty,
        )
    t_req_end = time.monotonic()

    elapsed_ms = (t_req_end - t_req_start) * 1000.0
    share_ms = elapsed_ms / len(batch)
    for (seg_idx, chunk_idx, _), out_text in zip(batch, outputs):
        seg_translated[seg_idx][chunk_idx] = out_text
        seg_inference_ms[seg_idx] += share_ms
        seg_finish_t[seg_idx] = t_req_end


def benchmark_direction(
    direction: str,
    items: list[dict[str, Any]],
    *,
    bin_path: Path,
    models_dir: Path,
    threads: int | None = None,
    batch_size: int = 1,
    beam_size: int | None = None,
    no_repeat_ngram: int | None = None,
    repetition_penalty: float | None = None,
    chunk_mode: str = "fixed20",
    chunk_words: int | None = None,
    simulate_burst_ms: float | None = None,
    scenario: str = "standard",
) -> dict[str, Any]:
    if direction not in DEFAULT_MODELS:
        raise ValueError(f"unsupported direction: {direction}")
    if scenario not in ("standard", "streaming", "saturation"):
        raise ValueError(f"unsupported scenario: {scenario}")
    model_id, src_lang, tgt_lang = DEFAULT_MODELS[direction]
    model_dir = models_dir / model_id

    if batch_size < 1:
        raise ValueError("batch_size must be >= 1")
    if simulate_burst_ms is not None and simulate_burst_ms < 0:
        raise ValueError("simulate_burst_ms must be >= 0")

    runner = _SidecarRunner(
        bin_path=bin_path,
        model_dir=model_dir,
        model_id=model_id,
        source_lang=src_lang,
        target_lang=tgt_lang,
        threads=threads,
    )

    try:
        seg_chunks: list[list[str]] = [
            prepare_chunks(item["source"], chunk_mode, chunk_words) for item in items
        ]
        seg_translated: list[list[str]] = [[""] * len(chunks) for chunks in seg_chunks]
        seg_dispatch_t: list[float | None] = [None] * len(items)
        seg_finish_t: list[float | None] = [None] * len(items)
        seg_inference_ms: list[float] = [0.0] * len(items)
        seg_arrival_t: list[float | None] = [None] * len(items)
        batch_counts: Counter[int] = Counter()
        dropped_indices: set[int] = set()
        streaming_metrics: dict[str, Any] | None = None
        saturation_metrics: dict[str, Any] | None = None

        start_wall = time.monotonic()
        cpu_start = runner.cpu_time_s()

        if scenario == "standard":
            burst_s = (simulate_burst_ms / 1000.0) if simulate_burst_ms is not None else None
            if burst_s is not None:
                seg_arrival_t = [start_wall + idx * burst_s for idx in range(len(items))]

            queue: deque[tuple[int, int, str]] = deque()
            for seg_idx, chunks in enumerate(seg_chunks):
                for chunk_idx, text in enumerate(chunks):
                    queue.append((seg_idx, chunk_idx, text))

            while queue:
                first_seg = queue[0][0]
                now = time.monotonic()
                first_arrival = seg_arrival_t[first_seg]
                if first_arrival is not None and now < first_arrival:
                    time.sleep(first_arrival - now)
                    now = time.monotonic()

                batch: list[tuple[int, int, str]] = [queue.popleft()]
                while queue and len(batch) < batch_size:
                    next_seg = queue[0][0]
                    if burst_s is None and next_seg != first_seg:
                        # Sequential mode: batch chunks of the same segment only.
                        break
                    next_arrival = seg_arrival_t[next_seg]
                    if (
                        burst_s is not None
                        and burst_s > 0.0
                        and next_arrival is not None
                        and next_arrival > now
                    ):
                        break
                    batch.append(queue.popleft())

                dispatch_t = time.monotonic()
                for seg_idx, _, _ in batch:
                    if seg_arrival_t[seg_idx] is None:
                        seg_arrival_t[seg_idx] = dispatch_t
                    if seg_dispatch_t[seg_idx] is None:
                        seg_dispatch_t[seg_idx] = dispatch_t

                _execute_final_batch(
                    runner,
                    batch,
                    batch_size=batch_size,
                    beam_size=beam_size,
                    no_repeat_ngram=no_repeat_ngram,
                    repetition_penalty=repetition_penalty,
                    seg_translated=seg_translated,
                    seg_inference_ms=seg_inference_ms,
                    seg_finish_t=seg_finish_t,
                    batch_counts=batch_counts,
                )

        elif scenario == "streaming":
            # Default rapid partial cadence (5ms) when caller does not override.
            event_gap_s = (simulate_burst_ms / 1000.0) if simulate_burst_ms is not None else 0.005
            events: deque[tuple[float, str, int, str]] = deque()
            partials_generated = 0
            t_ev = start_wall
            for seg_idx, item in enumerate(items):
                prefixes = build_partial_prefixes(item["source"], chunk_mode, PARTIAL_MAX_WORDS)
                partials_generated += len(prefixes)
                for prefix in prefixes:
                    events.append((t_ev, "partial", seg_idx, prefix))
                    t_ev += event_gap_s
                events.append((t_ev, "final", seg_idx, ""))
                t_ev += event_gap_s

            partials_executed = 0
            partials_dropped_stale = 0
            next_partial_token = 0
            min_valid_partial_token = 0
            pending_partial: tuple[int, str] | None = None
            final_queue: deque[tuple[int, int, str]] = deque()

            def _ingest_due_events(now: float) -> None:
                nonlocal next_partial_token, min_valid_partial_token
                nonlocal pending_partial, partials_dropped_stale
                while events and events[0][0] <= now:
                    arr_t, kind, seg_idx, p_text = events.popleft()
                    if kind == "partial":
                        next_partial_token += 1
                        if pending_partial is not None:
                            partials_dropped_stale += 1
                        pending_partial = (next_partial_token, p_text)
                    else:
                        min_valid_partial_token = next_partial_token + 1
                        if pending_partial is not None:
                            partials_dropped_stale += 1
                            pending_partial = None
                        seg_arrival_t[seg_idx] = arr_t
                        for chunk_idx, text in enumerate(seg_chunks[seg_idx]):
                            final_queue.append((seg_idx, chunk_idx, text))

            while events or final_queue or pending_partial is not None:
                now = time.monotonic()
                _ingest_due_events(now)
                if not final_queue and pending_partial is None and events:
                    sleep_s = events[0][0] - now
                    if sleep_s > 0:
                        time.sleep(sleep_s)
                    _ingest_due_events(time.monotonic())

                if final_queue:
                    batch = [final_queue.popleft()]
                    while final_queue and len(batch) < batch_size:
                        batch.append(final_queue.popleft())

                    dispatch_t = time.monotonic()
                    for seg_idx, _, _ in batch:
                        if seg_dispatch_t[seg_idx] is None:
                            seg_dispatch_t[seg_idx] = dispatch_t

                    _execute_final_batch(
                        runner,
                        batch,
                        batch_size=batch_size,
                        beam_size=beam_size,
                        no_repeat_ngram=no_repeat_ngram,
                        repetition_penalty=repetition_penalty,
                        seg_translated=seg_translated,
                        seg_inference_ms=seg_inference_ms,
                        seg_finish_t=seg_finish_t,
                        batch_counts=batch_counts,
                    )
                elif pending_partial is not None:
                    token, p_text = pending_partial
                    pending_partial = None
                    if token < min_valid_partial_token:
                        partials_dropped_stale += 1
                        continue
                    batch_counts[1] += 1
                    runner.translate_one(p_text, beam_size=1)
                    partials_executed += 1

            streaming_metrics = {
                "event_gap_ms": round(event_gap_s * 1000.0, 2),
                "partial_max_words": PARTIAL_MAX_WORDS,
                "partials_generated": partials_generated,
                "partials_executed": partials_executed,
                "partials_dropped_stale": partials_dropped_stale,
            }

        else:  # saturation
            # Immediate burst (0.0ms) through bounded 16-slot admission + 32-slot deferred buffer.
            seg_arrival_t = [start_wall] * len(items)
            admission_queue: deque[int] = deque()
            deferred_buffer: deque[int] = deque()
            queue_saturations = 0
            peak_deferred_depth = 0
            recovered_finals = 0
            dropped_finals = 0

            for seg_idx in range(len(items)):
                if not deferred_buffer and len(admission_queue) < TRANSLATION_QUEUE_CAPACITY:
                    admission_queue.append(seg_idx)
                else:
                    queue_saturations += 1
                    if len(deferred_buffer) >= MAX_DEFERRED_FINALS:
                        evicted = deferred_buffer.popleft()
                        dropped_indices.add(evicted)
                        dropped_finals += 1
                    deferred_buffer.append(seg_idx)
                    if len(deferred_buffer) > peak_deferred_depth:
                        peak_deferred_depth = len(deferred_buffer)

            remaining_chunks = [len(chunks) for chunks in seg_chunks]
            admitted_active: set[int] = set()
            pending_chunks: deque[tuple[int, int, str]] = deque()

            def _admit_seg(seg_idx: int) -> None:
                if seg_chunks[seg_idx]:
                    admitted_active.add(seg_idx)
                    for chunk_idx, text in enumerate(seg_chunks[seg_idx]):
                        pending_chunks.append((seg_idx, chunk_idx, text))

            while admission_queue:
                _admit_seg(admission_queue.popleft())

            def _refill_admission() -> None:
                nonlocal recovered_finals
                while deferred_buffer and len(admitted_active) < TRANSLATION_QUEUE_CAPACITY:
                    seg_idx = deferred_buffer.popleft()
                    recovered_finals += 1
                    _admit_seg(seg_idx)

            _refill_admission()

            while pending_chunks:
                batch = [pending_chunks.popleft()]
                while pending_chunks and len(batch) < batch_size:
                    batch.append(pending_chunks.popleft())

                dispatch_t = time.monotonic()
                for seg_idx, _, _ in batch:
                    if seg_dispatch_t[seg_idx] is None:
                        seg_dispatch_t[seg_idx] = dispatch_t

                _execute_final_batch(
                    runner,
                    batch,
                    batch_size=batch_size,
                    beam_size=beam_size,
                    no_repeat_ngram=no_repeat_ngram,
                    repetition_penalty=repetition_penalty,
                    seg_translated=seg_translated,
                    seg_inference_ms=seg_inference_ms,
                    seg_finish_t=seg_finish_t,
                    batch_counts=batch_counts,
                )

                for seg_idx, _, _ in batch:
                    remaining_chunks[seg_idx] -= 1
                    if remaining_chunks[seg_idx] == 0:
                        admitted_active.discard(seg_idx)
                _refill_admission()

            saturation_metrics = {
                "effective_burst_ms": 0.0,
                "admission_capacity": TRANSLATION_QUEUE_CAPACITY,
                "deferred_capacity": MAX_DEFERRED_FINALS,
                "submitted_finals": len(items),
                "completed_finals": len(items) - dropped_finals,
                "queue_saturations": queue_saturations,
                "peak_deferred_depth": peak_deferred_depth,
                "recovered_finals": recovered_finals,
                "dropped_finals": dropped_finals,
            }

        end_wall = time.monotonic()
        cpu_end = runner.cpu_time_s()
        wall_s = max(end_wall - start_wall, 1e-9)
        cpu_percent = (
            ((cpu_end - cpu_start) / wall_s) * 100.0
            if cpu_start is not None and cpu_end is not None and cpu_end >= cpu_start
            else 0.0
        )
    finally:
        runner.close()

    records: list[dict[str, Any]] = []
    end_to_end_ms: list[float] = []
    queue_wait_ms: list[float] = []
    completed_inference_ms: list[float] = []
    total_source_words = 0

    for idx, item in enumerate(items):
        if idx in dropped_indices:
            continue
        hyp = normalize_translation(" ".join(seg_translated[idx]))
        total_source_words += len(item["source"].split())
        if seg_dispatch_t[idx] is not None and seg_finish_t[idx] is not None and seg_arrival_t[idx] is not None:
            wait = max(0.0, seg_dispatch_t[idx] - seg_arrival_t[idx]) * 1000.0
            total = max(0.0, seg_finish_t[idx] - seg_arrival_t[idx]) * 1000.0
        else:
            wait = 0.0
            total = 0.0
        queue_wait_ms.append(wait)
        end_to_end_ms.append(total)
        completed_inference_ms.append(seg_inference_ms[idx])
        records.append({**item, "hypothesis": hyp})

    overall_pairs = [(r["reference"], r["hypothesis"]) for r in records]
    overall_q = score_corpus(overall_pairs)

    by_cat_pairs: dict[str, list[tuple[str, str]]] = defaultdict(list)
    for rec in records:
        by_cat_pairs[rec["category"]].append((rec["reference"], rec["hypothesis"]))
    by_category = {
        cat: {"count": len(pairs), **score_corpus(pairs)}
        for cat, pairs in sorted(by_cat_pairs.items())
    }

    e2e_p50 = round(percentile(end_to_end_ms, 50), 2)
    e2e_p95 = round(percentile(end_to_end_ms, 95), 2)
    result: dict[str, Any] = {
        "direction": direction,
        "scenario": scenario,
        "model_id": model_id,
        "model_dir": str(model_dir),
        "source": src_lang,
        "target": tgt_lang,
        "count": len(records),
        "quality": {
            "metric_backend": overall_q["metric_backend"],
            "bleu": overall_q["bleu"],
            "chrf": overall_q["chrf"],
            "comet": None,
            "comet_note": "comet unavailable offline",
            "by_category": by_category,
        },
        "latency": {
            "model_init_ms": round(runner.model_init_ms, 2),
            "p50_ms": e2e_p50,
            "p95_ms": e2e_p95,
            "e2e_p50_ms": e2e_p50,
            "e2e_p95_ms": e2e_p95,
            "mean_ms": round(statistics.mean(end_to_end_ms), 2) if end_to_end_ms else 0.0,
            "inference_p50_ms": round(percentile(completed_inference_ms, 50), 2),
            "inference_p95_ms": round(percentile(completed_inference_ms, 95), 2),
            "inference_mean_ms": round(statistics.mean(completed_inference_ms), 2)
            if completed_inference_ms
            else 0.0,
            "queue_wait_mean_ms": round(statistics.mean(queue_wait_ms), 2)
            if queue_wait_ms
            else 0.0,
            "queue_wait_p50_ms": round(percentile(queue_wait_ms, 50), 2),
            "queue_wait_p95_ms": round(percentile(queue_wait_ms, 95), 2),
            "throughput_seg_per_s": round(len(records) / wall_s, 3),
            "throughput_words_per_s": round(total_source_words / wall_s, 2),
            "total_wall_s": round(wall_s, 4),
            "total_source_words": total_source_words,
        },
        "batch_size_distribution": {str(k): batch_counts[k] for k in sorted(batch_counts)},
        "resources": {
            "cpu_percent": round(cpu_percent, 2),
            "peak_rss_mb": round(runner.peak_rss_mb, 2),
        },
        "human_eval_samples": _select_human_eval_samples(records),
    }
    if streaming_metrics is not None:
        result["streaming"] = streaming_metrics
    if saturation_metrics is not None:
        result["saturation"] = saturation_metrics
    return result


# --- Reporting ---


def _md_cell(value: Any) -> str:
    return str(value).replace("|", "\\|").replace("\n", " ")


def render_markdown(report: dict[str, Any]) -> str:
    env = report["environment"]
    opts = env["cli_options"]
    lines = [
        f"# Translation Benchmark Report ({opts.get('label', 'run')})",
        "",
        "## Environment",
        "",
        f"- **Timestamp**: {env['timestamp']}",
        f"- **Host / OS**: {env['hostname']} / {env['os']}",
        f"- **CPU**: {env['cpu_model']} ({env['cpu_cores_physical']} phys / {env['cpu_cores_logical']} log)",
        f"- **RAM**: {env['total_ram_gb']} GB",
        f"- **Git**: `{env['git_branch'] or 'unknown'}` @ `{env['git_commit'] or 'unknown'}`",
        f"- **Options**: scenario=`{opts.get('scenario', 'standard')}`, "
        f"chunk_mode=`{opts.get('chunk_mode')}`, chunk_words=`{opts.get('chunk_words')}`, "
        f"batch_size=`{opts.get('batch_size')}`, threads=`{opts.get('threads')}`, "
        f"beam_size=`{opts.get('beam_size')}`, no_repeat_ngram=`{opts.get('no_repeat_ngram')}`, "
        f"repetition_penalty=`{opts.get('repetition_penalty')}`, "
        f"simulate_burst_ms=`{opts.get('simulate_burst_ms')}`",
        "",
        "## Summary",
        "",
        "| Direction | N | BLEU-4 | chrF | COMET | Init ms | E2E p50/p95 ms | Mean ms | Inf p50/p95/mean ms | Queue p50/p95/mean ms | Seg/s | Words/s | CPU % | Peak RSS MB |",
        "| --- | ---: | ---: | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
    ]
    for direction, data in report["directions"].items():
        q = data["quality"]
        lat = data["latency"]
        res = data["resources"]
        e2e_p50 = lat.get("e2e_p50_ms", lat["p50_ms"])
        e2e_p95 = lat.get("e2e_p95_ms", lat["p95_ms"])
        q_p50 = lat.get("queue_wait_p50_ms", 0.0)
        lines.append(
            f"| {direction} | {data['count']} | {q['bleu']:.2f} | {q['chrf']:.2f} | n/a | "
            f"{lat['model_init_ms']:.1f} | {e2e_p50:.1f}/{e2e_p95:.1f} | "
            f"{lat['mean_ms']:.1f} | "
            f"{lat['inference_p50_ms']:.1f}/{lat['inference_p95_ms']:.1f}/{lat['inference_mean_ms']:.1f} | "
            f"{q_p50:.1f}/{lat['queue_wait_p95_ms']:.1f}/{lat['queue_wait_mean_ms']:.1f} | "
            f"{lat['throughput_seg_per_s']:.2f} | {lat['throughput_words_per_s']:.1f} | "
            f"{res['cpu_percent']:.1f} | {res['peak_rss_mb']:.1f} |"
        )

    for direction, data in report["directions"].items():
        q = data["quality"]
        lines.extend(
            [
                "",
                f"## {direction} (`{data['model_id']}`) — By Category",
                "",
                f"_Metric backend: {q['metric_backend']}; COMET: {q['comet_note']}_",
                "",
                "| Category | N | BLEU-4 | chrF |",
                "| --- | ---: | ---: | ---: |",
            ]
        )
        for cat, scores in q["by_category"].items():
            lines.append(f"| {_md_cell(cat)} | {scores['count']} | {scores['bleu']:.2f} | {scores['chrf']:.2f} |")

        batch_dist = data.get("batch_size_distribution", {})
        if batch_dist:
            dist_summary = ", ".join(f"`{k}`: {v}" for k, v in batch_dist.items())
            lines.extend(["", f"### {direction} — Batch Size Distribution", "", dist_summary])

        streaming = data.get("streaming")
        if streaming:
            lines.extend(
                [
                    "",
                    f"### {direction} — Streaming Metrics",
                    "",
                    "| Metric | Value |",
                    "| --- | ---: |",
                    f"| Event gap ms | {streaming['event_gap_ms']:.2f} |",
                    f"| Partial max words | {streaming['partial_max_words']} |",
                    f"| Partials generated | {streaming['partials_generated']} |",
                    f"| Partials executed | {streaming['partials_executed']} |",
                    f"| Partials dropped stale | {streaming['partials_dropped_stale']} |",
                ]
            )

        saturation = data.get("saturation")
        if saturation:
            lines.extend(
                [
                    "",
                    f"### {direction} — Saturation Metrics",
                    "",
                    "| Metric | Value |",
                    "| --- | ---: |",
                    f"| Effective burst ms | {saturation['effective_burst_ms']:.1f} |",
                    f"| Admission capacity | {saturation['admission_capacity']} |",
                    f"| Deferred capacity | {saturation['deferred_capacity']} |",
                    f"| Submitted finals | {saturation['submitted_finals']} |",
                    f"| Completed finals | {saturation['completed_finals']} |",
                    f"| Queue saturations | {saturation['queue_saturations']} |",
                    f"| Peak deferred depth | {saturation['peak_deferred_depth']} |",
                    f"| Recovered finals | {saturation['recovered_finals']} |",
                    f"| Dropped finals | {saturation['dropped_finals']} |",
                ]
            )

        lines.extend(
            [
                "",
                f"### {direction} — Human Eval Samples",
                "",
                "| ID | Category | Source | Reference | Hypothesis |",
                "| --- | --- | --- | --- | --- |",
            ]
        )
        for sample in data["human_eval_samples"]:
            lines.append(
                f"| {_md_cell(sample['id'])} | {_md_cell(sample['category'])} | "
                f"{_md_cell(sample['source'])} | {_md_cell(sample['reference'])} | "
                f"{_md_cell(sample['hypothesis'])} |"
            )

    lines.append("")
    return "\n".join(lines)


def write_reports(report: dict[str, Any], output_dir: Path, label: str) -> Path:
    stamp = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    safe_label = _LABEL_SAFE_RE.sub("-", label.strip()).strip("-") or "run"
    run_dir = output_dir / f"translation-{stamp}-{safe_label}"
    run_dir.mkdir(parents=True, exist_ok=True)
    (run_dir / "report.json").write_text(
        json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    (run_dir / "report.md").write_text(render_markdown(report), encoding="utf-8")
    return run_dir


def print_summary(report: dict[str, Any], run_dir: Path) -> None:
    print(
        f"{'Dir':<6} {'N':>4} {'BLEU':>6} {'chrF':>6} {'Init':>8} "
        f"{'p50':>7} {'p95':>7} {'Q-p95':>7} {'Seg/s':>6} {'W/s':>7} {'CPU%':>6} {'RSS MB':>7}"
    )
    for direction, data in report["directions"].items():
        q = data["quality"]
        lat = data["latency"]
        res = data["resources"]
        print(
            f"{direction:<6} {data['count']:>4} {q['bleu']:>6.2f} {q['chrf']:>6.2f} "
            f"{lat['model_init_ms']:>7.1f}m {lat['p50_ms']:>6.1f}m {lat['p95_ms']:>6.1f}m "
            f"{lat['queue_wait_p95_ms']:>6.1f}m {lat['throughput_seg_per_s']:>6.2f} "
            f"{lat['throughput_words_per_s']:>7.1f} {res['cpu_percent']:>6.1f} {res['peak_rss_mb']:>7.1f}"
        )
    print(f"Reports written to {run_dir}")


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="Benchmark Santhra offline translation sidecar.")
    parser.add_argument("--dataset", default="scripts/translation_dataset.jsonl", type=Path)
    parser.add_argument("--bin", dest="bin_path", default="target/release/santhra-translate", type=Path)
    parser.add_argument("--models-dir", default=default_models_dir(), type=Path)
    parser.add_argument("--direction", choices=("en-id", "id-en", "both"), default="both")
    parser.add_argument("--output-dir", default="evaluation/runs", type=Path)
    parser.add_argument("--label", default="run")
    parser.add_argument("--threads", type=int, default=None)
    parser.add_argument("--batch-size", type=int, default=1)
    parser.add_argument("--beam-size", type=int, default=None)
    parser.add_argument("--no-repeat-ngram", type=int, default=None)
    parser.add_argument("--repetition-penalty", type=float, default=None)
    parser.add_argument(
        "--chunk-mode",
        choices=("fixed20", "segmenter", "none", "sentence"),
        default="fixed20",
    )
    parser.add_argument("--chunk-words", type=int, default=None)
    parser.add_argument("--simulate-burst-ms", type=float, default=None)
    parser.add_argument(
        "--scenario",
        choices=("standard", "streaming", "saturation"),
        default="standard",
    )
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    if not args.dataset.is_file():
        print(f"dataset not found: {args.dataset}", file=sys.stderr)
        return 1
    if not args.bin_path.is_file():
        print(f"sidecar binary not found: {args.bin_path}", file=sys.stderr)
        return 1

    chunk_words = default_chunk_words(args.chunk_mode) if args.chunk_words is None else args.chunk_words
    grouped = load_dataset(args.dataset, args.direction)
    directions_report: dict[str, Any] = {}
    for direction, items in grouped.items():
        if not items:
            print(f"warning: no samples for direction {direction}", file=sys.stderr)
            continue
        directions_report[direction] = benchmark_direction(
            direction,
            items,
            bin_path=args.bin_path,
            models_dir=args.models_dir,
            threads=args.threads,
            batch_size=args.batch_size,
            beam_size=args.beam_size,
            no_repeat_ngram=args.no_repeat_ngram,
            repetition_penalty=args.repetition_penalty,
            chunk_mode=args.chunk_mode,
            chunk_words=chunk_words,
            simulate_burst_ms=args.simulate_burst_ms,
            scenario=args.scenario,
        )

    if not directions_report:
        print("error: no samples matched requested direction(s)", file=sys.stderr)
        return 1

    cli_options = {
        k: str(v) if isinstance(v, Path) else v for k, v in vars(args).items()
    }
    cli_options["chunk_words"] = chunk_words
    report = {
        "environment": collect_environment(cli_options),
        "directions": directions_report,
    }
    run_dir = write_reports(report, args.output_dir, args.label)
    print_summary(report, run_dir)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
