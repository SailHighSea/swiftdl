//! A download minimized to the tray gets an icon of its own, like IDM's: the
//! percentage in pixel digits over a progress bar. Clicking it brings the
//! window back.
//!
//! Tray calls wait for the main thread, so `SHOWN` is never locked across one.

use crate::manager::{DownloadManager, Item, Status};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

use swiftdl_core::trayart::{Look, SIZE, draw, look, tooltip};

/// The downloads that have an icon.
static SHOWN: LazyLock<Mutex<HashMap<u64, Look>>> = LazyLock::new(Default::default);

fn tray_id(id: u64) -> String {
    format!("dl-{id}")
}

/// Cancel only shows the window: its button asks before deleting anything.
fn menu(app: &AppHandle, id: u64, paused: bool) -> tauri::Result<Menu<tauri::Wry>> {
    let show = MenuItem::with_id(app, format!("mini-show:{id}"), "Show", true, None::<&str>)?;
    let (action, text) = if paused { ("resume", "Resume") } else { ("pause", "Pause") };
    let toggle = MenuItem::with_id(app, format!("mini-{action}:{id}"), text, true, None::<&str>)?;
    let cancel = MenuItem::with_id(app, format!("mini-cancel:{id}"), "Cancel…", true, None::<&str>)?;
    Menu::with_items(app, &[&show, &toggle, &cancel])
}

pub fn add(app: &AppHandle, item: &Item) -> tauri::Result<()> {
    let (id, now) = (item.id, look(item));
    drop(app.remove_tray_by_id(&tray_id(id)));
    TrayIconBuilder::with_id(tray_id(id))
        .icon(Image::new_owned(draw(now), SIZE as u32, SIZE as u32))
        .tooltip(tooltip(item))
        .menu(&menu(app, id, now.1)?)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(move |tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                restore(tray.app_handle(), id);
            }
        })
        .build(app)?;
    SHOWN.lock().unwrap().insert(id, now);
    Ok(())
}

/// The label of the window showing this download.
fn window_label(app: &AppHandle, id: u64) -> String {
    app.state::<Arc<DownloadManager>>().window_label(id)
}

fn restore(app: &AppHandle, id: u64) {
    crate::windows::restore(app, &window_label(app, id));
}

pub fn remove(app: &AppHandle, id: u64) {
    let had = SHOWN.lock().unwrap().remove(&id).is_some();
    if had {
        drop(app.remove_tray_by_id(&tray_id(id)));
    }
}

/// Redraws the icons, and takes away those whose download is over or whose
/// window is back or gone.
pub fn update(app: &AppHandle, items: &[Item]) {
    let shown: Vec<(u64, Look)> = SHOWN.lock().unwrap().iter().map(|(id, l)| (*id, *l)).collect();
    for (id, before) in shown {
        let hidden = app.get_webview_window(&window_label(app, id)).is_some_and(|w| !w.is_visible().unwrap_or(true));
        let item = items.iter().find(|i| i.id == id && !matches!(i.status, Status::Completed | Status::Error));
        let (Some(item), true) = (item, hidden) else {
            remove(app, id);
            continue;
        };
        let Some(tray) = app.tray_by_id(&tray_id(id)) else { continue };
        let _ = tray.set_tooltip(Some(tooltip(item)));
        let now = look(item);
        if now != before {
            let _ = tray.set_icon(Some(Image::new_owned(draw(now), SIZE as u32, SIZE as u32)));
            if now.1 != before.1 && let Ok(menu) = menu(app, id, now.1) {
                let _ = tray.set_menu(Some(menu));
            }
            if let Some(shown) = SHOWN.lock().unwrap().get_mut(&id) {
                *shown = now;
            }
        }
    }
}

/// Handles a choice from one of these icons' menus.
pub fn on_menu(app: &AppHandle, event: &str) {
    let Some((action, id)) = event.strip_prefix("mini-").and_then(|e| e.split_once(':')) else { return };
    let Ok(id) = id.parse::<u64>() else { return };
    let mgr = app.state::<Arc<DownloadManager>>();
    match action {
        "show" | "cancel" => restore(app, id),
        "pause" => mgr.pause(&[id]),
        "resume" => mgr.resume(&[id]),
        _ => {}
    }
}
