//! The Slint side of the backend's [`Host`]. It is called from any thread, so
//! it hands everything to the interface thread.

use crate::app::{self, App, Visible};
use crate::{add, platform, progress, update};
use std::path::Path;
use swiftdl_core::Host;
use swiftdl_core::manager::Item;
use swiftdl_core::power::{Action, Countdown};
use swiftdl_core::settings::Settings;
use swiftdl_core::updates::Found;

pub struct SlintHost {
    pub visible: Visible,
}

fn ui(f: impl FnOnce(&mut App) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || {
        app::with(f);
    });
}

impl Host for SlintHost {
    fn downloads_changed(&self, items: &[Item], windows: &[(u64, String)]) {
        let (items, windows) = (items.to_vec(), windows.to_vec());
        ui(move |a| {
            a.set_items(items);
            a.sample();
            a.refresh_list();
            a.refresh_downloads(&windows);
        });
    }

    fn settings_changed(&self, settings: &Settings) {
        let settings = settings.clone();
        // Queued twice: the manager stores the settings after telling us.
        ui(move |_| ui(move |a| a.restyle(&settings)));
    }

    fn power_changed(&self, countdown: Option<Countdown>) {
        ui(move |a| {
            let text = countdown.map(|c| {
                let does = if c.action == Action::Sleep { "Sleeping" } else { "Shutting down" };
                format!("{does} in {} seconds", c.left)
            });
            a.main.set_countdown(text.unwrap_or_default().into());
        });
    }

    fn updates_found(&self, found: Found) {
        ui(move |a| update::found_automatically(a, found.app()));
    }

    fn notify(&self, title: &str, body: &str) {
        platform::notify(title, body);
    }

    fn open_window(&self, label: &str, query: &str, _title: &str) -> anyhow::Result<()> {
        // Said at once, so the manager doesn't ask for it twice.
        self.visible.lock().unwrap().insert(label.to_string(), true);
        let number = query.split_once('=').and_then(|(_, n)| n.parse::<u64>().ok()).ok_or_else(|| anyhow::anyhow!("unknown window {query}"))?;
        if query.starts_with("confirm=") {
            add::open_later(Some(number), None);
        } else {
            progress::open_later(label.to_string(), number);
        }
        Ok(())
    }

    fn window_visible(&self, label: &str) -> Option<bool> {
        self.visible.lock().unwrap().get(label).copied()
    }

    fn restore_window(&self, label: &str) {
        let label = label.to_string();
        ui(move |a| {
            // Only a window that exists comes back.
            if let Some(id) = a.mgr.download_of(&label).filter(|_| a.downloads.contains_key(&label)) {
                a.open_download(label, id);
            }
        });
    }

    fn close_window(&self, label: &str) {
        let label = label.to_string();
        ui(move |a| a.close_download(&label));
    }

    fn show_main_window(&self) {
        ui(App::show_main);
    }

    fn keep_on_top(&self, on: bool) {
        ui(move |a| a.main.set_on_top(on));
    }

    fn open_file(&self, path: &Path) -> anyhow::Result<()> {
        platform::open_path(path)
    }

    fn reveal_file(&self, path: &Path) -> anyhow::Result<()> {
        platform::reveal(path)
    }

    fn quit(&self) {
        ui(|a| a.quit());
    }
}
