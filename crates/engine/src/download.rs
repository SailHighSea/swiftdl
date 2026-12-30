//! The download engine: runs N connections in parallel, writes every chunk
//! straight to its final offset, and keeps every connection busy until the
//! very end by splitting the largest unfinished segment whenever one frees up.

use crate::limiter::SpeedLimiter;
use crate::pace::{Conn, Pace};
use crate::probe::{RemoteFile, probe};
use crate::segment::{Segment, initial_segments};
use crate::state::SavedState;
use anyhow::{Context, Result, anyhow, bail};
use futures_util::StreamExt;
use reqwest::{Client, StatusCode, header};
use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

/// Never split a segment into halves smaller than this; a new connection's
/// handshake costs more than it saves below ~512 KiB.
const MIN_SPLIT_HALF: u64 = 512 * 1024;
const MAX_RETRIES: u32 = 8;
/// The longest a refused connection waits before it asks again, when the
/// server doesn't say.
const MAX_BACKOFF: Duration = Duration::from_secs(60);
/// A server asking for a longer pause than this, with nothing else coming in,
/// ends the download with that message instead of appearing to hang.
const LONGEST_PAUSE: Duration = Duration::from_secs(120);
/// On a server that limits connections, the pause between hanging up and
/// connecting again, so the old connection no longer counts.
const SLOT_PAUSE: Duration = Duration::from_secs(1);
/// The same after a complete answer, which the server notices sooner.
const SLOT_PAUSE_DONE: Duration = Duration::from_millis(150);
/// The pause before trying another server after one failed.
const SWITCH_PAUSE: Duration = Duration::from_millis(250);
/// How long the start waits for mirrors to answer. Later ones still join in.
const MIRROR_WAIT: Duration = Duration::from_millis(1500);
const SAVE_EVERY: Duration = Duration::from_secs(1);

pub struct Request {
    pub url: String,
    /// Final file path. `<dest>.part` and `<dest>.swiftdl` live beside it
    /// until the download completes.
    pub dest: PathBuf,
    /// The most bytes to ask for in one request. Some servers (YouTube) send
    /// the start of every answer fast and the rest slowly.
    pub max_request: Option<u64>,
    pub connections: usize,
    pub headers: header::HeaderMap,
    /// Ignore any saved progress and start over.
    pub restart: bool,
    /// When set, the file is fetched with a POST carrying this body (a form
    /// button on a web page). Such downloads are one stream, not resumable.
    pub post_body: Option<Vec<u8>>,
    /// Other addresses of the same file. Each is checked (same size, byte
    /// ranges allowed); the ones that pass share the connections, and a
    /// connection whose server fails moves on to another.
    pub mirrors: Vec<String>,
}

/// Live numbers a front end can poll from any thread.
#[derive(Default)]
pub struct Progress {
    /// Total size in bytes; 0 while unknown.
    pub total: AtomicU64,
    pub downloaded: AtomicU64,
    pub connections: AtomicUsize,
    /// False when the server cannot resume (no range support).
    pub resumable: std::sync::atomic::AtomicBool,
    /// Byte ranges `[pos, end)` still missing; each one's `pos` is where a
    /// connection is writing. Lets a UI draw the connection map.
    pub remaining: Mutex<Vec<(u64, u64)>>,
    /// Every segment as `(start, pos, end)`, in file order, for a
    /// per-connection view.
    pub segments: Mutex<Vec<(u64, u64, u64)>>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Completed,
    /// Cancelled through the token. Progress is saved if the server
    /// supports resuming; otherwise the next run starts over.
    Paused,
}

struct Shared {
    client: Client,
    /// The file's address, then any mirrors that passed the check.
    urls: Mutex<Vec<String>>,
    headers: header::HeaderMap,
    /// The hosts of the link itself and of where it led.
    trusted: [Option<String>; 2],
    file: File,
    table: Mutex<Table>,
    pace: Pace,
    /// How many connections this download may have.
    connections: usize,
    /// When any connection last got data onto the disk.
    last_data: Mutex<Instant>,
    /// The server has refused a connection: it may only allow so many.
    capped: AtomicBool,
    /// Fires when every byte is on disk; wakes connections that are waiting.
    complete: CancellationToken,
    progress: Arc<Progress>,
    limiter: Arc<SpeedLimiter>,
    max_request: u64,
}

struct Table {
    segments: Vec<Arc<Segment>>,
    /// Segments no connection is working on: not started yet, or handed back
    /// by one that was refused.
    free: VecDeque<Arc<Segment>>,
}

impl Shared {
    /// Hands a worker its next job: a free segment if there is one, otherwise
    /// the back half of whichever segment has the most left. When nothing is
    /// worth splitting, a segment that is crawling to its end: whichever
    /// connection gets there first finishes it.
    fn claim(&self) -> Option<Arc<Segment>> {
        let mut t = self.table.lock().unwrap();
        while let Some(seg) = t.free.pop_front() {
            if seg.remaining() > 0 {
                return Some(seg);
            }
        }
        let victim = t.segments.iter().max_by_key(|s| s.remaining())?.clone();
        if let Some(stolen) = victim.split(MIN_SPLIT_HALF) {
            let stolen = Arc::new(stolen);
            t.segments.push(stolen.clone());
            return Some(stolen);
        }
        if self.limiter.is_limited() {
            return None; // slow on purpose
        }
        t.segments.iter().filter(|s| s.remaining() > 0 && self.pace.needs_help(s)).max_by_key(|s| s.remaining()).cloned()
    }

    fn headers_for(&self, url: &str) -> header::HeaderMap {
        headers_for(&self.headers, &self.trusted, url)
    }

    /// Waits before the next request on a server that limits connections, so
    /// that it doesn't count the last one as well.
    async fn free_slot(&self, pause: Duration) {
        if self.capped.load(Ordering::Relaxed) {
            tokio::select! {
                _ = self.complete.cancelled() => {}
                _ = tokio::time::sleep(pause) => {}
            }
        }
    }

    /// Gives a segment back for any connection to pick up.
    fn release(&self, seg: Arc<Segment>) {
        self.table.lock().unwrap().free.push_back(seg);
    }

    fn remaining_ranges(&self) -> Vec<(u64, u64)> {
        let t = self.table.lock().unwrap();
        t.segments.iter().map(|s| s.range()).filter(|(p, e)| p < e).collect()
    }

    fn remaining_bytes(&self) -> u64 {
        let t = self.table.lock().unwrap();
        t.segments.iter().map(|s| s.remaining()).sum()
    }

    fn spans(&self) -> Vec<(u64, u64, u64)> {
        let t = self.table.lock().unwrap();
        let mut v: Vec<_> = t.segments.iter().map(|s| s.span()).collect();
        v.sort_by_key(|s| s.0);
        v
    }

    fn publish(&self, size: u64) {
        self.progress.downloaded.store(size - self.remaining_bytes(), Ordering::Relaxed);
        *self.progress.remaining.lock().unwrap() = self.remaining_ranges();
        *self.progress.segments.lock().unwrap() = self.spans();
    }
}

pub fn build_client() -> Result<Client> {
    build_client_with("")
}

/// `proxy` is an address like `http://127.0.0.1:8080`; empty follows the
/// system's proxy settings.
pub fn build_client_with(proxy: &str) -> Result<Client> {
    build_client_opts(proxy, "")
}

/// As `build_client_with`, and `bind` is a local address (like a VPN adapter's)
/// that every connection must go out from. If that address disappears, for
/// example the VPN drops, connections fail rather than use another route.
pub fn build_client_opts(proxy: &str, bind: &str) -> Result<Client> {
    let mut builder = Client::builder();
    if let Ok(ip) = bind.trim().parse::<std::net::IpAddr>() {
        builder = builder.local_address(ip);
    }
    let proxy = proxy.trim();
    if !proxy.is_empty() {
        // An address reqwest can't use (say, a SOCKS one) is ignored: the
        // system's proxy settings apply instead.
        if let Ok(p) = reqwest::Proxy::all(proxy) {
            builder = builder.proxy(p);
        }
    }
    Ok(builder
        // HTTP/2 would multiplex every range over ONE connection and share
        // one congestion window, which defeats the point. Force HTTP/1.1 so
        // each segment gets its own TCP connection.
        .http1_only()
        .user_agent(concat!("swiftdl/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .build()?)
}

/// Downloads `req` until it completes, fails, or `cancel` fires.
pub async fn run(
    client: &Client,
    req: &Request,
    progress: Arc<Progress>,
    cancel: CancellationToken,
    limiter: Arc<SpeedLimiter>,
) -> Result<Outcome> {
    if let Some(body) = &req.post_body {
        return run_post(client, req, body, progress, cancel, limiter).await;
    }
    let remote = tokio::select! {
        r = probe(client, &req.url, &req.headers) => r?,
        _ = cancel.cancelled() => return Ok(Outcome::Paused),
    };
    if let Some(dir) = req.dest.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).with_context(|| format!("could not create {}", dir.display()))?;
    }
    progress.total.store(remote.size.unwrap_or(0), Ordering::Relaxed);
    progress.resumable.store(remote.resumable, Ordering::Relaxed);

    let part = part_path(&req.dest);
    let state_path = append_ext(&req.dest, "swiftdl");
    let outcome = match (remote.resumable, remote.size) {
        (true, Some(size)) => {
            download_segmented(client.clone(), req, &remote, size, &part, &state_path, progress, cancel, limiter)
                .await?
        }
        _ => {
            // A server may stop supporting ranges after a segmented transfer
            // was paused. Do not truncate that recoverable partial file.
            if !req.restart && part.exists() && state_path.exists() {
                bail!("This server no longer allows resuming. The partial file has been kept. Try the original link again or choose a different file name.");
            }
            let _ = std::fs::remove_file(&state_path);
            download_single(client, req, &remote, &part, progress, cancel, limiter).await?
        },
    };
    if outcome == Outcome::Completed {
        move_no_replace(&part, &req.dest)?;
        let _ = std::fs::remove_file(&state_path);
    }
    Ok(outcome)
}

/// Marks a freshly created `.part` file sparse on Windows before it is
/// extended to its full length. Without this, NTFS keeps Valid Data Length
/// at 0 and the first write at a far offset synchronously zero-fills the
/// whole gap (tens of GB for large files). Best-effort: filesystems without
/// sparse support keep the old behaviour. No-op on other platforms.
#[cfg(windows)]
fn make_sparse(file: &File) -> std::io::Result<()> {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    unsafe extern "system" {
        fn DeviceIoControl(
            handle: *mut c_void,
            code: u32,
            in_buf: *const c_void,
            in_size: u32,
            out_buf: *mut c_void,
            out_size: u32,
            returned: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
    }
    const FSCTL_SET_SPARSE: u32 = 0x0009_00C4;
    let mut returned: u32 = 0;
    // NULL input buffer acts like FILE_SET_SPARSE_BUFFER { SetSparse: true }.
    let ok = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_SET_SPARSE,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn make_sparse(_file: &File) -> std::io::Result<()> {
    Ok(())
}

/// Gives an empty file its full length, failing if the disk has no room for it.
fn preallocate(file: &File, size: u64) -> std::io::Result<()> {
    if cfg!(windows) {
        // A sparse file takes no space until it is written, so it would fit on
        // a full disk. Reserve the space for a moment first to find out.
        file.set_len(size)?;
        file.set_len(0)?;
        // Best-effort: an unsupported filesystem keeps the old behaviour.
        let _ = make_sparse(file);
    }
    file.set_len(size)
}

#[cfg(test)]
mod make_sparse_tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn preallocate_is_sparse_but_still_checks_the_disk() {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_SPARSE_FILE: u32 = 0x200;
        let path = std::env::temp_dir().join(format!("swiftdl-prealloc-test-{}.part", std::process::id()));
        let file = File::create(&path).unwrap();
        let too_big = preallocate(&file, 8 << 40);
        let fits = preallocate(&file, 1 << 20);
        let meta = file.metadata().unwrap();
        drop(file);
        let _ = std::fs::remove_file(&path);
        assert!(too_big.is_err(), "8 TiB should not fit");
        fits.unwrap();
        assert_eq!(meta.len(), 1 << 20);
        assert_ne!(meta.file_attributes() & FILE_ATTRIBUTE_SPARSE_FILE, 0);
    }

    #[test]
    fn make_sparse_is_a_noop_off_windows() {
        #[cfg(not(windows))]
        {
            let path = std::env::temp_dir()
                .join(format!("swiftdl-sparse-test-{}.part", std::process::id()));
            let file = File::create(&path).unwrap();
            assert!(make_sparse(&file).is_ok());
            let _ = std::fs::remove_file(path);
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn download_segmented(
    client: Client,
    req: &Request,
    remote: &RemoteFile,
    size: u64,
    part: &Path,
    state_path: &Path,
    progress: Arc<Progress>,
    cancel: CancellationToken,
    limiter: Arc<SpeedLimiter>,
) -> Result<Outcome> {
    let saved = if !req.restart && part.exists() {
        let state = SavedState::load(state_path)
            .context("Saved progress could not be read. The partial file has been kept. To start a separate download, choose a different file name.")?;
        let whole = std::fs::metadata(part)?.len() == size;
        // Another server has its own ETag and dates, so after a change of
        // address the bytes themselves say whether it is the same file.
        let same = if state.moved {
            whole && state.url == req.url && state.fits(size) && same_bytes(&client, &remote.url, &req.headers, part, &state).await?
        } else {
            whole && state.matches(&req.url, size, &remote.etag, &remote.last_modified)
        };
        if !same {
            bail!("The saved progress no longer matches this file. The partial file has been kept. Check the link or choose a different file name for a new download.");
        }
        Some(state)
    } else {
        None
    };

    let (file, ranges) = match saved {
        Some(s) if s.segments.is_empty() => return Ok(Outcome::Completed),
        Some(s) => (OpenOptions::new().write(true).open(part)?, s.segments),
        None => {
            let file = OpenOptions::new().create(true).write(true).truncate(true).open(part)?;
            // Full size up front, so segments can write anywhere and there is
            // no join step at the end.
            preallocate(&file, size).context("not enough disk space?")?;
            (file, initial_segments(size, req.connections, MIN_SPLIT_HALF))
        }
    };

    let segments: Vec<_> = ranges.into_iter().map(|(p, e)| Arc::new(Segment::new(p, e))).collect();
    let shared = Arc::new(Shared {
        client,
        urls: Mutex::new(vec![remote.url.clone()]),
        headers: req.headers.clone(),
        trusted: [host(&req.url), host(&remote.url)],
        file,
        table: Mutex::new(Table { free: segments.iter().cloned().collect(), segments }),
        pace: Pace::default(),
        connections: req.connections.max(1),
        last_data: Mutex::new(Instant::now()),
        capped: AtomicBool::new(false),
        complete: CancellationToken::new(),
        progress: progress.clone(),
        limiter,
        max_request: req.max_request.unwrap_or(u64::MAX).max(1),
    });
    shared.publish(size);

    let save = {
        let meta = SavedState {
            url: req.url.clone(),
            size,
            etag: remote.etag.clone(),
            last_modified: remote.last_modified.clone(),
            segments: vec![],
            moved: false,
        };
        let shared = shared.clone();
        let state_path = state_path.to_path_buf();
        move || SavedState { segments: shared.remaining_ranges(), ..meta.clone() }.save(&state_path)
    };

    let background = {
        let save = save.clone();
        let shared = shared.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(250));
            let mut n = 0u64;
            loop {
                tick.tick().await;
                shared.publish(size);
                // Under a speed limit every connection is slow on purpose.
                shared.pace.tick(!shared.limiter.is_limited());
                if n.is_multiple_of(SAVE_EVERY.as_millis() as u64 / 250) {
                    let _ = save();
                }
                n += 1;
            }
        })
    };

    let mut mirrors = check_mirrors(&shared, req, size);
    let _ = tokio::time::timeout(MIRROR_WAIT, async { while mirrors.join_next().await.is_some() {} }).await;

    let mut workers = JoinSet::new();
    for id in 0..req.connections.max(1) {
        workers.spawn(worker(shared.clone(), id));
    }

    let result: Result<bool> = tokio::select! {
        r = async {
            while let Some(res) = workers.join_next().await {
                res??;
            }
            Ok(true)
        } => r,
        _ = cancel.cancelled() => Ok(false),
    };

    workers.shutdown().await;
    background.abort();
    let _ = background.await;
    progress.connections.store(0, Ordering::Relaxed);
    shared.publish(size);

    match result {
        Ok(true) if shared.remaining_bytes() == 0 => {
            shared.file.sync_all()?;
            let _ = save(); // state is deleted on completion anyway
            Ok(Outcome::Completed)
        }
        Ok(true) => bail!("workers finished but data is missing (this is a bug)"),
        Ok(false) => {
            let _ = save(); // pause stays a pause; stale state only re-fetches bytes
            Ok(Outcome::Paused)
        }
        Err(e) => match save() {
            Ok(()) => Err(e),
            Err(se) => Err(e.context(format!("could not save progress either: {se:#}"))),
        },
    }
}

/// The request headers for one address. Cookies and logins belong to the site
/// the download came from, so a mirror elsewhere doesn't get them.
fn headers_for(headers: &header::HeaderMap, trusted: &[Option<String>], url: &str) -> header::HeaderMap {
    let mut headers = headers.clone();
    let host = host(url);
    if host.is_none() || !trusted.contains(&host) {
        for private in [header::COOKIE, header::AUTHORIZATION, header::REFERER] {
            headers.remove(private);
        }
    }
    headers
}

fn host(url: &str) -> Option<String> {
    reqwest::Url::parse(url).ok()?.host_str().map(str::to_string)
}

/// Checks the mirrors side by side and adds the ones that really hold this
/// file: they answer, allow byte ranges and report the same size.
fn check_mirrors(shared: &Arc<Shared>, req: &Request, size: u64) -> JoinSet<()> {
    let mut checks = JoinSet::new();
    for mirror in req.mirrors.clone() {
        let shared = shared.clone();
        checks.spawn(async move {
            let headers = shared.headers_for(&mirror);
            let answer = tokio::time::timeout(Duration::from_secs(10), probe(&shared.client, &mirror, &headers)).await;
            if let Ok(Ok(r)) = answer
                && r.resumable
                && r.size == Some(size)
            {
                shared.urls.lock().unwrap().push(r.url);
            }
        });
    }
    checks
}

/// One connection's life: take a segment, download it, take another (or steal
/// half of someone else's), until the file is complete.
///
/// A connection that fails gives its segment back and waits, longer each time.
/// That only ends the download when no other connection is getting anywhere:
/// a server that allows four at once refuses the other four, and the file
/// still arrives over the four it allows.
async fn worker(shared: Arc<Shared>, id: usize) -> Result<()> {
    let mut failures = 0u32;
    let mut failing_since = Instant::now();
    loop {
        let Some(seg) = shared.claim() else {
            if shared.remaining_bytes() == 0 {
                shared.complete.cancel();
                return Ok(());
            }
            // The rest is too small to share and arriving well. Stay around in
            // case a connection breaks or slows down.
            tokio::select! {
                _ = shared.complete.cancelled() => return Ok(()),
                _ = tokio::time::sleep(Duration::from_millis(100)) => continue,
            }
        };
        let urls = shared.urls.lock().unwrap().clone();
        let conn = shared.pace.open(id, seg.clone(), urls.len(), shared.connections);
        let url = &urls[conn.server()];
        let result = fetch_range(&shared, url, &conn).await;
        shared.pace.close(&conn);
        if conn.received() > 0 {
            failures = 0;
        }
        if seg.remaining() > 0 {
            shared.release(seg);
        }
        let error = match result {
            Ok(End::Finished) => {
                shared.free_slot(SLOT_PAUSE_DONE).await;
                continue;
            }
            Ok(End::HungUp) => {
                shared.free_slot(SLOT_PAUSE).await;
                continue;
            }
            // Too slow next to the others: connect again, right away.
            Ok(End::Replaced) => {
                shared.free_slot(SLOT_PAUSE).await;
                continue;
            }
            Ok(End::ClosedEarly) if conn.received() > 0 => continue,
            Ok(End::ClosedEarly) => anyhow!("The server keeps closing the connection."),
            Err(e) => e,
        };
        if failures == 0 {
            failing_since = Instant::now();
        }
        failures += 1;
        let asked = error.downcast_ref::<Refused>().and_then(|r| r.retry_after);
        shared.pace.rest(conn.server(), asked);
        let others_work = *shared.last_data.lock().unwrap() > failing_since;
        if !others_work && (failures > MAX_RETRIES || asked.is_some_and(|a| a > LONGEST_PAUSE)) {
            return Err(error);
        }
        // Another server can take over at once; the one that failed rests.
        let alternatives = urls.len() > 1 && failures < urls.len() as u32;
        if urls.len() == 1 && error.is::<Refused>() {
            shared.capped.store(true, Ordering::Relaxed);
        }
        let mut wait = Duration::from_millis(250 * 2u64.pow(failures.min(8))).min(MAX_BACKOFF);
        if !others_work {
            wait = wait.min(Duration::from_secs(8));
        }
        tokio::select! {
            _ = shared.complete.cancelled() => return Ok(()),
            _ = tokio::time::sleep(if alternatives { SWITCH_PAUSE } else { wait.max(asked.unwrap_or_default()) }) => {}
        }
    }
}

/// The server answered a range request with something else than the range.
#[derive(Debug)]
struct Refused {
    status: StatusCode,
    /// How long the server asked us to stay away (`Retry-After`, in seconds).
    retry_after: Option<Duration>,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "expected 206 for a range request, got {}", self.status)
    }
}

impl std::error::Error for Refused {}

/// How a connection ended, when it wasn't an error.
enum End {
    /// Its segment is complete, and so was the server's answer: the
    /// connection can carry the next request.
    Finished,
    /// Its segment is complete, but the server had more to send (its tail was
    /// stolen, or another connection got there first).
    HungUp,
    /// The server hung up before the end.
    ClosedEarly,
    /// It crawled, so it was dropped for a new one.
    Replaced,
}

struct LiveConnection<'a>(&'a Progress);

impl<'a> LiveConnection<'a> {
    fn open(progress: &'a Progress) -> Self {
        progress.connections.fetch_add(1, Ordering::Relaxed);
        Self(progress)
    }
}

impl Drop for LiveConnection<'_> {
    fn drop(&mut self) {
        self.0.connections.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Downloads `conn`'s segment from where it stands now, in one request or
/// (with `max_request`) several, one after the other on the same connection.
async fn fetch_range(shared: &Shared, url: &str, conn: &Conn) -> Result<End> {
    let transfer = async {
        loop {
            let (pos, end) = conn.segment.range();
            if pos >= end {
                return Ok(End::Finished);
            }
            let stop = end.min(pos.saturating_add(shared.max_request));
            match fetch_part(shared, url, conn, pos, stop).await? {
                End::Finished => {}
                other => return Ok(other),
            }
        }
    };
    tokio::select! {
        biased;
        r = transfer => r,
        _ = conn.segment.finished() => Ok(End::HungUp),
        _ = conn.replaced() => Ok(End::Replaced),
    }
}

/// One request, for `pos..end` of `conn`'s segment.
async fn fetch_part(shared: &Shared, url: &str, conn: &Conn, pos: u64, end: u64) -> Result<End> {
    let resp = shared
        .client
        .get(url)
        .headers(shared.headers_for(url))
        .header(header::RANGE, format!("bytes={}-{}", pos, end - 1))
        .send()
        .await?;
    if resp.status() != StatusCode::PARTIAL_CONTENT {
        let retry_after = resp.headers().get(header::RETRY_AFTER).and_then(|v| v.to_str().ok()?.trim().parse().ok()).map(Duration::from_secs);
        return Err(Refused { status: resp.status(), retry_after }.into());
    }
    let content_range = resp.headers().get(header::CONTENT_RANGE).and_then(|h| h.to_str().ok()).unwrap_or("");
    if !valid_content_range(content_range, pos, end, shared.progress.total.load(Ordering::Relaxed)) {
        bail!("The server returned an unexpected byte range. The partial file has been kept; retry or download in your browser.");
    }
    // Counted only while data is really flowing: a worker waiting to retry
    // after a refusal is not a connection (it used to be, so the app could say
    // "8 connections" while the server let just one through).
    let _live = LiveConnection::open(&shared.progress);
    let mut body = resp.bytes_stream();
    let mut at = pos;
    while let Some(chunk) = body.next().await {
        let chunk = chunk?;
        shared.limiter.take(chunk.len()).await;
        let more = conn.segment.write_at(&shared.file, at, &chunk)?;
        // Only after the write: on a full disk nothing is getting anywhere.
        conn.add(chunk.len());
        *shared.last_data.lock().unwrap() = Instant::now();
        at += chunk.len() as u64;
        if !more {
            return Ok(if at >= end { End::Finished } else { End::HungUp });
        }
    }
    Ok(if at >= end { End::Finished } else { End::ClosedEarly })
}

fn valid_content_range(value: &str, start: u64, end: u64, total: u64) -> bool {
    let Some(expected_last) = end.checked_sub(1) else { return false };
    let Some((unit, rest)) = value.trim().split_once(' ') else { return false };
    if !unit.eq_ignore_ascii_case("bytes") {
        return false;
    }
    let Some((range, size)) = rest.trim_start().split_once('/') else { return false };
    let Some((first, last)) = range.split_once('-') else { return false };
    first.parse::<u64>() == Ok(start)
        && last.parse::<u64>() == Ok(expected_last)
        && size.parse::<u64>() == Ok(total)
}

/// Moves `part` to `dest` without overwriting an existing entry (including
/// broken symlinks). `hard_link` refuses existing targets atomically on the
/// same filesystem; filesystems without hard links fall back to checking
/// `symlink_metadata` first.
fn move_no_replace(part: &Path, dest: &Path) -> Result<()> {
    const OCCUPIED: &str = "A file already exists at the destination. The downloaded data has been kept in the partial file; move or rename the existing file and retry.";
    match std::fs::hard_link(part, dest) {
        Ok(()) => {
            let _ = std::fs::remove_file(part);
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => bail!("{OCCUPIED}"),
        Err(_) => {
            if std::fs::symlink_metadata(dest).is_ok() {
                bail!("{OCCUPIED}");
            }
            std::fs::rename(part, dest).with_context(|| format!("could not rename to {}", dest.display()))
        }
    }
}

#[cfg(test)]
mod range_response_tests {
    use super::valid_content_range;

    #[test]
    fn requires_the_exact_requested_range_and_total() {
        assert!(valid_content_range("bytes 10-19/100", 10, 20, 100));
        assert!(valid_content_range("Bytes 10-19/100", 10, 20, 100));
        assert!(!valid_content_range("bytes 0-0/100", 0, 0, 100));
        for bad in ["bytes 0-9/100", "bytes 10-20/100", "bytes 10-19/101", "bytes 10-19/*", "garbage"] {
            assert!(!valid_content_range(bad, 10, 20, 100), "{bad}");
        }
    }
}

/// Fallback for servers without range support: one plain sequential stream.
/// Pausing it loses progress, because the server cannot resume.
async fn download_single(
    client: &Client,
    req: &Request,
    remote: &RemoteFile,
    part: &Path,
    progress: Arc<Progress>,
    cancel: CancellationToken,
    limiter: Arc<SpeedLimiter>,
) -> Result<Outcome> {
    let resp = client.get(&remote.url).headers(req.headers.clone()).send().await?.error_for_status()?;
    stream_to_part(resp, part, progress, cancel, limiter).await
}

/// A download that needs a POST: the one response is the file, so it is
/// streamed straight to disk (a second request could be refused).
async fn run_post(
    client: &Client,
    req: &Request,
    post_body: &[u8],
    progress: Arc<Progress>,
    cancel: CancellationToken,
    limiter: Arc<SpeedLimiter>,
) -> Result<Outcome> {
    if let Some(dir) = req.dest.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).with_context(|| format!("could not create {}", dir.display()))?;
    }
    let resp = tokio::select! {
        r = client.post(&req.url).headers(req.headers.clone()).body(post_body.to_vec()).send() => r?.error_for_status()?,
        _ = cancel.cancelled() => return Ok(Outcome::Paused),
    };
    progress.total.store(resp.content_length().unwrap_or(0), Ordering::Relaxed);
    progress.resumable.store(false, Ordering::Relaxed);
    let part = part_path(&req.dest);
    let outcome = stream_to_part(resp, &part, progress, cancel, limiter).await?;
    if outcome == Outcome::Completed {
        if req.dest.exists() {
            std::fs::remove_file(&req.dest)?;
        }
        std::fs::rename(&part, &req.dest).with_context(|| format!("could not rename to {}", req.dest.display()))?;
    }
    Ok(outcome)
}

async fn stream_to_part(
    resp: reqwest::Response,
    part: &Path,
    progress: Arc<Progress>,
    cancel: CancellationToken,
    limiter: Arc<SpeedLimiter>,
) -> Result<Outcome> {
    use std::io::Write;
    let mut file = std::io::BufWriter::new(File::create(part)?);
    let mut body = resp.bytes_stream();
    progress.downloaded.store(0, Ordering::Relaxed);
    progress.connections.store(1, Ordering::Relaxed);
    let result = async {
        loop {
            let chunk = tokio::select! {
                c = body.next() => c,
                _ = cancel.cancelled() => return Ok(Outcome::Paused),
            };
            let Some(chunk) = chunk else { break };
            let chunk = chunk?;
            limiter.take(chunk.len()).await;
            file.write_all(&chunk)?;
            progress.downloaded.fetch_add(chunk.len() as u64, Ordering::Relaxed);
        }
        file.flush()?;
        Ok(Outcome::Completed)
    }
    .await;
    progress.connections.store(0, Ordering::Relaxed);
    result
}

/// Picks a free path for `filename` inside `dir`, adding " (1)", " (2)"...
/// rather than overwriting an existing file. A path with an unfinished
/// `.part` beside it is reused so the download can resume.
pub fn resolve_dest(dir: &Path, filename: &str) -> PathBuf {
    let path = dir.join(filename);
    if !path.exists() || part_path(&path).exists() {
        return path;
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (1..)
        .map(|i| path.with_file_name(format!("{stem} ({i}){ext}")))
        .find(|p| !p.exists() && !part_path(p).exists())
        .unwrap()
}

pub fn part_path(dest: &Path) -> PathBuf {
    append_ext(dest, "part")
}

/// How many pieces of the saved bytes are compared with a new address, and how
/// long each is.
const SAMPLES: u64 = 16;
const SAMPLE_LEN: u64 = 64 * 1024;

/// The pieces to compare: spread evenly over what is on disk, the first and
/// last bytes of it included. All of it when there is little.
fn samples(size: u64, remaining: &[(u64, u64)]) -> Vec<(u64, u64)> {
    let mut missing = remaining.to_vec();
    missing.sort_unstable();
    let mut have = vec![];
    let mut at = 0;
    for (start, end) in missing.into_iter().chain([(size, size)]) {
        if start > at {
            have.push((at, start));
        }
        at = at.max(end);
    }
    let total: u64 = have.iter().map(|(a, b)| b - a).sum();
    let wanted: Vec<(u64, u64)> = if total <= SAMPLES * SAMPLE_LEN {
        vec![(0, total)]
    } else {
        (0..SAMPLES).map(|i| (total - SAMPLE_LEN) * i / (SAMPLES - 1)).map(|a| (a, a + SAMPLE_LEN)).collect()
    };
    // From positions within the saved bytes to positions in the file.
    let mut out = vec![];
    for (from, to) in wanted {
        let mut passed = 0;
        for &(a, b) in &have {
            let (start, end) = (from.max(passed), to.min(passed + (b - a)));
            if start < end {
                out.push((a + start - passed, a + end - passed));
            }
            passed += b - a;
        }
    }
    out
}

/// Whether `url` serves the same bytes as the ones already in `part`. A failure
/// to ask is an error, not a "no".
async fn same_bytes(client: &Client, url: &str, headers: &header::HeaderMap, part: &Path, state: &SavedState) -> Result<bool> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = File::open(part)?;
    for (start, end) in samples(state.size, &state.segments) {
        let mut resp = client.get(url).headers(headers.clone()).header(header::RANGE, format!("bytes={}-{}", start, end - 1)).send().await?;
        if resp.status() != StatusCode::PARTIAL_CONTENT {
            bail!("server returned {} while the saved part was being checked", resp.status());
        }
        let range = resp.headers().get(header::CONTENT_RANGE).and_then(|h| h.to_str().ok()).unwrap_or("");
        if !valid_content_range(range, start, end, state.size) {
            bail!("The server returned an unexpected byte range. The partial file has been kept; retry or download in your browser.");
        }
        let mut saved = vec![0; (end - start) as usize];
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut saved)?;
        let mut got = 0;
        while got < saved.len() {
            let Some(chunk) = resp.chunk().await? else { bail!("the connection ended while the saved part was being checked") };
            let take = chunk.len().min(saved.len() - got);
            if saved[got..got + take] != chunk[..take] {
                return Ok(false);
            }
            got += take;
        }
    }
    Ok(true)
}

/// For a new link nobody chose by hand: true only if enough was saved to tell,
/// and `remote` serves those bytes.
pub async fn saved_bytes_match(client: &Client, remote: &crate::RemoteFile, headers: &header::HeaderMap, dest: &Path) -> bool {
    let Some(state) = SavedState::load(&append_ext(dest, "swiftdl")) else { return false };
    let Some(size) = remote.size else { return false };
    let done = size.saturating_sub(state.segments.iter().map(|(a, b)| b.saturating_sub(*a)).sum());
    if !remote.resumable || !state.fits(size) || done < SAMPLE_LEN {
        return false;
    }
    matches!(same_bytes(client, &remote.url, headers, &part_path(dest), &state).await, Ok(true))
}

/// The still-missing ranges of a paused download, from its resume file.
/// Points a paused download's saved progress at a new address for the same
/// file (a link that expired, or another server). When it resumes, the size has
/// to agree and pieces of what was saved are compared with the new address.
pub fn rebase_saved(dest: &Path, new_url: &str) -> bool {
    let path = append_ext(dest, "swiftdl");
    let Some(mut s) = SavedState::load(&path) else { return false };
    if s.url != new_url {
        s.moved = true;
        s.url = new_url.to_string();
    }
    s.save(&path).is_ok()
}

/// How surely `remote` (a new address) is the same file a paused download
/// saved progress for: `None` if it isn't (or nothing was saved),
/// `Some(true)` if the size and a server validator (ETag or Last-Modified)
/// agree, `Some(false)` if only the size does, which alone is too weak.
pub fn saved_match(dest: &Path, remote: &crate::RemoteFile) -> Option<bool> {
    let s = SavedState::load(&append_ext(dest, "swiftdl"))?;
    let size = remote.size?;
    if s.size != size || !remote.resumable {
        return None;
    }
    let differs = |a: &Option<String>, b: &Option<String>| matches!((a, b), (Some(a), Some(b)) if a != b);
    if differs(&s.etag, &remote.etag) || differs(&s.last_modified, &remote.last_modified) {
        return None;
    }
    let agrees = |a: &Option<String>, b: &Option<String>| matches!((a, b), (Some(a), Some(b)) if a == b);
    Some(agrees(&s.etag, &remote.etag) || agrees(&s.last_modified, &remote.last_modified))
}

pub fn saved_remaining(dest: &Path) -> Option<Vec<(u64, u64)>> {
    SavedState::load(&append_ext(dest, "swiftdl")).map(|s| s.segments)
}

fn append_ext(path: &Path, ext: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".");
    s.push(ext);
    PathBuf::from(s)
}

#[cfg(test)]
mod rebase_tests {
    use super::*;

    #[test]
    fn a_refreshed_link_keeps_its_progress() {
        let dest = std::env::temp_dir().join("swiftdl-rebase-test.bin");
        let state = SavedState { url: "https://x/f?token=old".into(), size: 100, etag: Some("e".into()), last_modified: None, segments: vec![(40, 100)], moved: false };
        state.save(&append_ext(&dest, "swiftdl")).unwrap();
        assert!(!state.matches("https://x/f?token=new", 100, &Some("e".into()), &None), "a different address would start over");
        assert!(rebase_saved(&dest, "https://x/f?token=new"));
        let moved = SavedState::load(&append_ext(&dest, "swiftdl")).unwrap();
        assert!(moved.matches("https://x/f?token=new", 100, &Some("e".into()), &None));
        assert!(!moved.matches("https://x/f?token=new", 101, &Some("e".into()), &None), "a different size still starts over");
        assert_eq!(moved.segments, vec![(40, 100)]);
        assert!(moved.moved, "the bytes are compared when it resumes");
        let _ = std::fs::remove_file(append_ext(&dest, "swiftdl"));
        assert!(!rebase_saved(&dest, "https://x/f"), "nothing saved, nothing to move");
    }

    #[test]
    fn tells_whether_a_new_link_is_the_same_file() {
        let dest = std::env::temp_dir().join("swiftdl-match-test.bin");
        let saved = |etag: Option<&str>| {
            SavedState { url: "https://x/f?t=old".into(), size: 100, etag: etag.map(Into::into), last_modified: None, segments: vec![(40, 100)], moved: false }
                .save(&append_ext(&dest, "swiftdl"))
                .unwrap()
        };
        let remote = |size, etag: Option<&str>| crate::RemoteFile {
            url: "https://x/f?t=new".into(),
            size: Some(size),
            resumable: true,
            filename: "f.bin".into(),
            etag: etag.map(Into::into),
            last_modified: None,
        };
        saved(Some("e1"));
        assert_eq!(saved_match(&dest, &remote(100, Some("e1"))), Some(true));
        assert_eq!(saved_match(&dest, &remote(100, Some("e2"))), None, "a new version of the file");
        assert_eq!(saved_match(&dest, &remote(101, Some("e1"))), None, "a different size");
        assert_eq!(saved_match(&dest, &remote(100, None)), Some(false), "only the size to go on");
        saved(None);
        assert_eq!(saved_match(&dest, &remote(100, Some("e1"))), Some(false));
        let _ = std::fs::remove_file(append_ext(&dest, "swiftdl"));
        assert_eq!(saved_match(&dest, &remote(100, Some("e1"))), None, "nothing saved");
    }
}

#[cfg(test)]
mod mirror_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::sync::atomic::AtomicUsize;

    /// A small server for one file. `total` is the size it claims; `flaky`
    /// makes it fail every request except the first byte (which passes the check).
    fn serve(data: Arc<Vec<u8>>, total: usize, flaky: bool, hits: Arc<AtomicUsize>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (data, hits) = (data.clone(), hits.clone());
                std::thread::spawn(move || {
                    let mut s = stream;
                    let mut buf = [0u8; 2048];
                    let n = s.read(&mut buf).unwrap_or(0);
                    let head = String::from_utf8_lossy(&buf[..n]).to_string();
                    hits.fetch_add(1, Ordering::Relaxed);
                    let range = head.lines().find_map(|l| l.to_lowercase().strip_prefix("range: bytes=").map(str::to_string)).unwrap_or_default();
                    let (a, b) = range.trim().split_once('-').unwrap_or(("0", "0"));
                    let (a, b): (usize, usize) = (a.parse().unwrap_or(0), b.parse().unwrap_or(0));
                    if flaky && a != 0 {
                        let _ = s.write_all(b"HTTP/1.1 500 Oops\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        return;
                    }
                    let end = b.min(data.len() - 1);
                    let body = &data[a.min(end)..=end];
                    let _ = s.write_all(format!("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{end}/{total}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes());
                    let _ = s.write_all(body);
                });
            }
        });
        format!("http://127.0.0.1:{port}/file.bin")
    }

    async fn download(urls: Vec<String>, name: &str) -> Vec<u8> {
        let dest = std::env::temp_dir().join(format!("swiftdl-mirror-{name}-{}.bin", std::process::id()));
        let _ = std::fs::remove_file(&dest);
        let req = Request { url: urls[0].clone(), dest: dest.clone(), max_request: None, connections: 8, headers: Default::default(), restart: true, post_body: None, mirrors: urls[1..].to_vec() };
        let client = build_client().unwrap();
        let out = run(&client, &req, Arc::new(Progress::default()), CancellationToken::new(), Arc::new(SpeedLimiter::new(0))).await.unwrap();
        assert_eq!(out, Outcome::Completed);
        let got = std::fs::read(&dest).unwrap();
        let _ = std::fs::remove_file(&dest);
        got
    }

    #[tokio::test]
    async fn mirrors_share_the_download_and_cover_for_a_failing_one() {
        let data: Arc<Vec<u8>> = Arc::new((0..6_000_000u32).map(|i| (i % 251) as u8).collect());
        let (ha, hb, hc, hd) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let a = serve(data.clone(), data.len(), false, ha.clone());
        let b = serve(data.clone(), data.len(), false, hb.clone());
        // Same bytes but it claims another size: must be left out.
        let wrong = serve(data.clone(), data.len() + 5, false, hc.clone());
        // Passes the check, then fails every real request.
        let flaky = serve(data.clone(), data.len(), true, hd.clone());

        let got = download(vec![a, b, wrong, flaky], "all").await;
        assert!(got == *data, "the file must come out byte for byte");
        assert!(ha.load(Ordering::Relaxed) > 1 && hb.load(Ordering::Relaxed) > 1, "both good mirrors carried parts");
        assert_eq!(hc.load(Ordering::Relaxed), 1, "a mirror with the wrong size is only asked once, for the check");
    }
    #[tokio::test]
    async fn never_asks_for_more_than_allowed_at_once() {
        let data: Arc<Vec<u8>> = Arc::new((0..5_000_000u32).map(|i| (i % 251) as u8).collect());
        let hits = Arc::new(AtomicUsize::new(0));
        let url = serve(data.clone(), data.len(), false, hits.clone());
        let dest = std::env::temp_dir().join(format!("swiftdl-parts-{}.bin", std::process::id()));
        let req = Request { url, dest: dest.clone(), max_request: Some(500_000), connections: 2, headers: Default::default(), restart: true, post_body: None, mirrors: vec![] };
        let out = run(&build_client().unwrap(), &req, Arc::new(Progress::default()), CancellationToken::new(), Arc::new(SpeedLimiter::new(0))).await.unwrap();
        assert_eq!(out, Outcome::Completed);
        assert!(std::fs::read(&dest).unwrap() == *data);
        assert!(hits.load(Ordering::Relaxed) >= 11, "5 MB in parts of 0.5 MB, and the check");
        let _ = std::fs::remove_file(dest);
    }

    #[tokio::test]
    async fn completion_does_not_overwrite_an_existing_file() {
        let data: Arc<Vec<u8>> = Arc::new(vec![42; 10000]);
        let hits = Arc::new(AtomicUsize::new(0));
        let url = serve(data.clone(), data.len(), false, hits.clone());
        let dest = std::env::temp_dir().join(format!("swiftdl-conflict-{}.bin", std::process::id()));
        let part = part_path(&dest);
        let state_path = append_ext(&dest, "swiftdl");
        std::fs::write(&dest, b"existing").unwrap();
        let req = Request { url, dest: dest.clone(), max_request: None, connections: 2, headers: Default::default(), restart: true, post_body: None, mirrors: vec![] };
        let client = build_client().unwrap();
        let result = run(&client, &req, Arc::new(Progress::default()), CancellationToken::new(), Arc::new(SpeedLimiter::new(0))).await;
        assert!(result.is_err());
        assert_eq!(std::fs::read(&dest).unwrap(), b"existing");
        assert_eq!(std::fs::read(&part).unwrap(), *data);

        // Moving the conflicting file and retrying finishes without re-downloading ranges.
        std::fs::remove_file(&dest).unwrap();
        let before_retry = hits.load(Ordering::Relaxed);
        let retry = Request { restart: false, ..req };
        let out = run(&client, &retry, Arc::new(Progress::default()), CancellationToken::new(), Arc::new(SpeedLimiter::new(0))).await.unwrap();
        assert_eq!(out, Outcome::Completed);
        assert_eq!(std::fs::read(&dest).unwrap(), *data);
        assert_eq!(hits.load(Ordering::Relaxed), before_retry + 1, "only probes once on retry");
        let _ = std::fs::remove_file(dest);
        let _ = std::fs::remove_file(part);
        let _ = std::fs::remove_file(state_path);
    }

    #[tokio::test]
    async fn carries_on_from_another_server_only_with_the_same_bytes() {
        let data: Arc<Vec<u8>> = Arc::new((0..3_000_000u32).map(|i| (i % 251) as u8).collect());
        let mut other = (*data).clone();
        other[0] ^= 1;
        let hits = Arc::new(AtomicUsize::new(0));
        let same = serve(data.clone(), data.len(), false, hits.clone());
        let changed = serve(Arc::new(other), data.len(), false, hits.clone());
        let dest = std::env::temp_dir().join(format!("swiftdl-move-{}.bin", std::process::id()));
        let (part, state_path) = (part_path(&dest), append_ext(&dest, "swiftdl"));
        let mut partial = vec![0; data.len()];
        partial[..2_000_000].copy_from_slice(&data[..2_000_000]);
        std::fs::write(&part, &partial).unwrap();
        SavedState { url: "http://gone.invalid/file.bin".into(), size: data.len() as u64, etag: Some("first-server".into()), last_modified: None, segments: vec![(2_000_000, data.len() as u64)], moved: false }
            .save(&state_path)
            .unwrap();
        let client = build_client().unwrap();
        let remote = probe(&client, &changed, &Default::default()).await.unwrap();
        assert!(!saved_bytes_match(&client, &remote, &Default::default(), &dest).await);
        let remote = probe(&client, &same, &Default::default()).await.unwrap();
        assert!(saved_bytes_match(&client, &remote, &Default::default(), &dest).await);

        let ask = |url: &str| Request { url: url.to_string(), dest: dest.clone(), max_request: None, connections: 2, headers: Default::default(), restart: false, post_body: None, mirrors: vec![] };
        let go = |req: Request| {
            let client = client.clone();
            async move { run(&client, &req, Arc::new(Progress::default()), CancellationToken::new(), Arc::new(SpeedLimiter::new(0))).await }
        };
        assert!(rebase_saved(&dest, &changed));
        let refused = go(ask(&changed)).await.unwrap_err().to_string();
        assert!(refused.contains("no longer matches"), "{refused}");
        assert_eq!(std::fs::read(&part).unwrap(), partial, "nothing was touched");

        assert!(rebase_saved(&dest, &same));
        assert_eq!(go(ask(&same)).await.unwrap(), Outcome::Completed);
        assert!(std::fs::read(&dest).unwrap() == *data);
        let _ = std::fs::remove_file(dest);
    }

    #[test]
    fn samples_cover_the_saved_bytes_only() {
        assert_eq!(samples(100, &[(40, 100)]), vec![(0, 40)]);
        assert_eq!(samples(100, &[(0, 100)]), vec![]);
        let size = 10_000_000;
        let got = samples(size, &[(1_000_000, 5_000_000), (6_000_000, size)]);
        assert_eq!(got.first().unwrap().0, 0);
        assert_eq!(got.last().unwrap().1, 6_000_000);
        assert!(got.iter().all(|&(a, b)| a < b && (b <= 1_000_000 || (a >= 5_000_000 && b <= 6_000_000))));
        assert_eq!(got.iter().map(|(a, b)| b - a).sum::<u64>(), SAMPLES * SAMPLE_LEN);
    }

    #[tokio::test]
    async fn resumes_saved_bytes_and_preserves_mismatched_progress() {
        let data: Arc<Vec<u8>> = Arc::new((0..10000u32).map(|i| (i % 251) as u8).collect());
        let url = serve(data.clone(), data.len(), false, Arc::new(AtomicUsize::new(0)));
        let dest = std::env::temp_dir().join(format!("swiftdl-resume-{}.bin", std::process::id()));
        let part = part_path(&dest);
        let state_path = append_ext(&dest, "swiftdl");
        let mut partial = vec![0; data.len()];
        partial[..4000].copy_from_slice(&data[..4000]);
        std::fs::write(&part, &partial).unwrap();
        SavedState { url: url.clone(), size: data.len() as u64, etag: None, last_modified: None, segments: vec![(4000, data.len() as u64)], moved: false }.save(&state_path).unwrap();
        let req = Request { url: url.clone(), dest: dest.clone(), max_request: None, connections: 2, headers: Default::default(), restart: false, post_body: None, mirrors: vec![] };
        let client = build_client().unwrap();
        let outcome = run(&client, &req, Arc::new(Progress::default()), CancellationToken::new(), Arc::new(SpeedLimiter::new(0))).await.unwrap();
        assert_eq!(outcome, Outcome::Completed);
        assert_eq!(std::fs::read(&dest).unwrap(), *data);

        std::fs::write(&part, &partial).unwrap();
        SavedState { url: url.clone(), size: data.len() as u64, etag: Some("old-version".into()), last_modified: None, segments: vec![(4000, data.len() as u64)], moved: false }.save(&state_path).unwrap();
        let result = run(&client, &req, Arc::new(Progress::default()), CancellationToken::new(), Arc::new(SpeedLimiter::new(0))).await;
        assert!(result.is_err());
        assert_eq!(std::fs::read(&part).unwrap(), partial);

        // Explicit restart recovers cleanly from mismatched saved progress.
        let _ = std::fs::remove_file(&dest);
        let restart_req = Request { restart: true, ..req };
        let outcome = run(&client, &restart_req, Arc::new(Progress::default()), CancellationToken::new(), Arc::new(SpeedLimiter::new(0))).await.unwrap();
        assert_eq!(outcome, Outcome::Completed);
        assert_eq!(std::fs::read(&dest).unwrap(), *data);
        let _ = std::fs::remove_file(dest);
        let _ = std::fs::remove_file(part);
        let _ = std::fs::remove_file(state_path);
    }
}

#[cfg(test)]
mod socks_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::sync::atomic::AtomicUsize;

    fn web() -> u16 {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut s in listener.incoming().flatten() {
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf);
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi");
            }
        });
        port
    }

    /// A bare SOCKS5 server (no login, CONNECT only) that counts what it carries.
    fn socks(hits: Arc<AtomicUsize>) -> u16 {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut client in listener.incoming().flatten() {
                let hits = hits.clone();
                std::thread::spawn(move || {
                    let mut b = [0u8; 300];
                    client.read_exact(&mut b[..2]).unwrap();
                    let n = b[1] as usize;
                    client.read_exact(&mut b[..n]).unwrap();
                    client.write_all(&[5, 0]).unwrap();
                    client.read_exact(&mut b[..4]).unwrap();
                    let host = match b[3] {
                        1 => {
                            client.read_exact(&mut b[..4]).unwrap();
                            format!("{}.{}.{}.{}", b[0], b[1], b[2], b[3])
                        }
                        3 => {
                            client.read_exact(&mut b[..1]).unwrap();
                            let len = b[0] as usize;
                            client.read_exact(&mut b[..len]).unwrap();
                            String::from_utf8_lossy(&b[..len]).into_owned()
                        }
                        _ => return,
                    };
                    client.read_exact(&mut b[..2]).unwrap();
                    let port = u16::from_be_bytes([b[0], b[1]]);
                    let Ok(target) = TcpStream::connect((host.as_str(), port)) else { return };
                    client.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
                    hits.fetch_add(1, Ordering::Relaxed);
                    let (mut c2, mut t2) = (client.try_clone().unwrap(), target.try_clone().unwrap());
                    std::thread::spawn(move || { let _ = std::io::copy(&mut c2, &mut t2); });
                    let mut target = target;
                    let _ = std::io::copy(&mut target, &mut client);
                });
            }
        });
        port
    }

    #[tokio::test]
    async fn downloads_through_a_socks5_proxy() {
        let target = web();
        let hits = Arc::new(AtomicUsize::new(0));
        let proxy = socks(hits.clone());
        let client = build_client_opts(&format!("socks5h://127.0.0.1:{proxy}"), "").unwrap();
        let body = client.get(format!("http://localhost:{target}/")).send().await.unwrap().text().await.unwrap();
        assert_eq!(body, "hi");
        assert!(hits.load(Ordering::Relaxed) >= 1, "the request went through the proxy");
    }
}

#[cfg(test)]
mod uneven_server_tests {
    use super::*;
    use std::io::{Read, Write};

    /// What the server does with one request: `(tcp connection number,
    /// request number, downloads running)`.
    type Rule = fn(usize, usize, usize) -> Reply;

    enum Reply {
        /// Send the range at this many bytes per second.
        Send(u64),
        Refuse(&'static str),
    }

    struct Server {
        url: String,
        tcp: Arc<AtomicUsize>,
    }

    fn serve(data: Arc<Vec<u8>>, rule: Rule) -> Server {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}/f.bin", listener.local_addr().unwrap().port());
        let tcp = Arc::new(AtomicUsize::new(0));
        let (count, requests, active) = (tcp.clone(), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        std::thread::spawn(move || {
            for mut s in listener.incoming().flatten() {
                let nth = count.fetch_add(1, Ordering::SeqCst);
                let (data, requests, active) = (data.clone(), requests.clone(), active.clone());
                std::thread::spawn(move || {
                    let mut buf = [0u8; 4096];
                    while let Ok(n) = s.read(&mut buf)
                        && n > 0
                    {
                        let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
                        let range = req.split("range: bytes=").nth(1).unwrap().split("\r\n").next().unwrap();
                        let (a, b) = range.split_once('-').unwrap();
                        let (a, b): (usize, usize) = (a.parse().unwrap(), b.parse().unwrap());
                        let probe = b == 0;
                        let reply = if probe {
                            Reply::Send(u64::MAX)
                        } else {
                            rule(nth, requests.fetch_add(1, Ordering::SeqCst), active.load(Ordering::SeqCst))
                        };
                        let rate = match reply {
                            Reply::Send(rate) => rate,
                            Reply::Refuse(head) => {
                                if s.write_all(format!("HTTP/1.1 {head}\r\nContent-Length: 0\r\n\r\n").as_bytes()).is_err() {
                                    return;
                                }
                                continue;
                            }
                        };
                        active.fetch_add(1, Ordering::SeqCst);
                        let head = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{b}/{}\r\nContent-Length: {}\r\n\r\n",
                            data.len(),
                            b - a + 1
                        );
                        let mut ok = s.write_all(head.as_bytes()).is_ok();
                        let step = (rate / 20).clamp(1, 64 * 1024) as usize;
                        for part in data[a..=b].chunks(step) {
                            ok = ok && s.write_all(part).is_ok();
                            if !ok {
                                break;
                            }
                            if rate != u64::MAX {
                                std::thread::sleep(Duration::from_secs_f64(part.len() as f64 / rate as f64));
                            }
                        }
                        active.fetch_sub(1, Ordering::SeqCst);
                        if !ok {
                            return;
                        }
                    }
                });
            }
        });
        Server { url, tcp }
    }

    fn pattern(size: usize) -> Arc<Vec<u8>> {
        Arc::new((0..size).map(|i| (i * 31 % 251) as u8).collect())
    }

    async fn get(url: &str, name: &str, connections: usize, mirrors: Vec<String>) -> (Result<Outcome>, Vec<u8>, Duration) {
        let dir = std::env::temp_dir().join(format!("swiftdl-uneven-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let req = Request { url: url.into(), dest: dir.join("f.bin"), max_request: None, connections, headers: header::HeaderMap::new(), restart: true, post_body: None, mirrors };
        let started = Instant::now();
        let outcome = run(&build_client().unwrap(), &req, Arc::new(Progress::default()), CancellationToken::new(), Arc::new(SpeedLimiter::new(0))).await;
        let took = started.elapsed();
        let got = std::fs::read(&req.dest).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        (outcome, got, took)
    }

    #[tokio::test]
    async fn refused_connections_do_not_fail_the_download() {
        static REFUSED: AtomicUsize = AtomicUsize::new(0);
        // Two at a time, and the rest are told to come back in 30 seconds.
        fn rule(_: usize, _: usize, active: usize) -> Reply {
            if active < 2 {
                return Reply::Send(4 << 20);
            }
            REFUSED.fetch_add(1, Ordering::SeqCst);
            Reply::Refuse("503 Service Unavailable\r\nRetry-After: 30")
        }
        let data = pattern(16 << 20);
        let server = serve(data.clone(), rule);
        let (outcome, got, took) = get(&server.url, "cap", 8, vec![]).await;
        assert_eq!(outcome.unwrap(), Outcome::Completed);
        assert!(got == *data, "file is wrong");
        assert!(took < Duration::from_secs(20), "waited for the refused connections: {took:?}");
        let refused = REFUSED.load(Ordering::SeqCst);
        assert!((1..=8).contains(&refused), "Retry-After was ignored: {refused} refusals");
    }

    #[tokio::test]
    async fn a_server_that_refuses_everything_for_long_says_so() {
        fn rule(_: usize, _: usize, _: usize) -> Reply {
            Reply::Refuse("429 Too Many Requests\r\nRetry-After: 3600")
        }
        let server = serve(pattern(4 << 20), rule);
        let (outcome, _, took) = get(&server.url, "busy", 4, vec![]).await;
        assert!(format!("{:#}", outcome.unwrap_err()).contains("429"));
        assert!(took < Duration::from_secs(10));
    }

    #[tokio::test]
    async fn a_crawling_connection_does_not_hold_up_the_end() {
        static CRAWLED: AtomicBool = AtomicBool::new(false);
        // The first range request gets 2 KB/s: its 1 MB would take 8 minutes.
        fn rule(_: usize, request: usize, _: usize) -> Reply {
            if request == 0 {
                CRAWLED.store(true, Ordering::SeqCst);
                return Reply::Send(2 << 10);
            }
            Reply::Send(8 << 20)
        }
        let data = pattern(4 << 20);
        let server = serve(data.clone(), rule);
        let (outcome, got, took) = get(&server.url, "crawl", 4, vec![]).await;
        assert_eq!(outcome.unwrap(), Outcome::Completed);
        assert!(CRAWLED.load(Ordering::SeqCst));
        assert!(got == *data, "file is wrong");
        assert!(took < Duration::from_secs(15), "{took:?}");
    }

    #[test]
    fn mirrors_never_get_cookies() {
        let mut headers = header::HeaderMap::new();
        for name in [header::COOKIE, header::AUTHORIZATION, header::REFERER, header::USER_AGENT] {
            headers.insert(name, "x".parse().unwrap());
        }
        let trusted = [host("https://site.example/f"), host("https://cdn.example/f")];
        assert_eq!(headers_for(&headers, &trusted, "https://cdn.example/f").len(), 4);
        let elsewhere = headers_for(&headers, &trusted, "https://mirror.example/f");
        assert_eq!(elsewhere.keys().collect::<Vec<_>>(), [header::USER_AGENT]);
        assert_eq!(headers_for(&headers, &[None, None], "not an address").len(), 1);
    }

    #[tokio::test]
    async fn the_probe_s_connection_is_used_again() {
        fn rule(_: usize, _: usize, _: usize) -> Reply {
            Reply::Send(u64::MAX)
        }
        let data = pattern(100_000);
        let server = serve(data.clone(), rule);
        let (outcome, got, _) = get(&server.url, "reuse", 8, vec![]).await;
        assert_eq!(outcome.unwrap(), Outcome::Completed);
        assert!(got == *data);
        assert_eq!(server.tcp.load(Ordering::SeqCst), 1, "a small file needs one connection in all");
    }

    #[tokio::test]
    async fn a_dead_mirror_does_not_delay_the_start() {
        fn rule(_: usize, _: usize, _: usize) -> Reply {
            Reply::Send(u64::MAX)
        }
        // Accepts connections (the system does) but never answers.
        let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mirror = format!("http://{}/f.bin", dead.local_addr().unwrap());
        let data = pattern(1 << 20);
        let server = serve(data.clone(), rule);
        let (outcome, got, took) = get(&server.url, "dead-mirror", 2, vec![mirror]).await;
        assert_eq!(outcome.unwrap(), Outcome::Completed);
        assert!(got == *data);
        assert!(took < Duration::from_secs(5), "{took:?}");
    }
}
