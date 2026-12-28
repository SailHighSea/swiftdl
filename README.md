<div align="center">

<img src="app/icon.svg" width="88" alt="SwiftDL" />

# SwiftDL

### Every download, at full speed.

The free, open-source download manager for Windows, macOS and Linux.

[![Latest release](https://img.shields.io/github/v/release/SailHighSea/swiftdl?style=flat-square&color=007aff&label=release)](https://github.com/SailHighSea/swiftdl/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/SailHighSea/swiftdl/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/SailHighSea/swiftdl/actions/workflows/ci.yml)
[![Platforms](https://img.shields.io/badge/platforms-Windows%20%C2%B7%20macOS%20%C2%B7%20Linux-555?style=flat-square)](#download)
[![Built with Rust and Tauri](https://img.shields.io/badge/built_with-Rust_%2B_Tauri-dea584?style=flat-square&logo=rust&logoColor=white)](#how-it-works)
[![MIT license](https://img.shields.io/badge/license-MIT-f4c430?style=flat-square)](LICENSE)

<br />

<img src="docs/assets/demo.gif" width="900" alt="Clicking Download on the Ubuntu website opens SwiftDL's New download window; after Start, the 5.9 GB file downloads over eight connections at about 29 MB/s" />

<sub>▶&nbsp; <a href="https://github.com/harshsinghsv/swiftdl/releases/download/v0.2.1/swiftdl-launch.mp4"><b>Watch the one-minute launch video</b></a></sub>

<br />
<br />

<a href="https://sailhighsea.github.io/PkgMngr/add/?repo=SailHighSea/swiftdl"><img src="https://img.shields.io/badge/Add%20to-PkgMngr-blue" alt="Add to PkgMngr" height="32" /></a>
<a href="https://github.com/SailHighSea/swiftdl/releases/latest"><img src="https://img.shields.io/badge/Download-SwiftDL-blue" alt="Download SwiftDL" height="32" /></a>

[Why SwiftDL](#your-browser-is-the-bottleneck) · [Download](#download) · [Features](#features) · [How it works](#how-it-works) · [Browser extension](#browser-extension) · [FAQ](#faq) · [Build from source](#build-from-source)

</div>

---

## Your browser is the bottleneck

Browsers download every file over **a single connection**, and many servers cap how fast each connection can go. Click Download on Ubuntu's 5.9 GB installer and Chrome settles in for nearly an hour:

<p align="center"><img src="docs/assets/problem.png" width="820" alt="Chrome's download bubble: ubuntu-26.04.1-desktop-amd64.iso at under 2 MB/s, 56 minutes left" /></p>

SwiftDL splits the same file across many connections at once and keeps every one of them busy until the last byte. Many download managers save each part as a separate file and then spend time merging them, with the file briefly taking up twice the disk space. SwiftDL writes every part straight into its place in the final file, so when the last byte arrives, the file is ready. Same file, same internet:

<p align="center"><img src="docs/assets/race.gif" width="820" alt="Same file, same internet: your browser on one connection takes 56 minutes, SwiftDL on eight connections takes 3 minutes 31 seconds" /></p>

And it saves its progress every second, so a crash, a closed laptop or a dropped Wi-Fi connection never means starting over.

It's light, too: the Windows installer is under 6 MB. The engine is written in Rust, and the app uses your system's own web view instead of bundling a browser.

## See it in action

Click a download in your browser and SwiftDL takes it from there, with your cookies, so downloads behind a login still work. On video sites, the **Download video** button on the player lets you pick a quality, from 4K and HDR down to audio only:

Everything lands in one place: live speed, every connection, queue, pause and resume.

<p align="center"><img src="docs/assets/app-dark.png" width="1000" alt="SwiftDL main window: the download list, with live speed, connections and a detail panel" /></p>

## Download

**Add to PkgMngr** opens [PkgMngr](https://github.com/SailHighSea/PkgMngr), if you have it, and searches for SwiftDL. Nothing is installed until you choose it.

**Portable** (unzip anywhere and run it; settings, downloads and tools stay in a `data` folder beside the app):

| Platform | Download |
| --- | --- |
| **Windows** 10 and 11 (x64) | `SwiftDL_*_windows-x64-portable.zip`, run `SwiftDL.exe` |
| **Windows on ARM** | `SwiftDL_*_windows-arm64-portable.zip` |
| **macOS** (Apple silicon and Intel) | `SwiftDL_*_macos-universal-portable.zip`, open `SwiftDL.app` (right-click, **Open**, the first time) |
| **Linux** (needs WebKitGTK 4.1) | `SwiftDL_*_linux-x64-portable.tar.gz`, run `./SwiftDL` |

macOS builds are paused for now; new releases carry Windows and Linux only, unless one was built with macOS by hand.

On Windows, **Install and restart** updates a portable copy in its own folder and leaves `data` alone. On macOS and Linux, download the new portable archive and copy its files over the old ones.

Settings > About checks for updates, sets how often SwiftDL looks and whether it offers dev builds. A skipped version stays quiet until the next one. Before updating itself, SwiftDL checks the download against the SHA256 digest GitHub publishes with it.

**Installers** come with tagged releases: Windows `.exe` or `.msi` (per user, no admin rights needed), macOS `.dmg`, and Linux `.AppImage`, `.deb` or `.rpm`.

Get them from the [Releases page](https://github.com/SailHighSea/swiftdl/releases). Builds named like `v0.3.1-dev1` are pre-releases made from the `dev` branch; once a version has a stable release, they are named for the next one.

Then add the [browser extension](#browser-extension) (Firefox, Chrome, Edge, Brave or Vivaldi) so SwiftDL can catch your downloads.

> [!NOTE]
> The official source for SwiftDL is [github.com/SailHighSea/swiftdl](https://github.com/SailHighSea/swiftdl). Download installers only from its [Releases page](https://github.com/SailHighSea/swiftdl/releases).

Starting with v0.6.5, a `SHA256SUMS.txt` file is included for checking its downloads. On
Windows, run `Get-FileHash .\SwiftDL_x.y.z_x64-setup.exe -Algorithm SHA256`
in PowerShell and compare the hash with the entry for that installer. On macOS,
run `shasum -a 256 <filename>` (or `sha256sum <filename>` on Linux) and compare it with the same file.
A matching checksum checks for accidental changes; it does not by itself prove
who published the file, so get both files from the official release.

## Features

<table>
<tr>
<td width="50%" valign="top">

### A window for every download

When your browser hands over a file, a small window asks where to save it. Press **Start** and the same window shows live progress, each connection's position and speed, and finally a **Download complete** summary with **Open** and **Show in folder**.

</td>
<td width="50%" valign="top">
<img src="docs/assets/window-progress.png" alt="Download window with live progress and a live log of each part" />
</td>
</tr>
<tr>
<td width="50%" valign="top">
<img src="docs/assets/window-new.png" alt="New download window with the file's address, size, category and save location" />
</td>
<td width="50%" valign="top">

### Know what you're getting first

SwiftDL checks the file before downloading: its real name, size, type and whether the server can resume it. Pick a category and folder, or **Download later** to queue it.

</td>
</tr>
<tr>
<td width="50%" valign="top">

### Fast by design

- **Many connections per file**, up to 32.
- **Dynamic segmentation:** when a connection finishes its part, it takes half of the biggest part left, so nothing sits idle near the end.
- **No merging step:** the file is reserved up front and every connection writes straight into it. No temporary part files, no "assembling" wait, no second copy on disk.
- **Mirrors:** paste other links to the same file and the parts are shared between all of them. If one server fails, the others take over.

</td>
<td width="50%" valign="top">
<img src="docs/assets/window-complete.png" alt="Download complete window with Open and Show in folder" />
</td>
</tr>
</table>

**Also included**

<table>
<tr>
<td width="50%" valign="top">

**Video**

- **YouTube and most video sites,** in any quality from 4K and **HDR** down to audio only.
- **Whole playlists:** pick the videos you want, as video or audio.
- **Subtitles, cover and chapters** saved into the video, and **SponsorBlock** to mark or cut out sponsor reads.
- **Streams (HLS and DASH)** are fetched many pieces at a time, not one by one.
- **Skip the window** if you like: start straight away at your usual quality.

**Downloads**

- **Resume anything.** Pause, quit, lose your connection or crash: SwiftDL continues where it stopped.
- **Torrents and magnet links.** Pick the files you want in a folder tree, and set a priority for each (highest first, or Off to skip). FTP links and Metalink files too.
- **Portable.** Run it from a folder or a USB stick; nothing is written to your profile.
- **Paste many links at once,** including patterns like `file[01-50].zip`.
- **Find files on a page** and download the ones you want.
- **Replace a dead link** and keep the parts already downloaded.
- **Check the file** against a SHA-256 you paste in.
- **Unpack archives** (`.zip`, `.tar.gz`, `.7z`) when they finish, if you want.
- **File-hosting links** through Real-Debrid, AllDebrid or Premiumize, with your own account.

</td>
<td width="50%" valign="top">

**Control**

- **Queues and speed limit.** Choose how many downloads run at once, move one to the front, and cap total bandwidth. In Settings → Speed, define named queues as `name = limit`, one per line; select a waiting or paused download and choose its queue in Details. The overall concurrency limit still applies.
- **Schedule.** Hold the queue until a set time, or set a daily window when queued downloads may start. Downloads already running continue when the window closes. Quit, sleep or shut down when everything is done, if you choose.
- **Select several downloads** and pause, resume or remove them together.
- **Command palette.** Press <kbd>Ctrl</kbd> <kbd>K</kbd> to find a download or run any action.
- **Works with AI assistants.** SwiftDL is an MCP server: ask Claude to download a link or check on your downloads.
- **Connect your phone with a QR code:** send links to your PC and follow downloads from your phone, on the same Wi-Fi.
- **Remote control.** An aria2-compatible API for tools like AriaNg and scripts, and a web page to follow downloads from your phone. Off by default, and protected by a secret.

**Network**

- **Proxies,** including SOCKS5, or your system's proxy settings.
- **Send downloads out through one network adapter,** so if your VPN drops, downloads stop instead of leaking.
- **Watch the clipboard** for links, if you turn it on.
- **Expired links pick up where they stopped.** When a download's link expires, click it on the website again: SwiftDL checks it's the same file and continues, instead of starting over.

**Everyday**

- **Lives in the tray** and starts with your computer. Close the window and downloads keep going, with the window's memory freed until you open it again. A download's window can also be sent to the tray, where its own icon shows progress.
- **Progress on the taskbar button.**
- **Tidy by default.** Files are sorted into Video, Music, Programs, Compressed and Documents folders.
- **Per-download controls.** The download window can limit that one download's speed, and open, unpack, exit, sleep or shut down when it finishes.
- **Retries by itself.** A failed download is tried again up to five times before it is marked failed.
- **Find what went missing.** Finished downloads whose file was moved or deleted are tagged, and the Missing button shows only those.
- **Rows as tall as you like.** Compact, Normal or Comfortable, in Settings.
- **Theme, mode and material.** A terminal theme (default), a plain one, Panel (the single-panel window and corner download card of SwiftDL 0.7.0) or six classic ones; Auto, Light or Dark; and on Windows an Acrylic, Mica, Mica Alt or Solid window. Interface size from 90 to 150%.

</td>
</tr>
</table>

<div align="center">
<img src="docs/assets/app-light.png" alt="SwiftDL in light mode" width="1000" />
</div>

### Torrents, file by file

Open a magnet link or .torrent file and SwiftDL lists everything inside as a folder tree. Tick whole folders or single files, and give each a priority from Ultra High to Ultra Low, or Off to skip it. Higher-priority files download first; the rest start as soon as those finish.

On Windows and Linux you can stop SwiftDL opening magnet links and .torrent files: turn off **Magnet links and .torrent files** on the welcome screen or in Settings.

To leave some file types to the browser, list them under **Settings → Ignored file types** (like `pdf, jpg`). A link you send to SwiftDL yourself is still downloaded.

<p align="center"><img src="docs/assets/window-torrent.png" width="620" alt="Torrent window: a folder tree with sizes and a priority for each file" /></p>

## How it works

<img src="docs/assets/how-it-works.svg" alt="Your browser hands the link and cookies to SwiftDL; the app asks where to save it and shows a window; the engine checks the file, reserves it and downloads every part over its own connection, straight into the final file." width="1100" />

1. **Check.** SwiftDL asks the server for the first byte. The answer reveals the file's size and whether it can be downloaded in parts.
2. **Reserve.** The full-size file is created on disk, so every connection can write to its own place.
3. **Split.** The file is divided into parts, one per connection, each fetched with an HTTP range request.
4. **Rebalance.** When a connection finishes early, it takes over half of the largest remaining part.
5. **Save progress.** The list of missing ranges is saved every second, which is what makes resume work after a crash.

### Benchmark

<img src="docs/assets/benchmark.svg" alt="On a server that limits each connection to 2 MB/s: 1 connection 2.0 MiB/s in 32 seconds, 8 connections 15.9 MiB/s in 4 seconds, 16 connections 25.1 MiB/s in 2.6 seconds." width="820" />

Eight connections finishing in exactly an eighth of the time shows the rebalancing at work: no connection is left idle while another finishes alone. You can run this yourself with [`tools/throttle_server.py`](tools/throttle_server.py).

## Browser extension

The SwiftDL extension works in **Chrome, Edge, Brave, Vivaldi and Firefox**, and in their forks such as Opera, Helium, Thorium, ungoogled-chromium, Zen, LibreWolf and Waterfox:

> [!TIP]
> **Firefox is the developer's recommended browser for SwiftDL.** The add-on is signed by Mozilla and installs with one click.

What it does:

- Sends browser downloads to SwiftDL, with your cookies and referrer.
- Adds **Download with SwiftDL** to the right-click menu on links and media.
- Shows a **Download video** button over video players.
- Hold <kbd>Alt</kbd> while clicking a link to let the browser handle that download.
- Catches downloads that a page starts with a form button (OneDrive and SharePoint "Download" on several files, for example) by repeating the same request. These run on one connection and can't resume.
- Can be turned off for a single site, or for form downloads only, from its popup.

**Firefox:** install it from [Firefox Add-ons](https://addons.mozilla.org/firefox/addon/swiftdl-integration/), or click **Add to Firefox** in SwiftDL's **Settings → Browser**.

**Chrome, Edge, Brave and Vivaldi:** the extension comes with SwiftDL, so there's nothing extra to download. In SwiftDL, click **Add the extension** (or go to **Settings → Browser**) and follow the four steps:

1. Open `chrome://extensions` (or `edge://extensions`).
2. Turn on **Developer mode**.
3. Click **Load unpacked**.
4. Choose SwiftDL's extension folder. The **Open extension folder** button takes you there. In a portable copy it's the `extension` folder beside the app; with an installer on Windows it's `%LOCALAPPDATA%\SwiftDL\extension`.

**Connect through a port:** where the browser can't use SwiftDL's helper, switch on **Remote control** in SwiftDL's Settings, then open the extension's popup, choose **Connect through a port instead** and enter the port and secret. SwiftDL must be running.

Use that folder rather than a copy: it stays in place and is refreshed when SwiftDL updates. If you don't have the app installed, `swiftdl-extension.zip` on the [Releases page](https://github.com/SailHighSea/swiftdl/releases) has the same files.

**Portable copy, or SwiftDL running as administrator?** The extension normally reaches SwiftDL through a helper that the installer registers with your browser. Where that isn't possible, turn on **Remote control** in SwiftDL's Settings and enter its port and secret under **Connect through a port instead** in the extension's popup.

Once the extension is on the Chrome Web Store, SwiftDL will offer it automatically: Chrome, Edge and Brave show a one-time **New extension added** prompt and you click **Enable**. No browser lets an app install an extension silently.

## FAQ

<details>
<summary><b>Is it really faster?</b></summary>

When the server limits each connection, which many do, yes, by roughly the number of connections (see the [benchmark](#benchmark)). When a single connection already fills your internet line, more connections can't add speed you don't have, but resume and the queue still help.
</details>

<details>
<summary><b>How is it different from IDM?</b></summary>

It's free, open source and runs on Windows, macOS and Linux. It also never merges: download managers like IDM save each part as a separate file and assemble them at the end, which takes time and briefly needs twice the disk space. SwiftDL writes every part straight into the final file.
</details>

<details>
<summary><b>Can it download videos from YouTube?</b></summary>

Yes, and from Vimeo, X, Reddit and other video sites, including whole YouTube playlists. Click the **Download video** button on the player (or paste the link into **New download**) and pick a quality, from 4K and HDR down to audio only. These sites don't serve a plain file, so SwiftDL uses [yt-dlp](https://github.com/yt-dlp/yt-dlp) to find the video, downloads it itself over many connections, and uses ffmpeg to join the video and audio. Both are downloaded the first time you need them (on macOS and Linux, install ffmpeg with Homebrew or your package manager), and yt-dlp is kept up to date. Only download what you have the right to. DRM-protected video, like Netflix, will never be supported.
</details>

<details>
<summary><b>What happens if my PC crashes mid-download?</b></summary>

Open SwiftDL and press **Resume**. Progress is saved every second, so at most a second of data is downloaded again, as long as the server supports resuming. SwiftDL tells you up front when it doesn't.
</details>

<details>
<summary><b>Do downloads that need a login work?</b></summary>

Yes, when they come from the browser extension. It passes the site's cookies, referrer and user agent along with the link. They're stored with the download so resume works too, and cleared when it completes.
</details>

<details>
<summary><b>Can I control it from my phone or a script?</b></summary>

Yes. Turn on **Remote control** in Settings. SwiftDL then answers aria2's API, so tools like AriaNg and your own scripts can add and manage downloads, and it serves a small web page for following downloads from your phone. It's off by default, every call needs your secret, and it only listens on your computer unless you allow your local network.
</details>

<details>
<summary><b>Does SwiftDL collect any data?</b></summary>

No. It has no accounts, analytics or telemetry. It only connects to the servers you download from, and to GitHub to check for updates and to fetch yt-dlp and ffmpeg when you first need them.
</details>

<details>
<summary><b>How do I uninstall it?</b></summary>

Installed with an installer: use **Apps & features** on Windows (or remove the app on macOS and Linux). The uninstaller also removes SwiftDL's browser registrations. Portable copy: close SwiftDL and delete its folder, including the `data` folder beside it.
</details>

## Build from source

You need [Rust](https://rustup.rs) and the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your OS.

```bash
git clone https://github.com/SailHighSea/swiftdl
cd swiftdl
cargo install tauri-cli --version "^2" --locked
cargo test --workspace
cd app/src-tauri && cargo tauri dev
```

| Path | What it is |
| --- | --- |
| [`crates/engine`](crates/engine) | The download engine: probing, segmentation, rebalancing, resume and speed limiting |
| [`crates/cli`](crates/cli) | `swiftdl`, a command-line downloader built on the engine |
| [`app/src-tauri`](app/src-tauri) | The desktop app: download manager, windows, tray and browser integration |
| [`app/ui`](app/ui) | The interface |
| [`extension`](extension) | The browser extension (Manifest V3), for Firefox and Chromium browsers; the build writes Firefox's manifest to `app/src-tauri/gen/extension-firefox` |
| [`tools`](tools) | A throttled test server, a native-messaging test client, and `test-build.ps1`, which builds installers and a portable copy into `test/` |
| [`video`](video) | The launch films, rendered frame by frame from HTML |
| [`packaging`](packaging) | Generates winget and Homebrew files for a release |

Working on the interface only? It is TypeScript, built with Vite: run `npm install` and `npm run dev` in `app/`, then open http://localhost:5179. A simulated backend fills it with downloads, so no Rust build is needed. Run `npm run build` once before building the app with Cargo.

## Contributing

Bug reports, ideas and pull requests are welcome. Start with [CONTRIBUTING.md](CONTRIBUTING.md). To report a security problem privately, see [SECURITY.md](SECURITY.md). Release notes are in the [CHANGELOG](CHANGELOG.md).

## License

SwiftDL is released under the [MIT License](LICENSE).
