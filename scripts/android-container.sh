#!/usr/bin/env bash
# Build Santhra Android APKs inside the deterministic LTS container (podman or docker).
# Usage: scripts/android-container.sh [--rebuild-image] [android.sh args...]
# Example:
#   source ~/.config/santhra/android-signing.env
#   scripts/android-container.sh --abi arm64-v8a --release --build-only
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
IMAGE="${SANTHRA_ANDROID_IMAGE:-santhra-android-builder:1.0}"
REBUILD=0
PASS_ARGS=()

while [ "$#" -gt 0 ]; do
  case "$1" in
    --rebuild-image) REBUILD=1 ;;
    *) PASS_ARGS+=("$1") ;;
  esac
  shift
done

if command -v podman >/dev/null 2>&1; then
  ENGINE="podman"
elif command -v docker >/dev/null 2>&1; then
  ENGINE="docker"
else
  echo "error: podman or docker is required for containerized reproducible builds" >&2
  exit 1
fi

if [ "$REBUILD" -eq 1 ] || ! "$ENGINE" image inspect "$IMAGE" >/dev/null 2>&1; then
  echo "Building container image $IMAGE via $ENGINE..."
  "$ENGINE" build -t "$IMAGE" -f "$ROOT/docker/Containerfile.android" "$ROOT"
fi

RUN_ARGS=(
  run --rm
  -v "$ROOT:/workspace"
  -w /workspace
)

# Reuse host cargo git/registry caches for fast incremental builds without mutating container image.
HOST_CARGO_CACHE="${SANTHRA_CONTAINER_CARGO_CACHE:-$HOME/.cache/santhra-android-cargo}"
mkdir -p "$HOST_CARGO_CACHE/registry" "$HOST_CARGO_CACHE/git"
RUN_ARGS+=(
  -v "$HOST_CARGO_CACHE/registry:/opt/cargo/registry"
  -v "$HOST_CARGO_CACHE/git:/opt/cargo/git"
)

if [ -n "${SHERPA_ONNX_ARCHIVE_DIR:-}" ] && [ -d "${SHERPA_ONNX_ARCHIVE_DIR}" ]; then
  RUN_ARGS+=(-v "${SHERPA_ONNX_ARCHIVE_DIR}:/sherpa-archives:ro" -e "SHERPA_ONNX_ARCHIVE_DIR=/sherpa-archives")
fi

if [ -n "${SOURCE_DATE_EPOCH:-}" ]; then
  RUN_ARGS+=(-e "SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH}")
fi

# Mount release keystore read-only if release credentials are provided.
KEYSTORE_HOST="${SANTHRA_KEYSTORE:-$HOME/.config/santhra/android-release.jks}"
if [ -n "${SANTHRA_KEYSTORE_PASS:-}" ] && [ -f "$KEYSTORE_HOST" ]; then
  RUN_ARGS+=(
    -v "$KEYSTORE_HOST:/run/secrets/android-release.jks:ro"
    -e "SANTHRA_KEYSTORE=/run/secrets/android-release.jks"
    -e "SANTHRA_KEY_ALIAS=${SANTHRA_KEY_ALIAS:-santhra}"
    -e "SANTHRA_KEYSTORE_PASS=${SANTHRA_KEYSTORE_PASS}"
    -e "SANTHRA_KEY_PASS=${SANTHRA_KEY_PASS:-}"
  )
fi
if [ -n "${SANTHRA_EXPECTED_CERT_SHA256:-}" ]; then
  RUN_ARGS+=(-e "SANTHRA_EXPECTED_CERT_SHA256=${SANTHRA_EXPECTED_CERT_SHA256}")
fi

exec "$ENGINE" "${RUN_ARGS[@]}" "$IMAGE" "${PASS_ARGS[@]}"
