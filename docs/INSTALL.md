# Installation & Removal

Prebuilt packages for Linux, Windows, and Android are published on [GitHub Releases](https://github.com/sankity/santhra/releases). Every release ships with a unified `SHA256SUMS.txt` file so you can verify downloads before installing:

```bash
sha256sum --ignore-missing -c SHA256SUMS.txt
```

---

## Linux (`x86_64`)

### Flatpak (Recommended for Most Distros)

Works on Fedora, Ubuntu, Linux Mint, Pop!_OS, openSUSE, SteamOS/Bazzite, Silverblue, and other desktop or immutable distributions. PipeWire, `pactl`, and XDG portals work out of the box, and the bundle embeds Flathub as `--runtime-repo` so `org.freedesktop.Platform//25.08` installs automatically when needed.

**Install or upgrade:**
```bash
flatpak install --user santhra-<version>-linux-x86_64.flatpak
flatpak run com.sankity.santhra
```

**Remove:**
```bash
flatpak uninstall --user com.sankity.santhra

# Optional: also remove downloaded models, history DB, and settings
rm -rf ~/.var/app/com.sankity.santhra
```

### Arch Linux / CachyOS / EndeavourOS (`.pkg.tar.zst` & AUR)

Native Arch packages follow Arch Linux FHS conventions (`/usr/bin/santhra-desktop`, `/usr/bin/santhra-cli`, and `/usr/lib/santhra/santhra-translate`).

**Install from GitHub Releases (`.pkg.tar.zst`):**
```bash
sudo pacman -U ./santhra-<version>-1-x86_64.pkg.tar.zst
```

**Or install via AUR (`packaging/aur/`):**
- `santhra-bin` — repacks the verified release binaries into Arch's directory layout (fastest AUR install, no compiler dependencies).
- `santhra` — compiles stable tagged releases from source (includes `check()`).
- `santhra-git` — compiles from `main`.

```bash
paru -S santhra-bin   # or santhra / santhra-git
```

Switching between `.pkg.tar.zst` and AUR variants (for example `santhra-git` to `santhra-bin`) replaces the previous package cleanly without touching user data.

**Remove:**
```bash
sudo pacman -Rns santhra   # or paru -Rns santhra-bin / santhra-git

# Optional: remove settings, models, and transcript history
rm -rf ~/.config/santhra ~/.local/share/santhra
```

### Debian / Ubuntu / Linux Mint (`.deb`)

Built on a Debian 12 Bookworm (`glibc 2.36`) baseline following Debian Policy with `t64`-compatible PipeWire dependencies (`/usr/bin/santhra-desktop`, `/usr/bin/santhra-cli`, and `/usr/libexec/santhra/santhra-translate`). Works on Debian 12/13+, Ubuntu 24.04/26.04+, Linux Mint 22+/LMDE 6+, Pop!_OS 24.04+, elementary OS 8+, and MX Linux 23+. On older LTS releases (Ubuntu 22.04 / Linux Mint 21), use the Flatpak package instead.

**Install or upgrade:**
```bash
sudo apt install ./santhra_<version>-1_amd64.deb
```
> If `apt` prints a notice that the download is performed unsandboxed as root when installing from `~/Downloads`, that is expected and safe (`_apt` cannot traverse your home directory, so `apt` reads the local file directly as root).

**Remove:**
```bash
sudo apt remove santhra

# Optional: remove settings, models, and transcript history
rm -rf ~/.config/santhra ~/.local/share/santhra
```

### Fedora / RHEL / CentOS / openSUSE (`.rpm`)

Built from `packaging/rpm/santhra.spec` on an Enterprise Linux 9 (`glibc 2.34`) baseline using cross-distro virtual provides (`/usr/bin/santhra-desktop`, `/usr/bin/santhra-cli`, and `%{_libexecdir}/santhra/santhra-translate`). Works on Fedora, RHEL/CentOS Stream/Rocky/AlmaLinux 9+, openSUSE Leap 15.6+/Tumbleweed, and Mageia.

**Install or upgrade:**
```bash
# Fedora / RHEL / CentOS Stream / Rocky / AlmaLinux:
sudo dnf install ./santhra-<version>-1.x86_64.rpm

# openSUSE Leap / Tumbleweed:
sudo zypper install ./santhra-<version>-1.x86_64.rpm
```

**Remove:**
```bash
sudo dnf remove santhra   # or: sudo zypper remove santhra

# Optional: remove settings, models, and transcript history
rm -rf ~/.config/santhra ~/.local/share/santhra
```

### Portable Tarball

Useful on minimal or custom distributions (Void, Gentoo, etc.).

**Install or upgrade:**
```bash
tar -xzf santhra-<version>-linux-x86_64.tar.gz
cd santhra-<version>-linux-x86_64
./install.sh
```

Ensure `~/.local/bin` is on your `PATH`.

**Remove:**
```bash
./uninstall.sh

# Optional: remove settings, models, and transcript history
rm -rf ~/.config/santhra ~/.local/share/santhra
```

### Linux Audio & Desktop Notes

- **Per-app capture (`pactl`)**: Listing individual application streams uses `pactl` (`libpulse` on Arch, `pulseaudio-utils` on Debian/Ubuntu/Fedora, included in the Flatpak runtime). Without `pactl`, system output sink capture still works.
- **Wayland global shortcuts**: Ensure `com.sankity.santhra.desktop` is installed (handled automatically by Flatpak, AUR, `.deb`, `.rpm`, and `./install.sh`) so your compositor's GlobalShortcuts portal can identify the app.
- **System tray on GNOME**: Install the AppIndicator / KStatusNotifierItem GNOME Shell extension if you want close-to-tray behavior.

---

## Windows (`x86_64`)

Requires Windows 10 (version 1903+) or Windows 11 (`x64`, or `ARM64` via x64 emulation). Santhra links the MSVC C runtime statically (`/MT`), so no separate Visual C++ Redistributable installer is required.

### Installer (Recommended)

`santhra-<version>-windows-x86_64-setup.exe` installs per-user into `%LOCALAPPDATA%\Programs\Santhra` by default (no administrator prompt required), adds a Start Menu shortcut with `AppUserModelID` support for Windows notifications, and can optionally add `santhra-cli.exe` to your `PATH`. For unattended/scripted installs, pass `/VERYSILENT /NORESTART /CURRENTUSER` (or `/ALLUSERS` when elevated).

**Install or upgrade:**
1. Download `santhra-<version>-windows-x86_64-setup.exe` from GitHub Releases and verify it against `SHA256SUMS.txt`.
2. Run the installer and follow the wizard (upgrading over an existing install replaces the binaries in place without touching your settings or downloaded models).

**Remove:**
1. Open **Settings -> Apps -> Installed apps**, select **Santhra**, and click **Uninstall** (this removes binaries, shortcuts, optional `PATH` entry, autostart `Run` entry, and notification registration).
2. Optional — remove saved configuration, downloaded models, and transcript history:
   ```powershell
   Remove-Item -Recurse -Force "$env:APPDATA\Santhra", "$env:LOCALAPPDATA\Santhra"
   ```

### Portable ZIP

**Install or upgrade:**
1. Download `santhra-<version>-windows-x86_64.zip` from GitHub Releases and verify its checksum.
2. Extract it to a folder of your choice (for example, `C:\Users\<you>\Apps\Santhra\`).
3. Keep `santhra-translate.exe` in the same folder as `santhra-desktop.exe` if you plan to use experimental local translation.
4. Double-click `santhra-desktop.exe` to launch (or run `santhra-cli.exe` from PowerShell / Terminal).
5. To upgrade, close Santhra (including from the system tray) and replace the files with the newer release archive.

**Remove:**
1. Quit Santhra completely (right-click the tray icon -> **Quit**).
2. If **Launch at login** was enabled, turn it off in **Settings** before deleting the folder.
3. Delete the extracted program folder.
4. Optional — remove saved configuration, downloaded models, and transcript history:
   ```powershell
   Remove-Item -Recurse -Force "$env:APPDATA\Santhra", "$env:LOCALAPPDATA\Santhra"
   ```

### Windows Audio Permissions & Troubleshooting

- **No microphone permission needed**: Santhra uses WASAPI shared-mode loopback on active playback (output) devices. Windows Microphone Privacy settings do not block system audio capture, and no virtual audio cable is needed.
- **Exclusive-mode audio apps**: If a DAW, game, or media player takes exclusive control of your output device, shared-mode loopback cannot read that stream. Turn off *"Allow applications to take exclusive control of this device"* in the device's Windows Sound Properties (Advanced tab) or switch to another playback device.
- **Active playback device**: At least one output device must be active. Silent output produces no caption audio until media plays.
- **Windows SmartScreen**: Unsigned builds may trigger a SmartScreen prompt on first launch. Verify your file against `SHA256SUMS.txt` from GitHub Releases, then select **More info -> Run anyway**.

---

## Android (10+ / API 29+)

**Install:**
1. Download `santhra-<version>-arm64-v8a.apk` from GitHub Releases.
2. Open the APK and allow installation from your browser or file manager.
3. Alternatively, track releases automatically with [Obtainium](https://github.com/ImranR98/Obtainium) pointed at `https://github.com/sankity/santhra`.

**Permissions requested at runtime:**
- **Microphone (`RECORD_AUDIO`)** — required by Android's `AudioPlaybackCapture` API.
- **Screen / Audio Capture (`MediaProjection`)** — prompted when you tap **Start** to capture system playback audio.
- **Display over other apps** — optional, only needed for the floating caption overlay.
- **Notifications** — used for the foreground service status bar and start/stop/overlay/lock controls.

**Upgrading from a debug build:** Uninstall any debug APK once before installing a release-signed APK (Android blocks in-place signature changes). All `v1.x` release builds upgrade in place without losing models or history.

**Remove:**
Uninstall **Santhra** from **Settings -> Apps -> Santhra -> Uninstall** (or long-press the launcher icon). Android automatically removes the app's private models, configuration, and SQLite transcript database (`<filesDir>/santhra`).

---

## macOS

macOS support is planned and not yet shipped.
