//! The Panel theme's own words: what an opened row shows, and the card of one
//! download.

use crate::app::App;
use crate::{Opened, Pair, details, format};
use slint::{ModelRc, VecModel};
use std::rc::Rc;
use std::time::{Duration, Instant};
use swiftdl_core::manager::{Item, Status};

/// How long a download has been seen running, for "Time" and "Average speed"
/// on its finished card. Unknown if it was well under way when first seen.
pub struct Watched {
    seconds: Option<f64>,
    at: Instant,
    running: bool,
}

impl Watched {
    pub fn new(item: &Item, now: Instant) -> Self {
        let early = item.downloaded == 0 || item.size.is_some_and(|s| (item.downloaded as f64) < s as f64 * 0.02);
        Watched { seconds: (item.status != Status::Completed && early).then_some(0.0), at: now, running: item.status == Status::Downloading }
    }

    pub fn see(&mut self, item: &Item, now: Instant) {
        if let Some(seconds) = &mut self.seconds
            && self.running
        {
            *seconds += now.duration_since(self.at).min(Duration::from_secs(2)).as_secs_f64();
        }
        self.at = now;
        self.running = item.status == Status::Downloading;
    }

    /// At least a second, or nothing worth saying.
    pub fn seconds(&self) -> Option<f64> {
        self.seconds.filter(|s| *s >= 1.0)
    }
}

/// The heading of a download's card: its speed while it runs.
pub fn card_title(item: &Item) -> String {
    match item.status {
        Status::Completed => "Download complete".into(),
        Status::Error => "Download failed".into(),
        Status::Queued => "Waiting in line".into(),
        Status::Paused => "Paused".into(),
        Status::Downloading if item.size.is_some_and(|s| item.downloaded >= s) => "Finishing…".into(),
        Status::Downloading if item.speed > 0.0 => format::speed(item.speed),
        Status::Downloading => "Starting…".into(),
    }
}

/// The line under the name on a card that hasn't finished.
pub fn card_sub(item: &Item) -> String {
    let got = format::size(item.downloaded);
    let amount = item.size.map_or_else(|| got.clone(), |s| format!("{got} of {}", format::size(s)));
    let note = item.note.clone().unwrap_or_default();
    let running = item.status == Status::Downloading;
    let finishing = running && item.size.is_some_and(|s| item.downloaded >= s);
    // Still preparing (fetching the video tools): no numbers to show yet.
    if !note.is_empty() && (item.status == Status::Queued || (running && item.downloaded == 0) || finishing) {
        return note;
    }
    if item.status == Status::Error || finishing {
        return amount;
    }
    let eta = format::eta(item);
    let left = if running && item.speed > 0.0 && eta.is_finite() && eta > 0.0 { format!("{} left", format::duration(eta)) } else { String::new() };
    let media = item.format.is_some() || item.torrent_files.is_some();
    [amount, left, if media && running { note } else { String::new() }].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
}

fn date(at: u64) -> String {
    chrono::DateTime::from_timestamp_millis(at as i64)
        .map(|t| t.with_timezone(&chrono::Local).format("%b %-d, %Y, %-I:%M %p").to_string())
        .unwrap_or_default()
}

/// The facts under an opened row.
fn facts(item: &Item, peak: f64) -> Vec<(&'static str, String)> {
    let mut out = vec![];
    if item.status == Status::Downloading {
        let torrent = item.torrent_files.is_some();
        let count = if torrent { item.torrent_peers.len() } else { item.connections };
        out.push((if torrent { "Peers" } else { "Connections" }, if count == 0 { "None yet".into() } else { count.to_string() }));
        out.push(("Fastest", format::speed(peak)));
    }
    if item.status != Status::Completed {
        out.push(("Pause and resume", if item.resumable { "Yes" } else { "Not on this server" }.into()));
    }
    out.push(("Added", date(item.added_at)));
    if let Some(at) = item.completed_at {
        out.push(("Finished", date(at)));
    }
    if item.verified {
        out.push(("Checksum", "SHA-256 matches".into()));
    }
    out
}

/// The row's main button: what it says and does.
fn main_action(status: &Status) -> (&'static str, &'static str) {
    match status {
        Status::Completed => ("Open", "open"),
        Status::Error => ("Retry", "resume"),
        Status::Downloading | Status::Queued => ("Pause", "pause"),
        Status::Paused => ("Resume", "resume"),
    }
}

impl App {
    /// Fills the view below the opened row.
    pub fn refresh_opened(&mut self) {
        let Some(item) = self.open.and_then(|id| self.item(id)) else {
            self.open = None;
            return;
        };
        let history = self.speeds.get(&item.id).map(Vec::as_slice).unwrap_or_default();
        let peak = history.iter().copied().fold(0.0, f64::max);
        let graph = item.status == Status::Downloading && history.len() >= 4 && peak > 0.0;
        let queues = self.mgr.settings().queues;
        let (label, action) = main_action(&item.status);
        let facts: Vec<Pair> = facts(item, peak).into_iter().map(|(k, v)| Pair { key: k.into(), value: v.into() }).collect();
        let next = Opened {
            id: item.id as i32,
            problem: if item.status == Status::Error { item.error.clone().unwrap_or_else(|| "Failed".into()).into() } else { Default::default() },
            folder: item.path.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default().into(),
            url: item.url.as_str().into(),
            queue: queues.keys().position(|q| *q == item.queue).map_or(0, |p| p as i32 + 1),
            queue_locked: matches!(item.status, Status::Downloading | Status::Completed),
            has_graph: graph,
            failed: item.status == Status::Error,
            main_label: label.into(),
            main_action: action.into(),
            facts: ModelRc::from(Rc::new(VecModel::from(facts))),
        };
        let picture = graph.then(|| details::image(&details::graph(history)));
        self.main.set_opened(next);
        if let Some(picture) = picture {
            self.main.set_opened_graph(picture);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(status: &str, downloaded: u64) -> Item {
        serde_json::from_value(serde_json::json!({
            "id": 1, "url": "u", "filename": "f", "path": "f", "size": 1000, "downloaded": downloaded,
            "status": status, "error": null, "category": "", "addedAt": 0, "completedAt": null, "resumable": true,
        }))
        .unwrap()
    }

    #[test]
    fn a_card_is_worded_by_where_its_download_is() {
        assert_eq!(card_title(&item("paused", 10)), "Paused");
        assert_eq!(card_title(&item("downloading", 10)), "Starting…");
        assert_eq!(card_title(&item("downloading", 1000)), "Finishing…");
        assert_eq!(card_sub(&item("paused", 10)), format!("{} of {}", format::size(10), format::size(1000)));
        assert_eq!(main_action(&Status::Error), ("Retry", "resume"));
        let shown: Vec<_> = facts(&item("completed", 1000), 0.0).iter().map(|f| f.0).collect();
        assert_eq!(shown, ["Added"]);
    }

    #[test]
    fn running_time_counts_only_while_seen_downloading() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut watched = Watched::new(&item("downloading", 0), start);
        watched.see(&item("downloading", 100), at(1));
        watched.see(&item("paused", 100), at(2));
        watched.see(&item("paused", 100), at(60));
        assert_eq!(watched.seconds(), Some(2.0));
        // Opened half way through: its time is not known.
        let mut late = Watched::new(&item("downloading", 500), start);
        late.see(&item("completed", 1000), at(5));
        assert_eq!(late.seconds(), None);
    }
}
