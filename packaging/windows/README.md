# Windows Packaging (`x86_64`)

Santhra ships two **unpackaged Win32** Windows artifacts (following Microsoft's [Windows app packaging overview](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/packaging/) for direct-download Win32 + CLI apps) built from the same statically linked MSVC (`/MT`) binaries — no separate Visual C++ Redistributable required, targeting **Windows 10 (version 1903+) and Windows 11** (`x64`, plus `ARM64` via Windows 11 x64 emulation):

- **Installer (`santhra-<version>-windows-x86_64-setup.exe`)** — built with Inno Setup 6 (`santhra.iss`). Installs per-user by default without requiring UAC (`%LOCALAPPDATA%\Programs\Santhra`), supports interactive and silent scope overrides (`/CURRENTUSER` or `/ALLUSERS` via `PrivilegesRequiredOverridesAllowed=dialog commandline`), creates a Start Menu shortcut tagged with `AppUserModelID = com.sankity.santhra`, optionally adds `santhra-cli.exe` to `PATH` (preserving `REG_EXPAND_SZ`), and registers a standard uninstaller in **Settings → Apps → Installed apps**.
- **Portable archive (`santhra-<version>-windows-x86_64.zip`)** — extract anywhere and run `santhra-desktop.exe` (keep `santhra-translate.exe` in the same folder if using local translation).

> **Why unpackaged Win32 instead of MSIX?** Santhra does not rely on package-identity-gated Windows APIs (WASAPI loopback, tray, `AppUserModelID` Start Menu notifications, CLI `PATH` integration, and local sidecar spawning all work directly as unpackaged Win32), and MSIX requires a CA-trusted signing certificate or Microsoft Store submission for sideload-free installs. If Santhra is ever published to the Microsoft Store, MSIX or Store MSI/EXE submission (using the silent switches below) is the natural upgrade path.

## Executable Metadata, Icon & Manifests

All three binaries embed Windows PE `VERSIONINFO` resources (`ProductName`, `CompanyName`, `FileDescription`, `LegalCopyright`, `OriginalFilename`, `InternalName`, `FileVersion`) and `santhra.ico` (7 sizes, 16–256 px) via `winresource` during Windows builds (`apps/*/build.rs`):

- `santhra-desktop.exe` embeds [`santhra-desktop.manifest`](santhra-desktop.manifest): `asInvoker`, Windows 10/11 `<supportedOS>`, `PerMonitorV2` DPI awareness, `longPathAware`, and UTF-8 `activeCodePage`.
- `santhra-cli.exe` and `santhra-translate.exe` embed [`santhra-console.manifest`](santhra-console.manifest): `asInvoker`, Windows 10/11 `<supportedOS>`, `longPathAware`, and UTF-8 `activeCodePage` so C++ native paths (`sherpa-onnx`, `CTranslate2`, `SentencePiece`) handle non-ASCII user directories cleanly.

To regenerate `santhra.ico` after editing `apps/desktop/assets/com.sankity.santhra.svg` (on Linux with `rsvg-convert` and ImageMagick):

```bash
for size in 16 24 32 48 64 128 256; do
  rsvg-convert -w "$size" -h "$size" apps/desktop/assets/com.sankity.santhra.svg -o "/tmp/santhra-${size}.png"
done
magick /tmp/santhra-{16,24,32,48,64,128,256}.png packaging/windows/santhra.ico
```

## Building & Smoke Testing on Windows

Prerequisites: MSVC Build Tools, Rust (`rust-toolchain.toml`), CMake, and Inno Setup 6 (`ISCC.exe`, preinstalled on GitHub Actions `windows-latest`).

```powershell
# Build release binaries, audit PE metadata/manifests/static CRT/ZIP, and build Inno Setup installer
pwsh -File scripts/package-windows.ps1

# Run automated silent install -> ARP/PATH/shortcut/CLI/sidecar checks -> silent uninstall smoke test
pwsh -File scripts/test-windows-installer.ps1
```

Silent deployment switches (for winget, Intune, or automated scripts):
```powershell
# Per-user silent install (no UAC):
.\santhra-<version>-windows-x86_64-setup.exe /VERYSILENT /NORESTART /CURRENTUSER

# Per-machine silent install (requires elevation):
.\santhra-<version>-windows-x86_64-setup.exe /VERYSILENT /NORESTART /ALLUSERS
```

Useful switches for `scripts/package-windows.ps1`:
- `-Profile debug` — package `target\debug` binaries for fast CI verification.
- `-SkipBuild` — package already-built binaries without invoking `cargo build`.
- `-SkipInstaller` — build only the portable `.zip`.

## Audio Permissions & Troubleshooting

- **No microphone permission needed**: Santhra captures system playback audio via WASAPI shared-mode loopback on active render (output) endpoints (`AUDCLNT_STREAMFLAGS_LOOPBACK`). Windows Microphone Privacy settings do not block loopback capture, and no virtual audio cable is required.
- **Exclusive-mode apps**: If a DAW, media player, or game opens your output device in WASAPI exclusive mode, shared-mode loopback cannot tap that stream. Disable *"Allow applications to take exclusive control of this device"* in the device's Windows Sound Properties (Advanced tab) or switch to another output device.
- **Active output device**: At least one playback device must be active. Silent output produces no caption audio until media plays.
- **Windows SmartScreen**: Unsigned GitHub Release builds may trigger a SmartScreen prompt on first launch (reputation accumulates per hash unless signed with a consistent Authenticode identity such as Azure Artifact Signing or distributed via Microsoft Store). Verify your download against `SHA256SUMS.txt`, then choose **More info → Run anyway**.

## Uninstallation

Uninstall via **Settings → Apps → Installed apps → Santhra → Uninstall** (or run `unins000.exe /VERYSILENT /NORESTART`). Uninstalling removes the binaries, shortcuts, Add/Remove Programs entry, `PATH` entry (if added), autostart `Run` entry, and `AppUserModelId` notification registration while keeping your downloaded models and transcripts intact under `%LOCALAPPDATA%\Santhra` and `%APPDATA%\Santhra`.
