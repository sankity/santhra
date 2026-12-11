#!/usr/bin/env bash
# Build the Santhra Android APK without Gradle: cargo -> kotlinc -> d8 -> aapt2 -> zipalign -> apksigner.
# Usage: scripts/android.sh [--build-only] [--release] [--abi arm64-v8a|x86_64] [--install]
# Release builds pin the toolchain (see README "Android release") and sign with the
# release keystore from SANTHRA_KEYSTORE/SANTHRA_KEYSTORE_PASS/SANTHRA_KEY_PASS.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BUILD_ONLY=0
RELEASE=0
INSTALL=0
ABI="x86_64"

while [ "$#" -gt 0 ]; do
  case "$1" in
    --build-only) BUILD_ONLY=1 ;;
    --release) RELEASE=1 ;;
    --install) INSTALL=1 ;;
    --abi) shift; ABI="$1" ;;
    --help|-h) sed -n '2,3p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
  shift
done

case "$ABI" in
  arm64-v8a) TARGET="aarch64-linux-android" ;;
  x86_64) TARGET="x86_64-linux-android" ;;
  *) echo "unsupported ABI: $ABI (expected arm64-v8a or x86_64)" >&2; exit 2 ;;
esac

# Fail fast: a release build without signing credentials must not start.
if [ "$RELEASE" -eq 1 ] && { [ -z "${SANTHRA_KEYSTORE_PASS:-}" ] || [ -z "${SANTHRA_KEY_PASS:-}" ]; }; then
  echo "--release requires SANTHRA_KEYSTORE_PASS and SANTHRA_KEY_PASS (see README \"Android release\")" >&2
  exit 1
fi

# Pinned toolchain for reproducible release builds. Override a pin by setting the
# SANTHRA_* env var; SANTHRA_SKIP_PIN_CHECK=1 downgrades a mismatch to a warning.
PIN_BUILD_TOOLS="${SANTHRA_BUILD_TOOLS:-37.0.0}"
PIN_PLATFORM="${SANTHRA_PLATFORM:-android-36}"
PIN_NDK="${SANTHRA_ANDROID_NDK:-30.0.14904198}"
PIN_KOTLINC="2.4.21"
PIN_JAVA="27.0.1.1"

pin_fail() {
  if [ "$RELEASE" -eq 1 ] && [ "${SANTHRA_SKIP_PIN_CHECK:-0}" != "1" ]; then
    echo "error: $1 (set SANTHRA_SKIP_PIN_CHECK=1 to build anyway)" >&2
    exit 1
  fi
  echo "warning: $1" >&2
}

resolve_dir() {
  if [ -d "$1" ]; then printf '%s\n' "$1";
  elif [ -n "${2:-}" ] && [ -d "$2/$1" ]; then printf '%s\n' "$2/$1";
  else return 1; fi
}

# Reproducible zip timestamps derive from the commit being built.
if [ -z "${SOURCE_DATE_EPOCH:-}" ]; then
  SOURCE_DATE_EPOCH="$(git -C "$ROOT" log -1 --format=%ct 2>/dev/null || echo 0)"
fi
export SOURCE_DATE_EPOCH ZERO_AR_DATE=1

# Single version source: [workspace.package] version (same as desktop).
VERSION_INFO="$(python3 - "$ROOT/Cargo.toml" <<'PY'
import sys, tomllib
with open(sys.argv[1], "rb") as f:
    version = tomllib.load(f)["workspace"]["package"]["version"]
core = version.split("-")[0].split("+")[0]
parts = core.split(".")
if len(parts) != 3 or not all(p.isdigit() for p in parts):
    sys.exit(f"unsupported version (expected X.Y.Z[-suffix]): {version}")
major, minor, patch = map(int, parts)
code = major * 1_000_000 + minor * 1_000 + patch
if code > 2_100_000_000:
    sys.exit(f"versionCode out of range: {code}")
print(version, code)
PY
)"
VERSION_NAME="${VERSION_INFO%% *}"
VERSION_CODE="${VERSION_INFO##* }"

SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Android/Sdk}}"
[ -d "$SDK" ] || { echo "Android SDK not found (set ANDROID_HOME); looked in $SDK" >&2; exit 1; }

PLATFORM_DIR="$(resolve_dir "$PIN_PLATFORM" "$SDK/platforms")" || {
  echo "pinned platform $PIN_PLATFORM not found under $SDK/platforms (set SANTHRA_PLATFORM)" >&2; exit 1;
}
BUILD_TOOLS="$(resolve_dir "$PIN_BUILD_TOOLS" "$SDK/build-tools")" || {
  echo "pinned build-tools $PIN_BUILD_TOOLS not found under $SDK/build-tools (set SANTHRA_BUILD_TOOLS)" >&2; exit 1;
}
ANDROID_JAR="$PLATFORM_DIR/android.jar"
[ -f "$ANDROID_JAR" ] || { echo "Android platform missing under $SDK/platforms" >&2; exit 1; }
[ -x "$BUILD_TOOLS/aapt2" ] && [ -x "$BUILD_TOOLS/d8" ] || {
  echo "build-tools (aapt2, d8) missing under $SDK/build-tools" >&2; exit 1;
}
command -v kotlinc >/dev/null || { echo "kotlinc is not installed (JDK + Kotlin compiler required)" >&2; exit 1; }
command -v python3 >/dev/null || { echo "python3 is required to pack the APK" >&2; exit 1; }

KOTLINC_VERSION="$(kotlinc -version 2>&1 | sed -n 's/.*kotlinc-jvm \([0-9.]*\).*/\1/p')"
JAVA_VERSION="$(java -version 2>&1 | sed -n '1s/.*"\([0-9.]*\)".*/\1/p')"
[ "${KOTLINC_VERSION:-}" = "$PIN_KOTLINC" ] || pin_fail "kotlinc ${KOTLINC_VERSION:-unknown} != pinned $PIN_KOTLINC"
[ "${JAVA_VERSION:-}" = "$PIN_JAVA" ] || pin_fail "java ${JAVA_VERSION:-unknown} != pinned $PIN_JAVA"

NDK=""
if [ -n "${ANDROID_NDK_LATEST_HOME:-}" ]; then NDK="$ANDROID_NDK_LATEST_HOME";
elif [ -n "${ANDROID_NDK_HOME:-}" ]; then NDK="$ANDROID_NDK_HOME"; fi
if [ -n "$NDK" ]; then
  [ "$(basename "$NDK")" = "$(basename "$PIN_NDK")" ] || \
    pin_fail "NDK $(basename "$NDK") != pinned $(basename "$PIN_NDK") (set SANTHRA_ANDROID_NDK to override)"
else
  NDK="$(resolve_dir "$PIN_NDK" "$SDK/ndk")" || {
    NDK="$(ls -1d "$SDK"/ndk/* 2>/dev/null | sort -V | tail -n 1)"
    pin_fail "pinned NDK $PIN_NDK not found under $SDK/ndk, using ${NDK:-none}"
  }
fi
[ -d "${NDK:-/nonexistent}" ] || { echo "Android NDK not found under $SDK/ndk" >&2; exit 1; }

echo "Toolchain: rust $(rustc --version | cut -d' ' -f2), kotlinc $KOTLINC_VERSION, java $JAVA_VERSION, NDK $(basename "$NDK"), build-tools $(basename "$BUILD_TOOLS"), platform $(basename "$PLATFORM_DIR")"
echo "Version: $VERSION_NAME (versionCode $VERSION_CODE), SOURCE_DATE_EPOCH=$SOURCE_DATE_EPOCH"

NDK_BIN="$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin"
# Pin the API 26 wrappers (minSdk): newer wrappers would let native deps link
# symbols that do not exist on API 26 devices (e.g. pthread_setaffinity_np).
CC_PATH="$NDK_BIN/${TARGET}26-clang"
[ -x "$CC_PATH" ] || CC_PATH="$(ls -1 "$NDK_BIN/$TARGET"*-clang 2>/dev/null | sort -V | head -n 1)"
[ -x "${CC_PATH:-/nonexistent}" ] || { echo "NDK clang not found for $TARGET in $NDK_BIN" >&2; exit 1; }
TARGET_ENV="${TARGET//-/_}"
TARGET_UPPER="$(printf '%s' "$TARGET_ENV" | tr '[:lower:]' '[:upper:]')"
export "CC_${TARGET_ENV}=$CC_PATH"
export "AR_${TARGET_ENV}=$NDK_BIN/llvm-ar"
export "CARGO_TARGET_${TARGET_UPPER}_LINKER=$CC_PATH"

# Release: keep build-machine paths out of the shipped .so.
PREFIX_MAPS=""
if [ "$RELEASE" -eq 1 ]; then
  PREFIX_MAPS="-ffile-prefix-map=$ROOT=. -ffile-prefix-map=$HOME=. -Wdate-time"
  export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }--remap-path-prefix=$ROOT=. --remap-path-prefix=$HOME=."
  export CFLAGS="${CFLAGS:+$CFLAGS }$PREFIX_MAPS"
fi

# CTranslate2 (ct2rs-sys, Android only) builds via CMake: it needs the NDK toolchain
# with ANDROID_ABI preset (the stock toolchain defaults to armeabi-v7a, which
# breaks its ISA detection) and a shim for pthread_setaffinity_np (API 36+).
CXX_PATH="$NDK_BIN/${TARGET}26-clang++"
[ -x "$CXX_PATH" ] || CXX_PATH="$(ls -1 "$NDK_BIN/$TARGET"*-clang++ 2>/dev/null | sort -V | head -n 1)"
export "CXX_${TARGET_ENV}=$CXX_PATH"
TOOLCHAIN_WRAPPER="$ROOT/target/android/android-$ABI.toolchain.cmake"
mkdir -p "$(dirname "$TOOLCHAIN_WRAPPER")"
printf 'set(ANDROID_ABI %s CACHE STRING "")\nset(ANDROID_PLATFORM android-26 CACHE STRING "")\ninclude(%s/build/cmake/android.toolchain.cmake)\n' \
  "$ABI" "$NDK" > "$TOOLCHAIN_WRAPPER"
export CMAKE_TOOLCHAIN_FILE="$TOOLCHAIN_WRAPPER"
export CXXFLAGS="-include $ROOT/crates/santhra-runtime/android/ct2_shim.h $PREFIX_MAPS"

PROFILE="debug"
CARGO_ARGS=()
if [ "$RELEASE" -eq 1 ]; then
  PROFILE="release"
  CARGO_ARGS=(--release)
fi

echo "Building santhra-android ($TARGET, $PROFILE, v$VERSION_NAME)..."
cargo build --manifest-path "$ROOT/Cargo.toml" --target "$TARGET" -p santhra-android "${CARGO_ARGS[@]}"

SO="$ROOT/target/$TARGET/$PROFILE/libsanthra_android.so"
[ -f "$SO" ] || { echo "shared library not found: $SO" >&2; exit 1; }
jni_count="$("$NDK_BIN/llvm-nm" -D --defined-only "$SO" | grep -c 'JNI_OnLoad' || true)"
[ "${jni_count:-0}" -gt 0 ] || {
  echo "$SO exports no JNI_OnLoad (rune::android_main! missing?)" >&2; exit 1;
}

SHERPA_LIB_DIR="$(find "$ROOT/target/sherpa-onnx-prebuilt" -type d -path "*/jniLibs/$ABI" 2>/dev/null | head -n 1)"
[ -n "$SHERPA_LIB_DIR" ] || {
  echo "sherpa-onnx Android libraries not found; run the cargo build once with the Android target" >&2; exit 1;
}

RUNE_JAVA="$(cargo metadata --manifest-path "$ROOT/Cargo.toml" --format-version 1 \
  | python3 -c 'import json,sys,os
meta=json.load(sys.stdin)
for p in meta["packages"]:
    if p["name"]=="rune":
        print(os.path.join(os.path.dirname(p["manifest_path"]),"android","src","main","java"))
        break')"
[ -d "$RUNE_JAVA" ] || { echo "Rune Android Kotlin host not found (is the cargo git cache populated?)" >&2; exit 1; }

OUT="$ROOT/target/android/$ABI"
rm -rf "$OUT"
mkdir -p "$OUT/apk/lib/$ABI"

echo "Compiling Kotlin host (dev.rune + com.sankity.santhra)..."
mapfile -t KT_FILES < <(find "$RUNE_JAVA" "$ROOT/apps/android/java" -name '*.kt' | sort)
kotlinc -cp "$ANDROID_JAR" -jvm-target 11 -d "$OUT/classes.jar" "${KT_FILES[@]}"

KOTLIN_BIN="$(readlink -f "$(command -v kotlinc)")"
KOTLIN_HOME="$(cd "$(dirname "$KOTLIN_BIN")/.." && pwd)"
KOTLIN_STDLIB=""
for candidate in "$KOTLIN_HOME/lib/kotlin-stdlib.jar" "$KOTLIN_HOME/libexec/lib/kotlin-stdlib.jar"; do
  [ -f "$candidate" ] && KOTLIN_STDLIB="$candidate" && break
done

D8_INPUTS=("$OUT/classes.jar")
[ -n "$KOTLIN_STDLIB" ] && D8_INPUTS+=("$KOTLIN_STDLIB")
"$BUILD_TOOLS/d8" --lib "$ANDROID_JAR" --min-api 26 --output "$OUT" "${D8_INPUTS[@]}"

cp "$OUT/classes.dex" "$OUT/apk/classes.dex"
cp "$SO" "$OUT/apk/lib/$ABI/libsanthra_android.so"
# Debug binaries carry ~600 MB of DWARF; keep symbols in target/, strip the copy that ships.
[ "$RELEASE" -eq 1 ] || "$NDK_BIN/llvm-strip" --strip-debug "$OUT/apk/lib/$ABI/libsanthra_android.so"
for lib in "$SHERPA_LIB_DIR"/*.so; do
  cp "$lib" "$OUT/apk/lib/$ABI/"
done
# CTranslate2 objects need the C++ STL at load time; ship the NDK copy.
cp "$NDK/toolchains/llvm/prebuilt/linux-x86_64/sysroot/usr/lib/$TARGET/libc++_shared.so" \
  "$OUT/apk/lib/$ABI/"

for lib in "$OUT/apk/lib/$ABI"/*.so; do
  align="$("$NDK_BIN/llvm-readelf" -lW "$lib" | awk '/^ *LOAD/{a=$NF} END{print a}')"
  [ "$align" = "0x4000" ] || { echo "$(basename "$lib") is not 16 KB aligned ($align)" >&2; exit 1; }
done

"$BUILD_TOOLS/aapt2" compile --dir "$ROOT/apps/android/res" -o "$OUT/res.zip"
AAPT_ARGS=()
[ "$RELEASE" -eq 1 ] || AAPT_ARGS+=(--debug-mode)
"$BUILD_TOOLS/aapt2" link -I "$ANDROID_JAR" "${AAPT_ARGS[@]}" \
  --manifest "$ROOT/apps/android/AndroidManifest.xml" \
  --version-code "$VERSION_CODE" --version-name "$VERSION_NAME" \
  -o "$OUT/unaligned.apk" "$OUT/res.zip"

# Rewrite the zip deterministically: fixed timestamps/permissions, sorted entries,
# .so stored uncompressed (extractNativeLibs=false), aapt2 entries keep their type.
python3 - "$OUT/apk" "$OUT/unaligned.apk" "$OUT/packed.apk" <<'PY'
import os, sys, time, zipfile
src, apk, out = sys.argv[1:4]
epoch = int(os.environ.get("SOURCE_DATE_EPOCH", "0"))
date_time = time.gmtime(max(epoch, 315532800))[:6]

def info(name, compress_type):
    zi = zipfile.ZipInfo(name, date_time)
    zi.compress_type = compress_type
    zi.create_system = 3
    zi.external_attr = 0o644 << 16
    return zi

written = set()
with zipfile.ZipFile(apk) as zin, zipfile.ZipFile(out, "w") as zout:
    for item in zin.infolist():
        level = 9 if item.compress_type == zipfile.ZIP_DEFLATED else None
        zout.writestr(info(item.filename, item.compress_type), zin.read(item.filename),
                      compress_type=item.compress_type, compresslevel=level)
        written.add(item.filename)
    for root, dirs, files in os.walk(src):
        dirs.sort()
        for name in sorted(files):
            path = os.path.join(root, name)
            rel = os.path.relpath(path, src)
            if rel in written:
                continue
            stored = rel.endswith(".so")
            ct = zipfile.ZIP_STORED if stored else zipfile.ZIP_DEFLATED
            with open(path, "rb") as f:
                data = f.read()
            zout.writestr(info(rel, ct), data, compress_type=ct,
                          compresslevel=None if stored else 9)
PY

"$BUILD_TOOLS/zipalign" -P 16 -f 4 "$OUT/packed.apk" "$OUT/aligned.apk"
"$BUILD_TOOLS/zipalign" -c -P 16 4 "$OUT/aligned.apk"

if [ "$RELEASE" -eq 1 ]; then
  KEYSTORE="${SANTHRA_KEYSTORE:-$HOME/.config/santhra/android-release.jks}"
  KEY_ALIAS="${SANTHRA_KEY_ALIAS:-santhra}"
  [ -n "${SANTHRA_KEYSTORE_PASS:-}" ] && [ -n "${SANTHRA_KEY_PASS:-}" ] || {
    echo "--release requires SANTHRA_KEYSTORE_PASS and SANTHRA_KEY_PASS (see README \"Android release\")" >&2; exit 1;
  }
  [ -f "$KEYSTORE" ] || { echo "release keystore not found: $KEYSTORE" >&2; exit 1; }
  APK="$OUT/santhra-$VERSION_NAME-$ABI.apk"
  "$BUILD_TOOLS/apksigner" sign --ks "$KEYSTORE" --ks-key-alias "$KEY_ALIAS" \
    --ks-pass env:SANTHRA_KEYSTORE_PASS --key-pass env:SANTHRA_KEY_PASS \
    --min-sdk-version 26 --v4-signing-enabled false \
    --out "$APK" "$OUT/aligned.apk"
else
  KEYSTORE="$ROOT/target/android/debug.keystore"
  [ -f "$KEYSTORE" ] || keytool -genkeypair -noprompt -keystore "$KEYSTORE" \
    -storepass android -keypass android -alias androiddebugkey \
    -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=Santhra Debug,O=Santhra,C=ID" >/dev/null 2>&1
  APK="$OUT/santhra-$ABI.apk"
  "$BUILD_TOOLS/apksigner" sign --ks "$KEYSTORE" --ks-pass pass:android --key-pass pass:android \
    --min-sdk-version 26 --v4-signing-enabled false \
    --out "$APK" "$OUT/aligned.apk"
fi

"$BUILD_TOOLS/apksigner" verify --verbose --print-certs "$APK" > "$OUT/apksigner-verify.txt" 2>&1 || {
  cat "$OUT/apksigner-verify.txt" >&2; exit 1;
}
grep -E "Verified using|Signer #1 certificate SHA-256" "$OUT/apksigner-verify.txt" || true

if [ "$RELEASE" -eq 1 ]; then
  (cd "$OUT" && sha256sum "$(basename "$APK")" > "$(basename "$APK").sha256")
fi

{
  echo "commit=$(git -C "$ROOT" rev-parse HEAD 2>/dev/null || echo unknown)"
  echo "version=$VERSION_NAME versionCode=$VERSION_CODE abi=$ABI profile=$PROFILE"
  echo "source_date_epoch=$SOURCE_DATE_EPOCH"
  echo "rustc=$(rustc --version)"
  echo "cargo=$(cargo --version)"
  echo "kotlinc=${KOTLINC_VERSION:-unknown} java=${JAVA_VERSION:-unknown}"
  echo "ndk=$(basename "$NDK") build-tools=$(basename "$BUILD_TOOLS") platform=$(basename "$PLATFORM_DIR")"
  (cd "$OUT" && sha256sum apk/classes.dex apk/lib/"$ABI"/*.so)
  echo "aligned-unsigned sha256=$(sha256sum < "$OUT/aligned.apk" | cut -d' ' -f1)"
  echo "apk sha256=$(sha256sum < "$APK" | cut -d' ' -f1)"
} > "$OUT/build-info.txt"

echo "Built $APK ($(du -h "$APK" | cut -f1))"
if [ "$BUILD_ONLY" -eq 1 ]; then
  exit 0
fi
if [ "$INSTALL" -eq 1 ]; then
  adb install -r "$APK"
  adb shell am start -n com.sankity.santhra/com.sankity.santhra.MainActivity
fi
