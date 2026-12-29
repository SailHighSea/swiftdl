// Release builds are GUI apps: no console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! SwiftDL with a Slint interface, on the same backend as the Tauri app.
//!
//! This is a preview. It only runs as a portable copy (with the `portable`
//! file beside it), so it never touches an installed SwiftDL's data, its
//! browser hand-off or the rest of the user's Windows settings.

mod add;
mod app;
mod details;
mod drop;
mod format;
mod formats;
mod handoff;
mod host;
mod instance;
mod links;
mod list;
mod platform;
mod prefs;
mod progress;
mod pane;
mod panel;
mod tree;

slint::include_modules!();

use std::sync::Arc;
use swiftdl_core::manager::DownloadManager;
use swiftdl_core::{applog, autostart, browser, mcp, native_host, rpc, torrent};

/// Not the app's own id while this is a preview, so it never takes over from
/// an installed SwiftDL.
const INSTANCE_ID: &str = "com.swiftdl.slint-preview";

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

fn run() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let Some(folder) = browser::portable_dir() else {
        platform::message("This is a preview of SwiftDL. It only runs as a portable copy: put an empty file named \"portable\" beside it.");
        return Ok(());
    };
    // Nothing outside this folder is registered or changed.
    browser::set_system_integration(false);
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
    if !instance::claim(INSTANCE_ID)? {
        return Ok(());
    }
    applog::install_panic_hook();
    let runtime = tokio::runtime::Runtime::new()?;
    swiftdl_core::rt::set(runtime.handle().clone());
    let _entered = runtime.enter();

    // The default OpenGL renderer loses the window's transparency on Windows,
    // which leaves a backdrop black. The software renderer keeps it.
    slint::BackendSelector::new().renderer_name("software".into()).select()?;
    let main = MainWindow::new()?;
    let tray = Tray::new()?;

    applog::line(&format!("SwiftDL Slint preview {} starting", env!("CARGO_PKG_VERSION")));
    let visible = app::Visible::default();
    let host = Arc::new(host::SlintHost { visible: visible.clone() });
    let mgr = DownloadManager::new(host, browser::data_dir(), folder.join("downloads"))?;
    applog::set_verbose(mgr.settings().debug_log);

    list::wire(&main);
    prefs::wire(&main);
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
    app::with(|a| {
        let _ = a.tray.show();
        a.refresh_list();
    });
    mgr.start_ticker();
    rpc::start(&mgr);
    // No `updates::start`: a preview's version reads as older than any release,
    // and it would offer to replace itself with the Tauri app.
    if !take_download(&mgr, &args) && !args.iter().any(|a| a == autostart::HIDDEN_ARG) {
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
