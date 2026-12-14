# Flatpak Packaging (`com.sankity.santhra`)

The Flatpak build uses `org.freedesktop.Platform//25.08` and relies on XDG portals so the app stays sandboxed without needing broad filesystem access.

| Feature | How it works in Flatpak |
|---|---|
| **System audio capture** | `--filesystem=xdg-run/pipewire-0` (`libpipewire-0.3.so.0` comes from the runtime) |
| **Per-app stream listing (`pactl`)** | `--socket=pulseaudio` (`/usr/bin/pactl` is included in `org.freedesktop.Platform//25.08`) |
| **Models & transcript DB** | `$XDG_DATA_HOME/santhra/` -> `~/.var/app/com.sankity.santhra/data/santhra/` |
| **Configuration** | `$XDG_CONFIG_HOME/santhra/config.toml` -> `~/.var/app/com.sankity.santhra/config/santhra/config.toml` |
| **Export save dialogs** | XDG FileChooser portal (via Rune's `native-file-dialog` feature) |
| **Notifications & autostart** | XDG Notification and Background portals (`rune-notify` and `rune::login_item`) |
| **Global shortcuts** | XDG GlobalShortcuts portal (`app_id = com.sankity.santhra`) |
| **System tray** | `--talk-name=org.kde.StatusNotifierWatcher` |
| **Local translation sidecar** | `/app/bin/santhra-translate` installed alongside `/app/bin/santhra-desktop` |

## Prerequisites

```bash
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak install --user -y flathub \
  org.freedesktop.Platform//25.08 \
  org.freedesktop.Sdk//25.08 \
  org.freedesktop.Sdk.Extension.rust-stable//25.08 \
  org.freedesktop.Sdk.Extension.llvm20//25.08
```

## Building & Testing Locally

```bash
# Build offline with flatpak-builder and export target/dist/santhra-<ver>-linux-x86_64.flatpak
scripts/package-flatpak.sh --install --smoke-test

# Launch the desktop app
flatpak run com.sankity.santhra

# Run the CLI inside the sandbox
flatpak run --command=santhra-cli com.sankity.santhra models list
```

## Submitting to Flathub

1. Tag a release (for example `v1.0.0`) so `docs/screenshots/desktop-captions-dark.png` and the source archive URL are live on GitHub.
2. Generate `cargo-sources.json` with `flatpak-cargo-generator.py Cargo.lock -o packaging/flatpak/cargo-sources.json`.
3. Update the source archive `sha256` in `packaging/flatpak/com.sankity.santhra.yml`.
4. Check the manifest and repo with `flatpak run --command=flatpak-builder-lint org.flatpak.Builder` before opening a pull request on `flathub/flathub`.
