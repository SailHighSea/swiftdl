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

const SIZE: usize = 32;
/// Windows cuts a tray tooltip off at 127 characters.
const NAME_CHARS: usize = 60;

/// What an icon currently draws: percent (if the size is known) and paused.
type Look = (Option<u32>, bool);

/// The downloads that have an icon.
static SHOWN: LazyLock<Mutex<HashMap<u64, Look>>> = LazyLock::new(Default::default);

fn tray_id(id: u64) -> String {
    format!("dl-{id}")
}

fn look(item: &Item) -> Look {
    let pct = item.size.filter(|s| *s > 0).map(|s| (item.downloaded.min(s) * 100 / s) as u32);
    (pct, item.status == Status::Paused)
}

const TILE: [u8; 4] = [20, 20, 24, 255];
const MARK: [u8; 4] = [255, 255, 255, 255];
const EMPTY: [u8; 4] = [120, 120, 128, 255];
const FULL: [u8; 4] = [255, 140, 26, 255];
const PAUSED: [u8; 4] = [170, 170, 176, 255];

/// The art is drawn on a 16x16 grid and doubled, so its pixels stay sharp.
const GRID: usize = SIZE / 2;

/// 3x5 pixel digits, one row per entry, the left pixel in the highest bit.
const DIGITS: [[u8; 5]; 10] = [
    [7, 5, 5, 5, 7],
    [2, 6, 2, 2, 7],
    [7, 1, 7, 4, 7],
    [7, 1, 7, 1, 7],
    [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7],
    [7, 4, 7, 5, 7],
    [7, 1, 1, 1, 1],
    [7, 5, 7, 5, 7],
    [7, 5, 7, 1, 7],
];

/// The icon's pixels (RGBA, 32x32): the percentage over a progress bar, grey
/// while paused. An arrow stands in while the size is unknown.
fn draw((pct, paused): Look) -> Vec<u8> {
    let mut px = vec![0u8; SIZE * SIZE * 4];
    // Coordinates are on the 16x16 grid.
    let mut fill = |x0: usize, y0: usize, x1: usize, y1: usize, c: [u8; 4]| {
        for y in y0 * 2..y1 * 2 {
            for x in x0 * 2..x1 * 2 {
                px[(y * SIZE + x) * 4..][..4].copy_from_slice(&c);
            }
        }
    };
    fill(0, 0, GRID, GRID, TILE);
    let ink = if paused { PAUSED } else { MARK };
    match pct {
        Some(pct) => {
            // Only two digits fit; the window is back by 100 anyway.
            let n = pct.min(99) as usize;
            let digits: &[(usize, usize)] = if n < 10 { &[(5, n)] } else { &[(1, n / 10), (9, n % 10)] };
            for &(left, digit) in digits {
                for (row, bits) in DIGITS[digit].iter().enumerate() {
                    for col in (0..3).filter(|col| bits & (4 >> col) != 0) {
                        fill(left + col * 2, 1 + row * 2, left + col * 2 + 2, 3 + row * 2, ink);
                    }
                }
            }
        }
        None => {
            fill(7, 2, 9, 7, ink);
            for row in 0..4 {
                fill(4 + row, 7 + row, 12 - row, 8 + row, ink);
            }
        }
    }
    const WIDTH: usize = 14;
    fill(1, 13, 1 + WIDTH, 15, EMPTY);
    fill(1, 13, 1 + WIDTH * pct.unwrap_or(0).min(100) as usize / 100, 15, if paused { PAUSED } else { FULL });
    px
}

fn left(secs: u64) -> String {
    match secs {
        0..60 => format!("{secs} s left"),
        60..3600 => format!("{} min left", secs / 60),
        _ => format!("{} h {} min left", secs / 3600, secs % 3600 / 60),
    }
}

/// "43% · name.zip · 11.0 MB/s · 6 min left"
fn tooltip(item: &Item) -> String {
    let name = if item.filename.chars().count() > NAME_CHARS {
        format!("{}…", item.filename.chars().take(NAME_CHARS).collect::<String>())
    } else {
        item.filename.clone()
    };
    let mut parts: Vec<String> = look(item).0.map(|p| format!("{p}%")).into_iter().collect();
    parts.push(name);
    match item.status {
        Status::Paused => parts.push("Paused".into()),
        Status::Queued => parts.push("Waiting".into()),
        _ if item.speed >= 1.0 => {
            parts.push(format!("{:.1} MB/s", item.speed / 1_048_576.0));
            if let Some(size) = item.size.filter(|s| *s > item.downloaded) {
                parts.push(left(((size - item.downloaded) as f64 / item.speed) as u64));
            }
        }
        _ => {}
    }
    parts.join(" · ")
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

#[cfg(test)]
mod tests {
    use super::*;

    fn count(px: &[u8], colour: [u8; 4]) -> usize {
        px.chunks(4).filter(|p| p[..] == colour).count()
    }

    #[test]
    fn the_icon_shows_the_percentage_and_fills_its_bar() {
        assert_eq!(draw((Some(0), false)).len(), 32 * 32 * 4);
        assert_eq!(count(&draw((Some(0), false)), FULL), 0);
        assert_eq!(count(&draw((None, false)), FULL), 0);
        // 7 of 14 art pixels wide, 2 tall, each doubled.
        assert_eq!(count(&draw((Some(50), false)), FULL), 7 * 2 * 4);
        assert_eq!(count(&draw((Some(250), false)), FULL), 14 * 2 * 4, "never past the end");
        assert_eq!(draw((Some(100), false)).len(), 32 * 32 * 4);
        // "8" has 13 of the 15 font pixels, each 2x2 art pixels.
        assert_eq!(count(&draw((Some(8), false)), MARK), 13 * 4 * 4);
        assert_ne!(draw((Some(43), false)), draw((Some(44), false)));
        assert_eq!(count(&draw((Some(43), true)), MARK), 0, "grey while paused");
        assert_eq!(count(&draw((Some(43), true)), FULL), 0);
    }

    #[test]
    fn time_left_is_put_plainly() {
        assert_eq!(left(42), "42 s left");
        assert_eq!(left(600), "10 min left");
        assert_eq!(left(3720), "1 h 2 min left");
    }
}
