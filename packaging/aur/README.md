# Arch Linux (AUR) Packaging

Santhra is available as three AUR packages depending on how you prefer to install it:

| Package | Build Method | Best For |
|---|---|---|
| [`santhra-bin`](santhra-bin/PKGBUILD) | Repacks the release tarball from GitHub | Most Arch, CachyOS, and EndeavourOS users (quick install, no build tools required) |
| [`santhra`](santhra/PKGBUILD) | Compiles from a tagged source tarball (`--frozen`) | Users who prefer building stable releases from source |
| [`santhra-git`](santhra-git/PKGBUILD) | Compiles from the `main` branch (`--frozen`) | Testing upcoming changes |

All three provide and conflict with `santhra`, so switching between them (for example `santhra-git` to `santhra-bin`) upgrades cleanly without touching `~/.config/santhra` or `~/.local/share/santhra`.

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
cd packaging/aur/santhra-git
makepkg -si
namcap PKGBUILD santhra-git-*.pkg.tar.zst
```
