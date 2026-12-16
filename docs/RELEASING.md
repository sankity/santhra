# Versioning & Releasing

This document describes Santhra's versioning policy and the steps to cut and verify a release.

---

## Versioning Policy

Santhra follows [Semantic Versioning](https://semver.org/) (`MAJOR.MINOR.PATCH`), with `Cargo.toml` (`[workspace.package].version`) as the single source of truth across Desktop, CLI, translation sidecar, and Android:

- **Major (`X.0.0`)**: Breaking changes to configuration, storage compatibility, or CLI contracts.
- **Minor (`1.Y.0`)**: Backward-compatible new features, models, or platform support.
- **Patch (`1.0.Z`)**: Bug fixes, packaging fixes, and performance improvements.
- **Prereleases (`1.Y.Z-alpha.N`, `1.Y.Z-beta.N`, `1.Y.Z-rc.N`)**: Published as GitHub prereleases and mapped cleanly to Android `versionCode` slots so upgrades from prerelease to final release always move forward:

```text
versionCode = major * 10_000_000 + minor * 100_000 + patch * 1_000 + slot
  alpha.N -> slot = 100 + N
  beta.N  -> slot = 300 + N
  rc.N    -> slot = 500 + N
  final   -> slot = 999
```

For `1.x`, the permanent contracts in [ARCHITECTURE.md](ARCHITECTURE.md#permanent-v100-contracts) (`com.sankity.santhra`, SQLite `PRAGMA application_id`, config `schema_version = 1`, and XDG/AppData paths) never break in-place upgrades.

---

## Release Checklist

1. **Update version metadata**:
   - Bump `[workspace.package].version` in `Cargo.toml` (and refresh `Cargo.lock` with `cargo update --workspace`).
   - Add a new `<release version="X.Y.Z" type="stable" date="YYYY-MM-DD">` entry at the top of `apps/desktop/com.sankity.santhra.metainfo.xml`.
   - Move items from `## [Unreleased]` to `## [X.Y.Z] - YYYY-MM-DD` in `CHANGELOG.md`.
   - Bump `pkgver=X.Y.Z` in `packaging/aur/santhra/PKGBUILD` and `packaging/aur/santhra-bin/PKGBUILD` (final checksums are updated right after the GitHub Release is published).
   - Bump `Version:` in `packaging/rpm/santhra.spec`, add the top entry in `packaging/deb/changelog`, bump the release tag URL in `packaging/flatpak/com.sankity.santhra.yml`, and sync `packaging/windows/santhra.iss` and `packaging/windows/santhra-*.manifest`.

2. **Run local release checks**:
   ```bash
   python3 scripts/check-release-version.py --tag vX.Y.Z --require-changelog
   python3 scripts/generate-changelog.py --tag vX.Y.Z --stdout
   python3 scripts/check-links.py
   desktop-file-validate apps/desktop/com.sankity.santhra.desktop
   appstreamcli validate --pedantic --no-net apps/desktop/com.sankity.santhra.metainfo.xml
   ```

3. **Dry-run the release workflow (recommended)**:
   Push to `main` and trigger a dry run on GitHub Actions without publishing a release:
   ```bash
   gh workflow run release.yml -f dry_run=true -f tag=vX.Y.Z
   ```
   The dry run builds and verifies all artifacts, generates `SHA256SUMS.txt` and `release-notes.md`, and uploads them as workflow artifacts without creating a GitHub Release.

4. **Tag and publish**:
   ```bash
   git tag -a vX.Y.Z -m "Santhra vX.Y.Z"
   git push origin vX.Y.Z
   ```
   `.github/workflows/release.yml` automatically builds Linux (tarball, portable `.deb`, portable `.rpm`, Arch `.pkg.tar.zst`, `.flatpak`), Windows (`.zip`, `-setup.exe`), and the signed Android APK (`arm64-v8a`), creates unified `SHA256SUMS.txt`, generates release notes from `CHANGELOG.md`, and publishes the GitHub Release (marking tags containing `-` as prereleases).

5. **Post-release distribution updates**:
   - **AUR**: Run `scripts/update-aur.sh X.Y.Z` to pin the release SHA-256 checksums and regenerate `.SRCINFO`, then push `packaging/aur/{santhra,santhra-bin,santhra-git}` to AUR.
   - **Flathub**: Update the release tarball SHA-256 and `cargo-sources.json` in `packaging/flatpak/com.sankity.santhra.yml` and open a PR on `flathub/flathub`.
