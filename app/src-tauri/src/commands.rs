//! Functions the UI calls through `invoke(...)`.

use crate::manager::{AddRequest, DownloadManager, Incoming, Item, Status, to_header_map};
use crate::settings::Settings;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::State;
use tauri_plugin_opener::OpenerExt;

type Mgr<'a> = State<'a, Arc<DownloadManager>>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppState {
    items: Vec<Item>,
    settings: Settings,
    pending: Vec<Incoming>,
    version: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeInfo {
    filename: String,
    size: Option<u64>,
    resumable: bool,
    category: String,
    dir: PathBuf,
}

#[tauri::command]
pub fn get_state(m: Mgr) -> AppState {
    AppState { items: m.snapshot(), settings: m.settings(), pending: m.take_pending(), version: env!("CARGO_PKG_VERSION") }
}

#[tauri::command]
pub async fn probe_url(m: Mgr<'_>, url: String, headers: Vec<(String, String)>, filename: Option<String>) -> Result<ProbeInfo, String> {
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
        let (filename, size) = tauri::async_runtime::spawn_blocking(move || crate::ftp::probe(&u)).await.map_err(|e| e.to_string())?.map_err(|e| format!("{e:#}"))?;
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

#[tauri::command]
pub fn default_dir(m: Mgr, filename: String) -> PathBuf {
    m.default_dir(&m.category(&filename))
}

#[tauri::command]
pub fn add_download(m: Mgr, req: AddRequest) -> Result<u64, String> {
    check_add(&req)?;
    Ok(m.add(req))
}

/// What a download may come from: web links, and for torrents also magnet
/// links and .torrent files on this computer.
fn check_add(req: &AddRequest) -> Result<(), String> {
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

#[tauri::command]
pub fn pause(m: Mgr, ids: Vec<u64>) {
    m.pause(&ids);
}

#[tauri::command]
pub fn resume(m: Mgr, ids: Vec<u64>) {
    m.resume(&ids);
}

#[tauri::command]
pub fn restart(m: Mgr, ids: Vec<u64>) {
    m.restart(&ids);
}

#[tauri::command]
pub fn remove(m: Mgr, ids: Vec<u64>, delete_files: bool) {
    m.remove(&ids, delete_files);
}

#[tauri::command]
pub fn check_files_exists(m: Mgr, ids: Vec<u64>) -> Vec<u64> {
    m.files_exists(&ids)
}

#[tauri::command]
pub fn open_file(m: Mgr, id: u64) -> Result<(), String> {
    let item = m.item(id).ok_or("not found")?;
    if !item.path.exists() {
        return Err("file not found at the saved location".into());
    }
    m.app_handle().opener().open_path(item.path.to_string_lossy(), None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn open_folder(m: Mgr, id: u64) -> Result<(), String> {
    let item = m.item(id).ok_or("not found")?;
    let target = if item.path.exists() { item.path.clone() } else { swiftdl_engine::part_path(&item.path) };
    if target.exists() {
        m.app_handle().opener().reveal_item_in_dir(target).map_err(|e| e.to_string())
    } else {
        let dir = item.path.parent().map(PathBuf::from).unwrap_or_default();
        m.app_handle().opener().open_path(dir.to_string_lossy(), None::<&str>).map_err(|e| e.to_string())
    }
}

#[tauri::command]
pub fn set_settings(m: Mgr, settings: Settings) {
    m.set_settings(settings);
}

#[tauri::command]
pub fn cancel_power(m: Mgr) {
    m.cancel_power();
}

#[tauri::command]
pub fn set_options(m: Mgr, id: u64, limit_kib: u64, when_done: crate::manager::WhenDone, remember: bool) -> Result<(), String> {
    m.set_options(id, limit_kib, when_done, remember)
}

#[tauri::command]
pub fn set_skipped_update_version(m: Mgr, version: String) {
    m.set_skipped_update_version(version);
}

/// Interface size (#29). Zooming the whole page, rather than with CSS zoom,
/// keeps the layout inside the window at any size.
#[tauri::command]
pub fn set_zoom(m: Mgr, percent: u32) {
    crate::main_zoom(m.app_handle(), percent);
}

/// The phone pairing link and QR code, as things stand.
#[tauri::command]
pub fn phone_link(m: Mgr) -> crate::phone::PhoneLink {
    crate::phone::status(&m)
}

/// The AI assistant (MCP) connection; `enable` turns it on.
#[tauri::command]
pub fn ai_setup(m: Mgr, enable: bool) -> crate::mcp::Setup {
    crate::mcp::setup(&m, enable)
}

/// Restarts SwiftDL (settings the running API can't change on the fly).
#[tauri::command]
pub fn restart_app(m: Mgr) {
    m.save();
    m.app_handle().restart();
}

/// Sets up what a phone needs and returns its link.
#[tauri::command]
pub fn connect_phone(m: Mgr) -> crate::phone::PhoneLink {
    crate::phone::connect(&m)
}

#[tauri::command]
pub fn open_url(m: Mgr, url: String) -> Result<(), String> {
    m.app_handle().opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn extension_dir(m: Mgr) -> Option<PathBuf> {
    crate::browser::bundled_extension_dir(m.app_handle())
}

#[tauri::command]
pub fn open_extension_folder(m: Mgr) -> Result<(), String> {
    let dir = crate::browser::bundled_extension_dir(m.app_handle()).ok_or("extension folder not found")?;
    m.app_handle().opener().open_path(dir.to_string_lossy(), None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_item(m: Mgr, id: u64) -> Option<Item> {
    m.item(id)
}

/// The browser download a "New download" window was opened for.
#[tauri::command]
pub fn confirm_info(m: Mgr, token: u64) -> Option<Incoming> {
    m.confirm_info(token)
}

#[tauri::command]
pub fn forget_confirm(m: Mgr, token: u64) {
    m.forget_confirm(token);
}

#[tauri::command]
pub fn show_main(m: Mgr) {
    crate::show_main_window(m.app_handle());
}

/// Newer release on GitHub for the chosen channel, if there is one.
#[tauri::command]
pub async fn check_update(m: Mgr<'_>, include_dev: bool) -> Result<Option<crate::updater::UpdateInfo>, String> {
    let found = crate::updater::check(m.client(), include_dev).await.map_err(|e| {
        crate::applog::info(format!("update check failed: {e:#}"));
        format!("{e:#}")
    })?;
    crate::updates::store_app(found.clone(), include_dev);
    Ok(found)
}

#[tauri::command]
pub fn open_log_folder(m: Mgr) -> Result<(), String> {
    let dir = crate::applog::dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    m.app_handle().opener().open_path(dir.to_string_lossy(), None::<&str>).map_err(|e| e.to_string())
}

/// "See in SwiftDL" on a download's card.
#[tauri::command]
pub fn show_item(m: Mgr, id: u64) {
    crate::mainwin::reveal(m.app_handle(), id);
}

/// The download a newly opened main window should show.
#[tauri::command]
pub fn take_reveal() -> Option<u64> {
    crate::mainwin::take_reveal()
}

/// What the automatic update checks have found so far.
#[tauri::command]
pub fn get_updates() -> crate::updates::Found {
    crate::updates::found()
}

/// A download window's "Minimize to tray" button.
#[tauri::command]
pub fn minimize_to_tray(m: Mgr, window: tauri::WebviewWindow) -> Result<(), String> {
    let running = m.download_of(window.label()).and_then(|id| m.item(id)).filter(|i| matches!(i.status, Status::Downloading | Status::Queued));
    crate::windows::to_tray(&window, running.as_ref()).map_err(|e| e.to_string())
}

/// Makes a download's card window as tall as its card, keeping its bottom edge.
#[tauri::command]
pub fn fit_window(window: tauri::WebviewWindow, height: f64) -> Result<(), String> {
    crate::windows::fit(&window, height).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn app_info() -> serde_json::Value {
    serde_json::json!({ "tag": crate::updater::current_tag(), "repo": crate::updater::REPO, "logFile": crate::applog::file() })
}

#[tauri::command]
pub fn integration_status()-> crate::browser::IntegrationStatus {
    crate::browser::status()
}

#[tauri::command]
pub fn open_store(m: Mgr, browser: String) -> Result<(), String> {
    crate::browser::open_store_in(m.app_handle(), &browser).map_err(|e| format!("{e:#}"))
}

/// Opens the log file in the system's text viewer, for bug reports.
#[tauri::command]
pub fn open_log(m: Mgr) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let p = crate::applog::file();
    if !p.exists() { crate::applog::line("log opened"); }
    m.app_handle().opener().open_path(p.to_string_lossy(), None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn open_extensions_page(browser: String) -> Result<(), String> {
    crate::browser::open_extensions_page(&browser).map_err(|e| format!("{e:#}"))
}

/// Runs off the main thread (async command), so the blocking picker is safe.
#[tauri::command]
pub async fn pick_folder(m: Mgr<'_>, start: Option<PathBuf>) -> Result<Option<PathBuf>, String> {
    use tauri_plugin_dialog::DialogExt;
    let mut dialog = m.app_handle().dialog().file();
    if let Some(dir) = start.filter(|d| d.is_dir()) {
        dialog = dialog.set_directory(dir);
    }
    Ok(dialog.blocking_pick_folder().and_then(|p| p.into_path().ok()))
}

#[tauri::command]
pub fn is_torrent_url(url: String, filename: Option<String>) -> bool {
    crate::torrent::is_torrent(&url, filename.as_deref())
}

#[tauri::command]
pub async fn probe_torrent(m: Mgr<'_>, url: String, headers: Vec<(String, String)>) -> Result<crate::torrent::TorrentInfo, String> {
    crate::torrent::probe(m.client(), &url, &to_header_map(&headers)).await.map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub fn is_media_url(url: String) -> bool {
    crate::media::is_media_url(url.trim())
}

/// What the video lookup is doing, when it is more than reading the page.
#[tauri::command]
pub fn probe_note() -> Option<String> {
    crate::media::PROBE_NOTE.lock().unwrap().clone()
}

#[tauri::command]
pub async fn probe_media(m: Mgr<'_>, url: String, headers: Vec<(String, String)>) -> Result<crate::media::MediaInfo, String> {
    crate::media::probe(m.client(), url.trim(), headers).await.map_err(|e| format!("{e:#}"))
}

/// A video-site link pasted into the main window: choose its quality in a
/// "New download" window, like a link caught from the browser.
/// Opens a link in the browser, marked so the SwiftDL extension lets the
/// browser keep the download (it carries your signed-in session).
#[tauri::command]
pub fn open_in_browser(app: tauri::AppHandle, url: String) -> Result<(), String> {
    let base = url.trim().split('#').next().unwrap_or_default().to_string();
    if !(base.starts_with("http://") || base.starts_with("https://")) {
        return Err("That isn't a web link".into());
    }
    app.opener().open_url(format!("{base}#swiftdl-browser"), None::<&str>).map_err(|e| e.to_string())
}

/// Site grabber: the links on one web page, for the user to pick from.
#[tauri::command]
pub async fn grab_page(m: Mgr<'_>, url: String) -> Result<Vec<crate::grabber::Found>, String> {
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

/// Whether a link is a playlist page (YouTube's /playlist?list=...).
#[tauri::command]
pub fn is_playlist_url(url: String) -> bool {
    crate::media::is_playlist_url(url.trim())
}

/// The videos of a playlist, to choose from.
#[tauri::command]
pub async fn probe_playlist(m: Mgr<'_>, url: String) -> Result<crate::media::Playlist, String> {
    crate::media::playlist(m.client(), url.trim(), vec![]).await.map_err(|e| format!("{e:#}"))
}

#[derive(serde::Deserialize)]
pub struct PlaylistPick {
    url: String,
    title: String,
}

/// Adds the chosen playlist videos as separate downloads ("high", "best" or "audio").
#[tauri::command]
pub fn add_playlist(m: Mgr, entries: Vec<PlaylistPick>, mode: String) -> usize {
    let list: Vec<(String, String)> = entries.into_iter().map(|e| (e.url, e.title)).collect();
    m.add_playlist(&list, &mode)
}

/// Downloads the file a Metalink describes, from all its mirrors.
#[tauri::command]
pub async fn add_metalink(m: Mgr<'_>, url: String) -> Result<(String, usize), String> {
    m.add_metalink(url.trim()).await
}

/// Puts a waiting download first in the queue.
#[tauri::command]
pub fn download_next(m: Mgr, id: u64) -> bool {
    m.download_next(id)
}

/// Assigns a waiting download to a named queue (empty means default).
#[tauri::command]
pub fn set_queue(m: Mgr, id: u64, queue: String) -> Result<(), String> {
    m.set_queue(id, queue)
}

/// Replaces a stopped download's address and resumes it.
#[tauri::command]
pub fn set_url(m: Mgr, id: u64, url: String) -> Result<(), String> {
    m.set_url(id, &url)
}

/// Adds every link in pasted text (lists and `[01-50]` patterns). Returns how many.
#[tauri::command]
pub fn add_links(m: Mgr, text: String) -> usize {
    m.add_links(&text)
}

#[tauri::command]
pub fn open_new_download(m: Mgr, url: String) {
    m.new_download_window(Incoming { url: url.trim().to_string(), filename: None, referrer: None, cookies: None, user_agent: None, method: None, body: None, content_type: None, qualities: None, pick: None });
}

#[tauri::command]
pub fn tools_status() -> crate::media::ToolsStatus {
    crate::media::tools_status()
}

#[tauri::command]
pub async fn install_tools(m: Mgr<'_>) -> Result<(), String> {
    crate::media::install_tools(m.client()).await.map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub async fn check_tools_update(m: Mgr<'_>) -> Result<Vec<crate::media::ToolUpdate>, String> {
    let found = crate::media::check_tools_update(m.client()).await.map_err(|e| {
        crate::applog::info(format!("tools update check failed: {e:#}"));
        format!("{e:#}")
    })?;
    crate::updates::store_tools(found.clone());
    Ok(found)
}

#[tauri::command]
pub async fn update_tools(m: Mgr<'_>) -> Result<(), String> {
    crate::media::update_tools(m.client()).await.map_err(|e| format!("{e:#}"))?;
    crate::updates::store_tools(Vec::new());
    Ok(())
}

/// What the tool download is doing, or `None` when idle.
#[tauri::command]
pub fn tools_note() -> Option<String> {
    crate::media::SETUP_NOTE.lock().unwrap().clone()
}

/// Installs the update the UI showed, re-checked here so the webview never
/// picks the file. On Windows the download is verified first; an installed copy
/// then runs the installer and quits so it can be replaced, a portable copy
/// replaces its own files and restarts. Elsewhere opens it in the browser.
#[tauri::command]
pub async fn install_update(m: Mgr<'_>, tag: String, include_dev: bool) -> Result<(), String> {
    // One install at a time, regardless of what the UI shows. The slot is
    // freed when this is dropped; a successful install ends the app.
    let Some(_slot) = crate::updater::begin_install() else {
        return Err("an update is already being installed".into());
    };
    install(&m, &tag, include_dev).await.map_err(|e| {
        crate::applog::line(&format!("update install failed: {e:#}"));
        format!("{e:#}")
    })
}

async fn install(m: &Mgr<'_>, tag: &str, include_dev: bool) -> anyhow::Result<()> {
    let update = crate::updater::check(m.client(), include_dev).await?.ok_or_else(|| anyhow::anyhow!("already up to date"))?;
    if update.tag != tag {
        anyhow::bail!("SwiftDL {} is now available; the banner shows the new release", update.tag);
    }
    if !update.can_install {
        m.app_handle().opener().open_url(update.asset.unwrap_or(update.url), None::<&str>)?;
        return Ok(());
    }
    let path = crate::updater::download(m.app_handle(), m.client(), &update).await?;
    m.save();
    crate::updater::emit_starting(m.app_handle(), update.size);
    if crate::browser::portable_dir().is_some() {
        let exe = crate::updater::update_portable(&path)?;
        // Let go of the single-instance lock, or the new copy just hands over
        // to this one and closes.
        tauri_plugin_single_instance::destroy(m.app_handle());
        std::process::Command::new(&exe).spawn().map_err(|e| anyhow::anyhow!("updated, but could not restart: {e}"))?;
    } else {
        crate::updater::run_installer(&path)?;
    }
    m.app_handle().exit(0);
    Ok(())
}

/// The Windows backdrop behind the main window, tinted light or dark
/// (`None` follows Windows).
#[tauri::command]
pub fn set_material(window: tauri::WebviewWindow, material: &str, dark: Option<bool>) -> Result<(), String> {
    use tauri::window::{Effect, EffectsBuilder};
    let effect = match material {
        "solid" => None,
        "acrylic" => Some(Effect::Acrylic),
        "mica" => Some(Effect::Mica),
        "micaalt" => Some(Effect::Tabbed),
        _ => return Err(format!("unknown material: {material}")),
    };
    window.set_theme(dark.map(|dark| if dark { tauri::Theme::Dark } else { tauri::Theme::Light })).map_err(|e| e.to_string())?;
    // One backdrop at a time: the old one would otherwise stay on top.
    window.set_effects(None).map_err(|e| e.to_string())?;
    match effect {
        Some(effect) => window.set_effects(EffectsBuilder::new().effect(effect).build()).map_err(|e| e.to_string()),
        None => Ok(()),
    }
}
