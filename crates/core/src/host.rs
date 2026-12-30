//! What the backend asks of the app around it. Downloads are identified to the
//! interface by id, and a window by its label (`dl-<id>` shows one download,
//! `new-<n>` asks about a new one).

use crate::manager::Item;
use crate::power::Countdown;
use crate::settings::Settings;
use crate::updates::Found;
use std::any::Any;
use std::path::Path;

/// Called from the backend's own threads as well as the interface's.
pub trait Host: Any + Send + Sync {
    /// The download list, at most twice a second, when something changed.
    /// `windows` says which window label shows which download.
    fn downloads_changed(&self, items: &[Item], windows: &[(u64, String)]);
    fn settings_changed(&self, settings: &Settings);
    /// The countdown to sleep or shutdown; `None` when there is none.
    fn power_changed(&self, countdown: Option<Countdown>);
    fn updates_found(&self, found: Found);
    fn notify(&self, title: &str, body: &str);
    fn open_window(&self, label: &str, query: &str, title: &str) -> anyhow::Result<()>;
    /// Whether that window is on screen; `None` when there is no such window.
    fn window_visible(&self, label: &str) -> Option<bool>;
    /// Brings a window back from the tray.
    fn restore_window(&self, label: &str);
    fn close_window(&self, label: &str);
    fn show_main_window(&self);
    fn keep_on_top(&self, on: bool);
    fn open_file(&self, path: &Path) -> anyhow::Result<()>;
    fn reveal_file(&self, path: &Path) -> anyhow::Result<()>;
    fn quit(&self);
}
