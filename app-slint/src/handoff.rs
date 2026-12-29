//! The window for a download caught from the browser, and for video and torrent
//! links: what app/ui/src/download.ts does before a download starts.

use crate::app::{self, dress};
use crate::tree::{LEVELS, Tree};
use crate::{HandoffWindow, TreeRow, add, format, formats, platform};
use slint::{CloseRequestResponse, ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use swiftdl_core::manager::{AddRequest, Incoming, to_header_map};
use swiftdl_core::{actions, media, torrent};

const CATEGORIES: [&str; 8] = ["Video", "Music", "Programs", "Compressed", "Torrents", "Documents", "Images", "Other"];

#[derive(Default)]
struct Video {
    streams: Vec<media::Stream>,
    qualities: Vec<media::Quality>,
    /// The values behind the subtitle list; the first is "none".
    subtitles: Vec<String>,
    /// The values behind the format and codec lists.
    formats: Vec<String>,
    codecs: Vec<String>,
}

pub struct Handoff {
    pub window: HandoffWindow,
    token: Option<u64>,
    url: String,
    headers: Vec<(String, String)>,
    /// The name the browser knew.
    suggested: Option<String>,
    /// The name it was saved under in the browser, extension or not.
    browser_name: Option<String>,
    known: Option<Vec<media::Quality>>,
    picked: Option<usize>,
    video: Video,
    tree: Tree,
    size: Option<u64>,
    /// The person chose the folder: the category no longer moves it.
    folder_chosen: bool,
    /// Says how the look-up is going.
    waiting: Timer,
    /// Says how the tool download is going.
    tools: Timer,
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::from(Rc::new(VecModel::from(items)))
}

fn strings(items: impl IntoIterator<Item = impl Into<SharedString>>) -> ModelRc<SharedString> {
    model(items.into_iter().map(Into::into).collect())
}

/// A SHA-256 as typed: lower case, or `None` if it isn't one. Empty is fine.
pub fn checksum(text: &str) -> Option<Option<String>> {
    let sum = text.trim().to_lowercase();
    if sum.is_empty() {
        return Some(None);
    }
    (sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit())).then_some(Some(sum))
}

/// The other addresses typed, or `None` if one isn't a web link.
pub fn mirrors(text: &str) -> Option<Vec<String>> {
    let list: Vec<String> = text.split([' ', ',', '\n', '\t', '\r']).filter(|m| !m.is_empty()).map(str::to_string).collect();
    list.iter()
        .all(|m| {
            let lower = m.to_ascii_lowercase();
            lower.strip_prefix("http://").or_else(|| lower.strip_prefix("https://")).is_some_and(|rest| !rest.is_empty())
        })
        .then_some(list)
}

/// Runs `f` on one hand-off window's state, if it is still open.
fn with<R>(label: &str, f: impl FnOnce(&mut Handoff) -> R) -> Option<R> {
    app::with(|a| a.handoffs.get_mut(label).map(f)).flatten()
}

pub fn open_later(token: Option<u64>, url: Option<String>) {
    let _ = slint::invoke_from_event_loop(move || {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let label = match token {
            Some(token) => format!("new-{token}"),
            None => format!("link-{}", NEXT.fetch_add(1, Ordering::Relaxed)),
        };
        if let Err(e) = open(label, token, url) {
            swiftdl_core::applog::error(format!("could not open the New download window: {e}"));
        }
    });
}

fn open(label: String, token: Option<u64>, url: Option<String>) -> Result<(), slint::PlatformError> {
    let window = HandoffWindow::new()?;
    wire(&window, label.clone());
    app::with(|a| {
        let incoming = token.and_then(|t| a.mgr.confirm_info(t));
        let settings = a.settings_now();
        let url = incoming.as_ref().map(|i| i.url.clone()).or(url).unwrap_or_default();
        let browser_name = incoming.as_ref().and_then(|i| i.filename.clone());
        let video = media::is_media_url(&url);
        let torrent = !video && torrent::is_torrent(&url, browser_name.as_deref());
        window.set_kind(if video { "video" } else if torrent { "torrent" } else { "file" }.into());
        window.set_address(url.as_str().into());
        // A form download is not compared: its address alone says too little.
        let posted = incoming.as_ref().is_some_and(|i| swiftdl_core::manager::post_body(&i.headers()).is_some());
        if !posted {
            window.set_duplicate(actions::duplicate_note(&a.mgr, &url).unwrap_or_default().into());
        }
        window.set_sub(match () {
            _ if torrent && url.starts_with("magnet:") => "Magnet link".into(),
            _ if torrent => "Torrent".into(),
            _ => SharedString::from(format::host(&url)),
        });
        window.set_category(if video { "Video" } else if torrent { "Torrents" } else { "Other" }.into());
        window.set_categories(strings(CATEGORIES));
        window.set_levels(strings(LEVELS.iter().map(|l| l.0)));
        let folder = if video { settings.category_dir("Video") } else { settings.download_dir.clone() };
        window.set_folder(folder.to_string_lossy().as_ref().into());
        window.set_status(match () {
            _ if video => "Getting video details…",
            _ if url.starts_with("magnet:") => "Finding peers who share it. This can take a few seconds.",
            _ => "Reading the file list…",
        }.into());
        let handoff = Handoff {
            window: window.clone_strong(),
            token,
            url,
            headers: incoming.as_ref().map(Incoming::headers).unwrap_or_default(),
            suggested: incoming.as_ref().and_then(Incoming::suggested_name),
            browser_name,
            known: incoming.as_ref().and_then(|i| i.qualities.clone()).filter(|q| !q.is_empty()),
            picked: incoming.as_ref().and_then(|i| i.pick),
            video: Video::default(),
            tree: Tree::default(),
            size: None,
            folder_chosen: false,
            waiting: Timer::default(),
            tools: Timer::default(),
        };
        let _ = window.show();
        fit(&window);
        platform::to_front(window.window());
        dress!(&window, &settings);
        a.visible.lock().unwrap().insert(label.clone(), true);
        a.handoffs.insert(label.clone(), handoff);
    });
    match window.get_kind().as_str() {
        "video" => look_for_tools(&label),
        "torrent" => probe_torrent(&label),
        _ => probe_file(&label),
    }
    Ok(())
}

/// Makes the window as tall as its content.
fn fit(window: &HandoffWindow) {
    let width = match window.get_kind().as_str() {
        "torrent" => 730.0,
        // Four buttons along the bottom.
        "video" => 550.0,
        _ => 520.0,
    };
    let height = window.get_want_height().min(780.0);
    window.window().set_size(slint::LogicalSize::new(width, height));
}

fn close(label: String) {
    Timer::single_shot(Duration::ZERO, move || {
        app::with(|a| {
            a.visible.lock().unwrap().remove(&label);
            if let Some(handoff) = a.handoffs.remove(&label) {
                let _ = handoff.window.hide();
                if let Some(token) = handoff.token {
                    a.mgr.forget_confirm(token);
                }
            }
        });
    });
}

fn probe_file(label: &str) {
    let Some(mgr) = app::with(|a| a.mgr.clone()) else { return };
    let Some((url, headers, suggested)) = with(label, |h| (h.url.clone(), h.headers.clone(), h.suggested.clone())) else { return };
    let label = label.to_string();
    let backend = mgr.clone();
    let work = async move { actions::probe_url(&backend, url, headers, suggested).await };
    app::later(work, move |found| {
        with(&label, |h| {
            let w = &h.window;
            // The browser's name wins: it is what the site called the file.
            let (name, category, folder) = match &found {
                Ok(info) => match &h.suggested {
                    Some(name) => {
                        let category = mgr.category(name);
                        (name.clone(), category.clone(), mgr.default_dir(&category))
                    }
                    None => (info.filename.clone(), info.category.clone(), info.dir.clone()),
                },
                Err(_) => {
                    let name = h.browser_name.as_deref().and_then(|n| n.rsplit(['\\', '/']).next()).filter(|n| !n.is_empty()).map_or_else(|| add::name_from_url(&h.url), str::to_string);
                    let category = mgr.category(&name);
                    (name, category.clone(), mgr.default_dir(&category))
                }
            };
            match found {
                Ok(info) => {
                    h.size = info.size;
                    w.set_size_text(info.size.map_or_else(|| "Unknown size".into(), format::size).into());
                    let connections = mgr.settings().connections;
                    w.set_size_note(if info.resumable { format!("Resumable · up to {connections} connections") } else { "Can't resume · 1 connection".into() }.into());
                }
                Err(e) => {
                    w.set_size_text("Unknown size".into());
                    w.set_size_error(format!("Couldn't check the file: {e}").into());
                }
            }
            w.set_category(category.as_str().into());
            w.set_category_index(CATEGORIES.iter().position(|c| *c == category).unwrap_or(CATEGORIES.len() - 1) as i32);
            w.set_name(name.into());
            if !h.folder_chosen {
                w.set_folder(folder.to_string_lossy().as_ref().into());
            }
            w.set_ready(true);
        });
    });
}

fn probe_torrent(label: &str) {
    let Some(mgr) = app::with(|a| a.mgr.clone()) else { return };
    let Some((url, headers)) = with(label, |h| (h.url.clone(), h.headers.clone())) else { return };
    let label = label.to_string();
    let work = async move { torrent::probe(mgr.client(), &url, &to_header_map(&headers)).await.map_err(|e| format!("{e:#}")) };
    app::later(work, move |found| {
        with(&label, |h| match found {
            Ok(info) => {
                h.tree = Tree::new(info.files.iter().map(|f| (f.path.as_str(), f.size)));
                h.window.set_name(info.name.into());
                draw_tree(h);
            }
            Err(e) => {
                h.window.set_problem("failed".into());
                h.window.set_status(e.into());
            }
        });
    });
}

fn draw_tree(h: &mut Handoff) {
    let w = &h.window;
    let rows = h.tree.lines().into_iter().map(|l| TreeRow {
        key: l.key,
        depth: l.depth as i32,
        folder: l.folder,
        open: l.open,
        check: i32::from(l.check),
        name: l.name.into(),
        size: format::size(l.size).into(),
        priority: l.priority.into(),
        level: LEVELS.iter().position(|level| level.0 == l.priority).map_or(-1, |i| i as i32),
    });
    w.set_rows(model(rows.collect()));
    w.set_all_check(i32::from(h.tree.check_all()));
    let (chosen, count) = (h.tree.chosen().len(), h.tree.count());
    w.set_selected(format!("{chosen} of {count} file{} · {}", if count == 1 { "" } else { "s" }, format::size(h.tree.chosen_size())).into());
    w.set_ready(chosen > 0);
}

/// Video sites need three small programs, downloaded once if the person agrees.
fn look_for_tools(label: &str) {
    let t = media::tools_status();
    let missing: Vec<&str> = [(!t.ytdlp, "yt-dlp"), (!t.deno, "deno"), (!t.ffmpeg && t.ffmpeg_downloadable, "ffmpeg")].iter().filter(|m| m.0).map(|m| m.1).collect();
    if missing.is_empty() {
        probe_video(label);
        return;
    }
    let megabytes = if t.ytdlp { 0 } else { 18 } + if t.deno { 0 } else { 40 } + if !t.ffmpeg && t.ffmpeg_downloadable { 130 } else { 0 };
    with(label, |h| {
        let w = &h.window;
        w.set_tools_title(if missing.len() == 1 { "Video downloads need one more program" } else { "Video downloads need a few programs" }.into());
        w.set_tools_text(format!("{} · about {megabytes} MB, downloaded once from their official GitHub releases.", missing.join(", ")).into());
        w.set_tools_dir(format!("{}{}", t.dir.to_string_lossy(), if t.portable { " (portable: stays beside the app)" } else { "" }).into());
        w.set_tools_needed(true);
    });
}

fn install_tools(label: String) {
    let Some(mgr) = app::with(|a| a.mgr.clone()) else { return };
    with(&label, |h| {
        h.window.set_tools_busy(true);
        h.window.set_problem("".into());
        let weak = h.window.as_weak();
        h.tools.start(TimerMode::Repeated, Duration::from_millis(250), move || {
            if let (Some(w), Some(note)) = (weak.upgrade(), media::SETUP_NOTE.lock().unwrap().clone()) {
                w.set_tools_note(note.into());
            }
        });
    });
    let work = async move { media::install_tools(mgr.client()).await.map_err(|e| format!("{e:#}")) };
    app::later(work, move |result| {
        with(&label, |h| {
            h.tools.stop();
            h.window.set_tools_busy(false);
            match &result {
                Ok(()) => h.window.set_tools_needed(false),
                Err(e) => h.window.set_tools_note(e.as_str().into()),
            }
        });
        if result.is_ok() {
            probe_video(&label);
        }
    });
}

fn probe_video(label: &str) {
    let Some(mgr) = app::with(|a| a.mgr.clone()) else { return };
    let Some((url, headers, known)) = with(label, |h| (h.url.clone(), h.headers.clone(), h.known.clone())) else { return };
    // The extension may have read the qualities from the page already.
    if let Some(qualities) = known {
        with(label, |h| {
            let title = h.browser_name.as_deref().map_or_else(|| "video".to_string(), |n| formats::with_ext(n, "x").trim_end_matches(".x").to_string());
            show_video(h, &title, qualities, vec![], vec![]);
        });
        return;
    }
    with(label, |h| {
        let weak = h.window.as_weak();
        let site = format::host(&h.url);
        let started = Instant::now();
        h.waiting.start(TimerMode::Repeated, Duration::from_millis(500), move || {
            let Some(w) = weak.upgrade() else { return };
            let seconds = started.elapsed().as_secs();
            let text = match media::PROBE_NOTE.lock().unwrap().clone() {
                Some(note) => note.replace(" · ", "… "),
                None if seconds < 3 => "Getting video details…".into(),
                None => format!("Asking {site} about this video… {seconds} s"),
            };
            w.set_status(text.into());
        });
    });
    let label = label.to_string();
    let work = async move { media::probe(mgr.client(), &url, headers).await.map_err(|e| format!("{e:#}")) };
    app::later(work, move |found| {
        with(&label, |h| {
            h.waiting.stop();
            match found {
                Ok(info) => {
                    // A stream's own title is just its playlist's name, so the
                    // page's title from the browser is better.
                    let path = h.url.split(['?', '#']).next().unwrap_or_default().to_ascii_lowercase();
                    let stream = path.ends_with(".m3u8") || path.ends_with(".mpd");
                    let title = h.browser_name.as_deref().filter(|_| stream).map_or(info.title, |n| formats::with_ext(n, "x").trim_end_matches(".x").to_string());
                    show_video(h, &title, info.qualities, info.streams, info.subtitles);
                }
                Err(e) => {
                    h.window.set_problem("failed".into());
                    h.window.set_status(e.into());
                }
            }
        });
    });
}

fn show_video(h: &mut Handoff, title: &str, qualities: Vec<media::Quality>, streams: Vec<media::Stream>, subtitles: Vec<media::Subtitle>) {
    let w = h.window.clone_strong();
    let Some(first) = qualities.first() else {
        w.set_problem("failed".into());
        w.set_status("Nothing to download was found on that page.".into());
        return;
    };
    w.set_name(formats::safe_file_name(&format!("{title}.{}", first.ext), &first.ext).into());
    w.set_legacy(streams.is_empty());
    let manual = subtitles.iter().filter(|s| !s.auto).count();
    let mut codes = vec![String::new()];
    let mut names = vec!["None".to_string()];
    for s in &subtitles {
        codes.push(s.code.clone());
        names.push(format!("{}{}", s.name, if s.auto { " (auto-generated)" } else { "" }));
    }
    if manual > 1 {
        codes.push("all,-live_chat".into());
        names.push(format!("All languages ({manual})"));
    }
    w.set_subtitles(if subtitles.is_empty() { model(vec![]) } else { strings(names) });
    h.video = Video { streams, qualities, subtitles: codes, ..Default::default() };
    if h.video.streams.is_empty() {
        // A site with no stream details: just the quality list.
        let list = &h.video.qualities;
        w.set_qualities(strings(list.iter().map(|q| format!("{}{}", q.label, q.size.map(|s| format!(" · {}", format::size(s))).unwrap_or_default()))));
        let fits = |label: &str| label.split_once('p').and_then(|(n, _)| n.parse::<u64>().ok()).is_some_and(|n| n <= 1080);
        let preferred = h.picked.filter(|p| *p < list.len()).or_else(|| list.iter().position(|q| fits(&q.label))).unwrap_or(0);
        w.set_quality_index(preferred as i32);
    } else {
        let audio = !formats::audios(&h.video.streams).is_empty();
        w.set_types(strings(if audio { vec!["Video", "Audio only"] } else { vec!["Video"] }));
        w.set_video_streams(strings(std::iter::once("None (audio only)".to_string()).chain(formats::videos(&h.video.streams).into_iter().map(formats::video_label))));
        w.set_audio_streams(strings(std::iter::once("None".to_string()).chain(formats::audios(&h.video.streams).into_iter().map(formats::audio_label))));
        fill_formats(h);
        fill_codecs(h);
        fill_qualities(h);
    }
    w.set_found(true);
    apply(h);
}

fn at(values: &[String], index: i32) -> &str {
    values.get(index.max(0) as usize).map(String::as_str).unwrap_or_default()
}

/// Refills a list, staying on the same value if it is still offered.
fn keep(old: &str, values: &[String]) -> i32 {
    values.iter().position(|v| v == old).unwrap_or(0) as i32
}

fn fill_formats(h: &mut Handoff) {
    let w = &h.window;
    let old = at(&h.video.formats, w.get_format_index()).to_string();
    let (values, labels): (Vec<_>, Vec<_>) = formats::formats(&h.video.streams, w.get_type_index() == 1).into_iter().unzip();
    w.set_formats(strings(labels));
    w.set_format_index(keep(&old, &values));
    h.video.formats = values;
}

fn fill_codecs(h: &mut Handoff) {
    let w = &h.window;
    let old = at(&h.video.codecs, w.get_codec_index()).to_string();
    let container = at(&h.video.formats, w.get_format_index());
    let (values, labels): (Vec<_>, Vec<_>) = formats::codecs(&h.video.streams, w.get_type_index() == 1, container).into_iter().unzip();
    w.set_codecs(strings(labels));
    w.set_codec_index(keep(&old, &values));
    h.video.codecs = values;
}

fn choices<'a>(h: &'a Handoff) -> Vec<formats::Choice<'a>> {
    let w = &h.window;
    formats::choices(&h.video.streams, w.get_type_index() == 1, at(&h.video.formats, w.get_format_index()), at(&h.video.codecs, w.get_codec_index()))
}

fn fill_qualities(h: &mut Handoff) {
    let w = h.window.clone_strong();
    let previous = slint::Model::row_data(&w.get_qualities(), w.get_quality_index().max(0) as usize).and_then(|l| l.split_once('p').and_then(|(n, _)| n.parse().ok()));
    let list = choices(h);
    w.set_qualities(strings(list.iter().map(|c| c.label.clone())));
    w.set_quality_index(formats::default_choice(&list, previous) as i32);
}

/// The stream chosen under "All formats"; the first line of each list is none.
fn manual_streams(h: &Handoff) -> (Option<&media::Stream>, Option<&media::Stream>) {
    let w = &h.window;
    let nth = |list: Vec<&'_ media::Stream>, i: i32| (i > 0).then(|| list.get(i as usize - 1).map(|s| s.id.clone())).flatten();
    let video = nth(formats::videos(&h.video.streams), w.get_video_index());
    let audio = nth(formats::audios(&h.video.streams), w.get_audio_index());
    let find = |id: Option<String>| id.and_then(|id| h.video.streams.iter().find(|s| s.id == id));
    (find(video), find(audio))
}

fn simple_pick(h: &Handoff) -> formats::Pick {
    let w = &h.window;
    if h.video.streams.is_empty() {
        return h.video.qualities.get(w.get_quality_index().max(0) as usize).map_or_else(Default::default, |q| formats::Pick {
            format: q.format.clone(),
            ext: q.ext.clone(),
            size: q.size,
            ok: true,
            // Sound-only lines have no picture to hold subtitles.
            has_video: !["m4a", "mp3", "opus"].contains(&q.ext.as_str()),
            ..Default::default()
        });
    }
    let list = choices(h);
    formats::simple(&h.video.streams, w.get_type_index() == 1, at(&h.video.formats, w.get_format_index()), list.get(w.get_quality_index().max(0) as usize))
}

fn pick(h: &Handoff) -> formats::Pick {
    if !h.window.get_all_formats() {
        return simple_pick(h);
    }
    let (video, audio) = manual_streams(h);
    formats::manual(video, audio, formats::CONTAINERS[(h.window.get_container_index().max(0) as usize).min(2)])
}

/// Shows what the choice on screen would download.
fn apply(h: &mut Handoff) {
    let w = h.window.clone_strong();
    let p = pick(h);
    w.set_embed_enabled(p.has_video);
    if !p.has_video {
        w.set_embed(false);
    }
    let about = [p.about.as_str(), p.warning.as_str()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("  ·  ");
    w.set_about(about.into());
    w.set_about_bad(!p.ok && !p.warning.is_empty());
    if !p.ext.is_empty() {
        let category = if ["m4a", "opus"].contains(&p.ext.as_str()) || !p.has_video { "Music" } else { "Video" };
        w.set_name(formats::with_ext(&w.get_name(), &p.ext).into());
        w.set_category(category.into());
        if !h.folder_chosen
            && let Some(dir) = app::with_settings(|s| s.category_dir(category))
        {
            w.set_folder(dir.to_string_lossy().as_ref().into());
        }
    }
    h.size = p.size;
    w.set_ready(p.ok);
}

fn choice_changed(h: &mut Handoff, what: &str) {
    let w = h.window.clone_strong();
    match what {
        "type" => {
            fill_formats(h);
            fill_codecs(h);
            fill_qualities(h);
        }
        "format" => {
            fill_codecs(h);
            fill_qualities(h);
        }
        "codec" => fill_qualities(h),
        "more" if w.get_all_formats() => {
            // Start from what the simple choice would download.
            let p = simple_pick(h);
            let index = |list: Vec<&media::Stream>| list.iter().position(|s| p.format.split('+').any(|id| id == s.id)).map_or(0, |i| i as i32 + 1);
            w.set_video_index(index(formats::videos(&h.video.streams)));
            w.set_audio_index(index(formats::audios(&h.video.streams)));
            w.set_container_index(formats::CONTAINERS.iter().position(|c| *c == p.ext).unwrap_or(0) as i32);
        }
        "video" => {
            let (video, _) = manual_streams(h);
            let ready = video.is_some_and(|v| v.kind == "both");
            // A ready-made file carries its own sound; else offer the best.
            if ready {
                w.set_audio_index(0);
            } else if video.is_some() && w.get_audio_index() == 0 {
                let audio = formats::audios(&h.video.streams);
                let best = formats::audio_for(&h.video.streams, "mp4").and_then(|b| audio.iter().position(|s| s.id == b.id));
                w.set_audio_index(best.map_or(0, |i| i as i32 + 1));
            }
        }
        _ => {}
    }
    if w.get_all_formats() {
        w.set_audio_enabled(!manual_streams(h).0.is_some_and(|v| v.kind == "both"));
    }
    apply(h);
}

fn add_it(label: &str, start: bool) {
    let added = app::with(|a| {
        let h = a.handoffs.get(label)?;
        let w = &h.window;
        if !w.get_ready() {
            return None;
        }
        let kind = w.get_kind();
        let mut request = AddRequest {
            url: h.url.clone(),
            filename: add::clean_name_keeping(w.get_name().trim()),
            dir: PathBuf::from(w.get_folder().as_str()),
            headers: h.headers.clone(),
            start,
            // This window becomes the download's progress window.
            window: start.then(|| label.to_string()),
            format: None,
            subtitles: None,
            size: None,
            checksum: None,
            mirrors: vec![],
            torrent_files: None,
            torrent_prio: vec![],
        };
        match kind.as_str() {
            "video" => {
                let p = pick(h);
                let code = h.video.subtitles.get(w.get_subtitle_index().max(0) as usize).cloned().unwrap_or_default();
                request.filename = formats::safe_file_name(&w.get_name(), &p.ext);
                request.subtitles = (!code.is_empty()).then(|| format!("{}:{code}", if w.get_embed() && p.has_video { "embed" } else { "file" }));
                request.format = Some(p.format);
                request.size = p.size;
            }
            "torrent" => {
                let (files, prio) = h.tree.request();
                request.torrent_files = Some(files);
                request.torrent_prio = prio;
                request.size = Some(h.tree.chosen_size());
            }
            _ => {
                let (sum, others) = (checksum(&w.get_checksum()), mirrors(&w.get_mirrors()));
                w.set_sum_bad(sum.is_none());
                w.set_mirrors_bad(others.is_none());
                request.checksum = sum?;
                request.mirrors = others?;
            }
        }
        if let Err(e) = actions::check_add(&request) {
            w.set_problem(format!("Couldn't add the download: {e}").into());
            return None;
        }
        Some(a.mgr.add(request))
    });
    let Some(Some(id)) = added else { return };
    let label = label.to_string();
    Timer::single_shot(Duration::ZERO, move || {
        app::with(|a| {
            if let Some(handoff) = a.handoffs.remove(&label) {
                let _ = handoff.window.hide();
                if let Some(token) = handoff.token {
                    a.mgr.forget_confirm(token);
                }
            }
            a.visible.lock().unwrap().remove(&label);
            if start {
                a.open_download(label.clone(), id);
            }
        });
    });
}

fn wire(window: &HandoffWindow, label: String) {
    let weak = window.as_weak();
    window.on_drag(move || {
        if let Some(w) = weak.upgrade() {
            platform::drag(w.window());
        }
    });
    let weak = window.as_weak();
    window.on_minimize(move || {
        if let Some(w) = weak.upgrade() {
            w.window().set_minimized(true);
        }
    });
    let weak = window.as_weak();
    window.on_fit(move || {
        // After the layout has settled.
        let weak = weak.clone();
        Timer::single_shot(Duration::ZERO, move || {
            if let Some(w) = weak.upgrade() {
                fit(&w);
            }
        });
    });
    let l = label.clone();
    window.on_dismiss(move || close(l.clone()));
    let l = label.clone();
    window.on_browse(move || {
        // The picker runs its own message loop: nothing may be borrowed then.
        let Some(window) = with(&l, |h| h.window.clone_strong()) else { return };
        if let Some(dir) = platform::pick_folder(window.window(), &window.get_folder()) {
            window.set_folder(dir.to_string_lossy().as_ref().into());
            with(&l, |h| h.folder_chosen = true);
        }
    });
    let l = label.clone();
    window.on_category_picked(move || {
        app::with(|a| {
            let mgr = a.mgr.clone();
            if let Some(h) = a.handoffs.get(&l) {
                let category = CATEGORIES[(h.window.get_category_index().max(0) as usize).min(CATEGORIES.len() - 1)];
                h.window.set_category(category.into());
                if !h.folder_chosen {
                    h.window.set_folder(mgr.default_dir(category).to_string_lossy().as_ref().into());
                }
            }
        });
    });
    let l = label.clone();
    window.on_add(move |start| add_it(&l, start));
    let l = label.clone();
    window.on_changed_choice(move |what| {
        // Run once the list that asked has finished: refilling rebuilds it.
        let (label, what) = (l.clone(), what.to_string());
        Timer::single_shot(Duration::ZERO, move || {
            with(&label, |h| choice_changed(h, &what));
        });
    });
    let l = label.clone();
    window.on_install_tools(move || install_tools(l.clone()));
    let l = label.clone();
    window.on_tree(move |action, key, level| {
        let (label, action) = (l.clone(), action.to_string());
        // The row that asked is rebuilt: act once it has returned.
        Timer::single_shot(Duration::ZERO, move || {
            with(&label, |h| {
                match action.as_str() {
                    "all" => h.tree.toggle_all(),
                    "tick" => h.tree.toggle(key),
                    "open" => h.tree.open_or_close(key),
                    "priority" => h.tree.set_priority(key, level.max(0) as usize),
                    _ => {}
                }
                draw_tree(h);
            });
        });
    });
    window.window().on_close_requested(move || {
        close(label.clone());
        CloseRequestResponse::HideWindow
    });
}

#[cfg(test)]
mod tests {
    use super::{checksum, mirrors};

    #[test]
    fn typed_checksums_and_mirrors_are_checked() {
        assert_eq!(checksum("  "), Some(None));
        let sum = "A".repeat(64);
        assert_eq!(checksum(&sum), Some(Some("a".repeat(64))));
        assert_eq!(checksum("abc"), None);
        assert_eq!(checksum(&"g".repeat(64)), None);
        assert_eq!(mirrors(""), Some(vec![]));
        assert_eq!(mirrors("https://a.test/x, HTTP://b.test/y\n").map(|m| m.len()), Some(2));
        assert_eq!(mirrors("ftp://a.test/x"), None);
        assert_eq!(mirrors("https://"), None);
    }
}
