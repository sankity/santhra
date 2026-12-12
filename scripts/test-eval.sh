#!/usr/bin/env bash
# Level 0 + 1 ASR evaluation checks. No network, no FLEURS download.
# Level 0: pure logic (unit tests, syntax, rust workspace).
# Level 1: real inference over the model's own test WAVs via --manifest.
#         Skipped cleanly when the local zipformer-en-20m model is absent.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

FIXTURE="${SANTHRA_EVAL_FIXTURE:-models/sherpa-onnx-streaming-zipformer-en-20M-2023-02-17/test_wavs}"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/santhra-eval-test.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT

step() { printf '\n=== %s\n' "$*"; }
fail() { printf 'FAIL: %s\n' "$*" >&2; exit 1; }

step "level 0: evaluator unit tests"
python3 -m unittest scripts/test_asr_eval.py

step "level 0: python syntax"
python3 -m py_compile scripts/test-asr-language.py scripts/asr_metrics.py scripts/test_asr_eval.py

step "level 0: rust workspace tests"
cargo test --all --quiet

if [[ ! -f "$FIXTURE/trans.txt" ]]; then
  step "level 1: skipped (no local model)"
  echo "expected the model at $FIXTURE"
  echo "fetch it with scripts/fetch-model.sh, or point SANTHRA_MODELS_DIR at an install"
  exit 0
fi

step "level 1: build santhra-cli"
cargo build -p santhra-cli

step "level 1: build manifests from the model's test wavs"
python3 - "$FIXTURE" "$WORK" <<'PY'
import json, pathlib, sys, wave

fixture, work = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
refs = dict(line.split(" ", 1) for line in (fixture / "trans.txt").read_text().splitlines())


def duration_seconds(path: pathlib.Path) -> float:
    with wave.open(str(path)) as handle:
        return handle.getnframes() / handle.getframerate()


samples = [
    {
        "id": name,
        "audio_path": str((fixture / name).resolve()),
        "reference": text,
        "duration_seconds": duration_seconds(fixture / name),
    }
    for name, text in refs.items()
    if name != "8k.wav"
]


def write_manifest(name: str, rows: list[dict]) -> None:
    (work / name).write_text(
        json.dumps(
            {"dataset": "local", "language": "english", "config": "en_us", "seed": 42, "samples": rows}
        )
    )


(work / "broken.wav").write_bytes(b"not a wav")
write_manifest("english.json", samples)
write_manifest(
    "broken.json",
    [
        {
            "id": "broken.wav",
            "audio_path": str((work / "broken.wav").resolve()),
            "reference": "hello",
            "duration_seconds": 1.0,
        }
    ],
)
PY

step "level 1: smoke run (zipformer-en-20m)"
python3 scripts/test-asr-language.py smoke \
  --manifest "$WORK/english.json" --model zipformer-en-20m --output-dir "$WORK/eval"

RUN="${WORK}/eval/runs/$(find "$WORK/eval/runs" -mindepth 1 -maxdepth 1 -printf '%f\n' | head -n 1)"
[[ -f "$RUN/summary.json" ]] || fail "no summary.json under $RUN"
META="$(cat "$RUN"/batch-*.jsonl | grep -c '"type":"meta"')"
[[ "$META" == "1" ]] || fail "expected one model load per batch, saw $META meta records"
echo "OK: model loaded once for the whole batch"

python3 - "$RUN" <<'PY' || fail "batch segments missing timing"
import glob, json, sys
records = [json.loads(line) for path in glob.glob(sys.argv[1] + "/batch-*.jsonl") for line in open(path)]
samples = [record for record in records if record.get("type") == "sample"]
assert samples, "no sample records"
for sample in samples:
    assert "segments" in sample, "sample has no segments key"
    for segment in sample["segments"]:
        assert segment["start_ms"] >= 0, "negative start_ms"
        assert segment["end_ms"] is None or segment["end_ms"] >= segment["start_ms"], "bad end_ms"
print("OK: segments carry timing")
PY

step "level 1: streaming metrics (zipformer-en-20m)"
python3 scripts/test-asr-language.py streaming \
  --manifest "$WORK/english.json" --model zipformer-en-20m --output-dir "$WORK/eval-stream"
STREAM_RUN="${WORK}/eval-stream/runs/$(find "$WORK/eval-stream/runs" -mindepth 1 -maxdepth 1 -printf '%f\n' | head -n 1)"
[[ -f "$STREAM_RUN/summary.json" ]] || fail "no streaming summary.json under $STREAM_RUN"

python3 - "$STREAM_RUN" <<'PY' || fail "streaming metrics incomplete"
import csv, glob, json, pathlib, sys

run = pathlib.Path(sys.argv[1])
report = json.loads((run / "summary.json").read_text())
pair = report["pairs"][0]
required = {
    "corpus_cer",
    "corpus_wer",
    "mean_rtf",
    "mean_first_partial_ms",
    "mean_partial_rate_hz",
    "mean_finalize_ms",
    "peak_rss_kb",
    "cpu_percent",
    "dropped_chunks",
}
missing = sorted(key for key in required if key not in pair or pair[key] is None)
assert not missing, f"missing streaming metrics: {missing}"
assert report["paced"] is False
assert "capture queue" in report["dropped_chunks_source"]

samples = [
    json.loads(line)
    for path in glob.glob(str(run / "batch-*.jsonl"))
    for line in open(path)
    if json.loads(line).get("type") == "sample"
]
assert samples, "no batch samples"
for sample in samples:
    assert sample.get("finalize_ms") is not None, "finalize_ms missing"
    assert "dropped_chunks" in sample, "dropped_chunks missing"

report_csv = run / "reports" / "streaming.csv"
assert report_csv.is_file(), "reports/streaming.csv missing"
with report_csv.open() as handle:
    header = set(next(csv.reader(handle)))
assert required <= header, f"CSV missing columns: {sorted(required - header)}"
print("OK: all streaming metrics reported")
PY

step "level 1: failure path (broken audio -> audio_error, exit 1)"
set +e
python3 scripts/test-asr-language.py smoke \
  --manifest "$WORK/broken.json" --model zipformer-en-20m --output-dir "$WORK/eval-broken"
CODE=$?
set -e
[[ "$CODE" == "1" ]] || fail "expected exit 1 on a broken sample, got $CODE"
grep -q '"status": "audio_error"' "$WORK"/eval-broken/runs/*/failures.json \
  || fail "broken sample was not reported as audio_error"
echo "OK: failure reported, never scored as an empty transcript"

step "all checks passed"
