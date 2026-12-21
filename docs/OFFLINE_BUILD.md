# Offline & Reproducible Builds

Santhra's Rust crates are pinned in `Cargo.lock`, and its speech recognition engine (`sherpa-onnx-sys`) uses prebuilt native libraries published with `k2-fsa/sherpa-onnx`. By default, `sherpa-onnx-sys` downloads the matching archive into `target/sherpa-onnx-prebuilt/` on the first build.

When building in an air-gapped environment, packaging sandbox (such as Flatpak or AUR), or CI without live downloads, you can pre-stage both the `sherpa-onnx` native archive and Cargo crates ahead of time.

---

## 1. Pre-fetch & Verify `sherpa-onnx` Native Archives

Use `scripts/fetch-sherpa-onnx.sh` on a machine with internet access to download and verify the pinned `v2.0.4` archives by SHA-256:

```bash
# Single target
scripts/fetch-sherpa-onnx.sh --platform linux-x64 --dir /path/to/sherpa-archives
scripts/fetch-sherpa-onnx.sh --platform windows-x64 --dir /path/to/sherpa-archives
scripts/fetch-sherpa-onnx.sh --platform android --dir /path/to/sherpa-archives

# Or fetch all supported platforms at once
scripts/fetch-sherpa-onnx.sh --platform all --dir /path/to/sherpa-archives

# Re-verify an existing directory without touching the network
scripts/fetch-sherpa-onnx.sh --platform all --dir /path/to/sherpa-archives --verify-only
```

| Platform | Archive Filename | SHA-256 |
|---|---|---|
| Linux (`x86_64`, static) | `sherpa-onnx-v2.0.4-linux-x64-static-lib.tar.bz2` | `26b2dcc7d07885bf3d0662c656bd6f8bdd24f83dad024fead68b1571aba052ed` |
| Windows (`x86_64`, static `/MT`) | `sherpa-onnx-v2.0.4-win-x64-static-MT-Release-lib.tar.bz2` | `e20324f24f74efd6977b7b17bd21f0304e019c49f57f03fc81b40302c29a2be3` |
| Android (`arm64-v8a`) | `sherpa-onnx-v2.0.4-android.tar.bz2` | `f173fd0253aba5a2258816a72dc2789e34f9a7ac27d29994e347adb9bdfe7305` |

### Environment Variables Recognized by `sherpa-onnx-sys`

- **`SHERPA_ONNX_ARCHIVE_DIR`**: Directory containing the `.tar.bz2` archive above. `sherpa-onnx-sys` copies and unpacks it locally without making any network requests.
- **`SHERPA_ONNX_LIB_DIR`**: Directory containing the already-extracted native library files (`libsherpa-onnx-c-api.a`, `libonnxruntime.a`, etc.) if you manage extraction yourself.

---

## 2. Vendor Cargo Dependencies

To build completely offline (including the pinned `rune` git workspace dependency):

```bash
# On a connected machine:
cargo vendor --locked vendor > .cargo/vendor-config.toml
```

Append `.cargo/vendor-config.toml` to `.cargo/config.toml` (or pass `--config .cargo/vendor-config.toml`), then build offline:

```bash
export SHERPA_ONNX_ARCHIVE_DIR=/path/to/sherpa-archives
cargo build --offline --locked --release \
  -p santhra-desktop -p santhra-cli -p santhra-translate
```

`ct2rs-sys` (CTranslate2) and `rusqlite` compile from C/C++ sources already bundled inside their vendored Cargo crates, so no extra downloads happen during `cargo build --offline`.

---

## 3. Offline Android Container Builds

`scripts/android-container.sh` automatically mounts `SHERPA_ONNX_ARCHIVE_DIR` read-only into the container when set:

```bash
export SHERPA_ONNX_ARCHIVE_DIR=/path/to/sherpa-archives
scripts/android-container.sh --abi arm64-v8a --build-only
```

---

## 4. How CI Caching Works

All GitHub Actions workflows (`.github/workflows/ci.yml`, `android.yml`, and `release.yml`) cache `target/sherpa-onnx-prebuilt` separately from `Swatinem/rust-cache` under a versioned key (`<platform>-sherpa-onnx-2.0.4`):

- **Cache hit**: Builds reuse the cached libraries directly with zero downloads from `k2-fsa/sherpa-onnx`.
- **Cache miss**: CI pre-fetches the archive with SHA-256 verification before Cargo builds, then saves `target/sherpa-onnx-prebuilt` for subsequent runs.
