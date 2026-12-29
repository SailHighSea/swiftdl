# Changelog

All notable changes to SwiftDL are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
uses [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Changed
- **The app is rebuilt with a Slint interface and no longer uses a web view.** Your downloads, settings, browser
  extension, magnet links and start-with-system setting carry over, and the update installs over the old copy.
- The six classic themes are not drawn yet; they show as Terminal and your choice is kept.
- A torrent's details panel has Files, Trackers and Peers tabs (files can be skipped or reordered while it
  downloads) and can be dragged wider. A finished download's window shows its size, time and average speed.
- Linux and macOS: the window has no see-through backdrop, and links can't be dragged onto it.
- Faster downloads, from upstream SwiftDL: a connection that crawls next to the others is replaced, the last pieces
  finish sooner, small files use fewer connections, videos and stream pieces download over more connections, and
  torrents also use the web servers they list.
- Sleep and Shut down after all downloads finish now count down 60 seconds in the main window, with **Cancel**.
  The window says when an action is set, and restarting SwiftDL forgets sleep and shut down.
- SwiftDL uses much less memory in the tray: closing the main window now frees it, and opening SwiftDL builds it again
  where it was. The current view, search and speed graph start afresh, and an unsaved dialog is discarded. Automatic
  update checks carry on while the window is closed.
- The browser extension's video button and quality menu have a terminal look: a "$ download" prompt, square corners
  and an orange outline.
- Theme and mode are chosen apart: Theme (Terminal, the default; Default; or Panel), picked
  from a picture of each, and Mode (Auto, Light or Dark). Saved choices carry over.
- In the Terminal look, the download window's details are a live log: a bar, percentage and speed for each part, and
  a map of where each part sits in the file.

### Internal
- The backend moved from the desktop app into its own crate, `crates/core`, which has no interface code; the app
  behaves as before.

### Added
- A link that is already in your list now says so, with that download's name and state, before you add it
  again (browser downloads and the New download window). You can still add it.
- Official mirrors, found by themselves: a LibreOffice download link downloads from several of the project's mirrors
  at once, and the file is checked against its SHA-256. The command line takes `--mirror`. From upstream SwiftDL.
- A **Minimize to tray** button on the window of a running download puts it away in the tray, with a pixel icon of its own
  showing the percentage. Click it to bring the window back; right-click to pause, resume or cancel. The window
  also comes back when the download finishes or fails, or from **Show download windows** in the tray menu.
- A paused or failed download can carry on from another server. After **Change address**, or a click on the same file
  elsewhere, pieces of what is already saved are compared with the new address, and it continues only if they match.
  Cookies and sign-in from the old site are not sent to the new one.

### Fixed
- The local API and phone page now start after an update, even while the copy being replaced still holds the port.
- A torrent with several files now saves into a folder named after it, instead of leaving the files loose in the
  download folder, so Open and Show in folder work. A torrent that was partly downloaded loose carries on where it is.
- A torrent with a single file no longer writes over a file that already has its name. It takes the next free name,
  such as "name (1).iso", and Open and Show in folder point at it.
- Two torrents with several files and the same name, queued together, now get a folder each instead of sharing one.
- Adding a torrent that is already downloading or being shared now fails with a message saying so, instead of showing as
  finished with an empty folder. Removing a finished torrent from the list also stops sharing it.
- "Delete from disk" now deletes a torrent's files. Only the files the torrent wrote go, and a folder is removed only
  when nothing else is left in it. Torrents finished before this change keep their files.
- The speed limit now covers videos, streams and torrents. A download's own limit does not apply to torrents.
- Mirrors on other sites no longer get the original site's cookies and login.
- Large new downloads on Windows start right away instead of sitting at about 0 B/s, and a failed or paused one
  shows its real error when the progress file can't be saved. From upstream SwiftDL, with thanks to @bimoalfarrabi.
- A settings or downloads file that can't be read is no longer overwritten with an empty one: it is kept as
  `*.damaged-*` in the data folder. Both files are also copied to `backup` there when another version of SwiftDL
  first runs (the last three copies are kept).
- A download from a server that doesn't allow splitting now says so while it runs, instead of showing
  "Resume: Supported" and waiting for parts that never appear.
- A download no longer fails when the server allows fewer connections than SwiftDL opens; it carries on with the ones
  the server accepts.
- Extension downloads no longer fail on Linux when a site's cookies are large.
- Videos with very long titles keep their file extension, so they can be joined.
- The New download window keeps "Embed in video" on one line, and drops "Reading the page" once the video's details
  are in.
- Firefox installs an add-on (.xpi) from a link again; the extension no longer catches it as a download. When SwiftDL
  can't be reached, a file left to Firefox keeps its name.
- Dev builds made after a stable release are numbered for the next version, so the updater offers them.

### Added
- The download window has "Speed limit" and "When done" tabs for that one download: a limit (which can be remembered for
  the site), and whether to show "Download complete", open the file or folder, unpack it, or then exit, sleep or shut down.
  The Panel theme's card doesn't have them.
- The Terminal look's part log shows each part's size, and "wait" for a part that hasn't started.
- A failed download tries again by itself, up to five times, waiting longer each time (5 seconds to 2 minutes). Progress
  starts the count over. A missing file (404) or a problem with the file or disk here is left for you.
- A Panel theme: the window and corner download card of upstream SwiftDL 0.7.0 (tabs, progress in parts, details in the
  row, bulk selection, Undo, search, link review), with this app's settings. The other themes are unchanged.
- From upstream 0.6.8 and 0.7.0: pasted lists take FTP and magnet links, and progress windows no longer pop up for
  every download of a batch or queue.
- A Terminal theme with monospace type, square corners, block progress bars, text-character icons, an orange accent
  and a link prompt under the list.
- On Windows, Settings has "Material": Acrylic (the default), Mica, Mica Alt or Solid behind the main window.
- Settings has "Row height": Compact, Normal or Comfortable rows in the download list.
- A new app icon: a white pixel arrow over an orange progress bar on a near-black square. The window, installer and
  browser extension use it too.
- The download list is a compact table with Name, Size, Progress, Speed and ETA / Date columns, a file-type icon on
  each row and a button to pause, resume, retry or show the file in its folder. It replaces the extension and category
  labels.
- A Missing button beside the sort choices shows only the downloads whose file has been moved or deleted. The clear
  button then removes just those from the list. It appears only when something is missing.
- Merged upstream SwiftDL 0.6.6 and 0.6.7 (see below): update check interval, skipped version, progress and SHA256
  check on update downloads, Missing file tag, sorting by name, date or size, a plain-GET fallback when a server
  rejects the range probe, and a yt-dlp update and retry on HTTP 403. Updates still come from this repository, portable
  copies and dev builds included, and the settings for them stay on the About tab.
- Settings and the welcome screen have a switch for opening magnet links and .torrent files with SwiftDL (Windows and
  Linux). Turning it off removes SwiftDL's registration.
- Settings has "Ignored file types": the browser keeps downloads of those types. Links sent to SwiftDL by hand are still
  taken (the reloaded extension is needed for that).
- Releases get their `SHA256SUMS.txt` again: the checksums job was not told which release to read.
- The download list is one list, newest first, without status headings. The details panel no longer opens when you click a
  download: a button at the top shows or hides it, and SwiftDL remembers the choice.
- Merged upstream SwiftDL fixes made after 0.6.5 (#33, #36; see Fixed).
- Merged upstream SwiftDL 0.5.1 to 0.6.5: AI assistant (MCP) and phone QR connections, video subtitles, SponsorBlock
  and embedded info, editable categories, expired links that continue, named queues, a daily start window, Start over,
  filtering files found on a page, an extension connection check, no browser Save As box beside SwiftDL's window,
  and a movable video button. Upstream's separate "Start with the computer" setting is still left out.
- The in-page "Download video" button has a close (×) button that hides it until the
  page is reloaded.

### Fixed
- Terminal look: a download of unknown size shows how much has arrived, and a queued one shows its place in line.
- Updating a portable copy no longer runs the setup program. On Windows it replaces the files in the portable folder
  and restarts (`data` is left alone); on macOS and Linux it offers the portable download.
- Extensionless direct media links (such as CDN video URLs with `Content-Type: video/mp4`) now infer their file extension and are sorted into the matching category folder instead of Other (#36).
- Right-click → "Download with SwiftDL" on a magnet link (or an ftp:// link) now sends the link to SwiftDL instead of flashing an error (#33).
- Firefox add-on: Android now requires Firefox 142 (where `data_collection_permissions` is supported); desktop stays at 140.
- Firefox add-on: the file type taken from a server's `Content-Type` is stripped to letters and digits before it is shown, and
  signing waits up to an hour for Mozilla's approval instead of 15 minutes.
- The Cancel and Save buttons are shown on the About tab again, so the update
  and debug-log switches there can be saved.
- Pasting or typing a video-site link (YouTube etc.) in New download no longer
  freezes the dialog; the quality window now opens.
- The "Download video" button on a YouTube watch page always downloads that
  page's video, not an "up next" video linked near the player.

### Added
- Merged upstream SwiftDL 0.4.3 and 0.5.0: Mirrors field in New download, the browser's own download box no longer
  shows beside SwiftDL's window, the extension can connect through a port, connection count fix, Linux
  window focus and save-folder fixes, and a macOS yt-dlp fix (see the entries below). Upstream's separate
  "Start with the computer" setting is left out: this build keeps its own start-at-sign-in setting, off by default.
- Merged upstream SwiftDL 0.4.2: ftp:// and Metalink/mirror downloads, SHA-256 check, archive unpacking, proxies, debrid services, site grabber, YouTube playlists, HDR quality, skip-the-video-window setting, queue order, aria2-compatible API and web remote, the Windows ARM64 installer fix (see the 0.4.x entries below).
- The video button's quality menu on YouTube and streams has a **More options…**
  row that opens SwiftDL's New download window with every choice (video and
  audio stream, codec, container, subtitles) instead of a fixed quality.
- Video tools (yt-dlp, deno) are checked for newer releases along with app
  updates; a notice appears when one is available, and Settings has "Check for
  tool updates" and "Update tools" buttons.
- A welcome screen on first run (installer and portable) to pick a theme and
  download the video tools.
- Select several downloads with Shift+click (range), Ctrl+click (toggle),
  Shift+arrows or Ctrl+A, then pause, resume, copy links or remove them together.
- An icon button to clear completed downloads from the list.
- A Torrents category in the sidebar for torrent and magnet downloads.
- Settings: start with Windows (hidden in the tray), a debug log (plus an
  always-on log of errors and crashes), check for updates, automatic update
  checks, an option to include dev builds, and a link to the GitHub repository.
  A new version shows as a notification that opens its release page.
- Dev builds now come with installers for Windows, macOS and Linux too.
- The torrent file picker is wider and shows the files as a folder tree (expand or collapse folders, tick a whole folder at once) with Size and Priority columns.
- Per-file priority in the torrent picker (Ultra High to Ultra Low, or Off to skip): higher priorities download first, lower ones start when those finish.
- Six classic themes in Settings: Flat 98, Win98, Mac System 7, Mac Platinum, Linux CDE and Linux GNOME 2. Same layout, different look.
- A stable version can be released without merging: run the Release workflow on `dev` with "Stable" ticked (merging to `main` also releases it).

### Fixed
- The video button now finds videos inside shadow DOM, so it appears on more
  sites, and on feeds it sends the video's own link instead of the site's
  front page.
- OneDrive/SharePoint "download as zip" (and other downloads a page starts
  with a form button) failed with "405 Method Not Allowed", because SwiftDL
  could only repeat a plain GET. The extension now passes the form's POST
  request to the app, which repeats it (one connection, no resume). A
  "Form (POST) downloads" switch in the extension popup turns this off so the
  browser handles them; the per-site switch already skips a whole site.
- Show in folder on the download-complete window now closes the window.

## [0.6.7] - 2026-12-19

### Added
- Downloaded files show a Missing file tag when the file has been moved or deleted from the save location (#39).
- Sort the download list by name, date or file size and keep the new order after restarting (#40).

### Fixed
- Fall back to a plain GET when a server rejects the `Range: bytes=0-0` probe (e.g. HTTP 416) and keep Start download usable with unknown size (#38).
- Automatically update `yt-dlp`, clear its cache, and retry once when a video download hits HTTP 403 Forbidden.

## [0.6.6] - 2026-12-16

### Added
- Check for updates from Settings, turn automatic checks on or off, choose how often SwiftDL looks, and keep a skipped version (#34).

### Changed
- Update downloads show progress and are checked against the release's SHA256 digest before the installer runs; a mismatched download is deleted, never started (#34).

## [0.6.5] - 2026-12-05

### Added
- Check the browser extension's connection and see whether the last handoff reached SwiftDL or returned to the browser.
- Publish SHA-256 checksums for release assets.
- Filter files found on a page by name or address and see how many are selected.
- Set a daily time window for starting queued downloads.
- Create named download queues with their own concurrency limits.
- Restart errored file downloads from scratch with **Start over** when saved progress cannot be resumed.

### Fixed
- Reject incorrect byte ranges and preserve partial downloads when saved progress no longer matches the file, the server stops supporting resume, or the destination becomes occupied.

### Changed
- Drag the video download button out of the way when it covers a site control (#31).

## [0.6.2] - 2026-12-01

### Fixed
- With "Ask where to save each file" on, Chrome, Edge, Brave and other
  Chromium browsers showed their Save As box next to SwiftDL's window. The
  extension now takes the download before the browser shows that box.
- Firefox, set to ask where to save files, showed its save box too. The
  add-on now stops a file's response as it arrives and hands it to SwiftDL,
  so the box never opens and the page you were on stays put.

## [0.6.1] - 2026-11-30

### Fixed
- The app froze on every "Start download" in 0.6.0, on all systems (#32).

## [0.6.0] - 2026-11-29

### Added
- **Connect an AI assistant** (Settings → Browser): SwiftDL is an MCP server,
  so Claude and other assistants can add downloads ("download this video as
  audio") and check, pause and resume them. Settings shows the line to paste
  into Claude Code and the config for Claude Desktop. Videos added this way
  start at once at the quality asked for, without a window.
- **Connect your phone** (Settings → Browser): one button turns on the
  connection and shows a QR code. Scan it on the same Wi-Fi and the phone
  opens SwiftDL's remote page already signed in: send links to the PC, and
  follow, pause and resume downloads.
- **Video extras** (Settings → General): subtitles in the languages you list,
  embedded in the video; SponsorBlock, to mark sponsor reads as chapters or
  cut them out; and the title, channel, chapters and thumbnail saved into the
  file (on by default). They're added after the video is downloaded, so a
  problem with one never fails the download.
- **Expired links continue automatically.** When a paused or failed download's
  link has expired, clicking the download on the website again continues it
  from where it stopped, with the new link and the browser's fresh cookies,
  instead of starting a new download. It only does this when the new link is
  the same file: the same size and server version (ETag or Last-Modified), or,
  without those, also the same name. A download that fails because its link
  expired now says so, and says what to do.
- **Edit the categories** (#30): Settings → General → Categories sets each
  category's folder (a name inside the download folder, a full path anywhere,
  or empty for the download folder itself) and its file types. Typing a file
  type into one category takes it out of the others.

## [0.5.2] - 2026-11-29

### Fixed
- **The update banner's buttons didn't respond when the download list was
  empty** (#20). The empty-list message covered them.
- **Taskbar progress showed only on the main window** (#28). Each download's
  own window now shows that download's progress on its taskbar button too, so
  it's there when the main window is closed to the tray.

## [0.5.1] - 2026-11-26

### Added
- **Download progress on the taskbar button** (#28): a bar for the running
  downloads, or a pulse while their sizes aren't known yet.

### Fixed
- **Downloads from the browser didn't arrive when SwiftDL ran as
  administrator** (#16). With Remote control on, the browser helper now hands
  downloads over through SwiftDL's port first, and the extension tries a port
  set in its popup before the helper.
- **Interface size above 100% cut off the bottom of the window** when it was
  enlarged or maximized (#29). The whole page is now zoomed by the app.

## [0.5.0] - 2026-11-24

### Added
- **The extension can connect through a port.** Where the browser can't use
  SwiftDL's helper (a portable copy, for example), switch on Remote control in
  SwiftDL, then enter its port and secret in the extension's popup (#16).

### Fixed
- **Linux: the save folder was named `Downloads\Video`** (a backslash) when
  sorting by file type (#26).

## [0.4.3] - 2026-11-23

### Added
- **Mirrors field** in the New download window: paste other links to the same
  file and the parts are shared between all of them (#23).

### Fixed
- **The browser's own download box showed next to SwiftDL's window.** The
  extension now drops the browser's download at once; if SwiftDL can't be
  reached, the browser downloads the file itself.
- **"8 connections" while the server let only one through.** Connections are
  counted only while data is arriving, and the New download window says "up
  to 8".
- **Linux: the New download window opened behind other windows** (#24). It now
  stays on top and asks the desktop to point at it.
- **macOS: "Python.framework is damaged"** (#21). yt-dlp now runs from an
  unpacked copy whose quarantine mark is cleared. Untested on a Mac.

## [0.4.2] - 2026-11-18

### Added
- **Select several downloads** (Ctrl/Cmd+click, Shift+click, Ctrl+A) and remove,
  pause or resume them together (#12).
- **Skip the video window.** Settings > General > Video links: start straight
  away at up to 1080p, the best available, or audio only (#17).
- **YouTube playlists.** Paste a playlist link to choose which videos to take,
  as video (up to 1080p or the best available) or as audio only (#17).
  Spotify links say plainly that its music is copy-protected.
- **HDR as its own quality choice** ("2160p HDR" next to "2160p") (#15). A plain
  "2160p" used to pick the HDR stream on videos that have one.

### Fixed
- **In-app update on Windows x64 installed the ARM64 installer**, which Windows
  refuses to run ("This app can't run on your PC"). The updater now picks the
  installer for the PC's own CPU, and the ARM64 installer is named
  `..._arm64_installer.exe` so older versions can't pick it by mistake.
- The New download window was cut off at the bottom since 0.4.0 added the
  SHA-256 row (#14). It starts taller and resizes more reliably.
- Firefox-based browsers (Zen, LibreWolf, Waterfox, Floorp, Mullvad) are
  recognised as Firefox, so SwiftDL shows them as connected (#18).
- macOS: yt-dlp's Python.framework was reported "damaged" on YouTube pages
  (#21). SwiftDL now clears macOS's quarantine mark from its tools folder.
  Not tested on a Mac.
- The extension popup says why it can't reach SwiftDL, for example when only
  the .exe was copied and not installed (#16).

## [0.4.1] - 2026-11-14

### Changed
- The video button on web pages is calmer: a flat button, and after sending it
  says "Sent" with a tick in the button itself instead of opening a box with
  one line of green text. Short messages and problems appear in a note sized
  to its words.

## [0.4.0] - 2026-11-10

### Added
- **More kinds of downloads.** `ftp://` links with resume; Metalink files
  (`.meta4`, `.metalink`) that download one file from several mirrors at once
  (the engine checks each mirror's size and falls over to another if one
  fails); a SHA-256 field that checks the finished file; and unpacking of
  finished `.zip`, `.tar.gz`, `.tar` and `.7z` archives (optional).
- **File-hosting links through a debrid service.** Real-Debrid, AllDebrid or
  Premiumize, with your own API token.
- **Find files on a page.** New download > Find files on a page lists the
  files a page links to, with category filters, and downloads the ones you pick.
- **Paste many links at once**, including patterns like `file[01-50].zip`.
- **Automation.** Quit, sleep or shut down when all downloads finish (once),
  and hold the queue until a chosen time.
- **Queue.** Waiting downloads show their place ("Queued #2"), "Download next"
  moves one to the front, "Clear" removes finished downloads from the list,
  and the tray has "Ignore speed limit".
- **Network.** SOCKS5 proxies, a network address to send downloads out from
  (a dropped VPN stops downloads instead of leaking), and an optional
  clipboard watcher.
- **Local API and web remote** (off by default). An aria2-compatible API for
  tools like AriaNg and scripts, and SwiftDL's own web page to watch and
  control downloads from a browser or phone. Needs a secret on every call, is
  local-only unless you allow your network, and refuses non-local hosts.
- **Interface size** setting (90 to 150%).
- **Replace a dead link.** Right-click a failed or paused download > Replace
  link from clipboard keeps the parts already downloaded.
- **Packaging.** An experimental Windows ARM64 build, and a script that writes
  winget and Homebrew files for a release.

### Changed
- Downloads now follow the system's proxy settings (they had been ignoring
  them).
- The extension asks the site before taking a download over from the browser.
  If the site refuses (403, a sign-in page), the browser keeps the download.
- A failed download has a "Download in browser" button.
- Plainer messages for sign-in-only videos and expired stream links.

### Fixed
- Google Drive share links now download the file instead of a warning page,
  and a link that answers with a web page instead of a file fails clearly.
- A tab left open for hours offered a stale stream; it now offers the newest.
- Possible fix for Bilibili failing with `[Errno 22]` on some Windows PCs
  (yt-dlp's output is read as raw bytes through plain pipes). Not reproduced
  here, so not confirmed.

## [0.3.5] - 2026-11-07

### Fixed
- YouTube downloads for signed-in browsers. The browser's YouTube cookies
  made the quick lookup find no formats, so the download fell back to a slow,
  single-connection yt-dlp run after 10-15 seconds. Quick lookups now go
  without cookies; the lookup with a JavaScript runtime keeps them.
- YouTube is looked up with the JavaScript runtime first, which solves its
  speed checks; without that, its servers send the file at a crawl.

### Changed
- The video quality menu is one short row per quality with its size, and
  fits without a scrollbar.
- On YouTube, the lookup starts once the pointer rests on a video for a
  second (not on every video watched), so the download usually starts the
  moment a quality is picked.

## [0.3.3] - 2026-11-07

### Added
- **Instant quality menu on any site.** The extension reads the qualities of
  the stream the page is already playing (HLS or DASH) and, on YouTube, from
  the player itself, so 1080p, 4K and the rest show at once.
- **SwiftDL downloads streams itself.** HLS and DASH pieces are fetched many
  at a time with the browser's cookies and joined into one MP4, with no wait
  for yt-dlp. Handles AES-128 streams, separate audio, and pause/resume.
- **Faster YouTube.** The video is looked up while you pick a quality, then
  downloaded directly over 16 connections (yt-dlp stays as the fallback).

### Changed
- The new logo everywhere: app, tray, installer, extension.
- A styled Windows installer (sidebar and header art, SwiftDL icons).
- The quality and category menus match the app instead of the system list.
- The app notices the extension within seconds of it being added.
- Tools (ffmpeg, yt-dlp) download over 8 connections; ffmpeg takes about a
  minute instead of up to twenty.
- The New download window says what it is actually waiting for, and gives
  up after 90 seconds instead of spinning forever.

## [0.3.2] - 2026-11-07

### Added
- **HLS and DASH streams** (`.m3u8` and `.mpd`). Videos that stream in
  pieces now download: the extension's video button and popup offer the
  stream, the New download window lists its qualities, and the pieces are
  joined into one MP4. Pasting a stream link into New download works too.
  The page's cookies, referrer and user agent go along, since stream
  servers often check them.
- **Update notifications.** SwiftDL checks GitHub for a new release a few
  seconds after it starts and twice a day. A banner shows the new version
  with "What's new" and an install button: on Windows it downloads the
  installer, closes SwiftDL, updates and reopens it; on macOS it downloads
  the .dmg, and on Linux it opens the release page. A skipped version stays
  quiet until the next one.
- **SwiftDL Integration is on Firefox Add-ons**
  (https://addons.mozilla.org/firefox/addon/swiftdl-integration/). Add to
  Firefox in Settings → Browser now opens the listing instead of the
  temporary-add-on steps.

### Changed
- **The interface is TypeScript.** `app/ui` is built by Vite in strict
  TypeScript, and every call to the backend is checked against the Rust
  types, so a mismatch is a build error. The look is unchanged.

### Added
- **Debug log.** SwiftDL writes what it does and any errors (failed
  downloads, yt-dlp errors, crashes) to `swiftdl.log` in its data folder.
  Settings → About → Open log, to attach to a bug report. (#4)

### Fixed
- **"Couldn't reach SwiftDL" from the video button** when the app was
  closed. The browser starts SwiftDL for each download, and a start that
  failed once is now retried. The message also says what really went wrong:
  after the extension is updated, pages that were already open must be
  reloaded, and the button now says so instead of blaming the app.
- **Pasting a YouTube or magnet link froze the app** on Windows: the New
  download window was created on the main thread, which deadlocks WebView2.
  Windows are now created on their own thread. (#4)
- Double-clicking a running download did nothing: the row's details are
  redrawn every half second, which swallowed the second click.
- The extension guide showed the folder path without its backslashes when
  SwiftDL couldn't look it up.
- Reading a video page gives up after 20 seconds without an answer instead
  of waiting forever.
- **Chromium forks can connect** (Helium, Thorium, ungoogled-chromium, Opera
  and others): on macOS and Linux SwiftDL now registers its native messaging
  host in any Chromium-style profile folder, not only five known browsers. (#2)
- **YouTube on systems without a bundled JavaScript runtime**: yt-dlp is told
  to use Deno, Node, Bun or QuickJS when one is installed, videos that only
  offer separate video and audio streams still download, and a missing
  runtime gets a clear message instead of "Requested format is not
  available". (#3)
- **Add the extension did nothing**: the banner was rebuilt every 15 seconds,
  which could swallow the click. (#1)

### Changed
- **One way to add the extension.** The banner, the empty state, the command
  palette and Settings → Browser all open the same guide. Each installed
  browser has an *Add to …* button that opens that browser's extensions page
  and copies the folder path, and the guide closes by itself as soon as the
  extension connects. (#1)
- Settings → Browser explains how to stop the browser's own Save As prompt
  showing as well as SwiftDL's. (#4)
- Settings → Browser shows the browsers' real logos, with status as text, and
  hides Save and Cancel when there's nothing to save.

## [0.3.1] - 2026-11-04

### Fixed
- **Magnet links and .torrent files did nothing** when you clicked Start
  download or Download later: adding a download only accepted web links, and
  the window didn't show the error. Magnet links and .torrent files on your
  computer are now accepted, pasting a magnet link into New download works,
  and any error adding a download is shown in the window.

### Added
- **Firefox add-on.** The extension now runs in Firefox 140 and later, built
  from the same code with Firefox's manifest and shipped with the app and as
  `swiftdl-firefox.xpi`. SwiftDL registers its native messaging host for
  Firefox, and Settings → Browser lists Firefox.

## [0.3.0] - 2026-11-01

### Added
- **Torrents and magnet links.** SwiftDL downloads torrents with its own
  BitTorrent engine (librqbit): the New download window lists the files to
  pick from, and progress shows peers and seeds.
- **Opens magnet links and .torrent files.** SwiftDL registers as the
  computer's handler for both on Windows, macOS and Linux, and the browser
  extension sends magnet links and .torrent downloads to it.
- **Seeding choice.** Settings → General → After a torrent finishes: stop
  sharing, share until a ratio of 1 or 2, or keep sharing. The download is
  ready either way.

## [0.2.3] - 2026-10-31

### Changed
- The download window's progress bar is a solid, easy-to-read bar instead of a
  thin line, and the status no longer starts with a coloured dot.

## [0.2.2] - 2026-10-31

### Added
- **Theme setting.** Settings → General → Theme: System (follow the computer's
  light or dark mode), Light or Dark. Picking one previews it at once, and open
  download windows follow it.

### Fixed
- The extension's "Download video" button no longer breaks onto two lines on
  large videos.

## [0.2.1] - 2026-10-30

### Added
- **Video sites.** The video button, the popup and the New
  download window offer each quality, from 4K down to audio only. These sites
  go through yt-dlp, with ffmpeg joining video and audio; both are fetched on
  first use (ffmpeg comes from the system on macOS and Linux) and yt-dlp is
  checked for updates daily. The download window shows yt-dlp's progress and
  steps such as merging.

### Changed
- **Adding the extension is a guided step.** Until the extension is on the
  Chrome Web Store, *Add the extension* opens a four-step guide that points at
  the copy SwiftDL installs, with a button to open that folder, instead of
  store buttons that led nowhere. The automatic-offer switch is hidden until
  the listing exists.
- **Simpler extension popup.** A compact menu in the app's style: the status
  under the name, single-line settings, and the video list only when the page
  has something to download.
- The New download window comes to the front instead of flashing in the
  taskbar.
- The README now points at the installed extension folder rather than the zip.

### Fixed
- Settings → Browser showed every browser as needing the extension even when
  it was connected. SwiftDL now records which browser the extension talked to
  from, and marks that browser as connected.
- Contacts that didn't come from a browser (such as a test) no longer count
  as the extension being connected.
- The extension popup no longer shows "SwiftDL isn't installed" while it is
  connected.
- The download window's shadow no longer shows as a faint box around it.

## [0.2.0] - 2026-10-30

### Added
- **A window for every download.** A file caught from the browser opens a
  small *New download* window (address, category, save location, size) instead
  of the main window. Starting it turns the same window into live progress, with
  each connection's start position and progress, and then a *Download complete*
  summary with Open and Show in folder.
- **Download video button.** The extension detects video and audio files a page
  loads and shows a button over video players that lists them. The popup lists
  them too, and the toolbar icon shows how many were found.
- **Automatic extension offer.** SwiftDL registers its extension with installed
  Chrome, Edge and Brave, which show a one-time *New extension added* prompt
  (requires the Chrome Web Store listing). A *Connect your browser* bar and a
  Browser settings page show which browsers were found and whether the
  extension has connected.
- **Alt+click bypass**, a per-site switch and a small-file threshold in the
  extension.
- **System tray.** Closing the main window keeps downloads and browser
  integration running; the tray menu opens or quits SwiftDL.
- The engine reports each connection's start, position and end.
- The uninstaller removes SwiftDL's browser registrations.
- Test pages for the extension in `tools/throttle_server.py`.

### Changed
- Calmer visual design: neutral buttons, one system-blue accent for progress
  and focus, no gradients, label/value details instead of boxed stat cards.
- New graphite logo.
- Redesigned extension popup in the app's style.
- Connections are shown as one rounded slot per connection, in both the main
  window and the download window.
- Softer file-type tiles throughout the app.

### Fixed
- Frameless windows no longer show the light Windows 11 border, and download
  windows no longer show white edges around their frame.

## [0.1.0] - 2026-10-30

### Added
- Segmented, resumable download engine: multiple connections per file, dynamic
  segmentation (idle connections take half of the largest remaining part),
  pre-allocated output written in place, resume file saved every second,
  retries with backoff, and a global speed limiter.
- `swiftdl` command-line tool.
- Desktop app (Tauri 2) with a queue, categories, settings, notifications,
  command palette, inspector with speed chart, and light and dark themes.
- Chromium extension (Manifest V3) that hands browser downloads to the app with
  cookies, referrer and user agent, plus a *Download with SwiftDL* context menu.
- The app doubles as the native messaging host and registers itself per user.
- GitHub Actions for CI and tagged releases (Windows, macOS, Linux and the
  extension zip).

[Unreleased]: https://github.com/harshsinghsv/swiftdl/compare/v0.4.2...HEAD
[0.4.2]: https://github.com/harshsinghsv/swiftdl/compare/v0.4.1...v0.4.2
[0.4.1]: https://github.com/harshsinghsv/swiftdl/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/harshsinghsv/swiftdl/compare/v0.3.5...v0.4.0
[0.3.5]: https://github.com/harshsinghsv/swiftdl/compare/v0.3.3...v0.3.5
[0.3.3]: https://github.com/harshsinghsv/swiftdl/compare/v0.3.2...v0.3.3
[0.3.2]: https://github.com/harshsinghsv/swiftdl/compare/v0.3.1...v0.3.2
[0.3.1]: https://github.com/harshsinghsv/swiftdl/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/harshsinghsv/swiftdl/compare/v0.2.3...v0.3.0
[0.2.3]: https://github.com/harshsinghsv/swiftdl/compare/v0.2.2...v0.2.3
[0.2.2]: https://github.com/harshsinghsv/swiftdl/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/harshsinghsv/swiftdl/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/harshsinghsv/swiftdl/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/harshsinghsv/swiftdl/releases/tag/v0.1.0
