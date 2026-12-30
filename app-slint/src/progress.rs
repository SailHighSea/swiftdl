//! Each download's progress window, its taskbar bar, and the tray icon it
//! gets when put away.

use crate::app::{self, App, dress};
use crate::panel::Watched;
use crate::{DownloadWindow, MiniTray, Pair, Part, format, platform};
use slint::{CloseRequestResponse, ComponentHandle, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;
use swiftdl_core::manager::{Item, Status, WhenDone};
use swiftdl_core::torrent::FileProgress;
use swiftdl_core::trayart;

const THEN: [&str; 4] = ["nothing", "close", "sleep", "shutdown"];

/// The bar for a set of running downloads: none, a fraction, or a pulse
/// (negative) while no size is known.
pub fn overall<'a>(items: impl Iterator<Item = &'a Item>) -> Option<f32> {
    let (mut any, mut done, mut total) = (false, 0u64, 0u64);
    for i in items.filter(|i| i.status == Status::Downloading) {
        any = true;
        if let Some(size) = i.size.filter(|s| *s > 0) {
            done += i.downloaded.min(size);
            total += size;
        }
    }
    any.then(|| if total == 0 { -1.0 } else { (done as f64 / total as f64) as f32 })
}

fn picture(look: trayart::Look) -> slint::Image {
    let side = trayart::SIZE as u32;
    slint::Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&trayart::draw(look), side, side))
}

/// The title bar's words: how far, or how it ended.
fn caption(item: &Item) -> String {
    match item.status {
        Status::Completed => "Download complete".into(),
        Status::Error => "Download failed".into(),
        _ => match format::progress(item) {
            p if p < 0.0 => format!("{} · {}", format::status(item), item.filename),
            p => format!("{}% · {}", (p * 100.0).floor(), item.filename),
        },
    }
}

/// Where each part of each download was last seen, by (download, where the part
/// starts in the file): its position, when, and its speed.
pub type Marks = HashMap<(u64, u64), (u64, Instant, f64)>;

/// One part's speed from how far it moved since the last look.
fn track(old: Option<(u64, Instant, f64)>, pos: u64, now: Instant) -> (u64, Instant, f64) {
    let Some((was, at, speed)) = old else { return (pos, now, 0.0) };
    let seconds = now.duration_since(at).as_secs_f64();
    if seconds < 0.2 {
        return (was, at, speed); // a redraw between two updates
    }
    let raw = pos.saturating_sub(was) as f64 / seconds;
    (pos, now, if speed > 0.0 { speed * 0.6 + raw * 0.4 } else { raw })
}

pub fn parts(item: &Item, marks: &mut Marks) -> Vec<Part> {
    let mut segments: Vec<(u64, u64, u64)> = item.segments.iter().copied().filter(|(start, _, end)| end > start).collect();
    segments.sort_unstable_by_key(|s| s.0);
    let running = item.status == Status::Downloading;
    let now = Instant::now();
    segments
        .into_iter()
        .map(|(start, at, end)| {
            let got = (at.saturating_sub(start) as f32 / (end - start) as f32).min(1.0);
            let speed = if running {
                let mark = track(marks.get(&(item.id, start)).copied(), at, now);
                marks.insert((item.id, start), mark);
                mark.2
            } else {
                0.0
            };
            let note = match () {
                _ if at >= end => "done".into(),
                _ if item.status == Status::Paused => "hold".into(),
                _ if speed > 0.0 => format::speed(speed),
                _ if at > start => "recv".into(),
                _ => "wait".into(),
            };
            Part {
                name: Default::default(),
                bar: format::bar(got, 14).into(),
                percent: format!("{}%", (got * 100.0).floor()).into(),
                size: format::size(end - start).into(),
                note: note.into(),
                done: at >= end,
                share: (end - start) as f32 / item.size.unwrap_or(end).max(1) as f32,
                got,
            }
        })
        .collect()
}

/// The most files listed: every line is drawn, and a torrent can have thousands.
const FILES: usize = 500;

fn file_lines(files: &[FileProgress]) -> Vec<Part> {
    files
        .iter()
        .take(FILES)
        .map(|f| {
            // An empty file has nothing to wait for.
            let got = if f.size == 0 { 1.0 } else { (f.done as f64 / f.size as f64).min(1.0) as f32 };
            Part {
                name: f.name.as_str().into(),
                bar: format::bar(got, 10).into(),
                percent: format!("{}%", (got * 100.0).floor()).into(),
                size: format::size(f.size).into(),
                done: f.done >= f.size,
                got,
                ..Default::default()
            }
        })
        .collect()
}

fn fill(window: &DownloadWindow, item: &Item, marks: &mut Marks) {
    let running = matches!(item.status, Status::Downloading | Status::Queued);
    let finished = item.status == Status::Completed;
    window.set_name(item.filename.as_str().into());
    window.set_category(item.category.as_str().into());
    window.set_caption(caption(item).into());
    window.set_address(item.url.as_str().into());
    window.set_host(format::host(&item.url).into());
    window.set_state_word(format::status(item).into());
    let error = if item.status == Status::Error { item.error.clone().unwrap_or_else(|| "Failed".into()) } else { String::new() };
    window.set_error(error.into());
    let progress = format::progress(item);
    window.set_sizes(match item.size {
        Some(size) if !finished => format!("{} of {}", format::size(item.downloaded), format::size(size)),
        Some(size) => format::size(size),
        None => format::size(item.downloaded),
    }.into());
    window.set_percent(if progress < 0.0 { "".into() } else { format!("{}%", (progress * 100.0).floor()).into() });
    window.set_progress(progress.max(0.0));
    let stats = match item.status {
        Status::Downloading => {
            let mut numbers = vec![format::speed(item.speed)];
            let eta = format::eta(item);
            if eta.is_finite() {
                numbers.push(format!("{} left", format::duration(eta)));
            }
            match item.connections {
                0 => {}
                1 => numbers.push("1 connection".into()),
                n => numbers.push(format!("{n} connections")),
            }
            numbers.retain(|n| !n.is_empty());
            numbers.join(" · ")
        }
        Status::Completed => format!("Finished {}", format::when(item.completed_at.unwrap_or(0), chrono::Local::now())),
        _ => item.note.clone().unwrap_or_else(|| format::status(item).into()),
    };
    window.set_stats(stats.into());
    window.set_location(item.path.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default().into());
    let media = item.format.is_some() || item.torrent_files.is_some();
    let (key, value) = match (&item.torrent_files, &item.format) {
        (Some(files), _) => ("Files", if files.is_empty() { "All".into() } else { format!("{} selected", files.len()) }),
        (None, Some(f)) => ("Quality", format::quality(f)),
        _ => ("Resume", if item.resumable { "Supported".into() } else { "Not supported by this server".into() }),
    };
    window.set_extra_key(key.into());
    window.set_extra(value.into());
    window.set_media(media);
    window.set_limitable(!media && !item.url.to_ascii_lowercase().starts_with("ftp"));
    window.set_running(running);
    window.set_finished(finished);
    window.set_parts(ModelRc::from(Rc::new(VecModel::from(parts(item, marks)))));
    window.set_torrent(item.torrent_files.is_some());
    window.set_files(ModelRc::from(Rc::new(VecModel::from(file_lines(&item.torrent_progress)))));
    let more = item.torrent_progress.len().saturating_sub(FILES);
    window.set_more_files(if more > 0 { format!("and {more} more").into() } else { Default::default() });
}

/// What Panel's card shows, and the finished numbers every theme does.
fn fill_card(window: &DownloadWindow, item: &Item, seconds: Option<f64>) {
    window.set_card_title(crate::panel::card_title(item).into());
    window.set_card_sub(crate::panel::card_sub(item).into());
    window.set_queued(item.status == Status::Queued);
    window.set_paused(item.status == Status::Paused);
    let bytes = item.size.unwrap_or(item.downloaded);
    let mut stats = vec![("Size", format::size(bytes))];
    match seconds {
        Some(s) => stats.extend([("Time", format::duration(s)), ("Average speed", format::speed(bytes as f64 / s))]),
        None => stats.push(("Finished", format::when(item.completed_at.unwrap_or(0), chrono::Local::now()))),
    }
    let stats: Vec<Pair> = stats.into_iter().map(|(k, v)| Pair { key: k.into(), value: v.into() }).collect();
    window.set_done_stats(ModelRc::from(Rc::new(VecModel::from(stats))));
}

/// How far a card stays from the screen's edges, and how far each further one
/// is set in from the one before.
const MARGIN: i32 = 16;
const STEP: i32 = 28;

/// Where a new card goes: the bottom right of the screen's free area
/// (`left, top, right, bottom`), stepped in past `others`.
fn corner(area: (i32, i32, i32, i32), size: (i32, i32), others: usize, scale: f32) -> (i32, i32) {
    let off = ((MARGIN + STEP * (others % 6) as i32) as f32 * scale).round() as i32;
    ((area.2 - size.0 - off).max(area.0), (area.3 - size.1 - off).max(area.1))
}

/// A card that changes height keeps its lower edge where it is.
fn grow_up(top: i32, before: i32, after: i32, highest: i32) -> i32 {
    (top + before - after).max(highest)
}

/// Makes the window as tall as its content, once the layout has settled.
/// Panel's card sits in the corner of the screen and grows upwards.
fn fit(window: &DownloadWindow, others: usize) {
    let weak = window.as_weak();
    slint::Timer::single_shot(std::time::Duration::from_millis(30), move || {
        if let Some(w) = weak.upgrade() {
            let panel = w.global::<crate::Look>().get_name() == "panel";
            let (width, height) = (if panel { 400.0 } else { 490.0 }, w.get_want_height().min(780.0));
            let window = w.window();
            let top = window.position();
            if panel {
                platform::round_corners(window);
            }
            window.set_size(slint::LogicalSize::new(width, height));
            let Some(area) = platform::work_area(window).filter(|_| panel) else { return };
            let scale = window.scale_factor();
            let size = ((width * scale).round() as i32, (height * scale).round() as i32);
            let at = match w.get_placed_height() {
                0 => corner(area, size, others, scale),
                was => (top.x, grow_up(top.y, was, size.1, area.1)),
            };
            w.set_placed_height(size.1);
            window.set_position(slint::PhysicalPosition::new(at.0, at.1));
        }
    });
}

/// The choices a window starts with; not refreshed, so typing isn't undone.
fn fill_options(window: &DownloadWindow, item: &Item, unpack_default: bool) {
    window.set_limit_on(item.limit_kib > 0);
    window.set_limit(if item.limit_kib > 0 { item.limit_kib.to_string().into() } else { "500".into() });
    window.set_show_done(!item.when_done.quiet);
    window.set_open_file(item.when_done.open_file);
    window.set_open_folder(item.when_done.open_folder);
    window.set_unpack(item.when_done.unpack.unwrap_or(unpack_default));
    window.set_then(THEN.iter().position(|t| *t == item.when_done.then).unwrap_or(0) as i32);
}

pub fn open_later(label: String, id: u64) {
    let _ = slint::invoke_from_event_loop(move || {
        app::with(|a| a.open_download(label, id));
    });
}

impl App {
    pub fn open_download(&mut self, label: String, id: u64) {
        let Some(item) = self.mgr.item(id) else {
            self.visible.lock().unwrap().remove(&label);
            return;
        };
        let settings = self.settings_now();
        if !self.downloads.contains_key(&label) {
            let Ok(window) = DownloadWindow::new() else { return };
            wire(&window, label.clone(), id);
            fill_options(&window, &item, settings.extract_archives);
            self.downloads.insert(label.clone(), window);
        }
        self.minis.remove(&id);
        let others = self.downloads.len() - 1;
        let watched = self.watched.entry(id).or_insert_with(|| Watched::new(&item, Instant::now()));
        let window = &self.downloads[&label];
        fill(window, &item, &mut self.part_marks);
        fill_card(window, &item, watched.seconds());
        dress!(window, &settings);
        let _ = window.show();
        fit(window, others);
        platform::to_front(window.window());
        self.visible.lock().unwrap().insert(label, true);
    }

    pub fn close_download(&mut self, label: &str) {
        self.visible.lock().unwrap().remove(label);
        if let Some(window) = self.downloads.remove(label) {
            let _ = window.hide();
        }
    }

    /// Keeps the windows, tray icons and taskbar bars in step with the list.
    pub fn refresh_downloads(&mut self, windows: &[(u64, String)]) {
        platform::taskbar_progress(self.main.window(), overall(self.items.iter()));
        let mut gone = vec![];
        for (label, window) in &self.downloads {
            // Not `self.item`: the part speeds are written while this is held.
            let item = windows.iter().find(|(_, l)| l == label).and_then(|(id, _)| self.items.iter().find(|i| i.id == *id));
            match item {
                Some(item) => {
                    fill(window, item, &mut self.part_marks);
                    let now = Instant::now();
                    let watched = self.watched.entry(item.id).or_insert_with(|| Watched::new(item, now));
                    watched.see(item, now);
                    fill_card(window, item, watched.seconds());
                    platform::taskbar_progress(window.window(), overall(std::iter::once(item)));
                }
                None => gone.push(label.clone()),
            }
        }
        for label in gone {
            self.close_download(&label);
        }
        let items = &self.items;
        self.minis.retain(|id, (tray, drawn)| {
            let Some(item) = items.iter().find(|i| i.id == *id && !matches!(i.status, Status::Completed | Status::Error)) else { return false };
            tray.set_about(trayart::tooltip(item).into());
            let now = trayart::look(item);
            if now != *drawn {
                tray.set_picture(picture(now));
                tray.set_paused(now.1);
                *drawn = now;
            }
            true
        });
    }

    fn minimize(&mut self, label: &str, id: u64) {
        let Some(item) = self.mgr.item(id).filter(|i| matches!(i.status, Status::Downloading | Status::Queued | Status::Paused)) else { return };
        let Ok(tray) = MiniTray::new() else { return };
        let look = trayart::look(&item);
        tray.set_picture(picture(look));
        tray.set_about(trayart::tooltip(&item).into());
        tray.set_paused(look.1);
        let l = label.to_string();
        tray.on_action(move |action| {
            let (label, action) = (l.clone(), action.to_string());
            // The icon may remove itself: act once its menu has returned.
            slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                app::with(|a| match action.as_str() {
                    "pause" => a.mgr.pause(&[id]),
                    "resume" => a.mgr.resume(&[id]),
                    other => {
                        a.open_download(label.clone(), id);
                        if other == "cancel"
                            && let Some(w) = a.downloads.get(&label)
                        {
                            w.set_asking(true);
                        }
                    }
                });
            });
        });
        let _ = tray.show();
        self.minis.insert(id, (tray, look));
        if let Some(window) = self.downloads.get(label) {
            let _ = window.hide();
        }
        self.visible.lock().unwrap().insert(label.to_string(), false);
    }
}

fn wire(window: &DownloadWindow, label: String, id: u64) {
    let weak = window.as_weak();
    window.on_fit(move || {
        if let Some(w) = weak.upgrade() {
            fit(&w, 0);
        }
    });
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
    let l = label.clone();
    window.on_action(move |action| {
        let (label, action) = (l.clone(), action.to_string());
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            app::with(|a| match action.as_str() {
                "pause" => a.mgr.pause(&[id]),
                "resume" => a.mgr.resume(&[id]),
                "tray" => a.minimize(&label, id),
                "close" => a.close_download(&label),
                "delete" => {
                    a.mgr.remove(&[id], true);
                    a.close_download(&label);
                }
                "open" | "folder" => {
                    if let Some(item) = a.mgr.item(id) {
                        let result = if action == "open" { platform::open_path(&item.path) } else { platform::reveal(&item.path) };
                        a.report(result);
                    }
                    // Panel's card goes once it has done what was asked.
                    if a.settings_now().look == "panel" {
                        a.close_download(&label);
                    }
                }
                "copy" => {
                    if let Some(item) = a.mgr.item(id) {
                        a.main.invoke_copy_text(item.url.into());
                    }
                }
                "show" => {
                    a.selected = [id].into();
                    a.open = Some(id);
                    a.show_main();
                    a.refresh_list();
                    a.close_download(&label);
                }
                // As the current app's card does: the partial data is left.
                "cancel-download" => {
                    a.mgr.remove(&[id], false);
                    a.close_download(&label);
                }
                _ => {}
            });
        });
    });
    let l = label.clone();
    window.on_options_changed(move || {
        app::with(|a| {
            let Some(w) = a.downloads.get(&l) else { return };
            let when_done = WhenDone {
                quiet: !w.get_show_done(),
                open_file: w.get_open_file(),
                open_folder: w.get_open_folder(),
                unpack: Some(w.get_unpack()),
                then: THEN[(w.get_then().max(0) as usize).min(3)].into(),
            };
            let limit = if w.get_limit_on() { w.get_limit().trim().parse().unwrap_or(0) } else { 0 };
            if let Err(e) = a.mgr.set_options(id, limit, when_done, w.get_remember()) {
                w.set_error(e.into());
            }
        });
    });
    window.window().on_close_requested(move || {
        let label = label.clone();
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            app::with(|a| a.close_download(&label));
        });
        CloseRequestResponse::HideWindow
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_torrents_files_show_how_far_each_one_is() {
        let file = |name: &str, size, done| swiftdl_core::torrent::FileProgress { name: name.into(), size, done };
        let lines = super::file_lines(&[file("a/b.mkv", 200, 50), file("empty", 0, 0)]);
        assert_eq!((lines[0].name.as_str(), lines[0].percent.as_str(), lines[0].done), ("a/b.mkv", "25%", false));
        assert_eq!((lines[1].percent.as_str(), lines[1].done), ("100%", true));
        let many: Vec<_> = (0..600).map(|i| file(&i.to_string(), 1, 0)).collect();
        assert_eq!(super::file_lines(&many).len(), super::FILES);
    }

    #[test]
    fn a_parts_speed_comes_from_how_far_it_moved() {
        use std::time::{Duration, Instant};
        let start = Instant::now();
        let first = super::track(None, 100, start);
        assert_eq!(first.2, 0.0);
        let second = super::track(Some(first), 1100, start + Duration::from_secs(1));
        assert_eq!(second.2, 1000.0);
        // Too soon to say anything new.
        assert_eq!(super::track(Some(second), 1200, start + Duration::from_millis(1050)), second);
        assert_eq!(crate::format::quality("bv*[height=720]+ba"), "720p");
        assert_eq!(crate::format::quality("299+140"), "Format 299+140");
        assert_eq!(crate::format::quality("ba/b"), "Audio only");
        assert_eq!(crate::format::quality("b*/b"), "Best available");
        assert_eq!(crate::format::bar(0.5, 4), "██░░");
    }

    use super::*;

    #[test]
    fn a_card_sits_in_the_corner_and_grows_upwards() {
        let area = (0, 0, 1920, 1040);
        assert_eq!(corner(area, (400, 300), 0, 1.0), (1504, 724));
        assert_eq!(corner(area, (400, 300), 1, 1.0), (1476, 696));
        assert_eq!(corner(area, (400, 300), 6, 1.0), (1504, 724));
        // Taller than the screen: kept on it.
        assert_eq!(corner((-1280, 0, 0, 500), (400, 900), 0, 1.0), (-416, 0));
        assert_eq!((grow_up(724, 300, 500, 0), grow_up(100, 300, 900, 0)), (524, 0));
    }

    #[test]
    fn the_taskbar_bar_covers_what_is_running() {
        let item = |status: &str, size: Option<u64>| -> Item {
            serde_json::from_value(serde_json::json!({
                "id": 1, "url": "u", "filename": "f", "path": "f", "size": size, "downloaded": 50,
                "status": status, "error": null, "category": "", "addedAt": 0, "completedAt": null, "resumable": true,
            }))
            .unwrap()
        };
        assert_eq!(overall([item("paused", Some(100))].iter()), None);
        assert_eq!(overall([item("downloading", None)].iter()), Some(-1.0));
        assert_eq!(overall([item("downloading", Some(100)), item("downloading", Some(300))].iter()), Some(0.25));
    }
}
