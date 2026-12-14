#!/usr/bin/env bash
# Build an offline Flatpak bundle for Santhra (com.sankity.santhra).
# Usage: scripts/package-flatpak.sh [--install] [--smoke-test]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DO_INSTALL=0
DO_SMOKE=0

for arg in "$@"; do
  case "$arg" in
    --install) DO_INSTALL=1 ;;
    --smoke-test)
      DO_INSTALL=1
      DO_SMOKE=1
      ;;
    *)
      echo "Usage: $0 [--install] [--smoke-test]" >&2
      exit 1
      ;;
  esac
done

for cmd in flatpak flatpak-builder cargo python3 sha256sum; do
  if ! command -v "$cmd" >/dev/null 2>&1; then
    echo "error: required tool '$cmd' not found on PATH" >&2
    exit 1
  fi
done

APP_ID="com.sankity.santhra"
ARCH="$(uname -m)"
SHERPA_VER="2.0.3"
SHERPA_ARCHIVE="sherpa-onnx-v${SHERPA_VER}-linux-x64-static-lib.tar.bz2"
SHERPA_URL="https://github.com/k2-fsa/sherpa-onnx/releases/download/v${SHERPA_VER}/${SHERPA_ARCHIVE}"
SHERPA_SHA256="f927e695d29b8c7ea3fda97eed215204b210fd57f9faf990a93377bac098ad57"

VERSION="$(python3 - "$ROOT/Cargo.toml" <<'PY'
import sys, tomllib
with open(sys.argv[1], "rb") as f:
    print(tomllib.load(f)["workspace"]["package"]["version"])
PY
)"

WORK="$ROOT/target/flatpak"
SRC_STAGE="$WORK/src"
SHERPA_STAGE="$WORK/sherpa-archives"
BUILD_DIR="$WORK/build-dir"
REPO_DIR="$WORK/repo"
STATE_DIR="$WORK/state"
MANIFEST_GEN="$WORK/${APP_ID}.local.json"
DIST="$ROOT/target/dist"

mkdir -p "$WORK" "$SHERPA_STAGE" "$DIST"

# Stage the pinned sherpa-onnx static archive for offline flatpak-builder runs.
SHERPA_FILE="$SHERPA_STAGE/$SHERPA_ARCHIVE"
if [ ! -f "$SHERPA_FILE" ]; then
  if [ -n "${SHERPA_ONNX_ARCHIVE_DIR:-}" ] && [ -f "$SHERPA_ONNX_ARCHIVE_DIR/$SHERPA_ARCHIVE" ]; then
    cp "$SHERPA_ONNX_ARCHIVE_DIR/$SHERPA_ARCHIVE" "$SHERPA_FILE"
  elif [ -f "$ROOT/target/sherpa-onnx-prebuilt/$SHERPA_ARCHIVE" ]; then
    cp "$ROOT/target/sherpa-onnx-prebuilt/$SHERPA_ARCHIVE" "$SHERPA_FILE"
  else
    echo "Downloading $SHERPA_URL..."
    curl -fsSL "$SHERPA_URL" -o "${SHERPA_FILE}.tmp"
    mv "${SHERPA_FILE}.tmp" "$SHERPA_FILE"
  fi
fi

ACTUAL_SHA="$(sha256sum "$SHERPA_FILE" | awk '{print $1}')"
if [ "$ACTUAL_SHA" != "$SHERPA_SHA256" ]; then
  echo "error: checksum mismatch for $SHERPA_FILE (got $ACTUAL_SHA, expected $SHERPA_SHA256)" >&2
  exit 1
fi

# Copy the workspace without build outputs or local models, then vendor crates.
echo "Staging clean source tree & vendoring Cargo dependencies (--locked)..."
rm -rf "$SRC_STAGE"
mkdir -p "$SRC_STAGE"
python3 - "$ROOT" "$SRC_STAGE" <<'PY'
import pathlib, shutil, sys

root = pathlib.Path(sys.argv[1])
dst = pathlib.Path(sys.argv[2])
skip_top = {"target", ".git", "models", "evaluation", ".flatpak-builder"}

for item in root.iterdir():
    if item.name in skip_top:
        continue
    target = dst / item.name
    if item.is_dir():
        shutil.copytree(item, target, symlinks=True)
    else:
        shutil.copy2(item, target)
PY

VENDOR_CFG="$WORK/vendor-config.toml"
(
  cd "$SRC_STAGE"
  cargo vendor --locked vendor > "$VENDOR_CFG"
  mkdir -p .cargo
  # Append vendored source config to any existing .cargo/config.toml.
  printf '\n' >> .cargo/config.toml
  cat "$VENDOR_CFG" >> .cargo/config.toml
)

# Build a local manifest from packaging/flatpak/com.sankity.santhra.yml pointing to staged sources.
python3 - "$ROOT/packaging/flatpak/${APP_ID}.yml" "$MANIFEST_GEN" "$SRC_STAGE" "$SHERPA_FILE" "$SHERPA_SHA256" <<'PY'
import json, pathlib, sys

yml_path, out_path, src_stage, sherpa_file, sherpa_sha = sys.argv[1:6]
try:
    import yaml  # type: ignore
    manifest = yaml.safe_load(pathlib.Path(yml_path).read_text(encoding="utf-8"))
except ImportError:
    raise SystemExit("error: PyYAML (python3-yaml) is required to read the Flatpak YAML manifest")

manifest["modules"][0]["sources"] = [
    {"type": "dir", "path": src_stage},
    {
        "type": "file",
        "path": sherpa_file,
        "sha256": sherpa_sha,
        "dest": "sherpa-archives",
    },
]

pathlib.Path(out_path).write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
PY

echo "Building Flatpak ${APP_ID} v${VERSION} (${ARCH}, offline sandbox)..."
flatpak-builder \
  --user \
  --force-clean \
  --state-dir="$STATE_DIR" \
  --repo="$REPO_DIR" \
  "$BUILD_DIR" \
  "$MANIFEST_GEN"

BUNDLE="$DIST/santhra-${VERSION}-linux-${ARCH}.flatpak"
rm -f "$BUNDLE" "${BUNDLE}.sha256"
flatpak build-bundle \
  "$REPO_DIR" \
  "$BUNDLE" \
  "$APP_ID"

(cd "$DIST" && sha256sum "$(basename "$BUNDLE")" > "$(basename "$BUNDLE").sha256")
echo "Built $BUNDLE ($(du -h "$BUNDLE" | cut -f1))"
cat "${BUNDLE}.sha256"

if [ "$DO_INSTALL" -eq 1 ]; then
  echo "Installing ${APP_ID} into user Flatpak installation..."
  flatpak install --user -y --reinstall "$BUNDLE"
fi

if [ "$DO_SMOKE" -eq 1 ]; then
  echo "Running Flatpak sandbox smoke test..."
  flatpak run --command=sh "$APP_ID" -c '
    set -euo pipefail
    for bin in santhra-desktop santhra-cli santhra-translate pactl; do
      path="$(command -v "$bin")"
      echo "  [ok] $bin -> $path"
    done
    echo "  [ok] XDG_DATA_HOME=$XDG_DATA_HOME"
    echo "  [ok] XDG_CONFIG_HOME=$XDG_CONFIG_HOME"
    case "$XDG_DATA_HOME" in
      */.var/app/com.sankity.santhra/data) ;;
      *) echo "error: unexpected XDG_DATA_HOME: $XDG_DATA_HOME" >&2; exit 1 ;;
    esac
    santhra-cli models list >/dev/null
    echo "  [ok] santhra-cli models list"
    if pactl -f json list sink-inputs >/dev/null 2>&1; then
      echo "  [ok] pactl connected to host pipewire-pulse"
    else
      echo "  [warn] pactl did not reach a live audio session (expected in headless CI)"
    fi
  '
  echo "Flatpak smoke test passed!"
fi
