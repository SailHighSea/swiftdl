//! "Is there a newer SwiftDL?" Looks at the GitHub releases and, when the user
//! asks, updates this copy: an installed one through the installer, a portable
//! one by replacing its files where they are.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
#[cfg(any(windows, test))]
use std::path::{Path, PathBuf};
use swiftdl_engine::Client;

pub const REPO: &str = "SailHighSea/swiftdl";

/// What this build is. Dev builds are tagged like `v0.3.1-dev4`; the workflow
/// passes the tag in, otherwise it's the plain version.
pub fn current_tag() -> String {
    option_env!("SWIFTDL_BUILD_TAG").filter(|t| !t.is_empty()).map(String::from).unwrap_or_else(|| format!("v{}", env!("CARGO_PKG_VERSION")))
}

/// Orders releases: `0.3.1-dev2` < `0.3.1-dev10` < `0.3.1` < `0.3.2-dev1`.
fn key(tag: &str) -> Option<(u32, u32, u32, u32)> {
    let t = tag.trim_start_matches('v');
    let (ver, dev) = match t.split_once("-dev") {
        Some((v, n)) => (v, n.parse().ok()?),
        None => (t, u32::MAX),
    };
    let mut p = ver.split('.').map(|x| x.parse::<u32>().ok());
    Some((p.next()??, p.next()??, p.next()??, dev))
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
    draft: bool,
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

/// This platform's download among a release's files: the portable archive for a
/// portable copy, otherwise the installer.
fn pick_asset(assets: &[Asset], portable: bool) -> Option<String> {
    if portable {
        let os = if cfg!(windows) { "windows" } else if cfg!(target_os = "macos") { "macos" } else { "linux" };
        let cpu = if cfg!(target_os = "macos") { "universal" } else if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
        // No archive for this PC: none, so the user is sent to the release page
        // rather than handed an installer.
        return pick_portable(assets, os, cpu);
    }
    if cfg!(windows) {
        return pick_windows(assets, cfg!(target_arch = "aarch64"));
    }
    if cfg!(target_os = "macos") {
        return assets.iter().find(|a| a.name.ends_with(".dmg")).map(|a| a.browser_download_url.clone());
    }
    None // Linux: .deb, .rpm or AppImage; the user picks on the release page.
}

/// The Windows installer for this CPU. An ARM64 PC takes the ARM64 one; every
/// other PC takes the x64 one and never the ARM64 one (Windows refuses to run it).
fn pick_windows(assets: &[Asset], arm: bool) -> Option<String> {
    let installers = assets.iter().filter(|a| a.name.ends_with("-setup.exe") || a.name.ends_with("_installer.exe"));
    let mut found = installers.clone().find(|a| a.name.contains("arm64") == arm);
    // An ARM64 PC with no ARM64 installer in the release runs the x64 one.
    if found.is_none() && arm {
        found = installers.clone().next();
    }
    found.map(|a| a.browser_download_url.clone())
}

fn pick_portable(assets: &[Asset], os: &str, cpu: &str) -> Option<String> {
    let stem = format!("_{os}-{cpu}-portable.");
    assets.iter().find(|a| a.name.contains(&stem)).map(|a| a.browser_download_url.clone())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub tag: String,
    pub url: String,
    pub prerelease: bool,
    /// This copy's download, when the release has one.
    pub asset: Option<String>,
}

/// The newest release for this channel if it's newer than the running build.
pub async fn check(client: &Client, include_dev: bool) -> Result<Option<UpdateInfo>> {
    let url = format!("https://api.github.com/repos/{REPO}/releases?per_page=30");
    let res = client
        .get(&url)
        .header("User-Agent", format!("SwiftDL/{}", env!("CARGO_PKG_VERSION")))
        .header("Accept", "application/vnd.github+json")
        .timeout(std::time::Duration::from_secs(20))
        .send()
        .await
        .context("couldn't reach GitHub")?;
    if !res.status().is_success() {
        bail!("GitHub answered {}", res.status());
    }
    let body = res.bytes().await.context("couldn't read GitHub's answer")?;
    let releases: Vec<Release> = serde_json::from_slice(&body).context("unexpected answer from GitHub")?;
    let current = key(&current_tag());
    let portable = crate::browser::portable_dir().is_some();
    let best = releases
        .into_iter()
        .filter(|r| !r.draft && (include_dev || !r.prerelease))
        .filter_map(|r| key(&r.tag_name).map(|k| (k, r)))
        .max_by_key(|(k, _)| *k);
    Ok(best.filter(|(k, _)| Some(*k) > current).map(|(_, r)| UpdateInfo { asset: pick_asset(&r.assets, portable), tag: r.tag_name, url: r.html_url, prerelease: r.prerelease }))
}

#[cfg(windows)]
async fn download(client: &Client, url: &str) -> Result<Vec<u8>> {
    if !url.starts_with(&format!("https://github.com/{REPO}/releases/download/")) {
        bail!("refusing to install from {url}");
    }
    Ok(client.get(url).header("User-Agent", "SwiftDL").send().await?.error_for_status()?.bytes().await?.to_vec())
}

/// Downloads the Windows installer and starts it. The caller then quits the
/// app so the installer can replace it; `/P` shows only a progress bar, `/UPDATE` keeps
/// the user's shortcuts, and `/R` starts SwiftDL again afterwards.
#[cfg(windows)]
pub async fn run_installer(client: &Client, url: &str) -> Result<()> {
    let bytes = download(client, url).await?;
    let path = std::env::temp_dir().join(url.rsplit('/').next().unwrap_or("SwiftDL-setup.exe"));
    std::fs::write(&path, &bytes).with_context(|| format!("could not save {}", path.display()))?;
    std::process::Command::new(&path).args(["/P", "/R", "/UPDATE"]).spawn().context("could not start the installer")?;
    Ok(())
}

/// Downloads the portable zip and replaces this copy's files with it. Returns
/// the program to start; the caller then quits.
#[cfg(windows)]
pub async fn update_portable(client: &Client, url: &str) -> Result<PathBuf> {
    let exe = std::env::current_exe().context("could not find this program")?;
    let bytes = download(client, url).await?;
    apply_portable(&bytes, &exe)?;
    Ok(exe)
}

#[cfg(not(windows))]
pub async fn run_installer(_client: &Client, _url: &str) -> Result<()> {
    bail!("installing in place is only supported on Windows")
}

#[cfg(not(windows))]
pub async fn update_portable(_client: &Client, _url: &str) -> Result<std::path::PathBuf> {
    bail!("installing in place is only supported on Windows")
}

/// Where a zip entry belongs inside the app folder, or `None` for anything an
/// update must not write (the user's `data`, unsafe paths). The release zip has
/// a `SwiftDL/` folder around the files; a hand-made one may not.
#[cfg(any(windows, test))]
fn portable_entry(name: &str) -> Option<PathBuf> {
    let name = name.replace('\\', "/");
    let name = name.strip_prefix("SwiftDL/").unwrap_or(&name);
    let parts: Vec<&str> = name.split('/').collect();
    if parts.iter().any(|p| p.is_empty() || *p == "." || *p == ".." || p.contains(':')) {
        return None;
    }
    let wanted = match parts[..] {
        ["SwiftDL.exe"] => true,
        ["extension" | "extension-firefox", _, ..] => true,
        _ => false,
    };
    wanted.then(|| parts.iter().collect())
}

/// Unpacks the zip beside the app first, so a damaged download changes nothing,
/// then moves the files into place. The program goes last.
#[cfg(any(windows, test))]
fn apply_portable(zip: &[u8], exe: &Path) -> Result<()> {
    let dir = exe.parent().context("this program has no folder")?;
    let staging = dir.join("update-tmp");
    let _ = std::fs::remove_dir_all(&staging);
    let done = unpack(zip, &staging).and_then(|files| install(&staging, &files, exe));
    let _ = std::fs::remove_dir_all(&staging);
    done
}

#[cfg(any(windows, test))]
fn unpack(zip: &[u8], staging: &Path) -> Result<Vec<PathBuf>> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip)).context("the update is not a valid zip file")?;
    let mut files = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let Some(rel) = portable_entry(&entry.name()?) else { continue };
        let to = staging.join(&rel);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).with_context(|| format!("could not write in {}", parent.display()))?;
        }
        let mut file = std::fs::File::create(&to).with_context(|| format!("could not write {}", to.display()))?;
        std::io::copy(&mut entry, &mut file).context("the update is damaged")?;
        files.push(rel);
    }
    if !files.iter().any(|f| f == Path::new("SwiftDL.exe")) {
        bail!("the update has no SwiftDL.exe in it");
    }
    Ok(files)
}

#[cfg(any(windows, test))]
fn install(staging: &Path, files: &[PathBuf], exe: &Path) -> Result<()> {
    let dir = exe.parent().context("this program has no folder")?;
    let program = Path::new("SwiftDL.exe");
    for rel in files.iter().filter(|f| f.as_path() != program) {
        let to = dir.join(rel);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::rename(staging.join(rel), &to).with_context(|| format!("could not replace {}", to.display()))?;
    }
    // Windows won't overwrite a running program, but it will rename it.
    let old = free_old_name(exe);
    std::fs::rename(exe, &old).with_context(|| format!("could not replace {}", exe.display()))?;
    if let Err(e) = std::fs::rename(staging.join(program), exe) {
        let _ = std::fs::rename(&old, exe);
        return Err(e).with_context(|| format!("could not replace {}", exe.display()));
    }
    Ok(())
}

/// A name to move the running program to. An earlier one can still be in use
/// (the browser's helper runs the same file), so it may not be removable.
#[cfg(any(windows, test))]
fn free_old_name(exe: &Path) -> PathBuf {
    let name = exe.file_name().unwrap_or_default().to_string_lossy();
    let mut n = 0;
    loop {
        let old = exe.with_file_name(if n == 0 { format!("{name}.old") } else { format!("{name}.{n}.old") });
        let _ = std::fs::remove_file(&old);
        if !old.exists() {
            return old;
        }
        n += 1;
    }
}

/// Removes the programs earlier updates moved aside, as far as they are free.
#[cfg(any(windows, test))]
pub fn remove_old_programs(exe: &Path) {
    let (Some(dir), Some(name)) = (exe.parent(), exe.file_name()) else { return };
    let prefix = format!("{}.", name.to_string_lossy());
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let file = entry.file_name().to_string_lossy().into_owned();
        if file.starts_with(&prefix) && file.ends_with(".old") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{apply_portable, key, pick_portable, pick_windows, portable_entry, remove_old_programs, Asset};
    use std::io::Write;

    fn zip_of(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, body) in entries {
            w.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(body.as_bytes()).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    fn portable_copy(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("swiftdl-update-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::write(dir.join("SwiftDL.exe"), "old").unwrap();
        std::fs::write(dir.join("portable"), "").unwrap();
        std::fs::write(dir.join("data/settings.json"), "mine").unwrap();
        dir
    }

    fn read(path: std::path::PathBuf) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn a_portable_copy_is_updated_where_it_is() {
        // The release zip has a SwiftDL folder around the files; a local one doesn't.
        for (case, top) in [("wrapped", "SwiftDL/"), ("flat", "")] {
            let dir = portable_copy(case);
            let exe = dir.join("SwiftDL.exe");
            let entries = [
                (format!("{top}SwiftDL.exe"), "new"),
                (format!("{top}portable"), ""),
                (format!("{top}extension/manifest.json"), "ext"),
                (format!("{top}data/settings.json"), "theirs"),
            ];
            let entries: Vec<(&str, &str)> = entries.iter().map(|(n, b)| (n.as_str(), *b)).collect();
            apply_portable(&zip_of(&entries), &exe).unwrap();
            assert_eq!(read(exe.clone()), "new");
            assert_eq!(read(dir.join("extension/manifest.json")), "ext");
            assert_eq!(read(dir.join("data/settings.json")), "mine");
            assert_eq!(read(dir.join("SwiftDL.exe.old")), "old");
            assert!(!dir.join("update-tmp").exists());
            remove_old_programs(&exe);
            assert!(!dir.join("SwiftDL.exe.old").exists());
            assert!(exe.exists());
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_bad_update_changes_nothing() {
        let dir = portable_copy("bad");
        let exe = dir.join("SwiftDL.exe");
        assert!(apply_portable(b"not a zip", &exe).is_err());
        assert!(apply_portable(&zip_of(&[("extension/manifest.json", "ext")]), &exe).is_err());
        assert_eq!(read(exe), "old");
        assert!(!dir.join("extension").exists());
        assert!(!dir.join("update-tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_update_writes_only_the_apps_own_files() {
        for name in ["data/x", "../SwiftDL.exe", "extension/../../x", "extension/C:/x", "/SwiftDL.exe", "other.exe", "extension"] {
            assert_eq!(portable_entry(name), None, "{name}");
        }
        assert!(portable_entry("SwiftDL\\extension\\a.js").is_some());
    }

    #[test]
    fn a_portable_copy_never_gets_an_installer() {
        let list: Vec<Asset> = ["SwiftDL_1_x64-setup.exe", "SwiftDL_v1_windows-arm64-portable.zip", "SwiftDL_v1_windows-x64-portable.zip"]
            .iter()
            .map(|n| Asset { name: n.to_string(), browser_download_url: n.to_string() })
            .collect();
        assert_eq!(pick_portable(&list, "windows", "x64").as_deref(), Some("SwiftDL_v1_windows-x64-portable.zip"));
        assert_eq!(pick_portable(&list, "windows", "arm64").as_deref(), Some("SwiftDL_v1_windows-arm64-portable.zip"));
        assert_eq!(pick_portable(&list, "linux", "x64"), None);
    }

    #[test]
    fn each_pc_gets_its_own_windows_installer() {
        let names = |list: &[&str]| list.iter().map(|n| Asset { name: n.to_string(), browser_download_url: format!("https://x/{n}") }).collect::<Vec<_>>();
        let both = names(&["SwiftDL_1_arm64-setup.exe", "SwiftDL_1_x64-setup.exe"]);
        assert_eq!(pick_windows(&both, false).as_deref(), Some("https://x/SwiftDL_1_x64-setup.exe"));
        assert_eq!(pick_windows(&both, true).as_deref(), Some("https://x/SwiftDL_1_arm64-setup.exe"));
        let renamed = names(&["SwiftDL_1_arm64_installer.exe", "SwiftDL_1_x64-setup.exe"]);
        assert_eq!(pick_windows(&renamed, false).as_deref(), Some("https://x/SwiftDL_1_x64-setup.exe"));
        assert_eq!(pick_windows(&renamed, true).as_deref(), Some("https://x/SwiftDL_1_arm64_installer.exe"));
        assert_eq!(pick_windows(&names(&["SwiftDL_1_arm64_installer.exe"]), false), None);
    }

    #[test]
    fn orders_versions() {
        assert!(key("v0.3.1-dev2") < key("v0.3.1-dev10"));
        assert!(key("v0.3.1-dev10") < key("v0.3.1"));
        assert!(key("v0.3.1") < key("v0.3.2-dev1"));
        assert!(key("v0.3.9") < key("v0.10.0"));
        assert_eq!(key("nonsense"), None);
    }
}
