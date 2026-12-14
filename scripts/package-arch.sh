#!/usr/bin/env bash
# Build and audit a native Arch Linux package (.pkg.tar.zst) from packaging/aur/santhra/PKGBUILD.
# Usage: scripts/package-arch.sh [--container] [--nocheck]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
USE_CONTAINER=0
NOCHECK=0

for arg in "$@"; do
  case "$arg" in
    --container) USE_CONTAINER=1 ;;
    --nocheck) NOCHECK=1 ;;
    *)
      echo "Usage: $0 [--container] [--nocheck]" >&2
      exit 1
      ;;
  esac
done

for cmd in python3 tar gzip sha256sum; do
  if ! command -v "$cmd" >/dev/null 2>&1; then
    echo "error: required tool '$cmd' not found on PATH" >&2
    exit 1
  fi
done

ARCH="$(uname -m)"
SHERPA_ARCHIVE="sherpa-onnx-v2.0.3-linux-x64-static-lib.tar.bz2"

if [ -z "${SOURCE_DATE_EPOCH:-}" ]; then
  SOURCE_DATE_EPOCH="$(git -C "$ROOT" log -1 --format=%ct 2>/dev/null || echo 0)"
fi

VERSION="$(python3 - "$ROOT/Cargo.toml" <<'PY'
import sys, tomllib
with open(sys.argv[1], "rb") as f:
    print(tomllib.load(f)["workspace"]["package"]["version"])
PY
)"

WORK="$ROOT/target/arch"
SRC_STAGE="$WORK/santhra-${VERSION}"
SRC_TARBALL="$WORK/santhra-${VERSION}.tar.gz"
OUT_DIR="$WORK/out"
DIST="$ROOT/target/dist"

rm -rf "$WORK"
mkdir -p "$WORK" "$OUT_DIR" "$DIST"

# Stage the pinned sherpa-onnx static archive for offline makepkg builds.
SHERPA_FILE="$WORK/$SHERPA_ARCHIVE"
if [ -n "${SHERPA_ONNX_ARCHIVE_DIR:-}" ] && [ -f "$SHERPA_ONNX_ARCHIVE_DIR/$SHERPA_ARCHIVE" ]; then
  cp "$SHERPA_ONNX_ARCHIVE_DIR/$SHERPA_ARCHIVE" "$SHERPA_FILE"
elif [ -f "$ROOT/target/sherpa-onnx-prebuilt/$SHERPA_ARCHIVE" ]; then
  cp "$ROOT/target/sherpa-onnx-prebuilt/$SHERPA_ARCHIVE" "$SHERPA_FILE"
fi
"$ROOT/scripts/fetch-sherpa-onnx.sh" --platform linux-x64 --dir "$WORK"

# Stage a clean source tarball from the workspace so dry-run and local builds work pre-tag.
echo "Staging clean source archive santhra-${VERSION}.tar.gz..."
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

tar --sort=name \
  --mtime="@${SOURCE_DATE_EPOCH}" \
  --owner=0 --group=0 --numeric-owner \
  -C "$WORK" -cf - "santhra-${VERSION}" \
  | gzip -n -6 > "$SRC_TARBALL"
rm -rf "$SRC_STAGE"

SRC_SHA256="$(sha256sum "$SRC_TARBALL" | awk '{print $1}')"

# Mirror packaging/aur/santhra/PKGBUILD while pointing source[0] at the staged tarball.
python3 - "$ROOT/packaging/aur/santhra/PKGBUILD" "$WORK/PKGBUILD" "$VERSION" "$SRC_SHA256" <<'PY'
import pathlib, re, sys

src_path, dst_path, version, src_sha = sys.argv[1:5]
text = pathlib.Path(src_path).read_text(encoding="utf-8")

replacements = [
    (r"^pkgver=.*$", f"pkgver={version}"),
    (
        r'"\$\{pkgname\}-\$\{pkgver\}\.tar\.gz::\$\{url\}/archive/refs/tags/v\$\{pkgver\}\.tar\.gz"',
        '"${pkgname}-${pkgver}.tar.gz"',
    ),
    (r"(sha256sums=\(\n  ')[^']*(')", rf"\g<1>{src_sha}\g<2>"),
]
for pattern, repl in replacements:
    text, count = re.subn(pattern, repl, text, count=1, flags=re.MULTILINE)
    if count != 1:
        raise SystemExit(f"failed to patch {pattern!r} in {src_path}")

pathlib.Path(dst_path).write_text(text, encoding="utf-8")
PY

MAKEPKG_FLAGS=(--noconfirm --clean --force)
if [ "$NOCHECK" -eq 1 ]; then
  MAKEPKG_FLAGS+=(--nocheck)
fi

if [ "$USE_CONTAINER" -eq 1 ]; then
  CONTAINER_RT=""
  if command -v docker >/dev/null 2>&1; then
    CONTAINER_RT="docker"
  elif command -v podman >/dev/null 2>&1; then
    CONTAINER_RT="podman"
  else
    echo "error: --container requires docker or podman on PATH" >&2
    exit 1
  fi

  cat > "$WORK/container-build.sh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail

cleanup() {
  chown -R "${HOST_UID:-0}:${HOST_GID:-0}" /work 2>/dev/null || true
}
trap cleanup EXIT

pacman -Syu --noconfirm --needed \
  base-devel \
  clang \
  cmake \
  git \
  hicolor-icon-theme \
  libpipewire \
  libpulse \
  libxkbcommon \
  namcap \
  pkgconf \
  rust

useradd -m builder
chown -R builder:builder /work

su - builder -s /bin/bash -c "cd /work && PKGDEST=/work/out makepkg $*"

PKG_FILE="$(find /work/out -maxdepth 1 -type f -name 'santhra-[0-9]*-*.pkg.tar.zst' | head -n 1)"
if [ -z "$PKG_FILE" ]; then
  echo "error: no built santhra-*.pkg.tar.zst found in /work/out" >&2
  exit 1
fi

echo "Running namcap audit on PKGBUILD and $(basename "$PKG_FILE")..."
NAMCAP_OUT="$(namcap -i /work/PKGBUILD "$PKG_FILE")"
printf '%s\n' "$NAMCAP_OUT"
if printf '%s\n' "$NAMCAP_OUT" | grep -q ' E: '; then
  echo "error: namcap reported errors" >&2
  exit 1
fi
EOF
  chmod 0755 "$WORK/container-build.sh"

  echo "Building Arch Linux package inside archlinux:base-devel (${CONTAINER_RT})..."
  "$CONTAINER_RT" run --rm \
    -e "HOST_UID=$(id -u)" \
    -e "HOST_GID=$(id -g)" \
    -v "$WORK:/work" \
    archlinux:base-devel \
    bash /work/container-build.sh "${MAKEPKG_FLAGS[@]}"
else
  for cmd in makepkg namcap; do
    if ! command -v "$cmd" >/dev/null 2>&1; then
      echo "error: required tool '$cmd' not found on PATH (use --container on non-Arch hosts)" >&2
      exit 1
    fi
  done

  echo "Building Arch Linux package natively with makepkg..."
  (
    cd "$WORK"
    PKGDEST="$OUT_DIR" makepkg "${MAKEPKG_FLAGS[@]}"
  )

  PKG_FILE="$(find "$OUT_DIR" -maxdepth 1 -type f -name "santhra-${VERSION}-*-${ARCH}.pkg.tar.zst" | head -n 1)"
  if [ -z "$PKG_FILE" ]; then
    echo "error: no built santhra-${VERSION}-*-${ARCH}.pkg.tar.zst found in $OUT_DIR" >&2
    exit 1
  fi

  echo "Running namcap audit on PKGBUILD and $(basename "$PKG_FILE")..."
  NAMCAP_OUT="$(namcap -i "$WORK/PKGBUILD" "$PKG_FILE")"
  printf '%s\n' "$NAMCAP_OUT"
  if printf '%s\n' "$NAMCAP_OUT" | grep -q ' E: '; then
    echo "error: namcap reported errors" >&2
    exit 1
  fi
fi

PKG_FILE="$(find "$OUT_DIR" -maxdepth 1 -type f -name "santhra-${VERSION}-*-${ARCH}.pkg.tar.zst" | head -n 1)"
if [ -z "$PKG_FILE" ]; then
  echo "error: built Arch package not found in $OUT_DIR" >&2
  exit 1
fi

PKG_NAME="$(basename "$PKG_FILE")"
cp "$PKG_FILE" "$DIST/$PKG_NAME"
(cd "$DIST" && sha256sum "$PKG_NAME" > "${PKG_NAME}.sha256")

echo "Built $DIST/$PKG_NAME ($(du -h "$DIST/$PKG_NAME" | cut -f1))"
cat "$DIST/${PKG_NAME}.sha256"
