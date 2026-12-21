#!/usr/bin/env bash
# Download and SHA-256-verify pinned sherpa-onnx prebuilt native archives for offline builds.
# Usage: scripts/fetch-sherpa-onnx.sh [--platform linux-x64|windows-x64|android|all] [--dir <path>] [--verify-only]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SHERPA_VERSION="2.0.4"
BASE_URL="https://github.com/k2-fsa/sherpa-onnx/releases/download/v${SHERPA_VERSION}"

PLATFORM="linux-x64"
OUT_DIR="${SHERPA_ONNX_ARCHIVE_DIR:-$ROOT/target/sherpa-onnx-prebuilt}"
VERIFY_ONLY=0

while [ "$#" -gt 0 ]; do
  case "$1" in
    --platform)
      shift
      PLATFORM="${1:-}"
      ;;
    --dir)
      shift
      OUT_DIR="${1:-}"
      ;;
    --verify-only)
      VERIFY_ONLY=1
      ;;
    -h|--help)
      sed -n '2,3p' "$0"
      exit 0
      ;;
    *)
      echo "error: unknown argument: $1" >&2
      exit 2
      ;;
  esac
  shift
done

archive_spec() {
  case "$1" in
    linux-x64)
      printf '%s %s\n' \
        "sherpa-onnx-v${SHERPA_VERSION}-linux-x64-static-lib.tar.bz2" \
        "26b2dcc7d07885bf3d0662c656bd6f8bdd24f83dad024fead68b1571aba052ed"
      ;;
    windows-x64)
      printf '%s %s\n' \
        "sherpa-onnx-v${SHERPA_VERSION}-win-x64-static-MT-Release-lib.tar.bz2" \
        "e20324f24f74efd6977b7b17bd21f0304e019c49f57f03fc81b40302c29a2be3"
      ;;
    android)
      printf '%s %s\n' \
        "sherpa-onnx-v${SHERPA_VERSION}-android.tar.bz2" \
        "f173fd0253aba5a2258816a72dc2789e34f9a7ac27d29994e347adb9bdfe7305"
      ;;
    *)
      echo "error: unsupported platform '$1' (expected linux-x64, windows-x64, android, or all)" >&2
      return 2
      ;;
  esac
}

sha256_file() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  else
    python3 -c 'import hashlib, sys; print(hashlib.sha256(open(sys.argv[1], "rb").read()).hexdigest())' "$1"
  fi
}

fetch_one() {
  local plat="$1"
  local spec archive expected dest actual url
  spec="$(archive_spec "$plat")"
  archive="${spec%% *}"
  expected="${spec##* }"
  dest="$OUT_DIR/$archive"

  mkdir -p "$OUT_DIR"

  if [ -f "$dest" ]; then
    actual="$(sha256_file "$dest")"
    if [ "$actual" = "$expected" ]; then
      echo "[ok] $archive (verified)"
      return 0
    fi
    if [ "$VERIFY_ONLY" -eq 1 ]; then
      echo "error: checksum mismatch for $dest (got $actual, expected $expected)" >&2
      return 1
    fi
    echo "Removing corrupted archive $dest (checksum mismatch)..." >&2
    rm -f "$dest"
  elif [ "$VERIFY_ONLY" -eq 1 ]; then
    echo "error: missing archive $dest" >&2
    return 1
  fi

  url="${BASE_URL}/${archive}"
  echo "Downloading $url -> $dest"
  curl -fsSL --retry 3 --retry-delay 2 "$url" -o "${dest}.tmp"
  actual="$(sha256_file "${dest}.tmp")"
  if [ "$actual" != "$expected" ]; then
    rm -f "${dest}.tmp"
    echo "error: checksum mismatch for downloaded $archive (got $actual, expected $expected)" >&2
    return 1
  fi
  mv "${dest}.tmp" "$dest"
  echo "[ok] $archive (downloaded and verified)"
}

if [ "$PLATFORM" = "all" ]; then
  for p in linux-x64 windows-x64 android; do
    fetch_one "$p"
  done
else
  fetch_one "$PLATFORM"
fi
