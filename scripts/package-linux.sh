#!/usr/bin/env bash
# Package reproducible Linux x86_64 release archive for Santhra (desktop + CLI + translate sidecar).
# Usage: scripts/package-linux.sh
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ARCH="$(uname -m)"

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

export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }--remap-path-prefix=$ROOT=. --remap-path-prefix=$HOME=."
export CFLAGS="${CFLAGS:+$CFLAGS }-ffile-prefix-map=$ROOT=. -ffile-prefix-map=$HOME=. -Wdate-time"
export CXXFLAGS="${CXXFLAGS:+$CXXFLAGS }-ffile-prefix-map=$ROOT=. -ffile-prefix-map=$HOME=. -Wdate-time"

echo "Building Santhra v${VERSION} (Linux ${ARCH}, release, --locked)..."
cargo build --locked --release --manifest-path "$ROOT/Cargo.toml" \
  -p santhra-desktop -p santhra-cli -p santhra-translate

STAGE_NAME="santhra-${VERSION}-linux-${ARCH}"
DIST="$ROOT/target/dist"
STAGE="$DIST/$STAGE_NAME"
rm -rf "$STAGE"
mkdir -p \
  "$STAGE/bin" \
  "$STAGE/share/applications" \
  "$STAGE/share/icons/hicolor/scalable/apps" \
  "$STAGE/share/metainfo"

install -m 0755 "$ROOT/target/release/santhra-desktop" "$STAGE/bin/santhra-desktop"
install -m 0755 "$ROOT/target/release/santhra-cli" "$STAGE/bin/santhra-cli"
install -m 0755 "$ROOT/target/release/santhra-translate" "$STAGE/bin/santhra-translate"
install -m 0644 "$ROOT/apps/desktop/com.sankity.santhra.desktop" \
  "$STAGE/share/applications/com.sankity.santhra.desktop"
install -m 0644 "$ROOT/apps/desktop/assets/com.sankity.santhra.svg" \
  "$STAGE/share/icons/hicolor/scalable/apps/com.sankity.santhra.svg"
install -m 0644 "$ROOT/apps/desktop/com.sankity.santhra.metainfo.xml" \
  "$STAGE/share/metainfo/com.sankity.santhra.metainfo.xml"
install -m 0644 "$ROOT/LICENSE" "$STAGE/LICENSE"
install -m 0644 "$ROOT/THIRD_PARTY_LICENSES.md" "$STAGE/THIRD_PARTY_LICENSES.md"

cat > "$STAGE/install.sh" <<'EOF'
#!/usr/bin/env bash
# User-local installer for Santhra (~/.local).
set -euo pipefail
DIR="$(cd "$(dirname "$0")" && pwd)"
PREFIX="${PREFIX:-$HOME/.local}"

install -Dm755 "$DIR/bin/santhra-desktop" "$PREFIX/bin/santhra-desktop"
install -Dm755 "$DIR/bin/santhra-cli" "$PREFIX/bin/santhra-cli"
install -Dm755 "$DIR/bin/santhra-translate" "$PREFIX/bin/santhra-translate"
install -Dm644 "$DIR/share/applications/com.sankity.santhra.desktop" \
  "$PREFIX/share/applications/com.sankity.santhra.desktop"
install -Dm644 "$DIR/share/icons/hicolor/scalable/apps/com.sankity.santhra.svg" \
  "$PREFIX/share/icons/hicolor/scalable/apps/com.sankity.santhra.svg"
install -Dm644 "$DIR/share/metainfo/com.sankity.santhra.metainfo.xml" \
  "$PREFIX/share/metainfo/com.sankity.santhra.metainfo.xml"

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$PREFIX/share/applications" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "$PREFIX/share/icons/hicolor" >/dev/null 2>&1 || true
fi

echo "Installed Santhra into $PREFIX (ensure $PREFIX/bin is on PATH)."
EOF
chmod 0755 "$STAGE/install.sh"

{
  echo "commit=$(git -C "$ROOT" rev-parse HEAD 2>/dev/null || echo unknown)"
  echo "version=${VERSION} platform=linux-${ARCH}"
  echo "source_date_epoch=${SOURCE_DATE_EPOCH}"
  echo "rustc=$(rustc --version)"
  echo "cargo=$(cargo --version)"
  (cd "$STAGE" && sha256sum bin/santhra-desktop bin/santhra-cli bin/santhra-translate)
} > "$STAGE/build-info.txt"

ARCHIVE="$DIST/${STAGE_NAME}.tar.gz"
rm -f "$ARCHIVE" "${ARCHIVE}.sha256"
tar --sort=name \
  --mtime="@${SOURCE_DATE_EPOCH}" \
  --owner=0 --group=0 --numeric-owner \
  -C "$DIST" -cf - "$STAGE_NAME" \
  | gzip -n -9 > "$ARCHIVE"

(cd "$DIST" && sha256sum "$(basename "$ARCHIVE")" > "$(basename "$ARCHIVE").sha256")
cp "$STAGE/build-info.txt" "$DIST/${STAGE_NAME}-build-info.txt"

echo "Built $ARCHIVE ($(du -h "$ARCHIVE" | cut -f1))"
cat "${ARCHIVE}.sha256"
