#!/usr/bin/env bash
# Build and audit a cross-distro Debian (.deb) package following Debian Policy.
# Defaults to a debian:12 (Bookworm) container (glibc 2.36, libpipewire 0.3.65)
# with t64-safe PipeWire deps for compatibility across Debian 12/13+,
# Ubuntu 24.04+, Linux Mint 22+/LMDE 6+, Pop!_OS 24.04+, elementary OS 8+, and MX Linux 23+.
# Usage: scripts/package-deb.sh [--container] [--image <image>] [--skip-build] [--nocheck]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
USE_CONTAINER=0
SKIP_BUILD=0
NOCHECK=0
CONTAINER_IMAGE="debian:12"

while [ "$#" -gt 0 ]; do
  case "$1" in
    --container)
      USE_CONTAINER=1
      shift
      ;;
    --image)
      if [ "$#" -lt 2 ]; then
        echo "error: --image requires an argument" >&2
        exit 1
      fi
      CONTAINER_IMAGE="$2"
      USE_CONTAINER=1
      shift 2
      ;;
    --skip-build)
      SKIP_BUILD=1
      shift
      ;;
    --nocheck)
      NOCHECK=1
      shift
      ;;
    *)
      echo "Usage: $0 [--container] [--image <image>] [--skip-build] [--nocheck]" >&2
      exit 1
      ;;
  esac
done

for cmd in cargo python3 tar gzip sha256sum; do
  if ! command -v "$cmd" >/dev/null 2>&1; then
    echo "error: required tool '$cmd' not found on PATH" >&2
    exit 1
  fi
done

SHERPA_ARCHIVE="sherpa-onnx-v2.0.4-linux-x64-static-lib.tar.bz2"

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
RUST_TOOLCHAIN="$(python3 - "$ROOT/rust-toolchain.toml" <<'PY'
import sys, tomllib
with open(sys.argv[1], "rb") as f:
    print(tomllib.load(f)["toolchain"]["channel"])
PY
)"
DEB_VERSION="${VERSION//-/\~}-1"
DEB_ARCH="amd64"

WORK="$ROOT/target/deb"
OUT_DIR="$WORK/out"
DIST="$ROOT/target/dist"
OUT_NAME="santhra_${DEB_VERSION}_${DEB_ARCH}.deb"

rm -rf "$WORK"
mkdir -p "$WORK" "$OUT_DIR" "$DIST"

assemble_deb() {
  local src_root="$1"
  local bin_dir="$2"
  local out_file="$3"
  local pkg_root="$4"

  rm -rf "$pkg_root"
  mkdir -p \
    "$pkg_root/DEBIAN" \
    "$pkg_root/usr/bin" \
    "$pkg_root/usr/libexec/santhra" \
    "$pkg_root/usr/share/applications" \
    "$pkg_root/usr/share/metainfo" \
    "$pkg_root/usr/share/icons/hicolor/scalable/apps" \
    "$pkg_root/usr/share/icons/hicolor/symbolic/apps" \
    "$pkg_root/usr/share/icons/hicolor/128x128/apps" \
    "$pkg_root/usr/share/icons/hicolor/256x256/apps" \
    "$pkg_root/usr/share/icons/hicolor/512x512/apps" \
    "$pkg_root/usr/share/doc/santhra"

  install -m 0755 "$bin_dir/santhra-desktop" "$pkg_root/usr/bin/santhra-desktop"
  install -m 0755 "$bin_dir/santhra-cli" "$pkg_root/usr/bin/santhra-cli"
  install -m 0755 "$bin_dir/santhra-translate" "$pkg_root/usr/libexec/santhra/santhra-translate"

  # Debian Policy 10.1: strip binaries removing .comment and .note sections.
  strip --strip-unneeded --remove-section=.comment --remove-section=.note \
    "$pkg_root/usr/bin/santhra-desktop" \
    "$pkg_root/usr/bin/santhra-cli" \
    "$pkg_root/usr/libexec/santhra/santhra-translate"

  install -m 0644 "$src_root/apps/desktop/com.sankity.santhra.desktop" \
    "$pkg_root/usr/share/applications/com.sankity.santhra.desktop"
  install -m 0644 "$src_root/apps/desktop/com.sankity.santhra.metainfo.xml" \
    "$pkg_root/usr/share/metainfo/com.sankity.santhra.metainfo.xml"
  install -m 0644 "$src_root/apps/desktop/assets/com.sankity.santhra.svg" \
    "$pkg_root/usr/share/icons/hicolor/scalable/apps/com.sankity.santhra.svg"
  install -m 0644 "$src_root/apps/desktop/assets/com.sankity.santhra-symbolic.svg" \
    "$pkg_root/usr/share/icons/hicolor/symbolic/apps/com.sankity.santhra-symbolic.svg"
  for size in 128 256 512; do
    install -m 0644 "$src_root/apps/desktop/assets/icons/${size}x${size}/com.sankity.santhra.png" \
      "$pkg_root/usr/share/icons/hicolor/${size}x${size}/apps/com.sankity.santhra.png"
  done

  install -m 0644 "$src_root/packaging/deb/copyright" \
    "$pkg_root/usr/share/doc/santhra/copyright"
  gzip -9n -c "$src_root/packaging/deb/changelog" \
    > "$pkg_root/usr/share/doc/santhra/changelog.Debian.gz"
  gzip -9n -c "$src_root/THIRD_PARTY_LICENSES.md" \
    > "$pkg_root/usr/share/doc/santhra/THIRD_PARTY_LICENSES.md.gz"
  chmod 0644 \
    "$pkg_root/usr/share/doc/santhra/changelog.Debian.gz" \
    "$pkg_root/usr/share/doc/santhra/THIRD_PARTY_LICENSES.md.gz"

  local installed_size
  installed_size="$(du -sk "$pkg_root/usr" | awk '{print $1}')"

  cat > "$pkg_root/DEBIAN/control" <<EOF
Package: santhra
Version: ${DEB_VERSION}
Architecture: ${DEB_ARCH}
Maintainer: sankity <rifkisani.rs@gmail.com>
Installed-Size: ${installed_size}
Section: sound
Priority: optional
Homepage: https://github.com/sankity/santhra
Depends: libc6 (>= 2.36), libgcc-s1 (>= 3.3), libstdc++6 (>= 12), libpipewire-0.3-0 | libpipewire-0.3-0t64, libxkbcommon0, hicolor-icon-theme
Recommends: pulseaudio-utils, libxkbcommon-x11-0, xdg-desktop-portal
Description: Offline live captions and translation for system audio
 Santhra captures system audio locally using PipeWire and produces real-time
 offline streaming captions with sherpa-onnx.
 .
 Includes the desktop application (santhra-desktop), terminal CLI
 (santhra-cli), searchable SQLite transcript history, and an optional local
 neural translation helper.
EOF
  chmod 0644 "$pkg_root/DEBIAN/control"

  (
    cd "$pkg_root"
    find usr -type f -print0 | LC_ALL=C sort -z | xargs -0 md5sum > DEBIAN/md5sums
  )
  chmod 0644 "$pkg_root/DEBIAN/md5sums"
  find "$pkg_root" -type d -exec chmod 0755 {} +

  dpkg-deb --root-owner-group -Zxz --build "$pkg_root" "$out_file"
}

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

  # Stage the pinned sherpa-onnx static archive for offline builds.
  SHERPA_DIR="$WORK/sherpa"
  mkdir -p "$SHERPA_DIR"
  if [ -n "${SHERPA_ONNX_ARCHIVE_DIR:-}" ] && [ -f "$SHERPA_ONNX_ARCHIVE_DIR/$SHERPA_ARCHIVE" ]; then
    cp "$SHERPA_ONNX_ARCHIVE_DIR/$SHERPA_ARCHIVE" "$SHERPA_DIR/$SHERPA_ARCHIVE"
  elif [ -f "$ROOT/target/sherpa-onnx-prebuilt/$SHERPA_ARCHIVE" ]; then
    cp "$ROOT/target/sherpa-onnx-prebuilt/$SHERPA_ARCHIVE" "$SHERPA_DIR/$SHERPA_ARCHIVE"
  fi
  "$ROOT/scripts/fetch-sherpa-onnx.sh" --platform linux-x64 --dir "$SHERPA_DIR"

  # Stage a clean source tree & vendor Cargo dependencies (--locked) for offline builds.
  echo "Staging clean source tree & vendoring Cargo dependencies (--locked)..."
  SRC_STAGE="$WORK/src"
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

  (
    cd "$SRC_STAGE"
    cargo vendor --locked vendor > "$WORK/vendor-config.toml"
    mkdir -p .cargo
    printf '\n' >> .cargo/config.toml
    cat "$WORK/vendor-config.toml" >> .cargo/config.toml
  )
  rm -f "$WORK/vendor-config.toml"

  cat > "$WORK/container-build.sh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail

cleanup() {
  if [ -n "${HOST_UID:-}" ] && [ -n "${HOST_GID:-}" ]; then
    chown -R "${HOST_UID}:${HOST_GID}" /work 2>/dev/null || true
  fi
}
trap cleanup EXIT

export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq --no-install-recommends \
  appstream \
  binutils \
  build-essential \
  ca-certificates \
  cmake \
  curl \
  desktop-file-utils \
  dpkg-dev \
  libclang-dev \
  libpipewire-0.3-dev \
  libspa-0.2-dev \
  libxkbcommon-dev \
  lintian \
  pkg-config

curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
  | sh -s -- -y --profile minimal --default-toolchain "${RUST_TOOLCHAIN}"
export PATH="$HOME/.cargo/bin:$PATH"
export RUSTUP_TOOLCHAIN="${RUST_TOOLCHAIN}"
export SHERPA_ONNX_ARCHIVE_DIR=/work/sherpa
export CARGO_TARGET_DIR=/work/src/target
export RUSTFLAGS="--remap-path-prefix=/work/src=. --remap-path-prefix=$HOME=."
export CFLAGS="-ffile-prefix-map=/work/src=. -ffile-prefix-map=$HOME=. -Wdate-time"
export CXXFLAGS="-ffile-prefix-map=/work/src=. -ffile-prefix-map=$HOME=. -Wdate-time"

cd /work/src
rustc --version
cargo --version

cargo build --frozen --release \
  -p santhra-desktop \
  -p santhra-cli \
  -p santhra-translate

if [ "${NOCHECK}" != "1" ]; then
  if desktop-file-validate --version 2>/dev/null | grep -qE '0\.(2[7-9]|[3-9][0-9])|[1-9]\.'; then
    desktop-file-validate apps/desktop/com.sankity.santhra.desktop
  fi
  appstreamcli validate --no-net apps/desktop/com.sankity.santhra.metainfo.xml
  cargo test --frozen --release --workspace --exclude santhra-android
fi

PKG_ROOT="/work/pkgroot"
rm -rf "$PKG_ROOT"
mkdir -p \
  "$PKG_ROOT/DEBIAN" \
  "$PKG_ROOT/usr/bin" \
  "$PKG_ROOT/usr/libexec/santhra" \
  "$PKG_ROOT/usr/share/applications" \
  "$PKG_ROOT/usr/share/metainfo" \
  "$PKG_ROOT/usr/share/icons/hicolor/scalable/apps" \
  "$PKG_ROOT/usr/share/icons/hicolor/symbolic/apps" \
  "$PKG_ROOT/usr/share/icons/hicolor/128x128/apps" \
  "$PKG_ROOT/usr/share/icons/hicolor/256x256/apps" \
  "$PKG_ROOT/usr/share/icons/hicolor/512x512/apps" \
  "$PKG_ROOT/usr/share/doc/santhra"

install -m 0755 target/release/santhra-desktop "$PKG_ROOT/usr/bin/santhra-desktop"
install -m 0755 target/release/santhra-cli "$PKG_ROOT/usr/bin/santhra-cli"
install -m 0755 target/release/santhra-translate "$PKG_ROOT/usr/libexec/santhra/santhra-translate"

strip --strip-unneeded --remove-section=.comment --remove-section=.note \
  "$PKG_ROOT/usr/bin/santhra-desktop" \
  "$PKG_ROOT/usr/bin/santhra-cli" \
  "$PKG_ROOT/usr/libexec/santhra/santhra-translate"

install -m 0644 apps/desktop/com.sankity.santhra.desktop \
  "$PKG_ROOT/usr/share/applications/com.sankity.santhra.desktop"
install -m 0644 apps/desktop/com.sankity.santhra.metainfo.xml \
  "$PKG_ROOT/usr/share/metainfo/com.sankity.santhra.metainfo.xml"
install -m 0644 apps/desktop/assets/com.sankity.santhra.svg \
  "$PKG_ROOT/usr/share/icons/hicolor/scalable/apps/com.sankity.santhra.svg"
install -m 0644 apps/desktop/assets/com.sankity.santhra-symbolic.svg \
  "$PKG_ROOT/usr/share/icons/hicolor/symbolic/apps/com.sankity.santhra-symbolic.svg"
for size in 128 256 512; do
  install -m 0644 "apps/desktop/assets/icons/${size}x${size}/com.sankity.santhra.png" \
    "$PKG_ROOT/usr/share/icons/hicolor/${size}x${size}/apps/com.sankity.santhra.png"
done

install -m 0644 packaging/deb/copyright "$PKG_ROOT/usr/share/doc/santhra/copyright"
gzip -9n -c packaging/deb/changelog > "$PKG_ROOT/usr/share/doc/santhra/changelog.Debian.gz"
gzip -9n -c THIRD_PARTY_LICENSES.md > "$PKG_ROOT/usr/share/doc/santhra/THIRD_PARTY_LICENSES.md.gz"
chmod 0644 \
  "$PKG_ROOT/usr/share/doc/santhra/changelog.Debian.gz" \
  "$PKG_ROOT/usr/share/doc/santhra/THIRD_PARTY_LICENSES.md.gz"

INSTALLED_SIZE="$(du -sk "$PKG_ROOT/usr" | awk '{print $1}')"

cat > "$PKG_ROOT/DEBIAN/control" <<CTRL
Package: santhra
Version: ${DEB_VERSION}
Architecture: ${DEB_ARCH}
Maintainer: sankity <rifkisani.rs@gmail.com>
Installed-Size: ${INSTALLED_SIZE}
Section: sound
Priority: optional
Homepage: https://github.com/sankity/santhra
Depends: libc6 (>= 2.36), libgcc-s1 (>= 3.3), libstdc++6 (>= 12), libpipewire-0.3-0 | libpipewire-0.3-0t64, libxkbcommon0, hicolor-icon-theme
Recommends: pulseaudio-utils, libxkbcommon-x11-0, xdg-desktop-portal
Description: Offline live captions and translation for system audio
 Santhra captures system audio locally using PipeWire and produces real-time
 offline streaming captions with sherpa-onnx.
 .
 Includes the desktop application (santhra-desktop), terminal CLI
 (santhra-cli), searchable SQLite transcript history, and an optional local
 neural translation helper.
CTRL
chmod 0644 "$PKG_ROOT/DEBIAN/control"

(
  cd "$PKG_ROOT"
  find usr -type f -print0 | LC_ALL=C sort -z | xargs -0 md5sum > DEBIAN/md5sums
)
chmod 0644 "$PKG_ROOT/DEBIAN/md5sums"
find "$PKG_ROOT" -type d -exec chmod 0755 {} +

DEB_OUT="/work/out/${OUT_NAME}"
dpkg-deb --root-owner-group -Zxz --build "$PKG_ROOT" "$DEB_OUT"

echo "=== MAX GLIBC / GLIBCXX SYMBOLS ==="
for b in "$PKG_ROOT/usr/bin/santhra-desktop" "$PKG_ROOT/usr/bin/santhra-cli" "$PKG_ROOT/usr/libexec/santhra/santhra-translate"; do
  printf '%s: GLIBC=%s GLIBCXX=%s\n' \
    "$(basename "$b")" \
    "$(readelf -V "$b" | grep -oE 'GLIBC_[0-9.]+' | sort -Vu | tail -n 1)" \
    "$(readelf -V "$b" | grep -oE 'GLIBCXX_[0-9.]+' | sort -Vu | tail -n 1 || echo none)"
done

echo "=== DPKG-DEB INFO ==="
dpkg-deb -I "$DEB_OUT"
echo "=== DPKG-DEB CONTENTS ==="
dpkg-deb -c "$DEB_OUT"
echo "=== LINTIAN AUDIT ==="
lintian --tag-display-limit 0 --fail-on error "$DEB_OUT"
EOF
  chmod 0755 "$WORK/container-build.sh"

  echo "Building portable .deb inside ${CONTAINER_IMAGE} (${CONTAINER_RT})..."
  RUN_ENV=(
    -e "RUST_TOOLCHAIN=${RUST_TOOLCHAIN}"
    -e "DEB_VERSION=${DEB_VERSION}"
    -e "DEB_ARCH=${DEB_ARCH}"
    -e "OUT_NAME=${OUT_NAME}"
    -e "NOCHECK=${NOCHECK}"
    -e "SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH}"
  )
  if [ "$CONTAINER_RT" = "docker" ]; then
    RUN_ENV+=(-e "HOST_UID=$(id -u)" -e "HOST_GID=$(id -g)")
  fi
  "$CONTAINER_RT" run --rm \
    "${RUN_ENV[@]}" \
    -v "$WORK:/work" \
    "$CONTAINER_IMAGE" \
    bash /work/container-build.sh
else
  for cmd in dpkg-deb strip md5sum; do
    if ! command -v "$cmd" >/dev/null 2>&1; then
      echo "error: required tool '$cmd' not found on PATH (use --container on non-Debian hosts)" >&2
      exit 1
    fi
  done

  if [ "$SKIP_BUILD" -eq 0 ]; then
    export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }--remap-path-prefix=$ROOT=. --remap-path-prefix=$HOME=."
    export CFLAGS="${CFLAGS:+$CFLAGS }-ffile-prefix-map=$ROOT=. -ffile-prefix-map=$HOME=. -Wdate-time"
    export CXXFLAGS="${CXXFLAGS:+$CXXFLAGS }-ffile-prefix-map=$ROOT=. -ffile-prefix-map=$HOME=. -Wdate-time"
    echo "Building release binaries for Santhra v${VERSION}..."
    cargo build --locked --release --manifest-path "$ROOT/Cargo.toml" \
      -p santhra-desktop -p santhra-cli -p santhra-translate
  fi

  assemble_deb "$ROOT" "$ROOT/target/release" "$OUT_DIR/$OUT_NAME" "$WORK/pkgroot"
  if command -v lintian >/dev/null 2>&1; then
    lintian --tag-display-limit 0 --fail-on error "$OUT_DIR/$OUT_NAME"
  fi
fi

rm -f "$DIST"/santhra_*.deb "$DIST"/santhra_*.deb.sha256
cp "$OUT_DIR/$OUT_NAME" "$DIST/$OUT_NAME"
(cd "$DIST" && sha256sum "$OUT_NAME" > "${OUT_NAME}.sha256")

echo "Built $DIST/$OUT_NAME ($(du -h "$DIST/$OUT_NAME" | cut -f1))"
cat "$DIST/${OUT_NAME}.sha256"
