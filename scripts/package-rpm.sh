#!/usr/bin/env bash
# Build and audit a cross-distro portable RPM (.rpm) from packaging/rpm/santhra.spec.
# Defaults to an almalinux:9 container (glibc 2.34) for compatibility across
# Fedora, RHEL/CentOS Stream/Rocky/Alma 9+, openSUSE Leap/Tumbleweed, and Mageia.
# Usage: scripts/package-rpm.sh [--container] [--image <image>] [--nocheck]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
USE_CONTAINER=0
NOCHECK=0
CONTAINER_IMAGE="almalinux:9"
CUSTOM_IMAGE=0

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
      CUSTOM_IMAGE=1
      USE_CONTAINER=1
      shift 2
      ;;
    --nocheck)
      NOCHECK=1
      shift
      ;;
    *)
      echo "Usage: $0 [--container] [--image <image>] [--nocheck]" >&2
      exit 1
      ;;
  esac
done

for cmd in cargo python3 tar gzip zstd sha256sum; do
  if ! command -v "$cmd" >/dev/null 2>&1; then
    echo "error: required tool '$cmd' not found on PATH" >&2
    exit 1
  fi
done

ARCH="$(uname -m)"
SHERPA_ARCHIVE="sherpa-onnx-v2.0.4-linux-x64-static-lib.tar.bz2"

if [ -z "${SOURCE_DATE_EPOCH:-}" ]; then
  SOURCE_DATE_EPOCH="$(git -C "$ROOT" log -1 --format=%ct 2>/dev/null || echo 0)"
fi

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
RPM_VERSION="${VERSION//-/\~}"

WORK="$ROOT/target/rpm"
TOPDIR="$WORK/rpmbuild"
SOURCES="$TOPDIR/SOURCES"
SPECS="$TOPDIR/SPECS"
RPMS="$TOPDIR/RPMS"
STAGE="$WORK/santhra-${RPM_VERSION}"
VENDOR_STAGE="$WORK/vendor-stage"
DIST="$ROOT/target/dist"

rm -rf "$WORK"
mkdir -p "$SOURCES" "$SPECS" "$RPMS" "$DIST"

# Stage the pinned sherpa-onnx static archive for offline rpmbuild runs.
SHERPA_FILE="$SOURCES/$SHERPA_ARCHIVE"
if [ -n "${SHERPA_ONNX_ARCHIVE_DIR:-}" ] && [ -f "$SHERPA_ONNX_ARCHIVE_DIR/$SHERPA_ARCHIVE" ]; then
  cp "$SHERPA_ONNX_ARCHIVE_DIR/$SHERPA_ARCHIVE" "$SHERPA_FILE"
elif [ -f "$ROOT/target/sherpa-onnx-prebuilt/$SHERPA_ARCHIVE" ]; then
  cp "$ROOT/target/sherpa-onnx-prebuilt/$SHERPA_ARCHIVE" "$SHERPA_FILE"
fi
"$ROOT/scripts/fetch-sherpa-onnx.sh" --platform linux-x64 --dir "$SOURCES"

# Stage a clean source tree and vendor Cargo crates (--locked) for offline rpmbuild.
echo "Staging clean source archive & vendoring Cargo dependencies (--locked)..."
mkdir -p "$STAGE" "$VENDOR_STAGE"
python3 - "$ROOT" "$STAGE" <<'PY'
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
  cd "$STAGE"
  cargo vendor --locked vendor > "$VENDOR_STAGE/vendor-config.toml"
)
mv "$STAGE/vendor" "$VENDOR_STAGE/vendor"

tar --sort=name \
  --mtime="@${SOURCE_DATE_EPOCH}" \
  --owner=0 --group=0 --numeric-owner \
  -C "$WORK" -cf - "santhra-${RPM_VERSION}" \
  | gzip -n -6 > "$SOURCES/santhra-${RPM_VERSION}.tar.gz"

tar --sort=name \
  --mtime="@${SOURCE_DATE_EPOCH}" \
  --owner=0 --group=0 --numeric-owner \
  -C "$VENDOR_STAGE" -cf - vendor vendor-config.toml \
  | zstd -T0 -3 -q -o "$SOURCES/santhra-${RPM_VERSION}-vendor.tar.zst"

rm -rf "$STAGE" "$VENDOR_STAGE"

# Copy spec file and keep Version in sync with Cargo.toml.
python3 - "$ROOT/packaging/rpm/santhra.spec" "$SPECS/santhra.spec" "$RPM_VERSION" <<'PY'
import pathlib, re, sys

src_path, dst_path, rpm_ver = sys.argv[1:4]
text = pathlib.Path(src_path).read_text(encoding="utf-8")
text, count = re.subn(r"^(Version:\s+).*$", rf"\g<1>{rpm_ver}", text, count=1, flags=re.MULTILINE)
if count != 1:
    raise SystemExit(f"failed to patch Version in {src_path}")
pathlib.Path(dst_path).write_text(text, encoding="utf-8")
PY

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

  RPMBUILD_FLAGS=(-bb --define "_topdir /work/rpmbuild")
  if [ "$CUSTOM_IMAGE" -eq 0 ]; then
    # Omit distro-specific dist tag (e.g. .el9) for the portable cross-distro RPM.
    RPMBUILD_FLAGS+=(--define "dist %{nil}")
  fi
  if [ "$NOCHECK" -eq 1 ]; then
    RPMBUILD_FLAGS+=(--nocheck)
  fi

  cat > "$WORK/container-build.sh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail

cleanup() {
  if [ -n "${HOST_UID:-}" ] && [ -n "${HOST_GID:-}" ]; then
    chown -R "${HOST_UID}:${HOST_GID}" /work 2>/dev/null || true
  fi
}
trap cleanup EXIT

if grep -qiE 'almalinux|rocky|centos|rhel' /etc/os-release; then
  dnf install -y epel-release
  dnf install -y --enablerepo=crb --setopt=install_weak_deps=False \
    appstream \
    clang-devel \
    cmake \
    desktop-file-utils \
    gcc-c++ \
    libxkbcommon-devel \
    pipewire-devel \
    pkgconf-pkg-config \
    rpm-build \
    rpmlint \
    rust-srpm-macros \
    zstd

  # Enterprise Linux 9 ships an older system Rust; install the workspace toolchain via rustup.
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
    | sh -s -- -y --profile minimal --default-toolchain "${RUST_TOOLCHAIN}"
  export PATH="$HOME/.cargo/bin:$PATH"
  export RUSTUP_TOOLCHAIN="${RUST_TOOLCHAIN}"
  rustc --version
  cargo --version

  # --nodeps skips the RPM 'rust >= 1.98.0' package check since rustup provides rustc/cargo.
  rpmbuild --nodeps "$@" /work/rpmbuild/SPECS/santhra.spec
else
  dnf install -y --setopt=install_weak_deps=False \
    appstream \
    cargo \
    clang-devel \
    cmake \
    desktop-file-utils \
    gcc-c++ \
    libxkbcommon-devel \
    pipewire-devel \
    pkgconf-pkg-config \
    rpm-build \
    rpmlint \
    rust \
    rust-srpm-macros \
    zstd

  rpmbuild "$@" /work/rpmbuild/SPECS/santhra.spec
fi

RPM_FILE="$(find /work/rpmbuild/RPMS -type f -name 'santhra-*.rpm' | head -n 1)"
if [ -z "$RPM_FILE" ]; then
  echo "error: no built santhra-*.rpm found in /work/rpmbuild/RPMS" >&2
  exit 1
fi

echo "Running rpmlint audit on santhra.spec and $(basename "$RPM_FILE")..."
RPMLINT_OUT="$(rpmlint /work/rpmbuild/SPECS/santhra.spec "$RPM_FILE" || true)"
printf '%s\n' "$RPMLINT_OUT"
if printf '%s\n' "$RPMLINT_OUT" | grep -q ': E: '; then
  echo "error: rpmlint reported errors" >&2
  exit 1
fi

echo "--- RPM FILE LIST ---"
rpm -qpl "$RPM_FILE"
echo "--- RPM LICENSE FILES ---"
rpm -qp --licensefiles "$RPM_FILE"
echo "--- RPM REQUIRES ---"
rpm -qp --requires "$RPM_FILE"
echo "--- RPM RECOMMENDS ---"
rpm -qp --recommends "$RPM_FILE"
EOF
  chmod 0755 "$WORK/container-build.sh"

  echo "Building portable RPM inside ${CONTAINER_IMAGE} (${CONTAINER_RT})..."
  RUN_ENV=(-e "RUST_TOOLCHAIN=${RUST_TOOLCHAIN}")
  if [ "$CONTAINER_RT" = "docker" ]; then
    RUN_ENV+=(-e "HOST_UID=$(id -u)" -e "HOST_GID=$(id -g)")
  fi
  "$CONTAINER_RT" run --rm \
    "${RUN_ENV[@]}" \
    -v "$WORK:/work" \
    "$CONTAINER_IMAGE" \
    bash /work/container-build.sh "${RPMBUILD_FLAGS[@]}"
else
  for cmd in rpmbuild rpmlint rpm; do
    if ! command -v "$cmd" >/dev/null 2>&1; then
      echo "error: required tool '$cmd' not found on PATH (use --container on non-RPM hosts)" >&2
      exit 1
    fi
  done

  NATIVE_FLAGS=(-bb --define "_topdir $TOPDIR")
  if [ "$NOCHECK" -eq 1 ]; then
    NATIVE_FLAGS+=(--nocheck)
  fi

  echo "Building RPM natively with rpmbuild..."
  rpmbuild "${NATIVE_FLAGS[@]}" "$SPECS/santhra.spec"

  RPM_FILE="$(find "$RPMS" -type f -name "santhra-*.${ARCH}.rpm" | head -n 1)"
  if [ -z "$RPM_FILE" ]; then
    echo "error: no built santhra-*.${ARCH}.rpm found in $RPMS" >&2
    exit 1
  fi

  echo "Running rpmlint audit on santhra.spec and $(basename "$RPM_FILE")..."
  RPMLINT_OUT="$(rpmlint "$SPECS/santhra.spec" "$RPM_FILE" || true)"
  printf '%s\n' "$RPMLINT_OUT"
  if printf '%s\n' "$RPMLINT_OUT" | grep -q ': E: '; then
    echo "error: rpmlint reported errors" >&2
    exit 1
  fi
fi

RPM_FILE="$(find "$RPMS" -type f -name "santhra-*.${ARCH}.rpm" | head -n 1)"
if [ -z "$RPM_FILE" ]; then
  echo "error: built RPM package not found in $RPMS" >&2
  exit 1
fi

RPM_NAME="$(basename "$RPM_FILE")"
rm -f "$DIST"/santhra-*.rpm "$DIST"/santhra-*.rpm.sha256
cp "$RPM_FILE" "$DIST/$RPM_NAME"
(cd "$DIST" && sha256sum "$RPM_NAME" > "${RPM_NAME}.sha256")

echo "Built $DIST/$RPM_NAME ($(du -h "$DIST/$RPM_NAME" | cut -f1))"
cat "$DIST/${RPM_NAME}.sha256"
