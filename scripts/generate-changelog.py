#!/usr/bin/env python3
"""Generate release notes from CHANGELOG.md or Conventional Commits in git history.

Usage:
  scripts/generate-changelog.py --tag v1.0.0 --output release-notes.md
  scripts/generate-changelog.py --tag v1.0.0 --from-git --stdout
"""

from __future__ import annotations

import argparse
import pathlib
import re
import subprocess
import sys

REPO_URL = "https://github.com/sankity/santhra"

COMMIT_CATEGORIES = [
    ("feat", "Added"),
    ("fix", "Fixed"),
    ("perf", "Performance"),
    ("docs", "Documentation"),
    ("refactor", "Changed"),
    ("build", "Build & Packaging"),
    ("ci", "Build & Packaging"),
    ("chore", "Maintenance"),
]

CATEGORY_ORDER = [
    "Added",
    "Fixed",
    "Performance",
    "Changed",
    "Documentation",
    "Build & Packaging",
    "Maintenance",
    "Other",
]

CONVENTIONAL_RE = re.compile(r"^([a-zA-Z]+)(?:\(([^)]+)\))?(!)?:\s*(.+)$")


def is_prerelease_version(version: str) -> bool:
    return "-" in version.lstrip("v")


def extract_changelog_section(changelog_text: str, version: str) -> str | None:
    """Return the Markdown body under `## [version]` in CHANGELOG.md, or None if absent."""
    clean = version.lstrip("v")
    pattern = re.compile(
        rf"^##\s+\[{re.escape(clean)}\](?:\s*-\s*[^\n]+)?\s*$",
        re.MULTILINE,
    )
    match = pattern.search(changelog_text)
    if not match:
        return None
    start = match.end()
    next_heading = re.search(r"^##\s+\[", changelog_text[start:], re.MULTILINE)
    end = start + next_heading.start() if next_heading else len(changelog_text)
    body = changelog_text[start:end].strip()
    return body or None


def group_conventional_commits(subjects: list[str]) -> dict[str, list[str]]:
    """Group commit subject lines into Keep-a-Changelog sections."""
    cat_map = dict(COMMIT_CATEGORIES)
    grouped: dict[str, list[str]] = {name: [] for name in CATEGORY_ORDER}
    for line in subjects:
        subject = line.strip()
        if not subject or subject.startswith("Merge "):
            continue
        m = CONVENTIONAL_RE.match(subject)
        if m:
            kind, scope, breaking, desc = m.groups()
            section = cat_map.get(kind.lower(), "Other")
            prefix = f"**{scope}**: " if scope else ""
            bang = " *(breaking)*" if breaking else ""
            grouped[section].append(f"- {prefix}{desc}{bang}")
        else:
            grouped["Other"].append(f"- {subject}")
    return {k: v for k, v in grouped.items() if v}


def format_grouped_commits(grouped: dict[str, list[str]]) -> str:
    if not grouped:
        return "No user-facing changes recorded for this release."
    parts: list[str] = []
    for section in CATEGORY_ORDER:
        entries = grouped.get(section)
        if entries:
            parts.append(f"### {section}\n" + "\n".join(entries))
    return "\n\n".join(parts)


def previous_tag(repo: pathlib.Path, current_tag: str) -> str | None:
    proc = subprocess.run(
        ["git", "-C", str(repo), "tag", "--list", "v*", "--sort=-v:refname"],
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode != 0:
        return None
    tags = [t.strip() for t in proc.stdout.splitlines() if t.strip()]
    for tag in tags:
        if tag != current_tag:
            return tag
    return None


def git_commit_subjects(repo: pathlib.Path, rev_range: str) -> list[str]:
    proc = subprocess.run(
        ["git", "-C", str(repo), "log", "--no-merges", "--format=%s", rev_range],
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode != 0:
        return []
    return [line for line in proc.stdout.splitlines() if line.strip()]


def generate_notes(
    repo: pathlib.Path,
    tag: str,
    *,
    ref: str = "HEAD",
    from_git: bool = False,
) -> str:
    version = tag.lstrip("v")
    prev = previous_tag(repo, tag)
    body: str | None = None

    if not from_git:
        changelog_path = repo / "CHANGELOG.md"
        if changelog_path.is_file():
            body = extract_changelog_section(
                changelog_path.read_text(encoding="utf-8"), version
            )

    if body is None:
        rev_range = f"{prev}..{ref}" if prev else ref
        grouped = group_conventional_commits(git_commit_subjects(repo, rev_range))
        body = format_grouped_commits(grouped)

    lines = [f"## Santhra {tag}", "", body]
    if prev:
        lines.extend(["", f"**Full Changelog**: {REPO_URL}/compare/{prev}...{tag}"])
    return "\n".join(lines).strip() + "\n"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Generate Santhra release notes.")
    parser.add_argument("--tag", required=True, help="Release tag (e.g. v1.0.0)")
    parser.add_argument("--ref", default="HEAD", help="Git ref when generating from log")
    parser.add_argument(
        "--from-git",
        action="store_true",
        help="Ignore CHANGELOG.md and build notes directly from git log",
    )
    parser.add_argument("--output", help="Write generated release notes to this path")
    parser.add_argument("--stdout", action="store_true", help="Print notes to stdout")
    parser.add_argument(
        "--repo",
        default=str(pathlib.Path(__file__).resolve().parent.parent),
        help="Path to repository root",
    )
    args = parser.parse_args(argv)

    notes = generate_notes(
        pathlib.Path(args.repo),
        args.tag,
        ref=args.ref,
        from_git=args.from_git,
    )
    if args.output:
        out = pathlib.Path(args.output)
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(notes, encoding="utf-8")
    if args.stdout or not args.output:
        sys.stdout.write(notes)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
