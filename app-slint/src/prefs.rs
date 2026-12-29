//! Settings, shown over the main window.

use crate::app::{self, App};
use crate::{BrowserRow, CategoryRow, MainWindow, Prefs, format, list, platform};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::rc::Rc;
use swiftdl_core::settings::{Category, Settings, default_categories};
use swiftdl_core::{browser, media, updater};


// The stored values behind each list, in the order the window shows them.
const THEMES: [&str; 3] = ["system", "light", "dark"];
const MATERIALS: [&str; 4] = ["acrylic", "mica", "micaalt", "solid"];
const SCALES: [&str; 5] = ["90", "100", "110", "125", "150"];
const ROWS: [&str; 3] = ["compact", "normal", "comfortable"];
const DEBRID: [&str; 3] = ["realdebrid", "alldebrid", "premiumize"];
const VIDEO: [&str; 4] = ["ask", "high", "best", "audio"];
const SPONSOR: [&str; 3] = ["off", "mark", "remove"];
const SEED: [&str; 4] = ["stop", "1", "2", "forever"];
const WHEN_DONE: [&str; 4] = ["nothing", "close", "sleep", "shutdown"];
const INTERVALS: [&str; 4] = ["1", "6", "12", "24"];

fn index(list: &[&str], value: &str) -> i32 {
    list.iter().position(|v| *v == value).unwrap_or(0) as i32
}

/// The value for a list position. A stored value the list doesn't offer is
/// kept unless the person picked something else.
fn pick(list: &[&str], at: i32, old: &str) -> String {
    if !list.contains(&old) && at == 0 {
        return old.into();
    }
    list[(at.max(0) as usize).min(list.len() - 1)].into()
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::from(Rc::new(VecModel::from(items)))
}

fn category_rows(categories: &[Category]) -> ModelRc<CategoryRow> {
    model(categories.iter().map(|c| CategoryRow { name: c.name.as_str().into(), folder: c.folder.as_str().into(), types: c.extensions.join(" ").into() }).collect())
}

fn fill(w: &Prefs, s: &Settings) {
    w.set_look(if s.look.is_empty() { "terminal".into() } else { s.look.as_str().into() });
    w.set_download_dir(s.download_dir.to_string_lossy().as_ref().into());
    w.set_connections(s.connections as i32);
    w.set_max_concurrent(s.max_concurrent as i32);
    w.set_speed_limit(if s.speed_limit_kib == 0 { "".into() } else { s.speed_limit_kib.to_string().into() });
    w.set_limit_index(list::LIMITS.iter().position(|l| *l == s.speed_limit_kib).map_or(-1, |i| i as i32));
    w.set_queues(s.queues.iter().map(|(n, l)| format!("{n} = {l}")).collect::<Vec<_>>().join("\n").into());
    w.set_sort_into_categories(s.sort_into_categories);
    w.set_categories(category_rows(&s.categories));
    w.set_categories_open(false);
    w.set_ask_before(s.ask_before_download);
    w.set_show_progress(s.show_progress_window);
    w.set_close_to_tray(s.close_to_tray);
    w.set_notify(s.notify_on_complete);
    w.set_watch_clipboard(s.watch_clipboard);
    w.set_start_with_system(s.start_with_system);
    w.set_extract(s.extract_archives);
    w.set_theme_index(index(&THEMES, &s.theme));
    w.set_material_index(index(&MATERIALS, &s.material));
    w.set_scale_index(SCALES.iter().position(|v| *v == s.ui_scale.to_string()).map_or(1, |i| i as i32));
    w.set_row_index(if s.row_height == "normal" { 1 } else { index(&ROWS, &s.row_height) });
    w.set_proxy(s.proxy.as_str().into());
    w.set_bind_address(s.bind_address.as_str().into());
    w.set_debrid_index(index(&DEBRID, &s.debrid_provider));
    w.set_debrid_token(s.debrid_token.as_str().into());
    w.set_video_index(index(&VIDEO, &s.video_default));
    w.set_subtitles(s.video_subtitles.as_str().into());
    w.set_sponsor_index(index(&SPONSOR, &s.video_sponsorblock));
    w.set_embed_info(s.video_embed_info);
    w.set_seed_index(index(&SEED, &s.seed_until));
    w.set_torrent_links(s.torrent_links);
    w.set_ignored_types(s.ignored_types.join(", ").into());
    w.set_offer_extension(s.offer_extension);
    w.set_api_enabled(s.api_enabled);
    w.set_api_port(s.api_port.to_string().into());
    w.set_api_secret(s.api_secret.as_str().into());
    w.set_api_lan(s.api_lan);
    w.set_daily_start(s.daily_start.as_str().into());
    w.set_daily_end(s.daily_end.as_str().into());
    w.set_when_done_index(index(&WHEN_DONE, &s.when_done));
    w.set_auto_update(s.auto_update_check);
    w.set_interval_index(INTERVALS.iter().position(|v| *v == s.update_interval_hours.to_string()).map_or(2, |i| i as i32));
    w.set_dev_builds(s.include_dev_builds);
    w.set_debug_log(s.debug_log);
}

/// The window's choices over the settings as they are now, so what it doesn't
/// show (remembered site limits) is kept.
fn collect(w: &Prefs, mut s: Settings) -> Settings {
    if !(s.look.is_empty() && w.get_look() == "terminal") {
        s.look = w.get_look().into();
    }
    s.download_dir = w.get_download_dir().trim().into();
    s.connections = w.get_connections().max(1) as usize;
    s.max_concurrent = w.get_max_concurrent().max(1) as usize;
    let limit = w.get_speed_limit();
    // Something that isn't a number leaves the limit as it was.
    s.speed_limit_kib = if limit.trim().is_empty() { 0 } else { limit.trim().parse().unwrap_or(s.speed_limit_kib) };
    s.queues = format::parse_queues(&w.get_queues());
    s.sort_into_categories = w.get_sort_into_categories();
    for row in w.get_categories().iter() {
        if let Some(c) = s.categories.iter_mut().find(|c| c.name == row.name.as_str()) {
            c.folder = row.folder.trim().to_string();
            c.extensions = format::parse_types(&row.types);
        }
    }
    s.ask_before_download = w.get_ask_before();
    s.show_progress_window = w.get_show_progress();
    s.close_to_tray = w.get_close_to_tray();
    s.notify_on_complete = w.get_notify();
    s.watch_clipboard = w.get_watch_clipboard();
    s.start_with_system = w.get_start_with_system();
    s.extract_archives = w.get_extract();
    s.theme = pick(&THEMES, w.get_theme_index(), &s.theme);
    s.material = pick(&MATERIALS, w.get_material_index(), &s.material);
    if SCALES.contains(&s.ui_scale.to_string().as_str()) || w.get_scale_index() != 1 {
        s.ui_scale = SCALES[(w.get_scale_index().max(0) as usize).min(4)].parse().unwrap_or(100);
    }
    s.row_height = ROWS[(w.get_row_index().max(0) as usize).min(2)].into();
    s.proxy = w.get_proxy().trim().into();
    s.bind_address = w.get_bind_address().trim().into();
    s.debrid_provider = pick(&DEBRID, w.get_debrid_index(), &s.debrid_provider);
    s.debrid_token = w.get_debrid_token().trim().into();
    s.video_default = pick(&VIDEO, w.get_video_index(), &s.video_default);
    s.video_subtitles = w.get_subtitles().trim().into();
    s.video_sponsorblock = pick(&SPONSOR, w.get_sponsor_index(), &s.video_sponsorblock);
    s.video_embed_info = w.get_embed_info();
    s.seed_until = pick(&SEED, w.get_seed_index(), &s.seed_until);
    s.torrent_links = w.get_torrent_links();
    s.ignored_types = format::parse_types(&w.get_ignored_types());
    s.offer_extension = w.get_offer_extension();
    s.api_enabled = w.get_api_enabled();
    s.api_port = w.get_api_port().trim().parse::<u16>().map_or(s.api_port, |p| p.max(1024));
    s.api_secret = w.get_api_secret().trim().into();
    s.api_lan = w.get_api_lan();
    s.daily_start = w.get_daily_start().trim().into();
    s.daily_end = w.get_daily_end().trim().into();
    s.when_done = pick(&WHEN_DONE, w.get_when_done_index(), &s.when_done);
    s.auto_update_check = w.get_auto_update();
    if let Some(hours) = INTERVALS.get(w.get_interval_index().max(0) as usize) {
        s.update_interval_hours = hours.parse().unwrap_or(12);
    }
    s.include_dev_builds = w.get_dev_builds();
    s.debug_log = w.get_debug_log();
    s
}

fn tools_note() -> String {
    let t = media::tools_status();
    let have = |on: bool| if on { "ready" } else { "not installed" };
    format!("yt-dlp {} · Deno {} · FFmpeg {}", have(t.ytdlp), have(t.deno), have(t.ffmpeg))
}

/// Fills the Browser page from what the backend knows.
fn fill_browsers(w: &Prefs) {
    let status = serde_json::to_value(browser::status()).unwrap_or_default();
    let store = status["storeAvailable"].as_bool().unwrap_or(false);
    let now = chrono::Local::now();
    let mut connected = None;
    let rows = status["browsers"].as_array().map(Vec::as_slice).unwrap_or_default().iter().map(|b| {
        let text = |key: &str| b[key].as_str().unwrap_or_default().to_string();
        let installed = b["installed"].as_bool().unwrap_or(false);
        let seen = b["lastSeen"].as_u64();
        if let Some(at) = seen.filter(|at| connected.as_ref().is_none_or(|(_, best)| at > best)) {
            connected = Some((text("name"), at));
        }
        let about = match seen {
            Some(at) => format!("Connected · last active {}", format::when(at, now)),
            None if installed => "Installed".into(),
            None => "Not installed".into(),
        };
        BrowserRow {
            id: text("id").into(),
            name: text("name").into(),
            about: about.into(),
            installed,
            can_add: installed && (store || b["id"] == "firefox"),
        }
    });
    w.set_browsers(model(rows.collect()));
    w.set_store_available(store);
    match connected {
        Some((name, at)) => {
            w.set_extension_state(format!("Connected in {name}").into());
            w.set_extension_about(format!("Last active {}", format::when(at, now)).into());
        }
        None => {
            w.set_extension_state("Not connected yet".into());
            w.set_extension_about("Add the extension to a browser and it appears here.".into());
        }
    }
}

fn update_note() -> String {
    format!("You have {}. This preview doesn't install updates.", updater::current_tag())
}

pub fn open_later(tab: i32) {
    let _ = slint::invoke_from_event_loop(move || {
        app::with(|a| {
            a.show_main();
            let w = a.main.global::<Prefs>();
            if !w.get_open() {
                fill(&w, &a.mgr.settings());
                fill_browsers(&w);
                w.set_version(updater::current_tag().trim_start_matches('v').into());
                w.set_tools_note(tools_note().into());
                w.set_update_note(update_note().into());
                w.set_log_path(swiftdl_core::applog::file().to_string_lossy().as_ref().into());
                w.set_preview(!browser::system_integration());
                w.set_open(true);
            }
            w.set_tab(tab);
        });
    });
}

fn main_window() -> Option<MainWindow> {
    app::with(|a| a.main.clone_strong())
}

fn note(set: impl FnOnce(&Prefs) + Send + 'static) {
    if let Some(main) = main_window() {
        set(&main.global::<Prefs>());
    }
}

/// A newer version turned up: the bar above the list says so.
fn offer(a: &mut App, tag: &str) {
    a.found_update = tag.to_string();
    a.main.set_banner(format!("SwiftDL {tag} is available").into());
    a.main.set_banner_about(format!("You have {}", updater::current_tag()).into());
}

fn action(name: &str) {
    let Some(mgr) = app::with(|a| a.mgr.clone()) else { return };
    match name {
        "browse" => {
            // The picker runs its own message loop: nothing may be borrowed then.
            let Some(main) = main_window() else { return };
            let w = main.global::<Prefs>();
            if let Some(dir) = platform::pick_folder(main.window(), &w.get_download_dir()) {
                w.set_download_dir(dir.to_string_lossy().as_ref().into());
            }
        }
        "default-categories" => note(|w| w.set_categories(category_rows(&default_categories()))),
        "install-tools" | "update-tools" => {
            let install = name == "install-tools";
            note(|w| w.set_tools_note("Downloading video tools…".into()));
            let work = async move {
                let result = if install { media::install_tools(mgr.client()).await } else { media::update_tools(mgr.client()).await };
                result.map_err(|e| format!("{e:#}"))
            };
            app::later(work, |result| {
                let text = match result {
                    Ok(()) => tools_note(),
                    Err(e) => e,
                };
                note(move |w| w.set_tools_note(text.into()));
            });
        }
        "check-update" => {
            let dev = app::with(|a| a.main.global::<Prefs>().get_dev_builds()).unwrap_or_default();
            note(|w| {
                w.set_checking(true);
                w.set_update_note("Checking…".into());
            });
            let work = async move { updater::check(mgr.client(), dev).await.map_err(|e| format!("{e:#}")) };
            app::later(work, |result| {
                app::with(|a| {
                    let text = match result {
                        Ok(Some(found)) => {
                            offer(a, &found.tag);
                            format!("SwiftDL {} is out. This preview doesn't install updates.", found.tag)
                        }
                        Ok(None) => "You have the newest version.".into(),
                        Err(e) => e,
                    };
                    let w = a.main.global::<Prefs>();
                    w.set_checking(false);
                    w.set_update_note(text.into());
                });
            });
        }
        "repo" => {
            let _ = platform::open_url(&format!("https://github.com/{}", updater::REPO));
        }
        "log" => {
            let dir = swiftdl_core::applog::dir();
            let _ = std::fs::create_dir_all(&dir);
            let _ = platform::open_path(&dir);
        }
        "extension-folder" => {
            if let Some(dir) = browser::bundled_extension_dir(None) {
                let _ = platform::open_path(&dir);
            }
        }
        store => {
            if let Some(browser_name) = store.strip_prefix("store-") {
                let result = browser::store_page(browser_name).and_then(|(url, program)| Ok(open::with_detached(url, program)?));
                if let Err(e) = result {
                    let text = e.to_string();
                    note(move |w| w.set_extension_about(text.into()));
                }
            }
        }
    }
}

pub fn wire(main: &MainWindow) {
    let w = main.global::<Prefs>();
    w.on_save(|| {
        app::with(|a| {
            let w = a.main.global::<Prefs>();
            let settings = collect(&w, a.mgr.settings());
            w.set_open(false);
            a.mgr.set_settings(settings);
        });
    });
    w.on_cancel(|| {
        app::with(|a| a.main.global::<Prefs>().set_open(false));
    });
    w.on_action(|name| {
        // An action may start a message loop of its own: run it afterwards.
        slint::Timer::single_shot(std::time::Duration::ZERO, move || action(&name));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_positions_keep_values_they_do_not_offer() {
        assert_eq!(index(&THEMES, "dark"), 2);
        assert_eq!(index(&THEMES, "odd"), 0);
        assert_eq!(pick(&THEMES, 2, "system"), "dark");
        assert_eq!(pick(&SEED, 0, "1.5"), "1.5", "a ratio set elsewhere survives");
        assert_eq!(pick(&SEED, 3, "1.5"), "forever");
        assert_eq!(pick(&THEMES, 99, "light"), "dark");
    }
}
