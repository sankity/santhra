%global debug_package %{nil}
%global _lto_cflags %{nil}
%global sherpa_ver 2.0.3

Name:           santhra
Version:        1.0.0
Release:        1%{?dist}
Summary:        Offline live captions and translation for system audio

License:        GPL-3.0-or-later
URL:            https://github.com/sankity/santhra
Source0:        %{url}/archive/refs/tags/v%{version}/%{name}-%{version}.tar.gz
Source1:        %{name}-%{version}-vendor.tar.zst
Source2:        https://github.com/k2-fsa/sherpa-onnx/releases/download/v%{sherpa_ver}/sherpa-onnx-v%{sherpa_ver}-linux-x64-static-lib.tar.bz2

ExclusiveArch:  x86_64

BuildRequires:  %{_bindir}/appstreamcli
BuildRequires:  cargo
BuildRequires:  clang-devel
BuildRequires:  cmake
BuildRequires:  desktop-file-utils
BuildRequires:  gcc-c++
BuildRequires:  pkgconfig(libpipewire-0.3)
BuildRequires:  pkgconfig(xkbcommon)
BuildRequires:  rust >= 1.98.0
%if 0%{?fedora} || 0%{?rhel}
BuildRequires:  rust-srpm-macros
%endif

Requires:       hicolor-icon-theme
Requires:       libxkbcommon.so.0()(64bit)

Recommends:     /usr/bin/pactl
Recommends:     libxkbcommon-x11.so.0()(64bit)
Recommends:     xdg-desktop-portal

%description
Santhra captures system audio locally using PipeWire and produces real-time
offline streaming captions with sherpa-onnx. Includes the desktop application
(santhra-desktop), terminal CLI (santhra-cli), searchable SQLite transcript
history, and an optional local neural translation helper.

%prep
%autosetup -n %{name}-%{version} -a 1
mkdir -p .cargo .sherpa-archives
printf '\n' >> .cargo/config.toml
cat vendor-config.toml >> .cargo/config.toml
cp -p %{SOURCE2} .sherpa-archives/

%build
%{?set_build_flags}
export RUSTFLAGS="%{?build_rustflags}"
export CARGO_TARGET_DIR=target
export SHERPA_ONNX_ARCHIVE_DIR="$PWD/.sherpa-archives"
cargo build --frozen --release \
  -p santhra-desktop \
  -p santhra-cli \
  -p santhra-translate

%install
install -Dpm 0755 target/release/santhra-desktop %{buildroot}%{_bindir}/santhra-desktop
install -Dpm 0755 target/release/santhra-cli %{buildroot}%{_bindir}/santhra-cli
install -Dpm 0755 target/release/santhra-translate %{buildroot}%{_libexecdir}/%{name}/santhra-translate
strip %{buildroot}%{_bindir}/santhra-desktop
strip %{buildroot}%{_bindir}/santhra-cli
strip %{buildroot}%{_libexecdir}/%{name}/santhra-translate

install -Dpm 0644 apps/desktop/com.sankity.santhra.desktop \
  %{buildroot}%{_datadir}/applications/com.sankity.santhra.desktop
install -Dpm 0644 apps/desktop/com.sankity.santhra.metainfo.xml \
  %{buildroot}%{_metainfodir}/com.sankity.santhra.metainfo.xml
install -Dpm 0644 apps/desktop/assets/com.sankity.santhra.svg \
  %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/com.sankity.santhra.svg
install -Dpm 0644 apps/desktop/assets/com.sankity.santhra-symbolic.svg \
  %{buildroot}%{_datadir}/icons/hicolor/symbolic/apps/com.sankity.santhra-symbolic.svg
for size in 128 256 512; do
  install -Dpm 0644 "apps/desktop/assets/icons/${size}x${size}/com.sankity.santhra.png" \
    "%{buildroot}%{_datadir}/icons/hicolor/${size}x${size}/apps/com.sankity.santhra.png"
done

%check
desktop-file-validate %{buildroot}%{_datadir}/applications/com.sankity.santhra.desktop
appstreamcli validate --no-net %{buildroot}%{_metainfodir}/com.sankity.santhra.metainfo.xml
%{?set_build_flags}
export RUSTFLAGS="%{?build_rustflags}"
export CARGO_TARGET_DIR=target
export SHERPA_ONNX_ARCHIVE_DIR="$PWD/.sherpa-archives"
cargo test --frozen --release --workspace --exclude santhra-android

%files
%license LICENSE
%license THIRD_PARTY_LICENSES.md
%doc README.md
%doc CHANGELOG.md
%{_bindir}/santhra-desktop
%{_bindir}/santhra-cli
%dir %{_libexecdir}/%{name}
%{_libexecdir}/%{name}/santhra-translate
%{_datadir}/applications/com.sankity.santhra.desktop
%{_metainfodir}/com.sankity.santhra.metainfo.xml
%{_datadir}/icons/hicolor/scalable/apps/com.sankity.santhra.svg
%{_datadir}/icons/hicolor/symbolic/apps/com.sankity.santhra-symbolic.svg
%{_datadir}/icons/hicolor/128x128/apps/com.sankity.santhra.png
%{_datadir}/icons/hicolor/256x256/apps/com.sankity.santhra.png
%{_datadir}/icons/hicolor/512x512/apps/com.sankity.santhra.png

%changelog
* Tue Dec 15 2026 sankity <rifkisani.rs@gmail.com> - 1.0.0-1
- Initial portable RPM package for Santhra 1.0.0
