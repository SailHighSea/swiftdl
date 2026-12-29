//! The command palette: the same actions and downloads as the current app's.

use crate::app::{self, App};
use crate::{MainWindow, Palette, PaletteLine, list, prefs};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::rc::Rc;
use swiftdl_core::manager::{Item, Status};

/// The list's filters, by key and name.
const VIEWS: [(&str, &str); 4] = [("all", "All downloads"), ("active", "In progress"), ("done", "Completed"), ("failed", "Failed")];
const CATEGORIES: [&str; 8] = ["Video", "Music", "Programs", "Compressed", "Torrents", "Documents", "Images", "Other"];

fn actions() -> Vec<(String, String, &'static str)> {
    let mut out: Vec<(String, String, &str)> = vec![
        ("new".into(), "New download".into(), "Ctrl N"),
        ("pause-all".into(), "Pause all downloads".into(), ""),
        ("resume-all".into(), "Resume all downloads".into(), ""),
    ];
    out.extend(list::LIMITS.iter().map(|&k| {
        let label = if k == 0 { "Remove speed limit".to_string() } else { format!("Limit speed to {}/s", crate::format::size(k * 1024)) };
        (format!("limit:{k}"), label, "")
    }));
    out.push(("settings".into(), "Open settings".into(), ""));
    out.push(("extension".into(), "Set up browser extension".into(), ""));
    out
}

fn status_word(status: Status) -> &'static str {
    match status {
        Status::Queued => "Queued",
        Status::Downloading => "Downloading",
        Status::Paused => "Paused",
        Status::Completed => "Completed",
        Status::Error => "Failed",
    }
}

/// Downloads that match, then actions, then places to go.
fn lines(query: &str, items: &[Item]) -> Vec<PaletteLine> {
    let query = query.trim().to_lowercase();
    let matches = |text: &str| query.is_empty() || text.to_lowercase().contains(&query);
    let mut out: Vec<PaletteLine> = Vec::new();
    let mut at = 0;
    let mut section = |out: &mut Vec<PaletteLine>, title: &str, entries: Vec<(String, String, String)>| {
        if entries.is_empty() {
            return;
        }
        out.push(PaletteLine { section: title.into(), at: -1, ..Default::default() });
        for (id, label, hint) in entries {
            out.push(PaletteLine { id: id.into(), label: label.into(), hint: hint.into(), at, ..Default::default() });
            at += 1;
        }
    };
    let downloads = items
        .iter()
        .filter(|i| !query.is_empty() && (matches(&i.filename) || matches(&i.url)))
        .take(8)
        .map(|i| (format!("dl:{}", i.id), i.filename.clone(), status_word(i.status).to_string()))
        .collect();
    section(&mut out, "Downloads", downloads);
    section(&mut out, "Actions", actions().into_iter().filter(|a| matches(&a.1)).map(|(id, label, hint)| (id, label, hint.to_string())).collect());
    let views = VIEWS.iter().map(|(key, name)| (key.to_string(), format!("Go to {name}")));
    let categories = CATEGORIES.iter().map(|name| (format!("cat:{name}"), format!("Go to {name}")));
    let places = views
        .chain(categories)
        .filter(|(_, label)| matches(label))
        .map(|(key, label)| (format!("view:{key}"), label, String::new()))
        .take(if query.is_empty() { VIEWS.len() } else { usize::MAX })
        .collect();
    section(&mut out, "Navigation", places);
    out
}

impl App {
    pub fn open_palette(&mut self) {
        let p = self.main.global::<Palette>();
        p.set_query("".into());
        p.set_open(true);
        self.fill_palette();
    }

    fn fill_palette(&self) {
        let p = self.main.global::<Palette>();
        let found = lines(&p.get_query(), &self.items);
        p.set_count(found.iter().filter(|l| l.at >= 0).count() as i32);
        p.set_chosen(0);
        p.set_lines(ModelRc::from(Rc::new(VecModel::from(found))));
    }

    fn run_palette(&mut self, id: &str) {
        self.main.global::<Palette>().set_open(false);
        self.main.invoke_take_focus();
        if let Some(limit) = id.strip_prefix("limit:") {
            let mut s = self.mgr.settings();
            s.speed_limit_kib = limit.parse().unwrap_or(0);
            self.mgr.set_settings(s);
        } else if let Some(key) = id.strip_prefix("view:") {
            self.filter = key.into();
            self.selected.clear();
            self.main.set_filter(key.into());
        } else if let Some(download) = id.strip_prefix("dl:").and_then(|d| d.parse::<u64>().ok()) {
            // Show it even when the current filter or search would hide it.
            self.filter = "all".into();
            self.main.set_filter("all".into());
            self.search.clear();
            self.main.set_search_text("".into());
            self.selected = [download].into();
        } else if id == "settings" {
            prefs::open_later(0);
        } else {
            self.do_action(id);
        }
        self.refresh_list();
    }
}

pub fn wire(main: &MainWindow) {
    let p = main.global::<Palette>();
    p.on_typed(|| {
        app::with(|a| a.fill_palette());
    });
    // Run once the line that was clicked has returned: the list is rebuilt.
    p.on_run(|id| {
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            app::with(|a| a.run_palette(&id));
        });
    });
    p.on_enter(|| {
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            app::with(|a| {
                let p = a.main.global::<Palette>();
                let chosen = p.get_chosen();
                let found = p.get_lines().iter().find(|l| l.at == chosen).map(|l| l.id.to_string());
                if let Some(id) = found {
                    a.run_palette(&id);
                }
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::lines;

    fn item(id: u64, name: &str) -> swiftdl_core::manager::Item {
        serde_json::from_value(serde_json::json!({
            "id": id, "url": format!("https://x.example/{name}"), "filename": name, "path": name,
            "size": 1, "downloaded": 0, "status": "paused", "category": "Other", "addedAt": 1, "resumable": true,
        }))
        .unwrap()
    }

    #[test]
    fn an_empty_search_offers_actions_and_the_main_views() {
        let found = lines("", &[item(1, "a.zip")]);
        let sections: Vec<String> = found.iter().filter(|l| l.at < 0).map(|l| l.section.to_string()).collect();
        assert_eq!(sections, ["Actions", "Navigation"]);
        assert_eq!(found.iter().filter(|l| l.id.starts_with("view:")).count(), 4);
        let places: Vec<i32> = found.iter().filter(|l| l.at >= 0).map(|l| l.at).collect();
        assert_eq!(places, (0..places.len() as i32).collect::<Vec<_>>());
    }

    #[test]
    fn typing_finds_downloads_first_and_nothing_for_nonsense() {
        let items = [item(1, "Ubuntu.iso"), item(2, "notes.txt")];
        let found = lines("  ubu ", &items);
        assert_eq!(found[0].section, "Downloads");
        assert_eq!((found[1].id.as_str(), found[1].hint.as_str()), ("dl:1", "Paused"));
        assert!(lines("zzzz", &items).is_empty());
    }
}
