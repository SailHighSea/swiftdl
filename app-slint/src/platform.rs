//! What the computer is asked for directly. Windows has its own calls; Linux
//! and macOS go through winit and a few small crates.

#[cfg_attr(windows, path = "platform/windows.rs")]
#[cfg_attr(not(windows), path = "platform/other.rs")]
mod native;
pub use native::*;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// Whether this is an installed copy, whose shortcuts carry the app's id.
static INSTALLED: AtomicBool = AtomicBool::new(false);

#[cfg(windows)]
fn installed() -> bool {
    INSTALLED.load(Ordering::Relaxed)
}

pub fn open_path(path: &Path) -> anyhow::Result<()> {
    Ok(open::that_detached(path)?)
}

/// Opens a web page; anything but http(s) is refused.
pub fn open_url(url: &str) -> anyhow::Result<()> {
    anyhow::ensure!(url.starts_with("https://") || url.starts_with("http://"), "not a web link");
    Ok(open::that_detached(url)?)
}

/// Gives up being the one running copy, before an updated one is started.
pub fn release_instance() {
    crate::instance::release();
}

pub fn set_installed(installed: bool) {
    INSTALLED.store(installed, Ordering::Relaxed);
}
