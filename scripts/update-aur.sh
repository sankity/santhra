#!/usr/bin/env bash
# Bump AUR PKGBUILDs (santhra, santhra-bin, santhra-git) to a release version and refresh .SRCINFO.
# Usage: scripts/update-aur.sh <version> [--source-sha256 <hex>] [--bin-sha256 <hex>]
set -euo pipefail

if [ "$#" -lt 1 ]; then
  echo "Usage: $0 <version> [--source-sha256 <hex>] [--bin-sha256 <hex>]" >&2
  exit 1
fi

VERSION="${1#v}"
shift
SOURCE_SHA=""
BIN_SHA=""

while [ "$#" -gt 0 ]; do
  case "$1" in
    --source-sha256)
      SOURCE_SHA="$2"
      shift 2
      ;;
    --bin-sha256)
      BIN_SHA="$2"
      shift 2
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
done

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
AUR_DIR="$ROOT/packaging/aur"
REPO_URL="https://github.com/sankity/santhra"

if [ -z "$SOURCE_SHA" ]; then
  echo "Fetching source tarball checksum for v${VERSION}..."
  SOURCE_SHA="$(curl -fsSL "${REPO_URL}/archive/refs/tags/v${VERSION}.tar.gz" | sha256sum | awk '{print $1}')"
fi

if [ -z "$BIN_SHA" ]; then
  echo "Fetching linux-x86_64 binary archive checksum for v${VERSION}..."
  BIN_SHA="$(curl -fsSL "${REPO_URL}/releases/download/v${VERSION}/santhra-${VERSION}-linux-x86_64.tar.gz.sha256" | awk '{print $1}')"
fi

python3 - "$AUR_DIR" "$VERSION" "$SOURCE_SHA" "$BIN_SHA" <<'PY'
import pathlib, re, sys

aur_dir = pathlib.Path(sys.argv[1])
version = sys.argv[2]
source_sha = sys.argv[3]
bin_sha = sys.argv[4]

def patch(path: pathlib.Path, replacements: list[tuple[str, str]]) -> None:
    text = path.read_text(encoding="utf-8")
    for pattern, repl in replacements:
        updated, count = re.subn(pattern, repl, text, count=1, flags=re.MULTILINE)
        if count != 1:
            raise SystemExit(f"failed to patch {pattern!r} in {path}")
        text = updated
    path.write_text(text, encoding="utf-8")

patch(aur_dir / "santhra" / "PKGBUILD", [
    (r"^pkgver=.*$", f"pkgver={version}"),
    (r"^pkgrel=.*$", "pkgrel=1"),
    (r"(sha256sums=\(\n  ')[^']*(')", rf"\g<1>{source_sha}\g<2>"),
])

patch(aur_dir / "santhra-bin" / "PKGBUILD", [
    (r"^pkgver=.*$", f"pkgver={version}"),
    (r"^pkgrel=.*$", "pkgrel=1"),
    (r"^sha256sums_x86_64=\('.*'\)$", f"sha256sums_x86_64=('{bin_sha}')"),
])
PY

if command -v makepkg >/dev/null 2>&1; then
  for pkg in santhra santhra-bin santhra-git; do
    (cd "$AUR_DIR/$pkg" && makepkg --printsrcinfo > .SRCINFO)
  done
  echo "Regenerated .SRCINFO for santhra, santhra-bin, and santhra-git."
else
  echo "Warning: makepkg not found; skipped .SRCINFO regeneration." >&2
fi

echo "Updated AUR recipes for v${VERSION}:"
echo "  source tarball SHA-256: ${SOURCE_SHA}"
echo "  linux-x86_64 SHA-256:   ${BIN_SHA}"
