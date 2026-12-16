#!/usr/bin/env python3
"""Offline unit tests for release version validation, changelog generation, and link checks."""

from __future__ import annotations

import importlib.util
import pathlib
import tempfile
import unittest

SCRIPTS_DIR = pathlib.Path(__file__).resolve().parent


def load_module(name: str, filename: str):
    spec = importlib.util.spec_from_file_location(name, SCRIPTS_DIR / filename)
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


check_ver = load_module("check_release_version", "check-release-version.py")
gen_changelog = load_module("generate_changelog", "generate-changelog.py")
check_links = load_module("check_links", "check-links.py")


class ReleaseVersionTests(unittest.TestCase):
    def test_valid_versions_compute_monotonic_android_codes(self):
        alpha = check_ver.validate_version_format("1.2.0-alpha.1")
        beta = check_ver.validate_version_format("1.2.0-beta.1")
        rc = check_ver.validate_version_format("1.2.0-rc.1")
        final = check_ver.validate_version_format("1.2.0")
        self.assertLess(alpha, beta)
        self.assertLess(beta, rc)
        self.assertLess(rc, final)
        self.assertEqual(check_ver.validate_version_format("1.0.0"), 10_000_999)

    def test_invalid_versions_raise(self):
        for bad in ("1.0", "1.100.0", "1.0.0-nightly.1", "v1.0.0"):
            with self.assertRaises(ValueError, msg=bad):
                check_ver.validate_version_format(bad)

    def test_repo_consistency_catches_mismatch(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            (root / "Cargo.toml").write_text(
                '[workspace.package]\nversion = "1.2.0"\n', encoding="utf-8"
            )
            (root / "apps" / "desktop").mkdir(parents=True)
            (root / "apps" / "desktop" / "com.sankity.santhra.metainfo.xml").write_text(
                '<component><releases><release version="1.1.0" /></releases></component>',
                encoding="utf-8",
            )
            (root / "packaging" / "rpm").mkdir(parents=True)
            (root / "packaging" / "rpm" / "santhra.spec").write_text(
                "Name: santhra\nVersion: 1.1.0\n", encoding="utf-8"
            )
            (root / "packaging" / "deb").mkdir(parents=True)
            (root / "packaging" / "deb" / "changelog").write_text(
                "santhra (1.1.0-1) unstable; urgency=medium\n", encoding="utf-8"
            )
            (root / "packaging" / "flatpak").mkdir(parents=True)
            (root / "packaging" / "flatpak" / "com.sankity.santhra.yml").write_text(
                "id: com.sankity.santhra\n"
                "url: https://github.com/sankity/santhra/archive/refs/tags/v1.1.0.tar.gz\n",
                encoding="utf-8",
            )
            (root / "packaging" / "windows").mkdir(parents=True)
            (root / "packaging" / "windows" / "santhra.iss").write_text(
                '#define AppVersion "1.1.0"\n#define AppVersionNumeric "1.1.0.0"\n',
                encoding="utf-8",
            )
            (root / "packaging" / "windows" / "santhra-desktop.manifest").write_text(
                '<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">'
                '<assemblyIdentity version="1.1.0.0" name="com.sankity.santhra" type="win32" />'
                "</assembly>",
                encoding="utf-8",
            )
            _, _, errors = check_ver.check_repo(root, tag="v1.2.0", require_changelog=True)
            self.assertTrue(any("metainfo.xml" in e for e in errors))
            self.assertTrue(any("santhra.spec" in e for e in errors))
            self.assertTrue(any("deb/changelog" in e for e in errors))
            self.assertTrue(any("com.sankity.santhra.yml" in e for e in errors))
            self.assertTrue(any("santhra.iss" in e for e in errors))
            self.assertTrue(any("santhra-desktop.manifest" in e for e in errors))
            self.assertTrue(any("CHANGELOG.md" in e for e in errors))


class ChangelogTests(unittest.TestCase):
    def test_extracts_curated_section(self):
        sample = (
            "# Changelog\n\n"
            "## [Unreleased]\n\n"
            "## [1.1.0] - 2026-12-20\n\n### Added\n- New widget\n\n"
            "## [1.0.0] - 2026-12-12\n\n### Added\n- Initial release\n"
        )
        section = gen_changelog.extract_changelog_section(sample, "v1.1.0")
        self.assertEqual(section, "### Added\n- New widget")
        self.assertIsNone(gen_changelog.extract_changelog_section(sample, "2.0.0"))

    def test_groups_conventional_commits(self):
        grouped = gen_changelog.group_conventional_commits(
            [
                "feat(desktop): add font picker",
                "fix(ci): pin cache key",
                "perf: reduce frame allocations",
                "Merge pull request #12 from sankity/test",
            ]
        )
        self.assertEqual(grouped["Added"], ["- **desktop**: add font picker"])
        self.assertEqual(grouped["Fixed"], ["- **ci**: pin cache key"])
        self.assertEqual(grouped["Performance"], ["- reduce frame allocations"])
        self.assertNotIn("Other", grouped)

    def test_detects_prerelease_tags(self):
        self.assertFalse(gen_changelog.is_prerelease_version("v1.0.0"))
        self.assertTrue(gen_changelog.is_prerelease_version("v1.1.0-rc.1"))


class LinkCheckTests(unittest.TestCase):
    def test_detects_broken_file_and_anchor(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            (root / "docs").mkdir()
            (root / "docs" / "a.md").write_text("# Hello World\n", encoding="utf-8")
            (root / "README.md").write_text(
                "[ok](docs/a.md#hello-world)\n"
                "[bad-anchor](docs/a.md#nope)\n"
                "[bad-file](docs/missing.md)\n"
                "```md\n[ignored](docs/ignored.md)\n```\n",
                encoding="utf-8",
            )
            checked, errors = check_links.check_repo(root)
            self.assertEqual(checked, 3)
            self.assertEqual(len(errors), 2)
            self.assertTrue(any("nope" in e for e in errors))
            self.assertTrue(any("missing.md" in e for e in errors))


if __name__ == "__main__":
    unittest.main()
