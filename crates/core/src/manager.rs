//! The download list: queueing, persistence, live progress, and the bridge
//! between the engine and the UI. All state sits behind one mutex that is
//! never held across an `.await`.

use crate::datafiles;
use crate::power::{Action, Countdown, Step};
use crate::settings::Settings;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use swiftdl_engine::header::{HeaderMap, HeaderName, HeaderValue};
use swiftdl_engine::{CancellationToken, Client, Outcome, Progress, Request, SpeedLimiter};
use crate::host::Host;

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Queued,
    Downloading,
    Paused,
    Completed,
    Error,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: u64,
    pub url: String,
    pub filename: String,
    pub path: PathBuf,
    pub size: Option<u64>,
    pub downloaded: u64,
    pub status: Status,
    pub error: Option<String>,
    pub category: String,
    /// Empty is the default queue.
    #[serde(default)]
    pub queue: String,
    pub added_at: u64,
    pub completed_at: Option<u64>,
    pub resumable: bool,
    /// Cookie/Referer/User-Agent captured by the browser extension. Kept so
    /// resuming still works on sites that need a login; cleared on completion.
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    /// Missing byte ranges, for the connection map. Empty when complete or
    /// when the server can't do ranges.
    #[serde(default)]
    pub remaining: Vec<(u64, u64)>,
    /// Live `(start, pos, end)` per connection segment, for the download
    /// window's connection view.
    #[serde(default, skip_deserializing)]
    pub segments: Vec<(u64, u64, u64)>,
    /// Bytes per second, smoothed. Live only, not meaningful on disk.
    #[serde(default, skip_deserializing)]
    pub speed: f64,
    #[serde(default, skip_deserializing)]
    pub connections: usize,
    /// yt-dlp format for downloads from video sites (and similar sites),
    /// which go through yt-dlp instead of the engine.
    #[serde(default)]
    pub format: Option<String>,
    /// Subtitles to fetch with a video: "file:en,fr" (saved beside it) or
    /// "embed:en" (inside it).
    #[serde(default)]
    pub subtitles: Option<String>,
    /// For a torrent or magnet link: the files chosen (empty = all). Its
    /// presence marks the download as a torrent.
    #[serde(default)]
    pub torrent_files: Option<Vec<usize>>,
    /// Priority of each file, by index (higher downloads first; empty = all
    /// equal). Files in a lower group start when the higher ones finish.
    #[serde(default)]
    pub torrent_prio: Vec<i8>,
    /// The files a torrent has written, for "delete from disk".
    #[serde(default)]
    pub torrent_saved: Vec<PathBuf>,
    /// Each torrent file's progress. Live only.
    #[serde(skip)]
    pub torrent_progress: Vec<crate::torrent::FileProgress>,
    /// A torrent's files and trackers, once it has run.
    #[serde(default)]
    pub torrent_meta: Option<crate::torrent::Meta>,
    /// Its peers and how many it has heard of. Live only.
    #[serde(skip)]
    pub torrent_peers: Vec<crate::torrent::Peer>,
    #[serde(skip)]
    pub torrent_seen: usize,
    /// Live status text, such as "Merging video and audio".
    #[serde(default, skip_deserializing)]
    pub note: Option<String>,
    /// SHA-256 the user gave to check the finished file against.
    #[serde(default)]
    pub checksum: Option<String>,
    /// Other addresses of the same file (from a Metalink).
    #[serde(default)]
    pub mirrors: Vec<String>,
    /// The finished file matched `checksum`.
    #[serde(default)]
    pub verified: bool,
    /// This download's own speed limit in KB/s; 0 for none.
    #[serde(default)]
    pub limit_kib: u64,
    #[serde(default)]
    pub when_done: WhenDone,
}

/// What to do when this one download finishes (its window's "When done" tab).
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WhenDone {
    /// Close its window instead of showing "Download complete".
    pub quiet: bool,
    pub open_file: bool,
    pub open_folder: bool,
    /// Unpack an archive; `None` follows Settings.
    pub unpack: Option<bool>,
    /// Then, once nothing else is downloading: "close", "sleep" or
    /// "shutdown"; empty or "nothing" leaves it to Settings.
    pub then: String,
}

fn site_of(url: &str) -> String {
    url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_lowercase)).unwrap_or_default()
}

/// The action to run now that a download has stopped. A download's own wish
/// waits until nothing else is running or queued, and is dropped unless the
/// last one to stop finished: a pause or failure must not shut the PC down.
fn after_all(completed: bool, idle: bool, own: &mut Option<String>, setting: &mut String) -> Option<String> {
    if !idle {
        return None;
    }
    let own = own.take();
    if !completed {
        return None;
    }
    own.or_else(|| (setting != "nothing").then(|| std::mem::replace(setting, "nothing".into())))
}

/// A download sent by the browser extension, waiting for the user to
/// confirm it in the Add dialog.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Incoming {
    pub url: String,
    #[serde(default)]
    pub filename: Option<String>,
    #[serde(default)]
    pub referrer: Option<String>,
    #[serde(default)]
    pub cookies: Option<String>,
    #[serde(default)]
    pub user_agent: Option<String>,
    /// "POST" when the page started the download with a form POST.
    #[serde(default)]
    pub method: Option<String>,
    /// The POST body, base64.
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub content_type: Option<String>,
    /// A video's qualities, read by the extension from the page itself, so
    /// the New download window can show them without asking yt-dlp.
    #[serde(default)]
    pub qualities: Option<Vec<crate::media::Quality>>,
    /// Which of `qualities` the user clicked.
    #[serde(default)]
    pub pick: Option<usize>,
}

/// Pseudo-headers that carry a POST download's method and body along with
/// its real headers (UI, saved list, resume). Never sent to the server.
pub const POST_METHOD: &str = "X-SwiftDL-Method";
pub const POST_BODY: &str = "X-SwiftDL-Body";

/// The base64 POST body among `headers`, decoded.
pub fn post_body(headers: &[(String, String)]) -> Option<Vec<u8>> {
    use base64::Engine;
    let (_, b) = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(POST_BODY))?;
    base64::engine::general_purpose::STANDARD.decode(b).ok()
}

impl Incoming {
    /// A usable file name sent by the extension (e.g. a video page's title),
    /// if it has an extension; otherwise the server's name is better.
    pub fn suggested_name(&self) -> Option<String> {
        let name: String = self.filename.as_deref()?.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '_' } else { c }).collect();
        let name = name.trim().trim_end_matches('.').to_string();
        Path::new(&name).extension().is_some().then_some(name)
    }

    pub fn headers(&self) -> Vec<(String, String)> {
        let mut h = vec![];
        if let Some(c) = self.cookies.as_ref().filter(|c| !c.is_empty()) {
            h.push(("Cookie".into(), c.clone()));
        }
        if let Some(r) = self.referrer.as_ref().filter(|r| !r.is_empty()) {
            h.push(("Referer".into(), r.clone()));
        }
        if let Some(u) = self.user_agent.as_ref().filter(|u| !u.is_empty()) {
            h.push(("User-Agent".into(), u.clone()));
        }
        if let (Some(b), true) = (self.body.as_ref().filter(|b| !b.is_empty()), self.method.as_deref() == Some("POST")) {
            h.push((POST_METHOD.into(), "POST".into()));
            h.push((POST_BODY.into(), b.clone()));
            if let Some(c) = self.content_type.as_ref().filter(|c| !c.is_empty()) {
                h.push(("Content-Type".into(), c.clone()));
            }
        }
        h
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddRequest {
    pub url: String,
    pub filename: String,
    pub dir: PathBuf,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    /// False adds it paused ("Download later").
    pub start: bool,
    /// Label of the window this was added from (the "New download"
    /// window), which then becomes the download's progress window.
    #[serde(default)]
    pub window: Option<String>,
    /// yt-dlp format, for a video-site download (see `Item::format`).
    #[serde(default)]
    pub format: Option<String>,
    /// See `Item::subtitles`.
    #[serde(default)]
    pub subtitles: Option<String>,
    /// Expected size, when known up front (video qualities).
    #[serde(default)]
    pub size: Option<u64>,
    /// SHA-256 to check the finished file against.
    #[serde(default)]
    pub checksum: Option<String>,
    /// Other addresses of the same file.
    #[serde(default)]
    pub mirrors: Vec<String>,
    /// A torrent: the files to download (see `Item::torrent_files`).
    #[serde(default)]
    pub torrent_files: Option<Vec<usize>>,
    /// See `Item::torrent_prio`.
    #[serde(default)]
    pub torrent_prio: Vec<i8>,
}

struct Running {
    limiter: Arc<SpeedLimiter>,
    path: PathBuf,
    cancel: CancellationToken,
    progress: Arc<Progress>,
    last: (u64, Instant),
    speed: f64,
    note: crate::media::Note,
    /// A torrent's files, as it learns them.
    report: crate::torrent::Reports,
    /// Removed with "delete from disk": the files go when it has stopped.
    erase: bool,
}

/// How long to wait before each automatic retry, in seconds.
const RETRY_DELAYS: [u64; 5] = [5, 15, 30, 60, 120];

/// A download that failed and is being tried again.
struct Retry {
    attempts: usize,
    /// Bytes saved when it last failed.
    downloaded: u64,
    due: Instant,
}

impl Retry {
    fn waiting(&self) -> bool {
        self.due > Instant::now()
    }
}

/// Whether a failed download is worth trying again: the attempt's number and
/// the seconds to wait. The count starts over once an attempt has saved more.
/// Failures that need the user (the file or disk here, or a file that is gone)
/// are left as they are.
fn next_retry(before: Option<&Retry>, downloaded: u64, msg: &str) -> Option<(usize, u64)> {
    const HOPELESS: [&str; 11] = [
        "already exists", "no longer matches", "no longer allows resuming", "Saved progress could not be read",
        "SHA-256", "not enough disk space", "os error 112", "returned 404", "got 404", "returned 410", "got 410",
    ];
    if HOPELESS.iter().any(|h| msg.contains(h)) {
        return None;
    }
    let done = before.filter(|r| downloaded <= r.downloaded).map_or(0, |r| r.attempts);
    RETRY_DELAYS.get(done).map(|secs| (done + 1, *secs))
}

struct Inner {
    items: Vec<Item>,
    settings: Settings,
    running: HashMap<u64, Running>,
    pending: Vec<Incoming>,
    /// Downloads caught from the browser, waiting in a "New download" window.
    confirms: HashMap<u64, Incoming>,
    next_confirm: u64,
    /// Download id -> label of the window showing its progress.
    windows: HashMap<u64, String>,
    /// Plain-file downloads asked to ignore saved progress on their next start.
    restart: std::collections::HashSet<u64>,
    retries: HashMap<u64, Retry>,
    /// A finished download's "then" action, waiting for the others.
    then: Option<String>,
    next_id: u64,
    dirty: bool,
}

pub struct DownloadManager {
    host: Arc<dyn Host>,
    client: Client,
    limiter: Arc<SpeedLimiter>,
    /// The tray's "Ignore speed limit" is on.
    limit_off: std::sync::atomic::AtomicBool,
    data_dir: PathBuf,
    inner: Mutex<Inner>,
    /// Sleep or shutdown about to happen.
    countdown: Mutex<Option<Countdown>>,
}

impl DownloadManager {
    pub fn new(host: Arc<dyn Host>, data_dir: PathBuf, default_download_dir: PathBuf) -> Result<Arc<Self>> {
        std::fs::create_dir_all(&data_dir)?;
        if let Err(e) = datafiles::backup_before(&data_dir, &crate::updater::current_tag()) {
            crate::applog::error(format!("settings and downloads not backed up: {e:#}"));
        }
        let mut settings: Settings = datafiles::load(&data_dir.join("settings.json"))?;
        settings.tidy();
        settings.forget_power_action();
        if settings.download_dir.as_os_str().is_empty() {
            settings.download_dir = default_download_dir;
        }
        let mut items: Vec<Item> = datafiles::load(&data_dir.join("downloads.json"))?;
        tidy_loaded_items(&mut items, &settings.queues);
        for item in &mut items {
            if item.status != Status::Completed && item.remaining.is_empty() {
                item.remaining = swiftdl_engine::saved_remaining(&item.path).unwrap_or_default();
            }
        }
        let next_id = items.iter().map(|i| i.id).max().unwrap_or(0) + 1;
        Ok(Arc::new(Self {
            host,
            client: {
                crate::media::set_proxy(&settings.proxy);
                crate::media::set_bind(&settings.bind_address);
                swiftdl_engine::build_client_opts(&settings.proxy, &settings.bind_address)?
            },
            limit_off: std::sync::atomic::AtomicBool::new(false),
            limiter: Arc::new(SpeedLimiter::new(settings.speed_limit_kib * 1024)),
            data_dir,
            countdown: Mutex::new(None),
            inner: Mutex::new(Inner {
                items,
                settings,
                running: HashMap::new(),
                pending: vec![],
                confirms: HashMap::new(),
                next_confirm: 1,
                windows: HashMap::new(),
                restart: std::collections::HashSet::new(),
                retries: HashMap::new(),
                then: None,
                next_id,
                dirty: false,
            }),
        }))
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    /// What the app around this manager does for it.
    pub fn host(&self) -> &dyn Host {
        &*self.host
    }

    pub fn settings(&self) -> Settings {
        self.inner.lock().unwrap().settings.clone()
    }

    pub fn snapshot(&self) -> Vec<Item> {
        self.inner.lock().unwrap().items.clone()
    }

    /// Where a file of this category goes by default.
    pub fn default_dir(&self, category: &str) -> PathBuf {
        self.settings().category_dir(category)
    }

    /// The category of a file name, by the extensions set in Settings.
    pub fn category(&self, filename: &str) -> String {
        self.settings().category_of(filename)
    }

    pub fn add(self: &Arc<Self>, req: AddRequest) -> u64 {
        let filename = req.filename.trim().to_string();
        // A torrent names itself, and that name becomes a folder.
        let filename = if req.torrent_files.is_some() { crate::torrent::safe_name(&filename) } else { filename };
        let path = swiftdl_engine::resolve_dest(&req.dir, &filename);
        // Before taking the lock: `category` takes it too (#32).
        let category = self.category(&filename);
        let id = {
            let mut g = self.inner.lock().unwrap();
            let id = g.next_id;
            g.next_id += 1;
            let limit_kib = g.settings.site_limits.get(&site_of(&req.url)).copied().unwrap_or(0);
            g.items.push(Item {
                id,
                limit_kib,
                when_done: WhenDone::default(),
                url: req.url,
                filename: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(filename.clone()),
                category: if req.torrent_files.is_some() { "Torrents".into() } else { category.clone() },
                queue: String::new(),
                path,
                size: req.size,
                downloaded: 0,
                status: if req.start { Status::Queued } else { Status::Paused },
                error: None,
                added_at: now_ms(),
                completed_at: None,
                resumable: true,
                headers: req.headers,
                remaining: vec![],
                segments: vec![],
                speed: 0.0,
                connections: 0,
                format: req.format,
                subtitles: req.subtitles,
                torrent_files: req.torrent_files,
                torrent_prio: req.torrent_prio,
                torrent_saved: vec![],
                torrent_progress: vec![],
                torrent_meta: None,
                torrent_peers: vec![],
                torrent_seen: 0,
                note: None,
                checksum: req.checksum,
                mirrors: req.mirrors,
                verified: false,
            });
            if let Some(label) = req.window {
                g.windows.insert(id, label);
            }
            id
        };
        self.changed();
        self.schedule();
        id
    }

    pub fn pause(self: &Arc<Self>, ids: &[u64]) {
        {
            let mut g = self.inner.lock().unwrap();
            for id in ids {
                if let Some(r) = g.running.get(id) {
                    r.cancel.cancel(); // the task marks it paused when it stops
                } else if let Some(item) = g.items.iter_mut().find(|i| i.id == *id && i.status == Status::Queued) {
                    item.status = Status::Paused;
                    item.note = None;
                    g.retries.remove(id);
                }
            }
        }
        self.changed();
    }

    pub fn resume(self: &Arc<Self>, ids: &[u64]) {
        {
            let mut g = self.inner.lock().unwrap();
            let Inner { items, retries, .. } = &mut *g;
            for item in items.iter_mut().filter(|i| ids.contains(&i.id)) {
                // Also "retry now" for one waiting to be tried again.
                if matches!(item.status, Status::Paused | Status::Error) || (item.status == Status::Queued && retries.contains_key(&item.id)) {
                    item.status = Status::Queued;
                    item.error = None;
                    item.note = None;
                    retries.remove(&item.id);
                }
            }
        }
        self.changed();
        self.schedule();
    }

    /// Re-queues stopped downloads to start from byte 0 (discarding mismatched
    /// or non-resumable saved progress).
    pub fn restart(self: &Arc<Self>, ids: &[u64]) {
        {
            let mut g = self.inner.lock().unwrap();
            let marked = mark_restart(&mut g.items, ids);
            for id in &marked {
                g.retries.remove(id);
            }
            g.restart.extend(marked);
        }
        self.changed();
        self.schedule();
    }

    pub fn remove(self: &Arc<Self>, ids: &[u64], delete_files: bool) {
        let (removed, shared): (Vec<Item>, Vec<PathBuf>) = {
            let mut g = self.inner.lock().unwrap();
            for id in ids {
                g.retries.remove(id);
                if let Some(r) = g.running.get_mut(id) {
                    r.erase = delete_files;
                    r.cancel.cancel();
                }
            }
            let (gone, keep): (Vec<Item>, Vec<Item>) = std::mem::take(&mut g.items).into_iter().partition(|i| ids.contains(&i.id));
            g.items = keep;
            let shared = g.items.iter().flat_map(|i| i.torrent_saved.iter().cloned()).collect();
            (gone, shared)
        };
        for item in &removed {
            // Running ones clean up their own temp files when their task ends.
            if item.status != Status::Downloading {
                remove_temp_files(&item.path);
            }
            if !delete_files {
                // Off the list, so no longer shared; its files stay.
                if !item.torrent_saved.is_empty()
                    && let Some(id) = crate::torrent::take_sharing(&item.path)
                {
                    crate::rt::spawn(crate::torrent::stop_sharing(id));
                }
                continue;
            }
            // A torrent's files are its data, finished or not. One that is
            // running is erased when it has let go of them.
            if !item.torrent_saved.is_empty() {
                if item.status != Status::Downloading {
                    let files = item.torrent_saved.iter().filter(|f| !shared.contains(f)).cloned().collect();
                    erase_torrent(item.path.clone(), files);
                }
            } else if item.status == Status::Completed {
                let _ = std::fs::remove_file(&item.path);
            }
        }
        self.changed();
    }

    /// The download window's "Speed limit" and "When done" tabs.
    pub fn set_options(self: &Arc<Self>, id: u64, limit_kib: u64, when_done: WhenDone, remember: bool) -> Result<(), String> {
        // Keeps the arithmetic in range; far above any real connection.
        let limit_kib = limit_kib.min(10_000_000);
        {
            let mut g = self.inner.lock().unwrap();
            let item = g.items.iter_mut().find(|i| i.id == id).ok_or("Download not found.")?;
            item.limit_kib = limit_kib;
            item.when_done = when_done;
            let site = site_of(&item.url);
            if let Some(r) = g.running.get(&id) {
                r.limiter.set_rate(limit_kib * 1024);
            }
            if remember && limit_kib > 0 && !site.is_empty() {
                g.settings.site_limits.insert(site, limit_kib);
            } else {
                g.settings.site_limits.remove(&site);
            }
        }
        self.changed();
        self.save();
        Ok(())
    }

    pub fn set_settings(self: &Arc<Self>, mut settings: Settings) {
        settings.tidy();
        // Set from download windows only; the Settings form doesn't carry them.
        settings.site_limits = self.settings().site_limits;
        if settings.torrent_links != self.settings().torrent_links
            && let Err(e) = crate::torrent::set_handlers(settings.torrent_links) {
                crate::applog::error(format!("could not change magnet and .torrent handlers: {e:#}"));
            }
        crate::media::set_proxy(&settings.proxy);
        crate::media::set_bind(&settings.bind_address);
        self.apply_limit(settings.speed_limit_kib);
        if let Err(e) = crate::browser::offer_extension(settings.offer_extension) {
            crate::applog::error(format!("could not update browser extension offer: {e:#}"));
        }
        crate::applog::set_verbose(settings.debug_log);
        if settings.start_with_system != self.settings().start_with_system
            && let Err(e) = crate::autostart::set(settings.start_with_system) {
                crate::applog::error(format!("could not change start with system: {e:#}"));
            }
        // Open windows (download windows) follow the theme at once.
        self.host.settings_changed(&settings);
        {
            let mut g = self.inner.lock().unwrap();
            clear_removed_queues(&mut g.items, &settings.queues);
            g.settings = settings;
        }
        self.changed();
        self.save();
        self.schedule();
    }

    /// Saves the skipped update version without emitting "settings": that
    /// event re-opens Settings in the UI and would discard unsaved form
    /// edits while the user is in the dialog. The caller updates its local
    /// settings state from the command path instead.
    pub fn set_skipped_update_version(self: &Arc<Self>, version: String) {
        {
            let mut g = self.inner.lock().unwrap();
            if g.settings.skipped_update_version == version {
                return;
            }
            g.settings.skipped_update_version = version;
        }
        self.changed();
        self.save();
    }

    fn apply_limit(&self, kib: u64) {
        let off = self.limit_off.load(Ordering::Relaxed);
        self.limiter.set_rate(if off { 0 } else { kib * 1024 });
    }

    /// The tray's "Ignore speed limit": flips it, and returns whether it is on.
    pub fn toggle_limit(&self) -> bool {
        let off = !self.limit_off.fetch_xor(true, Ordering::Relaxed);
        let kib = self.inner.lock().unwrap().settings.speed_limit_kib;
        self.apply_limit(kib);
        off
    }

    /// A Metalink link: fetches the list, then downloads the file from all its
    /// mirrors, checking the checksum it lists. Returns the file's name and
    /// how many addresses it has.
    pub async fn add_metalink(self: &Arc<Self>, url: &str) -> Result<(String, usize), String> {
        let text = self.client.get(url).send().await.map_err(|e| e.to_string())?.error_for_status().map_err(|e| e.to_string())?.text().await.map_err(|e| e.to_string())?;
        let m = crate::metalink::parse(&text).map_err(|e| format!("{e:#}"))?;
        let dir = self.default_dir(&self.category(&m.name));
        let n = m.urls.len();
        self.add(AddRequest {
            url: m.urls[0].clone(),
            filename: m.name.clone(),
            dir,
            headers: vec![],
            start: true,
            window: None,
            format: None,
            subtitles: None,
            torrent_prio: vec![],
            size: m.size,
            torrent_files: None,
            checksum: m.sha256,
            mirrors: m.urls[1..].to_vec(),
        });
        Ok((m.name, n))
    }

    /// Moves a waiting download to the front of the queue.
    pub fn download_next(&self, id: u64) -> bool {
        let moved = move_to_front_queued(&mut self.inner.lock().unwrap().items, id);
        if moved {
            self.changed();
            self.save();
        }
        moved
    }

    /// Move a stopped or queued item to a configured queue.
    /// Which files of an unfinished torrent to download and in what order (see
    /// `Item::torrent_files`; at least one file must be chosen). A running one
    /// follows within a second.
    pub fn set_torrent_choice(self: &Arc<Self>, id: u64, files: Vec<usize>, prio: Vec<i8>) -> Result<(), String> {
        {
            let mut g = self.inner.lock().unwrap();
            let Inner { items, running, .. } = &mut *g;
            let item = items.iter_mut().find(|i| i.id == id).ok_or("No such download")?;
            if item.torrent_files.is_none() || item.status == Status::Completed {
                return Err("Its files can't be changed any more".into());
            }
            if let Some(meta) = &item.torrent_meta {
                let size = meta.files.iter().enumerate().filter(|(i, _)| files.is_empty() || files.contains(i)).map(|(_, f)| f.size).sum();
                item.size = Some(size);
            }
            item.torrent_files = Some(files.clone());
            item.torrent_prio.clone_from(&prio);
            if let Some(r) = running.get(&id) {
                r.report.lock().unwrap().choice = Some((files, prio));
            }
        }
        self.changed();
        self.save();
        Ok(())
    }

    pub fn set_queue(self: &Arc<Self>, id: u64, queue: String) -> Result<(), String> {
        let queue = queue.trim().to_string();
        {
            let mut g = self.inner.lock().unwrap();
            if !queue.is_empty() && !g.settings.queues.contains_key(&queue) {
                return Err("That queue no longer exists.".into());
            }
            let item = g.items.iter_mut().find(|item| item.id == id).ok_or("Download not found.")?;
            if item.status == Status::Downloading || item.status == Status::Completed {
                return Err("Pause the download before changing its queue.".into());
            }
            item.queue = queue;
        }
        self.changed();
        self.save();
        self.schedule();
        Ok(())
    }

    /// The chosen debrid service and its token.
    pub fn debrid(&self) -> (String, String) {
        let g = self.inner.lock().unwrap();
        (g.settings.debrid_provider.clone(), g.settings.debrid_token.clone())
    }

    pub fn download_of(&self, label: &str) -> Option<u64> {
        download_in(&self.inner.lock().unwrap().windows, label)
    }

    pub fn window_label(&self, id: u64) -> String {
        self.inner.lock().unwrap().windows.get(&id).cloned().unwrap_or_else(|| format!("dl-{id}"))
    }

    pub fn item(&self, id: u64) -> Option<Item> {
        self.inner.lock().unwrap().items.iter().find(|i| i.id == id).cloned()
    }

    /// Returns ids (from given list) whose completed file still exists on disk.
    pub fn files_exists(&self, ids: &[u64]) -> Vec<u64> {
        if ids.is_empty() {
            return Vec::new();
        }
        let id_set: std::collections::HashSet<u64> = ids.iter().copied().collect();
        let to_check: Vec<(u64, std::path::PathBuf)> = {
            let g = self.inner.lock().unwrap();
            g.items
                .iter()
                .filter(|it| it.status == Status::Completed && id_set.contains(&it.id))
                .map(|it| (it.id, it.path.clone()))
                .collect()
        };
        to_check
            .into_iter()
            .filter_map(|(id, path)| if path.exists() { Some(id) } else { None })
            .collect()
    }

    /// A download arrived from the browser extension. Like IDM, it gets its
    /// own small "New download" window rather than the main window.
    /// Starts looking a YouTube video up, so its download starts at once.
    pub fn prepare(self: &Arc<Self>, inc: &Incoming) {
        let (client, url, headers) = (self.client.clone(), inc.url.clone(), inc.headers());
        crate::rt::spawn(async move { crate::media::prepare(&client, &url, headers).await });
    }

    pub fn incoming(self: &Arc<Self>, inc: Incoming) {
        self.prepare(&inc);
        // A new address for a paused or failed download (its link expired and
        // was clicked again on the page): that download continues instead.
        if !crate::media::is_media_url(&inc.url) && !crate::torrent::is_torrent(&inc.url, inc.filename.as_deref()) && self.has_stopped_files() {
            let this = self.clone();
            crate::rt::spawn(async move {
                if !this.continue_with(&inc).await {
                    this.incoming_as_new(inc);
                }
            });
            return;
        }
        self.incoming_as_new(inc);
    }

    fn incoming_as_new(self: &Arc<Self>, inc: Incoming) {
        // Video sites always ask: there's a quality to choose.
        if self.settings().ask_before_download || crate::media::is_media_url(&inc.url) || crate::torrent::is_torrent(&inc.url, inc.filename.as_deref()) {
            self.new_download_window(inc);
            return;
        }
        self.add_quiet(inc);
    }

    /// A link from an AI assistant (MCP) or a script: started straight away,
    /// with no window. Videos download at `quality` ("high" = up to 1080p,
    /// "best" or "audio"); files get their real name from the server first,
    /// and a fresh link for a stopped download continues it.
    pub fn add_unattended(self: &Arc<Self>, url: &str, quality: Option<&str>) -> Result<(), String> {
        let url = url.trim();
        if !(url.starts_with("http://") || url.starts_with("https://") || url.starts_with("ftp://") || url.starts_with("magnet:")) {
            return Err("Only http, https, ftp and magnet links".into());
        }
        let inc = Incoming { url: url.to_string(), filename: None, referrer: None, cookies: None, user_agent: None, qualities: None, pick: None, method: None, body: None, content_type: None };
        let quality = match quality.unwrap_or("high") {
            q @ ("high" | "best" | "audio") => q.to_string(),
            other => return Err(format!("Unknown quality \"{other}\": use high, best or audio")),
        };
        if crate::torrent::is_torrent(url, None) {
            // A torrent's files are chosen in its window.
            self.new_download_window(inc);
        } else if crate::media::is_media_url(url) {
            self.prepare(&inc);
            self.add_video_quietly(inc, quality);
        } else {
            self.add_quiet(inc);
        }
        Ok(())
    }

    /// Links pasted in bulk (a list, or a pattern like `file[01-50].zip`):
    /// each is probed for its name and started, without a window per file.
    pub fn add_links(self: &Arc<Self>, text: &str) -> usize {
        let links = crate::batch::expand_links(text);
        for url in &links {
            let inc = Incoming { url: url.clone(), filename: None, referrer: None, cookies: None, user_agent: None, qualities: None, pick: None, method: None, body: None, content_type: None };
            if crate::media::is_media_url(url) || crate::torrent::is_torrent(url, None) {
                self.new_download_window(inc);
            } else {
                self.add_quiet(inc);
            }
        }
        links.len()
    }

    /// Probes for the real file name, then starts the download right away.
    fn add_quiet(self: &Arc<Self>, inc: Incoming) {
        let this = self.clone();
        crate::rt::spawn(async move {
            if this.has_stopped_files() && this.continue_with(&inc).await {
                return;
            }
            let headers = inc.headers();
            // A POST download can't be probed (that would be a second request).
            let probed = if post_body(&headers).is_some() {
                None
            // The engine only speaks http(s); an ftp:// address names its file itself.
            } else if crate::ftp::is_ftp(&inc.url) {
                crate::ftp::file_name(&inc.url)
            } else {
                swiftdl_engine::probe(&this.client, &inc.url, &to_header_map(&headers)).await.ok().map(|r| r.filename)
            };
            let filename = inc.suggested_name().or(probed).unwrap_or_else(|| "download.bin".into());
            let dir = this.default_dir(&this.category(&filename));
            this.add(AddRequest { url: inc.url, filename, dir, headers, start: true, window: None, format: None, subtitles: None, size: None, torrent_files: None, torrent_prio: vec![], checksum: None, mirrors: vec![] });
        });
    }

    /// Opens a "New download" window for `inc`.
    /// The videos picked from a playlist, each as its own download in the chosen
    /// shape ("high", "best" or "audio"). Returns how many were added.
    pub fn add_playlist(self: &Arc<Self>, entries: &[(String, String)], mode: &str) -> usize {
        let (format, ext, category) = crate::media::playlist_format(mode);
        for (url, title) in entries {
            self.add(AddRequest {
                url: url.clone(),
                filename: format!("{}.{ext}", clean_name(title)),
                dir: self.default_dir(category),
                headers: vec![],
                start: true,
                window: None,
                format: Some(format.to_string()),
                subtitles: None,
                torrent_prio: vec![],
                size: None,
                torrent_files: None,
                checksum: None,
                mirrors: vec![],
            });
        }
        entries.len()
    }

    /// A video link: opens the New download window to choose a quality, unless
    /// Settings says to start straight away with a default.
    pub fn new_download_window(self: &Arc<Self>, inc: Incoming) {
        let mode = self.settings().video_default;
        if mode != "ask" && crate::media::is_media_url(&inc.url) && !crate::torrent::is_torrent(&inc.url, inc.filename.as_deref()) {
            self.add_video_quietly(inc, mode);
            return;
        }
        self.open_confirm_window(inc);
    }

    /// Looks up the video's qualities (the extension may have sent them), picks
    /// one by the default, and starts. If anything goes wrong, the window opens
    /// so the person can see why and choose.
    fn add_video_quietly(self: &Arc<Self>, inc: Incoming, mode: String) {
        let this = self.clone();
        crate::rt::spawn(async move {
            let found: Result<(String, Vec<crate::media::Quality>), String> = match inc.qualities.clone().filter(|q| !q.is_empty()) {
                Some(q) => Ok((inc.filename.clone().unwrap_or_default(), q)),
                None => crate::media::probe(&this.client, &inc.url, inc.headers()).await.map(|i| (i.title, i.qualities)).map_err(|e| format!("{e:#}")),
            };
            let picked = found.ok().and_then(|(title, qs)| {
                // A quality chosen on the page beats the default.
                let at = inc.pick.filter(|&n| n < qs.len()).or_else(|| pick_quality(&qs, &mode))?;
                Some((title, qs[at].clone()))
            });
            let Some((title, q)) = picked else {
                this.open_confirm_window(inc);
                return;
            };
            let name = format!("{}.{}", clean_name(if title.trim().is_empty() { "video" } else { &title }), q.ext);
            let category = if matches!(q.ext.as_str(), "m4a" | "mp3" | "opus" | "ogg" | "webm" | "aac" | "flac") && q.label == "Audio only" { "Music" } else { "Video" };
            let dir = this.default_dir(category);
            this.add(AddRequest {
                url: inc.url.clone(),
                filename: name,
                dir,
                headers: inc.headers(),
                start: true,
                window: None,
                format: Some(q.format),
                subtitles: None,
                torrent_prio: vec![],
                size: q.size,
                torrent_files: None,
                checksum: None,
                mirrors: vec![],
            });
        });
    }

    fn open_confirm_window(&self, inc: Incoming) {
        let token = {
            let mut g = self.inner.lock().unwrap();
            let token = g.next_confirm;
            g.next_confirm += 1;
            g.confirms.insert(token, inc);
            token
        };
        if let Err(e) = self.host.open_window(&format!("new-{token}"), &format!("confirm={token}"), "New download") {
            crate::applog::error(format!("could not open the New download window: {e:#}"));
        }
    }

    pub fn take_pending(&self) -> Vec<Incoming> {
        std::mem::take(&mut self.inner.lock().unwrap().pending)
    }

    /// What a "New download" window was opened for.
    pub fn confirm_info(&self, token: u64) -> Option<Incoming> {
        self.inner.lock().unwrap().confirms.get(&token).cloned()
    }

    pub fn forget_confirm(&self, token: u64) {
        self.inner.lock().unwrap().confirms.remove(&token);
    }

    /// Decides whether auto-opening a per-download progress window is helpful.
    /// Avoids spamming popups when a batch starts together, while a queue is
    /// draining, or when a progress window is already open.
    fn should_open_progress_window(starting: usize, queued: usize, open_windows: usize) -> bool {
        starting == 1 && queued == 0 && open_windows == 0
    }

    /// Opens (or keeps) the progress window for a single newly started
    /// download, unless the user turned that off or a batch/queue is running.
    fn open_progress_windows(&self, ids: &[u64]) {
        let to_open: Vec<(u64, String)> = {
            let mut g = self.inner.lock().unwrap();
            if !g.settings.show_progress_window {
                return;
            }
            let queued = g.items.iter().filter(|i| i.status == Status::Queued).count();
            let open_windows = g
                .windows
                .values()
                .filter(|label| self.host.window_visible(label) == Some(true))
                .count();
            if !Self::should_open_progress_window(ids.len(), queued, open_windows) {
                return;
            }
            let missing: Vec<u64> = ids
                .iter()
                .copied()
                .filter(|id| g.windows.get(id).is_none_or(|label| self.host.window_visible(label).is_none()))
                .collect();
            missing
                .into_iter()
                .map(|id| {
                    g.windows.insert(id, format!("dl-{id}"));
                    let title = g.items.iter().find(|i| i.id == id).map(|i| i.filename.clone()).unwrap_or_default();
                    (id, title)
                })
                .collect()
        };
        for (id, title) in to_open {
            if let Err(e) = self.host.open_window(&format!("dl-{id}"), &format!("id={id}"), &title) {
                crate::applog::error(format!("could not open the download window: {e:#}"));
            }
        }
    }

    /// Starts queued downloads until `max_concurrent` are running.
    fn schedule(self: &Arc<Self>) {
        let to_start: Vec<(u64, Request, Kind, Arc<Progress>, crate::media::Note, CancellationToken, Arc<SpeedLimiter>, crate::torrent::Reports)> = {
            let mut g = self.inner.lock().unwrap();
            let Inner { items, running, settings, restart, retries, .. } = &mut *g;
            // A start time in the future holds the whole queue.
            let held = settings.start_at > now_ms() || !daily_window_open(&settings.daily_start, &settings.daily_end, chrono::Local::now().format("%H:%M").to_string().as_str());
            let free = if held { 0 } else { settings.max_concurrent.max(1).saturating_sub(running.len()) };
            let connections = settings.connections;
            let mut active: HashMap<String, usize> = HashMap::new();
            for item in items.iter().filter(|i| i.status == Status::Downloading) {
                *active.entry(item.queue.clone()).or_default() += 1;
            }
            items
                .iter_mut()
                .filter(|i| {
                    if i.status != Status::Queued || retries.get(&i.id).is_some_and(Retry::waiting) { return false; }
                    claim_queue_slot(&mut active, &settings.queues, settings.max_concurrent, &i.queue)
                })
                .take(free)
                .map(|item| {
                    let id = item.id;
                    item.status = Status::Downloading;
                    item.note = None;
                    let req = Request {
                        max_request: None,
                        url: item.url.clone(),
                        dest: item.path.clone(),
                        connections,
                        headers: to_header_map(&item.headers),
                        restart: restart.remove(&id),
                        post_body: post_body(&item.headers),
                        mirrors: item.mirrors.clone(),
                    };
                    let progress = Arc::new(Progress::default());
                    progress.downloaded.store(item.downloaded, Ordering::Relaxed);
                    progress.total.store(item.size.unwrap_or(0), Ordering::Relaxed);
                    let cancel = CancellationToken::new();
                    let note = crate::media::Note::default();
                    let report = crate::torrent::Reports::default();
                    // What it wrote before tells the torrent which files are its own.
                    report.lock().unwrap().saved.clone_from(&item.torrent_saved);
                    let limiter = Arc::new(SpeedLimiter::under(self.limiter.clone(), item.limit_kib * 1024));
                    running.insert(
                        id,
                        Running {
                            limiter: limiter.clone(),
                            path: item.path.clone(),
                            cancel: cancel.clone(),
                            progress: progress.clone(),
                            last: (item.downloaded, Instant::now()),
                            speed: 0.0,
                            note: note.clone(),
                            report: report.clone(),
                            erase: false,
                        },
                    );
                    let kind = match (&item.torrent_files, &item.format) {
                        _ if crate::ftp::is_ftp(&item.url) => Kind::Ftp,
                        (Some(files), _) => Kind::Torrent(files.clone(), item.torrent_prio.clone()),
                        (None, Some(format)) => Kind::Media(format.clone(), item.subtitles.clone()),
                        (None, None) => Kind::File,
                    };
                    (id, req, kind, progress, note, cancel, limiter, report)
                })
                .collect()
        };
        if to_start.is_empty() {
            return;
        }
        let fresh: Vec<u64> = {
            let g = self.inner.lock().unwrap();
            to_start.iter().map(|t| t.0).filter(|id| !g.retries.contains_key(id)).collect()
        };
        self.open_progress_windows(&fresh);
        for (id, req, kind, progress, note, cancel, limiter, report) in to_start {
            let this = self.clone();
            crate::rt::spawn(async move {
                let check_note = note.clone();
                let result = match kind {
                    // A stream picked in the extension: our own downloader.
                    Kind::Media(format, _) if crate::stream::parse_format(&format).is_some() => {
                        let (video, audio) = match crate::stream::parse_format(&format).unwrap_or_default() {
                            // Audio only: the sound track is the one to download.
                            (None, Some(a)) => (Some(a), None),
                            other => other,
                        };
                        let job = crate::stream::Job { video: video.unwrap_or_else(|| req.url.clone()), audio, dest: req.dest.clone(), headers: req.headers.clone() };
                        crate::stream::run(&this.client, job, progress, note, cancel, limiter).await
                    }
                    Kind::Media(format, subs) => {
                        let headers = req.headers.iter()
                            .filter_map(|(k, v)| Some((k.as_str().to_string(), v.to_str().ok()?.to_string())))
                            .collect();
                        let job = crate::media::Job { url: req.url.clone(), format, subs, dest: req.dest.clone(), headers, extras: this.settings().video_extras() };
                        crate::media::run(&this.client, job, progress, note, cancel, limiter).await
                    }
                    Kind::Torrent(files, prio) => {
                        let seed = crate::torrent::Seed::from_setting(&this.settings().seed_until);
                        let job = crate::torrent::Job { url: req.url.clone(), headers: req.headers.clone(), dest: req.dest.clone(), files, prio, seed, report };
                        crate::torrent::run(&this.client, job, progress, note, cancel, this.limiter.clone()).await
                    }
                    Kind::Ftp => crate::ftp::run(req.url.clone(), req.dest.clone(), progress, cancel).await,
                    Kind::File => {
                        // A file-hosting link goes through Real-Debrid, when set up.
                        let mut req = req;
                        let (service, token) = this.debrid();
                        match crate::debrid::resolve(&this.client, &service, &token, &req.url).await {
                            Ok(Some(direct)) => {
                                req.url = direct.url;
                                req.headers = Default::default();
                                swiftdl_engine::run(&this.client, &req, progress, cancel, limiter).await
                            }
                            Ok(None) => {
                                if req.mirrors.is_empty()
                                    && let Some(found) = crate::official::find(&this.client, &req.url).await
                                {
                                    // The list's checksum covers every mirror. One the
                                    // person entered themselves stays.
                                    if let Some(i) = this.inner.lock().unwrap().items.iter_mut().find(|i| i.id == id) {
                                        i.checksum = i.checksum.take().or(found.sha256);
                                    }
                                    req.mirrors = found.urls;
                                }
                                swiftdl_engine::run(&this.client, &req, progress, cancel, limiter).await
                            }
                            Err(e) => Err(e),
                        }
                    }
                };
                let result = this.verify(id, result, &check_note).await;
                this.finish(id, result);
            });
        }
        self.changed();
    }

    fn finish(self: &Arc<Self>, id: u64, result: Result<Outcome>) {
        let mut notify = None;
        let mut completed = false;
        let mut unpack: Option<PathBuf> = None;
        let mut wait: Option<u64> = None;
        let mut done: Option<(u64, WhenDone, Option<String>)> = None;
        {
            let mut g = self.inner.lock().unwrap();
            let running = g.running.remove(&id);
            let notify_enabled = g.settings.notify_on_complete;
            let extract_enabled = g.settings.extract_archives;
            let Inner { items, retries, windows: g_windows, .. } = &mut *g;
            match items.iter_mut().find(|i| i.id == id) {
                None => {
                    // Removed while running: drop what it left behind.
                    if let Some(r) = &running {
                        remove_temp_files(&r.path);
                        if r.erase {
                            let report = r.report.lock().unwrap();
                            let dest = report.path.clone().unwrap_or_else(|| r.path.clone());
                            erase_torrent(dest, not_shared(report.saved.clone(), items));
                        }
                    }
                }
                Some(item) => {
                    if let Some(r) = &running {
                        keep_report(item, &r.report);
                        item.torrent_peers.clear();
                        item.downloaded = r.progress.downloaded.load(Ordering::Relaxed);
                        let total = r.progress.total.load(Ordering::Relaxed);
                        if total > 0 {
                            item.size = Some(total);
                        }
                        item.resumable = r.progress.resumable.load(Ordering::Relaxed);
                        item.remaining = r.progress.remaining.lock().unwrap().clone();
                        item.segments = r.progress.segments.lock().unwrap().clone();
                    }
                    item.speed = 0.0;
                    item.connections = 0;
                    item.note = None;
                    let before = retries.remove(&id);
                    match result {
                        Ok(Outcome::Completed) => {
                            completed = true;
                            let label = g_windows.get(&id).cloned();
                            done = Some((id, item.when_done.clone(), label));
                            if item.when_done.unpack.unwrap_or(extract_enabled) && item.torrent_files.is_none() && crate::extract::is_archive(&item.filename) {
                                unpack = Some(item.path.clone());
                            }
                            item.status = Status::Completed;
                            item.completed_at = Some(now_ms());
                            item.size = item.size.or(Some(item.downloaded));
                            item.downloaded = item.size.unwrap_or(item.downloaded);
                            item.headers.clear();
                            item.remaining.clear();
                            if notify_enabled {
                                notify = Some(item.filename.clone());
                            }
                        }
                        Ok(Outcome::Paused) => item.status = Status::Paused,
                        Err(e) => {
                            crate::applog::info(format!("download failed: {} ({}): {e:#}", item.filename, item.url));
                            let msg = format!("{e:#}");
                            if let Some((attempts, secs)) = next_retry(before.as_ref(), item.downloaded, &msg) {
                                item.status = Status::Queued;
                                item.error = None;
                                item.note = Some(format!("Retrying in {secs} s ({attempts} of {}): {msg}", RETRY_DELAYS.len()));
                                retries.insert(id, Retry { attempts, downloaded: item.downloaded, due: Instant::now() + std::time::Duration::from_secs(secs) });
                                wait = Some(secs);
                            } else {
                                item.status = Status::Error;
                                let plain = item.format.is_none() && item.torrent_files.is_none();
                                item.error = Some(explain_error(&msg, plain && item.downloaded > 0));
                            }
                            crate::applog::line(&format!("download {} failed ({}): {e:#}", item.filename, item.url));
                        }
                    }
                }
            }
        }
        // A window put away in the tray comes back to say how it ended.
        if let Some(item) = self.item(id)
            && (item.status == Status::Error || (item.status == Status::Completed && !item.when_done.quiet))
        {
            self.host.restore_window(&self.window_label(id));
        }
        if let Some((id, wishes, label)) = done {
            self.do_when_done(id, &wishes, label);
        }
        if let Some(name) = notify {
            self.host.notify("Download complete", &name);
        }
        if let Some(path) = unpack {
            let host = self.host.clone();
            std::thread::spawn(move || {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                match crate::extract::unpack(&path) {
                    Ok(dir) => {
                        crate::applog::line(&format!("unpacked {name} into {}", dir.display()));
                        host.notify("Unpacked", &format!("{name} is in {}", dir.display()));
                    }
                    Err(e) => {
                        crate::applog::line(&format!("couldn't unpack {name}: {e:#}"));
                        host.notify("Couldn't unpack", &format!("{name}: {e}"));
                    }
                }
            });
        }
        self.changed();
        self.save();
        self.schedule();
        if let Some(secs) = wait {
            let this = self.clone();
            crate::rt::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(secs * 1000 + 100)).await;
                this.schedule();
            });
        }
        // "When all downloads finish": once nothing is running or waiting.
        let action = {
            let mut g = self.inner.lock().unwrap();
            let idle = g.running.is_empty() && !g.items.iter().any(|i| i.status == Status::Queued);
            let Inner { then, settings, .. } = &mut *g;
            after_all(completed, idle, then, &mut settings.when_done)
        };
        if let Some(kind) = action {
            let settings = self.inner.lock().unwrap().settings.clone();
            self.host.settings_changed(&settings);
            self.save();
            self.power(&kind);
        }
    }

    /// The "When done" choices for one finished download.
    fn do_when_done(&self, id: u64, wishes: &WhenDone, window: Option<String>) {
        if matches!(wishes.then.as_str(), "close" | "sleep" | "shutdown") {
            self.inner.lock().unwrap().then = Some(wishes.then.clone());
        }
        let Some(item) = self.item(id) else { return };
        if wishes.open_file
            && let Err(e) = self.host.open_file(&item.path) {
                crate::applog::line(&format!("couldn't open {}: {e}", item.filename));
            }
        if wishes.open_folder
            && let Err(e) = self.host.reveal_file(&item.path) {
                crate::applog::line(&format!("couldn't show {}: {e}", item.filename));
            }
        if wishes.quiet
            && let Some(label) = window {
                self.host.close_window(&label);
            }
    }

    /// Checks a finished file against the SHA-256 the user gave, if any.
    async fn verify(self: &Arc<Self>, id: u64, result: Result<Outcome>, note: &crate::media::Note) -> Result<Outcome> {
        if !matches!(result, Ok(Outcome::Completed)) {
            return result;
        }
        let Some((want, path)) = self.item(id).and_then(|i| i.checksum.clone().map(|c| (c, i.path.clone()))) else { return result };
        *note.lock().unwrap() = Some("Checking the file".into());
        match crate::rt::spawn_blocking(move || sha256_file(&path)).await {
            Ok(Ok(got)) if got.eq_ignore_ascii_case(want.trim()) => {
                if let Some(i) = self.inner.lock().unwrap().items.iter_mut().find(|i| i.id == id) {
                    i.verified = true;
                }
                result
            }
            Ok(Ok(got)) => Err(anyhow::anyhow!("The file's SHA-256 doesn't match. Expected {}, got {got}. It may be corrupted or not the file you meant.", want.trim())),
            _ => Err(anyhow::anyhow!("The file finished, but couldn't be read to check it.")),
        }
    }

    /// Paused or failed plain-file downloads that could take a new address.
    fn stopped_files(&self) -> Vec<(u64, PathBuf, String)> {
        let g = self.inner.lock().unwrap();
        g.items
            .iter()
            .filter(|i| matches!(i.status, Status::Paused | Status::Error) && i.format.is_none() && i.torrent_files.is_none() && i.size.is_some())
            .map(|i| (i.id, i.path.clone(), i.filename.clone()))
            .collect()
    }

    fn has_stopped_files(&self) -> bool {
        !self.stopped_files().is_empty()
    }

    /// Automatic link refresh: if `inc` is a new address for a paused or
    /// failed download (a link that expired, clicked again on the page), that
    /// download takes the new address and the browser's fresh cookies, and
    /// continues where it stopped. It must be the same file: the same size and
    /// server validators (ETag, Last-Modified), or with no validators to go
    /// on, also the same name. Anything else is a new download (false).
    async fn continue_with(self: &Arc<Self>, inc: &Incoming) -> bool {
        let stopped = self.stopped_files();
        if stopped.is_empty() {
            return false;
        }
        let headers = inc.headers();
        let header_map = to_header_map(&headers);
        let probe = swiftdl_engine::probe(&self.client, &inc.url, &header_map);
        let Ok(Ok(remote)) = tokio::time::timeout(Duration::from_secs(10), probe).await else { return false };
        let names: Vec<String> = [Some(remote.filename.clone()), inc.suggested_name()].into_iter().flatten().map(|n| plain_name(&n)).collect();
        let mut found = None;
        for (id, path, filename) in stopped {
            let named = names.contains(&plain_name(&filename));
            let same = match swiftdl_engine::saved_match(&path, &remote) {
                Some(true) => true,
                Some(false) => named,
                // Another server: its ETag and dates differ, so ask for bytes.
                None => named && swiftdl_engine::saved_bytes_match(&self.client, &remote, &header_map, &path).await,
            };
            if same {
                found = Some((id, filename));
                break;
            }
        }
        let Some((id, name)) = found else { return false };
        if let Err(e) = self.relink(id, &inc.url, headers) {
            crate::applog::line(&format!("could not continue {name} with its new link: {e}"));
            return false;
        }
        crate::applog::line(&format!("continued {name} with a new link"));
        self.host.notify("Continuing with the new link", &format!("{name} picks up where it stopped."));
        true
    }

    /// Replaces a stopped download's address (an expired link, refreshed) and
    /// resumes it where it left off.
    pub fn set_url(self: &Arc<Self>, id: u64, url: &str) -> Result<(), String> {
        self.relink(id, url, Vec::new())
    }

    /// `set_url`, with the headers the new address came with.
    fn relink(self: &Arc<Self>, id: u64, url: &str, headers: Vec<(String, String)>) -> Result<(), String> {
        let url = url.trim();
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err("That isn't a web link".into());
        }
        {
            let mut g = self.inner.lock().unwrap();
            let Some(item) = g.items.iter_mut().find(|i| i.id == id) else { return Err("Download not found".into()) };
            if item.format.is_some() || item.torrent_files.is_some() {
                return Err("Only regular file downloads can change address".into());
            }
            if matches!(item.status, Status::Completed | Status::Downloading) {
                return Err("Pause the download first".into());
            }
            // One site's cookies and sign-in are not for another.
            if !headers.is_empty() || !same_site(&item.url, url) {
                item.headers = headers;
            }
            item.url = url.to_string();
            item.error = None;
            swiftdl_engine::rebase_saved(&item.path, url);
        }
        self.resume(&[id]);
        Ok(())
    }

    /// Nothing is running or waiting.
    fn idle(&self) -> bool {
        let g = self.inner.lock().unwrap();
        g.running.is_empty() && !g.items.iter().any(|i| i.status == Status::Queued)
    }

    /// Quits at once, or sleeps or shuts down after a countdown in the main
    /// window that can be cancelled (#66).
    fn power(self: &Arc<Self>, kind: &str) {
        crate::applog::line(&format!("all downloads finished: {kind}"));
        if kind == "close" {
            self.host.quit();
            return;
        }
        let Some(action) = Action::from_setting(kind) else { return };
        let start = Countdown::new(action);
        *self.countdown.lock().unwrap() = Some(start);
        let body = match action {
            Action::Sleep => "Your computer goes to sleep in 60 seconds. You can cancel this in SwiftDL.",
            Action::Shutdown => "Your computer shuts down in 60 seconds. You can cancel this in SwiftDL.",
        };
        self.host.notify("Downloads finished", body);
        self.host.show_main_window();
        self.keep_on_top(true);
        self.host.power_changed(Some(start));
        let this = self.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(1));
            let idle = this.idle();
            let (step, now) = {
                let mut c = this.countdown.lock().unwrap();
                let Some(count) = c.as_mut() else { return };
                let step = count.step(idle);
                if step != Step::Wait {
                    *c = None;
                }
                (step, *c)
            };
            this.host.power_changed(now);
            if step == Step::Wait {
                continue;
            }
            this.keep_on_top(false);
            if step == Step::Busy {
                // Something new started downloading: wait for that one too.
                crate::applog::line("a new download started: waiting for it");
                let settings = {
                    let mut g = this.inner.lock().unwrap();
                    g.settings.when_done = action.setting().into();
                    g.settings.clone()
                };
                this.host.settings_changed(&settings);
                return;
            }
            this.save();
            crate::applog::line(&format!("countdown over: {}", action.setting()));
            if let Err(e) = action.command().spawn() {
                crate::applog::line(&format!("could not {}: {e}", action.setting()));
            }
            return;
        });
    }

    /// The Cancel button of the countdown.
    pub fn cancel_power(&self) {
        if self.countdown.lock().unwrap().take().is_some() {
            crate::applog::line("countdown cancelled");
            self.keep_on_top(false);
            self.host.power_changed(None);
        }
    }

    fn keep_on_top(&self, on: bool) {
        self.host.keep_on_top(on);
    }

    /// Starts the held queue once its start time has come.
    fn check_start_time(self: &Arc<Self>) {
        let due = {
            let mut g = self.inner.lock().unwrap();
            if g.settings.start_at != 0 && now_ms() >= g.settings.start_at {
                g.settings.start_at = 0;
                true
            } else {
                false
            }
        };
        if due {
            let settings = self.inner.lock().unwrap().settings.clone();
            self.host.settings_changed(&settings);
            self.save();
            self.schedule();
        }
    }

    /// Called every 500 ms: copies live progress into items, computes
    /// speeds, and pushes a snapshot to the UI when something changed.
    pub fn tick(&self, n: u64) {
        let (snapshot, active) = {
            let mut g = self.inner.lock().unwrap();
            let Inner { items, running, dirty, .. } = &mut *g;
            let now = Instant::now();
            for (id, r) in running.iter_mut() {
                let done = r.progress.downloaded.load(Ordering::Relaxed);
                let dt = now.duration_since(r.last.1).as_secs_f64();
                if dt > 0.0 {
                    let instant = done.saturating_sub(r.last.0) as f64 / dt;
                    r.speed = if r.speed == 0.0 { instant } else { r.speed * 0.6 + instant * 0.4 };
                }
                r.last = (done, now);
                if let Some(item) = items.iter_mut().find(|i| i.id == *id) {
                    item.downloaded = done;
                    let total = r.progress.total.load(Ordering::Relaxed);
                    if total > 0 {
                        item.size = Some(total);
                    }
                    item.speed = r.speed;
                    item.connections = r.progress.connections.load(Ordering::Relaxed);
                    note_resumable(item, &r.progress);
                    item.remaining = r.progress.remaining.lock().unwrap().clone();
                    item.segments = r.progress.segments.lock().unwrap().clone();
                    item.note = r.note.lock().unwrap().clone();
                    keep_report(item, &r.report);
                }
            }
            let active = !running.is_empty();
            if !active && !*dirty {
                return;
            }
            *dirty = false;
            (items.clone(), active)
        };
        let windows: Vec<(u64, String)> = self.inner.lock().unwrap().windows.iter().map(|(id, label)| (*id, label.clone())).collect();
        self.host.downloads_changed(&snapshot, &windows);
        if active && n.is_multiple_of(10) {
            self.save();
        }
    }

    fn changed(&self) {
        self.inner.lock().unwrap().dirty = true;
    }

    pub fn save(&self) {
        let (items, settings) = {
            let g = self.inner.lock().unwrap();
            (g.items.clone(), g.settings.clone())
        };
        let _ = save_json(&self.data_dir.join("downloads.json"), &items);
        let _ = save_json(&self.data_dir.join("settings.json"), &settings);
    }

    pub fn start_ticker(self: &Arc<Self>) {
        let this = self.clone();
        crate::rt::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(500));
            let mut n = 0u64;
            loop {
                tick.tick().await;
                this.check_start_time();
                if n.is_multiple_of(10) { this.schedule(); }
                this.tick(n);
                n += 1;
            }
        });
        self.schedule();
    }

}

/// How a download is fetched.
enum Kind {
    File,
    /// An ftp:// address.
    Ftp,
    /// A video site, through yt-dlp, with this format.
    Media(String, Option<String>),
    /// A torrent or magnet link, with these files (empty = all).
    Torrent(Vec<usize>, Vec<i8>),
}

/// Both addresses are on one host and port, over the same scheme.
fn same_site(a: &str, b: &str) -> bool {
    let origin = |u: &str| swiftdl_engine::Url::parse(u).ok().map(|u| u.origin().ascii_serialization());
    origin(a).is_some_and(|a| origin(b) == Some(a))
}

pub fn to_header_map(headers: &[(String, String)]) -> HeaderMap {
    let mut map = HeaderMap::new();
    for (k, v) in headers {
        if k.eq_ignore_ascii_case(POST_METHOD) || k.eq_ignore_ascii_case(POST_BODY) {
            continue;
        }
        if let (Ok(k), Ok(v)) = (HeaderName::from_bytes(k.as_bytes()), HeaderValue::from_str(v)) {
            map.insert(k, v);
        }
    }
    map
}

fn tidy_loaded_items(items: &mut [Item], queues: &std::collections::BTreeMap<String, usize>) {
    for item in items.iter_mut() {
        // The app was closed mid-download: leave it paused, like IDM.
        if item.status == Status::Downloading {
            item.status = Status::Paused;
        }
    }
    clear_removed_queues(items, queues);
}

fn clear_removed_queues(items: &mut [Item], queues: &std::collections::BTreeMap<String, usize>) {
    for item in items.iter_mut() {
        if !item.queue.is_empty() && !queues.contains_key(&item.queue) {
            item.queue.clear();
        }
    }
}

fn move_to_front_queued(items: &mut Vec<Item>, id: u64) -> bool {
    let pos = items.iter().position(|i| i.id == id && i.status == Status::Queued);
    let first = items.iter().position(|i| i.status == Status::Queued);
    match (pos, first) {
        (Some(pos), Some(first)) => {
            let item = items.remove(pos);
            items.insert(first, item);
            true
        }
        _ => false,
    }
}

fn mark_restart(items: &mut [Item], ids: &[u64]) -> Vec<u64> {
    let mut marked = vec![];
    for item in items.iter_mut().filter(|i| ids.contains(&i.id)) {
        if matches!(item.status, Status::Paused | Status::Error) && item.format.is_none() && item.torrent_files.is_none() {
            item.status = Status::Queued;
            item.error = None;
            item.downloaded = 0;
            item.remaining.clear();
            item.segments.clear();
            marked.push(item.id);
        }
    }
    marked
}

fn claim_queue_slot(active: &mut HashMap<String, usize>, limits: &std::collections::BTreeMap<String, usize>, fallback: usize, queue: &str) -> bool {
    let count = active.entry(queue.to_string()).or_default();
    let limit = limits.get(queue).copied().unwrap_or(fallback).max(1);
    if *count >= limit { return false; }
    *count += 1;
    true
}

#[cfg(test)]
mod queue_tests {
    use super::*;
    #[test]
    fn full_queue_does_not_block_another_queue() {
        let mut counts = std::collections::HashMap::from([("Large".to_string(), 1)]);
        let limits = std::collections::BTreeMap::from([("Large".to_string(), 1), ("Small".to_string(), 2), ("Zero".to_string(), 0)]);
        assert!(!claim_queue_slot(&mut counts, &limits, 3, "Large"));
        assert!(claim_queue_slot(&mut counts, &limits, 3, "Small"));
        assert!(claim_queue_slot(&mut counts, &limits, 3, "Small"));
        assert!(!claim_queue_slot(&mut counts, &limits, 3, "Small"));
        assert!(claim_queue_slot(&mut counts, &limits, 3, ""));
        // A zero limit is clamped to 1 so a queue never stalls permanently.
        assert!(claim_queue_slot(&mut counts, &limits, 3, "Zero"));
        assert!(!claim_queue_slot(&mut counts, &limits, 3, "Zero"));
    }

    #[test]
    fn migrates_items_clears_removed_queues_moves_next_and_restarts() {
        let mut items: Vec<Item> = serde_json::from_str(
            r#"[
                {"id":1,"url":"https://a/1.bin","filename":"1.bin","path":"1.bin","size":100,"downloaded":50,"status":"downloading","error":null,"category":"Other","addedAt":1,"completedAt":null,"resumable":true},
                {"id":2,"url":"https://a/2.bin","filename":"2.bin","path":"2.bin","size":100,"downloaded":20,"status":"queued","error":null,"category":"Other","queue":"Gone","addedAt":2,"completedAt":null,"resumable":true},
                {"id":3,"url":"https://a/3.bin","filename":"3.bin","path":"3.bin","size":100,"downloaded":30,"status":"queued","error":null,"category":"Other","queue":"Keep","addedAt":3,"completedAt":null,"resumable":true},
                {"id":4,"url":"https://a/4.bin","filename":"4.bin","path":"4.bin","size":100,"downloaded":40,"status":"error","error":"mismatch","category":"Other","queue":"Keep","addedAt":4,"completedAt":null,"resumable":true},
                {"id":5,"url":"https://youtube.com/watch?v=x","filename":"v.mp4","path":"v.mp4","size":null,"downloaded":0,"status":"error","error":"fail","category":"Video","format":"best","addedAt":5,"completedAt":null,"resumable":true}
            ]"#,
        )
        .unwrap();
        let queues = std::collections::BTreeMap::from([("Keep".to_string(), 1usize)]);
        tidy_loaded_items(&mut items, &queues);
        assert_eq!(items[0].status, Status::Paused);
        assert_eq!(items[0].queue, "");
        assert_eq!(items[1].queue, "", "orphaned queue cleared on startup");
        assert_eq!(items[2].queue, "Keep");

        // Download next moves id 3 ahead of queued id 2, while skipping paused id 1.
        assert!(move_to_front_queued(&mut items, 3));
        let queued_ids: Vec<u64> = items.iter().filter(|i| i.status == Status::Queued).map(|i| i.id).collect();
        assert_eq!(queued_ids, vec![3, 2]);

        // Restart only re-queues plain-file stopped items (4, not video item 5).
        let marked = mark_restart(&mut items, &[4, 5]);
        assert_eq!(marked, vec![4]);
        assert_eq!(items.iter().find(|i| i.id == 4).unwrap().status, Status::Queued);
        assert_eq!(items.iter().find(|i| i.id == 4).unwrap().downloaded, 0);
        assert_eq!(items.iter().find(|i| i.id == 5).unwrap().status, Status::Error);

        // Removing a queue moves its items back to Default ("").
        clear_removed_queues(&mut items, &std::collections::BTreeMap::new());
        assert!(items.iter().all(|i| i.queue.is_empty()));
    }
}

/// Empty or invalid settings leave the queue unrestricted.
fn daily_window_open(start: &str, end: &str, now: &str) -> bool {
    fn minute(s: &str) -> Option<u16> {
        let (h, m) = s.split_once(':')?;
        if h.len() != 2 || m.len() != 2 { return None; }
        let (h, m) = (h.parse::<u16>().ok()?, m.parse::<u16>().ok()?);
        (h < 24 && m < 60).then_some(h * 60 + m)
    }
    let (Some(start), Some(end), Some(now)) = (minute(start), minute(end), minute(now)) else { return true };
    if start == end { return true; }
    if start < end { now >= start && now < end } else { now >= start || now < end }
}

#[cfg(test)]
mod daily_window_tests {
    use super::daily_window_open;
    #[test]
    fn daytime_and_overnight_windows() {
        assert!(daily_window_open("09:00", "17:00", "09:00"));
        assert!(!daily_window_open("09:00", "17:00", "17:00"));
        assert!(daily_window_open("22:00", "06:00", "02:00"));
        assert!(!daily_window_open("22:00", "06:00", "12:00"));
        assert!(daily_window_open("22:00", "06:00", "22:00"));
        assert!(!daily_window_open("22:00", "06:00", "06:00"));
        assert!(daily_window_open("", "", "12:00"));
        assert!(daily_window_open("09:00", "", "12:00"));
        assert!(daily_window_open("12:00", "12:00", "03:00"));
    }
}

/// A failure in plain words. A started file whose server now refuses it
/// (401, 403, 410) almost always has a link that expired, and the fix is
/// clicking it on the site again, which continues it (`continue_with`).
/// Shows while a file is still downloading whether its server can resume, and
/// so be split. Only trusted once a connection is receiving, which is after the
/// server has answered; video and torrent downloads report this differently.
fn note_resumable(item: &mut Item, progress: &Progress) {
    if item.format.is_none() && item.torrent_files.is_none() && progress.connections.load(Ordering::Relaxed) > 0 {
        item.resumable = progress.resumable.load(Ordering::Relaxed);
    }
}

/// The download a window shows. Not always in its label: one that started as
/// "New download" keeps that window, and its label, for the progress.
fn download_in(windows: &HashMap<u64, String>, label: &str) -> Option<u64> {
    windows.iter().find(|(_, l)| *l == label).map(|(id, _)| *id)
}

fn explain_error(msg: &str, resumable_progress: bool) -> String {
    let refused = ["401", "403", "410"].iter().any(|code| msg.contains(&format!("returned {code}")) || msg.contains(&format!("got {code}")));
    if refused && resumable_progress {
        format!("The link may have expired or the site may require you to sign in. Open the original page and click the download again to try to continue. ({msg})")
    } else {
        msg.to_string()
    }
}

/// A file name to compare by: lowercase, without the " (2)" that a name
/// already taken in the folder gets.
fn plain_name(name: &str) -> String {
    let name = name.trim().to_lowercase();
    let (stem, ext) = match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name.as_str(), ""),
    };
    let stem = match stem.strip_suffix(')').and_then(|s| s.rsplit_once(" (")) {
        Some((base, n)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => base,
        _ => stem,
    };
    format!("{stem}{ext}")
}

/// Keeps what a running torrent reports about its files.
fn keep_report(item: &mut Item, report: &crate::torrent::Reports) {
    let report = report.lock().unwrap();
    if let Some(path) = &report.path
        && item.path != *path
    {
        item.filename = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        item.path.clone_from(path);
    }
    if !report.saved.is_empty() {
        item.torrent_saved.clone_from(&report.saved);
    }
    if !report.files.is_empty() {
        item.torrent_progress.clone_from(&report.files);
    }
    if report.meta.is_some() && item.torrent_meta != report.meta {
        item.torrent_meta.clone_from(&report.meta);
    }
    item.torrent_peers.clone_from(&report.peers);
    item.torrent_seen = report.seen;
}

/// Leaves out the files that another download in the list also has.
fn not_shared(mut files: Vec<PathBuf>, others: &[Item]) -> Vec<PathBuf> {
    files.retain(|f| !others.iter().any(|i| i.torrent_saved.contains(f)));
    files
}

/// Deletes a removed torrent's files, first ending any sharing of them.
fn erase_torrent(dest: PathBuf, files: Vec<PathBuf>) {
    match crate::torrent::take_sharing(&dest) {
        Some(id) => {
            crate::rt::spawn(async move {
                crate::torrent::stop_sharing(id).await;
                crate::torrent::delete_saved(&files, &dest);
            });
        }
        None => crate::torrent::delete_saved(&files, &dest),
    }
}

fn remove_temp_files(path: &Path) {
    crate::media::cleanup(path);
    let _ = std::fs::remove_file(swiftdl_engine::part_path(path));
    let mut state = path.as_os_str().to_owned();
    state.push(".swiftdl");
    let _ = std::fs::remove_file(PathBuf::from(state));
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn save_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

fn sha256_file(path: &Path) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod checksum_tests {
    #[test]
    fn hashes_a_file() {
        let p = std::env::temp_dir().join("swiftdl-sha-test.txt");
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(super::sha256_file(&p).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let _ = std::fs::remove_file(p);
    }
}

/// The quality a default means: "audio" is sound only, "best" the first (highest)
/// video, "high" the best up to 1080p that isn't HDR.
fn pick_quality(qs: &[crate::media::Quality], mode: &str) -> Option<usize> {
    let height = |q: &crate::media::Quality| q.label.split(|c: char| !c.is_ascii_digit()).next().and_then(|d| d.parse::<u32>().ok());
    let video = |q: &crate::media::Quality| q.label != "Audio only";
    match mode {
        "audio" => qs.iter().position(|q| q.label == "Audio only"),
        "best" => qs.iter().position(video),
        _ => qs.iter().position(|q| video(q) && !q.label.contains("HDR") && height(q).is_some_and(|h| h <= 1080)).or_else(|| qs.iter().position(video)),
    }
}

/// A file name from a video's title: no characters Windows refuses, no extension left over.
pub fn clean_name(title: &str) -> String {
    let t = title.trim();
    let t = match t.rsplit_once('.') {
        Some((stem, ext)) if (2..=4).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric()) && !stem.is_empty() => stem,
        _ => t,
    };
    let cleaned: String = t.chars().map(|c| if "\\/:*?\"<>|".contains(c) || c.is_control() { ' ' } else { c }).collect();
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = cleaned.chars().take(120).collect();
    let cut = cut.trim().trim_end_matches('.').to_string();
    if cut.is_empty() { "video".into() } else { cut }
}

#[cfg(test)]
mod video_default_tests {
    use super::*;
    use crate::media::Quality;

    fn q(label: &str, ext: &str) -> Quality {
        Quality { label: label.into(), format: format!("f-{label}"), ext: ext.into(), size: None }
    }

    #[test]
    fn picks_by_default() {
        let qs = [q("2160p HDR", "mp4"), q("2160p", "mp4"), q("1080p60", "mp4"), q("1080p HDR", "mp4"), q("720p", "mp4"), q("Audio only", "m4a")];
        assert_eq!(pick_quality(&qs, "high"), Some(2), "best up to 1080p, never HDR by default");
        assert_eq!(pick_quality(&qs, "best"), Some(0));
        assert_eq!(pick_quality(&qs, "audio"), Some(5));
        assert_eq!(pick_quality(&[q("4320p", "mp4")], "high"), Some(0), "nothing at or under 1080p: take the first video");
        assert_eq!(pick_quality(&[q("720p", "mp4")], "audio"), None);
    }

    #[test]
    fn names_from_titles() {
        assert_eq!(clean_name("Noor, Khan - Aarzu (Official Music Video).mp4"), "Noor, Khan - Aarzu (Official Music Video)");
        assert_eq!(clean_name("a/b: c*d?"), "a b c d");
        assert_eq!(clean_name("Version 2.0"), "Version 2.0", "a long tail after the dot isn't an extension");
        assert_eq!(clean_name("  "), "video");
    }
}

#[cfg(test)]
mod link_refresh_tests {
    #[test]
    fn compares_names_without_the_taken_name_number() {
        let p = super::plain_name;
        assert_eq!(p("Win11_25H2.iso"), p("win11_25h2 (1).iso"));
        assert_eq!(p("report (2).pdf"), "report.pdf");
        // A year in brackets reads like a number too; that only loosens the
        // name check, and the size must still match.
        assert_eq!(p("Album (2024).zip"), "album.zip");
        assert_ne!(p("a.zip"), p("b.zip"));
        assert_eq!(p("noext (3)"), "noext");
    }

    #[test]
    fn failed_downloads_are_retried_a_few_times() {
        use super::{next_retry, Retry, RETRY_DELAYS};
        let msg = "expected 206 for a range request, got 503 Service Unavailable";
        let failed = |attempts, downloaded| Retry { attempts, downloaded, due: std::time::Instant::now() };
        assert_eq!(next_retry(None, 100, msg), Some((1, 5)));
        assert_eq!(next_retry(Some(&failed(1, 100)), 100, msg), Some((2, 15)));
        assert_eq!(next_retry(Some(&failed(RETRY_DELAYS.len(), 100)), 100, msg), None, "gives up");
        assert_eq!(next_retry(Some(&failed(RETRY_DELAYS.len(), 100)), 200, msg), Some((1, 5)), "progress starts the count over");
        assert_eq!(next_retry(None, 0, "server returned 404 Not Found"), None);
        assert_eq!(next_retry(None, 0, "A file already exists at the destination."), None);
        assert_eq!(next_retry(None, 0, "This torrent already exists in SwiftDL and is downloading or being shared."), None);
    }

    #[test]
    fn a_downloads_own_action_waits_for_the_others() {
        use super::after_all;
        let (mut own, mut setting) = (Some("sleep".to_string()), "nothing".to_string());
        assert_eq!(after_all(true, false, &mut own, &mut setting), None, "others still running");
        assert_eq!(after_all(true, true, &mut own, &mut setting).as_deref(), Some("sleep"));
        assert_eq!(after_all(true, true, &mut own, &mut setting), None, "only once");
        own = Some("shutdown".into());
        assert_eq!(after_all(false, true, &mut own, &mut setting), None, "a pause or failure");
        assert_eq!(own, None, "and it isn't kept for later");
        setting = "close".into();
        assert_eq!(after_all(true, true, &mut own, &mut setting).as_deref(), Some("close"));
        assert_eq!(setting, "nothing");
    }

    #[test]
    fn headers_stay_only_on_the_same_site() {
        assert!(super::same_site("https://a.example/x?t=1", "https://a.example/y?t=2"));
        assert!(!super::same_site("https://a.example/x", "https://b.example/x"));
        assert!(!super::same_site("https://a.example/x", "http://a.example/x"));
        assert!(!super::same_site("nonsense", "nonsense"));
    }

    #[test]
    fn explains_an_expired_link() {
        let e = super::explain_error("server returned 403 Forbidden", true);
        assert!(e.starts_with("The link may have expired"), "{e}");
        assert_eq!(super::explain_error("server returned 403 Forbidden", false), "server returned 403 Forbidden", "nothing saved yet: nothing to continue");
        assert_eq!(super::explain_error("server returned 404 Not Found", true), "server returned 404 Not Found");
    }
}

#[cfg(test)]
mod files_exists_tests {
    use super::*;
    use std::sync::Mutex;
    use std::collections::HashMap;

    #[test]
    fn a_running_download_says_when_its_server_cannot_split_it() {
        let mut item = make_item(1, "a.zip".into(), Status::Downloading);
        let progress = Progress::default();
        note_resumable(&mut item, &progress);
        assert!(item.resumable, "nothing is known before the server answers");
        progress.connections.store(1, Ordering::Relaxed);
        note_resumable(&mut item, &progress);
        assert!(!item.resumable);
        item.resumable = true;
        item.format = Some("best".into());
        note_resumable(&mut item, &progress);
        assert!(item.resumable, "videos are left alone");
    }

    #[test]
    fn a_new_download_window_is_matched_to_its_download() {
        let windows = HashMap::from([(3, "new-1".to_string()), (4, "dl-4".to_string())]);
        assert_eq!(download_in(&windows, "new-1"), Some(3));
        assert_eq!(download_in(&windows, "dl-4"), Some(4));
        assert_eq!(download_in(&windows, "new-2"), None);
    }

    fn make_item(id: u64, path: std::path::PathBuf, status: Status) -> Item {
        Item {
            id,
            url: format!("https://example.com/{id}"),
            filename: path.file_name().unwrap().to_string_lossy().to_string(),
            path,
            size: Some(1),
            downloaded: 1,
            status,
            error: None,
            category: "Other".into(),
            queue: String::new(),
            added_at: 0,
            completed_at: None,
            resumable: true,
            headers: vec![],
            remaining: vec![],
            segments: vec![],
            speed: 0.0,
            connections: 0,
            format: None,
            subtitles: None,
            torrent_files: None,
            torrent_prio: vec![],
            torrent_saved: vec![],
            torrent_progress: vec![],
            torrent_meta: None,
            torrent_peers: vec![],
            torrent_seen: 0,
            note: None,
            checksum: None,
            mirrors: vec![],
            verified: false,
            limit_kib: 0,
            when_done: Default::default(),
        }
    }

    struct TestMgr {
        inner: Mutex<Inner>,
    }
    impl TestMgr {
        fn new() -> Self {
            Self {
                inner: Mutex::new(Inner {
                    items: vec![],
                    settings: Settings::default(),
                    running: HashMap::new(),
                    pending: vec![],
                    confirms: HashMap::new(),
                    next_confirm: 1,
                    windows: HashMap::new(),
                    restart: Default::default(),
                    retries: Default::default(),
                    then: None,
                    next_id: 1,
                    dirty: false,
                }),
            }
        }
        fn files_exists(&self, ids: &[u64]) -> Vec<u64> {
            if ids.is_empty() { return Vec::new(); }
            let id_set: std::collections::HashSet<u64> = ids.iter().copied().collect();
            let to_check: Vec<(u64, std::path::PathBuf)> = {
                let g = self.inner.lock().unwrap();
                g.items.iter().filter(|it| it.status == Status::Completed && id_set.contains(&it.id)).map(|it| (it.id, it.path.clone())).collect()
            };
            to_check.into_iter().filter_map(|(id, path)| if path.exists() { Some(id) } else { None }).collect()
        }
    }

    #[test]
    fn returns_only_completed_with_existing_file() {
        let mgr = TestMgr::new();
        let tmp_root = std::env::temp_dir().join(format!("swiftdl-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp_root);
        let existing = tmp_root.join("exists.bin");
        std::fs::write(&existing, b"x").unwrap();
        let missing = tmp_root.join("gone.bin");
        {
            let mut g = mgr.inner.lock().unwrap();
            g.items.push(make_item(1, existing.clone(), Status::Completed));
            g.items.push(make_item(2, missing.clone(), Status::Completed));
            g.items.push(make_item(3, tmp_root.join("queued.bin"), Status::Queued));
        }
        let out = mgr.files_exists(&[1, 2, 3, 999]);
        assert_eq!(out, vec![1]);
        assert!(mgr.files_exists(&[]).is_empty());
        assert!(mgr.files_exists(&[2]).is_empty());
        assert!(mgr.files_exists(&[3]).is_empty());
        let _ = std::fs::remove_dir_all(&tmp_root);
    }

    #[test]
    fn skips_progress_popup_spam_for_batches_and_queues() {
        assert!(DownloadManager::should_open_progress_window(1, 0, 0));
        assert!(!DownloadManager::should_open_progress_window(3, 17, 0));
        assert!(!DownloadManager::should_open_progress_window(2, 0, 0));
        assert!(!DownloadManager::should_open_progress_window(1, 5, 0));
        assert!(!DownloadManager::should_open_progress_window(1, 0, 1));
        assert!(!DownloadManager::should_open_progress_window(0, 0, 0));
    }
}

#[cfg(test)]
mod host_tests {
    use super::*;
    use crate::power::Countdown;
    use std::path::Path;

    /// Stands in for the app and remembers what it was asked to do.
    #[derive(Default)]
    struct Recorder(Arc<Mutex<Vec<String>>>);

    impl Recorder {
        fn saw(&self, what: String) {
            self.0.lock().unwrap().push(what);
        }
    }

    impl Host for Recorder {
        fn downloads_changed(&self, items: &[Item], _: &[(u64, String)]) {
            self.saw(format!("downloads {}", items.len()));
        }
        fn settings_changed(&self, _: &Settings) {}
        fn power_changed(&self, _: Option<Countdown>) {}
        fn updates_found(&self, _: crate::updates::Found) {}
        fn notify(&self, _: &str, _: &str) {}
        fn open_window(&self, label: &str, query: &str, title: &str) -> anyhow::Result<()> {
            self.saw(format!("open {label} {query} {title}"));
            Ok(())
        }
        fn window_visible(&self, _: &str) -> Option<bool> {
            None
        }
        fn restore_window(&self, _: &str) {}
        fn close_window(&self, _: &str) {}
        fn show_main_window(&self) {}
        fn keep_on_top(&self, _: bool) {}
        fn open_file(&self, _: &Path) -> anyhow::Result<()> {
            Ok(())
        }
        fn reveal_file(&self, _: &Path) -> anyhow::Result<()> {
            Ok(())
        }
        fn quit(&self) {
            self.saw("quit".into());
        }
    }

    #[test]
    fn the_manager_runs_without_an_interface() {
        let dir = std::env::temp_dir().join(format!("swiftdl-host-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let host = Recorder::default();
        let seen = host.0.clone();
        let mgr = DownloadManager::new(Arc::new(host), dir.clone(), dir.join("files")).unwrap();

        // A torrent always asks first, in a window of its own.
        mgr.add_unattended("magnet:?xt=urn:btih:0123456789012345678901234567890123456789", None).unwrap();
        // Nothing is listed yet, so a tick has nothing new to say.
        mgr.tick(1);
        mgr.power("close");

        assert_eq!(*seen.lock().unwrap(), ["open new-1 confirm=1 New download", "quit"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
