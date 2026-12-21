"""Unit tests for the Santhra offline translation benchmark harness.

Run with: python3 -m unittest scripts/test_translation_bench.py

No real model or network access is required.
"""
from __future__ import annotations

import contextlib
import importlib.util
import io
import json
import os
import stat
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPTS))


def load_module(name: str, filename: str):
    spec = importlib.util.spec_from_file_location(name, SCRIPTS / filename)
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


bench = load_module("santhra_bench_translation", "bench_translation.py")

MOCK_SIDECAR = """#!/usr/bin/env python3
import json
import sys
import time

args = sys.argv[1:]
threads = None
if "--threads" in args:
    threads = int(args[args.index("--threads") + 1])

# Optional delay to keep init_ms measurable.
time.sleep(0.02)
sys.stderr.write(f"santhra-translate ready: mock (threads={threads})\\n")
sys.stderr.flush()

def translate_text(text, beam_size=None):
    # Echo back with a slight delay and testable duplicate punctuation / spacing.
    time.sleep(0.01)
    prefix = f"[b{beam_size}] " if beam_size is not None else ""
    if threads is not None:
        prefix += f"[t{threads}] "
    return f"  {prefix}{text},,  "

for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    req = json.loads(line)
    beam = req.get("beam_size")
    if "texts" in req:
        out = [translate_text(t, beam) for t in req["texts"]]
        resp = {"id": req["id"], "texts": out, "error": None}
    else:
        resp = {"id": req["id"], "text": translate_text(req["text"], beam), "error": None}
    sys.stdout.write(json.dumps(resp) + "\\n")
    sys.stdout.flush()
"""


class MetricsTest(unittest.TestCase):
    def test_bleu_exact_match_is_100(self):
        pairs = [("The quick brown fox jumps over the lazy dog.", "The quick brown fox jumps over the lazy dog.")]
        self.assertEqual(bench.corpus_bleu_pure(pairs), 100.0)
        self.assertEqual(bench.corpus_bleu_pure([("hello world", "hello world")]), 100.0)

    def test_bleu_mismatch_is_low(self):
        pairs = [("the cat sat on the mat", "alpha beta gamma delta epsilon zeta")]
        score = bench.corpus_bleu_pure(pairs)
        self.assertGreaterEqual(score, 0.0)
        self.assertLess(score, 10.0)

    def test_bleu_brevity_penalty_penalizes_short_hyp(self):
        ref = "the quick brown fox jumps over the lazy dog"
        short_hyp = "the quick brown fox"
        score = bench.corpus_bleu_pure([(ref, short_hyp)])
        self.assertGreater(score, 0.0)
        self.assertLess(score, 35.0)

    def test_bleu_empty_inputs_safe(self):
        self.assertEqual(bench.corpus_bleu_pure([]), 0.0)
        self.assertEqual(bench.corpus_bleu_pure([("hello world", "")]), 0.0)
        self.assertEqual(bench.corpus_bleu_pure([("", "hello world")]), 0.0)

    def test_chrf_exact_and_partial(self):
        self.assertEqual(bench.corpus_chrf_pure([("halo dunia", "halo dunia")]), 100.0)
        partial = bench.corpus_chrf_pure([("halo dunia indah", "halo dunia baru")])
        self.assertGreater(partial, 0.0)
        self.assertLess(partial, 100.0)
        self.assertEqual(bench.corpus_chrf_pure([]), 0.0)
        self.assertEqual(bench.corpus_chrf_pure([("halo", "")]), 0.0)


class ParityHelpersTest(unittest.TestCase):
    def test_normalize_source_for_mt_matches_rust(self):
        self.assertEqual(
            bench.normalize_source_for_mt("THE YELLOW LAMPS WOULD LIGHT UP"),
            "the yellow lamps would light up",
        )
        self.assertEqual(bench.normalize_source_for_mt("The Yellow Lamps"), "The Yellow Lamps")
        self.assertEqual(bench.normalize_source_for_mt("123 !?"), "123 !?")

    def test_split_for_translation_matches_rust(self):
        self.assertEqual(bench.split_for_translation("   ", 20), [])
        self.assertEqual(bench.split_for_translation("one two", 20), ["one two"])
        words = " ".join(str(n) for n in range(1, 51))
        chunks = bench.split_for_translation(words, 20)
        self.assertEqual(len(chunks), 3)
        self.assertEqual([len(c.split()) for c in chunks], [20, 20, 10])

    def test_prepare_chunks_modes(self):
        text = "HELLO WORLD ONE TWO THREE FOUR FIVE SIX SEVEN EIGHT NINE TEN ELEVEN TWELVE THIRTEEN FOURTEEN FIFTEEN SIXTEEN SEVENTEEN EIGHTEEN NINETEEN TWENTY TWENTYONE"
        self.assertEqual(len(bench.prepare_chunks(text, "fixed20", 20)), 2)
        self.assertTrue(bench.prepare_chunks(text, "fixed20", 20)[0].startswith("hello world"))
        self.assertEqual(len(bench.prepare_chunks(text, "none", 20)), 1)
        self.assertEqual(
            bench.prepare_chunks("First sentence. Second sentence! Third?", "sentence"),
            ["First sentence.", "Second sentence!", "Third?"],
        )

    def test_normalize_translation_matches_rust(self):
        self.assertEqual(bench.normalize_translation("  hello   world  "), "hello world")
        self.assertEqual(bench.normalize_translation("halo,, dunia"), "halo, dunia")
        self.assertEqual(bench.normalize_translation("selesai..."), "selesai...")
        self.assertEqual(bench.normalize_translation("a\t\nb"), "a b")
        self.assertEqual(bench.normalize_translation("halo , , dunia"), "halo , dunia")


class EndToEndHarnessTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.sidecar = self.root / "mock-translate"
        self.sidecar.write_text(MOCK_SIDECAR, encoding="utf-8")
        os.chmod(self.sidecar, self.sidecar.stat().st_mode | stat.S_IEXEC)

        self.models_dir = self.root / "models"
        (self.models_dir / "opus-mt-en-id-ct2-int8").mkdir(parents=True)
        (self.models_dir / "opus-mt-id-en-ct2-int8").mkdir(parents=True)

        self.dataset = self.root / "dataset.jsonl"
        long_en = " ".join(f"word{i}" for i in range(1, 26))
        rows = [
            {
                "id": "en-1",
                "direction": "en-id",
                "category": "short",
                "source": "HELLO WORLD",
                "reference": "hello world,",
            },
            {
                "id": "en-2",
                "direction": "en-id",
                "category": "long",
                "source": long_en,
                "reference": f"{long_en},",
            },
            {
                "id": "id-1",
                "direction": "id-en",
                "category": "short",
                "source": "Selamat pagi dunia",
                "reference": "Selamat pagi dunia,",
            },
        ]
        self.dataset.write_text(
            "\n".join(json.dumps(r) for r in rows) + "\n", encoding="utf-8"
        )
        self.out_dir = self.root / "runs"

    def tearDown(self):
        self.tmp.cleanup()

    def test_single_item_protocol_and_reports(self):
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = bench.main(
                [
                    "--dataset",
                    str(self.dataset),
                    "--bin",
                    str(self.sidecar),
                    "--models-dir",
                    str(self.models_dir),
                    "--direction",
                    "both",
                    "--output-dir",
                    str(self.out_dir),
                    "--label",
                    "smoke test",
                    "--chunk-mode",
                    "fixed20",
                ]
            )
        self.assertEqual(rc, 0)
        run_dirs = list(self.out_dir.glob("translation-*-smoke-test"))
        self.assertEqual(len(run_dirs), 1)
        report_json = json.loads((run_dirs[0] / "report.json").read_text(encoding="utf-8"))
        report_md = (run_dirs[0] / "report.md").read_text(encoding="utf-8")

        self.assertIn("environment", report_json)
        self.assertEqual(set(report_json["directions"].keys()), {"en-id", "id-en"})

        en_id = report_json["directions"]["en-id"]
        self.assertEqual(en_id["count"], 2)
        self.assertIsNone(en_id["quality"]["comet"])
        self.assertEqual(en_id["quality"]["comet_note"], "comet unavailable offline")
        self.assertIn("short", en_id["quality"]["by_category"])
        self.assertIn("long", en_id["quality"]["by_category"])
        self.assertEqual(len(en_id["human_eval_samples"]), 2)
        self.assertGreater(en_id["latency"]["model_init_ms"], 10.0)
        self.assertGreater(en_id["latency"]["mean_ms"], 0.0)
        self.assertGreater(en_id["latency"]["throughput_seg_per_s"], 0.0)
        self.assertGreater(en_id["resources"]["peak_rss_mb"], 0.0)

        # Verify source normalization & translation normalization ran on en-1 and fixed20 on en-2.
        samples_by_cat = {s["category"]: s for s in en_id["human_eval_samples"]}
        self.assertEqual(samples_by_cat["short"]["hypothesis"], "hello world,")
        self.assertEqual(samples_by_cat["short"]["hypothesis"], samples_by_cat["short"]["reference"])
        self.assertEqual(en_id["quality"]["by_category"]["short"]["bleu"], 100.0)
        # 25-word segment split into 2 chunks (20 + 5), each echoing trailing comma.
        self.assertEqual(samples_by_cat["long"]["hypothesis"].count(","), 2)

        self.assertIn("en-id", report_md)
        self.assertIn("Human Eval Samples", report_md)
        self.assertIn("en-id", buf.getvalue())

    def test_batched_protocol_threads_beam_and_burst(self):
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = bench.main(
                [
                    "--dataset",
                    str(self.dataset),
                    "--bin",
                    str(self.sidecar),
                    "--models-dir",
                    str(self.models_dir),
                    "--direction",
                    "en-id",
                    "--output-dir",
                    str(self.out_dir),
                    "--label",
                    "batch2-t2",
                    "--threads",
                    "2",
                    "--batch-size",
                    "2",
                    "--beam-size",
                    "3",
                    "--chunk-mode",
                    "none",
                    "--simulate-burst-ms",
                    "5",
                ]
            )
        self.assertEqual(rc, 0)
        run_dirs = list(self.out_dir.glob("translation-*-batch2-t2"))
        self.assertEqual(len(run_dirs), 1)
        report = json.loads((run_dirs[0] / "report.json").read_text(encoding="utf-8"))
        en_id = report["directions"]["en-id"]
        samples_by_cat = {s["category"]: s for s in en_id["human_eval_samples"]}
        # Mock sidecar encodes passed beam_size and threads in output text.
        self.assertTrue(samples_by_cat["short"]["hypothesis"].startswith("[b3] [t2] hello world,"))
        # chunk_mode=none sends 25-word segment as a single chunk (one comma).
        self.assertEqual(samples_by_cat["long"]["hypothesis"].count(","), 1)
        # Second segment arrived at 5ms while first took ~10ms, so queue_wait_p95 > 0.
        self.assertGreater(en_id["latency"]["queue_wait_p95_ms"], 0.0)


if __name__ == "__main__":
    unittest.main()
