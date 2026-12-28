//! Torrents and magnet links, through librqbit (a BitTorrent engine in Rust).
//!
//! A torrent is read first for its file list (the New download window lets
//! the user pick files), then run as a download like any other: progress,
//! speed, pause and resume. When it finishes it stops sharing, which is what
//! people expect from a download manager. SwiftDL also registers itself as
//! the computer's handler for magnet links and .torrent files.

use anyhow::{Context, Result, anyhow, bail};
use librqbit::{AddTorrent, AddTorrentOptions, AddTorrentResponse, Session, SessionOptions};
use serde::Serialize;
use crate::webseed::{Layout, WebSeeds};
use std::collections::HashSet;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use swiftdl_engine::header::HeaderMap;
use swiftdl_engine::{CancellationToken, Client, Outcome, Progress, SpeedLimiter};
use tokio::sync::OnceCell;

/// A magnet link, or the address or path of a .torrent file.
pub fn is_torrent(url: &str, filename: Option<&str>) -> bool {
    let url = url.trim();
    let path = url.split(['?', '#']).next().unwrap_or(url).to_ascii_lowercase();
    url.starts_with("magnet:") || path.ends_with(".torrent") || filename.is_some_and(|f| f.to_ascii_lowercase().ends_with(".torrent"))
}

/// The size torrent data is requested in.
const BLOCK: u64 = 16 * 1024;

/// One BitTorrent session for the whole app, started on first use.
static SESSION: OnceCell<Arc<Session>> = OnceCell::const_new();

async fn session() -> Result<Arc<Session>> {
    SESSION
        .get_or_try_init(|| async {
            let dir = crate::browser::data_dir().join("torrents");
            std::fs::create_dir_all(&dir)?;
            Session::new_with_opts(dir, SessionOptions::default()).await
        })
        .await
        .cloned()
}

/// What to give the engine: magnets as they are; .torrent files are read
/// (local) or fetched with the page's cookies (web), since many sites only
/// hand them out to a signed-in browser.
async fn source(client: &Client, url: &str, headers: &HeaderMap) -> Result<AddTorrent<'static>> {
    let url = url.trim();
    if url.starts_with("magnet:") {
        return Ok(AddTorrent::from_url(url.to_string()));
    }
    if url.starts_with("http://") || url.starts_with("https://") {
        let resp = client.get(url).headers(headers.clone()).send().await?.error_for_status()?;
        let bytes = resp.bytes().await?;
        if bytes.first() != Some(&b'd') {
            bail!("that link didn't return a .torrent file");
        }
        return Ok(AddTorrent::from_bytes(bytes.to_vec()));
    }
    let path = url.strip_prefix("file://").unwrap_or(url);
    Ok(AddTorrent::from_bytes(std::fs::read(path).with_context(|| format!("couldn't read {path}"))?))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TorrentFile {
    pub path: String,
    pub size: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TorrentInfo {
    pub name: String,
    pub files: Vec<TorrentFile>,
    pub size: u64,
}

/// Reads a torrent's name and files without downloading it. For a magnet
/// link this asks peers for the details first, which can take a moment.
pub async fn probe(client: &Client, url: &str, headers: &HeaderMap) -> Result<TorrentInfo> {
    let session = session().await?;
    let add = source(client, url, headers).await?;
    let opts = AddTorrentOptions { list_only: true, ..Default::default() };
    let resp = tokio::time::timeout(Duration::from_secs(90), session.add_torrent(add, Some(opts)))
        .await
        .map_err(|_| anyhow!("couldn't find anyone sharing this torrent"))??;
    let AddTorrentResponse::ListOnly(list) = resp else { bail!("unexpected answer from the torrent engine") };
    let info = &list.info;
    let name = info.name().map(|n| n.to_string()).unwrap_or_else(|| "torrent".into());
    let files: Vec<TorrentFile> = info
        .iter_file_details()
        .map(|f| TorrentFile { path: f.filename.to_pathbuf().to_string_lossy().replace('\\', "/"), size: f.len })
        .collect();
    let size = files.iter().map(|f| f.size).sum();
    Ok(TorrentInfo { name, files, size })
}

/// What happens after a torrent finishes (Settings > General).
#[derive(Clone, Copy)]
pub enum Seed {
    /// Stop sharing straight away.
    Stop,
    /// Keep sharing until this much has been uploaded, relative to its size.
    Ratio(f64),
    /// Keep sharing while SwiftDL is running.
    Forever,
}

impl Seed {
    pub fn from_setting(s: &str) -> Self {
        match s {
            "forever" => Seed::Forever,
            r => r.parse::<f64>().ok().filter(|r| *r > 0.0).map_or(Seed::Stop, Seed::Ratio),
        }
    }
}

pub struct Job {
    pub url: String,
    pub headers: HeaderMap,
    /// The folder it's saved into.
    pub dir: PathBuf,
    /// Indexes of the files to download; empty means all of them.
    pub files: Vec<usize>,
    /// Priority by file index (see `Item::torrent_prio`); empty = all equal.
    pub prio: Vec<i8>,
    pub seed: Seed,
}

/// The chosen files grouped by priority, highest first. The engine can only
/// download a set of files, so lower groups are added once the higher ones
/// are done. One group (the usual case) behaves exactly as before.
fn tiers(files: &[usize], prio: &[i8]) -> Vec<Vec<usize>> {
    let level = |i: usize| prio.get(i).copied().unwrap_or(0);
    let mut levels: Vec<i8> = files.iter().map(|&i| level(i)).collect();
    levels.sort_unstable_by(|a, b| b.cmp(a));
    levels.dedup();
    levels.into_iter().map(|l| files.iter().copied().filter(|&i| level(i) == l).collect()).collect()
}

/// Downloads a torrent, reporting into `progress` and `note`. Cancelling
/// stops it and keeps what's done; running it again checks the existing
/// pieces and continues.
pub async fn run(client: &Client, job: Job, progress: Arc<Progress>, note: crate::media::Note, cancel: CancellationToken, limiter: Arc<SpeedLimiter>) -> Result<Outcome> {
    let set_note = |t: Option<String>| *note.lock().unwrap() = t;
    set_note(Some(if job.url.starts_with("magnet:") { "Finding peers".into() } else { "Starting".into() }));
    let session = session().await?;
    std::fs::create_dir_all(&job.dir)?;
    let add = source(client, &job.url, &job.headers).await?;
    // Web servers the torrent lists join in as extra peers.
    let servers = match &add {
        AddTorrent::TorrentFileBytes(b) => crate::webseed::servers(b),
        _ => vec![],
    };
    let web = match servers.is_empty() {
        true => None,
        false => WebSeeds::open(client, servers).await.ok(),
    };
    let groups = tiers(&job.files, &job.prio);
    let multi = groups.len() > 1;
    let opts = AddTorrentOptions {
        output_folder: Some(job.dir.to_string_lossy().into_owned()),
        only_files: if multi { Some(groups[0].clone()) } else { (!job.files.is_empty()).then(|| job.files.clone()) },
        initial_peers: web.as_ref().map(|w| w.peers.clone()),
        overwrite: true, // lets a paused torrent pick up the pieces already on disk
        ..Default::default()
    };
    let handle = tokio::select! {
        r = session.add_torrent(add, Some(opts)) => r?.into_handle().ok_or_else(|| anyhow!("the torrent wasn't started"))?,
        _ = cancel.cancelled() => { set_note(None); return Ok(Outcome::Paused); }
    };

    if let Some(web) = &web {
        web.ready(Layout::of(&handle)?);
    }

    // With priority groups the total is everything chosen, not just the
    // group being downloaded now.
    let all_total: u64 = if multi {
        handle.with_metadata(|m| job.files.iter().filter_map(|&i| m.file_infos.get(i)).map(|f| f.len).sum()).unwrap_or(0)
    } else {
        0
    };
    let (mut group, mut settle) = (0usize, 0u32);
    let outcome = loop {
        // The setting can change while it runs. Data comes in blocks of 16 KB,
        // so a limit below one block could never let anything through.
        let limit = (limiter.is_limited()).then(|| NonZeroU32::new(limiter.rate().clamp(BLOCK, u32::MAX as u64) as u32)).flatten();
        if session.ratelimits.get_download_bps() != limit {
            session.ratelimits.set_download_bps(limit);
        }
        let stats = handle.stats();
        if let Some(e) = &stats.error {
            break Err(anyhow!("{e}"));
        }
        progress.total.store(if multi && all_total > 0 { all_total } else { stats.total_bytes }, Ordering::Relaxed);
        progress.resumable.store(true, Ordering::Relaxed);
        // While the engine checks the disk first, progress_bytes counts the
        // check, not data; report it only once the torrent is live.
        if stats.live.is_some() || stats.finished {
            progress.downloaded.store(stats.progress_bytes, Ordering::Relaxed);
        }
        if stats.finished && settle == 0 {
            if group + 1 < groups.len() {
                // This priority group is done: start the next one.
                group += 1;
                let set: HashSet<usize> = groups[..=group].iter().flatten().copied().collect();
                if let Err(e) = session.update_only_files(&handle, &set).await {
                    break Err(anyhow!("couldn't start the next priority group: {e}"));
                }
                settle = 4; // give the engine a moment to notice before trusting "finished" again
            } else {
                break Ok(Outcome::Completed);
            }
        }
        settle = settle.saturating_sub(1);
        match &stats.live {
            Some(live) => {
                let peers = live.snapshot.peer_stats.live;
                let seeds = live.snapshot.peer_stats.live_seeders;
                progress.connections.store(peers as usize, Ordering::Relaxed);
                set_note(Some(match peers {
                    0 => "Looking for peers".into(),
                    1 => "Downloading from 1 peer".into(),
                    n => format!("Downloading from {n} peers · {seeds} seeding"),
                }));
            }
            None => set_note(Some("Checking existing pieces".into())),
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(500)) => {}
            _ = cancel.cancelled() => break Ok(Outcome::Paused),
        }
    };
    drop(web);
    progress.connections.store(0, Ordering::Relaxed);
    set_note(None);
    match (&outcome, job.seed) {
        // Finished and set to keep sharing: the download is complete now,
        // and sharing carries on in the background until its limit.
        (Ok(Outcome::Completed), seed @ (Seed::Ratio(_) | Seed::Forever)) => {
            let session = session.clone();
            tauri::async_runtime::spawn(async move {
                if let Seed::Ratio(ratio) = seed {
                    loop {
                        tokio::time::sleep(Duration::from_secs(5)).await;
                        let stats = handle.stats();
                        if stats.error.is_some() || stats.total_bytes == 0 || stats.uploaded_bytes as f64 >= stats.total_bytes as f64 * ratio {
                            break;
                        }
                    }
                    let _ = session.delete(handle.id().into(), false).await;
                }
                // Forever: the torrent stays in the session until SwiftDL quits.
            });
        }
        // Otherwise stop sharing and let go of the files; what was
        // downloaded stays on disk.
        _ => {
            let _ = session.delete(handle.id().into(), false).await;
        }
    }
    outcome
}

// ---------- the computer's handler for magnet links and .torrent files ----------

/// Turns SwiftDL's handling of magnet links and .torrent files on or off.
pub fn set_handlers(on: bool) -> Result<()> {
    if on { register_handlers() } else { unregister_handlers() }
}

/// Takes SwiftDL's registration away again, leaving other apps' entries alone.
/// (macOS has no such step: the app bundle itself declares both.)
fn unregister_handlers() -> Result<()> {
    #[cfg(windows)]
    {
        use winreg::RegKey;
        use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        // Already gone is fine; anything else is reported.
        let gone = |r: std::io::Result<()>| match r {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
        let value = |key: &str, name: &str| hkcu.open_subkey_with_flags(key, KEY_READ | KEY_SET_VALUE).and_then(|k| k.delete_value(name));
        let read = |key: &str| hkcu.open_subkey(key).and_then(|k| k.get_value::<String, _>("")).unwrap_or_default();

        gone(hkcu.delete_subkey_all(r"Software\Classes\SwiftDL.Torrent"))?;
        gone(hkcu.delete_subkey_all(r"Software\SwiftDL\Capabilities"))?;
        gone(value(r"Software\RegisteredApplications", "SwiftDL"))?;
        gone(value(r"Software\Classes\.torrent\OpenWithProgids", "SwiftDL.Torrent"))?;
        if read(r"Software\Classes\.torrent") == "SwiftDL.Torrent" {
            gone(value(r"Software\Classes\.torrent", ""))?;
        }
        if is_our_command(&read(r"Software\Classes\magnet\shell\open\command")) {
            gone(hkcu.delete_subkey_all(r"Software\Classes\magnet"))?;
        }
        notify_shell();
    }
    #[cfg(target_os = "linux")]
    linux::unregister()?;
    Ok(())
}

/// Whether a "magnet" open command starts SwiftDL.
#[cfg(any(windows, test))]
fn is_our_command(command: &str) -> bool {
    let program = command.trim().trim_start_matches('"').split('"').next().unwrap_or("");
    let file = program.rsplit(['\\', '/']).next().unwrap_or("").to_ascii_lowercase();
    file.starts_with("swiftdl")
}

#[cfg(windows)]
fn notify_shell() {
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHChangeNotify(event: i32, flags: u32, a: *const std::ffi::c_void, b: *const std::ffi::c_void);
    }
    const SHCNE_ASSOCCHANGED: i32 = 0x0800_0000;
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, 0, std::ptr::null(), std::ptr::null()) };
}

/// Makes SwiftDL open magnet links and .torrent files. Windows won't let an
/// app override a choice the user already made for another program; there
/// SwiftDL is listed in Default apps so it can be picked.
pub fn register_handlers() -> Result<()> {
    #[cfg(windows)]
    {
        use winreg::RegKey;
        use winreg::enums::HKEY_CURRENT_USER;
        let exe = std::env::current_exe()?.to_string_lossy().into_owned();
        let open = format!("\"{exe}\" --open \"%1\"");
        let icon = format!("\"{exe}\",0");
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let classes = hkcu.create_subkey(r"Software\Classes")?.0;

        // magnet: links
        let magnet = classes.create_subkey("magnet")?.0;
        magnet.set_value("", &"URL:Magnet link")?;
        magnet.set_value("URL Protocol", &"")?;
        magnet.create_subkey("DefaultIcon")?.0.set_value("", &icon)?;
        magnet.create_subkey(r"shell\open\command")?.0.set_value("", &open)?;

        // .torrent files
        let progid = classes.create_subkey("SwiftDL.Torrent")?.0;
        progid.set_value("", &"Torrent file")?;
        progid.create_subkey("DefaultIcon")?.0.set_value("", &icon)?;
        progid.create_subkey(r"shell\open\command")?.0.set_value("", &open)?;
        let ext = classes.create_subkey(".torrent")?.0;
        ext.set_value("", &"SwiftDL.Torrent")?;
        ext.set_value("Content Type", &"application/x-bittorrent")?;
        ext.create_subkey("OpenWithProgids")?.0.set_value("SwiftDL.Torrent", &"")?;

        // Listed in Settings > Apps > Default apps.
        let caps = hkcu.create_subkey(r"Software\SwiftDL\Capabilities")?.0;
        caps.set_value("ApplicationName", &"SwiftDL")?;
        caps.set_value("ApplicationDescription", &"Fast, open-source download manager")?;
        caps.create_subkey("FileAssociations")?.0.set_value(".torrent", &"SwiftDL.Torrent")?;
        caps.create_subkey("URLAssociations")?.0.set_value("magnet", &"magnet")?;
        hkcu.create_subkey(r"Software\RegisteredApplications")?.0.set_value("SwiftDL", &r"Software\SwiftDL\Capabilities")?;
        notify_shell();
    }
    #[cfg(target_os = "linux")]
    linux::register()?;
    #[cfg(target_os = "macos")]
    macos::set_default_handler();
    Ok(())
}

/// Linux: a hidden desktop entry for magnet links and .torrent files, set
/// as the default with xdg-mime. Opening one starts `SwiftDL --open <it>`.
#[cfg(target_os = "linux")]
mod linux {
    use anyhow::Result;
    use std::path::PathBuf;
    use std::process::Command;

    const ENTRY: &str = "swiftdl-handler.desktop";
    const TYPES: [&str; 2] = ["x-scheme-handler/magnet", "application/x-bittorrent"];

    fn applications() -> Result<PathBuf> {
        Ok(std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .ok_or_else(|| anyhow::anyhow!("no home folder"))?
            .join("applications"))
    }

    /// Without the entry, the desktop falls back to another program.
    pub fn unregister() -> Result<()> {
        let apps = applications()?;
        match std::fs::remove_file(apps.join(ENTRY)) {
            Ok(()) => {
                let _ = Command::new("update-desktop-database").arg(&apps).status();
                Ok(())
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn register() -> Result<()> {
        // An AppImage runs from a temporary mount; $APPIMAGE is the file itself.
        let exe = std::env::var_os("APPIMAGE").map(PathBuf::from).map_or_else(std::env::current_exe, Ok)?;
        let apps = applications()?;
        std::fs::create_dir_all(&apps)?;
        // Desktop entries quote the program and escape \ and " inside it.
        let exec = exe.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName=SwiftDL\nComment=Open torrents and magnet links in SwiftDL\n\
             Exec=\"{exec}\" --open %u\nIcon=swiftdl\nTerminal=false\nNoDisplay=true\nMimeType={};\n",
            TYPES.join(";")
        );
        std::fs::write(apps.join(ENTRY), entry)?;
        for t in TYPES {
            let _ = Command::new("xdg-mime").args(["default", ENTRY, t]).status();
        }
        let _ = Command::new("update-desktop-database").arg(&apps).status();
        Ok(())
    }
}

/// macOS: the app bundle declares magnet links and .torrent files
/// (Info.plist); this makes SwiftDL their default handler, and the system
/// hands them over as "opened" events (see main.rs).
#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::c_void;

    type CFStringRef = *const c_void;
    const UTF8: u32 = 0x0800_0100;
    const ALL_ROLES: u32 = 0xFFFF_FFFF;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithBytes(alloc: *const c_void, bytes: *const u8, len: isize, encoding: u32, external: u8) -> CFStringRef;
        fn CFRelease(cf: *const c_void);
    }
    #[link(name = "CoreServices", kind = "framework")]
    unsafe extern "C" {
        fn LSSetDefaultHandlerForURLScheme(scheme: CFStringRef, bundle_id: CFStringRef) -> i32;
        fn LSSetDefaultRoleHandlerForContentType(content_type: CFStringRef, role: u32, bundle_id: CFStringRef) -> i32;
    }

    fn cf(s: &str) -> CFStringRef {
        unsafe { CFStringCreateWithBytes(std::ptr::null(), s.as_ptr(), s.len() as isize, UTF8, 0) }
    }

    pub fn set_default_handler() {
        let (scheme, uti, app) = (cf("magnet"), cf("org.bittorrent.torrent"), cf("com.swiftdl.app"));
        unsafe {
            LSSetDefaultHandlerForURLScheme(scheme, app);
            LSSetDefaultRoleHandlerForContentType(uti, ALL_ROLES, app);
            for r in [scheme, uti, app] {
                CFRelease(r);
            }
        }
    }
}

/// A magnet link or .torrent file the app was opened with (by the system,
/// as their handler), as `--open <arg>` or as a bare argument.
pub fn parse_open_arg(args: &[String]) -> Option<crate::manager::Incoming> {
    let arg = args.iter().skip(1).find(|a| a.starts_with("magnet:") || (a.to_ascii_lowercase().ends_with(".torrent") && Path::new(a).exists()))?;
    Some(crate::manager::Incoming { url: arg.clone(), filename: None, referrer: None, cookies: None, user_agent: None, method: None, body: None, content_type: None, qualities: None, pick: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_own_magnet_command_is_removed() {
        assert!(is_our_command(r#""D:\Apps\SwiftDL\SwiftDL.exe" --open "%1""#));
        assert!(is_our_command(r#""C:\x\swiftdl-app.exe" --open "%1""#));
        assert!(!is_our_command(r#""C:\qBittorrent\qbittorrent.exe" "%1""#));
        assert!(!is_our_command(r#""C:\swiftdl-old\other.exe" "%1""#));
        assert!(!is_our_command(""));
    }

    #[test]
    fn recognises_torrents() {
        assert!(is_torrent("magnet:?xt=urn:btih:dd8255ecdc7ca55fb0bbf81323d87062db1f6d1c", None));
        assert!(is_torrent("https://example.com/files/ubuntu.iso.torrent?key=1", None));
        assert!(is_torrent(r"C:\Users\me\Downloads\film.TORRENT", None));
        assert!(is_torrent("https://tracker.example/download.php?id=42", Some("film.torrent")));
        assert!(!is_torrent("https://example.com/ubuntu.iso", None));
    }

    #[test]
    fn reads_the_seeding_setting() {
        assert!(matches!(Seed::from_setting("stop"), Seed::Stop));
        assert!(matches!(Seed::from_setting("1"), Seed::Ratio(r) if r == 1.0));
        assert!(matches!(Seed::from_setting("2"), Seed::Ratio(r) if r == 2.0));
        assert!(matches!(Seed::from_setting("forever"), Seed::Forever));
        assert!(matches!(Seed::from_setting("nonsense"), Seed::Stop));
    }

    #[test]
    fn groups_files_by_priority() {
        // No priorities: one group, as before.
        assert_eq!(tiers(&[0, 1, 2], &[]), vec![vec![0, 1, 2]]);
        // Highest first; files without a level count as normal (0).
        assert_eq!(tiers(&[0, 1, 2, 3], &[0, 2, -1, 2]), vec![vec![1, 3], vec![0], vec![2]]);
        // Only the chosen files are grouped.
        assert_eq!(tiers(&[2], &[5, 5, 1]), vec![vec![2]]);
    }

    #[test]
    fn finds_the_link_to_open() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(parse_open_arg(&args(&["swiftdl", "--open", "magnet:?xt=urn:btih:abc"])).unwrap().url, "magnet:?xt=urn:btih:abc");
        assert!(parse_open_arg(&args(&["swiftdl", "--add", "xyz"])).is_none());
    }
}

/// Downloads from the real BitTorrent network for a while; run on demand:
/// `cargo test -p swiftdl-app live_torrent -- --ignored --nocapture`
#[cfg(test)]
mod live {
    use super::*;

    #[test]
    #[ignore]
    fn live_torrent() {
        tauri::async_runtime::block_on(async {
            let client = swiftdl_engine::build_client().unwrap();
            let url = std::env::var("SWIFTDL_TORRENT").unwrap_or("https://releases.ubuntu.com/26.04.1/ubuntu-26.04.1-desktop-amd64.iso.torrent".into());
            let url = url.as_str();
            let info = probe(&client, url, &HeaderMap::new()).await.unwrap();
            println!("{} · {} file(s) · {} bytes", info.name, info.files.len(), info.size);
            let progress = Arc::new(Progress::default());
            let note = crate::media::Note::default();
            let cancel = CancellationToken::new();
            let dir = std::env::temp_dir().join("swiftdl-torrent-test");
            let job = Job { url: url.into(), headers: HeaderMap::new(), dir: dir.clone(), files: vec![], prio: vec![], seed: Seed::Stop };
            let (p, n, c) = (progress.clone(), note.clone(), cancel.clone());
            let watch = tauri::async_runtime::spawn(async move {
                for s in 0..30 {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    if s % 5 == 4 {
                        println!("{s:>2}s {:>6.1} MB of {:.0} MB, {} peers, {:?}", p.downloaded.load(Ordering::Relaxed) as f64 / 1e6,
                            p.total.load(Ordering::Relaxed) as f64 / 1e6, p.connections.load(Ordering::Relaxed), n.lock().unwrap());
                    }
                }
                c.cancel();
            });
            let outcome = run(&client, job, progress.clone(), note, cancel, Arc::new(SpeedLimiter::new(0))).await.unwrap();
            watch.await.unwrap();
            println!("outcome: {:?}, kept {} MB", matches!(outcome, Outcome::Paused), progress.downloaded.load(Ordering::Relaxed) / 1_000_000);
            assert!(progress.downloaded.load(Ordering::Relaxed) > 0, "nothing downloaded");
            let _ = std::fs::remove_dir_all(dir);
        });
    }
}
