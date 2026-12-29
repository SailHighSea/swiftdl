//! A newer version: the bar above the list offers it, and "Install and
//! restart" replaces this copy, as the WebView2 app did.

use crate::app::{self, App};
use crate::platform;
use swiftdl_core::updater::{self, Progress, UpdateInfo};

/// What the person agreed to, and what this copy does about it.
#[derive(Debug, PartialEq)]
enum Step {
    /// A newer one came out meanwhile: offer that instead.
    Changed,
    /// This copy can't replace itself: the download or release page opens.
    OpenPage,
    Portable,
    Installer,
}

fn step(found: &str, wanted: &str, can_install: bool, installed: bool) -> Step {
    if found != wanted {
        Step::Changed
    } else if !can_install {
        Step::OpenPage
    } else if installed {
        Step::Installer
    } else {
        Step::Portable
    }
}

fn button(can_install: bool) -> &'static str {
    if can_install { "Install and restart" } else { "Get it" }
}

fn status(progress: &Progress) -> String {
    match (progress.phase, progress.total) {
        ("downloading", Some(total)) if total > 0 => format!("Downloading the update… {}%", (progress.downloaded * 100 / total).min(100)),
        ("downloading", _) => "Downloading the update…".into(),
        ("verifying", _) => "Checking the download…".into(),
        _ => "Installing. SwiftDL will restart.".into(),
    }
}

/// Puts a release in the bar. Left alone while one is being installed.
pub fn offer(a: &mut App, tag: &str, can_install: bool) {
    if updater::installing() {
        return;
    }
    a.found_update = tag.to_string();
    a.main.set_banner(format!("SwiftDL {tag} is available").into());
    a.main.set_banner_about(format!("You have {}", updater::current_tag()).into());
    a.main.set_banner_action(button(can_install).into());
    a.main.set_banner_busy(false);
}

/// What an automatic check offers: nothing for a version already skipped.
fn worth_saying<'a>(found: Option<&'a UpdateInfo>, skipped: &str) -> Option<&'a UpdateInfo> {
    found.filter(|u| u.tag != skipped)
}

/// The result of an automatic check: the bar shows it, or goes away.
pub fn found_automatically(a: &mut App, found: Option<&UpdateInfo>) {
    if updater::installing() {
        return;
    }
    match worth_saying(found, &a.mgr.settings().skipped_update_version) {
        Some(update) => offer(a, &update.tag, update.can_install),
        None => a.main.set_banner("".into()),
    }
}

fn say(text: String) {
    let _ = slint::invoke_from_event_loop(move || {
        app::with(|a| a.main.set_banner_about(text.into()));
    });
}

/// The bar's button: checks again, downloads and verifies, then hands over.
pub fn install(a: &mut App) {
    // One install at a time, whatever is clicked.
    let Some(slot) = updater::begin_install() else { return };
    let (mgr, wanted) = (a.mgr.clone(), a.found_update.clone());
    let installed = crate::places::current().installed;
    a.main.set_banner_busy(true);
    a.main.set_banner_about("Checking…".into());
    let include_dev = mgr.settings().include_dev_builds;
    let work = async move {
        let update = updater::check(mgr.client(), include_dev).await?.ok_or_else(|| anyhow::anyhow!("already up to date"))?;
        let next = step(&update.tag, &wanted, update.can_install, installed);
        let file = match next {
            Step::Portable | Step::Installer => Some(updater::download(mgr.client(), &update, |p| say(status(&p))).await?),
            _ => None,
        };
        if file.is_some() {
            mgr.save();
            say(status(&Progress::starting(update.size)));
        }
        anyhow::Ok((update, next, file))
    };
    app::later(work, move |result| {
        let done = app::with(|a| match result {
            Ok((update, next, file)) => finish(a, &update, next, file),
            Err(e) => Err(e),
        });
        // Freed only now, so nothing overwrites the bar while installing.
        drop(slot);
        if let Some(Err(e)) = done {
            swiftdl_core::applog::error(format!("update install failed: {e:#}"));
            app::with(|a| {
                a.main.set_banner_about(format!("Update failed: {e:#}").into());
                a.main.set_banner_busy(false);
            });
        }
    });
}

fn finish(a: &mut App, update: &UpdateInfo, next: Step, file: Option<std::path::PathBuf>) -> anyhow::Result<()> {
    match (next, file) {
        (Step::Changed, _) => {
            a.found_update = update.tag.clone();
            a.main.set_banner(format!("SwiftDL {} is available", update.tag).into());
            a.main.set_banner_about("A newer one came out meanwhile".into());
            a.main.set_banner_action(button(update.can_install).into());
            a.main.set_banner_busy(false);
        }
        (Step::OpenPage, _) => {
            platform::open_url(update.asset.as_deref().unwrap_or(&update.url))?;
            a.main.set_banner_about(format!("You have {}", updater::current_tag()).into());
            a.main.set_banner_busy(false);
        }
        (Step::Installer, Some(installer)) => {
            updater::run_installer(&installer)?;
            a.quit();
        }
        (Step::Portable, Some(zip)) => {
            let program = updater::update_portable(&zip)?;
            // Let go first, or the new copy hands over to this one and closes.
            platform::release_instance();
            std::process::Command::new(&program).spawn().map_err(|e| anyhow::anyhow!("updated, but could not restart: {e}"))?;
            a.quit();
        }
        _ => anyhow::bail!("the update was not downloaded"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_copy_updates_its_own_way() {
        assert_eq!(step("v2", "v2", true, false), Step::Portable);
        assert_eq!(step("v2", "v2", true, true), Step::Installer);
        assert_eq!(step("v2", "v2", false, true), Step::OpenPage);
        assert_eq!(step("v3", "v2", true, true), Step::Changed);
    }

    #[test]
    fn progress_is_put_into_words() {
        let at = |phase, downloaded, total| status(&Progress { phase, downloaded, total });
        assert_eq!(at("downloading", 50, Some(200)), "Downloading the update… 25%");
        assert_eq!(at("downloading", 500, Some(200)), "Downloading the update… 100%");
        assert_eq!(at("downloading", 5, Some(0)), "Downloading the update…");
        assert_eq!(at("verifying", 1, None), "Checking the download…");
        assert_eq!(at("starting", 1, None), "Installing. SwiftDL will restart.");
    }

    #[test]
    fn a_skipped_version_is_not_offered_again() {
        let release = UpdateInfo::sample("v9.0.0");
        let found = Some(&release);
        assert!(worth_saying(found, "").is_some());
        assert!(worth_saying(found, "v9.0.0").is_none());
        assert!(worth_saying(found, "v8.0.0").is_some());
        assert!(worth_saying(None, "").is_none());
    }
}
