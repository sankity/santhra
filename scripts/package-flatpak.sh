#!/usr/bin/env bash
# Build and audit an offline Flatpak bundle for Santhra (com.sankity.santhra).
# Usage: scripts/package-flatpak.sh [--install] [--smoke-test] [--nocheck] [--require-lint]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DO_INSTALL=0
DO_SMOKE=0
NOCHECK=0
REQUIRE_LINT=0

for arg in "$@"; do
  case "$arg" in
    --install) DO_INSTALL=1 ;;
    --smoke-test)
      DO_INSTALL=1
      DO_SMOKE=1
      ;;
    --nocheck) NOCHECK=1 ;;
    --require-lint) REQUIRE_LINT=1 ;;
    -h|--help)
      sed -n '2,3p' "$0"
      exit 0
      ;;
    *)
      echo "Usage: $0 [--install] [--smoke-test] [--nocheck] [--require-lint]" >&2
      exit 1
      ;;
  esac
done

for cmd in flatpak flatpak-builder eu-strip cargo python3 sha256sum; do
  if ! command -v "$cmd" >/dev/null 2>&1; then
    echo "error: required tool '$cmd' not found on PATH" >&2
    exit 1
  fi
done

APP_ID="com.sankity.santhra"
RUNTIME_REPO="https://dl.flathub.org/repo/flathub.flatpakrepo"
ARCH="$(uname -m)"
MANIFEST_SRC="$ROOT/packaging/flatpak/${APP_ID}.yml"
FLATHUB_JSON="$ROOT/packaging/flatpak/flathub.json"
DESKTOP_FILE="$ROOT/apps/desktop/${APP_ID}.desktop"
METAINFO_FILE="$ROOT/apps/desktop/${APP_ID}.metainfo.xml"

VERSION="$(python3 - "$ROOT/Cargo.toml" <<'PY'
import sys, tomllib
with open(sys.argv[1], "rb") as f:
    print(tomllib.load(f)["workspace"]["package"]["version"])
PY
)"

# Validate manifest/flathub.json against Flatpak & Flathub guidelines and read pinned sherpa-onnx spec.
read -r RUNTIME_VERSION SHERPA_ARCHIVE SHERPA_SHA256 < <(
  python3 - "$MANIFEST_SRC" "$FLATHUB_JSON" "$ROOT/scripts/fetch-sherpa-onnx.sh" "$APP_ID" <<'PY'
import json, pathlib, re, sys
from urllib.parse import urlparse

manifest_path, flathub_path, fetch_path, app_id = sys.argv[1:5]
try:
    import yaml  # type: ignore
except ImportError:
    raise SystemExit("error: PyYAML (python3-yaml) is required to read the Flatpak YAML manifest")

manifest = yaml.safe_load(pathlib.Path(manifest_path).read_text(encoding="utf-8"))
errors = []

if "app-id" in manifest:
    errors.append("manifest uses deprecated 'app-id'; use 'id' instead")
if manifest.get("id") != app_id:
    errors.append(f"manifest id '{manifest.get('id')}' != '{app_id}'")
if manifest.get("command") != "santhra-desktop":
    errors.append(f"manifest command '{manifest.get('command')}' != 'santhra-desktop'")

runtime_ver = str(manifest.get("runtime-version", ""))
if not runtime_ver:
    errors.append("manifest missing runtime-version")

finish_args = manifest.get("finish-args") or []
if "--socket=x11" in finish_args and "--socket=fallback-x11" in finish_args:
    errors.append("finish-args contains both --socket=x11 and --socket=fallback-x11")
for forbidden in (
    "--socket=session-bus",
    "--socket=system-bus",
    "--filesystem=home",
    "--filesystem=host",
    "--filesystem=host-os",
    "--filesystem=host-etc",
    "--filesystem=host-root",
):
    if forbidden in finish_args:
        errors.append(f"finish-args contains overly broad permission '{forbidden}'")

env = (manifest.get("build-options") or {}).get("env") or {}
if str(env.get("CARGO_NET_OFFLINE", "")).lower() != "true":
    errors.append("build-options.env.CARGO_NET_OFFLINE must be 'true'")

flathub_cfg = json.loads(pathlib.Path(flathub_path).read_text(encoding="utf-8"))
if flathub_cfg.get("only-arches") != ["x86_64"]:
    errors.append(f"{flathub_path}: expected only-arches=['x86_64'], got {flathub_cfg.get('only-arches')}")

sherpa_source = None
for src in (manifest.get("modules") or [{}])[0].get("sources") or []:
    if isinstance(src, dict) and src.get("dest") == "sherpa-archives":
        sherpa_source = src
        break
if not sherpa_source:
    errors.append("manifest missing sherpa-archives source entry")
else:
    if sherpa_source.get("only-arches") != ["x86_64"]:
        errors.append("sherpa-archives source must specify only-arches: [x86_64]")
    archive_name = pathlib.Path(urlparse(sherpa_source["url"]).path).name
    sha256 = str(sherpa_source.get("sha256", ""))
    fetch_text = pathlib.Path(fetch_path).read_text(encoding="utf-8")
    if sha256 not in fetch_text:
        errors.append(f"sherpa-onnx sha256 '{sha256}' does not match {fetch_path}")
    if not re.fullmatch(r"[0-9a-f]{64}", sha256):
        errors.append(f"invalid sherpa-onnx sha256: '{sha256}'")

if errors:
    for err in errors:
        print(f"error: {err}", file=sys.stderr)
    raise SystemExit(1)

print(runtime_ver, archive_name, sha256)
PY
)

if [ "$NOCHECK" -eq 0 ]; then
  echo "Running pre-build desktop & AppStream metadata checks..."
  if command -v desktop-file-validate >/dev/null 2>&1; then
    desktop-file-validate "$DESKTOP_FILE"
  elif [ "$REQUIRE_LINT" -eq 1 ]; then
    echo "error: desktop-file-validate not found on PATH" >&2
    exit 1
  else
    echo "  [warn] desktop-file-validate not found; skipping .desktop check"
  fi

  if command -v appstreamcli >/dev/null 2>&1; then
    appstreamcli validate --pedantic --no-net "$METAINFO_FILE"
  elif [ "$REQUIRE_LINT" -eq 1 ]; then
    echo "error: appstreamcli not found on PATH" >&2
    exit 1
  else
    echo "  [warn] appstreamcli not found; skipping MetaInfo check"
  fi
fi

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
  fi
fi
"$ROOT/scripts/fetch-sherpa-onnx.sh" --platform linux-x64 --dir "$SHERPA_STAGE"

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
python3 - "$MANIFEST_SRC" "$MANIFEST_GEN" "$SRC_STAGE" "$SHERPA_FILE" "$SHERPA_SHA256" <<'PY'
import json, pathlib, sys
import yaml  # type: ignore

yml_path, out_path, src_stage, sherpa_file, sherpa_sha = sys.argv[1:6]
manifest = yaml.safe_load(pathlib.Path(yml_path).read_text(encoding="utf-8"))

manifest["modules"][0]["sources"] = [
    {"type": "dir", "path": src_stage},
    {
        "type": "file",
        "path": sherpa_file,
        "sha256": sherpa_sha,
        "dest": "sherpa-archives",
        "only-arches": ["x86_64"],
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
  --runtime-repo="$RUNTIME_REPO" \
  "$REPO_DIR" \
  "$BUNDLE" \
  "$APP_ID"

(cd "$DIST" && sha256sum "$(basename "$BUNDLE")" > "$(basename "$BUNDLE").sha256")
echo "Built $BUNDLE ($(du -h "$BUNDLE" | cut -f1))"
cat "${BUNDLE}.sha256"

if [ "$NOCHECK" -eq 0 ]; then
  echo "Auditing Flatpak build output, exports, metadata, and bundle..."
  python3 - "$BUILD_DIR" "$BUNDLE" "$APP_ID" "$ARCH" "$RUNTIME_VERSION" "$RUNTIME_REPO" <<'PY'
import configparser, pathlib, sys

build_dir = pathlib.Path(sys.argv[1])
bundle = pathlib.Path(sys.argv[2])
app_id, arch, runtime_ver, runtime_repo = sys.argv[3:7]
errors = []

required_files = [
    "files/bin/santhra-desktop",
    "files/bin/santhra-cli",
    "files/bin/santhra-translate",
    f"files/share/licenses/{app_id}/LICENSE",
    f"files/share/licenses/{app_id}/THIRD_PARTY_LICENSES.md",
    f"export/share/applications/{app_id}.desktop",
    f"export/share/icons/hicolor/scalable/apps/{app_id}.svg",
    f"export/share/icons/hicolor/symbolic/apps/{app_id}-symbolic.svg",
    f"export/share/icons/hicolor/128x128/apps/{app_id}.png",
    f"export/share/icons/hicolor/256x256/apps/{app_id}.png",
    f"export/share/icons/hicolor/512x512/apps/{app_id}.png",
    f"export/share/metainfo/{app_id}.metainfo.xml",
]
for rel in required_files:
    if not (build_dir / rel).is_file():
        errors.append(f"missing built/exported file: {rel}")

appstream_xml = build_dir / "files" / "share" / "app-info" / "xmls" / f"{app_id}.xml.gz"
if not appstream_xml.is_file():
    errors.append(f"missing composed AppStream catalog: {appstream_xml.relative_to(build_dir)}")

meta_path = build_dir / "metadata"
cfg = configparser.ConfigParser(interpolation=None)
cfg.read(meta_path, encoding="utf-8")
expected_runtime = f"org.freedesktop.Platform/{arch}/{runtime_ver}"
if cfg.get("Application", "name", fallback="") != app_id:
    errors.append(f"metadata Application.name mismatch: {cfg.get('Application', 'name', fallback='')}")
if cfg.get("Application", "runtime", fallback="") != expected_runtime:
    errors.append(f"metadata Application.runtime mismatch: {cfg.get('Application', 'runtime', fallback='')} != {expected_runtime}")
if cfg.get("Application", "command", fallback="") != "santhra-desktop":
    errors.append(f"metadata Application.command mismatch: {cfg.get('Application', 'command', fallback='')}")

sockets = set(filter(None, cfg.get("Context", "sockets", fallback="").split(";")))
for s in ("wayland", "fallback-x11", "pulseaudio"):
    if s not in sockets:
        errors.append(f"metadata Context.sockets missing '{s}'")
# Note: Flatpak < 1.17 build-finish implicitly serializes 'x11' alongside 'fallback-x11' in
# metadata for legacy compatibility (fallback-x11 takes precedence at runtime); the pre-build
# manifest check above ensures finish-args itself never declares both.

# Flatpak single-file bundle header embeds the runtime-repo URL in its leading GVariant metadata.
with bundle.open("rb") as f:
    header = f.read(65536)
if runtime_repo.encode("utf-8") not in header:
    errors.append(f"bundle {bundle.name} missing embedded --runtime-repo URL '{runtime_repo}'")

if errors:
    for err in errors:
        print(f"error: {err}", file=sys.stderr)
    raise SystemExit(1)

print(f"  [ok] Verified {len(required_files)} built/exported files, AppStream catalog, metadata, and runtime-repo")
PY

  if flatpak info org.flatpak.Builder >/dev/null 2>&1; then
    echo "Running flatpak-builder-lint (repo)..."
    # Skip Flathub-infrastructure-only checks (DNS reachability & dl.flathub.org screenshot mirroring)
    # for standalone GitHub Release bundles; offline MetaInfo validation already runs via appstreamcli
    # and MetainfoCheck inside flatpak-builder-lint repo.
    LINT_EXCEPTIONS="$WORK/lint-exceptions.json"
    cat > "$LINT_EXCEPTIONS" <<EOF
{
  "${APP_ID}": [
    "appid-url-not-reachable",
    "appstream-missing-screenshots",
    "appstream-external-screenshot-url",
    "appstream-screenshots-not-mirrored-in-ostree"
  ]
}
EOF
    flatpak run --filesystem="$WORK" --command=flatpak-builder-lint org.flatpak.Builder \
      --exceptions --user-exceptions "$LINT_EXCEPTIONS" repo "$REPO_DIR"
  elif [ "$REQUIRE_LINT" -eq 1 ]; then
    echo "error: org.flatpak.Builder is required for --require-lint (install from Flathub)" >&2
    exit 1
  else
    echo "  [warn] org.flatpak.Builder not installed; skipping flatpak-builder-lint (install via: flatpak install --user flathub org.flatpak.Builder)"
  fi
fi

if [ "$DO_INSTALL" -eq 1 ]; then
  echo "Installing ${APP_ID} into user Flatpak installation..."
  flatpak install --user -y --reinstall "$BUNDLE"
fi

if [ "$DO_SMOKE" -eq 1 ]; then
  echo "Running Flatpak sandbox smoke test..."
  flatpak info --show-permissions "$APP_ID" >/dev/null
  echo "  [ok] flatpak info --show-permissions $APP_ID"
  # Variables are expanded inside the Flatpak sandbox, not the host shell.
  # shellcheck disable=SC2016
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
    translate_err="$(santhra-translate 2>&1 || true)"
    case "$translate_err" in
      *"missing --model-dir"*) echo "  [ok] santhra-translate starts in sandbox" ;;
      *) echo "error: unexpected santhra-translate output: $translate_err" >&2; exit 1 ;;
    esac
    if pactl -f json list sink-inputs >/dev/null 2>&1; then
      echo "  [ok] pactl connected to host pipewire-pulse"
    else
      echo "  [warn] pactl did not reach a live audio session (expected in headless CI)"
    fi
  '
  echo "Flatpak smoke test passed!"
fi
