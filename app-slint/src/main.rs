// Release builds are GUI apps: no console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! SwiftDL with a Slint interface. It takes over from the WebView2 app: the
//! same data folder, browser link, registrations and command line.

mod add;
mod app;
mod connect;
mod details;
#[cfg(windows)]
mod drop;
mod format;
mod formats;
mod handoff;
mod host;
#[cfg_attr(not(windows), path = "instance_unix.rs")]
mod instance;
mod links;
mod list;
#[cfg(target_os = "macos")]
mod opened;
mod platform;
mod prefs;
mod progress;
mod removal;
mod palette;
mod pane;
mod panel;
mod places;
mod tree;
mod update;
mod watch;

slint::include_modules!();

use std::sync::Arc;
use swiftdl_core::manager::DownloadManager;
use swiftdl_core::{applog, autostart, browser, mcp, native_host, rpc, torrent, updates};

/// What a launch asks for, on the first run or handed over by a later one.
/// `args` starts with the program's own path. True when it was a download.
fn take_download(mgr: &Arc<DownloadManager>, args: &[String]) -> bool {
    if let Some(inc) = native_host::parse_prepare_arg(args) {
        mgr.prepare(&inc);
    } else if let Some(inc) = native_host::parse_add_arg(args).or_else(|| torrent::parse_open_arg(args)) {
        mgr.incoming(inc);
    } else {
        return false;
    }
    true
}

fn tray_action(a: &mut app::App, action: &str) {
    match action {
        "new" => add::open_later(None, None),
        "windows" => {
            let open: Vec<(String, u64)> = a
                .downloads
                .keys()
                .filter_map(|label| Some((label.clone(), a.mgr.download_of(label)?)))
                .collect();
            for (label, id) in open {
                a.open_download(label, id);
            }
        }
        "nolimit" => {
            let off = a.mgr.toggle_limit();
            a.tray.set_unlimited(off);
        }
        "quit" => a.quit(),
        _ => {}
    }
}

/// Tells the computer about this copy, as the settings ask. Each step is
/// repeated at every start, since an update can move the program.
fn integrate(mgr: &Arc<DownloadManager>) {
    let settings = mgr.settings();
    if let Err(e) = browser::register(&browser::data_dir()) {
        applog::error(format!("browser integration not registered: {e:#}"));
    }
    if let Err(e) = torrent::set_handlers(settings.torrent_links) {
        applog::error(format!("magnet and .torrent handlers not updated: {e:#}"));
    }
    if let Err(e) = browser::offer_extension(settings.offer_extension) {
        applog::error(format!("could not offer the browser extension: {e:#}"));
    }
    if settings.start_with_system
        && let Err(e) = autostart::set(true)
    {
        applog::error(format!("could not keep start with system: {e:#}"));
    }
}

fn run() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let places = places::current();
    browser::set_system_integration(places.integrate);
    // The browser and an AI assistant start the same program to talk to it.
    if native_host::is_native_host_launch(&args) {
        native_host::run();
        return Ok(());
    }
    if mcp::is_mcp_launch(&args) {
        mcp::run();
        return Ok(());
    }
    // Before anything is created: a second launch hands over and leaves.
    if !instance::claim(places.instance)? {
        return Ok(());
    }
    applog::install_panic_hook();
    // An update moves the running program aside: remove it now it has stopped.
    #[cfg(windows)]
    if !places.installed
        && let Ok(exe) = std::env::current_exe()
    {
        swiftdl_core::updater::remove_old_programs(&exe);
    }
    let runtime = tokio::runtime::Runtime::new()?;
    swiftdl_core::rt::set(runtime.handle().clone());
    let _entered = runtime.enter();

    // The default OpenGL renderer loses the window's transparency on Windows,
    // which leaves a backdrop black. The software renderer keeps it.
    slint::BackendSelector::new().renderer_name("software".into()).select()?;
    let main = MainWindow::new()?;
    let tray = Tray::new()?;

    applog::line(&format!("SwiftDL {} starting on {} {}", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH));
    platform::set_installed(places.installed && places.integrate);
    let visible = app::Visible::default();
    let host = Arc::new(host::SlintHost { visible: visible.clone() });
    let data = browser::data_dir();
    let mgr = DownloadManager::new(host, data.clone(), places::downloads(&places, &data))?;
    applog::set_verbose(mgr.settings().debug_log);

    list::wire(&main);
    prefs::wire(&main);
    palette::wire(&main);
    connect::wire(&main);
    removal::wire(&main);
    tray.on_open(|| {
        app::with(app::App::show_main);
    });
    tray.on_action(|action| {
        app::with(|a| tray_action(a, &action));
    });
    let handed = mgr.clone();
    instance::on_launch(move |later| {
        let mgr = handed.clone();
        // Handled from the event loop, not from inside the window message.
        let _ = slint::invoke_from_event_loop(move || {
            // The hand-off leaves out the program's path; put a stand-in back.
            let args: Vec<String> = std::iter::once(String::new()).chain(later).collect();
            if !take_download(&mgr, &args) && !args.iter().any(|a| a == autostart::HIDDEN_ARG) {
                app::with(app::App::show_main);
            }
        });
    });

    app::install(app::App::new(mgr.clone(), main, tray, visible));
    #[cfg(target_os = "macos")]
    {
        let asked = mgr.clone();
        opened::listen(move |link| {
            take_download(&asked, &[String::new(), link]);
        });
    }
    let tray_ok = app::with(|a| {
        a.refresh_list();
        a.tray.show().map_err(|e| applog::error(format!("tray icon not available: {e}"))).is_ok()
    })
    .unwrap_or_default();
    integrate(&mgr);
    let _watch = watch::start();
    mgr.start_ticker();
    rpc::start(&mgr);
    updates::start(&mgr);
    // Started at sign-in: stay in the tray, if there is one.
    if !take_download(&mgr, &args) && !(tray_ok && args.iter().any(|a| a == autostart::HIDDEN_ARG)) {
        app::with(app::App::show_main);
    }

    // The tray keeps the app running with every window closed.
    let result = slint::run_event_loop_until_quit();
    mgr.save();
    app::clear();
    Ok(result?)
}

fn main() {
    if let Err(e) = run() {
        applog::error(format!("SwiftDL stopped: {e:#}"));
        platform::message(&format!("SwiftDL couldn't start: {e:#}"));
    }
}
