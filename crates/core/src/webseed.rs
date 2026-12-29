//! Web servers as a source for torrents (BEP 19, "web seeds").
//!
//! A .torrent file can list ordinary web servers that hold the same files, for
//! when few people are sharing. librqbit doesn't read that list, so SwiftDL
//! stands in between: for each server it opens a small BitTorrent peer on this
//! computer only (127.0.0.1) that answers requests for data by fetching it
//! from the server. To librqbit it is one more peer: pieces are shared out
//! between it and real people, and every piece is checked as usual, so a
//! server with a wrong file does no harm.

use anyhow::{Context, Result, bail};
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use swiftdl_engine::{Client, Response};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, tcp::OwnedWriteHalf};
use tokio::sync::{Notify, watch};
use url::Url;

/// Local peers at once, each with up to `FETCHES` connections to its server.
const SEEDS: usize = 8;
const FETCHES: usize = 2;
/// A server that sends nothing for this long is given up on.
const STALL: Duration = Duration::from_secs(20);
/// How long to collect requests before fetching: they come in bursts, and
/// neighbouring ones are fetched together.
const GATHER: Duration = Duration::from_millis(15);
/// The largest block a peer may ask for.
const MAX_BLOCK: u32 = 128 * 1024;

/// Reads a bencoded value at `at`; returns where it ends.
fn skip(b: &[u8], at: usize, depth: usize) -> Option<usize> {
    if depth > 32 {
        return None;
    }
    match *b.get(at)? {
        b'i' => Some(at + b[at..].iter().position(|c| *c == b'e')? + 1),
        b'l' | b'd' => {
            let mut i = at + 1;
            while *b.get(i)? != b'e' {
                i = skip(b, i, depth + 1)?;
            }
            Some(i + 1)
        }
        _ => text(b, at).map(|(_, end)| end),
    }
}

/// A bencoded string at `at`, and where it ends.
fn text(b: &[u8], at: usize) -> Option<(&[u8], usize)> {
    let colon = at + b.get(at..)?.iter().take(12).position(|c| *c == b':')?;
    let len: usize = std::str::from_utf8(&b[at..colon]).ok()?.parse().ok()?;
    let end = (colon + 1).checked_add(len)?;
    Some((b.get(colon + 1..end)?, end))
}

/// The web servers a .torrent file lists, leaving out addresses on this
/// computer or the local network: a torrent has no business sending us there.
pub fn servers(torrent: &[u8]) -> Vec<Url> {
    let find = || -> Option<Vec<&[u8]>> {
        if torrent.first() != Some(&b'd') {
            return None;
        }
        let mut at = 1;
        while *torrent.get(at)? != b'e' {
            let (key, value) = text(torrent, at)?;
            if key == b"url-list" {
                // One address, or a list of them.
                if *torrent.get(value)? != b'l' {
                    return Some(vec![text(torrent, value)?.0]);
                }
                let (mut urls, mut i) = (vec![], value + 1);
                while *torrent.get(i)? != b'e' {
                    let (u, end) = text(torrent, i)?;
                    urls.push(u);
                    i = end;
                }
                return Some(urls);
            }
            at = skip(torrent, value, 0)?;
        }
        None
    };
    let mut urls: Vec<Url> = vec![];
    for u in find().unwrap_or_default() {
        let Some(u) = std::str::from_utf8(u).ok().and_then(|u| Url::parse(u.trim()).ok()) else { continue };
        if matches!(u.scheme(), "http" | "https") && is_public(&u) && !urls.contains(&u) {
            urls.push(u);
        }
    }
    urls
}

fn is_public(u: &Url) -> bool {
    match u.host() {
        Some(url::Host::Domain(d)) => {
            let d = d.trim_end_matches('.').to_ascii_lowercase();
            d.contains('.') && !d.ends_with(".localhost") && !d.ends_with(".local")
        }
        Some(url::Host::Ipv4(ip)) => !(ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified() || ip.is_broadcast()),
        // Rare in torrents, and hard to tell the local ones apart.
        _ => false,
    }
}

/// What a torrent holds: enough to turn a piece into addresses on a server.
#[derive(Clone)]
pub struct Layout {
    pub info_hash: [u8; 20],
    pub piece_length: u64,
    pub total: u64,
    pub pieces: u32,
    /// The torrent's name, which is the folder when it has several files.
    pub name: String,
    pub folder: bool,
    pub files: Vec<File>,
}

#[derive(Clone)]
pub struct File {
    pub offset: u64,
    pub len: u64,
    pub path: Vec<String>,
    /// Filler between files: always zeros, and on no server.
    pub padding: bool,
}

impl Layout {
    pub fn of(handle: &librqbit::ManagedTorrent) -> Result<Self> {
        let info_hash = handle.info_hash().0;
        handle.with_metadata(|m| {
            let info = &m.info;
            let files: Vec<File> = info
                .iter_file_details_ext()
                .map(|f| File { offset: f.offset, len: f.details.len, path: f.details.filename.to_vec(), padding: f.details.attrs().padding })
                .collect();
            let total = files.iter().map(|f| f.len).sum::<u64>();
            let piece_length = info.info().piece_length as u64;
            Layout {
                info_hash,
                piece_length,
                total,
                pieces: total.div_ceil(piece_length.max(1)) as u32,
                name: info.name().map(|n| n.to_string()).unwrap_or_default(),
                folder: info.info().files.is_some(),
                files,
            }
        })
    }

    /// Where `file` is on `server`.
    fn address(&self, server: &Url, file: &File) -> Option<Url> {
        let mut u = server.clone();
        // A single file's address may be complete already.
        if !self.folder && !server.path().ends_with('/') {
            return Some(u);
        }
        let mut path = u.path_segments_mut().ok()?;
        path.pop_if_empty();
        if self.folder {
            path.push(&self.name);
        }
        path.extend(&file.path);
        drop(path);
        Some(u)
    }

    /// The parts of files that make up `start..end` of the torrent.
    fn parts(&self, start: u64, end: u64) -> impl Iterator<Item = (&File, u64, u64)> {
        self.files.iter().filter_map(move |f| {
            let (a, b) = (start.max(f.offset), end.min(f.offset + f.len));
            (a < b).then(|| (f, a - f.offset, b - f.offset))
        })
    }
}

/// Local peers for a torrent's web servers. Dropping it stops them.
pub struct WebSeeds {
    pub peers: Vec<SocketAddr>,
    layout: watch::Sender<Option<Arc<Layout>>>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl Drop for WebSeeds {
    fn drop(&mut self) {
        self.tasks.iter().for_each(|t| t.abort());
    }
}

impl WebSeeds {
    /// Opens the local peers. They answer once the torrent's layout is known
    /// (`ready`).
    pub async fn open(client: &Client, servers: Vec<Url>) -> Result<Self> {
        let (layout, wait) = watch::channel(None);
        let mut seeds = WebSeeds { peers: vec![], layout, tasks: vec![] };
        let few = servers.len() < SEEDS;
        // Few servers: two helpers each. Many: every helper its own.
        let n = if few { SEEDS.min(servers.len() * 2) } else { SEEDS };
        for i in 0..n {
            let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
            seeds.peers.push(listener.local_addr()?);
            // Where to go on when its server fails: the ones nobody uses yet,
            // or with few of them, simply the next one.
            let mine: Vec<Url> = match few {
                true => servers.iter().cycle().skip(i).take(servers.len()).cloned().collect(),
                false => servers.iter().skip(i).step_by(n).cloned().collect(),
            };
            seeds.tasks.push(tokio::spawn(serve(client.clone(), listener, mine, wait.clone())));
        }
        Ok(seeds)
    }

    pub fn ready(&self, layout: Layout) {
        self.layout.send_replace(Some(Arc::new(layout)));
    }
}

async fn serve(client: Client, listener: TcpListener, servers: Vec<Url>, mut layout: watch::Receiver<Option<Arc<Layout>>>) {
    let Ok(layout) = layout.wait_for(|l| l.is_some()).await.map(|l| l.clone().unwrap()) else { return };
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    for server in servers {
        // librqbit reconnects after a lost connection, and gets the next server.
        let Ok((socket, _)) = listener.accept().await else { return };
        let seed = Seed { client: client.clone(), layout: layout.clone(), server: server.clone() };
        if let Err(e) = seed.talk(socket, port).await {
            crate::applog::line(&format!("torrent web server {}: {e:#}", server.host_str().unwrap_or("")));
        }
    }
}

/// Neighbouring blocks to fetch in one go: where they are, and each one's
/// (piece, offset in it, length).
struct Run {
    start: u64,
    end: u64,
    blocks: Vec<(u32, u32, u32)>,
}

struct Seed {
    client: Client,
    layout: Arc<Layout>,
    server: Url,
}

impl Seed {
    /// One conversation with librqbit, until it hangs up or the server fails.
    async fn talk(&self, socket: TcpStream, port: u16) -> Result<()> {
        socket.set_nodelay(true)?;
        let (mut read, mut write) = socket.into_split();

        // Handshake: protocol name, 8 reserved bytes, torrent, our id.
        let mut hello = [0u8; 68];
        read.read_exact(&mut hello).await?;
        if hello[28..48] != self.layout.info_hash {
            bail!("asked for another torrent");
        }
        let mut answer = hello;
        answer[20..28].fill(0);
        answer[48..].copy_from_slice(format!("-SD0001-{port:012}").as_bytes());
        write.write_all(&answer).await?;

        // We have every piece, and anyone may ask for them.
        let pieces = self.layout.pieces as usize;
        let mut have = vec![0xffu8; pieces.div_ceil(8)];
        let spare = have.len() * 8 - pieces;
        if let Some(last) = have.last_mut() {
            *last <<= spare;
        }
        write.write_all(&(have.len() as u32 + 1).to_be_bytes()).await?;
        write.write_all(&[5]).await?;
        write.write_all(&have).await?;
        write.write_all(&[0, 0, 0, 1, 1]).await?;

        let write = tokio::sync::Mutex::new(write);
        let queue = Mutex::new(VecDeque::<Run>::new());
        let wake = Notify::new();
        let fetchers = futures_util::future::try_join_all((0..FETCHES).map(|_| self.fetch_runs(&queue, &wake, &write)));
        tokio::select! {
            r = self.listen(&mut read, &queue, &wake) => r,
            r = fetchers => r.map(|_| ()),
            r = keep_alive(&write) => r,
        }
    }

    /// Queues what librqbit asks for.
    async fn listen(&self, read: &mut tokio::net::tcp::OwnedReadHalf, queue: &Mutex<VecDeque<Run>>, wake: &Notify) -> Result<()> {
        loop {
            let len = match read.read_u32().await {
                Ok(n) => n,
                Err(_) => return Ok(()), // done with us
            };
            if len == 0 {
                continue;
            }
            if len > 1 << 20 {
                bail!("a message too long to be real");
            }
            let mut msg = vec![0u8; len as usize];
            read.read_exact(&mut msg).await?;
            // 6 = "send me a block". The rest doesn't matter to a server.
            if msg[0] != 6 || msg.len() != 13 {
                continue;
            }
            let num = |i: usize| u32::from_be_bytes(msg[i..i + 4].try_into().unwrap());
            let (piece, begin, size) = (num(1), num(5), num(9));
            let start = piece as u64 * self.layout.piece_length + begin as u64;
            let end = start + size as u64;
            if size == 0 || size > MAX_BLOCK || end > self.layout.total {
                bail!("a request outside the torrent");
            }
            let mut q = queue.lock().unwrap();
            match q.back_mut() {
                Some(run) if run.end == start => {
                    run.end = end;
                    run.blocks.push((piece, begin, size));
                }
                _ => q.push_back(Run { start, end, blocks: vec![(piece, begin, size)] }),
            }
            drop(q);
            wake.notify_one();
        }
    }

    async fn fetch_runs(&self, queue: &Mutex<VecDeque<Run>>, wake: &Notify, write: &tokio::sync::Mutex<OwnedWriteHalf>) -> Result<()> {
        loop {
            if queue.lock().unwrap().is_empty() {
                wake.notified().await;
            }
            tokio::time::sleep(GATHER).await;
            let (run, more) = {
                let mut q = queue.lock().unwrap();
                (q.pop_front(), !q.is_empty())
            };
            if more {
                wake.notify_one();
            }
            if let Some(run) = run {
                self.fetch(run, write).await?;
            }
        }
    }

    async fn fetch(&self, run: Run, write: &tokio::sync::Mutex<OwnedWriteHalf>) -> Result<()> {
        let mut blocks = run.blocks.into_iter().peekable();
        let mut ready: Vec<u8> = vec![];
        for (file, from, to) in self.layout.parts(run.start, run.end) {
            let mut left = to - from;
            let mut body = if file.padding { None } else { Some(self.request(file, from, to).await?) };
            while left > 0 {
                match &mut body {
                    None => ready.resize(ready.len() + left as usize, 0),
                    Some(r) => {
                        let chunk = tokio::time::timeout(STALL, r.chunk()).await.context("stopped sending")??.context("ended too early")?;
                        if chunk.len() as u64 > left {
                            bail!("sent more than asked");
                        }
                        left -= chunk.len() as u64;
                        ready.extend_from_slice(&chunk);
                    }
                }
                if body.is_none() {
                    left = 0;
                }
                // Pass on every block that is complete.
                let mut used = 0;
                while let Some((piece, begin, size)) = blocks.next_if(|b| ready.len() - used >= b.2 as usize) {
                    let mut head = [0u8; 13];
                    head[..4].copy_from_slice(&(size + 9).to_be_bytes());
                    head[4] = 7; // "here is a block"
                    head[5..9].copy_from_slice(&piece.to_be_bytes());
                    head[9..13].copy_from_slice(&begin.to_be_bytes());
                    let mut w = write.lock().await;
                    w.write_all(&head).await?;
                    w.write_all(&ready[used..used + size as usize]).await?;
                    used += size as usize;
                }
                ready.drain(..used);
            }
        }
        Ok(())
    }

    /// Asks the server for `from..to` of a file. Anything but exactly that
    /// ends this server's part, a "too many requests" too: others go on.
    async fn request(&self, file: &File, from: u64, to: u64) -> Result<Response> {
        let url = self.layout.address(&self.server, file).context("bad address")?;
        let ask = self.client.get(url).header("Range", format!("bytes={from}-{}", to - 1)).send();
        let r = tokio::time::timeout(STALL, ask).await.context("didn't answer")??.error_for_status()?;
        let range = r.headers().get("content-range").and_then(|v| v.to_str().ok()).unwrap_or("");
        if r.status().as_u16() != 206 || range != format!("bytes {from}-{}/{}", to - 1, file.len) {
            bail!("has a different file, or can't send parts of it ({}, {range})", r.status());
        }
        Ok(r)
    }
}

/// librqbit drops a peer it hears nothing from.
async fn keep_alive(write: &tokio::sync::Mutex<OwnedWriteHalf>) -> Result<()> {
    loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        write.lock().await.write_all(&[0; 4]).await?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use librqbit::{AddTorrent, AddTorrentOptions, CreateTorrentOptions, Session, SessionOptions, create_torrent};
    use std::io::{BufRead, BufReader, Write};
    use std::path::PathBuf;

    #[test]
    fn reads_the_servers_a_torrent_lists() {
        let list = |v: &str| servers(format!("d8:announce3:x:y4:infod4:name1:ae8:url-list{v}e").as_bytes()).iter().map(|u| u.to_string()).collect::<Vec<_>>();
        assert_eq!(list("l20:https://a.example/x/20:https://b.example/x/e"), ["https://a.example/x/", "https://b.example/x/"]);
        assert_eq!(list("19:https://a.example/x"), ["https://a.example/x"]);
        // Nothing on this computer or its network, no other schemes, no repeats.
        assert!(list("l17:http://127.0.0.1/18:http://192.168.0.118:http://localhost/14:ftp://a.exampl13:http://[::1]/e").is_empty());
        assert_eq!(list("l19:https://a.example/x19:https://a.example/xe").len(), 1);
        // Damaged files are no servers, not a crash.
        for bad in ["", "d", "d8:url-list", "d8:url-listl99:x", "d8:url-list5:ab", "l", "d1:ai1", "d99999999999999999999:a"] {
            assert!(servers(bad.as_bytes()).is_empty(), "{bad}");
        }
        assert!(servers(&[b'l'; 100_000]).is_empty());
        assert!(servers(format!("d1:a{}", "l".repeat(100_000)).as_bytes()).is_empty());
    }

    #[test]
    fn builds_addresses() {
        let file = File { offset: 0, len: 5, path: vec!["sub dir".into(), "a#1.txt".into()], padding: false };
        let mut l = Layout { info_hash: [0; 20], piece_length: 4, total: 5, pieces: 2, name: "My files".into(), folder: true, files: vec![] };
        let at = |l: &Layout, u: &str| l.address(&Url::parse(u).unwrap(), &file).unwrap().to_string();
        assert_eq!(at(&l, "https://x.org/pub/"), "https://x.org/pub/My%20files/sub%20dir/a%231.txt");
        assert_eq!(at(&l, "https://x.org/pub"), "https://x.org/pub/My%20files/sub%20dir/a%231.txt");
        l.folder = false;
        assert_eq!(at(&l, "https://x.org/a.iso"), "https://x.org/a.iso");
    }

    /// Serves the files under `dir`, with ranges.
    fn web_server(dir: PathBuf, broken: bool) -> Url {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        std::thread::spawn(move || {
            for s in listener.incoming().flatten() {
                let dir = dir.clone();
                std::thread::spawn(move || {
                    let mut r = BufReader::new(s.try_clone().unwrap());
                    let mut s = s;
                    loop {
                        let (mut path, mut range) = (String::new(), (0usize, 0usize));
                        loop {
                            let mut line = String::new();
                            if r.read_line(&mut line).unwrap_or(0) == 0 {
                                return;
                            }
                            let l = line.trim_end();
                            if let Some(p) = l.strip_prefix("GET /") {
                                path = p.split(' ').next().unwrap().replace("%20", " ");
                            } else if let Some(v) = l.to_ascii_lowercase().strip_prefix("range: bytes=") {
                                let (a, b) = v.split_once('-').unwrap();
                                range = (a.parse().unwrap(), b.parse().unwrap());
                            } else if l.is_empty() {
                                break;
                            }
                        }
                        let mut data = std::fs::read(dir.join(path)).unwrap();
                        if broken {
                            data.iter_mut().for_each(|b| *b ^= 1);
                        }
                        let part = &data[range.0..=range.1];
                        let head = format!("HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\n\r\n", part.len(), range.0, range.1, data.len());
                        if s.write_all(head.as_bytes()).and_then(|_| s.write_all(part)).is_err() {
                            return;
                        }
                    }
                });
            }
        });
        url
    }

    /// Nobody shares the torrent; the web servers alone deliver it, and one of
    /// them has damaged files, which must not end up on disk.
    #[tokio::test(flavor = "multi_thread")]
    async fn downloads_a_torrent_nobody_shares() {
        let base = std::env::temp_dir().join(format!("swiftdl-webseed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let src = base.join("web").join("My files");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        let mut n = 7u32;
        let mut noise = |len: usize| (0..len).map(|_| { n = n.wrapping_mul(1664525).wrapping_add(1013904223); (n >> 24) as u8 }).collect::<Vec<u8>>();
        let (a, b, c) = (noise(3_000_001), noise(5), noise(900_000));
        std::fs::write(src.join("a.bin"), &a).unwrap();
        std::fs::write(src.join("b.txt"), &b).unwrap();
        std::fs::write(src.join("sub").join("c.bin"), &c).unwrap();
        let made = create_torrent(&src, CreateTorrentOptions { name: Some("My files"), piece_length: Some(65536), ..Default::default() }, &librqbit::spawn_utils::BlockingSpawner::new(2)).await.unwrap();

        let good = web_server(base.join("web"), false);
        let bad = web_server(base.join("web"), true);
        let seeds = WebSeeds::open(&swiftdl_engine::build_client().unwrap(), vec![bad, good]).await.unwrap();
        let session = Session::new_with_opts(base.join("session"), SessionOptions { dht: None, disable_local_service_discovery: true, ..Default::default() }).await.unwrap();
        let out = base.join("out");
        let opts = AddTorrentOptions { output_folder: Some(out.to_string_lossy().into_owned()), initial_peers: Some(seeds.peers.clone()), overwrite: true, ..Default::default() };
        let handle = session.add_torrent(AddTorrent::from_bytes(made.as_bytes().unwrap()), Some(opts)).await.unwrap().into_handle().unwrap();
        seeds.ready(Layout::of(&handle).unwrap());
        tokio::time::timeout(Duration::from_secs(30), handle.wait_until_completed()).await.expect("took too long").unwrap();
        session.delete(handle.id().into(), false).await.unwrap();
        assert!(std::fs::read(out.join("a.bin")).unwrap() == a);
        assert!(std::fs::read(out.join("b.txt")).unwrap() == b);
        assert!(std::fs::read(out.join("sub").join("c.bin")).unwrap() == c);
        let _ = std::fs::remove_dir_all(&base);
    }
}
