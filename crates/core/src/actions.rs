//! What an interface does with a link before adding it.

use crate::manager::{AddRequest, DownloadManager, Item, Status, to_header_map};
use serde::Serialize;
use std::path::PathBuf;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeInfo {
    pub filename: String,
    pub size: Option<u64>,
    pub resumable: bool,
    pub category: String,
    pub dir: PathBuf,
}

/// The name, size and folder a link would download to.
pub async fn probe_url(m: &DownloadManager, url: String, headers: Vec<(String, String)>, filename: Option<String>) -> Result<ProbeInfo, String> {
    // A POST download is never probed (a second request could be refused):
    // the name the browser saw is all we know until it starts.
    if crate::manager::post_body(&headers).is_some() {
        let filename = filename.filter(|f| !f.trim().is_empty()).unwrap_or_else(|| "download.bin".into());
        let category = m.category(&filename);
        return Ok(ProbeInfo { dir: m.default_dir(&category), filename, size: None, resumable: false, category });
    }
    if crate::media::is_spotify(url.trim()) {
        return Err(crate::media::SPOTIFY_MSG.into());
    }
    // A link on a debrid host: name and size come from the service.
    let (service, token) = m.debrid();
    if let Some(direct) = crate::debrid::resolve(m.client(), &service, &token, url.trim()).await.map_err(|e| format!("{e:#}"))? {
        let category = m.category(&direct.filename);
        return Ok(ProbeInfo { dir: m.default_dir(&category), filename: direct.filename, size: direct.size, resumable: true, category });
    }
    if crate::ftp::is_ftp(url.trim()) {
        let u = url.trim().to_string();
        let (filename, size) = crate::rt::spawn_blocking(move || crate::ftp::probe(&u)).await.map_err(|e| e.to_string())?.map_err(|e| format!("{e:#}"))?;
        let category = m.category(&filename);
        return Ok(ProbeInfo { dir: m.default_dir(&category), filename, size, resumable: true, category });
    }
    let remote = swiftdl_engine::probe(m.client(), url.trim(), &to_header_map(&headers)).await.map_err(|e| format!("{e:#}"))?;
    let category = m.category(&remote.filename);
    Ok(ProbeInfo {
        dir: m.default_dir(&category),
        filename: remote.filename,
        size: remote.size,
        resumable: remote.resumable,
        category,
    })
}

/// What a download may come from: web links, and for torrents also magnet
/// links and .torrent files on this computer.
pub fn check_add(req: &AddRequest) -> Result<(), String> {
    let url = req.url.trim();
    let web = url.starts_with("http://") || url.starts_with("https://") || crate::ftp::is_ftp(url);
    let torrent = req.torrent_files.is_some() && (url.starts_with("magnet:") || std::path::Path::new(url).is_file());
    if !web && !torrent {
        return Err("Only web, ftp and magnet links and .torrent files are supported".into());
    }
    if req.filename.trim().is_empty() {
        return Err("File name is empty".into());
    }
    Ok(())
}

/// A warning when `url` is already in the list, or `None`. Adding it again is
/// still allowed.
pub fn duplicate_note(m: &DownloadManager, url: &str) -> Option<String> {
    note_for(&m.snapshot(), url)
}

fn note_for(items: &[Item], url: &str) -> Option<String> {
    let wanted = link_key(url)?;
    // The newest one says where things stand now. A form (POST) download is
    // left out: one address there can stand for many different files.
    let item = items.iter().filter(|i| crate::manager::post_body(&i.headers).is_none() && link_key(&i.url).as_ref() == Some(&wanted)).max_by_key(|i| i.id)?;
    let state = match item.status {
        Status::Completed if !item.path.exists() => "finished, but the file has since been moved or deleted",
        Status::Completed => "finished",
        Status::Downloading => "downloading now",
        Status::Paused => "paused",
        Status::Queued => "waiting in the queue",
        Status::Error => "failed",
    };
    Some(format!("Already in your list: {} ({state}).", item.filename))
}

/// What two addresses of one download share. A magnet link is its hash, however
/// the rest is written. Otherwise the whole address counts, query and fragment
/// included, since on some sites either one names the file.
fn link_key(url: &str) -> Option<String> {
    let url = url.trim();
    if url.is_empty() {
        return None;
    }
    let Ok(parsed) = url::Url::parse(url) else { return Some(url.to_string()) };
    if parsed.scheme() == "magnet"
        && let Some((_, hash)) = parsed.query_pairs().find(|(k, v)| k == "xt" && v.starts_with("urn:bt"))
    {
        return Some(hash.to_lowercase());
    }
    Some(parsed.into())
}

#[cfg(test)]
mod duplicate_tests {
    use super::*;

    fn item(id: u64, url: &str, status: &str) -> Item {
        serde_json::from_value(serde_json::json!({
            "id": id, "url": url, "filename": format!("f{id}.zip"), "path": format!("no-such-folder/f{id}.zip"),
            "size": 1, "downloaded": 0, "status": status, "category": "Compressed", "addedAt": 1, "resumable": true,
        }))
        .unwrap()
    }

    #[test]
    fn warns_only_about_the_same_link() {
        let items = [item(1, "https://x.example/a.zip?v=1", "paused")];
        assert_eq!(note_for(&items, " HTTPS://X.example/a.zip?v=1 ").unwrap(), "Already in your list: f1.zip (paused).");
        for other in ["https://x.example/a.zip?v=2", "https://x.example/A.zip?v=1", "https://x.example/a.zip?v=1#2", "", "not a link"] {
            assert_eq!(note_for(&items, other), None, "{other}");
        }
    }

    #[test]
    fn the_newest_copy_says_where_it_stands() {
        let url = "https://x.example/a.zip";
        let items = [item(1, url, "paused"), item(2, url, "completed")];
        assert!(note_for(&items, url).unwrap().contains("f2.zip (finished, but the file has since been moved"));
    }

    #[test]
    fn a_magnet_link_is_known_by_its_hash() {
        let items = [item(1, "magnet:?xt=urn:btih:ABCDEF&dn=one", "downloading")];
        assert!(note_for(&items, "magnet:?dn=two&xt=urn:btih:abcdef&tr=x").is_some());
        assert_eq!(note_for(&items, "magnet:?xt=urn:btih:123456"), None);
    }

    #[test]
    fn a_form_download_is_not_compared() {
        let mut posted = item(1, "https://x.example/get", "paused");
        posted.headers = vec![("X-SwiftDL-Method".into(), "POST".into()), ("X-SwiftDL-Body".into(), "ZmlsZT0x".into())];
        assert_eq!(note_for(&[posted], "https://x.example/get"), None);
    }
}

/// Site grabber: the links on one web page, for the user to pick from.
pub async fn grab_page(m: &DownloadManager, url: String) -> Result<Vec<crate::grabber::Found>, String> {
    let page = url::Url::parse(url.trim()).map_err(|_| "That isn't a web link".to_string())?;
    if !matches!(page.scheme(), "http" | "https") {
        return Err("That isn't a web link".into());
    }
    let resp = m.client().get(page.as_str()).send().await.map_err(|e| e.to_string())?.error_for_status().map_err(|e| e.to_string())?;
    let final_url = resp.url().clone();
    // A page is text; a huge or binary answer is a file, not a page to read.
    if resp.content_length().is_some_and(|n| n > 8_000_000) {
        return Err("That's a large file, not a web page".into());
    }
    let html = resp.text().await.map_err(|e| e.to_string())?;
    Ok(crate::grabber::find_links(&html, &final_url))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(url: &str, torrent: bool) -> AddRequest {
        serde_json::from_value(serde_json::json!({
            "url": url, "filename": "name", "dir": "C:/Downloads", "start": true,
            "torrentFiles": if torrent { serde_json::json!([]) } else { serde_json::Value::Null },
        }))
        .unwrap()
    }

    #[test]
    fn accepts_every_kind_of_source() {
        assert!(check_add(&req("https://example.com/a.iso", false)).is_ok());
        assert!(check_add(&req("magnet:?xt=urn:btih:dd8255ecdc7ca55fb0bbf81323d87062db1f6d1c", true)).is_ok());
        assert!(check_add(&req("https://example.com/a.torrent", true)).is_ok());
        let file = std::env::temp_dir().join("swiftdl-test.torrent");
        std::fs::write(&file, b"d4:infod4:name1:aee").unwrap();
        assert!(check_add(&req(&file.to_string_lossy(), true)).is_ok(), "a .torrent file on disk");
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn refuses_other_sources() {
        assert!(check_add(&req("magnet:?xt=urn:btih:abc", false)).is_err(), "magnet only as a torrent");
        assert!(check_add(&req("file:///etc/passwd", false)).is_err());
        assert!(check_add(&req("C:/not/there.torrent", true)).is_err());
    }
}
