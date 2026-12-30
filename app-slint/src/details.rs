//! What the details panel shows, and its speed graph.

use crate::app::App;
use crate::{Details, Pair, format};
use slint::{Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};
use std::rc::Rc;
use swiftdl_core::manager::{Item, Status};

const WIDE: u32 = 600;
const TALL: u32 = 112;
/// How many points of one download's speed are kept, about one a second.
pub const POINTS: usize = 60;

/// The speed line as coverage values (0 or 255), right-aligned: the newest
/// point is at the right edge. The interface tints it with the theme.
pub fn graph(history: &[f64]) -> Vec<u8> {
    let mut mask = vec![0u8; (WIDE * TALL) as usize];
    let recent = &history[history.len().saturating_sub(POINTS)..];
    let top = recent.iter().copied().fold(0.0, f64::max);
    if recent.len() < 2 || top <= 0.0 {
        return mask;
    }
    let step = WIDE as f64 / (POINTS - 1) as f64;
    let left = WIDE as f64 - 1.0 - step * (recent.len() - 1) as f64;
    let at = |i: usize| (left + step * i as f64, (TALL - 4) as f64 - (recent[i] / top).clamp(0.0, 1.0) * (TALL - 8) as f64);
    for i in 1..recent.len() {
        let ((x0, y0), (x1, y1)) = (at(i - 1), at(i));
        let steps = (x1 - x0).abs().max((y1 - y0).abs()).ceil().max(1.0) as u32;
        for s in 0..=steps {
            let t = s as f64 / steps as f64;
            let (x, y) = ((x0 + (x1 - x0) * t).round() as i64, (y0 + (y1 - y0) * t).round() as i64);
            for dx in -1..=1 {
                for dy in -1..=1 {
                    let (px, py) = (x + dx, y + dy);
                    if (0..WIDE as i64).contains(&px) && (0..TALL as i64).contains(&py) {
                        mask[(py as u32 * WIDE + px as u32) as usize] = 255;
                    }
                }
            }
        }
    }
    mask
}

pub fn image(mask: &[u8]) -> Image {
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(WIDE, TALL);
    for (pixel, a) in buffer.make_mut_slice().iter_mut().zip(mask) {
        *pixel = Rgba8Pixel { r: 0, g: 0, b: 0, a: *a };
    }
    Image::from_rgba8(buffer)
}

fn added(at: u64) -> String {
    chrono::DateTime::from_timestamp_millis(at as i64)
        .map(|t| t.with_timezone(&chrono::Local).format("%b %-d, %Y, %-I:%M %p").to_string())
        .unwrap_or_default()
}

fn stats(item: &Item) -> Vec<Pair> {
    let pair = |key: &str, value: String| Pair { key: key.into(), value: value.into() };
    if item.status == Status::Completed {
        let mut out = vec![
            pair("Size", item.size.map_or_else(|| "—".into(), format::size)),
            pair("Finished", item.completed_at.map_or_else(|| "—".into(), |t| format::when(t, chrono::Local::now()))),
        ];
        if item.verified {
            out.push(pair("Checksum", "SHA-256 matches".into()));
        }
        return out;
    }
    let done = format::size(item.downloaded);
    let mut out = vec![pair("Downloaded", item.size.map_or_else(|| done.clone(), |s| format!("{done} of {}", format::size(s))))];
    if item.status == Status::Downloading {
        if !item.size.is_some_and(|s| item.downloaded >= s) {
            out.push(pair("Speed", format::speed(item.speed)));
            out.push(pair("Time left", format::duration(format::eta(item))));
        }
        if item.connections > 0 {
            out.push(pair("Connections", item.connections.to_string()));
        }
    }
    out
}

impl App {
    /// Fills the panel from the one selected download.
    pub fn refresh_details(&mut self) {
        if !self.main.get_show_details() {
            return;
        }
        let one = (self.selected.len() == 1).then(|| self.selected.iter().next()).flatten().and_then(|id| self.item(*id)).cloned();
        self.refresh_torrent(one.clone());
        let Some(item) = one else {
            self.main.set_details(Details::default());
            return;
        };
        let settings = self.mgr.settings();
        let running = item.status == Status::Downloading;
        let finishing = running && item.size.is_some_and(|s| item.downloaded >= s);
        let history = self.speeds.get(&item.id).map(Vec::as_slice).unwrap_or_default();
        let top = history.iter().copied().fold(0.0, f64::max);
        let progress = format::progress(&item);
        let queue = settings.queues.keys().position(|q| *q == item.queue).map_or(0, |p| p as i32 + 1);
        self.main.set_details(Details {
            one: true,
            id: item.id as i32,
            name: item.filename.as_str().into(),
            category: item.category.as_str().into(),
            status: if finishing { "Finishing…".into() } else { format::status(&item).into() },
            status_key: match item.status {
                Status::Downloading => "downloading",
                Status::Completed => "completed",
                Status::Error => "error",
                Status::Queued => "queued",
                Status::Paused => "paused",
            }
            .into(),
            host: format::host(&item.url).into(),
            percent: if item.size.is_some() { format!("{}%", (progress * 100.0).floor()).into() } else { Default::default() },
            progress,
            peak: if top > 0.0 { format!("Peak {}", format::speed(top)).into() } else { Default::default() },
            folder: item.path.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default().into(),
            url: item.url.as_str().into(),
            queue,
            queue_enabled: !running && item.status != Status::Completed,
            resumable: if item.resumable { "Yes" } else { "No, the server doesn't support it" }.into(),
            added: added(item.added_at).into(),
            error: if item.status == Status::Error { item.error.clone().unwrap_or_default().into() } else { Default::default() },
            finished: item.status == Status::Completed,
            running: running || item.status == Status::Queued,
            torrent: item.torrent_files.is_some(),
        });
        self.main.set_stats(ModelRc::from(Rc::new(VecModel::from(stats(&item)))));
        if top > 0.0 {
            self.main.set_graph(image(&graph(history)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(mask: &[u8], x: u32) -> Vec<u32> {
        (0..TALL).filter(|y| mask[(y * WIDE + x) as usize] > 0).collect()
    }

    #[test]
    fn the_graph_ends_at_the_right_edge_and_rises_with_speed() {
        assert!(graph(&[]).iter().all(|a| *a == 0));
        assert!(graph(&[0.0, 0.0]).iter().all(|a| *a == 0));
        let mask = graph(&[10.0, 20.0]);
        assert!(lit(&mask, 0).is_empty());
        // Half speed sits lower than the peak.
        assert!(lit(&mask, WIDE - 1)[0] < lit(&mask, WIDE - 11)[0]);
        let long: Vec<f64> = (0..500).map(f64::from).collect();
        assert!(!lit(&graph(&long), 0).is_empty());
        assert_eq!(graph(&long).len(), (WIDE * TALL) as usize);
    }
}
