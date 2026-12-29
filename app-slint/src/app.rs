//! What the interface thread keeps: the manager and every open window.

use crate::{DownloadWindow, MainWindow, MiniTray, Tray, platform};
use slint::ComponentHandle;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use swiftdl_core::manager::{DownloadManager, Item};
use swiftdl_core::settings::Settings;

/// Which windows are on screen. The backend asks from its own threads.
pub type Visible = Arc<Mutex<HashMap<String, bool>>>;

pub struct App {
    pub mgr: Arc<DownloadManager>,
    pub main: MainWindow,
    pub tray: Tray,
    pub visible: Visible,
    pub items: Vec<Item>,
    pub selected: HashSet<u64>,
    /// Where a shift-click selects from.
    pub anchor: Option<u64>,
    pub filter: String,
    /// Whether the sidebar shows the file types.
    pub types_open: bool,
    /// Total speed at each update, for the sidebar's bars.
    pub history: Vec<f64>,
    /// The same for each download, for the details panel's graph.
    pub speeds: HashMap<u64, Vec<f64>>,
    /// Panel: the row opened in place.
    pub open: Option<u64>,
    /// How long each card's download has been seen running.
    pub watched: HashMap<u64, crate::panel::Watched>,
    /// The open torrent's files as folders, by download.
    pub pane_tree: Option<(u64, crate::tree::Tree)>,
    /// Each part's speed, for the download windows' logs.
    pub part_marks: crate::progress::Marks,
    /// When the history last grew.
    pub sampled: std::time::Instant,
    pub search: String,
    /// The download whose address is being changed.
    pub readdress: Option<u64>,
    /// Downloads waiting for "delete the files too?".
    pub doomed: Vec<u64>,
    /// The newer version on offer, so it can be skipped.
    pub found_update: String,
    /// Progress windows by label.
    pub downloads: HashMap<String, DownloadWindow>,
    pub adds: HashMap<String, crate::add::NewDownload>,
    pub links: Option<crate::add::Links>,
    pub handoffs: HashMap<String, crate::handoff::Handoff>,
    /// Tray icons of downloads put away in the tray.
    pub minis: HashMap<u64, (MiniTray, swiftdl_core::trayart::Look)>,
    /// Whether the main window takes dropped links yet.
    drops: bool,
    /// Whether the main window was in front, and the link last offered.
    pub watch: crate::watch::Watch,
    /// Which set-up dialog is open.
    pub connecting: crate::connect::Kind,
    pub removal: crate::removal::Removal,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static MANAGER: RefCell<Option<Arc<DownloadManager>>> = const { RefCell::new(None) };
}

pub fn install(app: App) {
    MANAGER.with_borrow_mut(|m| *m = Some(app.mgr.clone()));
    APP.with_borrow_mut(|a| *a = Some(app));
}

/// Runs `f` on the app. Only on the interface thread, and never from inside
/// another `with`.
pub fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| match a.try_borrow_mut() {
        Ok(mut a) => a.as_mut().map(f),
        Err(_) => {
            swiftdl_core::applog::error("interface state was busy; an action was skipped");
            None
        }
    })
}

/// Reads the settings from inside a callback that already borrows the app:
/// the manager is shared, so no second borrow is needed.
pub fn with_settings<R>(f: impl FnOnce(&Settings) -> R) -> Option<R> {
    MANAGER.with_borrow(|m| m.as_ref().map(|m| f(&m.settings())))
}

/// Lets go of everything, so tray icons disappear before the process ends.
pub fn clear() {
    let app = APP.with_borrow_mut(Option::take);
    drop(app);
}

/// Runs `work` on the backend's runtime, then `done` on the interface thread.
pub fn later<T: Send + 'static>(work: impl Future<Output = T> + Send + 'static, done: impl FnOnce(T) + Send + 'static) {
    swiftdl_core::rt::spawn(async move {
        let result = work.await;
        let _ = slint::invoke_from_event_loop(move || done(result));
    });
}

/// Gives a window the theme and backdrop from Settings. The backdrop needs the
/// native window, which exists only once the event loop has seen it.
macro_rules! dress {
    ($window:expr, $settings:expr) => {{
        let settings: &swiftdl_core::settings::Settings = $settings;
        let look = slint::ComponentHandle::global::<crate::Look>($window);
        look.set_theme(settings.theme.as_str().into());
        // The classic themes aren't drawn yet: they show as Terminal.
        look.set_name(match settings.look.as_str() {
            name @ ("default" | "panel") => name.into(),
            _ => "terminal".into(),
        });
        look.invoke_apply();
        let weak = slint::ComponentHandle::as_weak($window);
        // Panel draws its own opaque window.
        let material = if settings.look == "panel" { "solid".to_string() } else { settings.material.clone() };
        slint::Timer::single_shot(std::time::Duration::from_millis(30), move || {
            if let Some(w) = weak.upgrade() {
                let dark = slint::ComponentHandle::global::<crate::Look>(&w).get_dark();
                let on = crate::platform::backdrop(slint::ComponentHandle::window(&w), &material, dark);
                let look = slint::ComponentHandle::global::<crate::Look>(&w);
                look.set_see_through(on);
                look.set_mica(material.starts_with("mica"));
            }
        });
    }};
}
pub(crate) use dress;

#[cfg(not(windows))]
fn accept_drops(_: &mut App) {}

/// Lets links and .torrent files be dragged onto the main window. The native
/// window must exist; hiding keeps it on Windows, so once is enough.
#[cfg(windows)]
fn accept_drops(a: &mut App) {
    if a.drops {
        return;
    }
    let Some(handle) = platform::handle(a.main.window()) else { return };
    let attached = crate::drop::attach(
        handle,
        |over| {
            with(|a| a.main.set_notice(if over { "Drop to download".into() } else { "".into() }));
        },
        |link| crate::add::open_later(None, Some(link)),
    );
    match attached {
        Ok(()) => a.drops = true,
        Err(e) => swiftdl_core::applog::error(format!("dropped links not accepted: {e}")),
    }
}

impl App {
    pub fn new(mgr: Arc<DownloadManager>, main: MainWindow, tray: Tray, visible: Visible) -> Self {
        let items = mgr.snapshot();
        App {
            mgr,
            main,
            tray,
            visible,
            items,
            selected: HashSet::new(),
            anchor: None,
            filter: "all".into(),
            types_open: true,
            history: vec![],
            speeds: HashMap::new(),
            open: None,
            watched: HashMap::new(),
            pane_tree: None,
            part_marks: Default::default(),
            sampled: std::time::Instant::now(),
            search: String::new(),
            readdress: None,
            doomed: vec![],
            found_update: String::new(),
            downloads: HashMap::new(),
            adds: HashMap::new(),
            links: None,
            handoffs: HashMap::new(),
            minis: HashMap::new(),
            drops: false,
            watch: Default::default(),
            removal: Default::default(),
            connecting: Default::default(),
        }
    }

    pub fn settings_now(&self) -> Settings {
        self.mgr.settings()
    }

    /// Adds one point to the speed history, about once a second.
    pub fn sample(&mut self) {
        if self.sampled.elapsed() < std::time::Duration::from_millis(900) {
            return;
        }
        self.sampled = std::time::Instant::now();
        let total = self.items.iter().filter(|i| i.status == swiftdl_core::manager::Status::Downloading).map(|i| i.speed).sum();
        self.history.push(total);
        let extra = self.history.len().saturating_sub(120);
        self.history.drain(..extra);
        self.speeds.retain(|id, _| self.items.iter().any(|i| i.id == *id));
        for item in self.items.iter().filter(|i| i.status == swiftdl_core::manager::Status::Downloading) {
            let line = self.speeds.entry(item.id).or_default();
            line.push(item.speed);
            let extra = line.len().saturating_sub(crate::details::POINTS);
            line.drain(..extra);
        }
    }

    pub fn show_main(&mut self) {
        let _ = self.main.show();
        platform::to_front(self.main.window());
        dress!(&self.main, &self.settings_now());
        slint::Timer::single_shot(std::time::Duration::from_millis(100), || {
            with(accept_drops);
        });
        self.visible.lock().unwrap().insert("main".into(), true);
    }

    pub fn quit(&mut self) {
        self.commit_removal();
        self.mgr.save();
        let _ = slint::quit_event_loop();
    }

    pub fn item(&self, id: u64) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    /// New settings: every open window follows.
    pub fn restyle(&mut self, settings: &Settings) {
        dress!(&self.main, settings);
        for w in self.downloads.values() {
            dress!(w, settings);
        }
        for add in self.adds.values() {
            dress!(&add.window, settings);
        }
        if let Some(links) = &self.links {
            dress!(&links.window, settings);
        }
        for handoff in self.handoffs.values() {
            dress!(&handoff.window, settings);
        }
        self.refresh_list();
    }
}
