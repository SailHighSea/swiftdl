//! The main window: the list, the sidebar and what the buttons do.

use crate::app::{self, App};
use crate::{MainWindow, Nav, Prefs, Row, add, details, format, platform, prefs, progress};
use slint::{CloseRequestResponse, ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::rc::Rc;
use swiftdl_core::manager::{Item, Status};

/// The speed limits offered, KB/s. 0 is none.
pub const LIMITS: [u64; 5] = [0, 256, 1024, 5120, 10240];

fn row(item: &Item, selected: bool, place: usize, look: &str) -> Row {
    let running = item.status == Status::Downloading;
    let error = match &item.status {
        Status::Error => item.error.clone().unwrap_or_else(|| "Failed".into()),
        Status::Queued => item.note.clone().unwrap_or_default(),
        _ => String::new(),
    };
    let eta = match item.status {
        Status::Downloading => format::duration(format::eta(item)),
        Status::Completed => format::when(item.completed_at.unwrap_or(0), chrono::Local::now()),
        Status::Error => format::when(item.added_at, chrono::Local::now()),
        _ => String::new(),
    };
    Row {
        id: item.id as i32,
        name: item.filename.as_str().into(),
        category: item.category.as_str().into(),
        glyph: format::glyph(&item.category).into(),
        error: error.into(),
        size: item.size.map_or_else(|| "—".to_string(), format::size).into(),
        bar: format::text_bar(format::progress(item)).into(),
        state: if look == "terminal" { format::state_word(item, place) } else { plain_state(item, place) }.into(),
        key: key_of(&item.status).into(),
        progress: if item.status == Status::Completed { 1.0 } else { format::progress(item).max(0.0) },
        status: format::status(item).to_lowercase().into(),
        speed: match (running, item.speed >= 1.0) {
            (true, true) => format::speed(item.speed).into(),
            (true, false) => "Connecting…".into(),
            _ => SharedString::new(),
        },
        eta: eta.into(),
        action: format::row_action(&item.status).into(),
        selected,
        running,
        finished: item.status == Status::Completed,
        // Panel's own words are added when it groups the rows.
        ..Default::default()
    }
}

fn key_of(status: &Status) -> &'static str {
    match status {
        Status::Downloading => "downloading",
        Status::Queued => "queued",
        Status::Paused => "paused",
        Status::Completed => "completed",
        Status::Error => "error",
    }
}

/// The word beside the bar outside Terminal.
fn plain_state(item: &Item, place: usize) -> String {
    match item.status {
        Status::Completed => "Done".into(),
        Status::Queued if place > 0 => format!("Queued #{place}"),
        Status::Queued => "Queued".into(),
        Status::Paused => "Paused".into(),
        Status::Error => "Failed".into(),
        Status::Downloading => format::state_word(item, place),
    }
}

/// Panel's groups, in the order they are listed.
const GROUPS: [(&str, &str); 5] = [("downloading", "Downloading"), ("queued", "Waiting"), ("paused", "Paused"), ("error", "Failed"), ("completed", "Completed")];

/// Puts the rows into Panel's groups and words each one as that theme does.
fn panel_rows(mut rows: Vec<(Row, &Item)>) -> Vec<Row> {
    // Stable, so each group keeps the chosen sort order.
    rows.sort_by_key(|(r, _)| GROUPS.iter().position(|g| r.key == g.0));
    let done: Vec<u64> = rows.iter().filter(|(_, i)| i.status == Status::Completed).map(|(_, i)| i.size.unwrap_or(0)).collect();
    let mut before = SharedString::new();
    let counts: Vec<usize> = GROUPS.iter().map(|g| rows.iter().filter(|(r, _)| r.key == g.0).count()).collect();
    rows.into_iter()
        .map(|(mut row, item)| {
            if row.key != before {
                before = row.key.clone();
                if let Some(at) = GROUPS.iter().position(|g| row.key == g.0) {
                    row.group = GROUPS[at].1.into();
                    row.group_about = if item.status == Status::Completed { format!("{} · {}", counts[at], format::size(done.iter().sum())).into() } else { counts[at].to_string().into() };
                }
            }
            let [sub, top, bottom] = describe(item);
            row.sub = sub.into();
            row.top = top.into();
            row.bottom = bottom.into();
            let mut parts: Vec<f32> = progress::parts(item, &mut Default::default()).iter().map(|p| p.got).collect();
            if parts.is_empty() {
                parts.push(row.progress);
            }
            row.parts = ModelRc::from(Rc::new(VecModel::from(parts)));
            row
        })
        .collect()
}

/// The line under the name, and the two at the right.
fn describe(item: &Item) -> [String; 3] {
    let size = item.size.map(format::size).unwrap_or_default();
    let got = format::size(item.downloaded);
    match item.status {
        Status::Downloading => {
            let what = item.note.clone().unwrap_or_else(|| match item.size {
                _ if item.downloaded == 0 && item.speed == 0.0 => "Connecting…".into(),
                Some(_) => format!("{got} of {size}"),
                None => format!("{got} so far"),
            });
            let speed = if item.speed > 0.0 { format::speed(item.speed) } else { String::new() };
            let left = format::eta(item);
            let left = if left.is_finite() && left > 0.0 { format!("{} left", format::duration(left)) } else { String::new() };
            [what, speed, left]
        }
        Status::Queued => [item.note.clone().unwrap_or_else(|| "Waiting".into()), size, String::new()],
        Status::Paused if item.downloaded > 0 => [if size.is_empty() { format!("Paused at {got}") } else { format!("Paused at {got} of {size}") }, size, String::new()],
        Status::Paused => ["Paused".into(), size, String::new()],
        Status::Error => [item.error.clone().unwrap_or_else(|| "Failed".into()), size, format::when(item.added_at, chrono::Local::now())],
        Status::Completed => [item.category.clone(), size, format::when(item.completed_at.unwrap_or(0), chrono::Local::now())],
    }
}
/// Changes a model in place, so the list keeps its scroll position.
pub(crate) fn sync<T: Clone + PartialEq + 'static>(model: ModelRc<T>, wanted: Vec<T>) -> Option<ModelRc<T>> {
    let Some(model) = model.as_any().downcast_ref::<VecModel<T>>() else {
        return Some(ModelRc::from(Rc::new(VecModel::from(wanted))));
    };
    while model.row_count() > wanted.len() {
        model.remove(model.row_count() - 1);
    }
    for (i, value) in wanted.into_iter().enumerate() {
        if i >= model.row_count() {
            model.push(value);
        } else if model.row_data(i).as_ref() != Some(&value) {
            model.set_row_data(i, value);
        }
    }
    None
}

impl App {
    fn shown(&self) -> Vec<u64> {
        let sort = self.mgr.settings().list_sort_by;
        format::visible(&self.items, &self.filter, &self.search, &sort).iter().map(|i| i.id).collect()
    }

    pub fn refresh_list(&mut self) {
        let settings = self.mgr.settings();
        self.selected.retain(|id| self.items.iter().any(|i| i.id == *id));
        // The waiting line, first to start first.
        let waiting: Vec<u64> = self.items.iter().filter(|i| i.status == Status::Queued).map(|i| i.id).collect();
        let look = match settings.look.as_str() {
            name @ ("default" | "panel") => name,
            _ => "terminal",
        };
        let rows: Vec<(Row, &Item)> = format::visible(&self.items, &self.filter, &self.search, &settings.list_sort_by)
            .into_iter()
            .map(|i| (row(i, self.selected.contains(&i.id), waiting.iter().position(|w| *w == i.id).map_or(0, |p| p + 1), look), i))
            .collect();
        let mut rows: Vec<Row> = if look == "panel" { panel_rows(rows) } else { rows.into_iter().map(|r| r.0).collect() };
        for row in &mut rows {
            row.open = look == "panel" && self.open == Some(row.id as u64);
        }
        self.main.set_heading_count(rows.len() as i32);
        if let Some(model) = sync(self.main.get_rows(), rows) {
            self.main.set_rows(model);
        }

        let count = |key: &str| self.items.iter().filter(|i| format::in_filter(i, key)).count() as i32;
        let live = self.items.iter().any(|i| i.status == Status::Downloading);
        let nav = |key: String, label: &str, glyph: &str| Nav {
            count: count(&key),
            live: key == "active" && live,
            key: key.into(),
            label: if look == "terminal" { label.to_lowercase().into() } else { label.into() },
            glyph: glyph.into(),
            ..Default::default()
        };
        let mut entries = vec![
            nav("all".into(), if look == "panel" { "All" } else { "All downloads" }, format::glyph("all")),
            nav("active".into(), "In progress", format::glyph("active")),
            nav("done".into(), "Completed", format::glyph("done")),
        ];
        if count("failed") > 0 || self.filter == "failed" {
            entries.push(nav("failed".into(), "Failed", format::glyph("failed")));
        }
        if look != "panel" {
            entries.push(Nav { key: "types".into(), label: if look == "terminal" { "types".into() } else { "Types".into() }, section: true, ..Default::default() });
        }
        if self.types_open || look == "panel" {
            for name in ["Video", "Music", "Programs", "Compressed", "Torrents", "Documents", "Images", "Other"] {
                let mut entry = nav(format!("cat:{name}"), name, format::glyph(name));
                entry.category = name.into();
                // Panel's tabs list only the types there are.
                if look != "panel" || entry.count > 0 || entry.key == self.filter.as_str() {
                    entries.push(entry);
                }
            }
        }
        if let Some(model) = sync(self.main.get_nav(), entries) {
            self.main.set_nav(model);
        }
        self.main.set_types_open(self.types_open);
        let heading = match self.filter.as_str() {
            "all" => "All downloads",
            "active" => "In progress",
            "done" => "Completed",
            "failed" => "Failed",
            other => other.trim_start_matches("cat:"),
        };
        self.main.set_heading(if look == "terminal" { heading.to_lowercase().into() } else { heading.into() });

        let queues: Vec<SharedString> = std::iter::once("Default".into()).chain(settings.queues.keys().map(|q| q.as_str().into())).collect();
        if let Some(model) = sync(self.main.get_queues(), queues) {
            self.main.set_queues(model);
        }
        self.main.set_selected_count(self.selected.len() as i32);
        self.refresh_details();
        self.refresh_opened();
        self.main.set_row_height(match settings.row_height.as_str() {
            "compact" => 26.0,
            "comfortable" => 42.0,
            _ => 32.0,
        });
        self.main.set_sort_index(match settings.list_sort_by.as_str() {
            "name" => 0,
            "size" => 2,
            _ => 1,
        });
        self.main.set_has_completed(self.items.iter().any(|i| i.status == Status::Completed));
        self.main.set_has_active(self.items.iter().any(|i| matches!(i.status, Status::Downloading | Status::Queued)));
        self.main.set_has_stopped(self.items.iter().any(|i| matches!(i.status, Status::Paused | Status::Error)));

        // The network box.
        let active: Vec<&Item> = self.items.iter().filter(|i| i.status == Status::Downloading).collect();
        let total: f64 = active.iter().map(|i| i.speed).sum();
        let (value, unit) = if total > 0.0 { format::parts(total) } else { ("0".into(), "B") };
        self.main.set_net_speed(value.into());
        self.main.set_net_unit(format!("{unit}/s").into());
        self.main.set_spark(format::spark(&self.history).into());
        let left: u64 = active.iter().map(|i| i.size.unwrap_or(0).saturating_sub(i.downloaded)).sum();
        let queued = waiting.len();
        let foot = match (active.len(), queued) {
            (0, 0) => "Idle".to_string(),
            (0, q) => format!("{q} queued"),
            (a, 0) => format!("{a} active · {} left", format::size(left)),
            (a, q) => format!("{a} active, {q} queued · {} left", format::size(left)),
        };
        self.main.set_net_foot(foot.into());
        self.main.set_subtitle(match active.len() {
            0 => "Nothing downloading".into(),
            n => format!("{n} downloading at {}", format::speed(total)).into(),
        });
        // Nothing is drawn while idle, as in the current app.
        self.main.set_net_graph(if look == "default" && self.history.iter().any(|v| *v > 0.0) { details::image(&details::graph(&self.history)) } else { Default::default() });
        let limit = settings.speed_limit_kib;
        self.main.set_limit_on(limit > 0);
        self.main.set_limit_text(if limit > 0 { format!("≤ {}/s", format::size(limit * 1024)).into() } else { "No limit".into() });
    }

    fn click(&mut self, id: u64, toggle: bool, range: bool) {
        let shown = self.shown();
        let at = |x: u64| shown.iter().position(|i| *i == x);
        match (range, self.anchor.and_then(at), at(id)) {
            (true, Some(a), Some(b)) => self.selected = shown[a.min(b)..=a.max(b)].iter().copied().collect(),
            _ => {
                if !toggle {
                    self.selected.clear();
                    self.selected.insert(id);
                } else if !self.selected.remove(&id) {
                    self.selected.insert(id);
                }
                self.anchor = Some(id);
            }
        }
        self.refresh_list();
    }

    /// Something done to the selected downloads.
    /// Acts on one download without leaving it selected (Panel's row buttons).
    fn act_on(&mut self, id: u64, action: &str) {
        let before = std::mem::replace(&mut self.selected, [id].into());
        self.act(action);
        self.selected = before;
        self.refresh_list();
    }

    fn act(&mut self, action: &str) {
        let ids: Vec<u64> = self.shown().into_iter().filter(|id| self.selected.contains(id)).collect();
        let first = ids.first().and_then(|id| self.item(*id)).cloned();
        match action {
            "pause" => self.mgr.pause(&ids),
            "resume" => self.mgr.resume(&ids),
            "restart" => self.mgr.restart(&ids),
            // Panel removes at once, with Undo; deleting files asks.
            "remove" if !ids.is_empty() && self.mgr.settings().look == "panel" => self.remove_with_undo(ids),
            "remove" if !ids.is_empty() => self.ask_remove(ids),
            "delete-files" => self.ask_delete(ids),
            // A row's own button does what its characters say.
            "quick" => match first.map(|i| i.status) {
                Some(Status::Completed) => self.act("folder"),
                Some(Status::Paused | Status::Error) => self.mgr.resume(&ids),
                Some(_) => self.mgr.pause(&ids),
                None => {}
            },
            "next" => {
                for id in ids.iter().rev() {
                    self.mgr.download_next(*id);
                }
            }
            "open" => {
                if let Some(item) = first {
                    self.report(if item.path.exists() { platform::open_path(&item.path) } else { Err(anyhow::anyhow!("the file isn't there any more")) });
                }
            }
            "folder" => {
                if let Some(item) = first {
                    let part = swiftdl_engine::part_path(&item.path);
                    let found = [&item.path, &part].into_iter().find(|p| p.exists());
                    self.report(match found {
                        Some(file) => platform::reveal(file),
                        None => item.path.parent().map_or_else(|| Ok(()), platform::open_path),
                    });
                }
            }
            "window" => {
                for id in ids {
                    progress::open_later(self.mgr.window_label(id), id);
                }
            }
            "address" => {
                if let Some(item) = first {
                    self.readdress = Some(item.id);
                    self.main.set_address(item.url.into());
                    self.main.set_address_error("".into());
                    self.main.set_editing_address(true);
                }
            }
            "copy-path" => {
                if let Some(item) = first {
                    self.main.invoke_copy_text(item.path.to_string_lossy().as_ref().into());
                }
            }
            // The browser downloads it with the person's own session.
            "browser" => {
                if let Some(item) = first {
                    self.report(platform::open_url(&item.url));
                }
            }
            "copy" => {
                if let Some(item) = first {
                    self.main.invoke_copy_text(item.url.into());
                }
            }
            _ => {}
        }
    }

    /// Panel's question before the files themselves go.
    fn ask_delete(&mut self, ids: Vec<u64>) {
        let items: Vec<(String, bool)> = ids.iter().filter_map(|id| self.item(*id)).map(|i| (i.filename.clone(), i.status == Status::Completed)).collect();
        let Some((title, text, ok)) = delete_question(&items) else { return };
        self.main.set_ask_title(title.into());
        self.main.set_ask_text(text.into());
        self.main.set_ask_ok(ok.into());
        self.main.set_ask_files_row(false);
        self.main.set_ask_files(true);
        self.doomed = ids;
    }

    /// The current app's question before anything leaves the list.
    fn ask_remove(&mut self, ids: Vec<u64>) {
        let live = ids.iter().filter_map(|id| self.item(*id)).any(|i| i.status != Status::Completed);
        let many = ids.len() > 1;
        let noun = match ids.first().and_then(|id| self.item(*id)) {
            Some(item) if !many => format!("“{}”", item.filename),
            _ => format!("{} downloads", ids.len()),
        };
        let (title, text, ok) = if live {
            (
                if many { "Cancel these downloads?" } else { "Cancel this download?" },
                format!("{noun} will stop and any partial data will be deleted."),
                if many { "Cancel downloads" } else { "Cancel download" },
            )
        } else {
            ("Remove from list?", format!("{noun} will be removed from SwiftDL."), "Remove")
        };
        self.main.set_ask_title(title.into());
        self.main.set_ask_text(text.into());
        self.main.set_ask_ok(ok.into());
        self.main.set_ask_files_row(!live);
        self.main.set_ask_files(false);
        self.doomed = ids;
    }

    /// The panel stays as the person left it.
    fn remember_details(&self, on: bool) {
        let marker = details_marker();
        let saved = if on { std::fs::write(&marker, "") } else { std::fs::remove_file(&marker) };
        if let Err(e) = saved
            && e.kind() != std::io::ErrorKind::NotFound
        {
            swiftdl_core::applog::error(format!("details panel not remembered: {e}"));
        }
    }

    /// The main window goes to the tray, or ends the app.
    fn close_main(&mut self) {
        self.mgr.save();
        self.visible.lock().unwrap().remove("main");
        if !self.mgr.settings().close_to_tray {
            self.quit();
        }
    }

    pub fn report(&self, result: anyhow::Result<()>) {
        self.main.set_notice(result.err().map(|e| e.to_string()).unwrap_or_default().into());
    }

    pub fn do_action(&mut self, action: &str) {
        match action {
            "new" => add::open_later(None, None),
            "details" => {
                let on = !self.main.get_show_details();
                self.main.set_show_details(on);
                self.remember_details(on);
                self.refresh_details();
            }
            "extension" => prefs::open_later(2),
            "settings" => prefs::open_later(0),
            "pause-all" => {
                let ids: Vec<u64> = self.shown().into_iter().filter(|id| self.item(*id).is_some_and(|i| matches!(i.status, Status::Downloading | Status::Queued))).collect();
                self.mgr.pause(&ids);
            }
            "resume-all" => {
                let ids: Vec<u64> = self.shown().into_iter().filter(|id| self.item(*id).is_some_and(|i| matches!(i.status, Status::Paused | Status::Error))).collect();
                self.mgr.resume(&ids);
            }
            "cancel-power" => self.mgr.cancel_power(),
            "clear-done" => {
                let done: Vec<u64> = self.shown().into_iter().filter(|id| self.item(*id).is_some_and(|i| i.status == Status::Completed)).collect();
                if !done.is_empty() {
                    self.ask_remove(done);
                }
            }
            "cycle-limit" => {
                let mut s = self.mgr.settings();
                let at = LIMITS.iter().position(|l| *l == s.speed_limit_kib).unwrap_or(0);
                s.speed_limit_kib = LIMITS[(at + 1) % LIMITS.len()];
                self.mgr.set_settings(s);
            }
            "skip-update" => {
                self.mgr.set_skipped_update_version(self.found_update.clone());
                self.main.set_banner("".into());
            }
            "install-update" if self.main.get_banner_action() == "Install and restart" => crate::update::install(self),
            "install-update" => {
                let url = format!("https://github.com/{}/releases", swiftdl_core::updater::REPO);
                self.report(platform::open_url(&url));
            }
            "release" => {
                let url = format!("https://github.com/{}/releases", swiftdl_core::updater::REPO);
                self.report(platform::open_url(&url));
            }
            other => self.act(other),
        }
    }
}

/// The title, text and button for deleting downloads, each given by name and
/// whether it finished. Nothing when none did: there's no file to delete.
fn delete_question(items: &[(String, bool)]) -> Option<(String, String, String)> {
    let files = items.iter().filter(|i| i.1).count();
    if files == 0 {
        return None;
    }
    let rest = items.len() - files;
    let title = if files == 1 { "Delete this file?".into() } else { format!("Delete {files} files?") };
    let what = match items {
        [(name, _)] => format!("“{name}” will be deleted from your computer"),
        _ if files == 1 => "The file will be deleted from your computer".into(),
        _ => "The files will be deleted from your computer".into(),
    };
    let others = if rest == 0 { String::new() } else { format!(" {rest} unfinished download{} will be cancelled too.", if rest == 1 { "" } else { "s" }) };
    let ok = if files == 1 { "Delete file".into() } else { format!("Delete {files} files") };
    Some((title, format!("{what} and removed from SwiftDL.{others} This can't be undone."), ok))
}

#[cfg(test)]
mod delete_tests {
    #[test]
    fn deleting_names_what_goes_and_needs_a_finished_file() {
        let one = |n: &str, done| (n.to_string(), done);
        assert!(super::delete_question(&[one("a", false)]).is_none());
        let (title, text, ok) = super::delete_question(&[one("a.zip", true)]).unwrap();
        assert_eq!((title.as_str(), ok.as_str()), ("Delete this file?", "Delete file"));
        assert!(text.starts_with("“a.zip” will be deleted"));
        let (title, text, _) = super::delete_question(&[one("a", true), one("b", true), one("c", false)]).unwrap();
        assert_eq!(title, "Delete 2 files?");
        assert!(text.contains("1 unfinished download will be cancelled too."));
    }
}

fn width_file() -> std::path::PathBuf {
    swiftdl_core::browser::data_dir().join("details-width")
}

fn details_marker() -> std::path::PathBuf {
    swiftdl_core::browser::data_dir().join("details-open")
}

pub fn wire(main: &MainWindow) {
    main.set_show_details(details_marker().exists());
    if let Some(width) = std::fs::read_to_string(width_file()).ok().and_then(|w| w.trim().parse::<f32>().ok()).filter(|w| (280.0..4000.0).contains(w)) {
        main.set_pane_width(width);
    }
    main.on_pane_resized(|width| {
        if let Err(e) = std::fs::write(width_file(), format!("{width}")) {
            swiftdl_core::applog::error(format!("couldn't keep the panel's width: {e}"));
        }
    });
    main.on_file(|action, key| {
        let action = action.to_string();
        // The row that asked may be rebuilt: act once it has returned.
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            app::with(|a| a.change_files(&action, key));
        });
    });
    main.on_pick_filter(|key| {
        app::with(|a| {
            if key == "types" {
                a.types_open = !a.types_open;
            } else {
                a.filter = key.to_string();
                a.selected.clear();
                a.main.set_filter(key);
            }
            a.refresh_list();
        });
    });
    main.on_search(|text| {
        app::with(|a| {
            a.search = text.to_string();
            a.refresh_list();
        });
    });
    main.on_sort(|index| {
        app::with(|a| {
            let mut s = a.mgr.settings();
            s.list_sort_by = ["name", "date", "size"][(index.max(0) as usize).min(2)].into();
            a.mgr.set_settings(s);
        });
    });
    main.on_click_row(|id, toggle, range| {
        app::with(|a| a.click(id as u64, toggle, range));
    });
    main.on_open_row(|id| {
        app::with(|a| {
            let id = id as u64;
            a.selected = [id].into();
            let done = a.item(id).is_some_and(|i| i.status == Status::Completed);
            a.act(if done { "open" } else { "window" });
        });
    });
    main.on_row_menu(|id, action| {
        app::with(|a| {
            let id = id as u64;
            if !a.selected.contains(&id) || action == "quick" {
                a.selected = [id].into();
            }
            a.act(&action);
            a.refresh_list();
        });
    });
    main.on_toggle_row(|id| {
        app::with(|a| {
            let id = id as u64;
            a.open = if a.open == Some(id) { None } else { Some(id) };
            a.refresh_list();
        });
    });
    main.on_opened_action(|id, action| {
        let action = action.to_string();
        // The row that asked may be rebuilt: act once it has returned.
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            app::with(|a| a.act_on(id as u64, &action));
        });
    });
    main.on_move_row(|id, queue| {
        app::with(|a| {
            let queue = if queue == "Default" { String::new() } else { queue.to_string() };
            if let Err(e) = a.mgr.set_queue(id as u64, queue) {
                a.main.set_notice(e.into());
            }
        });
    });
    main.on_action(|action| {
        app::with(|a| a.do_action(&action));
    });
    main.on_prompt(|text| {
        if let Some(url) = crate::links::first_url(&text) {
            add::open_later(None, Some(url.to_string()));
        }
    });
    main.on_move_to_queue(|queue| {
        app::with(|a| {
            let queue = if queue == "Default" { String::new() } else { queue.to_string() };
            for id in a.selected.clone() {
                if let Err(e) = a.mgr.set_queue(id, queue.clone()) {
                    a.main.set_notice(e.into());
                }
            }
        });
    });
    main.on_confirm_yes(|files| {
        app::with(|a| {
            let ids = std::mem::take(&mut a.doomed);
            // Partial data of an unfinished download always goes with it.
            let live = ids.iter().filter_map(|id| a.item(*id)).any(|i| i.status != Status::Completed);
            a.mgr.remove(&ids, live || files);
            a.main.set_ask_title("".into());
        });
    });
    main.on_save_address(|url| {
        app::with(|a| {
            let Some(id) = a.readdress else { return };
            match a.mgr.set_url(id, &url) {
                Ok(()) => a.main.set_editing_address(false),
                Err(e) => a.main.set_address_error(e.into()),
            }
        });
    });
    main.on_key(|key, shift| {
        app::with(|a| match key.as_str() {
            // A focused button passes keys up: the list behind a dialog stays as it is.
            key if key != "escape" && a.busy_with_a_dialog() => {}
            "delete" => {
                let finished = a.selected.iter().any(|id| a.item(*id).is_some_and(|i| i.status == Status::Completed));
                if a.mgr.settings().look == "panel" {
                    a.act(if shift && finished { "delete-files" } else { "remove" });
                } else {
                    a.act("remove");
                    if shift {
                        a.main.set_ask_files(true);
                    }
                }
            }
            "k" => a.open_palette(),
            "escape" => {
                a.main.global::<crate::Palette>().set_open(false);
                a.main.global::<crate::Connect>().set_open(false);
                a.open = None;
                a.selected.clear();
                a.main.set_ask_title("".into());
                a.main.set_editing_address(false);
                a.main.global::<Prefs>().set_open(false);
                a.refresh_list();
            }
            "a" => {
                a.selected = a.shown().into_iter().collect();
                a.refresh_list();
            }
            "n" => add::open_later(None, None),
            "v" => {
                let text = a.main.invoke_pasted();
                if let Some(url) = crate::links::first_url(&text) {
                    add::open_later(None, Some(url.to_string()));
                }
            }
            _ => {}
        });
        true
    });
    main.on_drag(|| {
        // Dragging runs its own loop: not while the state is borrowed.
        if let Some(main) = app::with(|a| a.main.clone_strong()) {
            platform::drag(main.window());
        }
    });
    main.on_minimize(|| {
        app::with(|a| a.main.window().set_minimized(true));
    });
    main.on_maximize(|| {
        app::with(|a| {
            let w = a.main.window();
            w.set_maximized(!w.is_maximized());
        });
    });
    main.on_close_window(|| {
        app::with(|a| {
            a.close_main();
            let _ = a.main.hide();
        });
    });
    main.window().on_close_requested(|| {
        app::with(|a| a.close_main());
        CloseRequestResponse::HideWindow
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u64, status: &str) -> Item {
        serde_json::from_value(serde_json::json!({"id": id, "url": "http://h/f", "filename": "f", "category": "Other", "queue": "", "path": "f", "size": 2048, "downloaded": 1024, "status": status, "error": null, "addedAt": 0, "completedAt": null, "resumable": true})).unwrap()
    }

    #[test]
    fn panel_groups_the_rows_and_words_them() {
        let items = [item(1, "completed"), item(2, "paused"), item(3, "completed")];
        let rows = panel_rows(items.iter().map(|i| (row(i, false, 0, "panel"), i)).collect());
        assert_eq!(rows.iter().map(|r| (r.id, r.group.as_str())).collect::<Vec<_>>(), [(2, "Paused"), (1, "Completed"), (3, "")]);
        assert_eq!((rows[0].sub.as_str(), rows[1].group_about.as_str()), ("Paused at 1.00 KB of 2.00 KB", "2 · 4.00 KB"));
        assert_eq!(rows[0].parts.row_count(), 1);
        assert_eq!(plain_state(&items[0], 0), "Done");
    }
}
