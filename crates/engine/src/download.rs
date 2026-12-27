//! The download engine: runs N connections in parallel, writes every chunk
//! straight to its final offset, and keeps every connection busy until the
//! very end by splitting the largest unfinished segment whenever one frees up.

use crate::limiter::SpeedLimiter;
use crate::probe::{RemoteFile, probe};
use crate::segment::{Segment, initial_segments};
use crate::state::SavedState;
use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use reqwest::{Client, StatusCode, header};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

/// Never split a segment into halves smaller than this; a new connection's
/// handshake costs more than it saves below ~512 KiB.
const MIN_SPLIT_HALF: u64 = 512 * 1024;
const MAX_RETRIES: u32 = 8;
/// The first wait after a refused or dropped part; it doubles from here.
const BACKOFF_MS: u64 = if cfg!(test) { 1 } else { 250 };
const SAVE_EVERY: Duration = Duration::from_secs(1);

pub struct Request {
    pub url: String,
    /// Final file path. `<dest>.part` and `<dest>.swiftdl` live beside it
    /// until the download completes.
    pub dest: PathBuf,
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
    urls: Vec<String>,
    headers: header::HeaderMap,
    file: File,
    table: Mutex<Table>,
    progress: Arc<Progress>,
    limiter: Arc<SpeedLimiter>,
}

struct Table {
    segments: Vec<Arc<Segment>>,
    /// Segments before this index have been handed to a worker.
    next: usize,
    /// Segments given back by a connection the server wouldn't serve.
    returned: Vec<Arc<Segment>>,
    /// Workers still looking for work.
    active: usize,
}

impl Shared {
    /// Hands a worker its next job: an unclaimed segment if any are left,
    /// otherwise the back half of whichever segment has the most left.
    fn claim(&self) -> Option<Arc<Segment>> {
        let mut t = self.table.lock().unwrap();
        while let Some(seg) = t.returned.pop() {
            if seg.remaining() > 0 {
                return Some(seg);
            }
        }
        while t.next < t.segments.len() {
            let seg = t.segments[t.next].clone();
            t.next += 1;
            if seg.remaining() > 0 {
                return Some(seg);
            }
        }
        let stolen = t.segments.iter().max_by_key(|s| s.remaining()).and_then(|s| s.split(MIN_SPLIT_HALF));
        let Some(stolen) = stolen.map(Arc::new) else {
            t.active -= 1; // nothing left for this worker
            return None;
        };
        t.segments.push(stolen.clone());
        t.next = t.segments.len();
        Some(stolen)
    }

    /// Some servers allow only so many connections and refuse the rest. A
    /// refused worker bows out while others are receiving, leaving its segment
    /// for them; `false` when nothing else is getting through.
    fn give_up(&self, seg: &Arc<Segment>) -> bool {
        let mut t = self.table.lock().unwrap();
        if t.active < 2 || self.progress.connections.load(Ordering::Relaxed) == 0 {
            return false;
        }
        t.active -= 1;
        t.returned.push(seg.clone());
        true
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
        if !state.matches(&req.url, size, &remote.etag, &remote.last_modified) || std::fs::metadata(part)?.len() != size {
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
            // Reserve the full size up front so segments can write anywhere
            // and there is no join step at the end.
            file.set_len(size).context("not enough disk space?")?;
            (file, initial_segments(size, req.connections))
        }
    };

    let mut urls = vec![remote.url.clone()];
    urls.extend(usable_mirrors(&client, req, size).await);
    let shared = Arc::new(Shared {
        client,
        urls,
        headers: req.headers.clone(),
        file,
        table: Mutex::new(Table {
            segments: ranges.into_iter().map(|(p, e)| Arc::new(Segment::new(p, e))).collect(),
            next: 0,
            returned: vec![],
            active: req.connections.max(1),
        }),
        progress: progress.clone(),
        limiter,
    });
    shared.publish(size);

    let save = {
        let meta = SavedState {
            url: req.url.clone(),
            size,
            etag: remote.etag.clone(),
            last_modified: remote.last_modified.clone(),
            segments: vec![],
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
                if n.is_multiple_of(SAVE_EVERY.as_millis() as u64 / 250) {
                    let _ = save();
                }
                n += 1;
            }
        })
    };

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
            save()?;
            Ok(Outcome::Completed)
        }
        Ok(true) => bail!("workers finished but data is missing (this is a bug)"),
        Ok(false) => {
            save()?;
            Ok(Outcome::Paused)
        }
        Err(e) => {
            save()?;
            Err(e)
        }
    }
}

/// The mirrors that really hold this file: they answer, allow byte ranges and
/// report the same size.
async fn usable_mirrors(client: &Client, req: &Request, size: u64) -> Vec<String> {
    let checks = req.mirrors.iter().map(|m| async move {
        let r = tokio::time::timeout(Duration::from_secs(10), probe(client, m, &req.headers)).await.ok()?.ok()?;
        (r.resumable && r.size == Some(size)).then_some(r.url)
    });
    futures_util::future::join_all(checks).await.into_iter().flatten().collect()
}

/// One connection's life: take a segment, download it, take another (or
/// steal half of someone else's), until there is nothing worth taking.
async fn worker(shared: Arc<Shared>, id: usize) -> Result<()> {
    while let Some(seg) = shared.claim() {
        if let Err(e) = download_segment(&shared, &seg, id).await {
            return if shared.give_up(&seg) { Ok(()) } else { Err(e) };
        }
    }
    Ok(())
}

/// Downloads one segment, reconnecting from where it left off on errors.
/// The retry counter resets whenever an attempt makes progress, so only a
/// connection that is truly stuck gives up.
async fn download_segment(shared: &Shared, seg: &Segment, id: usize) -> Result<()> {
    let mut failures = 0u32;
    loop {
        let (pos, end) = seg.range();
        if pos >= end {
            return Ok(());
        }
        // Each connection has its own server; after a failure, the next one.
        let url = &shared.urls[(id + failures as usize) % shared.urls.len()];
        let result = fetch_range(shared, url, seg, pos, end).await;
        let progressed = seg.range().0 > pos;
        if progressed {
            failures = 0;
        }
        match result {
            Ok(()) if progressed => continue,
            // Server closed the stream early without sending anything.
            Ok(()) => {
                failures += 1;
                if failures > MAX_RETRIES {
                    bail!("server keeps closing the connection at byte {pos}");
                }
            }
            Err(e) => {
                failures += 1;
                if failures > MAX_RETRIES {
                    return Err(e);
                }
            }
        }
        let backoff = Duration::from_millis(BACKOFF_MS * 2u64.pow(failures.min(5)));
        tokio::time::sleep(backoff).await;
    }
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

async fn fetch_range(shared: &Shared, url: &str, seg: &Segment, pos: u64, end: u64) -> Result<()> {
    let resp = shared
        .client
        .get(url)
        .headers(shared.headers.clone())
        .header(header::RANGE, format!("bytes={}-{}", pos, end - 1))
        .send()
        .await?;
    if resp.status() != StatusCode::PARTIAL_CONTENT {
        bail!("expected 206 for a range request, got {}", resp.status());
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
    while let Some(chunk) = body.next().await {
        let chunk = chunk?;
        shared.limiter.take(chunk.len()).await;
        if !seg.write(&shared.file, &chunk)? {
            break; // segment complete (or its tail was stolen): hang up
        }
    }
    Ok(())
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

/// The still-missing ranges of a paused download, from its resume file.
/// Points a paused download's saved progress at a new address for the same
/// file (a link that expired and was replaced). The size and the server's
/// validators are still checked when it resumes, so a different file starts over.
pub fn rebase_saved(dest: &Path, new_url: &str) -> bool {
    let path = append_ext(dest, "swiftdl");
    let Some(mut s) = SavedState::load(&path) else { return false };
    s.url = new_url.to_string();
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
        let state = SavedState { url: "https://x/f?token=old".into(), size: 100, etag: Some("e".into()), last_modified: None, segments: vec![(40, 100)] };
        state.save(&append_ext(&dest, "swiftdl")).unwrap();
        assert!(!state.matches("https://x/f?token=new", 100, &Some("e".into()), &None), "a different address would start over");
        assert!(rebase_saved(&dest, "https://x/f?token=new"));
        let moved = SavedState::load(&append_ext(&dest, "swiftdl")).unwrap();
        assert!(moved.matches("https://x/f?token=new", 100, &Some("e".into()), &None));
        assert!(!moved.matches("https://x/f?token=new", 101, &Some("e".into()), &None), "a different size still starts over");
        assert_eq!(moved.segments, vec![(40, 100)]);
        let _ = std::fs::remove_file(append_ext(&dest, "swiftdl"));
        assert!(!rebase_saved(&dest, "https://x/f"), "nothing saved, nothing to move");
    }

    #[test]
    fn tells_whether_a_new_link_is_the_same_file() {
        let dest = std::env::temp_dir().join("swiftdl-match-test.bin");
        let saved = |etag: Option<&str>| {
            SavedState { url: "https://x/f?t=old".into(), size: 100, etag: etag.map(Into::into), last_modified: None, segments: vec![(40, 100)] }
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
        let req = Request { url: urls[0].clone(), dest: dest.clone(), connections: 4, headers: Default::default(), restart: true, post_body: None, mirrors: urls[1..].to_vec() };
        let client = build_client().unwrap();
        let out = run(&client, &req, Arc::new(Progress::default()), CancellationToken::new(), Arc::new(SpeedLimiter::new(0))).await.unwrap();
        assert_eq!(out, Outcome::Completed);
        let got = std::fs::read(&dest).unwrap();
        let _ = std::fs::remove_file(&dest);
        got
    }

    #[tokio::test]
    async fn mirrors_share_the_download_and_cover_for_a_failing_one() {
        let data: Arc<Vec<u8>> = Arc::new((0..2_000_000u32).map(|i| (i % 251) as u8).collect());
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
    /// Serves one range at a time and refuses the others, like a file host
    /// that limits connections.
    fn serve_one_at_a_time(data: Arc<Vec<u8>>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let busy = Arc::new(AtomicUsize::new(0));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (data, busy) = (data.clone(), busy.clone());
                std::thread::spawn(move || {
                    let mut s = stream;
                    let mut buf = [0u8; 2048];
                    let n = s.read(&mut buf).unwrap_or(0);
                    let head = String::from_utf8_lossy(&buf[..n]).to_lowercase();
                    let range = head.lines().find_map(|l| l.strip_prefix("range: bytes=")).unwrap_or("0-0");
                    let (a, b) = range.trim().split_once('-').unwrap_or(("0", "0"));
                    let (a, b): (usize, usize) = (a.parse().unwrap_or(0), b.parse().unwrap_or(0));
                    let end = b.min(data.len() - 1);
                    let probe = end == 0;
                    if !probe && busy.compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst).is_err() {
                        let _ = s.write_all(b"HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        return;
                    }
                    let body = &data[a.min(end)..=end];
                    let _ = s.write_all(format!("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", data.len(), body.len()).as_bytes());
                    let _ = s.write_all(&body[..body.len() / 2]);
                    // Long enough for the refused connections to run out of tries.
                    if !probe {
                        std::thread::sleep(std::time::Duration::from_millis(600));
                    }
                    let _ = s.write_all(&body[body.len() / 2..]);
                    if !probe {
                        busy.store(0, Ordering::SeqCst);
                    }
                });
            }
        });
        format!("http://127.0.0.1:{port}/file.bin")
    }

    #[tokio::test]
    async fn finishes_when_the_server_allows_only_one_connection() {
        let data: Arc<Vec<u8>> = Arc::new((0..4_000_000u32).map(|i| (i % 251) as u8).collect());
        let got = download(vec![serve_one_at_a_time(data.clone())], "one").await;
        assert!(got == *data, "the file must come out byte for byte");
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
        let req = Request { url, dest: dest.clone(), connections: 2, headers: Default::default(), restart: true, mirrors: vec![], post_body: None };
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
    async fn resumes_saved_bytes_and_preserves_mismatched_progress() {
        let data: Arc<Vec<u8>> = Arc::new((0..10000u32).map(|i| (i % 251) as u8).collect());
        let url = serve(data.clone(), data.len(), false, Arc::new(AtomicUsize::new(0)));
        let dest = std::env::temp_dir().join(format!("swiftdl-resume-{}.bin", std::process::id()));
        let part = part_path(&dest);
        let state_path = append_ext(&dest, "swiftdl");
        let mut partial = vec![0; data.len()];
        partial[..4000].copy_from_slice(&data[..4000]);
        std::fs::write(&part, &partial).unwrap();
        SavedState { url: url.clone(), size: data.len() as u64, etag: None, last_modified: None, segments: vec![(4000, data.len() as u64)] }.save(&state_path).unwrap();
        let req = Request { url: url.clone(), dest: dest.clone(), connections: 2, headers: Default::default(), restart: false, mirrors: vec![], post_body: None };
        let client = build_client().unwrap();
        let outcome = run(&client, &req, Arc::new(Progress::default()), CancellationToken::new(), Arc::new(SpeedLimiter::new(0))).await.unwrap();
        assert_eq!(outcome, Outcome::Completed);
        assert_eq!(std::fs::read(&dest).unwrap(), *data);

        std::fs::write(&part, &partial).unwrap();
        SavedState { url: url.clone(), size: data.len() as u64, etag: Some("old-version".into()), last_modified: None, segments: vec![(4000, data.len() as u64)] }.save(&state_path).unwrap();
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
