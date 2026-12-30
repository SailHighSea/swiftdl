//! The resume file (`<name>.swiftdl`) that sits next to the `.part` file.
//! It records which byte ranges are still missing, so a crash, Ctrl+C or
//! dropped network never costs more than the last second of progress.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedState {
    pub url: String,
    pub size: u64,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    /// Remaining `[pos, end)` ranges. Everything outside them is on disk.
    pub segments: Vec<(u64, u64)>,
    /// The address was changed by hand or by a new click: the bytes on disk
    /// are compared with what it serves before any of it is added to them.
    #[serde(default)]
    pub moved: bool,
}

impl SavedState {
    pub fn load(path: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(path).ok()?;
        serde_json::from_str(&text).ok()
    }

    /// Writes to a temp file first, then renames, so the state file is never
    /// left half-written.
    pub fn save(&self, path: &Path) -> Result<()> {
        let tmp = path.with_extension("swiftdl.tmp");
        std::fs::write(&tmp, serde_json::to_vec(self)?)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Reject a changed or missing validator when the original response had one.
    /// Servers that never supplied validators can still resume the same URL.
    pub fn matches(&self, url: &str, size: u64, etag: &Option<String>, last_modified: &Option<String>) -> bool {
        self.url == url
            && self.size == size
            && self.etag.as_ref().is_none_or(|old| etag.as_ref() == Some(old))
            && self.last_modified.as_ref().is_none_or(|old| last_modified.as_ref() == Some(old))
            && self.valid_ranges()
    }

    /// The saved ranges make sense for a file of this size.
    pub fn fits(&self, size: u64) -> bool {
        self.size == size && self.valid_ranges()
    }

    fn valid_ranges(&self) -> bool {
        let mut ranges = self.segments.clone();
        ranges.sort_unstable();
        ranges.iter().all(|&(start, end)| start < end && end <= self.size)
            && ranges.windows(2).all(|pair| pair[0].1 <= pair[1].0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved() -> SavedState {
        SavedState { url: "https://example.test/file".into(), size: 100, etag: Some("v1".into()), last_modified: None, segments: vec![(10, 40), (60, 100)], moved: false }
    }

    #[test]
    fn refuses_missing_or_changed_validators() {
        let state = saved();
        assert!(state.matches(&state.url, 100, &Some("v1".into()), &None));
        assert!(!state.matches(&state.url, 100, &None, &None));
        assert!(!state.matches(&state.url, 100, &Some("v2".into()), &None));
    }

    #[test]
    fn rejects_invalid_and_overlapping_ranges() {
        let mut state = saved();
        state.segments = vec![(10, 50), (40, 100)];
        assert!(!state.matches(&state.url, 100, &state.etag, &None));
        state.segments = vec![(10, 101)];
        assert!(!state.matches(&state.url, 100, &state.etag, &None));
    }
}
