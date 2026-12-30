//! Where this copy keeps its data, where downloads go by default and where the
//! files shipped with it are.

use std::path::{Path, PathBuf};
use swiftdl_core::browser;

/// Set to try an installed copy without touching the computer: nothing is
/// registered with it, and a running SwiftDL is left alone. Point `APPDATA`
/// (`HOME` or `XDG_DATA_HOME` elsewhere) at a scratch folder as well.
const SANDBOX: &str = "SWIFTDL_SANDBOX";

/// The app's own id, shared with the WebView2 app so either hands over to the
/// other.
const APP_ID: &str = "com.swiftdl.app";

pub struct Places {
    /// No `portable` file beside the program: it was installed.
    pub installed: bool,
    /// Whether browsers, magnet links and sign-in may be registered.
    pub integrate: bool,
    pub instance: &'static str,
}

pub fn places(portable: bool, sandbox: bool) -> Places {
    Places { installed: !portable, integrate: !sandbox, instance: if sandbox { "com.swiftdl.sandbox" } else { APP_ID } }
}

pub fn current() -> Places {
    places(browser::portable_dir().is_some(), std::env::var_os(SANDBOX).is_some())
}

/// The folder for new downloads when Settings names none: the user's own
/// Downloads folder, as the app has always used.
pub fn downloads(places: &Places, data: &Path) -> PathBuf {
    let own = if places.integrate { dirs::download_dir() } else { None };
    own.unwrap_or_else(|| data.join("Downloads"))
}

/// The folder an installer put the `extension` folders in, for a program at
/// `exe`.
fn resources_of(exe: &Path, os: &str) -> Option<PathBuf> {
    let dir = exe.parent()?;
    Some(match os {
        // SwiftDL.app/Contents/MacOS/x, with the files in Contents/Resources.
        "macos" => dir.parent()?.join("Resources"),
        // usr/bin/x, with the files in usr/lib/SwiftDL (.deb, .rpm, AppImage).
        "linux" => dir.parent()?.join("lib").join("SwiftDL"),
        _ => dir.to_path_buf(),
    })
}

pub fn resources() -> Option<PathBuf> {
    resources_of(&std::env::current_exe().ok()?, std::env::consts::OS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sandbox_registers_nothing_and_has_its_own_instance() {
        let real = places(false, false);
        assert!(real.installed && real.integrate);
        assert_eq!(real.instance, "com.swiftdl.app");
        let trial = places(false, true);
        assert!(!trial.integrate);
        assert_ne!(trial.instance, real.instance);
        assert_eq!(downloads(&trial, Path::new("d")), Path::new("d").join("Downloads"));
        assert!(!places(true, false).installed);
    }

    #[test]
    fn finds_the_shipped_files_on_each_system() {
        let at = |exe: &str, os: &str| resources_of(Path::new(exe), os).unwrap();
        assert_eq!(at("/apps/SwiftDL/swiftdl-app.exe", "windows"), Path::new("/apps/SwiftDL"));
        assert_eq!(at("/usr/bin/swiftdl-app", "linux"), Path::new("/usr/lib/SwiftDL"));
        assert_eq!(at("/A/SwiftDL.app/Contents/MacOS/swiftdl-app", "macos"), Path::new("/A/SwiftDL.app/Contents/Resources"));
    }

    #[test]
    fn the_version_matches_the_backend() {
        // updater::current_tag comes from crates/core, the installers from here.
        if option_env!("SWIFTDL_BUILD_TAG").is_none_or(str::is_empty) {
            assert_eq!(swiftdl_core::updater::current_tag(), format!("v{}", env!("CARGO_PKG_VERSION")));
        }
    }
}
