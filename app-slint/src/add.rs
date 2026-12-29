//! Adding downloads: the "New download" window and the "Add links" window.

use crate::app::{self, dress};
use crate::{Choice, LinksWindow, NewWindow, format, handoff, platform};
use slint::{CloseRequestResponse, ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use swiftdl_core::manager::AddRequest;
use swiftdl_core::{actions, media, torrent};

pub struct NewDownload {
    pub window: NewWindow,
    /// Counts address changes, so a slow answer for an old one is dropped.
    asked: u64,
    /// The person picked a folder, so a change of type leaves it alone.
    dir_picked: bool,
}

#[derive(Default)]
enum Looked {
    #[default]
    Nothing,
    File(actions::ProbeInfo),
    Failed(String),
}

/// The types Panel's composer offers, as the current app lists them.
const TYPES: [&str; 8] = ["Video", "Music", "Programs", "Compressed", "Torrents", "Documents", "Images", "Other"];

/// A checksum and mirrors, ready for the request.
type Extras = (Option<String>, Vec<String>);
/// The field that is wrong, and why.
type Wrong = (&'static str, &'static str);

/// The checksum and mirrors typed under "More options", or which of the two
/// is wrong and why.
fn extras(checksum: &str, mirrors: &str) -> Result<Extras, Wrong> {
    let sum = checksum.trim().to_ascii_lowercase();
    if !sum.is_empty() && !(sum.len() == 64 && sum.chars().all(|c| c.is_ascii_hexdigit())) {
        return Err(("checksum", "A SHA-256 is 64 letters and digits"));
    }
    let mirrors: Vec<String> = mirrors.split(|c: char| c.is_whitespace() || c == ',').filter(|m| !m.is_empty()).map(str::to_string).collect();
    let web = |m: &String| {
        let lower = m.to_ascii_lowercase();
        ["http://", "https://"].iter().any(|p| lower.len() > p.len() && lower.starts_with(p))
    };
    if !mirrors.iter().all(web) {
        return Err(("mirrors", "Mirrors are http(s) links, separated by spaces or commas"));
    }
    Ok(((!sum.is_empty()).then_some(sum), mirrors))
}

fn set_category(w: &NewWindow, category: &str) {
    w.set_category(category.into());
    w.set_type_index(TYPES.iter().position(|t| *t == category).unwrap_or(TYPES.len() - 1) as i32);
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::from(Rc::new(VecModel::from(items)))
}

/// The last part of a link's path, for when the server won't say.
pub fn name_from_url(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or_default().trim_end_matches('/');
    let last = path.rsplit('/').next().unwrap_or_default();
    let name = percent_encoding::percent_decode_str(last).decode_utf8_lossy();
    let name = clean_name_keeping(name.trim());
    if name.trim().is_empty() || !path.contains("://") || path.matches('/').count() < 3 { "download.bin".into() } else { name }
}

/// The folder chip: the last two names are enough to recognise it.
pub fn folder_label(path: &std::path::Path) -> String {
    let names: Vec<_> = path.components().filter_map(|c| match c {
        std::path::Component::Normal(n) => Some(n.to_string_lossy().into_owned()),
        _ => None,
    }).collect();
    if names.is_empty() { path.to_string_lossy().into_owned() } else { names[names.len().saturating_sub(2)..].join(" / ") }
}

fn set_folder(w: &NewWindow, dir: &std::path::Path) {
    w.set_folder(dir.to_string_lossy().as_ref().into());
    w.set_folder_label(folder_label(dir).into());
}

/// Forgets what was found for the previous address.
fn clear_found(w: &NewWindow) {
    w.set_ready(false);
    w.set_problem("".into());
    w.set_info("".into());
    w.set_size_text("".into());
    w.set_category("".into());
    w.set_connections("".into());
    w.set_folder("".into());
    w.set_folder_label("".into());
    w.set_duplicate("".into());
    w.set_sub("".into());
    w.set_bad("".into());
}

/// Whether a link needs choices the composer doesn't offer.
fn needs_handoff(url: &str) -> bool {
    !media::is_playlist_url(url) && (media::is_media_url(url) || torrent::is_torrent(url, None))
}

pub fn open_later(token: Option<u64>, url: Option<String>) {
    // As in the current app: browser downloads, videos and torrents get the
    // hand-off window.
    if token.is_some() || url.as_deref().is_some_and(needs_handoff) {
        handoff::open_later(token, url);
        return;
    }
    let _ = slint::invoke_from_event_loop(move || {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let label = format!("add-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        if let Err(e) = open(label, url) {
            swiftdl_core::applog::error(format!("could not open the New download window: {e}"));
        }
    });
}

fn open(label: String, url: Option<String>) -> Result<(), slint::PlatformError> {
    let window = NewWindow::new()?;
    wire(&window, label.clone());
    let look_now = app::with(|a| {
        let settings = a.settings_now();
        let address = url.unwrap_or_default();
        window.set_address(address.as_str().into());
        window.set_types(model(TYPES.iter().map(|t| SharedString::from(*t)).collect()));
        let add = NewDownload { window: window.clone_strong(), asked: 0, dir_picked: false };
        let _ = window.show();
        platform::to_front(window.window());
        dress!(&window, &settings);
        a.visible.lock().unwrap().insert(label.clone(), true);
        a.adds.insert(label.clone(), add);
        !address.is_empty()
    });
    if look_now == Some(true) {
        check(&label);
    }
    Ok(())
}

/// Closes a window once its own callback has returned.
fn close(label: String) {
    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
        app::with(|a| {
            a.visible.lock().unwrap().remove(&label);
            if let Some(add) = a.adds.remove(&label) {
                let _ = add.window.hide();
            }
        });
    });
}

fn check(label: &str) {
    let label = label.to_string();
    let Some(Some((mgr, url, name, asked))) = app::with(|a| {
        let mgr = a.mgr.clone();
        let add = a.adds.get_mut(&label)?;
        let w = &add.window;
        let url = w.get_address().trim().to_string();
        if url.is_empty() {
            return None;
        }
        add.asked += 1;
        add.dir_picked = false;
        clear_found(w);
        w.set_busy(true);
        w.set_host(format::host(&url).into());
        w.set_info("Looking it up…".into());
        w.set_duplicate(actions::duplicate_note(&mgr, &url).unwrap_or_default().into());
        let name = w.get_name().to_string();
        Some((mgr, url, name, add.asked))
    }) else {
        return;
    };
    if swiftdl_core::metalink::is_metalink(&url) {
        // A Metalink names its own file and mirrors: add it as it is.
        let label_later = label.clone();
        let work = async move { mgr.add_metalink(&url).await };
        app::later(work, move |result| match result {
            Ok(_) => close(label_later),
            Err(e) => {
                app::with(|a| {
                    if let Some(add) = a.adds.get(&label_later) {
                        add.window.set_busy(false);
                        add.window.set_info("".into());
                        add.window.set_problem(e.into());
                    }
                });
            }
        });
        return;
    }
    if media::is_playlist_url(&url) {
        open_links_later(Some(url));
        close(label);
        return;
    }
    if needs_handoff(&url) {
        handoff::open_later(None, Some(url));
        close(label);
        return;
    }
    let work = async move {
        match actions::probe_url(&mgr, url, vec![], Some(name)).await {
            Ok(info) => Looked::File(info),
            Err(e) => Looked::Failed(e),
        }
    };
    app::later(work, move |found| show_found(&label, asked, found));
}

fn show_found(label: &str, asked: u64, found: Looked) {
    app::with(|a| {
        let mgr = a.mgr.clone();
        let Some(add) = a.adds.get_mut(label).filter(|add| add.asked == asked) else { return };
        let w = add.window.clone_strong();
        w.set_busy(false);
        w.set_info("".into());
        match found {
            Looked::File(info) => {
                let connections = mgr.settings().connections;
                w.set_size_text(info.size.map_or_else(|| "Size unknown".into(), format::size).into());
                set_category(&w, &mgr.category(&info.filename));
                let size = info.size.map_or_else(|| "Unknown size".into(), format::size);
                let resume = if info.resumable { "can pause and resume" } else { "can't pause and resume" };
                w.set_sub(format!("{size} · {} · {resume}", w.get_host()).into());
                w.set_connections(if info.resumable { format!("⚡ Up to {connections} connections") } else { "⚡ Can't resume · 1 connection".into() }.into());
                w.set_name(info.filename.into());
                set_folder(&w, &info.dir);
                w.set_ready(true);
            }
            Looked::Failed(error) => {
                w.set_problem(format!("Couldn't look it up: {error}").into());
                // The download may still work: offer it under the link's name.
                let url = w.get_address().to_string();
                if url.starts_with("http") {
                    if w.get_name().is_empty() {
                        w.set_name(name_from_url(&url).into());
                    }
                    let category = mgr.category(&w.get_name());
                    set_category(&w, &category);
                    w.set_sub(format!("Unknown size · {}", w.get_host()).into());
                    set_folder(&w, &mgr.default_dir(&category));
                    w.set_ready(true);
                }
            }
            Looked::Nothing => {}
        }
    });
}

fn add_it(label: &str, start: bool) {
    let added = app::with(|a| {
        let Some(add) = a.adds.get(label) else { return false };
        let w = &add.window;
        let (checksum, mirrors) = match extras(&w.get_checksum(), &w.get_mirrors()) {
            Ok(found) => found,
            Err((field, why)) => {
                w.set_more(true);
                w.set_bad(field.into());
                w.set_problem(why.into());
                return false;
            }
        };
        let request = AddRequest {
            url: w.get_address().trim().to_string(),
            filename: clean_name_keeping(w.get_name().trim()),
            dir: w.get_folder().trim().into(),
            headers: vec![],
            start,
            window: None,
            format: None,
            subtitles: None,
            size: None,
            checksum,
            mirrors,
            torrent_files: None,
            torrent_prio: vec![],
        };
        if request.dir.as_os_str().is_empty() {
            w.set_problem("Choose a folder to save into.".into());
            return false;
        }
        match actions::check_add(&request) {
            Ok(()) => {
                a.mgr.add(request);
                true
            }
            Err(e) => {
                w.set_problem(e.into());
                false
            }
        }
    });
    if added == Some(true) {
        close(label.to_string());
    }
}

/// A typed file name with anything Windows won't take replaced.
pub fn clean_name_keeping(name: &str) -> String {
    name.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '_' } else { c }).collect::<String>().trim_end_matches(['.', ' ']).to_string()
}

fn wire(window: &NewWindow, label: String) {
    let l = label.clone();
    window.on_check(move || check(&l));
    let l = label.clone();
    window.on_address_edited(move || {
        app::with(|a| {
            if let Some(add) = a.adds.get_mut(&l) {
                add.asked += 1;
                clear_found(&add.window);
                add.window.set_busy(false);
            }
        });
    });
    let weak = window.as_weak();
    window.on_drag(move || {
        if let Some(w) = weak.upgrade() {
            platform::drag(w.window());
        }
    });
    let l = label.clone();
    window.on_paste(move || {
        let text = app::with(|a| a.main.invoke_pasted()).unwrap_or_default();
        let found = app::with(|a| {
            let add = a.adds.get_mut(&l)?;
            add.window.set_address(crate::links::first_url(&text)?.into());
            Some(())
        });
        if found.flatten().is_some() {
            check(&l);
        }
    });
    let l = label.clone();
    window.on_find(move || {
        open_links_later(None);
        close(l.clone());
    });
    let l = label.clone();
    window.on_browse(move || {
        // The picker runs its own message loop: nothing may be borrowed then.
        let Some(Some(window)) = app::with(|a| a.adds.get(&l).map(|add| add.window.clone_strong())) else { return };
        if let Some(dir) = platform::pick_folder(window.window(), &window.get_folder()) {
            set_folder(&window, &dir);
            app::with(|a| {
                if let Some(add) = a.adds.get_mut(&l) {
                    add.dir_picked = true;
                }
            });
        }
    });
    let l = label.clone();
    window.on_type_picked(move |at| {
        app::with(|a| {
            let mgr = a.mgr.clone();
            let Some(add) = a.adds.get(&l) else { return };
            let Some(name) = TYPES.get(at.max(0) as usize) else { return };
            set_category(&add.window, name);
            if !add.dir_picked {
                set_folder(&add.window, &mgr.default_dir(name));
            }
        });
    });
    let weak = window.as_weak();
    window.on_fit(move || {
        let weak = weak.clone();
        // Once the layout has settled.
        slint::Timer::single_shot(std::time::Duration::from_millis(30), move || {
            if let Some(w) = weak.upgrade()
                && w.global::<crate::Look>().get_name() == "panel"
            {
                w.window().set_size(slint::LogicalSize::new(500.0, w.get_want_height().min(640.0)));
            }
        });
    });
    let l = label.clone();
    window.on_add(move |start| add_it(&l, start));
    let l = label.clone();
    window.on_cancel(move || close(l.clone()));
    window.window().on_close_requested(move || {
        close(label.clone());
        CloseRequestResponse::HideWindow
    });
}

fn toggle(files: &ModelRc<Choice>, index: i32) {
    if let Some(mut choice) = files.row_data(index as usize) {
        choice.checked = !choice.checked;
        files.set_row_data(index as usize, choice);
    }
}

pub struct Links {
    pub window: LinksWindow,
    /// What "Download selected" adds: (address, title).
    found: Vec<(String, String)>,
}

/// Opens "Add links"; with a playlist address, lists that playlist.
pub fn open_links_later(playlist: Option<String>) {
    let _ = slint::invoke_from_event_loop(move || {
        if let Err(e) = open_links(playlist) {
            swiftdl_core::applog::error(format!("could not open Add links: {e}"));
        }
    });
}

fn open_links(playlist: Option<String>) -> Result<(), slint::PlatformError> {
    let window = LinksWindow::new()?;
    wire_links(&window);
    let mgr = app::with(|a| {
        let _ = window.show();
        platform::to_front(window.window());
        dress!(&window, &a.settings_now());
        window.set_playlist(playlist.is_some());
        window.set_busy(playlist.is_some());
        if let Some(old) = a.links.replace(Links { window: window.clone_strong(), found: vec![] }) {
            let _ = old.window.hide();
        }
        a.mgr.clone()
    });
    if let (Some(url), Some(mgr)) = (playlist, mgr) {
        let work = async move { media::playlist(mgr.client(), &url, vec![]).await.map_err(|e| format!("{e:#}")) };
        app::later(work, |result| match result {
            Ok(list) => {
                let entries = list.entries.into_iter().map(|e| (e.url, e.title)).collect();
                show_links(&list.title, entries, |(_, title)| (title.clone(), String::new()));
            }
            Err(e) => links_problem(&e),
        });
    }
    Ok(())
}

fn links_problem(error: &str) {
    app::with(|a| {
        if let Some(links) = &a.links {
            links.window.set_busy(false);
            links.window.set_problem(error.into());
        }
    });
}

fn show_links(heading: &str, found: Vec<(String, String)>, show: impl Fn(&(String, String)) -> (String, String)) {
    app::with(|a| {
        let Some(links) = &mut a.links else { return };
        links.window.set_busy(false);
        links.window.set_problem("".into());
        links.window.set_heading(format!("{heading} · {} found", found.len()).into());
        links.window.set_found(model(found.iter().map(|f| {
            let (label, detail) = show(f);
            Choice { label: label.into(), detail: detail.into(), checked: true }
        }).collect()));
        links.found = found;
    });
}

fn close_links() {
    slint::Timer::single_shot(std::time::Duration::ZERO, || {
        app::with(|a| {
            if let Some(links) = a.links.take() {
                let _ = links.window.hide();
            }
        });
    });
}

fn wire_links(window: &LinksWindow) {
    let weak = window.as_weak();
    window.on_drag(move || {
        if let Some(w) = weak.upgrade() {
            platform::drag(w.window());
        }
    });
    window.on_add_text(|| {
        let added = app::with(|a| a.links.as_ref().map_or(0, |l| a.mgr.add_links(&l.window.get_text())));
        match added {
            Some(n) if n > 0 => close_links(),
            _ => links_problem("No web links there."),
        }
    });
    window.on_find(|| {
        let asked = app::with(|a| {
            let links = a.links.as_ref()?;
            links.window.set_busy(true);
            links.window.set_problem("".into());
            Some((a.mgr.clone(), links.window.get_page().to_string()))
        });
        let Some(Some((mgr, page))) = asked else { return };
        let work = async move { actions::grab_page(&mgr, page).await };
        app::later(work, |result| match result {
            Ok(found) => {
                let found = found.into_iter().map(|f| (f.url, f.name)).collect();
                show_links("Links on the page", found, |(url, name)| (name.clone(), url.clone()));
            }
            Err(e) => links_problem(&e),
        });
    });
    window.on_toggle(|index| {
        app::with(|a| {
            if let Some(links) = &a.links {
                toggle(&links.window.get_found(), index);
            }
        });
    });
    window.on_select_all(|on| {
        app::with(|a| {
            if let Some(links) = &a.links {
                let found = links.window.get_found();
                for i in 0..found.row_count() {
                    if let Some(mut choice) = found.row_data(i) {
                        choice.checked = on;
                        found.set_row_data(i, choice);
                    }
                }
            }
        });
    });
    window.on_add_found(|| {
        let added = app::with(|a| {
            let Some(links) = &a.links else { return false };
            let checked: Vec<bool> = links.window.get_found().iter().map(|c| c.checked).collect();
            let chosen: Vec<(String, String)> = links.found.iter().zip(checked).filter(|(_, on)| *on).map(|(f, _)| f.clone()).collect();
            if chosen.is_empty() {
                return false;
            }
            if links.window.get_playlist() {
                let mode = ["high", "best", "audio"][(links.window.get_mode().max(0) as usize).min(2)];
                a.mgr.add_playlist(&chosen, mode);
            } else {
                let text: Vec<&str> = chosen.iter().map(|(url, _)| url.as_str()).collect();
                a.mgr.add_links(&text.join("\n"));
            }
            true
        });
        if added == Some(true) {
            close_links();
        }
    });
    window.on_cancel(close_links);
    window.window().on_close_requested(|| {
        close_links();
        CloseRequestResponse::HideWindow
    });
}

#[cfg(test)]
mod tests {
    use super::{clean_name_keeping, folder_label, name_from_url};

    #[test]
    fn names_are_taken_from_links_and_made_safe() {
        assert_eq!(name_from_url("https://a.test/dir/My%20file.zip?x=1#y"), "My file.zip");
        for bare in ["https://a.test", "https://a.test/", "nonsense", ""] {
            assert_eq!(name_from_url(bare), "download.bin", "{bare}");
        }
        assert_eq!(clean_name_keeping("a:b/c?.txt. "), "a_b_c_.txt");
    }

    #[test]
    fn the_folder_chip_shows_the_last_two_names() {
        let path = |p: &str| folder_label(std::path::Path::new(p));
        assert_eq!(path("C:/Users/me/Downloads/Video"), "Downloads / Video");
        assert_eq!(path("Downloads"), "Downloads");
    }
}

#[cfg(test)]
mod extras_tests {
    use super::extras;

    #[test]
    fn checks_the_sum_and_the_mirrors() {
        assert_eq!(extras("  ", ""), Ok((None, vec![])));
        let sum = "AB".repeat(32);
        let (got, mirrors) = extras(&sum, "https://a.test/x, http://b.test/x\nHTTPS://c.test/x").unwrap();
        assert_eq!((got, mirrors.len()), (Some("ab".repeat(32)), 3));
        for sum in ["abc", &"g".repeat(64), "é"] {
            assert_eq!(extras(sum, "").unwrap_err().0, "checksum", "{sum}");
        }
        for mirrors in ["ftp://a.test/x", "a.test", "https://", "é"] {
            assert_eq!(extras("", mirrors).unwrap_err().0, "mirrors", "{mirrors}");
        }
    }
}
