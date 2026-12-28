use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// A file type's category: which extensions belong to it and where "Sort by
/// file type" saves it. The names are fixed (the sidebar and icons use them);
/// the folder and extensions are the user's (#30).
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(rename_all = "camelCase", default)]
#[derive(Default)]
pub struct Category {
    pub name: String,
    /// A folder name inside the download folder ("Videos"), or a full path
    /// anywhere ("D:\Media\Video"). Empty saves into the download folder.
    pub folder: String,
    /// Lowercase, without the dot.
    pub extensions: Vec<String>,
}


/// The classic themes; see `app/ui/src/themes.css`.
const CLASSIC: [&str; 6] = ["flat98", "win98", "system7", "platinum", "cde", "gnome2"];

const BUILT_IN: [(&str, &str); 6] = [
    ("Video", "mp4 mkv avi mov webm flv wmv m4v mpg mpeg 3gp ts"),
    ("Music", "mp3 wav flac aac ogg m4a opus wma"),
    ("Programs", "exe msi dmg pkg deb rpm apk appimage msix bat jar"),
    ("Compressed", "zip rar 7z tar gz tgz xz bz2 zst iso img"),
    ("Documents", "pdf doc docx xls xlsx ppt pptx odt txt rtf epub csv md"),
    ("Images", "jpg jpeg png gif webp svg bmp heic avif"),
];

pub fn default_categories() -> Vec<Category> {
    BUILT_IN
        .iter()
        .map(|(name, exts)| Category { name: name.to_string(), folder: name.to_string(), extensions: exts.split(' ').map(String::from).collect() })
        .collect()
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Empty means "the system Downloads folder", filled in at startup.
    pub download_dir: PathBuf,
    /// Connections per download.
    pub connections: usize,
    /// Downloads running at the same time; the rest wait in the queue.
    pub max_concurrent: usize,
    /// Named queues and their maximum simultaneous downloads.
    pub queues: std::collections::BTreeMap<String, usize>,
    /// Global limit across all downloads, KiB/s. 0 = unlimited.
    pub speed_limit_kib: u64,
    /// Save into Downloads\Video, Downloads\Music... by file type.
    pub sort_into_categories: bool,
    /// The categories' folders and extensions, editable in Settings.
    pub categories: Vec<Category>,
    /// Show the Add dialog for downloads caught from the browser.
    pub ask_before_download: bool,
    pub notify_on_complete: bool,
    /// Ask installed browsers to offer the extension (they prompt once).
    pub offer_extension: bool,
    /// The user closed the "connect your browser" card.
    pub onboarding_dismissed: bool,
    /// The first-run welcome screen has been shown.
    pub welcome_done: bool,
    /// Open a small progress window for each download as it starts.
    pub show_progress_window: bool,
    /// Closing the main window keeps SwiftDL running in the tray.
    pub close_to_tray: bool,
    /// The theme: "terminal" (the default), "default", "panel" or a classic theme's name.
    /// Empty only in settings saved before it existed (see `tidy_theme`).
    #[serde(default)]
    pub look: String,
    /// The mode: "system" (the default), "light" or "dark".
    pub theme: String,
    /// The Windows backdrop: "acrylic", "mica", "micaalt" or "solid".
    pub material: String,
    /// After a torrent finishes: "stop", a share ratio such as "1" or "2",
    /// or "forever".
    pub seed_until: String,
    /// Start SwiftDL (hidden in the tray) when the user signs in.
    pub start_with_system: bool,
    /// Look for a newer SwiftDL on GitHub at startup and every few hours.
    pub auto_update_check: bool,
    /// Also offer dev builds (GitHub pre-releases).
    pub include_dev_builds: bool,
    /// Write ordinary events to the log file, not just errors and crashes.
    pub debug_log: bool,
    /// Once all downloads are done: "nothing", "close", "sleep" or "shutdown".
    /// Used once, then back to "nothing".
    pub when_done: String,
    /// Hold the queue until this time (ms since epoch). 0 = no schedule.
    pub start_at: u64,
    /// Optional local daily window for starting queued downloads (HH:MM).
    pub daily_start: String,
    pub daily_end: String,
    /// Proxy for downloads, e.g. "http://127.0.0.1:8080". Empty follows the
    /// system's. Downloads use a change after SwiftDL restarts.
    pub proxy: String,
    /// Send downloads out from this local address only (a VPN adapter's, say).
    pub bind_address: String,
    /// When switching to SwiftDL, offer to download a link on the clipboard.
    pub watch_clipboard: bool,
    /// Unpack finished .zip, .tar.gz and .7z files into a folder beside them.
    pub extract_archives: bool,
    /// Open magnet links and .torrent files with SwiftDL.
    pub torrent_links: bool,
    /// File types the browser keeps for itself: lowercase, without the dot.
    pub ignored_types: Vec<String>,
    /// Interface size in percent (90-150).
    pub ui_scale: u32,
    /// What a video link does: "ask" (the New download window), or start at once
    /// in "high" (best up to 1080p), "best" or "audio" (sound only).
    pub video_default: String,
    /// Subtitle languages to embed in videos, like "en" or "en, hi". Empty = none.
    pub video_subtitles: String,
    /// SponsorBlock for YouTube: "off", "mark" (chapters) or "remove" (cut out).
    pub video_sponsorblock: String,
    /// Embed the thumbnail as cover art, the title, channel and chapters.
    pub video_embed_info: bool,
    /// A local, aria2-compatible API for tools like AriaNg. Needs a restart.
    pub api_enabled: bool,
    pub api_port: u16,
    /// Every API call must carry this secret. The API stays off while it is empty.
    pub api_secret: String,
    /// Also let other devices on the local network reach the API and the web
    /// remote (a phone). Only used with a secret of 12 or more characters.
    pub api_lan: bool,
    /// Which debrid service the token is for: "realdebrid", "alldebrid" or "premiumize".
    pub debrid_provider: String,
    /// The service's API token. Empty = not used.
    pub debrid_token: String,
    /// Hours between automatic update checks (1, 6, 12 or 24).
    pub update_interval_hours: u32,
    /// Version the user skipped. Empty = nothing skipped.
    pub skipped_update_version: String,
    /// Speed limits (KB/s) remembered for sites, set from a download window.
    pub site_limits: std::collections::BTreeMap<String, u64>,
    /// How the list is ordered: "date", "name" or "size".
    pub list_sort_by: String,
    /// Height of a row in the list: "compact", "normal" or "comfortable".
    pub row_height: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            download_dir: PathBuf::new(),
            connections: 8,
            max_concurrent: 3,
            queues: std::collections::BTreeMap::new(),
            speed_limit_kib: 0,
            sort_into_categories: true,
            categories: default_categories(),
            ask_before_download: true,
            notify_on_complete: true,
            offer_extension: true,
            onboarding_dismissed: false,
            welcome_done: false,
            show_progress_window: true,
            close_to_tray: true,
            look: "terminal".into(),
            theme: "system".into(),
            material: "acrylic".into(),
            seed_until: "stop".into(),
            start_with_system: false,
            auto_update_check: true,
            include_dev_builds: false,
            debug_log: false,
            when_done: "nothing".into(),
            start_at: 0,
            daily_start: String::new(),
            daily_end: String::new(),
            proxy: String::new(),
            bind_address: String::new(),
            watch_clipboard: false,
            extract_archives: false,
            torrent_links: true,
            ignored_types: vec![],
            ui_scale: 100,
            video_default: "ask".into(),
            video_subtitles: String::new(),
            video_sponsorblock: "off".into(),
            video_embed_info: true,
            api_enabled: false,
            api_port: 6800,
            api_secret: String::new(),
            api_lan: false,
            debrid_provider: "realdebrid".into(),
            debrid_token: String::new(),
            update_interval_hours: 12,
            skipped_update_version: String::new(),
            site_limits: Default::default(),
            list_sort_by: "date".into(),
            row_height: "normal".into(),
        }
    }
}

impl Settings {
    /// Sleeping or shutting down is only for the downloads of this session: a
    /// choice left from days ago must not turn the computer off (#66).
    pub fn forget_power_action(&mut self) {
        if crate::power::Action::from_setting(&self.when_done).is_some() {
            self.when_done = "nothing".into();
        }
    }

    /// What to add to finished videos.
    pub fn video_extras(&self) -> crate::media::Extras {
        crate::media::Extras { subtitles: self.video_subtitles.clone(), sponsorblock: self.video_sponsorblock.clone(), embed_info: self.video_embed_info }
    }

    /// The category of a file name, by its extension ("Other" if none fits).
    pub fn category_of(&self, filename: &str) -> String {
        let ext = Path::new(filename).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        self.categories
            .iter()
            .find(|c| !ext.is_empty() && c.extensions.contains(&ext))
            .map(|c| c.name.clone())
            .unwrap_or_else(|| "Other".into())
    }

    /// Where a file of this category goes by default.
    pub fn category_dir(&self, category: &str) -> PathBuf {
        let folder = self.categories.iter().find(|c| c.name == category).map(|c| c.folder.trim()).unwrap_or("");
        if !self.sort_into_categories || folder.is_empty() {
            self.download_dir.clone()
        } else if Path::new(folder).is_absolute() {
            PathBuf::from(folder)
        } else {
            self.download_dir.join(folder)
        }
    }

    /// Why SwiftDL leaves this browser download alone, if its file type is
    /// ignored. A link the user sent to SwiftDL by hand ("explicit") is taken.
    pub fn ignored(&self, download: &serde_json::Value) -> Option<String> {
        if download["explicit"].as_bool() == Some(true) {
            return None;
        }
        let name = match download["filename"].as_str() {
            Some(n) if !n.is_empty() => n,
            _ => download["url"].as_str().unwrap_or("").split(['?', '#']).next().unwrap_or(""),
        };
        self.ignores(name)
    }

    pub fn ignores(&self, name: &str) -> Option<String> {
        let name = name.to_lowercase();
        let ext = self.ignored_types.iter().find(|e| name.strip_suffix(e.as_str()).is_some_and(|rest| rest.ends_with('.')))?;
        Some(format!(".{ext} files are ignored in SwiftDL's settings. The browser keeps this download."))
    }

    /// Puts right anything out of range, whether it was loaded or just saved.
    pub fn tidy(&mut self) {
        self.tidy_categories();
        self.tidy_ignored_types();
        self.tidy_update_interval();
        self.tidy_list_sort_by();
        self.tidy_row_height();
        self.tidy_theme();
    }

    /// One value used to hold both the theme and the mode; splits it, and puts
    /// right anything unknown.
    pub fn tidy_theme(&mut self) {
        if self.look.is_empty() {
            let (look, mode) = match self.theme.as_str() {
                "light" => ("default", "light"),
                "dark" => ("default", "dark"),
                "terminal-light" => ("terminal", "light"),
                "terminal-dark" => ("terminal", "dark"),
                other if CLASSIC.contains(&other) => (other, "system"),
                _ => ("terminal", "system"),
            };
            (self.look, self.theme) = (look.to_string(), mode.to_string());
        }
        if !matches!(self.look.as_str(), "terminal" | "default" | "panel") && !CLASSIC.contains(&self.look.as_str()) {
            self.look = "terminal".into();
        }
        if !matches!(self.theme.as_str(), "system" | "light" | "dark") {
            self.theme = "system".into();
        }
        if !matches!(self.material.as_str(), "acrylic" | "mica" | "micaalt" | "solid") {
            self.material = "acrylic".into();
        }
    }

    pub fn tidy_ignored_types(&mut self) {
        let mut seen = std::collections::HashSet::new();
        self.ignored_types = std::mem::take(&mut self.ignored_types)
            .iter()
            .flat_map(|e| e.split([',', ' ', ';']))
            .map(|e| e.trim().trim_start_matches('*').trim_start_matches('.').to_lowercase())
            .filter(|e| !e.is_empty() && seen.insert(e.clone()))
            .collect();
    }

    pub fn tidy_update_interval(&mut self) {
        if !matches!(self.update_interval_hours, 1 | 6 | 12 | 24) {
            self.update_interval_hours = 12;
        }
    }

    pub fn tidy_row_height(&mut self) {
        if !matches!(self.row_height.as_str(), "compact" | "normal" | "comfortable") {
            self.row_height = "normal".into();
        }
    }

    pub fn tidy_list_sort_by(&mut self) {
        if !matches!(self.list_sort_by.as_str(), "date" | "name" | "size") {
            self.list_sort_by = "date".into();
        }
    }

    /// Cleans up the categories as saved: every built-in one is there once,
    /// in the usual order, extensions are lowercase without dots, and an
    /// extension belongs to one category only (the first that lists it).
    pub fn tidy_categories(&mut self) {
        let mut seen = std::collections::HashSet::new();
        let saved = std::mem::take(&mut self.categories);
        self.categories = default_categories()
            .into_iter()
            .map(|d| {
                let mut c = saved.iter().find(|c| c.name == d.name).cloned().unwrap_or(d);
                c.folder = c.folder.trim().trim_end_matches(['/', '\\']).to_string();
                if c.folder.is_empty() && !saved.iter().any(|s| s.name == c.name) {
                    c.folder = c.name.clone();
                }
                c.extensions = c
                    .extensions
                    .iter()
                    .flat_map(|e| e.split([',', ' ', ';']))
                    .map(|e| e.trim().trim_start_matches("*.").trim_start_matches('.').to_lowercase())
                    .filter(|e| !e.is_empty() && seen.insert(e.clone()))
                    .collect();
                c
            })
            .collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(cats: Vec<Category>) -> Settings {
        let mut s = Settings { download_dir: PathBuf::from("/home/me/Downloads"), categories: cats, ..Default::default() };
        s.tidy_categories();
        s
    }

    #[test]
    fn sorts_by_the_users_folders_and_extensions() {
        let mut cats = default_categories();
        cats[0].folder = "Videos".into(); // Video
        cats[0].extensions.push(".MKA".into());
        cats[1].folder = "/mnt/music/".into(); // Music
        cats[4].folder = String::new(); // Documents: into the download folder
        let s = with(cats);
        assert_eq!(s.category_of("Film.MKV"), "Video");
        assert_eq!(s.category_of("track.mka"), "Video");
        assert_eq!(s.category_of("noext"), "Other");
        assert_eq!(s.category_dir("Video"), PathBuf::from("/home/me/Downloads/Videos"));
        #[cfg(unix)]
        assert_eq!(s.category_dir("Music"), PathBuf::from("/mnt/music"));
        assert_eq!(s.category_dir("Documents"), PathBuf::from("/home/me/Downloads"));
        assert_eq!(s.category_dir("Other"), PathBuf::from("/home/me/Downloads"));
    }

    #[test]
    fn an_extension_belongs_to_one_category_and_missing_ones_come_back() {
        let mut cats = default_categories();
        cats.retain(|c| c.name != "Images");
        cats[1].extensions.push("mp4".into()); // Music also claims mp4
        let s = with(cats);
        assert_eq!(s.categories.len(), 6);
        assert_eq!(s.category_of("a.mp4"), "Video");
        assert!(!s.categories[1].extensions.contains(&"mp4".to_string()));
        assert_eq!(s.category_dir("Images"), PathBuf::from("/home/me/Downloads/Images"));
    }

    #[test]
    fn ignored_file_types_stay_in_the_browser() {
        use serde_json::json;
        let mut s = Settings { ignored_types: vec!["*.PDF, .tar.gz".into(), "pdf".into(), " ".into()], ..Default::default() };
        s.tidy_ignored_types();
        assert_eq!(s.ignored_types, ["pdf", "tar.gz"]);
        assert!(s.ignored(&json!({ "url": "https://a.example/get?id=1", "filename": "Report.Pdf" })).is_some());
        assert!(s.ignored(&json!({ "url": "https://a.example/x.tar.gz?t=1", "filename": "" })).is_some());
        assert!(s.ignored(&json!({ "url": "https://a.example/x.gz" })).is_none());
        assert!(s.ignored(&json!({ "url": "https://a.example/pdf" })).is_none());
        assert!(s.ignored(&json!({ "url": "https://a.example/a.pdf", "explicit": true })).is_none());
        assert!(s.ignored(&json!({ "url": 5, "filename": null })).is_none());
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(old.torrent_links && old.ignored_types.is_empty());
    }

    #[test]
    fn older_settings_get_the_default_categories() {
        let s: Settings = serde_json::from_str(r#"{"sortIntoCategories":true}"#).unwrap();
        assert_eq!(s.categories, default_categories());
        assert!(s.queues.is_empty());
        assert_eq!(s.daily_start, "");
        assert_eq!(s.daily_end, "");
        assert!(s.auto_update_check);
        assert_eq!(s.update_interval_hours, 12);
        assert_eq!(s.skipped_update_version, "");
        assert_eq!(s.list_sort_by, "date");
    }

    #[test]
    fn update_settings_round_trip_in_camel_case() {
        let s = Settings {
            auto_update_check: false,
            update_interval_hours: 6,
            skipped_update_version: "0.6.6".into(),
            ..Default::default()
        };
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains(r#""autoUpdateCheck""#));
        assert!(json.contains(r#""updateIntervalHours""#));
        assert!(json.contains(r#""skippedUpdateVersion""#));
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert!(!back.auto_update_check);
        assert_eq!(back.update_interval_hours, 6);
        assert_eq!(back.skipped_update_version, "0.6.6");
    }

    #[test]
    fn invalid_update_intervals_become_twelve_hours() {
        for hours in [0, 5, 7, 999] {
            let mut s = Settings {
                update_interval_hours: hours,
                ..Default::default()
            };
            s.tidy_update_interval();
            assert_eq!(s.update_interval_hours, 12);
        }
        for hours in [1, 6, 12, 24] {
            let mut s = Settings {
                update_interval_hours: hours,
                ..Default::default()
            };
            s.tidy_update_interval();
            assert_eq!(s.update_interval_hours, hours);
        }
    }

    #[test]
    fn list_sort_by_defaults_and_round_trips() {
        let s: Settings = serde_json::from_str(r#"{}"#).unwrap();
        assert_eq!(s.list_sort_by, "date");
        let s2 = Settings { list_sort_by: "name".into(), ..Default::default() };
        let json = serde_json::to_string(&s2).unwrap();
        assert!(json.contains(r#""listSortBy""#));
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.list_sort_by, "name");
    }

    #[test]
    fn row_height_defaults_round_trips_and_rejects_unknown_values() {
        let s: Settings = serde_json::from_str(r#"{}"#).unwrap();
        assert_eq!(s.row_height, "normal");
        let json = serde_json::to_string(&Settings { row_height: "compact".into(), ..Default::default() }).unwrap();
        assert!(json.contains(r#""rowHeight":"compact""#));
        for (value, kept) in [("compact", "compact"), ("comfortable", "comfortable"), ("", "normal"), ("tiny", "normal")] {
            let mut s = Settings { row_height: value.into(), ..Default::default() };
            s.tidy_row_height();
            assert_eq!(s.row_height, kept);
        }
    }

    #[test]
    fn old_theme_choices_become_theme_and_mode() {
        for (old, look, mode) in [
            ("system", "terminal", "system"),
            ("terminal", "terminal", "system"),
            ("terminal-light", "terminal", "light"),
            ("terminal-dark", "terminal", "dark"),
            ("light", "default", "light"),
            ("dark", "default", "dark"),
            ("win98", "win98", "system"),
            ("unknown", "terminal", "system"),
        ] {
            let mut s: Settings = serde_json::from_str(&format!(r#"{{"theme":"{old}"}}"#)).unwrap();
            s.tidy();
            assert_eq!((s.look.as_str(), s.theme.as_str(), s.material.as_str()), (look, mode, "acrylic"), "{old}");
        }
    }

    #[test]
    fn a_chosen_theme_mode_and_material_are_kept() {
        let mut s = Settings { look: "terminal".into(), theme: "light".into(), material: "mica".into(), ..Settings::default() };
        s.tidy();
        assert_eq!((s.look.as_str(), s.theme.as_str(), s.material.as_str()), ("terminal", "light", "mica"));
        s.look = "panel".into();
        s.tidy();
        assert_eq!(s.look, "panel");
        (s.look, s.theme, s.material) = ("x".into(), "x".into(), "x".into());
        s.tidy();
        assert_eq!((s.look.as_str(), s.theme.as_str(), s.material.as_str()), ("terminal", "system", "acrylic"));
    }

    #[test]
    fn invalid_list_sort_by_becomes_date() {
        for bad in ["", "foo", "DATE", "Name"] {
            let mut s = Settings { list_sort_by: bad.into(), ..Default::default() };
            s.tidy_list_sort_by();
            assert_eq!(s.list_sort_by, "date");
        }
        for good in ["date", "name", "size"] {
            let mut s = Settings { list_sort_by: good.into(), ..Default::default() };
            s.tidy_list_sort_by();
            assert_eq!(s.list_sort_by, good);
        }
    }

    #[test]
    fn a_restart_forgets_sleep_and_shutdown() {
        for (saved, after) in [("shutdown", "nothing"), ("sleep", "nothing"), ("close", "close"), ("nothing", "nothing")] {
            let mut s = Settings { when_done: saved.into(), ..Default::default() };
            s.forget_power_action();
            assert_eq!(s.when_done, after);
        }
    }
}
