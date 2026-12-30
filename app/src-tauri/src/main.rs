// Release builds are GUI apps: no console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// The backend lives in swiftdl-core; named here so `crate::media` and the like
// keep working in the modules of the app.
use swiftdl_core::{
    applog, autostart, browser, grabber, manager, mcp, media, native_host, phone, rpc,
    settings, torrent, updater, updates,
};

mod commands;
mod host;
mod mainwin;
mod minitray;
mod windows;

use manager::DownloadManager;
use std::sync::Arc;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

pub use mainwin::show as show_main_window;

/// Sets the main window's interface size, in percent (80-160).
pub fn main_zoom(app: &AppHandle, percent: u32) {
    let pct = if (80..=160).contains(&percent) { percent } else { 100 };
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_zoom(f64::from(pct) / 100.0);
    }
}

/// SwiftDL lives in the tray like IDM: closing the main window keeps
/// downloads (and browser integration) running.
fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open SwiftDL", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit SwiftDL", true, None::<&str>)?;
    let nolimit = tauri::menu::CheckMenuItem::with_id(app, "nolimit", "Ignore speed limit", true, false, None::<&str>)?;
    let windows_item = MenuItem::with_id(app, "windows", "Show download windows", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &windows_item, &nolimit, &PredefinedMenuItem::separator(app)?, &quit])?;
    let mut tray = TrayIconBuilder::with_id("main").tooltip("SwiftDL").menu(&menu).show_menu_on_left_click(false);
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.on_menu_event(|app, event| match event.id().as_ref() {
        "open" => show_main_window(app),
        "windows" => windows::restore_all(app),
        "nolimit" => {
            app.state::<Arc<DownloadManager>>().toggle_limit();
        }
        "quit" => {
            app.state::<Arc<DownloadManager>>().save();
            app.exit(0);
        }
        // Also the menus of the minimized downloads' own icons.
        other => minitray::on_menu(app, other),
    })
    .on_tray_icon_event(|tray, event| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
            show_main_window(tray.app_handle());
        }
    })
    .build(app)?;
    Ok(())
}

fn main() {
    // The backend spawns its work on Tauri's runtime.
    swiftdl_core::rt::set(tauri::async_runtime::handle().inner().clone());
    let args: Vec<String> = std::env::args().collect();
    if native_host::is_native_host_launch(&args) {
        native_host::run();
        return;
    }
    // Started by an AI assistant as its MCP server.
    if mcp::is_mcp_launch(&args) {
        mcp::run();
        return;
    }
    applog::install_panic_hook();
    // A portable copy keeps the web view's data beside it too.
    if let Some(dir) = browser::portable_dir() {
        // SAFETY: nothing else is running yet.
        unsafe { std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", dir.join("data").join("webview")) };
        #[cfg(windows)]
        if let Ok(exe) = std::env::current_exe() {
            updater::remove_old_programs(&exe);
        }
    }

    tauri::Builder::default()
        // Must be first: a second launch (e.g. from the extension) hands its
        // args to this window and exits.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if let Some(inc) = native_host::parse_prepare_arg(&args) {
                app.state::<Arc<DownloadManager>>().prepare(&inc);
            } else if let Some(inc) = native_host::parse_add_arg(&args).or_else(|| torrent::parse_open_arg(&args)) {
                app.state::<Arc<DownloadManager>>().incoming(inc);
            } else if !args.iter().any(|a| a == autostart::HIDDEN_ARG) {
                show_main_window(app);
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .setup(move |app| {
            applog::line(&format!("SwiftDL {} starting on {} {}", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH));
            let data_dir = browser::data_dir();
            let downloads = app.path().download_dir().unwrap_or_else(|_| data_dir.join("Downloads"));
            let mgr = DownloadManager::new(Arc::new(host::TauriHost(app.handle().clone())), data_dir.clone(), downloads)?;
            applog::set_verbose(mgr.settings().debug_log);
            if let Err(e) = browser::register(&data_dir) {
                applog::error(format!("browser integration not registered: {e:#}"));
            }
            if let Err(e) = torrent::set_handlers(mgr.settings().torrent_links) {
                applog::error(format!("magnet and .torrent handlers not updated: {e:#}"));
            }
            if let Err(e) = browser::offer_extension(mgr.settings().offer_extension) {
                applog::error(format!("could not offer the browser extension: {e:#}"));
            }
            // Keep the sign-in entry pointing at this copy (it moves on update).
            if mgr.settings().start_with_system {
                let _ = autostart::set(true);
            }
            app.manage(mgr.clone());
            let tray_ok = match build_tray(app.handle()) {
                Ok(()) => true,
                Err(e) => {
                    applog::error(format!("tray icon not available: {e:#}"));
                    false
                }
            };
            mgr.start_ticker();
            updates::start(&mgr);
            rpc::start(&mgr);
            // Launched by the browser extension: show only the small
            // download window, like IDM. Started at sign-in: stay in the
            // tray. Otherwise open the main window.
            // Started only to look a video up: stay out of sight (tray).
            if let Some(inc) = native_host::parse_prepare_arg(&args) {
                mgr.prepare(&inc);
                return Ok(());
            }
            match native_host::parse_add_arg(&args).or_else(|| torrent::parse_open_arg(&args)) {
                Some(inc) => mgr.incoming(inc),
                None if tray_ok && args.iter().any(|a| a == autostart::HIDDEN_ARG) => {}
                None => show_main_window(app.handle()),
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_state,
            commands::set_zoom,
            commands::set_material,
            commands::phone_link,
            commands::connect_phone,
            commands::restart_app,
            commands::ai_setup,
            commands::probe_url,
            commands::duplicate_note,
            commands::probe_media,
            commands::tools_status,
            commands::install_tools,
            commands::tools_note,
            commands::check_tools_update,
            commands::update_tools,
            commands::probe_note,
            commands::add_links,
            commands::is_playlist_url,
            commands::probe_playlist,
            commands::add_playlist,
            commands::set_url,
            commands::grab_page,
            commands::add_metalink,
            commands::download_next,
            commands::set_queue,
            commands::set_options,
            commands::open_in_browser,
            commands::is_media_url,
            commands::is_torrent_url,
            commands::probe_torrent,
            commands::open_new_download,
            commands::default_dir,
            commands::add_download,
            commands::pause,
            commands::resume,
            commands::restart,
            commands::remove,
            commands::check_files_exists,
            commands::open_file,
            commands::open_folder,
            commands::set_settings,
            commands::cancel_power,
            commands::set_skipped_update_version,
            commands::open_url,
            commands::extension_dir,
            commands::open_extension_folder,
            commands::open_extensions_page,
            commands::open_log,
            commands::pick_folder,
            commands::integration_status,
            commands::open_store,
            commands::get_item,
            commands::confirm_info,
            commands::forget_confirm,
            commands::show_main,
            commands::show_item,
            commands::fit_window,
            commands::minimize_to_tray,
            commands::take_reveal,
            commands::get_updates,
            commands::check_update,
            commands::open_log_folder,
            commands::app_info,
            commands::install_update,
        ])
        .on_window_event(|window, event| match event {
            tauri::WindowEvent::CloseRequested { api, .. } if window.label() == "main" => {
                let mgr = window.app_handle().state::<Arc<DownloadManager>>();
                mgr.save();
                mainwin::closing(window, mgr.settings().close_to_tray, api);
            }
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("error while starting SwiftDL")
        .run(|_app, _event| {
            // With the main window closed to the tray there may be no window
            // left; that must not end the app. Quit passes an exit code.
            if let tauri::RunEvent::ExitRequested { code: None, api, .. } = &_event
                && mainwin::stays_in_tray()
            {
                api.prevent_exit();
            }
            // macOS hands over magnet links and .torrent files as an event,
            // not as arguments.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Opened { urls } = _event {
                for url in urls {
                    let link = if url.scheme() == "file" {
                        url.to_file_path().ok().map(|p| p.to_string_lossy().into_owned())
                    } else {
                        Some(url.to_string())
                    };
                    if let (Some(link), Some(mgr)) = (link, _app.try_state::<Arc<DownloadManager>>()) {
                        if torrent::is_torrent(&link, None) {
                            mgr.incoming(manager::Incoming { url: link, filename: None, referrer: None, cookies: None, user_agent: None, method: None, body: None, content_type: None, qualities: None, pick: None });
                        }
                    }
                }
            }
        });
}
