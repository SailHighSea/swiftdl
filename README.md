<div align="center">

<img src="app/icon.svg" width="88" alt="SwiftDL" />

# SwiftDL

**Every download, at full speed.**<br />
A free, open-source download manager for Windows, macOS and Linux.

[![Latest release](https://img.shields.io/github/v/release/SailHighSea/swiftdl?style=flat-square&color=ff8a1f&label=release)](https://github.com/SailHighSea/swiftdl/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/SailHighSea/swiftdl/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/SailHighSea/swiftdl/actions/workflows/ci.yml)
[![Platforms](https://img.shields.io/badge/platforms-Windows%20%C2%B7%20macOS%20%C2%B7%20Linux-555?style=flat-square)](#download)
[![MIT license](https://img.shields.io/badge/license-MIT-f4c430?style=flat-square)](LICENSE)

<a href="https://github.com/SailHighSea/swiftdl/releases/latest"><img src="https://img.shields.io/badge/Download-SwiftDL-ff8a1f" alt="Download SwiftDL" height="32" /></a>
<a href="https://sailhighsea.github.io/PkgMngr/add/?repo=SailHighSea/swiftdl"><img src="https://img.shields.io/badge/Add%20to-PkgMngr-555" alt="Add to PkgMngr" height="32" /></a>

[Download](#download) · [Features](#features) · [How it works](#how-it-works) · [Browser extension](#browser-extension) · [FAQ](#faq) · [Build from source](#build-from-source)

<br />

<img src="docs/assets/main-dark.png" width="1000" alt="SwiftDL in the Terminal theme: the download list with progress bars, and the details panel with speed graph" />

</div>

## Why SwiftDL

Browsers fetch a file over **one connection**, and many servers limit the speed of each connection. SwiftDL splits the file
across many connections, keeps every one busy until the last byte, and writes each part straight into the final file,
so there is nothing to merge afterwards. Progress is saved every second: a crash or a dropped Wi-Fi connection never
means starting over.

## Screenshots

<table>
<tr>
<td width="50%" valign="top"><img src="docs/assets/new-download.png" alt="New download window with size, category, folder, mirrors and SHA-256" /><br /><b>Know what you're getting.</b> Name, size and resume support are checked before you start.</td>
<td width="50%" valign="top"><img src="docs/assets/progress.png" alt="Progress window with a live bar for each of eight parts" /><br /><b>Watch every part.</b> Each connection has its own bar and speed.</td>
</tr>
<tr>
<td width="50%" valign="top"><img src="docs/assets/video.png" alt="Video download window with type, format, codec, quality and subtitles" /><br /><b>Video sites.</b> Pick format, quality and subtitles.</td>
<td width="50%" valign="top"><img src="docs/assets/torrent.png" alt="Torrent window with a folder tree and a priority for each file" /><br /><b>Torrents, file by file.</b> Choose files and set priorities.</td>
</tr>
<tr>
<td width="50%" valign="top"><img src="docs/assets/complete.png" alt="Download complete window with Open and Show in folder" /><br /><b>Done.</b> Open the file or show it in its folder.</td>
<td width="50%" valign="top"><img src="docs/assets/palette.png" alt="Command palette over the download list" /><br /><b>Command palette.</b> <kbd>Ctrl</kbd> <kbd>K</kbd> finds a download or runs any action.</td>
</tr>
</table>

<details>
<summary><b>Light mode</b></summary>
<br />
<img src="docs/assets/main-light.png" alt="SwiftDL's download list in the Terminal theme, light mode" />
</details>

<sub>Screenshots show simulated downloads.</sub>

## Download

Get SwiftDL from the [Releases page](https://github.com/SailHighSea/swiftdl/releases).

**Portable** (unzip anywhere and run it; settings, downloads and tools stay in a `data` folder beside the app):

| Platform | Download |
| --- | --- |
| **Windows** 10 and 11 (x64) | `SwiftDL_*_windows-x64-portable.zip`, run `SwiftDL.exe` |
| **Windows on ARM** | `SwiftDL_*_windows-arm64-portable.zip` |
| **Linux** | `SwiftDL_*_linux-x64-portable.tar.gz`, run `./SwiftDL` |

**Installers** come with tagged releases: Windows `.exe` or `.msi` (per user, no admin rights needed), and
Linux `.AppImage`, `.deb` or `.rpm`.

**macOS** builds are not made automatically for now. A release has them only when its Release workflow was run by hand
with "Build macOS" ticked.

**Updates.** On Windows, **Install and restart** updates a portable copy in its own folder (leaving `data` alone) or runs
the new installer. On
macOS and Linux, download the new portable archive and copy its files over the old ones. Settings > About sets how often
SwiftDL checks and whether it offers dev builds (named like `v0.3.1-dev1`, made from the `dev` branch). Before updating
itself, SwiftDL checks the download against the SHA-256 digest GitHub publishes with it.

**Checksums.** Releases include `SHA256SUMS.txt`. Run `Get-FileHash <file> -Algorithm SHA256` on Windows,
`shasum -a 256 <file>` on macOS or `sha256sum <file>` on Linux, and compare. A matching checksum rules out accidental
changes; it does not prove who published the file, so take both from the official
[Releases page](https://github.com/SailHighSea/swiftdl/releases).

## Features

**Speed**
- Up to 32 connections per file. A connection that finishes takes half of the biggest part left, and one that crawls is replaced.
- No merging step: no part files and no second copy on disk.
- **Mirrors:** share the parts between several links to the same file. Some official mirrors are found by themselves.

**Never start over**
- Pause, quit, lose the connection or crash: downloads carry on where they stopped.
- **Expired links:** click the file on the website again and SwiftDL continues the same download.
- **Another server:** use **Change address** on a stopped download. SwiftDL compares pieces of what it has with the new source and continues only if they match.
- A failed download is retried up to five times.

**What it downloads**
- **Video sites,** from 4K and HDR down to audio only, whole playlists, subtitles, chapters and SponsorBlock. HLS and DASH streams too.
- **Torrents and magnet links,** with a folder tree and a priority for each file.
- **FTP and Metalink**, and file hosts through Real-Debrid, AllDebrid or Premiumize with your own account.
- **Many links at once,** including patterns like `file[01-50].zip`, or found on a page.

**Control**
- Queues, a concurrency limit, a total speed limit and a limit for a single download.
- Schedule a start time or a daily window; quit, sleep or shut down when everything is done.
- When one download finishes: open it, open its folder, unpack it, then exit, sleep or shut down.
- **Repeat links are flagged:** adding a link that is already in your list tells you which download has it.
- Check a file against a SHA-256 you paste in, and unpack `.zip`, `.tar.gz` and `.7z`.

**Everyday**
- Lives in the tray and can start with your computer. A download's window can be tucked into its own tray icon that shows the percentage.
- Files are sorted into Video, Music, Programs, Compressed and Documents folders.
- A **Missing** button shows finished downloads whose file was moved or deleted.
- Proxies (including SOCKS5), binding to one network adapter, and watching the clipboard if you turn it on.

**Connect**
- An MCP server, so AI assistants such as Claude can add and check downloads.
- A QR code to send links from your phone on the same Wi-Fi.
- An aria2-compatible API and a small web page. Off by default and protected by a secret.

**Looks**
- The Terminal theme (default), a plain one or Panel; Auto, Light or Dark. The six classic themes are not drawn yet
  and show as Terminal.
- On Windows: Acrylic, Mica, Mica Alt or Solid windows. Compact, Normal or Comfortable rows. Interface size 90 to 150%.

## How it works

<img src="docs/assets/how-it-works.svg" alt="Your browser hands the link and cookies to SwiftDL; the engine checks the file, reserves it and downloads every part over its own connection, straight into the final file." width="1100" />

1. **Check.** SwiftDL asks the server for the first byte, which reveals the size and whether the file can be split.
2. **Reserve.** The full-size file is created on disk, so every connection writes to its own place.
3. **Split.** Each connection fetches one part with an HTTP range request.
4. **Rebalance.** A connection that finishes early takes over half of the largest remaining part.
5. **Save progress.** The missing ranges are saved every second.

<details>
<summary><b>Benchmark</b></summary>
<br />
<img src="docs/assets/benchmark.svg" alt="On a server limiting each connection to 2 MB/s: 1 connection 2.0 MiB/s in 32 seconds, 8 connections 15.9 MiB/s in 4 seconds, 16 connections 25.1 MiB/s in 2.6 seconds." width="820" />

Run it yourself with [`tools/throttle_server.py`](tools/throttle_server.py).
</details>

## Browser extension

Works in **Firefox, Chrome, Edge, Brave and Vivaldi**, and forks such as Opera, Zen, LibreWolf and Waterfox. It:

- Sends browser downloads to SwiftDL with your cookies and referrer, so downloads behind a login work.
- Adds **Download with SwiftDL** to the right-click menu, and a **Download video** button over video players.
- Lets the browser keep a download when you hold <kbd>Alt</kbd> while clicking.
- Catches downloads started by a form button (one connection, no resume).
- Can be turned off for a single site from its popup.

**Firefox:** install it from [Firefox Add-ons](https://addons.mozilla.org/firefox/addon/swiftdl-integration/), or use
**Settings → Browser → Add to Firefox**.

**Chrome, Edge, Brave and Vivaldi:** the extension ships with SwiftDL. In **Settings → Browser**, then:

1. Open `chrome://extensions` (or `edge://extensions`).
2. Turn on **Developer mode**.
3. Click **Load unpacked**.
4. Choose SwiftDL's extension folder (**Open extension folder** takes you there). Use that folder, not a copy: SwiftDL refreshes it when it updates.

**Portable copy, or SwiftDL running as administrator?** Turn on **Remote control** in Settings, then in the extension's
popup choose **Connect through a port instead** and enter the port and secret.

## FAQ

<details>
<summary><b>Is it really faster?</b></summary>

When the server limits each connection, which many do, yes. When one connection already fills your line, more can't add
speed, but resume and the queue still help.
</details>

<details>
<summary><b>Can it download from YouTube?</b></summary>

Yes, and from Vimeo, X, Reddit and other video sites. SwiftDL uses [yt-dlp](https://github.com/yt-dlp/yt-dlp) to find
the video and ffmpeg to join video and audio. Both are downloaded the first time you need them (on macOS and Linux,
install ffmpeg with your package manager). Only download what you have the right to. DRM-protected video is not supported.
</details>

<details>
<summary><b>Does SwiftDL collect any data?</b></summary>

No. It has no accounts, analytics or telemetry. It connects to the servers you download from, and to GitHub to check for
updates and to fetch yt-dlp and ffmpeg.
</details>

<details>
<summary><b>How do I uninstall it?</b></summary>

Installed: use **Apps & features** on Windows (or remove the app on macOS and Linux). Portable: close SwiftDL and delete
its folder, including `data`.
</details>

## Build from source

You need [Rust](https://rustup.rs). On Linux also the headers for fontconfig, xkbcommon, Wayland and X11 (on Ubuntu:
`libfontconfig1-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-dev libxcb1-dev`).

```bash
git clone https://github.com/SailHighSea/swiftdl
cd swiftdl
cargo test --workspace                                  # engine and backend
cargo test --manifest-path app-slint/Cargo.toml         # the app
cargo build --release --manifest-path app-slint/Cargo.toml
```

The program is `app-slint/target/release/swiftdl-app`. Put it next to an empty file named `portable` to keep its data
beside it. Installers are made from that build with the Tauri CLI's bundler (needs [Node.js](https://nodejs.org)):
`cd app-slint && npx @tauri-apps/cli@2 bundle`. It downloads its packaging tools the first time.

Set `SWIFTDL_SANDBOX=1` to try a build without registering it with browsers, magnet links or sign-in.

| Path | What it is |
| --- | --- |
| [`crates/engine`](crates/engine) | The download engine: probing, segmentation, resume and speed limiting |
| [`crates/cli`](crates/cli) | `swiftdl`, a command-line downloader built on the engine |
| [`crates/core`](crates/core) | The app's backend without an interface: download manager, settings, browser integration, updates |
| [`app-slint`](app-slint) | The desktop app: windows and tray, drawn with [Slint](https://slint.dev) |
| [`app`](app) | The earlier WebView2 app (Tauri). No longer released; kept until the Slint app has been tried |
| [`extension`](extension) | The browser extension (Manifest V3) |
| [`tools`](tools) | A throttled test server, a native-messaging test client and `test-build.ps1` |
| [`packaging`](packaging) | Generates winget and Homebrew files for a release |

The app's dependencies (versions as of 2026-12): Slint 1.19, `tokio` 1, `dirs` 7, `open` 5, `chrono` 0.4,
`serde_json` 1, `percent-encoding` 2.3; on Windows `windows` 0.62, `window-vibrancy` 0.8, `raw-window-handle` 0.6 and
`tauri-winrt-notification` 0.8; on Linux and macOS `rfd` 0.17 and `notify-rust` 4; on macOS `objc2` 0.6. `winresource`
0.1 adds the Windows icon at build time.

## Contributing

Bug reports, ideas and pull requests are welcome. Start with [CONTRIBUTING.md](CONTRIBUTING.md). Report security problems
privately as described in [SECURITY.md](SECURITY.md). Release notes are in the [CHANGELOG](CHANGELOG.md).

## License and credits

[MIT License](LICENSE). This project builds on [SwiftDL by harshsinghsv](https://github.com/harshsinghsv/swiftdl).
