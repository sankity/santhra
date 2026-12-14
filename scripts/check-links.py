#!/usr/bin/env python3
"""Check local Markdown links, image paths, and heading anchors across repository docs.

Usage:
  scripts/check-links.py [--external]
"""

from __future__ import annotations

import argparse
import pathlib
import re
import sys
import urllib.error
import urllib.request
from urllib.parse import unquote

LINK_RE = re.compile(r"!?\[[^\]]*\]\(([^)]+)\)")
HEADING_RE = re.compile(r"^#{1,6}\s+(.+?)\s*#*\s*$")
FENCE_RE = re.compile(r"^\s*(```|~~~)")

DEFAULT_FILES = [
    "README.md",
    "CHANGELOG.md",
    "THIRD_PARTY_LICENSES.md",
]
DEFAULT_DIRS = [
    "docs",
    "packaging",
]


def github_slug(heading: str) -> str:
    """Approximate GitHub / mdBook heading anchor slugging."""
    text = re.sub(r"`([^`]*)`", r"\1", heading)
    text = re.sub(r"\[([^\]]+)\]\([^)]+\)", r"\1", text)
    text = text.strip().lower()
    text = re.sub(r"[^\w\s-]", "", text)
    text = re.sub(r"\s+", "-", text)
    return text.strip("-")


def strip_fenced_blocks(text: str) -> list[tuple[int, str]]:
    """Return (1-based line_no, line) excluding fenced code blocks."""
    out: list[tuple[int, str]] = []
    in_fence = False
    for idx, line in enumerate(text.splitlines(), start=1):
        if FENCE_RE.match(line):
            in_fence = not in_fence
            continue
        if not in_fence:
            out.append((idx, line))
    return out


def extract_anchors(path: pathlib.Path) -> set[str]:
    anchors: set[str] = set()
    counts: dict[str, int] = {}
    for _, line in strip_fenced_blocks(path.read_text(encoding="utf-8")):
        m = HEADING_RE.match(line)
        if not m:
            continue
        base = github_slug(m.group(1))
        if not base:
            continue
        n = counts.get(base, 0)
        counts[base] = n + 1
        anchors.add(base if n == 0 else f"{base}-{n}")
    return anchors


def clean_target(raw: str) -> str:
    target = raw.strip()
    if target.startswith("<") and target.endswith(">"):
        target = target[1:-1].strip()
    # Drop optional link title: path/to/file.md "Title"
    if " " in target and not target.startswith("http"):
        target = target.split(None, 1)[0]
    return target


def collect_markdown_files(repo: pathlib.Path) -> list[pathlib.Path]:
    files: list[pathlib.Path] = []
    for name in DEFAULT_FILES:
        p = repo / name
        if p.is_file():
            files.append(p)
    for d in DEFAULT_DIRS:
        base = repo / d
        if base.is_dir():
            files.extend(sorted(base.rglob("*.md")))
    return files


def check_external_url(url: str) -> str | None:
    req = urllib.request.Request(url, method="HEAD", headers={"User-Agent": "santhra-link-check"})
    try:
        with urllib.request.urlopen(req, timeout=15) as resp:
            if resp.status >= 400:
                return f"HTTP {resp.status}"
    except urllib.error.HTTPError as err:
        if err.code == 405:
            req_get = urllib.request.Request(url, headers={"User-Agent": "santhra-link-check"})
            try:
                with urllib.request.urlopen(req_get, timeout=15) as resp:
                    if resp.status >= 400:
                        return f"HTTP {resp.status}"
                    return None
            except Exception as exc:  # noqa: BLE001
                return str(exc)
        return f"HTTP {err.code}"
    except Exception as exc:  # noqa: BLE001
        return str(exc)
    return None


def check_repo(repo: pathlib.Path, *, check_external: bool = False) -> tuple[int, list[str]]:
    md_files = collect_markdown_files(repo)
    anchor_cache: dict[pathlib.Path, set[str]] = {}
    external_seen: dict[str, str | None] = {}
    errors: list[str] = []
    checked_links = 0

    for md_path in md_files:
        rel_src = md_path.relative_to(repo)
        for line_no, line in strip_fenced_blocks(md_path.read_text(encoding="utf-8")):
            # Ignore inline code spans when scanning for links.
            scrubbed = re.sub(r"`[^`]*`", "", line)
            for match in LINK_RE.finditer(scrubbed):
                target = clean_target(match.group(1))
                if not target or target.startswith(("mailto:", "tel:", "data:")):
                    continue
                checked_links += 1

                if target.startswith(("http://", "https://")):
                    if check_external:
                        if target not in external_seen:
                            external_seen[target] = check_external_url(target)
                        if external_seen[target]:
                            errors.append(
                                f"{rel_src}:{line_no}: external link failed ({external_seen[target]}): {target}"
                            )
                    continue

                path_part, _, frag = target.partition("#")
                path_part = unquote(path_part)
                frag = unquote(frag)

                resolved = (md_path.parent / path_part).resolve() if path_part else md_path.resolve()
                if not resolved.exists():
                    errors.append(f"{rel_src}:{line_no}: missing link target '{target}'")
                    continue

                if frag and resolved.is_file() and resolved.suffix.lower() == ".md":
                    if resolved not in anchor_cache:
                        anchor_cache[resolved] = extract_anchors(resolved)
                    if frag not in anchor_cache[resolved]:
                        errors.append(
                            f"{rel_src}:{line_no}: missing heading anchor '#{frag}' in {resolved.relative_to(repo)}"
                        )

    return checked_links, errors


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Validate Markdown links in Santhra docs.")
    parser.add_argument(
        "--external",
        action="store_true",
        help="Also verify external HTTP/HTTPS URLs",
    )
    parser.add_argument(
        "--repo",
        default=str(pathlib.Path(__file__).resolve().parent.parent),
        help="Path to repository root",
    )
    args = parser.parse_args(argv)

    checked, errors = check_repo(pathlib.Path(args.repo), check_external=args.external)
    if errors:
        for err in errors:
            print(f"error: {err}", file=sys.stderr)
        print(f"failed: {len(errors)} broken link(s) out of {checked} checked", file=sys.stderr)
        return 1

    print(f"ok: {checked} links verified with 0 errors")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
