//! A torrent's files, trackers and peers in the details panel.

use crate::app::App;
use crate::tree::{LEVELS, Line, Tree};
use crate::{FileRow, PeerRow, TorrentPane, format, list};
use slint::SharedString;
use std::collections::HashMap;
use swiftdl_core::manager::{Item, Status};

/// The most lines of files shown at once.
const ROWS: usize = 500;

/// The panel's short list of priorities; finer levels keep their own names.
fn word(priority: &str) -> &str {
    if priority == "Off" { "Skip" } else { priority }
}

fn level(action: &str) -> Option<usize> {
    let name = if action == "Skip" { "Off" } else { action };
    LEVELS.iter().position(|l| l.0 == name)
}

/// Size and state of one line: how far the chosen files under it have got.
fn row(tree: &Tree, line: Line, done: &HashMap<usize, u64>, sizes: &[u64], finished: bool, single: bool, editable: bool) -> FileRow {
    let chosen: Vec<usize> = tree.under(line.key).into_iter().filter(|i| tree.is_on(*i)).collect();
    let total: u64 = chosen.iter().map(|i| sizes[*i]).sum();
    let got: Option<u64> = if finished { Some(total) } else { chosen.iter().map(|i| done.get(i).copied()).sum() };
    let progress = match got {
        Some(got) if total > 0 => (got as f32 / total as f32).min(1.0),
        _ => 0.0,
    };
    let about = match (chosen.is_empty(), got) {
        (true, _) => format!("{} · skipped", format::size(line.size)),
        (false, Some(_)) => format!("{} · {}%", format::size(line.size), (progress * 100.0).floor()),
        (false, None) => format::size(line.size),
    };
    FileRow {
        key: line.key,
        depth: line.depth as i32,
        folder: line.folder,
        open: line.open,
        check: i32::from(line.check),
        name: line.name.into(),
        about: about.into(),
        progress,
        priority: if single || !editable { Default::default() } else { word(line.priority).into() },
    }
}

impl App {
    /// Fills the Files, Trackers and Peers tabs for the download shown.
    pub fn refresh_torrent(&mut self, item: Option<Item>) {
        let Some(item) = item.filter(|i| i.torrent_files.is_some()) else {
            self.pane_tree = None;
            return;
        };
        let meta = item.torrent_meta.clone().unwrap_or_default();
        let finished = item.status == Status::Completed;
        let single = meta.files.len() == 1;
        let editable = !finished && !single;

        if self.pane_tree.as_ref().is_none_or(|(id, tree)| *id != item.id || tree.count() != meta.files.len()) {
            self.pane_tree = Some((item.id, Tree::new(meta.files.iter().map(|f| (f.path.as_str(), f.size)))));
        }
        let Some((_, tree)) = &mut self.pane_tree else { return };
        tree.choose(item.torrent_files.as_deref().unwrap_or_default(), &item.torrent_prio);

        let by_name: HashMap<&str, u64> = item.torrent_progress.iter().map(|f| (f.name.as_str(), f.done)).collect();
        let done: HashMap<usize, u64> = meta.files.iter().enumerate().filter_map(|(i, f)| by_name.get(f.path.as_str()).map(|d| (i, *d))).collect();
        let sizes: Vec<u64> = meta.files.iter().map(|f| f.size).collect();
        let lines = tree.lines();
        let hidden = lines.len().saturating_sub(ROWS);
        let rows: Vec<FileRow> = lines.into_iter().take(ROWS).map(|line| row(tree, line, &done, &sizes, finished, single, editable)).collect();
        let files_note = if meta.files.is_empty() {
            "Start the download to see its files.".to_string()
        } else if hidden > 0 {
            format!("{hidden} more lines not shown; close some folders.")
        } else {
            format!("{} of {} file{} chosen", tree.chosen().len(), tree.count(), if tree.count() == 1 { "" } else { "s" })
        };

        let speed = |v: f64| SharedString::from(if v >= 1.0 { format::speed(v) } else { "0".into() });
        let peers: Vec<PeerRow> = item
            .torrent_peers
            .iter()
            .map(|p| PeerRow { address: p.address.as_str().into(), client: p.client.as_str().into(), down: speed(p.down), up: speed(p.up) })
            .collect();
        let peers_note = if item.status != Status::Downloading {
            "Peers show while the download is running.".to_string()
        } else {
            format!("{} connected · {} seen", peers.len(), item.torrent_seen)
        };

        if let Some(model) = list::sync(self.main.get_files(), rows) {
            self.main.set_files(model);
        }
        if let Some(model) = list::sync(self.main.get_peers(), peers) {
            self.main.set_peers(model);
        }
        let trackers: Vec<SharedString> = meta.trackers.iter().map(|t| t.as_str().into()).collect();
        if let Some(model) = list::sync(self.main.get_trackers(), trackers) {
            self.main.set_trackers(model);
        }
        self.main.set_pane(TorrentPane { editable, files_note: files_note.into(), peers_note: peers_note.into(), hash: meta.hash.into() });
    }

    /// A tick, a folder or a priority in the Files tab.
    pub fn change_files(&mut self, action: &str, key: i32) {
        let Some((id, tree)) = &mut self.pane_tree else { return };
        let id = *id;
        if action == "open" {
            tree.open_or_close(key);
        } else {
            match (action, level(action)) {
                ("tick", _) => tree.toggle(key),
                (_, Some(level)) => tree.set_priority(key, level),
                _ => return,
            }
            if tree.chosen().is_empty() {
                self.main.set_notice("Keep at least one file.".into());
            } else {
                let (files, prio) = tree.request();
                match self.mgr.set_torrent_choice(id, files, prio) {
                    Ok(()) => {
                        let items = self.mgr.snapshot();
                        self.set_items(items);
                    }
                    Err(e) => self.main.set_notice(e.into()),
                }
            }
        }
        self.refresh_details();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_adds_up_its_chosen_files() {
        let mut tree = Tree::new([("Big/a", 100), ("Big/b", 100)]);
        let folder = tree.lines().remove(0);
        let done = HashMap::from([(0, 50), (1, 100)]);
        let got = row(&tree, folder, &done, &[100, 100], false, false, true);
        assert_eq!((got.progress, got.priority.as_str()), (0.75, "Normal"));
        tree.choose(&[0], &[]);
        let lines = tree.lines();
        let skipped = lines.into_iter().next().map(|l| row(&tree, l, &done, &[100, 100], false, false, false));
        assert_eq!(skipped.map(|r| (r.progress, r.priority.to_string())), Some((0.5, String::new())));
        assert_eq!((level("Skip"), level("High"), level("nonsense")), (Some(9), Some(2), None));
        assert_eq!(word("Off"), "Skip");
    }
}
