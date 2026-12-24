<div align="center">
  <img src="assets/AppIcon.svg" width="96" height="96" alt="Rostfunk icon">

  # Rostfunk

  Lightweight AirPlay screen mirroring receiver for Windows.
</div>

Lightweight, pure-Rust AirPlay screen mirroring receiver for Windows 10/11 (x86_64).

Rostfunk receives AirPlay screen mirroring from iPhone and MacBook and renders it with low latency using Direct3D 11 and Media Foundation hardware-accelerated H.264 decoding (no jitter buffer for mirroring). It runs in the system tray, supports registry autostart, and is built with a static CRT.

## Limitations

- No FairPlay DRM support.
- Mirroring audio via AAC-ELD is supported during screen mirroring; audio-only AirPlay / ALAC is not yet implemented.

## Download

Download the latest stable release from [GitHub Releases](https://github.com/darksider110/Rostfunk/releases/latest).
Pre-release builds are available [here](https://github.com/darksider110/Rostfunk/releases?q=prerelease%3Atrue).

Each release provides `rostfunk.exe`, `Rostfunk-Setup.exe`, and `SHA256SUMS.txt`.

## Build

Requires Rust (Edition 2024) on Windows x86_64 with the MSVC toolchain.
Embedding the Windows icon resource also requires `rc.exe` from the Windows SDK
(included with the MSVC Build Tools / Windows SDK).

```sh
# Debug build with console logs (optional verbose tracing)
cargo run
# optionally:
set ROSTFUNK_TRACE=1
cargo run

# Release build
cargo build --release
```

The release executable is written to `target\release\rostfunk.exe`.

To build the Inno Setup installer, install Inno Setup 6 and run:

```sh
ISCC.exe installer\rostfunk.iss
```

The installer is written to `installer\Output\Rostfunk-Setup.exe`.

## Settings

Rostfunk provides a custom dark Slint Settings dialog, opened via **`Einstellungen...`** in the system tray. The dialog also includes a button to open `%APPDATA%\Rostfunk\config.ini` directly in the default text editor.

Settings are stored in `%APPDATA%\Rostfunk\config.ini` (falling back to `./config.ini` if `APPDATA` is unset) using a simple `key=value` format:

- `device_name`: AirPlay receiver name (default: `Rostfunk`).
- `focus_on_connect`: bring the mirroring window to the foreground on connect (default: `true`).
- `start_maximized`: start the mirroring window maximized (default: `false`).
- `auto_check_updates`: automatically check for updates at startup (default: `true`).
- `update_channel`: update channel, either `stable` (default) or `prerelease`.
- `language`: interface language, either `auto` (default; detects the Windows UI language), `de`, or `en`.

Changes in the Settings dialog are saved and applied immediately without pressing a separate save button. Renaming the AirPlay receiver is debounced while typing, and the AirPlay runtime is restarted once with the final non-empty device name.

The dialog also controls Windows autostart (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`).

## Updates

Rostfunk checks for updates automatically at startup (when `auto_check_updates` is enabled) and can be checked manually from the Settings dialog via **`Jetzt nach Updates suchen`**, which shows inline status feedback inside the dialog. The dialog can also download and install an available update immediately.

Update checks use the selected `update_channel`: `stable` queries `https://api.github.com/repos/darksider110/Rostfunk/releases/latest`, while `prerelease` queries `https://api.github.com/repos/darksider110/Rostfunk/releases?per_page=5` and picks the newest non-draft release. Releases are expected to provide a `rostfunk.exe` asset. When an update has been found, the system tray shows an optional **`Update installieren (v<version>)`** entry. Offline conditions and `404` responses are silently ignored during automatic checks. An optional `ROSTFUNK_GITHUB_TOKEN` environment variable can be set at runtime for authenticated GitHub API requests.

If a release includes a `SHA256SUMS.txt` asset with an entry for `rostfunk.exe`, the downloaded executable is verified against that SHA-256 hash before the update is applied.

## Usage

1. Make sure your iPhone/MacBook and the Windows PC are on the same LAN.
2. Allow Rostfunk on **Private Networks** in Windows Firewall when prompted.
3. On your iPhone/MacBook, open **Screen Mirroring** and select **Rostfunk**.
4. Closing the mirrored window disconnects the current session; the tray app keeps running.

## Disclaimer

Rostfunk is an unofficial, AirPlay-compatible receiver. It is not affiliated with, endorsed by, or sponsored by Apple Inc. AirPlay is a trademark of Apple Inc., registered in the U.S. and other countries and regions.

## License

Rostfunk is licensed under the GNU General Public License v3.0 only (GPL-3.0-only) — see `LICENSE`. It uses `rust-airplay`, which is licensed under GPL-3.0-or-later (used under GPL-3.0-only in Rostfunk), `rusty_aac`, which is licensed under Apache-2.0, and Slint (`GPL-3.0-only`, used under `GPL-3.0-only` in Rostfunk).
The app icon (`assets/AppIcon.svg` / `assets/rostfunk.ico`) was initially generated with AI and vectorized manually.
