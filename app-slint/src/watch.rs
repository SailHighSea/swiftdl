//! Settings the main window applies as it goes: its interface size, and
//! watching the clipboard for download links.

use crate::app::{self, App};
use crate::{Connect, Palette, Prefs, add, links, platform};
use slint::platform::WindowEvent;
use slint::{ComponentHandle, Timer, TimerMode};
use std::time::Duration;
use swiftdl_core::media;

/// What the window remembers between looks.
#[derive(Default)]
pub struct Watch {
    /// Whether the main window was in front last time.
    front: bool,
    /// The last link offered, so it is offered once.
    offered: String,
}

/// The interface sizes allowed, as a factor. Anything else is 100%.
fn ratio(percent: u32) -> f32 {
    if (80..=160).contains(&percent) { percent as f32 / 100.0 } else { 1.0 }
}

/// Whether a copied link looks like something to download: a file by its
/// ending, a magnet link or a video page.
fn worth_offering(url: &str) -> bool {
    const ENDINGS: [&str; 18] = ["zip", "rar", "7z", "iso", "exe", "msi", "dmg", "pkg", "deb", "rpm", "apk", "mp4", "mkv", "mp3", "flac", "pdf", "torrent", "gz"];
    if url.to_ascii_lowercase().starts_with("magnet:") {
        return true;
    }
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let ending = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    ending.is_some_and(|e| ENDINGS.contains(&e.as_str())) || media::is_media_url(url)
}

impl App {
    /// A question or panel is over the window: don't open another on top.
    pub fn busy_with_a_dialog(&self) -> bool {
        let m = &self.main;
        m.global::<Prefs>().get_open() || m.global::<Palette>().get_open() || m.global::<Connect>().get_open() || !m.get_ask_title().is_empty() || m.get_editing_address()
    }

    fn apply_size(&self) {
        let window = self.main.window();
        let Some(native) = platform::scale_of(window) else { return };
        let wanted = native * ratio(self.settings_now().ui_scale);
        if (window.scale_factor() - wanted).abs() < 0.01 {
            return;
        }
        let size = window.size();
        window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: wanted });
        window.dispatch_event(WindowEvent::Resized { size: size.to_logical(wanted) });
    }

    fn look_at_clipboard(&mut self) {
        let front = platform::is_front(self.main.window());
        let came_back = front && !self.watch.front;
        self.watch.front = front;
        if !came_back || !self.settings_now().watch_clipboard || self.busy_with_a_dialog() {
            return;
        }
        let text = self.main.invoke_pasted();
        let Some(url) = links::first_url(&text) else { return };
        if url == self.watch.offered || !worth_offering(url) {
            return;
        }
        self.watch.offered = url.to_string();
        add::open_later(None, Some(url.to_string()));
    }
}

/// Looks a few times a second; both jobs cost next to nothing when idle.
pub fn start() -> Timer {
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_millis(400), || {
        app::with(|a| {
            if a.main.window().is_visible() {
                a.apply_size();
                a.look_at_clipboard();
            } else {
                a.watch.front = false;
            }
        });
    });
    // The window is in front when it first opens: that isn't coming back to it.
    app::with(|a| a.watch.front = true);
    timer
}

#[cfg(test)]
mod tests {
    use super::{ratio, worth_offering};

    #[test]
    fn only_download_links_are_offered() {
        for yes in ["https://a.test/x.ZIP", "https://a.test/x.iso?token=1", "magnet:?xt=urn:btih:abc", "https://www.youtube.com/watch?v=abc"] {
            assert!(worth_offering(yes), "{yes}");
        }
        for no in ["https://a.test/", "https://a.test/page.html", "https://a.test/?file=x.zip", "", "zip"] {
            assert!(!worth_offering(no), "{no}");
        }
    }

    #[test]
    fn sizes_outside_the_range_are_left_alone() {
        assert_eq!(ratio(125), 1.25);
        for odd in [0, 79, 161, 10_000] {
            assert_eq!(ratio(odd), 1.0);
        }
    }
}
