#!/usr/bin/env python3
"""Verify release version consistency across Cargo.toml, AppStream, AUR PKGBUILDs, and CHANGELOG.md.

Usage:
  scripts/check-release-version.py [--tag v1.0.0] [--require-changelog]
"""

from __future__ import annotations

import argparse
import pathlib
import re
import sys
import tomllib
import xml.etree.ElementTree as ET

SEMVER_RE = re.compile(r"^(\d+)\.(\d+)\.(\d+)(?:-([a-zA-Z]+)\.?(\d+))?$")


def validate_version_format(version: str) -> int:
    """Validate SemVer + Android versionCode range and return the computed versionCode."""
    m = SEMVER_RE.fullmatch(version)
    if not m:
        raise ValueError(
            f"unsupported version '{version}' (expected X.Y.Z or X.Y.Z-(alpha|beta|rc).N)"
        )
    major, minor, patch = int(m.group(1)), int(m.group(2)), int(m.group(3))
    if minor >= 100 or patch >= 100:
        raise ValueError(f"minor/patch out of Android versionCode range (<100): {version}")
    pre_kind, pre_num = m.group(4), m.group(5)
    if pre_kind is None:
        slot = 999
    else:
        n = int(pre_num)
        if n >= 200:
            raise ValueError(f"prerelease number out of range (<200): {version}")
        base = {"alpha": 100, "beta": 300, "rc": 500}.get(pre_kind.lower())
        if base is None:
            raise ValueError(f"unsupported prerelease label '{pre_kind}' in {version}")
        slot = base + n
    code = major * 10_000_000 + minor * 100_000 + patch * 1_000 + slot
    if code > 2_100_000_000:
        raise ValueError(f"computed versionCode exceeds Android limit: {code}")
    return code


def check_repo(
    repo: pathlib.Path,
    *,
    tag: str | None = None,
    require_changelog: bool = False,
) -> tuple[str, int, list[str]]:
    errors: list[str] = []

    cargo_toml = repo / "Cargo.toml"
    with cargo_toml.open("rb") as f:
        version = tomllib.load(f)["workspace"]["package"]["version"]

    try:
        version_code = validate_version_format(version)
    except ValueError as err:
        return version, 0, [str(err)]

    if tag is not None:
        expected_tag = f"v{version}"
        if tag != expected_tag:
            errors.append(f"tag '{tag}' does not match Cargo.toml version '{expected_tag}'")

    metainfo = repo / "apps" / "desktop" / "com.sankity.santhra.metainfo.xml"
    if metainfo.is_file():
        tree = ET.parse(metainfo)
        release_el = tree.getroot().find("./releases/release")
        if release_el is None or not release_el.attrib.get("version"):
            errors.append(f"{metainfo}: missing <release version=...> entry")
        else:
            meta_ver = release_el.attrib["version"]
            if meta_ver != version:
                errors.append(
                    f"{metainfo}: top <release version='{meta_ver}'> does not match Cargo.toml '{version}'"
                )

    # Stable releases must keep AUR pkgver in sync; prerelease Arch pkgver omits hyphens (e.g. 1.1.0rc1).
    aur_expected = version.replace("-", "").replace(".", ".", 2) if "-" not in version else version.replace("-", "")
    for pkg in ("santhra", "santhra-bin"):
        pb = repo / "packaging" / "aur" / pkg / "PKGBUILD"
        if pb.is_file():
            text = pb.read_text(encoding="utf-8")
            m = re.search(r"^pkgver=(.+)$", text, re.MULTILINE)
            if not m:
                errors.append(f"{pb}: missing pkgver=")
            elif m.group(1).strip() != aur_expected:
                errors.append(
                    f"{pb}: pkgver={m.group(1).strip()} does not match expected '{aur_expected}'"
                )

    # RPM spec Version uses '~' for prereleases per Fedora versioning guidelines (e.g. 1.1.0~rc.1).
    rpm_expected = version.replace("-", "~")
    rpm_spec = repo / "packaging" / "rpm" / "santhra.spec"
    if rpm_spec.is_file():
        text = rpm_spec.read_text(encoding="utf-8")
        m = re.search(r"^Version:\s*(.+)$", text, re.MULTILINE)
        if not m:
            errors.append(f"{rpm_spec}: missing Version:")
        elif m.group(1).strip() != rpm_expected:
            errors.append(
                f"{rpm_spec}: Version: {m.group(1).strip()} does not match expected '{rpm_expected}'"
            )

    # Debian changelog top entry uses '~' for prereleases and a -N Debian revision (e.g. 1.0.0-1).
    deb_expected = version.replace("-", "~")
    deb_changelog = repo / "packaging" / "deb" / "changelog"
    if deb_changelog.is_file():
        first_line = deb_changelog.read_text(encoding="utf-8").splitlines()[0] if deb_changelog.read_text(encoding="utf-8").splitlines() else ""
        m = re.match(r"^santhra \(([^)-]+)(?:-[^)]+)?\)", first_line)
        if not m:
            errors.append(f"{deb_changelog}: malformed top entry '{first_line}'")
        elif m.group(1) != deb_expected:
            errors.append(
                f"{deb_changelog}: top version '{m.group(1)}' does not match expected '{deb_expected}'"
            )

    # Flatpak manifest release source archive tracks the GitHub tag URL (vX.Y.Z).
    flatpak_manifest = repo / "packaging" / "flatpak" / "com.sankity.santhra.yml"
    if flatpak_manifest.is_file():
        text = flatpak_manifest.read_text(encoding="utf-8")
        m = re.search(
            r"https://github\.com/sankity/santhra/archive/refs/tags/v([^/\s]+)\.tar\.gz",
            text,
        )
        if not m:
            errors.append(f"{flatpak_manifest}: missing GitHub release tag archive URL")
        elif m.group(1) != version:
            errors.append(
                f"{flatpak_manifest}: release tag 'v{m.group(1)}' does not match Cargo.toml 'v{version}'"
            )

    # Windows Inno Setup fallback defines and Win32 application manifests track Cargo.toml.
    base_version = version.split("-", 1)[0]
    win_numeric = f"{base_version}.0"
    win_iss = repo / "packaging" / "windows" / "santhra.iss"
    if win_iss.is_file():
        text = win_iss.read_text(encoding="utf-8")
        m_ver = re.search(r'#define\s+AppVersion\s+"([^"]+)"', text)
        m_num = re.search(r'#define\s+AppVersionNumeric\s+"([^"]+)"', text)
        if not m_ver:
            errors.append(f"{win_iss}: missing fallback #define AppVersion")
        elif m_ver.group(1) != version:
            errors.append(
                f"{win_iss}: AppVersion '{m_ver.group(1)}' does not match Cargo.toml '{version}'"
            )
        if not m_num:
            errors.append(f"{win_iss}: missing fallback #define AppVersionNumeric")
        elif m_num.group(1) != win_numeric:
            errors.append(
                f"{win_iss}: AppVersionNumeric '{m_num.group(1)}' does not match expected '{win_numeric}'"
            )

    for manifest_name in ("santhra-desktop.manifest", "santhra-console.manifest"):
        win_manifest = repo / "packaging" / "windows" / manifest_name
        if win_manifest.is_file():
            tree = ET.parse(win_manifest)
            ident = tree.getroot().find("{urn:schemas-microsoft-com:asm.v1}assemblyIdentity")
            if ident is None or not ident.attrib.get("version"):
                errors.append(f"{win_manifest}: missing <assemblyIdentity version=...>")
            elif ident.attrib["version"] != win_numeric:
                errors.append(
                    f"{win_manifest}: assemblyIdentity version '{ident.attrib['version']}' does not match expected '{win_numeric}'"
                )

    changelog = repo / "CHANGELOG.md"
    if require_changelog:
        if not changelog.is_file():
            errors.append("CHANGELOG.md is missing")
        else:
            text = changelog.read_text(encoding="utf-8")
            heading_re = re.compile(rf"^##\s+\[{re.escape(version)}\](?:\s*-\s*[^\n]+)?\s*$", re.MULTILINE)
            if not heading_re.search(text):
                errors.append(f"CHANGELOG.md has no section for '## [{version}]'")

    return version, version_code, errors


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Validate Santhra release version metadata.")
    parser.add_argument("--tag", help="Expected git tag (e.g. v1.0.0)")
    parser.add_argument(
        "--require-changelog",
        action="store_true",
        help="Fail if CHANGELOG.md does not contain a section for the current version",
    )
    parser.add_argument(
        "--repo",
        default=str(pathlib.Path(__file__).resolve().parent.parent),
        help="Path to repository root",
    )
    args = parser.parse_args(argv)

    version, version_code, errors = check_repo(
        pathlib.Path(args.repo),
        tag=args.tag,
        require_changelog=args.require_changelog,
    )
    if errors:
        for err in errors:
            print(f"error: {err}", file=sys.stderr)
        return 1

    print(f"ok: version={version} android_version_code={version_code}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
