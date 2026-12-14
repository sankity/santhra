#!/usr/bin/env bash
# Build an RPM (.rpm) package for Santhra using cargo-generate-rpm.
# Usage: scripts/package-rpm.sh [--skip-build]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SKIP_BUILD=0

for arg in "$@"; do
  case "$arg" in
    --skip-build) SKIP_BUILD=1 ;;
    *)
      echo "Usage: $0 [--skip-build]" >&2
      exit 1
      ;;
  esac
done

if ! cargo generate-rpm --version >/dev/null 2>&1; then
  echo "error: cargo-generate-rpm is not installed (install with: cargo install --locked cargo-generate-rpm)" >&2
  exit 1
fi

if [ -z "${SOURCE_DATE_EPOCH:-}" ]; then
  SOURCE_DATE_EPOCH="$(git -C "$ROOT" log -1 --format=%ct 2>/dev/null || echo 0)"
fi
export SOURCE_DATE_EPOCH ZERO_AR_DATE=1

VERSION="$(python3 - "$ROOT/Cargo.toml" <<'PY'
import sys, tomllib
with open(sys.argv[1], "rb") as f:
    print(tomllib.load(f)["workspace"]["package"]["version"])
PY
)"
ARCH="$(uname -m)"

if [ "$SKIP_BUILD" -eq 0 ]; then
  export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }--remap-path-prefix=$ROOT=. --remap-path-prefix=$HOME=."
  export CFLAGS="${CFLAGS:+$CFLAGS }-ffile-prefix-map=$ROOT=. -ffile-prefix-map=$HOME=. -Wdate-time"
  export CXXFLAGS="${CXXFLAGS:+$CXXFLAGS }-ffile-prefix-map=$ROOT=. -ffile-prefix-map=$HOME=. -Wdate-time"
  echo "Building release binaries for Santhra v${VERSION}..."
  cargo build --locked --release --manifest-path "$ROOT/Cargo.toml" \
    -p santhra-desktop -p santhra-cli -p santhra-translate
fi

DIST="$ROOT/target/dist"
mkdir -p "$DIST"
OUT="$DIST/santhra-${VERSION}-1.${ARCH}.rpm"
rm -f "$OUT" "${OUT}.sha256"

echo "Packaging $OUT via cargo-generate-rpm..."
(
  cd "$ROOT"
  cargo generate-rpm -p apps/desktop --output "$OUT"
)

(cd "$DIST" && sha256sum "$(basename "$OUT")" > "$(basename "$OUT").sha256")
echo "Built $OUT ($(du -h "$OUT" | cut -f1))"
cat "${OUT}.sha256"
