# Arch Linux (Native `.pkg.tar.zst` & AUR) Packaging

Santhra follows the official Arch Linux package guidelines and Rust package guidelines:

- **User binaries** are installed to `/usr/bin/santhra-desktop` and `/usr/bin/santhra-cli`.
- **Internal translation helper** (`santhra-translate`, statically linking CTranslate2/SentencePiece) is installed to `/usr/lib/santhra/santhra-translate` rather than `/usr/bin/`.
- **Desktop integration** installs `com.sankity.santhra.desktop`, `com.sankity.santhra.metainfo.xml`, and hicolor icons under `/usr/share/`.
- **Licenses**: `GPL-3.0-or-later` is referenced via Arch's system SPDX licenses, while `THIRD_PARTY_LICENSES.md` is installed to `/usr/share/licenses/<pkgname>/`. Package source recipes carry `0BSD` (`LICENSE`).

## Native Package vs AUR Variants

- **GitHub Releases (`.pkg.tar.zst`)**: Built directly with `makepkg` in `archlinux:base-devel` via `scripts/package-arch.sh --container` and audited with `namcap`. Install with `sudo pacman -U ./santhra-<version>-1-x86_64.pkg.tar.zst`.
- **AUR variants**:

| Package | Build Method | Best For |
|---|---|---|
| [`santhra-bin`](santhra-bin/PKGBUILD) | Repacks the release tarball into Arch's FHS layout | Quick AUR install without compiler tools |
| [`santhra`](santhra/PKGBUILD) | Compiles from a tagged source tarball (`--frozen`, runs `check()`) | Building stable releases from source |
| [`santhra-git`](santhra-git/PKGBUILD) | Compiles from `main` (`--frozen`, runs `check()`) | Testing upcoming changes |

All variants provide and conflict with `santhra`, so switching between them (for example `santhra-git` to `santhra-bin` or the release `.pkg.tar.zst`) upgrades cleanly without touching `~/.config/santhra` or `~/.local/share/santhra`.

## Runtime Dependencies

- `libpipewire` — PipeWire audio capture (`libpipewire-0.3.so.0`)
- `libpulse` — provides `/usr/bin/pactl` for per-application stream listing via `pipewire-pulse`
- `libxkbcommon` — loaded at runtime via `dlopen` by Rune for keyboard handling
- `glibc`, `libgcc`, `libstdc++`, `hicolor-icon-theme` — standard runtime and icon theme

`sherpa-onnx` and `CTranslate2` (`santhra-translate`) are statically linked, so no separate ONNX Runtime or CTranslate2 packages are required.

## Updating After a Release

Once a new `vX.Y.Z` tag is published on GitHub Releases:

```bash
scripts/update-aur.sh X.Y.Z
```

Then push each folder (`santhra`, `santhra-bin`, `santhra-git`) to its `ssh://aur@aur.archlinux.org/<pkg>.git` remote.

## Building & Checking Locally

```bash
# Build native .pkg.tar.zst from the current workspace and audit with namcap:
./scripts/package-arch.sh

# Or build inside an archlinux:base-devel container on non-Arch hosts:
./scripts/package-arch.sh --container
```
