<div align="center">
  <img src="assets/AppIcon.svg" width="96" height="96" alt="Rostfunk icon">

  # Rostfunk

  Lightweight AirPlay screen mirroring receiver for Windows.
</div>

Lightweight, pure-Rust AirPlay screen mirroring receiver for Windows 10/11 (x86_64).

Rostfunk receives AirPlay screen mirroring from iPhone and MacBook and renders it with low latency using Direct3D 11 and Media Foundation hardware-accelerated H.264 decoding (no jitter buffer for mirroring). It runs in the system tray, supports registry autostart, and is built with a static CRT.

## Limitations

- No FairPlay DRM support.
- Audio-only playback is not yet implemented (audio support is planned).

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

## Updates

Rostfunk checks for updates automatically at startup and from the system tray.
Update checks query `https://api.github.com/repos/darksider110/Rostfunk/releases/latest`
and expect a release asset named `rostfunk.exe`. Offline conditions and `404`
responses are silently ignored. An optional `ROSTFUNK_GITHUB_TOKEN` environment
variable can be set at runtime for authenticated GitHub API requests.

## Usage

1. Make sure your iPhone/MacBook and the Windows PC are on the same LAN.
2. Allow Rostfunk on **Private Networks** in Windows Firewall when prompted.
3. On your iPhone/MacBook, open **Screen Mirroring** and select **Rostfunk**.
4. Closing the mirrored window disconnects the current session; the tray app keeps running.

## Disclaimer

Rostfunk is an unofficial, AirPlay-compatible receiver. It is not affiliated with, endorsed by, or sponsored by Apple Inc. AirPlay is a trademark of Apple Inc., registered in the U.S. and other countries and regions.

## License

Rostfunk is licensed under the GNU General Public License v3.0 only (GPL-3.0-only) — see `LICENSE`. It uses `rust-airplay`, which is licensed under GPL-3.0-or-later (used under GPL-3.0-only in Rostfunk).
The app icon (`assets/AppIcon.svg` / `assets/rostfunk.ico`) was initially generated with AI and vectorized manually.
