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
use librqbit::file_info::FileInfo;
use librqbit::storage::filesystem::{FilesystemStorage, FilesystemStorageFactory};
use librqbit::storage::{BoxStorageFactory, StorageFactory, StorageFactoryExt, TorrentStorage};
use librqbit::{ManagedTorrentShared, TorrentMetadata};
use std::collections::{BTreeSet, HashSet};
use std::io::IoSlice;
use std::num::NonZeroU32;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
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

#[derive(Clone, Debug, PartialEq, Serialize, serde::Deserialize)]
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
    /// The path the list shows: the file itself, or for a torrent with
    /// several files the folder that holds them.
    pub dest: PathBuf,
    /// Indexes of the files to download; empty means all of them.
    pub files: Vec<usize>,
    /// Priority by file index (see `Item::torrent_prio`); empty = all equal.
    pub prio: Vec<i8>,
    pub seed: Seed,
    /// Filled in while it runs.
    pub report: Reports,
}

/// What a running torrent tells the download list.
#[derive(Default)]
pub struct Report {
    /// The files it writes, by full path, so removing it can delete those and
    /// nothing else.
    pub saved: Vec<PathBuf>,
    /// How far each chosen file has got.
    pub files: Vec<FileProgress>,
    /// Its file or folder, which can differ from the name asked for.
    pub path: Option<PathBuf>,
    /// What the torrent holds, once known.
    pub meta: Option<Meta>,
    /// Who it is connected to.
    pub peers: Vec<Peer>,
    /// How many peers it has heard of.
    pub seen: usize,
    /// New files and priorities, asked for while it runs.
    pub choice: Option<(Vec<usize>, Vec<i8>)>,
}

/// What a torrent says about itself; kept in the list so it can be shown while
/// the download is stopped.
#[derive(Clone, Debug, Default, PartialEq, Serialize, serde::Deserialize)]
pub struct Meta {
    /// Every file, chosen or not.
    pub files: Vec<TorrentFile>,
    /// Tracker addresses. The engine doesn't say whether each one answers.
    pub trackers: Vec<String>,
    /// The info hash, in hex.
    pub hash: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Peer {
    pub address: String,
    /// The program it says it is; empty if it doesn't say.
    pub client: String,
    /// Bytes a second, from and to it.
    pub down: f64,
    pub up: f64,
}

/// The most peers listed, busiest first.
const PEERS: usize = 100;

/// The chosen files by index, spelled out when "all" was written as empty.
fn every(chosen: &[usize], count: usize) -> Vec<usize> {
    if chosen.is_empty() { (0..count).collect() } else { chosen.iter().copied().filter(|i| *i < count).collect() }
}

/// The bytes the chosen files already have.
fn done_of(chosen: &[usize], done: &[u64]) -> u64 {
    every(chosen, done.len()).iter().filter_map(|i| done.get(*i)).sum()
}

/// The first priority group that still has something to download, else the last.
fn reached(groups: &[Vec<usize>], sizes: &[(String, u64)], done: &[u64]) -> usize {
    let unfinished = |i: &usize| done.get(*i).copied().unwrap_or(0) < sizes.get(*i).map_or(0, |f| f.1);
    groups.iter().position(|g| g.iter().any(unfinished)).unwrap_or(groups.len().saturating_sub(1))
}

pub type Reports = Arc<Mutex<Report>>;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FileProgress {
    /// The path inside the torrent, with `/` between folders.
    pub name: String,
    pub size: u64,
    pub done: u64,
}

/// The progress of the chosen files; `done` is by file index, as the engine
/// counts it.
fn chosen_progress(files: &[(String, u64)], chosen: &[usize], done: &[u64]) -> Vec<FileProgress> {
    files
        .iter()
        .enumerate()
        .filter(|(i, _)| chosen.is_empty() || chosen.contains(i))
        .map(|(i, (name, size))| FileProgress { name: name.clone(), size: *size, done: done.get(i).copied().unwrap_or(0).min(*size) })
        .collect()
}

/// What the torrent puts on disk. In a folder of its own that is every file
/// (the engine creates the unchosen ones too); beside other downloads, only
/// the chosen ones. A name that would leave the folder is never listed.
fn written(folder: &Path, files: &[PathBuf], chosen: &[usize], own_folder: bool) -> Vec<PathBuf> {
    files
        .iter()
        .enumerate()
        .filter(|(i, f)| (own_folder || chosen.is_empty() || chosen.contains(i)) && f.components().all(|c| matches!(c, Component::Normal(_))))
        .map(|(_, f)| folder.join(f))
        .collect()
}

/// Deletes a torrent's files, then the folders inside `own_folder` (and it)
/// that are left empty. Anything else in them stays.
pub fn delete_saved(files: &[PathBuf], own_folder: &Path) {
    let mut folders = BTreeSet::new();
    for file in files {
        if let Err(e) = std::fs::remove_file(file)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            crate::applog::error(format!("couldn't delete {}: {e}", file.display()));
        }
        folders.extend(file.ancestors().skip(1).take_while(|d| d.starts_with(own_folder)).map(Path::to_path_buf));
    }
    // Deepest first. `remove_dir` refuses a folder that still holds something.
    for folder in folders.iter().rev() {
        let _ = std::fs::remove_dir(folder);
    }
}

/// Why a repeat is turned away. "already exists" keeps it from being retried.
const REPEAT: &str = "This torrent already exists in SwiftDL and is downloading or being shared.";

/// The torrents being downloaded now, by info hash.
static ACTIVE: Mutex<BTreeSet<[u8; 20]>> = Mutex::new(BTreeSet::new());

/// Held while a torrent downloads, so the same one can't start twice.
struct Reserved([u8; 20]);

impl Drop for Reserved {
    fn drop(&mut self) {
        ACTIVE.lock().unwrap().remove(&self.0);
    }
}

fn reserve(hash: [u8; 20]) -> Option<Reserved> {
    // Made only on success: dropping one would free the other's.
    ACTIVE.lock().unwrap().insert(hash).then(|| Reserved(hash))
}

/// Torrents still shared after finishing, by where they were saved.
static SHARING: Mutex<Vec<(PathBuf, usize)>> = Mutex::new(Vec::new());

/// Takes the torrent saved at `dest` off the list of shared ones.
pub fn take_sharing(dest: &Path) -> Option<usize> {
    let mut sharing = SHARING.lock().unwrap();
    sharing.iter().position(|s| s.0 == dest).map(|i| sharing.remove(i).1)
}

/// Lets go of a shared torrent's files, so they can be deleted.
pub async fn stop_sharing(id: usize) {
    if let Ok(session) = session().await {
        let _ = session.delete(id.into(), false).await;
    }
}

/// A torrent's own name as one safe part of a path: it comes from whoever made
/// the torrent.
pub fn safe_name(name: &str) -> String {
    let spaced: String = name.chars().map(|c| if "\\/:*?\"<>|".contains(c) || c.is_control() { '_' } else { c }).collect();
    let name = spaced.trim().trim_end_matches(['.', ' ']);
    if name.is_empty() { "torrent".into() } else { name.to_string() }
}

/// The folder the engine writes into. One file goes beside other downloads;
/// several get the torrent's own folder. A download that older versions began
/// loose, without that folder, carries on where its pieces are.
fn save_folder(dest: &Path, files: &[PathBuf], started: bool) -> PathBuf {
    let beside = dest.parent().map(Path::to_path_buf).unwrap_or_default();
    if files.len() < 2 || (started && !dest.exists() && files.iter().any(|f| beside.join(f).exists())) {
        beside
    } else {
        dest.to_path_buf()
    }
}

/// Where a one-file torrent writes. Its own earlier file is picked up again.
/// Any other file keeps its name, and the torrent takes the next free one.
/// `inside` is the file's path in the torrent; older versions always wrote
/// that name, so their unfinished downloads carry on there.
fn file_path(dest: &Path, inside: &Path, saved: &[PathBuf], started: bool) -> std::io::Result<PathBuf> {
    if saved.iter().any(|p| p == dest) {
        return Ok(dest.to_path_buf());
    }
    if started && saved.is_empty() {
        if dest.exists() {
            return Ok(dest.to_path_buf());
        }
        let loose = dest.with_file_name("").join(inside);
        if loose.exists() {
            return Ok(loose);
        }
    }
    claim_file(dest)
}

/// The folder for a torrent with several files. Its own earlier folder is used
/// again; another download's is left alone, and this one takes the next free
/// name. Two torrents of one name can both be queued before either has one.
fn folder_path(dest: &Path, saved: &[PathBuf], started: bool) -> std::io::Result<PathBuf> {
    if saved.iter().any(|p| p.starts_with(dest)) || (started && saved.is_empty() && dest.exists()) {
        return Ok(dest.to_path_buf());
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // A dot in a folder's name doesn't start an extension.
    let name = dest.file_name().unwrap_or_default().to_string_lossy().into_owned();
    claim(dest, &name, "", |p| std::fs::create_dir(p))
}

/// Makes `dest` with `make`, or "name (1)" and so on if that is taken, so that
/// nothing else can get the same name.
fn claim<T>(dest: &Path, stem: &str, ext: &str, make: impl Fn(&Path) -> std::io::Result<T>) -> std::io::Result<PathBuf> {
    let mut path = dest.to_path_buf();
    for i in 1.. {
        // A `.part` belongs to an unfinished download of that name.
        if !swiftdl_engine::part_path(&path).exists() {
            match make(&path) {
                Ok(_) => return Ok(path),
                Err(e) if !path.exists() => return Err(e),
                Err(_) => {}
            }
        }
        path = dest.with_file_name(format!("{stem} ({i}){ext}"));
    }
    unreachable!()
}

/// Makes an empty file at `dest`, or at the next free name.
fn claim_file(dest: &Path) -> std::io::Result<PathBuf> {
    let stem = dest.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ext = dest.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    claim(dest, &stem, &ext, |p| std::fs::OpenOptions::new().write(true).create_new(true).open(p))
}

/// Writes a one-file torrent under the download's own name. The engine only
/// knows the torrent's name, and would write over a file that already has it.
#[derive(Clone)]
struct Named(PathBuf);

struct NamedStorage {
    name: PathBuf,
    files: FilesystemStorage,
}

impl StorageFactory for Named {
    type Storage = NamedStorage;

    fn create(&self, shared: &ManagedTorrentShared, metadata: &TorrentMetadata) -> anyhow::Result<NamedStorage> {
        Ok(NamedStorage { name: self.0.clone(), files: FilesystemStorageFactory::default().create(shared, metadata)? })
    }

    fn clone_box(&self) -> BoxStorageFactory {
        self.clone().boxed()
    }
}

impl TorrentStorage for NamedStorage {
    fn init(&mut self, shared: &ManagedTorrentShared, metadata: &TorrentMetadata) -> anyhow::Result<()> {
        let renamed = TorrentMetadata {
            info: metadata.info.clone(),
            torrent_bytes: metadata.torrent_bytes.clone(),
            info_bytes: metadata.info_bytes.clone(),
            file_infos: metadata
                .file_infos
                .iter()
                .map(|f| FileInfo { relative_filename: self.name.clone(), offset_in_torrent: f.offset_in_torrent, piece_range: f.piece_range.clone(), attrs: f.attrs, len: f.len })
                .collect(),
        };
        self.files.init(shared, &renamed)
    }

    fn pread_exact(&self, file: usize, offset: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        self.files.pread_exact(file, offset, buf)
    }

    fn pwrite_all(&self, file: usize, offset: u64, buf: &[u8]) -> anyhow::Result<()> {
        self.files.pwrite_all(file, offset, buf)
    }

    fn pwrite_all_vectored(&self, file: usize, offset: u64, bufs: [IoSlice<'_>; 2]) -> anyhow::Result<usize> {
        self.files.pwrite_all_vectored(file, offset, bufs)
    }

    fn remove_file(&self, file: usize, _: &Path) -> anyhow::Result<()> {
        self.files.remove_file(file, &self.name)
    }

    fn remove_directory_if_empty(&self, path: &Path) -> anyhow::Result<()> {
        self.files.remove_directory_if_empty(path)
    }

    fn ensure_file_length(&self, file: usize, len: u64) -> anyhow::Result<()> {
        self.files.ensure_file_length(file, len)
    }

    fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
        self.files.take()
    }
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
pub async fn run(client: &Client, mut job: Job, progress: Arc<Progress>, note: crate::media::Note, cancel: CancellationToken, limiter: Arc<SpeedLimiter>) -> Result<Outcome> {
    let set_note = |t: Option<String>| *note.lock().unwrap() = t;
    set_note(Some(if job.url.starts_with("magnet:") { "Finding peers".into() } else { "Starting".into() }));
    let session = session().await?;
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
    // The files have to be known before the folder can be chosen; a magnet
    // link learns them from its peers here.
    let list = tokio::select! {
        r = session.add_torrent(add, Some(AddTorrentOptions { list_only: true, ..Default::default() })) => r?,
        _ = cancel.cancelled() => { set_note(None); return Ok(Outcome::Paused); }
    };
    let AddTorrentResponse::ListOnly(list) = list else { bail!("unexpected answer from the torrent engine") };
    // What this download still shares from an earlier run makes way for it.
    if !job.report.lock().unwrap().saved.is_empty()
        && let Some(id) = take_sharing(&job.dest)
    {
        stop_sharing(id).await;
    }
    // The engine would hand a repeat the first one's download: refuse it
    // before anything is made on disk.
    let shared = session.with_torrents(|torrents| (&mut &mut *torrents).any(|(_, t)| t.info_hash() == list.info_hash));
    let Some(_reserved) = reserve(list.info_hash.0).filter(|_| !shared) else {
        set_note(None);
        bail!(REPEAT);
    };
    let files: Vec<PathBuf> = list.info.iter_file_details().map(|f| f.filename.to_pathbuf()).collect();
    let started = progress.downloaded.load(Ordering::Relaxed) > 0;
    let mut folder = save_folder(&job.dest, &files, started);
    let own_folder = folder == job.dest;
    if own_folder {
        folder = folder_path(&job.dest, &job.report.lock().unwrap().saved, started)?;
    }
    std::fs::create_dir_all(&folder)?;
    let single = match files.as_slice() {
        [inside] => Some(file_path(&job.dest, inside, &job.report.lock().unwrap().saved, started)?),
        _ => None,
    };
    // Where the download ends up: its file, its folder, or (begun loose by an
    // older version) the name it already has.
    let target = single.clone().or_else(|| own_folder.then(|| folder.clone()));
    let dest = target.clone().unwrap_or_else(|| job.dest.clone());
    {
        let mut report = job.report.lock().unwrap();
        report.saved = match &single {
            Some(path) => vec![path.clone()],
            None => written(&folder, &files, &job.files, own_folder),
        };
        report.path = target;
    }
    let listed: Vec<(String, u64)> = list.info.iter_file_details().map(|f| (f.filename.to_pathbuf().to_string_lossy().replace('\\', "/"), f.len)).collect();
    let mut peers = web.as_ref().map(|w| w.peers.clone()).unwrap_or_default();
    peers.extend(list.seen_peers.iter().copied());
    let add = AddTorrent::TorrentFileBytes(list.torrent_bytes);
    let mut groups = tiers(&job.files, &job.prio);
    let mut multi = groups.len() > 1;
    let opts = AddTorrentOptions {
        output_folder: Some(folder.to_string_lossy().into_owned()),
        only_files: if multi { Some(groups[0].clone()) } else { (!job.files.is_empty()).then(|| job.files.clone()) },
        initial_peers: (!peers.is_empty()).then_some(peers),
        overwrite: true, // lets a paused torrent pick up the pieces already on disk
        storage_factory: single.as_ref().and_then(|p| p.file_name()).map(|n| Named(n.into()).boxed()),
        ..Default::default()
    };
    let handle = tokio::select! {
        r = session.add_torrent(add, Some(opts)) => r?.into_handle().ok_or_else(|| anyhow!("the torrent wasn't started"))?,
        _ = cancel.cancelled() => { set_note(None); return Ok(Outcome::Paused); }
    };

    if let Some(web) = &web {
        web.ready(Layout::of(&handle)?);
    }
    {
        let mut trackers: Vec<String> = handle.shared().trackers.iter().map(|t| t.to_string()).collect();
        trackers.sort();
        let files = listed.iter().map(|(path, size)| TorrentFile { path: path.clone(), size: *size }).collect();
        job.report.lock().unwrap().meta = Some(Meta { files, trackers, hash: list.info_hash.as_string() });
    }
    // Bytes from and to each peer at the last look, for their speeds.
    let mut marks: std::collections::HashMap<String, (u64, u64)> = Default::default();
    let mut looked = std::time::Instant::now();

    // With priority groups the total is everything chosen, not just the
    // group being downloaded now.
    let sum = |files: &[usize]| files.iter().filter_map(|&i| listed.get(i)).map(|f| f.1).sum::<u64>();
    let mut all_total: u64 = if multi { sum(&job.files) } else { 0 };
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
            // With priority groups the engine counts only the current one, so
            // add up every chosen file: a file moved down keeps what it has.
            let done = if multi { done_of(&job.files, &stats.file_progress) } else { stats.progress_bytes };
            progress.downloaded.store(done, Ordering::Relaxed);
            job.report.lock().unwrap().files = chosen_progress(&listed, &job.files, &stats.file_progress);
        }
        // Files or priorities changed while it runs (a one-file torrent has
        // nothing to choose).
        let change = if stats.live.is_some() { job.report.lock().unwrap().choice.take() } else { None };
        if let Some((mut chosen, prio)) = change
            && single.is_none()
        {
            // Beside other downloads (begun by an older version) a newly added
            // file could overwrite one of theirs: only leave files out there.
            let mut allowed = true;
            if !own_folder && !job.files.is_empty() {
                chosen = every(&chosen, listed.len()).into_iter().filter(|i| job.files.contains(i)).collect();
                allowed = !chosen.is_empty(); // empty would mean all of them
            }
            let next = tiers(&every(&chosen, listed.len()), &prio);
            if allowed && !next.is_empty() {
                (job.files, job.prio, groups) = (chosen, prio, next);
                multi = groups.len() > 1;
                all_total = if multi { sum(&job.files) } else { 0 };
                group = reached(&groups, &listed, &stats.file_progress);
                let set: HashSet<usize> = groups[..=group].iter().flatten().copied().collect();
                if let Err(e) = session.update_only_files(&handle, &set).await {
                    break Err(anyhow!("couldn't change the files: {e}"));
                }
                let mut report = job.report.lock().unwrap();
                // Files left out now may hold data: removal must still find them.
                for path in written(&folder, &files, &job.files, own_folder) {
                    if !report.saved.contains(&path) {
                        report.saved.push(path);
                    }
                }
                settle = 4;
            }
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
        if let Some(live) = handle.live() {
            let passed = looked.elapsed().as_secs_f64().max(0.1);
            looked = std::time::Instant::now();
            let mut list: Vec<Peer> = live
                .per_peer_stats_snapshot(Default::default())
                .peers
                .into_iter()
                .map(|(address, p)| {
                    let now = (p.counters.fetched_bytes, p.counters.uploaded_bytes);
                    let before = marks.insert(address.clone(), now).unwrap_or(now);
                    let client = if web.as_ref().is_some_and(|w| w.peers.iter().any(|a| a.to_string() == address)) {
                        "Web server".into()
                    } else {
                        p.client_name.unwrap_or_default().chars().filter(|c| !c.is_control()).take(40).collect()
                    };
                    Peer { address, client, down: now.0.saturating_sub(before.0) as f64 / passed, up: now.1.saturating_sub(before.1) as f64 / passed }
                })
                .collect();
            list.sort_by(|a, b| b.down.total_cmp(&a.down).then_with(|| a.address.cmp(&b.address)));
            list.truncate(PEERS);
            let mut report = job.report.lock().unwrap();
            report.peers = list;
            report.seen = stats.live.as_ref().map_or(0, |l| l.snapshot.peer_stats.seen as usize);
        }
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
            SHARING.lock().unwrap().push((dest, handle.id()));
            crate::rt::spawn(async move {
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
    if !crate::browser::system_integration() {
        return Ok(());
    }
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
    #[test]
    fn a_one_file_torrent_never_takes_another_files_name() {
        use super::file_path;
        use std::path::Path;
        let dir = std::env::temp_dir().join(format!("swiftdl-clash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("disc.iso");
        std::fs::write(&dest, "mine").unwrap();
        let inside = Path::new("disc.iso");
        // A new download steps aside, and claims the name it takes.
        let got = file_path(&dest, inside, &[], false).unwrap();
        assert_eq!(got, dir.join("disc (1).iso"));
        assert_eq!(file_path(&dest, inside, &[], false).unwrap(), dir.join("disc (2).iso"));
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "mine");
        // Resumed, it picks its own file up again.
        assert_eq!(file_path(&got, inside, std::slice::from_ref(&got), true).unwrap(), got);
        // Begun by an older version: its pieces are under the torrent's name.
        assert_eq!(file_path(&dest, inside, &[], true).unwrap(), dest);
        assert_eq!(file_path(&dir.join("gone.iso"), inside, &[], true).unwrap(), dest);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn torrents_of_one_name_get_a_folder_each() {
        use super::folder_path;
        let root = std::env::temp_dir().join(format!("swiftdl-folders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        // Both were added before either had a folder, so both ask for this one.
        let dest = root.join("Show.S01");
        let first = folder_path(&dest, &[], false).unwrap();
        let second = folder_path(&dest, &[], false).unwrap();
        assert_eq!((first.clone(), second.clone()), (dest.clone(), root.join("Show.S01 (1)")));
        // Resumed, each goes back to its own.
        assert_eq!(folder_path(&first, &[first.join("a")], true).unwrap(), first);
        assert_eq!(folder_path(&second, &[second.join("a")], false).unwrap(), second);
        // Begun before files were recorded: the folder there is its own.
        assert_eq!(folder_path(&dest, &[], true).unwrap(), dest);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_torrent_already_downloading_is_refused() {
        use super::reserve;
        let first = reserve([7; 20]).expect("nothing has it yet");
        assert!(reserve([7; 20]).is_none());
        // Refusing the repeat must not free the first one's hold.
        assert!(reserve([7; 20]).is_none() && reserve([8; 20]).is_some());
        drop(first);
        assert!(reserve([7; 20]).is_some());
    }

    #[test]
    fn progress_is_listed_for_the_chosen_files() {
        let files = [("a".to_string(), 10), ("b/c".to_string(), 20), ("d".to_string(), 30)];
        let listed = super::chosen_progress(&files, &[1, 2], &[10, 25]);
        assert_eq!(listed.iter().map(|f| (f.name.as_str(), f.done, f.size)).collect::<Vec<_>>(), [("b/c", 20, 20), ("d", 0, 30)]);
        assert_eq!(super::chosen_progress(&files, &[], &[]).len(), 3);
    }

    #[test]
    fn deleting_takes_only_the_torrents_own_files() {
        use super::{delete_saved, written};
        use std::path::PathBuf;
        let root = std::env::temp_dir().join(format!("swiftdl-delete-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let own = root.join("Collection");
        std::fs::create_dir_all(own.join("sub/deeper")).unwrap();
        let files = [PathBuf::from("a.txt"), PathBuf::from("sub/deeper/b.txt"), PathBuf::from("../outside.txt")];
        for name in ["a.txt", "sub/deeper/b.txt", "sub/mine.txt"] {
            std::fs::write(own.join(name), "x").unwrap();
        }
        std::fs::write(root.join("outside.txt"), "x").unwrap();
        delete_saved(&written(&own, &files, &[0], true), &own);
        // The person's own file, and the folders holding it, stay.
        assert!(!own.join("a.txt").exists() && !own.join("sub/deeper").exists());
        assert!(own.join("sub/mine.txt").exists() && root.join("outside.txt").exists());

        // Beside other downloads only the chosen files go, and no folder.
        std::fs::write(root.join("a.txt"), "x").unwrap();
        std::fs::write(root.join("b.txt"), "x").unwrap();
        delete_saved(&written(&root, &[PathBuf::from("a.txt"), PathBuf::from("b.txt")], &[1], false), &own);
        assert!(root.join("a.txt").exists() && !root.join("b.txt").exists() && root.exists());

        std::fs::remove_file(own.join("sub/mine.txt")).unwrap();
        delete_saved(&[own.join("sub/mine.txt")], &own);
        assert!(!own.exists() && root.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn several_files_get_the_torrents_own_folder() {
        use super::{safe_name, save_folder};
        use std::path::PathBuf;
        let root = std::env::temp_dir().join(format!("swiftdl-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let dest = root.join("Collection");
        let several = [PathBuf::from("a.txt"), PathBuf::from("sub/b.txt")];
        assert_eq!(save_folder(&dest, &several, false), dest);
        assert_eq!(save_folder(&dest, &several[..1], false), root);
        // Partly downloaded loose by an older version: carry on there.
        std::fs::write(root.join("a.txt"), "x").unwrap();
        assert_eq!(save_folder(&dest, &several, true), root);
        assert_eq!(save_folder(&dest, &several, false), dest);
        std::fs::create_dir(&dest).unwrap();
        assert_eq!(save_folder(&dest, &several, true), dest);
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!(safe_name("Show.S01"), "Show.S01");
        assert_eq!(safe_name(r"..\..\Windows"), ".._.._Windows");
        assert_eq!(safe_name("a/b:c"), "a_b_c");
        assert_eq!(safe_name(".."), "torrent");
    }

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
    fn a_changed_choice_resumes_at_the_first_unfinished_group() {
        assert_eq!(every(&[], 3), [0, 1, 2]);
        assert_eq!(every(&[2, 9], 3), [2]);
        let sizes = [("a".into(), 10), ("b".into(), 10), ("c".into(), 10)];
        let groups = tiers(&every(&[], 3), &[2, 0, -2]);
        assert_eq!(groups, [vec![0], vec![1], vec![2]]);
        assert_eq!(reached(&groups, &sizes, &[10, 3, 0]), 1);
        assert_eq!(reached(&groups, &sizes, &[10, 10, 10]), 2);
        assert_eq!(reached(&[], &sizes, &[]), 0);
        // A file moved to a later group still counts towards the total.
        assert_eq!((done_of(&[0, 2], &[7, 5, 1]), done_of(&[], &[7, 5, 1]), done_of(&[9], &[7])), (8, 13, 0));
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
        crate::rt::block_on(async {
            let client = swiftdl_engine::build_client().unwrap();
            let url = std::env::var("SWIFTDL_TORRENT").unwrap_or("https://releases.ubuntu.com/26.04.1/ubuntu-26.04.1-desktop-amd64.iso.torrent".into());
            let url = url.as_str();
            let info = probe(&client, url, &HeaderMap::new()).await.unwrap();
            println!("{} · {} file(s) · {} bytes", info.name, info.files.len(), info.size);
            let progress = Arc::new(Progress::default());
            let note = crate::media::Note::default();
            let cancel = CancellationToken::new();
            let dir = std::env::temp_dir().join("swiftdl-torrent-test");
            let job = Job { url: url.into(), headers: HeaderMap::new(), dest: dir.join("torrent"), report: Default::default(), files: vec![], prio: vec![], seed: Seed::Stop };
            let (p, n, c) = (progress.clone(), note.clone(), cancel.clone());
            let watch = crate::rt::spawn(async move {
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
