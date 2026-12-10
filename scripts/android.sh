#!/usr/bin/env bash
# Build the Santhra Android APK without Gradle: cargo -> kotlinc -> d8 -> aapt2 -> zipalign -> apksigner.
# Usage: scripts/android.sh [--build-only] [--release] [--abi arm64-v8a|x86_64] [--install]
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

SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Android/Sdk}}"
[ -d "$SDK" ] || { echo "Android SDK not found (set ANDROID_HOME); looked in $SDK" >&2; exit 1; }

NDK="${ANDROID_NDK_LATEST_HOME:-${ANDROID_NDK_HOME:-}}"
if [ -z "$NDK" ] && [ -d "$SDK/ndk" ]; then
  NDK="$(ls -1d "$SDK"/ndk/* 2>/dev/null | sort -V | tail -n 1)"
fi
[ -d "${NDK:-/nonexistent}" ] || { echo "Android NDK not found under $SDK/ndk" >&2; exit 1; }

PLATFORM_DIR="$(ls -1d "$SDK"/platforms/android-* 2>/dev/null | sort -V | tail -n 1)"
BUILD_TOOLS="$(ls -1d "$SDK"/build-tools/* 2>/dev/null | sort -V | tail -n 1)"
ANDROID_JAR="$PLATFORM_DIR/android.jar"
[ -f "$ANDROID_JAR" ] || { echo "Android platform missing under $SDK/platforms" >&2; exit 1; }
[ -x "$BUILD_TOOLS/aapt2" ] && [ -x "$BUILD_TOOLS/d8" ] || {
  echo "build-tools (aapt2, d8) missing under $SDK/build-tools" >&2; exit 1;
}
command -v kotlinc >/dev/null || { echo "kotlinc is not installed (JDK + Kotlin compiler required)" >&2; exit 1; }
command -v python3 >/dev/null || { echo "python3 is required to pack the APK" >&2; exit 1; }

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
export CXXFLAGS="-include $ROOT/crates/santhra-runtime/android/ct2_shim.h"

PROFILE="debug"
CARGO_ARGS=()
if [ "$RELEASE" -eq 1 ]; then
  PROFILE="release"
  CARGO_ARGS=(--release)
fi

echo "Building santhra-android ($TARGET, $PROFILE)..."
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
mapfile -t KT_FILES < <(find "$RUNE_JAVA" "$ROOT/apps/android/java" -name '*.kt')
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

AAPT_ARGS=()
[ "$RELEASE" -eq 1 ] || AAPT_ARGS+=(--debug-mode)
"$BUILD_TOOLS/aapt2" link -I "$ANDROID_JAR" "${AAPT_ARGS[@]}" --manifest "$ROOT/apps/android/AndroidManifest.xml" \
  -o "$OUT/unaligned.apk"
python3 - "$OUT/apk" "$OUT/unaligned.apk" <<'PY'
import os, sys, zipfile
src, apk = sys.argv[1], sys.argv[2]
with zipfile.ZipFile(apk, "a", zipfile.ZIP_DEFLATED) as z:
    for root, _, files in os.walk(src):
        for name in files:
            path = os.path.join(root, name)
            z.write(path, os.path.relpath(path, src))
PY

"$BUILD_TOOLS/zipalign" -P 16 -f 4 "$OUT/unaligned.apk" "$OUT/aligned.apk"

KEYSTORE="$ROOT/target/android/debug.keystore"
[ -f "$KEYSTORE" ] || keytool -genkeypair -noprompt -keystore "$KEYSTORE" \
  -storepass android -keypass android -alias androiddebugkey \
  -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=Santhra Debug,O=Santhra,C=ID" >/dev/null 2>&1

APK="$OUT/santhra-$ABI.apk"
"$BUILD_TOOLS/apksigner" sign --ks "$KEYSTORE" --ks-pass pass:android --key-pass pass:android \
  --out "$APK" "$OUT/aligned.apk"

echo "Built $APK ($(du -h "$APK" | cut -f1))"
if [ "$BUILD_ONLY" -eq 1 ]; then
  exit 0
fi
if [ "$INSTALL" -eq 1 ]; then
  adb install -r "$APK"
  adb shell am start -n com.sankity.santhra/com.sankity.santhra.MainActivity
fi
