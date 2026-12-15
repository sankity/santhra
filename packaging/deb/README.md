# Cross-Distro Debian / Ubuntu / Mint (`.deb`) Packaging

Santhra's `.deb` package is built with `dpkg-deb` from `packaging/deb/` following the Debian Policy Manual and DEP-5 copyright format so a single `.deb` installs cleanly across Debian and Debian-derived distributions:

- **Portable `glibc` & `t64` compatibility**: Official release `.deb` packages are built inside `debian:12` (Bookworm: `glibc 2.36`, `libpipewire 0.3.65`, GCC 12), with `Depends: libc6 (>= 2.36), libgcc-s1 (>= 3.3), libstdc++6 (>= 12), libpipewire-0.3-0 | libpipewire-0.3-0t64, libxkbcommon0, hicolor-icon-theme`. This works on Debian 12/13+, Ubuntu 24.04/26.04+, Linux Mint 22+/LMDE 6+, Pop!_OS 24.04+, elementary OS 8+, and MX Linux 23+. (Older Ubuntu 22.04 / Mint 21 systems should use the Flatpak package.)
- **FHS 3.0 layout**: User binaries install to `/usr/bin/santhra-desktop` and `/usr/bin/santhra-cli`; the internal translation helper installs to `/usr/libexec/santhra/santhra-translate`.
- **Debian Policy compliance**:
  - Binaries are stripped with `strip --strip-unneeded --remove-section=.comment --remove-section=.note` (Debian Policy 10.1).
  - Machine-readable DEP-5 [`copyright`](copyright) references `/usr/share/common-licenses/GPL-3`, alongside compressed `changelog.Debian.gz`, `THIRD_PARTY_LICENSES.md.gz`, and `DEBIAN/md5sums`.
  - No manual `postinst`/`postrm` scriptlets — icon cache and desktop database updates use Debian/Ubuntu dpkg file triggers.
  - Audited automatically with `lintian --fail-on error`.

## Building & Checking Locally

```bash
# Build portable cross-distro .deb inside debian:12 (Docker or Podman):
./scripts/package-deb.sh --container

# Or target another Debian/Ubuntu image (e.g. debian:13 or ubuntu:24.04):
./scripts/package-deb.sh --image ubuntu:24.04

# Or build natively on Debian / Ubuntu / Mint (requires dpkg-deb, lintian, strip, cargo):
./scripts/package-deb.sh
```
