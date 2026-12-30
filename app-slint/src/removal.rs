//! Panel's way of removing: the rows go at once and running ones pause, but
//! the list only forgets them when the note with Undo is gone.

use crate::app::{self, App};
use crate::MainWindow;
use slint::{Timer, TimerMode};
use std::time::Duration;
use swiftdl_core::manager::{Item, Status};

const UNDO: Duration = Duration::from_millis(6000);

#[derive(Default)]
pub struct Removal {
    /// Off the list, not yet forgotten.
    hidden: Vec<u64>,
    /// Those of them that were running.
    live: Vec<u64>,
    /// Undone while still stopping: started again once they have paused.
    revive: Vec<u64>,
    timer: Timer,
}

impl Removal {
    /// Leaves out what is on its way out, and returns the undone downloads that
    /// can now be started again.
    fn filter(&mut self, items: &mut Vec<Item>) -> Vec<u64> {
        items.retain(|i| !self.hidden.contains(&i.id));
        let ready: Vec<u64> = items.iter().filter(|i| i.status == Status::Paused && self.revive.contains(&i.id)).map(|i| i.id).collect();
        self.revive.retain(|id| !ready.contains(id) && items.iter().any(|i| i.id == *id));
        ready
    }
}

/// What the note says.
fn note(names: &[String]) -> String {
    match names {
        [one] => format!("Removed {one}"),
        _ => format!("Removed {} downloads", names.len()),
    }
}

impl App {
    /// The backend's list, less what is being removed.
    pub fn set_items(&mut self, mut items: Vec<Item>) {
        let ready = self.removal.filter(&mut items);
        self.items = items;
        if !ready.is_empty() {
            self.mgr.resume(&ready);
        }
    }

    pub fn remove_with_undo(&mut self, ids: Vec<u64>) {
        if ids.is_empty() {
            return;
        }
        // One note at a time: an earlier removal is settled first.
        self.commit_removal();
        let names: Vec<String> = ids.iter().filter_map(|id| self.item(*id)).map(|i| i.filename.clone()).collect();
        let live: Vec<u64> = ids.iter().copied().filter(|id| self.item(*id).is_some_and(|i| matches!(i.status, Status::Downloading | Status::Queued))).collect();
        self.mgr.pause(&live);
        self.selected.retain(|id| !ids.contains(id));
        self.removal.revive.retain(|id| !ids.contains(id));
        self.removal.hidden = ids;
        self.removal.live = live;
        self.items.retain(|i| !self.removal.hidden.contains(&i.id));
        self.main.set_undo_note(note(&names).into());
        self.removal.timer.start(TimerMode::SingleShot, UNDO, || {
            app::with(App::commit_removal);
        });
        self.refresh_list();
    }

    /// Past undoing: the list forgets them. Their files stay.
    pub fn commit_removal(&mut self) {
        self.removal.timer.stop();
        self.removal.live.clear();
        let ids = std::mem::take(&mut self.removal.hidden);
        if !ids.is_empty() {
            self.mgr.remove(&ids, false);
            self.main.set_undo_note("".into());
        }
    }

    fn undo_removal(&mut self) {
        self.removal.timer.stop();
        self.removal.hidden.clear();
        let live = std::mem::take(&mut self.removal.live);
        self.removal.revive.extend(live);
        self.main.set_undo_note("".into());
        let items = self.mgr.snapshot();
        self.set_items(items);
        self.refresh_list();
    }
}

pub fn wire(main: &MainWindow) {
    main.on_undo(|| {
        Timer::single_shot(Duration::ZERO, || {
            app::with(App::undo_removal);
        });
    });
}

#[cfg(test)]
mod tests {
    use super::{Removal, note};
    use swiftdl_core::manager::Item;

    fn item(id: u64, status: &str) -> Item {
        serde_json::from_value(serde_json::json!({
            "id": id, "url": "https://x.example/a", "filename": "a", "path": "a",
            "size": 1, "downloaded": 0, "status": status, "category": "Other", "addedAt": 1, "resumable": true,
        }))
        .unwrap()
    }

    #[test]
    fn hidden_rows_stay_out_and_undone_ones_restart_once_paused() {
        let mut r = Removal { hidden: vec![1], revive: vec![2], ..Default::default() };
        let mut items = vec![item(1, "paused"), item(2, "downloading")];
        assert!(r.filter(&mut items).is_empty());
        assert_eq!(items.len(), 1);
        let mut items = vec![item(2, "paused")];
        assert_eq!(r.filter(&mut items), [2]);
        assert!(r.filter(&mut items).is_empty());
    }

    #[test]
    fn the_note_names_one_and_counts_more() {
        assert_eq!(note(&["a.zip".into()]), "Removed a.zip");
        assert_eq!(note(&["a".into(), "b".into()]), "Removed 2 downloads");
    }
}
