//! Linux and macOS: the window through winit, the folder picker and messages
//! through the desktop's own dialogs. There is no backdrop, no taskbar bar and
//! no dropping links onto the window.

use slint::winit_030::WinitWindowAccessor;
use std::path::{Path, PathBuf};

/// The scale the window's screen asks for, whatever Slint is drawing at.
pub fn scale_of(window: &slint::Window) -> Option<f32> {
    window.with_winit_window(|w| w.scale_factor() as f32)
}

/// Whether this window is the one being used.
pub fn is_front(window: &slint::Window) -> bool {
    window.with_winit_window(|w| w.has_focus()).unwrap_or_default()
}

/// Windows stay solid here.
pub fn backdrop(_window: &slint::Window, _material: &str, _dark: bool) -> bool {
    false
}

/// The system decides a frameless window's corners.
pub fn round_corners(_window: &slint::Window) {}

/// The screen a window is on, as left, top, right, bottom. Panels and docks are
/// not taken out: the system moves a window that would sit under one.
pub fn work_area(window: &slint::Window) -> Option<(i32, i32, i32, i32)> {
    window
        .with_winit_window(|w| {
            let screen = w.current_monitor()?;
            let (at, size) = (screen.position(), screen.size());
            Some((at.x, at.y, at.x + size.width as i32, at.y + size.height as i32))
        })
        .flatten()
}

/// Lets the pointer drag a window that has no frame, as its title bar would.
pub fn drag(window: &slint::Window) {
    window.with_winit_window(|w| {
        if let Err(e) = w.drag_window() {
            swiftdl_core::applog::error(format!("window not moved: {e}"));
        }
    });
}

pub fn to_front(window: &slint::Window) {
    window.set_minimized(false);
    window.with_winit_window(|w| w.focus_window());
}

pub fn taskbar_progress(_window: &slint::Window, _progress: Option<f32>) {}

/// Asks for a folder. `None` when the person cancels.
pub fn pick_folder(_owner: &slint::Window, start: &str) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new();
    if Path::new(start).is_dir() {
        dialog = dialog.set_directory(start);
    }
    dialog.pick_folder()
}

/// The file manager with the file selected, where it can select one.
pub fn reveal(path: &Path) -> anyhow::Result<()> {
    if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg("-R").arg(path).spawn()?;
        return Ok(());
    }
    Ok(open::that_detached(path.parent().unwrap_or(path))?)
}

pub fn notify(title: &str, body: &str) {
    let (title, body) = (title.to_string(), body.to_string());
    // Waiting for the desktop's answer must not hold up the caller.
    std::thread::spawn(move || {
        if let Err(e) = notify_rust::Notification::new().appname("SwiftDL").summary(&title).body(&body).show() {
            swiftdl_core::applog::error(format!("notification not shown: {e}"));
        }
    });
}

pub fn message(text: &str) {
    rfd::MessageDialog::new().set_title("SwiftDL").set_description(text).show();
}
