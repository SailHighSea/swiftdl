//! The Tauri side of the backend's [`Host`]: its windows, tray icons,
//! notifications and events.

use std::any::Any;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use swiftdl_core::Host;
use swiftdl_core::manager::{DownloadManager, Item, Status};
use swiftdl_core::power::Countdown;
use swiftdl_core::settings::Settings;
use swiftdl_core::updater::Progress;
use swiftdl_core::updates::Found;
use tauri::window::{ProgressBarState, ProgressBarStatus};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;

pub struct TauriHost(pub AppHandle);

/// The app handle behind the manager, for commands and windows.
pub trait ManagerApp {
    fn app_handle(&self) -> &AppHandle;
}

impl ManagerApp for DownloadManager {
    fn app_handle(&self) -> &AppHandle {
        let host: &dyn Any = self.host();
        &host.downcast_ref::<TauriHost>().expect("the app's manager has a Tauri host").0
    }
}

impl Host for TauriHost {
    fn downloads_changed(&self, items: &[Item], windows: &[(u64, String)]) {
        self.taskbar_progress(items, windows);
        crate::minitray::update(&self.0, items);
        let _ = self.0.emit("downloads", items);
    }

    fn settings_changed(&self, settings: &Settings) {
        let _ = self.0.emit("settings", settings);
    }

    fn power_changed(&self, countdown: Option<Countdown>) {
        let _ = self.0.emit("power", countdown);
    }

    fn updates_found(&self, found: Found) {
        let _ = self.0.emit_to("main", "updates", found);
    }

    fn notify(&self, title: &str, body: &str) {
        let _ = self.0.notification().builder().title(title).body(body).show();
    }

    fn open_window(&self, label: &str, query: &str, title: &str) -> anyhow::Result<()> {
        Ok(crate::windows::open(&self.0, label, query, title)?)
    }

    fn window_visible(&self, label: &str) -> Option<bool> {
        self.0.get_webview_window(label).map(|w| w.is_visible().unwrap_or(true))
    }

    fn restore_window(&self, label: &str) {
        crate::windows::restore(&self.0, label);
    }

    fn close_window(&self, label: &str) {
        if let Some(w) = self.0.get_webview_window(label) {
            let _ = w.close();
        }
    }

    fn show_main_window(&self) {
        crate::show_main_window(&self.0);
    }

    fn keep_on_top(&self, on: bool) {
        if let Some(w) = self.0.get_webview_window("main") {
            let _ = w.set_always_on_top(on);
        }
    }

    fn open_file(&self, path: &Path) -> anyhow::Result<()> {
        Ok(self.0.opener().open_path(path.to_string_lossy(), None::<&str>)?)
    }

    fn reveal_file(&self, path: &Path) -> anyhow::Result<()> {
        Ok(self.0.opener().reveal_item_in_dir(path)?)
    }

    fn quit(&self) {
        self.0.exit(0);
    }
}

impl TauriHost {
    /// Progress on taskbar buttons (#28): the main window shows all running
    /// downloads together, and each download's own window shows that download,
    /// so it's there when the main window is closed to the tray. A bar while
    /// sizes are known, a pulse while they aren't.
    fn taskbar_progress(&self, items: &[Item], windows: &[(u64, String)]) {
        static LAST: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);
        const NONE: u64 = u64::MAX;
        const PULSE: u64 = u64::MAX - 1;
        fn state(running: &[&Item]) -> u64 {
            let (done, total) = running.iter().filter_map(|i| i.size.filter(|s| *s > 0).map(|s| (i.downloaded.min(s), s))).fold((0u64, 0u64), |a, b| (a.0 + b.0, a.1 + b.1));
            match (running.is_empty(), total) {
                (true, _) => NONE,
                (false, 0) => PULSE,
                (false, t) => done * 100 / t,
            }
        }
        let running: Vec<&Item> = items.iter().filter(|i| i.status == Status::Downloading).collect();
        let mut wanted = vec![("main".to_string(), state(&running))];
        for (id, label) in windows {
            let one: Vec<&Item> = running.iter().copied().filter(|i| i.id == *id).collect();
            wanted.push((label.clone(), state(&one)));
        }
        let mut last = LAST.lock().unwrap();
        let last = last.get_or_insert_with(HashMap::new);
        // A closed window forgets its bar: a new one needs it set again.
        last.retain(|label, _| wanted.iter().any(|(l, _)| l == label) && self.0.get_webview_window(label).is_some());
        for (label, s) in wanted {
            if last.insert(label.clone(), s) == Some(s) {
                continue;
            }
            let Some(w) = self.0.get_webview_window(&label) else {
                // Not open (yet): try again on the next tick.
                last.remove(&label);
                continue;
            };
            let bar = match s {
                NONE => ProgressBarState { status: Some(ProgressBarStatus::None), progress: None },
                PULSE => ProgressBarState { status: Some(ProgressBarStatus::Indeterminate), progress: None },
                p => ProgressBarState { status: Some(ProgressBarStatus::Normal), progress: Some(p) },
            };
            let _ = w.set_progress_bar(bar);
        }
    }
}

/// The main window's update banner.
pub fn update_progress(app: &AppHandle, progress: Progress) {
    let _ = app.emit_to("main", "update-progress", progress);
}

/// The unpacked extension shipped with the app, for "Load unpacked".
pub fn bundled_extension_dir(app: &AppHandle) -> Option<PathBuf> {
    swiftdl_core::browser::bundled_extension_dir(app.path().resource_dir().ok())
}

/// Opens the extension's store page in that browser.
pub fn open_store_in(app: &AppHandle, browser: &str) -> anyhow::Result<()> {
    let (url, with) = swiftdl_core::browser::store_page(browser)?;
    Ok(app.opener().open_url(url, Some(with))?)
}
