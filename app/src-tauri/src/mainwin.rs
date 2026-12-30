//! The main window. In the tray it doesn't exist: closing it frees its web
//! view (about 70 MB), and opening SwiftDL builds it again, where it was.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewWindow, WebviewWindowBuilder, Window};

#[derive(Clone, Copy)]
struct Place {
    at: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
}

/// Where the window was when it closed, for this run.
static PLACE: Mutex<(Option<Place>, bool)> = Mutex::new((None, false));
/// The download to show once the page has loaded ("See in SwiftDL").
static REVEAL: Mutex<Option<u64>> = Mutex::new(None);
/// Closed with "keep running in the tray" off: quit with the last window.
static QUITTING: AtomicBool = AtomicBool::new(false);
/// One window is built at a time.
static BUILDING: Mutex<()> = Mutex::new(());

/// Brings the main window forward, building it first if it was closed.
pub fn show(app: &AppHandle) {
    QUITTING.store(false, Ordering::SeqCst);
    if let Some(w) = app.get_webview_window("main") {
        front(&w);
        return;
    }
    // Built on its own thread: on the main thread WebView2 deadlocks (#4).
    let app = app.clone();
    std::thread::spawn(move || {
        let _one = BUILDING.lock().unwrap();
        if let Some(w) = app.get_webview_window("main") {
            front(&w);
            return;
        }
        let Some(config) = app.config().app.windows.iter().find(|w| w.label == "main") else { return };
        match WebviewWindowBuilder::from_config(&app, config).and_then(|b| b.build()) {
            Ok(w) => {
                crate::windows::polish(&w);
                if let Some(mgr) = app.try_state::<std::sync::Arc<crate::manager::DownloadManager>>() {
                    crate::main_zoom(&app, mgr.settings().ui_scale);
                }
                put_back(&app, &w);
                front(&w);
            }
            Err(e) => crate::applog::error(format!("could not open the main window: {e:#}")),
        }
    });
}

fn front(w: &WebviewWindow) {
    let _ = w.unminimize();
    let _ = w.show();
    let _ = w.set_focus();
}

fn put_back(app: &AppHandle, w: &WebviewWindow) {
    let (place, maximized) = *PLACE.lock().unwrap();
    // A screen that has since been unplugged: leave it centred.
    if let Some(p) = place
        && app.monitor_from_point(f64::from(p.at.x) + f64::from(p.size.width) / 2.0, f64::from(p.at.y) + 10.0).ok().flatten().is_some()
    {
        let _ = w.set_position(p.at);
        let _ = w.set_size(p.size);
    }
    if maximized {
        let _ = w.maximize();
    }
}

/// Notes where the window is, just before it closes.
fn remember(w: &Window) {
    // A minimized window reports a place far off screen.
    if w.is_minimized().unwrap_or(false) {
        return;
    }
    let mut place = PLACE.lock().unwrap();
    place.1 = w.is_maximized().unwrap_or(false);
    if !place.1
        && let (Ok(at), Ok(size)) = (w.outer_position(), w.inner_size())
    {
        place.0 = Some(Place { at, size });
    }
}

/// What closing the main window does.
#[derive(Debug, PartialEq)]
enum OnClose {
    /// Free the window and stay in the tray.
    Destroy,
    /// An update is installing from this page: keep it.
    Hide,
    /// Close, and quit once no other window is left.
    Quit,
}

fn on_close(close_to_tray: bool, installing: bool) -> OnClose {
    match (close_to_tray, installing) {
        (false, _) => OnClose::Quit,
        (true, true) => OnClose::Hide,
        (true, false) => OnClose::Destroy,
    }
}

/// The close button (or Alt+F4) on the main window.
pub fn closing(w: &Window, close_to_tray: bool, api: &tauri::CloseRequestApi) {
    remember(w);
    match on_close(close_to_tray, crate::updater::installing()) {
        OnClose::Destroy => {}
        OnClose::Hide => {
            api.prevent_close();
            let _ = w.hide();
        }
        OnClose::Quit => QUITTING.store(true, Ordering::SeqCst),
    }
}

/// Whether SwiftDL stays running after its last window closed.
pub fn stays_in_tray() -> bool {
    !QUITTING.load(Ordering::SeqCst)
}

/// Opens the main window at one download.
pub fn reveal(app: &AppHandle, id: u64) {
    use tauri::Emitter as _;
    if app.get_webview_window("main").is_some() {
        let _ = app.emit_to("main", "reveal", id);
    } else {
        *REVEAL.lock().unwrap() = Some(id);
    }
    show(app);
}

/// The download a newly built page should show, once.
pub fn take_reveal() -> Option<u64> {
    REVEAL.lock().unwrap().take()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_config_builds_the_window_at_startup() {
        // A platform's file replaces the whole window list, so each needs it.
        for text in [include_str!("../tauri.conf.json"), include_str!("../tauri.windows.conf.json")] {
            let config: serde_json::Value = serde_json::from_str(text).unwrap();
            assert_eq!(config["app"]["windows"][0]["create"], false);
        }
    }

    #[test]
    fn closing_frees_the_window_unless_quitting_or_updating() {
        assert_eq!(on_close(true, false), OnClose::Destroy);
        assert_eq!(on_close(true, true), OnClose::Hide);
        assert_eq!(on_close(false, false), OnClose::Quit);
        assert_eq!(on_close(false, true), OnClose::Quit);
    }
}
