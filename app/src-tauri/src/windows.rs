//! Small per-download windows, like IDM's: "New download" when the browser
//! hands over a file, then live progress, then "Download complete".

use tauri::{AppHandle, Manager, Monitor, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

/// Frameless windows on Windows 11 get a 1px light border from the system,
/// which looks like a white frame in dark mode. Ask for no border and
/// rounded corners; the shadow stays.
pub fn polish(window: &WebviewWindow) {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        #[link(name = "dwmapi")]
        unsafe extern "system" {
            fn DwmSetWindowAttribute(hwnd: *mut c_void, attr: u32, value: *const c_void, size: u32) -> i32;
        }
        const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
        const DWMWA_BORDER_COLOR: u32 = 34;
        const DWMWCP_ROUND: u32 = 2;
        const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;
        if let Ok(hwnd) = window.hwnd() {
            unsafe {
                DwmSetWindowAttribute(hwnd.0, DWMWA_WINDOW_CORNER_PREFERENCE, (&DWMWCP_ROUND as *const u32).cast(), 4);
                DwmSetWindowAttribute(hwnd.0, DWMWA_BORDER_COLOR, (&DWMWA_COLOR_NONE as *const u32).cast(), 4);
            }
        }
    }
    #[cfg(not(windows))]
    let _ = window;
}

/// Card width plus the transparent margin the page uses for its shadow.
const WINDOW_WIDTH: f64 = 520.0 + 2.0 * 16.0;
/// The Panel theme's card is narrower, and opens in the corner of the screen.
const PANEL_WIDTH: f64 = 400.0 + 2.0 * 16.0;
/// The height a Panel card's window opens at; the page then fits it to the card.
const PANEL_HEIGHT: f64 = 560.0;
/// Each card opened while others are still up sits this much further in.
const CASCADE: f64 = 28.0;

/// Where a card's window goes: the bottom right corner of `area` (x, y,
/// width, height), `others` cards already there, never past its top left.
fn corner(area: (i32, i32, u32, u32), size: (u32, u32), others: usize, scale: f64) -> (i32, i32) {
    let step = ((others % 6) as f64 * CASCADE * scale) as i32;
    let x = area.0 + area.2 as i32 - size.0 as i32 - step;
    let y = area.1 + area.3 as i32 - size.1 as i32 - step;
    (x.max(area.0), y.max(area.1))
}

/// The top and height of a window that becomes `height` tall while its bottom
/// edge stays put, kept between `top_limit` and the bottom edge.
fn grow_up(top: i32, old_height: u32, height: u32, top_limit: i32) -> (i32, u32) {
    let bottom = top + old_height as i32;
    let new_top = bottom - height as i32;
    // A window dragged near the top of the screen grows down instead.
    (new_top.max(top_limit.min(top)), height)
}

fn is_card(label: &str) -> bool {
    label.starts_with("dl-") || label.starts_with("new-")
}

/// Puts a running download's window away in the tray, like IDM's "Hide".
/// If that can't be done it is minimized to the taskbar instead.
fn goes_to_tray(label: &str, running: bool, has_tray: bool) -> bool {
    is_card(label) && running && has_tray
}

/// `item` is the download the window shows, if it is still running.
pub fn to_tray(w: &WebviewWindow, item: Option<&crate::manager::Item>) -> tauri::Result<()> {
    let app = w.app_handle();
    if let Some(item) = item
        && goes_to_tray(w.label(), true, app.tray_by_id("main").is_some())
    {
        // Without an icon of its own the window would be hard to find again.
        match crate::minitray::add(app, item) {
            Ok(()) => return w.hide(),
            Err(e) => crate::applog::error(format!("no tray icon for {}: {e:#}", w.label())),
        }
    }
    w.minimize()
}

/// Brings back a download window that was put away in the tray.
pub fn restore(app: &AppHandle, label: &str) {
    if let Some(w) = app.get_webview_window(label)
        && !w.is_visible().unwrap_or(true)
    {
        bring_to_front(&w);
    }
    if let Some(mgr) = app.try_state::<std::sync::Arc<crate::manager::DownloadManager>>()
        && let Some(id) = mgr.download_of(label)
    {
        crate::minitray::remove(app, id);
    }
}

/// The tray's "Show download windows".
pub fn restore_all(app: &AppHandle) {
    for label in app.webview_windows().keys().filter(|l| is_card(l)) {
        restore(app, label);
    }
}

/// The screen the user is on: the one with the pointer.
fn current_monitor(app: &AppHandle) -> Option<Monitor> {
    app.cursor_position()
        .ok()
        .and_then(|p| app.monitor_from_point(p.x, p.y).ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten())
}

/// Makes a card's window `height` tall (logical pixels). It grows upwards.
pub fn fit(w: &WebviewWindow, height: f64) -> tauri::Result<()> {
    if !is_card(w.label()) {
        return Ok(());
    }
    let (scale, pos, size) = (w.scale_factor()?, w.outer_position()?, w.outer_size()?);
    let height = (height.clamp(120.0, 1200.0) * scale).round() as u32;
    let top_limit = w.current_monitor()?.map_or(pos.y, |m| m.work_area().position.y);
    let (top, height) = grow_up(pos.y, size.height, height, top_limit);
    // In one step on Windows, so the card is never seen jumping.
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        #[link(name = "user32")]
        unsafe extern "system" {
            fn SetWindowPos(hwnd: *mut c_void, after: *mut c_void, x: i32, y: i32, w: i32, h: i32, flags: u32) -> i32;
        }
        const SWP_NOZORDER: u32 = 0x0004;
        const SWP_NOACTIVATE: u32 = 0x0010;
        let hwnd = w.hwnd()?;
        unsafe {
            SetWindowPos(hwnd.0, std::ptr::null_mut(), pos.x, top, size.width as i32, height as i32, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
    #[cfg(not(windows))]
    {
        w.set_size(PhysicalSize::new(size.width, height))?;
        w.set_position(PhysicalPosition::new(pos.x, top))?;
    }
    Ok(())
}

/// Puts a window in front of whatever the user is doing, like IDM's dialogs.
/// Windows only lets a background app flash its taskbar button, but a
/// window that is briefly "always on top" still appears above everything;
/// it then drops back to a normal window, staying in front.
fn bring_to_front(w: &WebviewWindow) {
    let _ = w.unminimize();
    let _ = w.show();
    let _ = w.set_always_on_top(true);
    let _ = w.set_focus();
    // Linux desktops refuse to let a background app take focus, so also ask the
    // shell to point at the window (#24), and leave the "New download" dialog
    // on top: it is small, and waits for an answer.
    #[cfg(target_os = "linux")]
    {
        let _ = w.request_user_attention(Some(tauri::UserAttentionType::Critical));
        if w.label().starts_with("new-") {
            return;
        }
    }
    let w = w.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(600));
        let _ = w.set_focus();
        let _ = w.set_always_on_top(false);
    });
}

/// Moves a new card's window to the bottom right corner of the user's screen,
/// above the taskbar. Where the system decides (Wayland), it stays put.
fn place(app: &AppHandle, w: &WebviewWindow) {
    let Some(m) = current_monitor(app) else {
        let _ = w.center();
        return;
    };
    let (area, scale) = (m.work_area(), m.scale_factor());
    let others = app.webview_windows().keys().filter(|l| is_card(l) && *l != w.label()).count();
    let size = ((PANEL_WIDTH * scale).round() as u32, (PANEL_HEIGHT * scale).round() as u32);
    let (x, y) = corner((area.position.x, area.position.y, area.size.width, area.size.height), size, others, scale);
    let _ = w.set_position(PhysicalPosition::new(x, y));
    // Again on the new screen, whose scale may differ from the first one's.
    let _ = w.set_size(PhysicalSize::new(size.0, size.1));
}

/// Opens `download.html?{query}` in a window called `label`, or brings an
/// existing one forward.
///
/// The window is built on its own thread. Building one on the main thread,
/// which is where synchronous commands run, deadlocks WebView2 on Windows:
/// pasting a YouTube link froze the whole app (#4).
pub fn open(app: &AppHandle, label: &str, query: &str, title: &str) -> tauri::Result<()> {
    if let Some(w) = app.get_webview_window(label) {
        bring_to_front(&w);
        return Ok(());
    }
    let (app, label, query, title) = (app.clone(), label.to_string(), query.to_string(), title.to_string());
    let panel = app.try_state::<std::sync::Arc<crate::manager::DownloadManager>>().is_some_and(|m| m.settings().look == "panel");
    std::thread::spawn(move || {
        // Transparent and frameless: the page draws the whole window (rounded
        // card and shadow), so no native frame, border or unpainted edge shows.
        let page = if panel { "panel-download.html" } else { "download.html" };
        // Otherwise tall enough for the New download window with every row;
        // the page then shrinks it to what it shows.
        let (width, height) = if panel { (PANEL_WIDTH, PANEL_HEIGHT) } else { (WINDOW_WIDTH, 470.0) };
        let builder = WebviewWindowBuilder::new(&app, &label, WebviewUrl::App(format!("{page}?{query}").into()))
            .title(&title)
            .inner_size(width, height)
            .resizable(false)
            .maximizable(false)
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .focused(true)
            .always_on_top(true);
        // A Panel card is moved to its corner before it is seen.
        let built = if panel { builder.visible(false) } else { builder.center() }.build();
        match built {
            Ok(w) => {
                if panel {
                    place(&app, &w);
                }
                bring_to_front(&w);
            }
            Err(e) => crate::applog::line(&format!("could not open window {label}: {e:#}")),
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_running_download_hides_in_the_tray() {
        assert!(goes_to_tray("dl-3", true, true));
        assert!(!goes_to_tray("dl-3", false, true), "finished or paused: minimize as usual");
        assert!(!goes_to_tray("dl-3", true, false), "no tray to come back from");
        assert!(goes_to_tray("new-1", true, true), "a browser download keeps its New download window");
        assert!(!goes_to_tray("main", true, true));
    }

    #[test]
    fn cards_sit_in_the_corner_and_cascade() {
        let area = (0, 0, 1920, 1040);
        assert_eq!(corner(area, (432, 560), 0, 1.0), (1488, 480));
        assert_eq!(corner(area, (432, 560), 1, 1.0), (1460, 452));
        assert_eq!(corner(area, (432, 560), 6, 1.0), (1488, 480));
        // A second screen to the left, and a card taller than the screen.
        assert_eq!(corner((-1280, 0, 1280, 500), (432, 560), 0, 1.0), (-432, 0));
    }

    #[test]
    fn cards_grow_upwards_within_the_screen() {
        assert_eq!(grow_up(480, 560, 300, 0), (740, 300));
        assert_eq!(grow_up(740, 300, 560, 0), (480, 560));
        assert_eq!(grow_up(20, 300, 560, 0), (0, 560));
    }
}
