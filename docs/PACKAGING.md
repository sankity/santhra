# Linux Packaging

This page explains how Santhra's Linux binaries link against system libraries, which package formats are supported, and why AppImage is not shipped.

---

## Runtime Dependencies

Knowing what Santhra actually links against makes the packaging choices straightforward:

| Component | Linkage on Linux (`x86_64`) | Notes |
|---|---|---|
| `sherpa-onnx`, `onnxruntime`, Kaldi/FST | **Static** (`libsherpa-onnx-c-api.a`, etc.) | Built offline via `SHERPA_ONNX_ARCHIVE_DIR`. No ONNX Runtime `.so` files are needed at runtime. |
| `CTranslate2` (`ct2rs`) & SentencePiece | **Static** inside `santhra-translate` | Kept in a separate sidecar process (installed in `/usr/libexec/santhra/` on Debian/Ubuntu and Fedora/RPM, `/usr/lib/santhra/` on Arch, or beside `santhra-desktop` on Flatpak/tarball) so its C++ runtime never collides with ONNX Runtime. |
| SQLite (`rusqlite` bundled) | **Static** | Independent of the system `libsqlite3` version. |
| PipeWire (`pipewire-rs`) | **Dynamic** (`libpipewire-0.3.so.0`) | Connects to the running PipeWire daemon (`$XDG_RUNTIME_DIR/pipewire-0`). |
| C / C++ runtime | **Dynamic** (`libc.so.6`, `libstdc++.so.6`, `libgcc_s.so.1`, `libm.so.6`) | Tied to the build host's `glibc` unless run inside a Flatpak runtime. |
| Windowing & GPU (Rune) | **Loaded via `dlopen`** (`libxkbcommon.so.0`, `libxkbcommon-x11.so.0`, `libwayland-client.so.0`, Vulkan/EGL) | `libxkbcommon` is required on startup; `libxkbcommon-x11` is only used on X11 sessions. |
| Per-app stream listing (`pactl`) | **External CLI** (`pactl -f json list sink-inputs`) | Optional. If `pactl` is missing, system output capture still works. Provided by `libpulse` on Arch, `pulseaudio-utils` on Debian/Ubuntu/Fedora, and bundled in `org.freedesktop.Platform//25.08` for Flatpak. |
| Desktop integration | **XDG Desktop Portals** (`FileChooser`, `Notification`, `GlobalShortcuts`, `Background`) & `StatusNotifierWatcher` | Relies on `com.sankity.santhra.desktop` matching `app_id = com.sankity.santhra`. |

Because `sherpa-onnx` and `CTranslate2` are linked statically, Santhra doesn't need to bundle large native ML libraries. What matters most for Linux packages is:
1. Staying compatible with the user's `glibc` version.
2. Working cleanly with the host's PipeWire daemon and `pactl`.
3. Installing `com.sankity.santhra.desktop` and icons in the standard paths so Wayland compositors and XDG portals recognize the app.

---

## Supported Formats

| Format | Target Systems | PipeWire & `pactl` | `glibc` & Updates |
|---|---|---|---|
| **Flatpak** (`com.sankity.santhra`) | Any desktop Linux distro (including immutable distros) | `libpipewire-0.3` and `/usr/bin/pactl` come from `org.freedesktop.Platform//25.08`; accesses host audio via `--filesystem=xdg-run/pipewire-0` and `--socket=pulseaudio` | Isolated from host `glibc`; bundle embeds `--runtime-repo` (Flathub) and is audited with `flatpak-builder-lint` |
| **Arch Linux** (`.pkg.tar.zst` & AUR `santhra-bin`, `santhra`, `santhra-git`) | Arch Linux, CachyOS, EndeavourOS, Manjaro | Depends directly on `libpipewire` and `libpulse`; installs helper to `/usr/lib/santhra/` | Native `.pkg.tar.zst` built in `archlinux:base-devel` + rolling AUR updates via `paru` / `yay` |
| **Portable `.deb`** (`packaging/deb/`) | Debian 12/13+, Ubuntu 24.04+, Linux Mint 22+/LMDE 6+, Pop!_OS 24.04+, elementary OS 8+, MX Linux 23+ | Depends on `libpipewire-0.3-0 \| libpipewire-0.3-0t64` and `libxkbcommon0`; installs helper to `/usr/libexec/santhra/`; recommends `pulseaudio-utils` | Built in `debian:12` (`glibc 2.36`) with `dpkg-deb` & audited with `lintian`; install/remove via `apt` |
| **Portable `.rpm`** (`packaging/rpm/santhra.spec`) | Fedora, RHEL/CentOS Stream/Rocky/Alma 9+, openSUSE Leap/Tumbleweed, Mageia | Uses cross-distro virtual provides (`libpipewire-0.3.so.0()(64bit)`, `libxkbcommon.so.0()(64bit)`, `/usr/bin/pactl`); installs helper to `%{_libexecdir}/santhra/` | Built in `almalinux:9` (`glibc 2.34`) with `rpmbuild` & audited with `rpmlint`; install/remove via `dnf` or `zypper` |
| **Tarball** (`scripts/package-linux.sh`) | Custom or minimal distros (Void, Gentoo, NixOS ad-hoc) | Uses host PipeWire and `pactl` | Extract and run `./install.sh` (or `./uninstall.sh` to remove) |

### Practical Notes

- **Flatpak** is the safest default if you want automatic updates, sandboxing, or run an older LTS or immutable distro where host `glibc` differs from the release runner. Built offline from `packaging/flatpak/com.sankity.santhra.yml` (with `flathub.json` scoped to `x86_64`), the `.flatpak` bundle embeds `--runtime-repo` (Flathub) so `org.freedesktop.Platform//25.08` resolves automatically and is audited with `desktop-file-validate`, `appstreamcli`, and `flatpak-builder-lint`. Models and history stay inside `~/.var/app/com.sankity.santhra/data/santhra/`, and file export dialogs work through the XDG FileChooser portal without opening up your home directory.
- **Arch Linux** ships both a native `.pkg.tar.zst` package built in `archlinux:base-devel` (audited with `namcap`) and three AUR variants (`santhra-bin`, `santhra`, and `santhra-git`). All follow Arch FHS conventions (`/usr/bin/santhra-desktop`, `/usr/bin/santhra-cli`, `/usr/lib/santhra/santhra-translate`) and provide/conflict with `santhra`, so switching between them preserves your settings and downloaded models.
- **Portable `.rpm`** is built from `packaging/rpm/santhra.spec` inside `almalinux:9` (`glibc 2.34`, matching the static `sherpa-onnx` toolchain) using cross-distro virtual provides, `%license` tagging, `%{_libexecdir}/santhra/santhra-translate`, `%check` desktop/AppStream/unit tests, and `rpmlint` validation so one RPM installs cleanly across Fedora, RHEL/CentOS Stream/Rocky/Alma 9+, and openSUSE.
- **Portable `.deb`** is built from `packaging/deb/` inside `debian:12` (Bookworm, `glibc 2.36`, `libpipewire 0.3.65`) using Debian Policy stripping, DEP-5 `copyright`, `changelog.Debian.gz`, `t64`-safe PipeWire dependencies, `/usr/libexec/santhra/santhra-translate`, and `lintian` validation so one `.deb` installs cleanly across Debian 12/13+, Ubuntu 24.04+, Linux Mint 22+/LMDE 6+, and other modern Debian derivatives. (Older Ubuntu 22.04 / Linux Mint 21 systems should use Flatpak.)

---

## Why Not AppImage?

AppImage was evaluated and left out for a few practical reasons:

- **FUSE 2 friction**: Ubuntu 24.04+ and several immutable distros no longer ship `libfuse2` by default, so AppImages fail to launch out of the box unless users install extra packages or manually extract them.
- **PipeWire compatibility**: Bundling `libpipewire-0.3` and its SPA modules inside an AppImage risks version mismatches against the host's PipeWire daemon, while leaving it unbundled still ties the package to host libraries.
- **Wayland portal identity**: Global shortcuts and desktop integration on Wayland expect an installed `com.sankity.santhra.desktop` file. AppImages don't install desktop entries on their own without third-party helpers like AppImageLauncher.

Between Flatpak, native Arch `.pkg.tar.zst` / AUR, `.deb`, `.rpm`, and the portable tarball, Linux users already have cleaner native options without those drawbacks.
