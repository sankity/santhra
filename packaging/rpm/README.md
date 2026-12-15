# Cross-Distro RPM Packaging (Fedora, RHEL/CentOS/Rocky/Alma, openSUSE)

Santhra's RPM package is built from [`santhra.spec`](santhra.spec) following Fedora Packaging Guidelines and the RPM Packaging Guide, using cross-distro virtual provides so both the `.spec` file and the release `.rpm` work across RPM distributions:

- **Cross-distro virtual provides**: `BuildRequires` uses `pkgconfig(libpipewire-0.3)` and `pkgconfig(xkbcommon)`; runtime dependencies use `libxkbcommon.so.0()(64bit)`, `libxkbcommon-x11.so.0()(64bit)`, `/usr/bin/pactl`, `hicolor-icon-theme`, and `xdg-desktop-portal` so the same package resolves cleanly on Fedora, RHEL/CentOS Stream/Rocky/AlmaLinux 9+, openSUSE Leap/Tumbleweed, and Mageia.
- **Portable glibc baseline**: Official release RPMs are built in an `almalinux:9` container (`glibc 2.34`, GCC 11) matching the static `sherpa-onnx` baseline so a single `santhra-<version>-1.x86_64.rpm` runs on modern Fedora, EL9/EL10, openSUSE, and Mageia.
- **Directory layout**: User binaries install to `%{_bindir}/santhra-desktop` and `%{_bindir}/santhra-cli`; the internal translation helper installs to `%{_libexecdir}/%{name}/santhra-translate` (`/usr/libexec/santhra/` on Fedora/EL/Tumbleweed, `/usr/lib/santhra/` on older openSUSE — both automatically discovered by Santhra at runtime).
- **Licensing & verification**: Uses SPDX `GPL-3.0-or-later`, marks `LICENSE` and `THIRD_PARTY_LICENSES.md` with `%license`, validates `.desktop` and AppStream metadata plus offline release unit tests in `%check`, and runs `rpmlint` on both the spec and built `.rpm`.

## Building & Checking Locally

```bash
# Build portable cross-distro .rpm inside almalinux:9 (Docker or Podman):
./scripts/package-rpm.sh --container

# Or target a specific distro container (e.g. Fedora latest):
./scripts/package-rpm.sh --image registry.fedoraproject.org/fedora:latest

# Or build natively on Fedora / openSUSE / EL (requires rpm-build, rpmlint, cargo, zstd):
./scripts/package-rpm.sh
```
