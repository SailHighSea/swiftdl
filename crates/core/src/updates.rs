//! Automatic update checks. They run here, not in the page, so they keep
//! going while the main window is closed to the tray. What they find waits
//! for the page to ask.

use crate::manager::DownloadManager;
use crate::media::ToolUpdate;
use crate::updater::UpdateInfo;
use serde::Serialize;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    /// Whether SwiftDL itself has been looked up yet.
    checked: bool,
    app: Option<UpdateInfo>,
    /// The channel `app` was found on.
    include_dev: bool,
    tools: Vec<ToolUpdate>,
}

impl Found {
    /// The newer release's tag, when there is one.
    pub fn app(&self) -> Option<&crate::updater::UpdateInfo> {
        self.app.as_ref()
    }
}

static FOUND: Mutex<Found> = Mutex::new(Found { checked: false, app: None, include_dev: false, tools: Vec::new() });

pub fn found() -> Found {
    FOUND.lock().unwrap().clone()
}

/// Remembers a check's result, the user's own checks included.
pub fn store_app(app: Option<UpdateInfo>, include_dev: bool) {
    let mut f = FOUND.lock().unwrap();
    (f.checked, f.app, f.include_dev) = (true, app, include_dev);
}

pub fn store_tools(tools: Vec<ToolUpdate>) {
    FOUND.lock().unwrap().tools = tools;
}

/// `last` is when the previous automatic check ran (ms) and on which channel.
fn due(last: Option<(u64, bool)>, now: u64, hours: u32, include_dev: bool) -> bool {
    let hours = if matches!(hours, 1 | 6 | 12 | 24) { hours } else { 12 };
    last.is_none_or(|(at, dev)| dev != include_dev || now.saturating_sub(at) >= u64::from(hours) * 3_600_000)
}

pub fn start(mgr: &Arc<DownloadManager>) {
    let mgr = mgr.clone();
    crate::rt::spawn(async move {
        let mut last = None;
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let s = mgr.settings();
            if !s.auto_update_check {
                // Turning checks back on looks at once.
                last = None;
                continue;
            }
            // Wall clock time, so hours asleep count too.
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
            let dev = s.include_dev_builds;
            if !due(last, now, s.update_interval_hours, dev) {
                continue;
            }
            last = Some((now, dev));
            let app = crate::updater::check(mgr.client(), dev).await;
            let tools = crate::media::check_tools_update(mgr.client()).await;
            // Turned off while looking: drop it.
            if !mgr.settings().auto_update_check {
                continue;
            }
            match app {
                Ok(app) => store_app(app, dev),
                Err(e) => crate::applog::info(format!("update check failed: {e:#}")),
            }
            match tools {
                Ok(tools) => store_tools(tools),
                Err(e) => crate::applog::info(format!("tools update check failed: {e:#}")),
            }
            mgr.host().updates_found(found());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_at_start_then_on_the_interval() {
        const HOUR: u64 = 3_600_000;
        assert!(due(None, 0, 12, false));
        assert!(!due(Some((HOUR, false)), 12 * HOUR, 12, false));
        assert!(due(Some((HOUR, false)), 13 * HOUR, 12, false));
        assert!(due(Some((HOUR, false)), 2 * HOUR, 1, false));
        assert!(due(Some((HOUR, false)), 2 * HOUR, 12, true), "switching channel looks again");
        assert!(!due(Some((HOUR, false)), 2 * HOUR, 0, false), "an odd interval counts as 12 h");
        assert!(!due(Some((5 * HOUR, false)), HOUR, 1, false), "clock set back");
    }
}
