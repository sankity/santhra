# Windows Packaging (`x86_64`)

Santhra ships two Windows packages built from the same statically linked MSVC (`/MT`) binaries (no separate Visual C++ Redistributable required):

- **Installer (`santhra-<version>-windows-x86_64-setup.exe`)** — built with Inno Setup 6 (`santhra.iss`). Installs per-user by default without requiring UAC (`%LOCALAPPDATA%\Programs\Santhra`), creates a Start Menu shortcut tagged with `AppUserModelID = com.sankity.santhra`, optionally adds `santhra-cli.exe` to `PATH`, and registers a standard uninstaller in **Settings → Apps → Installed apps**.
- **Portable archive (`santhra-<version>-windows-x86_64.zip`)** — extract anywhere and run `santhra-desktop.exe` (keep `santhra-translate.exe` in the same folder if using local translation).

## Executable Metadata, Icon & Manifest

All three binaries embed Windows PE `VERSIONINFO` resources and `santhra.ico` via `winresource` during Windows builds (`apps/*/build.rs`). `santhra-desktop.exe` also embeds `santhra-desktop.manifest` declaring `asInvoker` execution level, `PerMonitorV2` DPI awareness, long-path support, and UTF-8 `activeCodePage`.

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
# Build release binaries, portable ZIP, and Inno Setup installer
pwsh -File scripts/package-windows.ps1

# Run automated PE metadata + silent install/uninstall smoke test
pwsh -File scripts/test-windows-installer.ps1
```

Useful switches for `scripts/package-windows.ps1`:
- `-Profile debug` — package `target\debug` binaries for fast CI verification.
- `-SkipBuild` — package already-built binaries without invoking `cargo build`.
- `-SkipInstaller` — build only the portable `.zip`.

## Audio Permissions & Troubleshooting

- **No microphone permission needed**: Santhra captures system playback audio via WASAPI shared-mode loopback on active render (output) endpoints (`AUDCLNT_STREAMFLAGS_LOOPBACK`). Windows Microphone Privacy settings do not block loopback capture, and no virtual audio cable is required.
- **Exclusive-mode apps**: If a DAW, media player, or game opens your output device in WASAPI exclusive mode, shared-mode loopback cannot tap that stream. Disable *"Allow applications to take exclusive control of this device"* in the device's Windows Sound Properties (Advanced tab) or switch to another output device.
- **Active output device**: At least one playback device must be active. Silent output produces no caption audio until media plays.
- **Windows SmartScreen**: Unsigned builds may trigger a SmartScreen prompt on first launch. Verify your download against `SHA256SUMS.txt` from GitHub Releases, then choose **More info → Run anyway**.

## Uninstallation

Uninstall via **Settings → Apps → Installed apps → Santhra → Uninstall** (or run `unins000.exe` in the install folder). Uninstalling removes the binaries, shortcuts, `PATH` entry (if added), autostart `Run` entry, and `AppUserModelId` notification registration while keeping your downloaded models and transcripts intact under `%LOCALAPPDATA%\Santhra` and `%APPDATA%\Santhra`.
