#!/usr/bin/env python3
"""Convert Helsinki-NLP OPUS-MT models to CTranslate2 int8, validate, and optionally upload to HF.

Produces the same artifact layout, provenance README, and attribution credit as
`sankity/opus-mt-en-id-ct2-int8` and `sankity/opus-mt-id-en-ct2-int8`, plus a JSON manifest
with exact commit SHAs, byte sizes, and SHA-256 digests for `crates/santhra-models/src/lib.rs`.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import shutil
import statistics
import time
import urllib.request
from dataclasses import dataclass
from pathlib import Path


@dataclass(frozen=True)
class ModelSpec:
    model_id: str
    label: str
    upstream: str
    source: str
    target: str
    source_name: str
    target_name: str
    rust_language: str
    language_support: str
    target_prefix: str | None
    hf_license: str
    catalog_license: str
    smoke_inputs: tuple[str, ...]
    script_check: str | None = None  # "cjk", "ja", "hi", "ru", "latin"
    quantization: str = "int8"


SPECS: tuple[ModelSpec, ...] = (
    ModelSpec(
        model_id="opus-mt-en-zh-ct2-int8",
        label="Opus-MT EN→ZH (CT2 int8)",
        upstream="Helsinki-NLP/opus-mt-en-zh",
        source="en",
        target="zh",
        source_name="English",
        target_name="Mandarin Chinese",
        rust_language="Language::English",
        language_support="english",
        target_prefix=">>cmn_Hans<<",
        hf_license="apache-2.0",
        catalog_license="Apache-2.0 / CC BY 4.0 attribution",
        smoke_inputs=(
            "Good morning, how are you today?",
            "Please check the settings before starting the recording.",
            "The meeting starts at three o'clock this afternoon.",
            "Thank you very much for your help.",
            "We need to finish this report before tomorrow.",
        ),
        script_check="cjk",
    ),
    ModelSpec(
        model_id="opus-mt-zh-en-ct2-int8",
        label="Opus-MT ZH→EN (CT2 int8)",
        upstream="Helsinki-NLP/opus-mt-zh-en",
        source="zh",
        target="en",
        source_name="Mandarin Chinese",
        target_name="English",
        rust_language="Language::Chinese",
        language_support="chinese",
        target_prefix=None,
        hf_license="cc-by-4.0",
        catalog_license="CC BY 4.0 attribution",
        smoke_inputs=(
            "早上好，你今天怎么样？",
            "开始录音前请检查设置。",
            "会议将在今天下午三点开始。",
            "非常感谢你的帮助。",
            "我们需要在明天之前完成这份报告。",
        ),
        script_check="latin",
    ),
    ModelSpec(
        model_id="opus-mt-en-es-ct2-int8",
        label="Opus-MT EN→ES (CT2 int8)",
        upstream="Helsinki-NLP/opus-mt-en-es",
        source="en",
        target="es",
        source_name="English",
        target_name="Spanish",
        rust_language="Language::English",
        language_support="english",
        target_prefix=None,
        hf_license="apache-2.0",
        catalog_license="Apache-2.0 / CC BY 4.0 attribution",
        smoke_inputs=(
            "Good morning, how are you today?",
            "Please check the settings before starting the recording.",
            "The meeting starts at three o'clock this afternoon.",
            "Thank you very much for your help.",
            "We need to finish this report before tomorrow.",
        ),
        script_check="latin",
    ),
    ModelSpec(
        model_id="opus-mt-es-en-ct2-int8",
        label="Opus-MT ES→EN (CT2 int8)",
        upstream="Helsinki-NLP/opus-mt-es-en",
        source="es",
        target="en",
        source_name="Spanish",
        target_name="English",
        rust_language="Language::Multilingual",
        language_support="spanish",
        target_prefix=None,
        hf_license="apache-2.0",
        catalog_license="Apache-2.0 / CC BY 4.0 attribution",
        smoke_inputs=(
            "Buenos días, ¿cómo estás hoy?",
            "Por favor revisa la configuración antes de iniciar la grabación.",
            "La reunión comienza a las tres de la tarde.",
            "Muchas gracias por tu ayuda.",
            "Necesitamos terminar este informe antes de mañana.",
        ),
        script_check="latin",
    ),
    ModelSpec(
        model_id="opus-mt-en-hi-ct2-int8",
        label="Opus-MT EN→HI (CT2 int8)",
        upstream="Helsinki-NLP/opus-mt-en-hi",
        source="en",
        target="hi",
        source_name="English",
        target_name="Hindi",
        rust_language="Language::English",
        language_support="english",
        target_prefix=None,
        hf_license="apache-2.0",
        catalog_license="Apache-2.0 / CC BY 4.0 attribution",
        smoke_inputs=(
            "Good morning, how are you today?",
            "Please check the settings before starting the recording.",
            "The meeting starts at three o'clock this afternoon.",
            "Thank you very much for your help.",
            "We need to finish this report before tomorrow.",
        ),
        script_check="hi",
    ),
    ModelSpec(
        model_id="opus-mt-hi-en-ct2-int8",
        label="Opus-MT HI→EN (CT2 int8)",
        upstream="Helsinki-NLP/opus-mt-hi-en",
        source="hi",
        target="en",
        source_name="Hindi",
        target_name="English",
        rust_language="Language::Multilingual",
        language_support="hindi",
        target_prefix=None,
        hf_license="apache-2.0",
        catalog_license="Apache-2.0 / CC BY 4.0 attribution",
        smoke_inputs=(
            "सुप्रभात, आज आप कैसे हैं?",
            "रिकॉर्डिंग शुरू करने से पहले कृपया सेटिंग्स जांच लें।",
            "बैठक आज दोपहर तीन बजे शुरू होगी।",
            "आपकी मदद के लिए बहुत धन्यवाद।",
            "हमें कल से पहले यह रिपोर्ट पूरी करनी है।",
        ),
        script_check="latin",
    ),
    ModelSpec(
        model_id="opus-mt-en-fr-ct2-int8",
        label="Opus-MT EN→FR (CT2 int8)",
        upstream="Helsinki-NLP/opus-mt-en-fr",
        source="en",
        target="fr",
        source_name="English",
        target_name="French",
        rust_language="Language::English",
        language_support="english",
        target_prefix=None,
        hf_license="apache-2.0",
        catalog_license="Apache-2.0 / CC BY 4.0 attribution",
        smoke_inputs=(
            "Good morning, how are you today?",
            "Please check the settings before starting the recording.",
            "The meeting starts at three o'clock this afternoon.",
            "Thank you very much for your help.",
            "We need to finish this report before tomorrow.",
        ),
        script_check="latin",
    ),
    ModelSpec(
        model_id="opus-mt-fr-en-ct2-int8",
        label="Opus-MT FR→EN (CT2 int8)",
        upstream="Helsinki-NLP/opus-mt-fr-en",
        source="fr",
        target="en",
        source_name="French",
        target_name="English",
        rust_language="Language::Multilingual",
        language_support="french",
        target_prefix=None,
        hf_license="apache-2.0",
        catalog_license="Apache-2.0 / CC BY 4.0 attribution",
        smoke_inputs=(
            "Bonjour, comment allez-vous aujourd'hui ?",
            "Veuillez vérifier les paramètres avant de démarrer l'enregistrement.",
            "La réunion commence à quinze heures cet après-midi.",
            "Merci beaucoup pour votre aide.",
            "Nous devons terminer ce rapport avant demain.",
        ),
        script_check="latin",
    ),
    ModelSpec(
        model_id="opus-mt-en-de-ct2-int8",
        label="Opus-MT EN→DE (CT2 int8)",
        upstream="Helsinki-NLP/opus-mt-en-de",
        source="en",
        target="de",
        source_name="English",
        target_name="German",
        rust_language="Language::English",
        language_support="english",
        target_prefix=None,
        hf_license="cc-by-4.0",
        catalog_license="CC BY 4.0 attribution",
        smoke_inputs=(
            "Good morning, how are you today?",
            "Please check the settings before starting the recording.",
            "The meeting starts at three o'clock this afternoon.",
            "Thank you very much for your help.",
            "We need to finish this report before tomorrow.",
        ),
        script_check="latin",
    ),
    ModelSpec(
        model_id="opus-mt-de-en-ct2-int8",
        label="Opus-MT DE→EN (CT2 int8)",
        upstream="Helsinki-NLP/opus-mt-de-en",
        source="de",
        target="en",
        source_name="German",
        target_name="English",
        rust_language="Language::Multilingual",
        language_support="german",
        target_prefix=None,
        hf_license="apache-2.0",
        catalog_license="Apache-2.0 / CC BY 4.0 attribution",
        smoke_inputs=(
            "Guten Morgen, wie geht es Ihnen heute?",
            "Bitte überprüfen Sie die Einstellungen, bevor Sie die Aufnahme starten.",
            "Das Treffen beginnt heute Nachmittag um drei Uhr.",
            "Vielen Dank für Ihre Hilfe.",
            "Wir müssen diesen Bericht vor morgen fertigstellen.",
        ),
        script_check="latin",
    ),
    ModelSpec(
        model_id="opus-mt-en-ja-ct2-int8",
        label="Opus-MT EN→JA (CT2 int8)",
        upstream="Helsinki-NLP/opus-tatoeba-en-ja",
        source="en",
        target="ja",
        source_name="English",
        target_name="Japanese",
        rust_language="Language::English",
        language_support="english",
        target_prefix=None,
        hf_license="apache-2.0",
        catalog_license="Apache-2.0 / CC BY 4.0 attribution",
        smoke_inputs=(
            "Good morning, how are you today?",
            "Please check the settings before starting the recording.",
            "The meeting starts at three o'clock this afternoon.",
            "Thank you very much for your help.",
            "We need to finish this report before tomorrow.",
        ),
        script_check="ja",
        quantization="int8_float32",
    ),
    ModelSpec(
        model_id="opus-mt-ja-en-ct2-int8",
        label="Opus-MT JA→EN (CT2 int8)",
        upstream="Helsinki-NLP/opus-mt-ja-en",
        source="ja",
        target="en",
        source_name="Japanese",
        target_name="English",
        rust_language="Language::Multilingual",
        language_support="japanese",
        target_prefix=None,
        hf_license="apache-2.0",
        catalog_license="Apache-2.0 / CC BY 4.0 attribution",
        smoke_inputs=(
            "おはようございます、今日の調子はいかがですか。",
            "録音を開始する前に設定を確認してください。",
            "会議は今日の午後三時に始まります。",
            "ご協力ありがとうございます。",
            "明日までにこの報告書を終わらせる必要があります。",
        ),
        script_check="latin",
    ),
    ModelSpec(
        model_id="opus-mt-en-pt-ct2-int8",
        label="Opus-MT EN→PT (CT2 int8)",
        upstream="Helsinki-NLP/opus-mt-en-ROMANCE",
        source="en",
        target="pt",
        source_name="English",
        target_name="Portuguese",
        rust_language="Language::English",
        language_support="english",
        target_prefix=">>pt<<",
        hf_license="apache-2.0",
        catalog_license="Apache-2.0 / CC BY 4.0 attribution",
        smoke_inputs=(
            "Good morning, how are you today?",
            "Please check the settings before starting the recording.",
            "The meeting starts at three o'clock this afternoon.",
            "Thank you very much for your help.",
            "We need to finish this report before tomorrow.",
        ),
        script_check="latin",
    ),
    ModelSpec(
        model_id="opus-mt-pt-en-ct2-int8",
        label="Opus-MT PT→EN (CT2 int8)",
        upstream="Helsinki-NLP/opus-mt-ROMANCE-en",
        source="pt",
        target="en",
        source_name="Portuguese",
        target_name="English",
        rust_language="Language::Multilingual",
        language_support="portuguese",
        target_prefix=None,
        hf_license="apache-2.0",
        catalog_license="Apache-2.0 / CC BY 4.0 attribution",
        smoke_inputs=(
            "Bom dia, como você está hoje?",
            "Por favor, verifique as configurações antes de iniciar a gravação.",
            "A reunião começa às três horas desta tarde.",
            "Muito obrigado pela sua ajuda.",
            "Precisamos terminar este relatório antes de amanhã.",
        ),
        script_check="latin",
    ),
    ModelSpec(
        model_id="opus-mt-en-ru-ct2-int8",
        label="Opus-MT EN→RU (CT2 int8)",
        upstream="Helsinki-NLP/opus-mt-en-ru",
        source="en",
        target="ru",
        source_name="English",
        target_name="Russian",
        rust_language="Language::English",
        language_support="english",
        target_prefix=None,
        hf_license="apache-2.0",
        catalog_license="Apache-2.0 / CC BY 4.0 attribution",
        smoke_inputs=(
            "Good morning, how are you today?",
            "Please check the settings before starting the recording.",
            "The meeting starts at three o'clock this afternoon.",
            "Thank you very much for your help.",
            "We need to finish this report before tomorrow.",
        ),
        script_check="ru",
    ),
    ModelSpec(
        model_id="opus-mt-ru-en-ct2-int8",
        label="Opus-MT RU→EN (CT2 int8)",
        upstream="Helsinki-NLP/opus-mt-ru-en",
        source="ru",
        target="en",
        source_name="Russian",
        target_name="English",
        rust_language="Language::Multilingual",
        language_support="russian",
        target_prefix=None,
        hf_license="cc-by-4.0",
        catalog_license="CC BY 4.0 attribution",
        smoke_inputs=(
            "Доброе утро, как у вас дела сегодня?",
            "Пожалуйста, проверьте настройки перед началом записи.",
            "Встреча начнётся сегодня в три часа дня.",
            "Большое спасибо за вашу помощь.",
            "Нам нужно закончить этот отчёт до завтра.",
        ),
        script_check="latin",
    ),
)

ARTIFACT_ORDER = (
    "model.bin",
    "source.spm",
    "target.spm",
    "shared_vocabulary.json",
    "source_vocabulary.json",
    "target_vocabulary.json",
    "vocab.json",
    "config.json",
)


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        while chunk := fh.read(65536):
            h.update(chunk)
    return h.hexdigest()


def fetch_upstream_provenance(upstream: str) -> tuple[str | None, str | None, str]:
    url = f"https://huggingface.co/{upstream}/raw/main/README.md"
    try:
        req = urllib.request.Request(url, headers={"User-Agent": "santhra-convert-opus-mt"})
        with urllib.request.urlopen(req, timeout=20) as resp:
            readme = resp.read().decode("utf-8", "ignore")
    except Exception:
        return None, None, "transformer"
    zip_match = re.search(
        r"\[([^\]]+\.zip)\]\((https://object\.pouta\.csc\.fi/[^)]+\.zip)\)",
        readme,
    )
    arch_match = re.search(r"^\*\s*model:\s*(.+)$", readme, re.MULTILINE)
    arch = arch_match.group(1).strip() if arch_match else "transformer"
    if zip_match:
        return zip_match.group(1), zip_match.group(2), arch
    return None, None, arch


def verify_script(outputs: list[str], check: str | None) -> None:
    joined = " ".join(outputs)
    if not joined.strip():
        raise RuntimeError("smoke test produced empty translation output")
    if check == "cjk":
        if not any("\u4e00" <= ch <= "\u9fff" for ch in joined):
            raise RuntimeError(f"expected Chinese characters in output, got: {outputs!r}")
    elif check == "ja":
        if not any(
            ("\u3040" <= ch <= "\u30ff") or ("\u4e00" <= ch <= "\u9fff") for ch in joined
        ):
            raise RuntimeError(f"expected Japanese characters in output, got: {outputs!r}")
    elif check == "hi":
        if not any("\u0900" <= ch <= "\u097f" for ch in joined):
            raise RuntimeError(f"expected Devanagari characters in output, got: {outputs!r}")
    elif check == "ru":
        if not any("\u0400" <= ch <= "\u04ff" for ch in joined):
            raise RuntimeError(f"expected Cyrillic characters in output, got: {outputs!r}")
    elif check == "latin":
        if not any(("a" <= ch.lower() <= "z") for ch in joined):
            raise RuntimeError(f"expected Latin characters in output, got: {outputs!r}")


def smoke_test(model_dir: Path, spec: ModelSpec) -> tuple[list[str], float, float]:
    import ctranslate2
    import sentencepiece as spm

    src_sp = spm.SentencePieceProcessor(model_file=str(model_dir / "source.spm"))
    tgt_sp = spm.SentencePieceProcessor(model_file=str(model_dir / "target.spm"))
    translator = ctranslate2.Translator(str(model_dir), inter_threads=1, intra_threads=4)

    outputs: list[str] = []
    latencies_ms: list[float] = []
    for sentence in spec.smoke_inputs:
        tokens = src_sp.encode(sentence, out_type=str)
        if spec.target_prefix:
            tokens = [spec.target_prefix, *tokens]
        tokens.append("</s>")
        t0 = time.perf_counter()
        result = translator.translate_batch([tokens], beam_size=1)[0].hypotheses[0]
        latencies_ms.append((time.perf_counter() - t0) * 1000.0)
        outputs.append(tgt_sp.decode(result).strip())

    verify_script(outputs, spec.script_check)
    mean_ms = statistics.mean(latencies_ms)
    sorted_lat = sorted(latencies_ms)
    p95_ms = sorted_lat[min(len(sorted_lat) - 1, int(round(0.95 * (len(sorted_lat) - 1))))]
    return outputs, mean_ms, p95_ms


def render_readme(
    spec: ModelSpec,
    files: list[dict[str, object]],
    ct2_version: str,
    zip_name: str | None,
    zip_url: str | None,
    arch: str,
    mean_ms: float,
    p95_ms: float,
    sample_in: str,
    sample_out: str,
) -> str:
    prefix_note = (
        f"target language prefix token `{spec.target_prefix}` prepended before source SentencePiece tokens"
        if spec.target_prefix
        else "no target prefix"
    )
    if spec.hf_license == "apache-2.0":
        license_para = (
            "The Helsinki-NLP model card declares **Apache-2.0**. The OPUS-MT project also describes its\n"
            "public models as **CC BY 4.0**; this discrepancy is recorded rather than silently resolved.\n"
            "Attribution: **OPUS-MT by the University of Helsinki** (CC BY 4.0 where applicable)."
        )
    else:
        license_para = (
            "The Helsinki-NLP model card declares **CC BY 4.0**.\n"
            "Attribution: **OPUS-MT by the University of Helsinki** (CC BY 4.0)."
        )

    provenance_lines = [
        f"- Upstream checkpoint: https://huggingface.co/{spec.upstream}",
    ]
    if zip_name and zip_url:
        provenance_lines.append(f"- OPUS-MT model: `{zip_name}` (`{arch}`)")
        provenance_lines.append(f"- OPUS-MT source: {zip_url}")
    else:
        provenance_lines.append(f"- OPUS-MT architecture: `{arch}`")
    provenance_lines.append(
        f"- Conversion tool: `ct2-transformers-converter` from CTranslate2 {ct2_version}"
    )
    provenance_lines.append("- Conversion command:")

    table_rows = "\n".join(
        f"| `{item['name']}` | {item['bytes']} | `{item['sha256']}` |" for item in files
    )

    return f"""---
tags:
- translation
- opus-mt
- ctranslate2
- int8
license: {spec.hf_license}
---

# {spec.model_id}

{spec.source_name} → {spec.target_name} translation model in CTranslate2 int8 format, converted from the
`{spec.upstream}` checkpoint (OPUS-MT `{arch}`, SentencePiece).

This is a converted artifact of the same upstream weights, not a new model.

## Provenance

{chr(10).join(provenance_lines)}

```bash
ct2-transformers-converter \\
  --model {spec.upstream} \\
  --output_dir out \\
  --quantization {spec.quantization} \\
  --copy_files source.spm target.spm vocab.json
```

## Files and SHA256

| File | Bytes | SHA256 |
|---|---:|---|
{table_rows}

## Validation

{len(spec.smoke_inputs)} curated {spec.source.upper()}→{spec.target.upper()} sentences, CPU, 4 threads, beam 1, source tokens terminated with
`</s>`, {prefix_note}: mean **{mean_ms:.1f} ms** per sentence (p95 {p95_ms:.1f} ms).

Example: `{sample_in}` → `{sample_out}`

## Licence and attribution

{license_para}
No NLLB weights are used.
"""


def collect_artifacts(model_dir: Path) -> list[dict[str, object]]:
    found = {p.name: p for p in model_dir.iterdir() if p.is_file() and p.name != "README.md"}
    ordered_names = [name for name in ARTIFACT_ORDER if name in found]
    for name in sorted(found):
        if name not in ordered_names:
            ordered_names.append(name)

    files: list[dict[str, object]] = []
    for name in ordered_names:
        path = found[name]
        if name == "model.bin":
            kind = "FileKind::Weights"
        elif name.endswith(".spm"):
            kind = "FileKind::Tokenizer"
        else:
            kind = "FileKind::Config"
        files.append(
            {
                "name": name,
                "bytes": path.stat().st_size,
                "sha256": sha256_file(path),
                "kind": kind,
            }
        )
    return files


def _install_torch_legacy_load_fallback() -> None:
    """Allow loading trusted pre-PyTorch-1.6 Helsinki-NLP checkpoints under PyTorch 2.6+."""
    import torch

    if getattr(torch.load, "_santhra_compat", False):
        return
    orig_load = torch.load

    def compat_load(*args, **kwargs):
        try:
            return orig_load(*args, **kwargs)
        except Exception as err:
            if "weights_only" in str(err):
                kwargs["weights_only"] = False
                return orig_load(*args, **kwargs)
            raise

    compat_load._santhra_compat = True  # type: ignore[attr-defined]
    torch.load = compat_load


def convert_one(
    spec: ModelSpec,
    work_dir: Path,
    namespace: str,
    upload: bool,
) -> dict[str, object]:
    import ctranslate2

    _install_torch_legacy_load_fallback()

    out_dir = work_dir / spec.model_id
    if out_dir.exists():
        shutil.rmtree(out_dir)

    print(f"[{spec.model_id}] converting {spec.upstream} ...", flush=True)
    converter = ctranslate2.converters.TransformersConverter(
        spec.upstream,
        copy_files=["source.spm", "target.spm", "vocab.json"],
    )
    converter.convert(str(out_dir), quantization=spec.quantization, force=True)

    outputs, mean_ms, p95_ms = smoke_test(out_dir, spec)
    print(
        f"[{spec.model_id}] smoke OK ({mean_ms:.1f} ms mean): {spec.smoke_inputs[0]!r} -> {outputs[0]!r}",
        flush=True,
    )

    files = collect_artifacts(out_dir)
    zip_name, zip_url, arch = fetch_upstream_provenance(spec.upstream)
    readme = render_readme(
        spec=spec,
        files=files,
        ct2_version=ctranslate2.__version__,
        zip_name=zip_name,
        zip_url=zip_url,
        arch=arch,
        mean_ms=mean_ms,
        p95_ms=p95_ms,
        sample_in=spec.smoke_inputs[0],
        sample_out=outputs[0],
    )
    (out_dir / "README.md").write_text(readme, encoding="utf-8")

    repo_id = f"{namespace}/{spec.model_id}"
    commit_sha = None
    if upload:
        from huggingface_hub import HfApi

        api = HfApi()
        api.create_repo(repo_id=repo_id, repo_type="model", exist_ok=True)
        info = api.upload_folder(
            repo_id=repo_id,
            repo_type="model",
            folder_path=str(out_dir),
            commit_message=f"Upload {spec.model_id} converted from {spec.upstream} (CT2 {ctranslate2.__version__} int8)",
        )
        commit_sha = info.oid
        print(f"[{spec.model_id}] uploaded {repo_id} @ {commit_sha}", flush=True)

    return {
        "id": spec.model_id,
        "label": spec.label,
        "upstream": spec.upstream,
        "repo_id": repo_id,
        "commit_sha": commit_sha,
        "source": spec.source,
        "target": spec.target,
        "rust_language": spec.rust_language,
        "language_support": spec.language_support,
        "target_prefix": spec.target_prefix,
        "license": spec.catalog_license,
        "ram_mb": 160,
        "mean_ms": round(mean_ms, 1),
        "p95_ms": round(p95_ms, 1),
        "sample_in": spec.smoke_inputs[0],
        "sample_out": outputs[0],
        "files": files,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--work-dir",
        type=Path,
        default=Path("/tmp/opencode/opus-mt-ct2"),
        help="Directory for converted artifacts",
    )
    parser.add_argument(
        "--manifest",
        type=Path,
        default=Path("/tmp/opencode/opus-mt-ct2/manifest.json"),
        help="Path to write/update conversion manifest JSON",
    )
    parser.add_argument("--namespace", default="sankity", help="Hugging Face user/org namespace")
    parser.add_argument("--upload", action="store_true", help="Create repo and upload to Hugging Face")
    parser.add_argument(
        "--only",
        nargs="*",
        help="Convert only specific model IDs (default: all 16 specs)",
    )
    parser.add_argument(
        "--skip-existing",
        action="store_true",
        help="Skip model IDs already recorded with a commit_sha in --manifest",
    )
    args = parser.parse_args()

    args.work_dir.mkdir(parents=True, exist_ok=True)
    args.manifest.parent.mkdir(parents=True, exist_ok=True)

    existing: dict[str, dict[str, object]] = {}
    if args.manifest.exists():
        for entry in json.loads(args.manifest.read_text(encoding="utf-8")):
            existing[entry["id"]] = entry

    selected = SPECS
    if args.only:
        wanted = set(args.only)
        selected = tuple(s for s in SPECS if s.model_id in wanted)
        missing = wanted - {s.model_id for s in selected}
        if missing:
            raise SystemExit(f"Unknown model IDs: {sorted(missing)}")

    for spec in selected:
        if (
            args.skip_existing
            and spec.model_id in existing
            and (not args.upload or existing[spec.model_id].get("commit_sha"))
        ):
            print(f"[{spec.model_id}] skipping (already in manifest)", flush=True)
            continue
        record = convert_one(
            spec=spec,
            work_dir=args.work_dir,
            namespace=args.namespace,
            upload=args.upload,
        )
        existing[spec.model_id] = record
        ordered = [existing[s.model_id] for s in SPECS if s.model_id in existing]
        args.manifest.write_text(json.dumps(ordered, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

    print(f"Manifest saved to {args.manifest} ({len(existing)} models)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
