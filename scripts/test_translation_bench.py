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
import os
import sys
import time

args = sys.argv[1:]
threads = None
if "--threads" in args:
    threads = int(args[args.index("--threads") + 1])
req_log = os.environ.get("MOCK_REQUEST_LOG")

# Optional delay to keep init_ms measurable.
time.sleep(0.02)
sys.stderr.write(f"santhra-translate ready: mock (threads={threads})\\n")
sys.stderr.flush()

def translate_text(text, beam_size=None, no_repeat_ngram_size=None, repetition_penalty=None):
    # Echo back with a slight delay and testable duplicate punctuation / spacing.
    time.sleep(0.01)
    prefix = f"[b{beam_size}] " if beam_size is not None else ""
    if threads is not None:
        prefix += f"[t{threads}] "
    if no_repeat_ngram_size is not None:
        prefix += f"[n{no_repeat_ngram_size}] "
    if repetition_penalty is not None:
        prefix += f"[r{repetition_penalty}] "
    return f"  {prefix}{text},,  "

for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    req = json.loads(line)
    if req_log:
        with open(req_log, "a", encoding="utf-8") as fh:
            fh.write(json.dumps(req) + "\\n")
    beam = req.get("beam_size")
    nrn = req.get("no_repeat_ngram_size")
    rp = req.get("repetition_penalty")
    if "texts" in req:
        out = [translate_text(t, beam, nrn, rp) for t in req["texts"]]
        resp = {"id": req["id"], "texts": out, "error": None}
    else:
        resp = {"id": req["id"], "text": translate_text(req["text"], beam, nrn, rp), "error": None}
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

    def test_segmenter_normalize_preserves_acronyms_and_lowercases_all_caps(self):
        for acronym in ("API", "CPU", "HTTP/2", "SQL", "TCP/UDP"):
            self.assertEqual(bench.normalize_source_for_mt_v2(acronym), acronym)
        self.assertEqual(
            bench.normalize_source_for_mt_v2("The Yellow Lamps"),
            "The Yellow Lamps",
        )
        self.assertEqual(
            bench.normalize_source_for_mt_v2("THE YELLOW LAMPS WOULD LIGHT UP"),
            "the yellow lamps would light up",
        )
        # Single long all-caps word stays untouched because word_count < 2.
        self.assertEqual(bench.normalize_source_for_mt_v2("SUPERLONGWORD"), "SUPERLONGWORD")
        # prepare_chunks uses v2 for segmenter and keeps v1 for fixed20.
        self.assertEqual(bench.prepare_chunks("API", "segmenter"), ["API"])
        self.assertEqual(bench.prepare_chunks("API", "fixed20"), ["api"])

    def test_segmenter_splits_id_en_conv_01_and_wrapping_punct(self):
        conv_01 = (
            "Eh, nanti sore jadi makan bareng nggak? "
            "Kalau hujan, kita cari tempat yang dekat stasiun aja biar nggak basah kuyup."
        )
        self.assertEqual(
            bench.prepare_chunks(conv_01, "segmenter"),
            [
                "Eh, nanti sore jadi makan bareng nggak?",
                "Kalau hujan, kita cari tempat yang dekat stasiun aja biar nggak basah kuyup.",
            ],
        )
        self.assertEqual(
            bench.split_segmenter('He said "Stop!" Then he left.'),
            ['He said "Stop!"', "Then he left."],
        )
        self.assertEqual(
            bench.split_segmenter("(Wait.) Okay then."),
            ["(Wait.)", "Okay then."],
        )

    def test_segmenter_preserves_abbreviations_times_versions_and_ellipsis(self):
        single = "Dr. Smith arrived at 14.00 with v1.0.0."
        self.assertEqual(bench.split_segmenter(single), [single])

        abbrevs = (
            "Mr. and Mrs. Lee vs. Prof. Tan, e.g. at 9 a.m. or 5 p.m. "
            "for Rp. 10.000, No. 3, etc. are here."
        )
        self.assertEqual(bench.split_segmenter(abbrevs), [abbrevs])

        tech = "We use HTTP/2 over TLS 1.3 and pi is 3.14 today."
        self.assertEqual(bench.split_segmenter(tech), [tech])

        self.assertEqual(
            bench.split_segmenter("Wait... and then we left."),
            ["Wait... and then we left."],
        )
        self.assertEqual(
            bench.split_segmenter("Wait... Then we left."),
            ["Wait...", "Then we left."],
        )
        self.assertEqual(
            bench.split_segmenter("Satu\u2026 dua tiga."),
            ["Satu\u2026 dua tiga."],
        )
        self.assertEqual(
            bench.split_segmenter("Satu\u2026 Dua tiga."),
            ["Satu\u2026", "Dua tiga."],
        )

    def test_segmenter_splits_long_clauses_without_orphan_tail(self):
        short_26 = (
            "When the deployment finished after midnight on Friday morning, the engineers "
            "carefully checked every dashboard and log stream to verify latency remained "
            "stable across all regions."
        )
        self.assertEqual(len(bench.split_segmenter(short_26)), 1)

        longer = (
            "When the deployment finally finished after midnight on Friday morning following "
            "a long rollback review, the engineers carefully checked every dashboard and log "
            "stream to verify latency remained stable across all production regions worldwide."
        )
        chunks = bench.split_segmenter(longer)
        self.assertEqual(len(chunks), 2)
        self.assertTrue(chunks[0].endswith(","))
        for chunk in chunks:
            count = len(chunk.split())
            self.assertGreaterEqual(count, 5)
            self.assertLessEqual(count, 28)
        self.assertEqual(" ".join(chunks), longer)

        # 30 words total with comma only at word 28 (would leave 2-word orphan tail).
        late_comma = (
            "one two three four five six seven eight nine ten eleven twelve thirteen "
            "fourteen fifteen sixteen seventeen eighteen nineteen twenty twentyone "
            "twentytwo twentythree twentyfour twentyfive twentysix twentyseven "
            "twentyeight, twentynine thirty"
        )
        late_chunks = bench.split_segmenter(late_comma, 28)
        self.assertEqual([len(c.split()) for c in late_chunks], [15, 15])

    def test_segmenter_conjunctions_balanced_and_edge_cases(self):
        en = (
            "we walked through the crowded market looking for fresh vegetables and warm "
            "bread because the guests were arriving early in the evening and we had "
            "nothing ready to serve on the table tonight"
        )
        en_chunks = bench.split_segmenter(en, 20)
        self.assertEqual(len(en_chunks), 2)
        self.assertTrue(en_chunks[1].startswith("because "))
        self.assertEqual(" ".join(en_chunks), en)

        id_text = (
            "kami tadi sudah menunggu cukup lama di depan stasiun sambil minum kopi hangat "
            "karena kereta dari arah timur mengalami keterlambatan yang cukup parah akibat "
            "gangguan sinyal di jalur utama"
        )
        id_chunks = bench.split_segmenter(id_text, 20)
        self.assertEqual(len(id_chunks), 2)
        self.assertTrue(id_chunks[1].startswith("karena "))
        self.assertEqual(" ".join(id_chunks), id_text)

        for total in (21, 29, 36, 42, 57, 70):
            text = " ".join(f"w{n}" for n in range(1, total + 1))
            for max_words in (20, 28, 30):
                chunks = bench.split_segmenter(text, max_words)
                self.assertEqual(" ".join(chunks), text)
                for chunk in chunks:
                    count = len(chunk.split())
                    self.assertLessEqual(count, max_words)
                    if total > max_words:
                        self.assertGreaterEqual(count, 5)

        self.assertEqual(bench.split_segmenter("   \t\n ", 28), [])
        self.assertEqual(bench.split_segmenter("  one two  ", 0), ["one two"])
        self.assertEqual(bench.prepare_chunks("  one two  ", "segmenter", 0), ["one two"])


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

    def test_segmenter_and_decode_flags_forwarded_to_sidecar(self):
        dataset = self.root / "seg_dataset.jsonl"
        conv_01 = (
            "Eh, nanti sore jadi makan bareng nggak? "
            "Kalau hujan, kita cari tempat yang dekat stasiun aja biar nggak basah kuyup."
        )
        dataset.write_text(
            json.dumps(
                {
                    "id": "id-en-conv-01",
                    "direction": "id-en",
                    "category": "everyday_conversation",
                    "source": conv_01,
                    "reference": conv_01,
                }
            )
            + "\n",
            encoding="utf-8",
        )

        old_log = os.environ.get("MOCK_REQUEST_LOG")
        for batch_size, label in ((1, "seg-b1"), (2, "seg-b2")):
            req_log = self.root / f"{label}.jsonl"
            os.environ["MOCK_REQUEST_LOG"] = str(req_log)
            try:
                buf = io.StringIO()
                with contextlib.redirect_stdout(buf):
                    rc = bench.main(
                        [
                            "--dataset",
                            str(dataset),
                            "--bin",
                            str(self.sidecar),
                            "--models-dir",
                            str(self.models_dir),
                            "--direction",
                            "id-en",
                            "--output-dir",
                            str(self.out_dir),
                            "--label",
                            label,
                            "--chunk-mode",
                            "segmenter",
                            "--batch-size",
                            str(batch_size),
                            "--beam-size",
                            "2",
                            "--no-repeat-ngram",
                            "3",
                            "--repetition-penalty",
                            "1.05",
                        ]
                    )
            finally:
                if old_log is None:
                    os.environ.pop("MOCK_REQUEST_LOG", None)
                else:
                    os.environ["MOCK_REQUEST_LOG"] = old_log

            self.assertEqual(rc, 0)
            run_dir = next(self.out_dir.glob(f"translation-*-{label}"))
            report = json.loads((run_dir / "report.json").read_text(encoding="utf-8"))
            report_md = (run_dir / "report.md").read_text(encoding="utf-8")

            opts = report["environment"]["cli_options"]
            self.assertEqual(opts["chunk_mode"], "segmenter")
            self.assertEqual(opts["chunk_words"], 28)
            self.assertEqual(opts["no_repeat_ngram"], 3)
            self.assertEqual(opts["repetition_penalty"], 1.05)
            self.assertIn("no_repeat_ngram=`3`", report_md)
            self.assertIn("repetition_penalty=`1.05`", report_md)

            reqs = [json.loads(line) for line in req_log.read_text(encoding="utf-8").splitlines()]
            if batch_size == 1:
                self.assertEqual(len(reqs), 2)
                self.assertTrue(all("text" in r and "texts" not in r for r in reqs))
            else:
                self.assertEqual(len(reqs), 1)
                self.assertEqual(len(reqs[0]["texts"]), 2)
            for req in reqs:
                self.assertEqual(req["beam_size"], 2)
                self.assertEqual(req["no_repeat_ngram_size"], 3)
                self.assertEqual(req["repetition_penalty"], 1.05)

            sample = report["directions"]["id-en"]["human_eval_samples"][0]
            self.assertIn("[b2] [n3] [r1.05]", sample["hypothesis"])

    def test_build_partial_prefixes_and_batch_size_distribution(self):
        self.assertEqual(bench.build_partial_prefixes("   ", "fixed20"), [])
        self.assertEqual(
            bench.build_partial_prefixes("HELLO WORLD", "fixed20"),
            ["hello", "hello world"],
        )
        self.assertEqual(
            bench.build_partial_prefixes("API calls fast", "segmenter"),
            ["API", "API calls"],
        )
        self.assertEqual(
            bench.build_partial_prefixes("API CALLS FAST", "segmenter"),
            ["api", "api calls"],
        )
        long_50 = " ".join(f"w{i}" for i in range(1, 51))
        prefixes = bench.build_partial_prefixes(long_50, "fixed20")
        self.assertEqual(len(prefixes), 2)
        self.assertEqual([len(p.split()) for p in prefixes], [20, 20])
        long_25 = " ".join(f"w{i}" for i in range(1, 26))
        self.assertEqual([len(p.split()) for p in bench.build_partial_prefixes(long_25, "fixed20")], [10, 19])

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
                    "std-dist",
                    "--chunk-mode",
                    "fixed20",
                    "--batch-size",
                    "2",
                ]
            )
        self.assertEqual(rc, 0)
        run_dir = next(self.out_dir.glob("translation-*-std-dist"))
        report = json.loads((run_dir / "report.json").read_text(encoding="utf-8"))
        report_md = (run_dir / "report.md").read_text(encoding="utf-8")
        en_id = report["directions"]["en-id"]
        self.assertEqual(en_id["scenario"], "standard")
        self.assertNotIn("streaming", en_id)
        self.assertNotIn("saturation", en_id)
        # Sequential mode batches chunks per segment: en-1 (1 chunk) + en-2 (2 chunks).
        self.assertEqual(en_id["batch_size_distribution"], {"1": 1, "2": 1})
        lat = en_id["latency"]
        self.assertEqual(lat["e2e_p50_ms"], lat["p50_ms"])
        self.assertEqual(lat["e2e_p95_ms"], lat["p95_ms"])
        self.assertIn("inference_p50_ms", lat)
        self.assertIn("inference_p95_ms", lat)
        self.assertIn("queue_wait_p50_ms", lat)
        self.assertIn("scenario=`standard`", report_md)
        self.assertIn("Batch Size Distribution", report_md)
        self.assertIn("`1`: 1, `2`: 1", report_md)

    def test_streaming_scenario_partials_stale_drop_and_final_quality(self):
        old_log = os.environ.get("MOCK_REQUEST_LOG")
        for label, extra_args in (
            ("stream-default", []),
            ("stream-burst0", ["--simulate-burst-ms", "0"]),
        ):
            req_log = self.root / f"{label}.jsonl"
            os.environ["MOCK_REQUEST_LOG"] = str(req_log)
            try:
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
                            label,
                            "--scenario",
                            "streaming",
                            "--chunk-mode",
                            "none",
                            "--batch-size",
                            "2",
                            "--beam-size",
                            "3",
                            "--no-repeat-ngram",
                            "3",
                            "--repetition-penalty",
                            "1.05",
                            *extra_args,
                        ]
                    )
            finally:
                if old_log is None:
                    os.environ.pop("MOCK_REQUEST_LOG", None)
                else:
                    os.environ["MOCK_REQUEST_LOG"] = old_log

            self.assertEqual(rc, 0)
            run_dir = next(self.out_dir.glob(f"translation-*-{label}"))
            report = json.loads((run_dir / "report.json").read_text(encoding="utf-8"))
            report_md = (run_dir / "report.md").read_text(encoding="utf-8")
            en_id = report["directions"]["en-id"]

            self.assertEqual(en_id["scenario"], "streaming")
            self.assertEqual(en_id["count"], 2)
            stream = en_id["streaming"]
            self.assertEqual(stream["partials_generated"], 4)
            self.assertEqual(
                stream["partials_executed"] + stream["partials_dropped_stale"],
                stream["partials_generated"],
            )
            if label == "stream-burst0":
                self.assertEqual(stream["partials_executed"], 0)
                self.assertEqual(stream["partials_dropped_stale"], 4)
            else:
                self.assertGreaterEqual(stream["partials_executed"], 1)

            reqs = [json.loads(line) for line in req_log.read_text(encoding="utf-8").splitlines()]
            partial_reqs = [r for r in reqs if "text" in r and "texts" not in r]
            final_reqs = [r for r in reqs if "texts" in r]
            self.assertEqual(len(partial_reqs), stream["partials_executed"])
            for r in partial_reqs:
                self.assertEqual(r["beam_size"], 1)
                self.assertNotIn("no_repeat_ngram_size", r)
                self.assertNotIn("repetition_penalty", r)
            self.assertGreaterEqual(len(final_reqs), 1)
            for r in final_reqs:
                self.assertEqual(r["beam_size"], 3)
                self.assertEqual(r["no_repeat_ngram_size"], 3)
                self.assertEqual(r["repetition_penalty"], 1.05)

            samples_by_cat = {s["category"]: s for s in en_id["human_eval_samples"]}
            self.assertEqual(
                samples_by_cat["short"]["hypothesis"],
                "[b3] [n3] [r1.05] hello world,",
            )
            self.assertIn("scenario=`streaming`", report_md)
            self.assertIn("Streaming Metrics", report_md)
            self.assertIn("Batch Size Distribution", report_md)

    def test_saturation_scenario_bounded_queue_recovery_and_drops(self):
        for total, label, expected_dropped, expected_recovered, expected_peak in (
            (55, "sat-55", 7, 32, 32),
            (24, "sat-24", 0, 8, 8),
        ):
            dataset = self.root / f"{label}.jsonl"
            rows = [
                {
                    "id": f"s-{i}",
                    "direction": "en-id",
                    "category": "burst",
                    "source": f"hello world {i}",
                    "reference": f"hello world {i},",
                }
                for i in range(total)
            ]
            dataset.write_text(
                "\n".join(json.dumps(r) for r in rows) + "\n", encoding="utf-8"
            )
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                rc = bench.main(
                    [
                        "--dataset",
                        str(dataset),
                        "--bin",
                        str(self.sidecar),
                        "--models-dir",
                        str(self.models_dir),
                        "--direction",
                        "en-id",
                        "--output-dir",
                        str(self.out_dir),
                        "--label",
                        label,
                        "--scenario",
                        "saturation",
                        "--batch-size",
                        "4",
                        "--chunk-mode",
                        "none",
                    ]
                )
            self.assertEqual(rc, 0)
            run_dir = next(self.out_dir.glob(f"translation-*-{label}"))
            report = json.loads((run_dir / "report.json").read_text(encoding="utf-8"))
            report_md = (run_dir / "report.md").read_text(encoding="utf-8")
            en_id = report["directions"]["en-id"]

            self.assertEqual(en_id["scenario"], "saturation")
            sat = en_id["saturation"]
            self.assertEqual(sat["admission_capacity"], 16)
            self.assertEqual(sat["deferred_capacity"], 32)
            self.assertEqual(sat["effective_burst_ms"], 0.0)
            self.assertEqual(sat["submitted_finals"], total)
            self.assertEqual(sat["queue_saturations"], total - 16)
            self.assertEqual(sat["peak_deferred_depth"], expected_peak)
            self.assertEqual(sat["dropped_finals"], expected_dropped)
            self.assertEqual(sat["recovered_finals"], expected_recovered)
            self.assertEqual(sat["completed_finals"], total - expected_dropped)
            self.assertEqual(en_id["count"], total - expected_dropped)

            dist = en_id["batch_size_distribution"]
            self.assertIn("4", dist)
            self.assertEqual(sum(int(k) * v for k, v in dist.items()), sat["completed_finals"])

            lat = en_id["latency"]
            self.assertGreater(lat["queue_wait_p50_ms"], 0.0)
            self.assertGreaterEqual(lat["queue_wait_p95_ms"], lat["queue_wait_p50_ms"])
            self.assertGreaterEqual(lat["e2e_p95_ms"], lat["e2e_p50_ms"])
            self.assertGreater(lat["throughput_seg_per_s"], 0.0)
            self.assertGreater(en_id["resources"]["peak_rss_mb"], 0.0)

            self.assertIn("scenario=`saturation`", report_md)
            self.assertIn("Saturation Metrics", report_md)
            self.assertIn("Batch Size Distribution", report_md)


if __name__ == "__main__":
    unittest.main()
