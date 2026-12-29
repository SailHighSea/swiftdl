//! Loading `settings.json` and `downloads.json` without losing them. A file
//! that can't be understood is set aside instead of being overwritten by the
//! next save, and both are copied to `backup/` before another version of
//! SwiftDL first touches them.

use anyhow::{Context, Result};
use serde::de::DeserializeOwned;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const FILES: [&str; 2] = ["settings.json", "downloads.json"];
/// The version that last ran, so a change of version is noticed.
const MARKER: &str = "version";
/// Backups kept. They hold what the list holds, sign-in cookies of unfinished
/// downloads included, so old ones don't pile up.
const KEEP: usize = 3;

fn now_ms() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis())
}

/// Reads a saved file; a missing one gives the default. A damaged one is
/// renamed to `<name>.damaged-<time>` and also gives the default. Fails when
/// the file can be neither read nor set aside: carrying on would overwrite it.
pub fn load<T: DeserializeOwned + Default>(path: &Path) -> Result<T> {
    let mut tries = 0;
    let bytes = loop {
        match std::fs::read(path) {
            Ok(bytes) => break bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(T::default()),
            // A virus scanner or a sync tool can hold a file for a moment.
            Err(_) if tries < 10 => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(e).with_context(|| format!("could not read {}", path.display())),
        }
        tries += 1;
    };
    match serde_json::from_slice(&bytes) {
        Ok(value) => Ok(value),
        Err(e) => {
            let mut aside = path.as_os_str().to_owned();
            aside.push(format!(".damaged-{}", now_ms()));
            let aside = PathBuf::from(aside);
            std::fs::rename(path, &aside).with_context(|| format!("could not set aside {}", path.display()))?;
            crate::applog::error(format!("{} could not be understood ({e}); it was kept as {}", path.display(), aside.display()));
            Ok(T::default())
        }
    }
}

/// Copies the saved files to `backup/<time>-before-<tag>/` when `tag` isn't the
/// version that ran last. Call before anything is loaded or saved.
pub fn backup_before(data_dir: &Path, tag: &str) -> Result<()> {
    let marker = data_dir.join(MARKER);
    if std::fs::read_to_string(&marker).is_ok_and(|last| last == tag) {
        return Ok(());
    }
    let present: Vec<&str> = FILES.into_iter().filter(|f| data_dir.join(f).is_file()).collect();
    if !present.is_empty() {
        let backups = data_dir.join("backup");
        let to = backups.join(format!("{}-before-{tag}", now_ms()));
        std::fs::create_dir_all(&to).with_context(|| format!("could not create {}", to.display()))?;
        for file in present {
            std::fs::copy(data_dir.join(file), to.join(file)).with_context(|| format!("could not back up {file}"))?;
        }
        prune(&backups);
    }
    // Written last, so a failed backup is tried again next time.
    std::fs::write(&marker, tag).with_context(|| format!("could not write {}", marker.display()))
}

/// Removes all but the newest backups. Only folders this module named go.
fn prune(backups: &Path) {
    let mut ours: Vec<(u128, PathBuf)> = std::fs::read_dir(backups)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let (time, _) = name.to_str()?.split_once("-before-")?;
            Some((time.parse().ok()?, e.path()))
        })
        .collect();
    ours.sort();
    for (_, old) in ours.iter().rev().skip(KEEP) {
        let _ = std::fs::remove_dir_all(old);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manager::{Item, Status};
    use crate::settings::Settings;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("swiftdl-data-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    #[test]
    fn a_missing_file_gives_the_default() {
        let dir = folder("missing");
        assert!(load::<Vec<Item>>(&dir.join("downloads.json")).unwrap().is_empty());
        assert!(names(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_file_is_set_aside_not_lost() {
        let dir = folder("damaged");
        let path = dir.join("downloads.json");
        for bad in [&b"[{\"id\":1,"[..], b"", b"\0\0\0\0", b"\xff\xfe", b"{\"not\":\"a list\"}"] {
            std::fs::write(&path, bad).unwrap();
            assert!(load::<Vec<Item>>(&path).unwrap().is_empty());
            assert!(!path.exists());
            let kept = names(&dir);
            assert_eq!(kept.len(), 1, "{kept:?}");
            assert!(kept[0].starts_with("downloads.json.damaged-"));
            assert_eq!(std::fs::read(dir.join(&kept[0])).unwrap(), bad);
            std::fs::remove_file(dir.join(&kept[0])).unwrap();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_left_alone() {
        let dir = folder("unreadable");
        // A folder in the file's place can't be read as one.
        let path = dir.join("settings.json");
        std::fs::create_dir(&path).unwrap();
        assert!(load::<Settings>(&path).is_err());
        assert!(path.is_dir());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What v0.6.7 saved, with made-up values. A later build must still read it.
    #[test]
    fn files_saved_by_earlier_versions_still_load() {
        let dir = folder("old");
        std::fs::write(
            dir.join("downloads.json"),
            r#"[{"id":7,"url":"https://a.example/f.zip","filename":"f.zip","path":"D:\\x\\f.zip",
            "size":100,"downloaded":40,"status":"paused","error":null,"category":"Compressed",
            "addedAt":1,"completedAt":null,"resumable":true,"headers":[["Cookie","a=b"]],
            "remaining":[[40,100]],"segments":[],"speed":0.0,"connections":0}]"#,
        )
        .unwrap();
        std::fs::write(dir.join("settings.json"), r#"{"connections":4,"theme":"dark"}"#).unwrap();
        let items: Vec<Item> = load(&dir.join("downloads.json")).unwrap();
        assert_eq!((items.len(), items[0].id, items[0].downloaded), (1, 7, 40));
        assert!(items[0].status == Status::Paused);
        let settings: Settings = load(&dir.join("settings.json")).unwrap();
        assert_eq!((settings.connections, settings.theme.as_str()), (4, "dark"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_version_backs_the_files_up_once() {
        let dir = folder("backup");
        let backups = dir.join("backup");
        // A first run has nothing to keep.
        backup_before(&dir, "v1.0.0").unwrap();
        assert!(!backups.exists());
        std::fs::write(dir.join("settings.json"), "old settings").unwrap();
        std::fs::write(dir.join("downloads.json"), "old list").unwrap();
        backup_before(&dir, "v1.0.0").unwrap();
        assert!(!backups.exists());
        backup_before(&dir, "v1.1.0").unwrap();
        backup_before(&dir, "v1.1.0").unwrap();
        let made = names(&backups);
        assert_eq!(made.len(), 1, "{made:?}");
        assert!(made[0].ends_with("-before-v1.1.0"));
        assert_eq!(std::fs::read_to_string(backups.join(&made[0]).join("downloads.json")).unwrap(), "old list");
        assert_eq!(std::fs::read_to_string(backups.join(&made[0]).join("settings.json")).unwrap(), "old settings");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_newest_backups_are_kept() {
        let dir = folder("prune");
        let backups = dir.join("backup");
        std::fs::create_dir_all(backups.join("mine")).unwrap();
        for time in 1..=4 {
            std::fs::create_dir_all(backups.join(format!("{time}-before-v0.{time}.0"))).unwrap();
        }
        std::fs::write(dir.join("settings.json"), "{}").unwrap();
        backup_before(&dir, "v1.0.0").unwrap();
        let left = names(&backups);
        assert_eq!(left.len(), KEEP + 1, "{left:?}");
        assert!(left.contains(&"mine".to_string()));
        assert!(!left.iter().any(|n| n.starts_with("1-") || n.starts_with("2-")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
