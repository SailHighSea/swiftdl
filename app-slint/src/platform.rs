//! What Windows is asked for directly: the native window, its backdrop, the
//! taskbar's progress bar, the folder picker, files and notifications.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::{
    FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, IShellItem, ITaskbarList3, SHCreateItemFromParsingName,
    SIGDN_FILESYSPATH, TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_NORMAL, TaskbarList,
};
use windows::Win32::UI::WindowsAndMessaging::{
    HTCAPTION, MB_ICONINFORMATION, MB_OK, MessageBoxW, PostMessageW, SendMessageW, SetForegroundWindow, WM_LBUTTONUP,
    WM_NCLBUTTONDOWN,
};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromWindow};
use windows::core::{HSTRING, Result};

pub fn handle(window: &slint::Window) -> Option<HWND> {
    match window.window_handle().window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut _)),
        _ => None,
    }
}

/// Puts the chosen backdrop behind a window; `false` when it is to be solid.
/// Windows tints the title bar and the backdrop by `dark`, not by what the
/// window draws: without it, dark text colours land on a light backdrop.
pub fn backdrop(window: &slint::Window, material: &str, dark: bool) -> bool {
    if let Some(hwnd) = handle(window) {
        let on = windows::core::BOOL::from(dark);
        // SAFETY: this window's live handle and a value of the size given.
        let _ = unsafe { DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &on as *const _ as *const _, size_of_val(&on) as u32) };
    }
    let h = window.window_handle();
    let _ = window_vibrancy::clear_acrylic(&h);
    let _ = window_vibrancy::clear_mica(&h);
    let applied = match material {
        "acrylic" => window_vibrancy::apply_acrylic(&h, None),
        "mica" => window_vibrancy::apply_mica(&h, Some(dark)),
        "micaalt" => window_vibrancy::apply_tabbed(&h, Some(dark)),
        _ => return false,
    };
    applied.is_ok()
}

/// The free part of the screen a window is on, as left, top, right, bottom.
pub fn work_area(window: &slint::Window) -> Option<(i32, i32, i32, i32)> {
    let h = handle(window)?;
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: this window's live handle and a structure that states its size.
    let found = unsafe { GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTOPRIMARY), &mut info) };
    found.as_bool().then_some((info.rcWork.left, info.rcWork.top, info.rcWork.right, info.rcWork.bottom))
}

/// Lets the pointer drag a window that has no frame, as its title bar would.
pub fn drag(window: &slint::Window) {
    let Some(h) = handle(window) else { return };
    // SAFETY: this window's live handle; the messages carry no pointers.
    unsafe {
        let _ = ReleaseCapture();
        // Windows moves the window until the button is let go, and keeps that
        // release to itself: hand it on afterwards so nothing stays pressed.
        SendMessageW(h, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(LPARAM(0)));
        let _ = PostMessageW(Some(h), WM_LBUTTONUP, WPARAM(0), LPARAM(0));
    }
}

pub fn to_front(window: &slint::Window) {
    window.set_minimized(false);
    if let Some(h) = handle(window) {
        // SAFETY: this window's live handle. Windows may refuse; it then flashes.
        let _ = unsafe { SetForegroundWindow(h) };
    }
}

/// The bar on a window's taskbar button: a fraction, a pulse (negative) or none.
pub fn taskbar_progress(window: &slint::Window, progress: Option<f32>) {
    let Some(h) = handle(window) else { return };
    // SAFETY: COM is started on the UI thread, and the window is alive.
    unsafe {
        let Ok(bar) = CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER) else { return };
        match progress {
            None => {
                let _ = bar.SetProgressState(h, TBPF_NOPROGRESS);
            }
            Some(p) if p < 0.0 => {
                let _ = bar.SetProgressState(h, TBPF_INDETERMINATE);
            }
            Some(p) => {
                let _ = bar.SetProgressState(h, TBPF_NORMAL);
                let _ = bar.SetProgressValue(h, (p * 1000.0) as u64, 1000);
            }
        }
    }
}

/// Asks for a folder. `None` when the person cancels.
pub fn pick_folder(owner: &slint::Window, start: &str) -> Option<PathBuf> {
    let owner = handle(owner);
    let pick = || -> Result<PathBuf> {
        // SAFETY: COM calls on the UI thread; the returned string is freed once.
        unsafe {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetOptions(dialog.GetOptions()? | FOS_PICKFOLDERS)?;
            if Path::new(start).is_dir()
                && let Ok(folder) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(start), None)
            {
                let _ = dialog.SetFolder(&folder);
            }
            dialog.Show(owner)?;
            let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = PathBuf::from(name.to_string()?);
            CoTaskMemFree(Some(name.0 as *const _));
            Ok(path)
        }
    };
    pick().ok()
}

pub fn open_path(path: &Path) -> anyhow::Result<()> {
    Ok(open::that_detached(path)?)
}

/// Opens a web page; anything but http(s) is refused.
pub fn open_url(url: &str) -> anyhow::Result<()> {
    anyhow::ensure!(url.starts_with("https://") || url.starts_with("http://"), "not a web link");
    Ok(open::that_detached(url)?)
}

/// Explorer with the file selected.
pub fn reveal(path: &Path) -> anyhow::Result<()> {
    std::process::Command::new("explorer").raw_arg(format!("/select,\"{}\"", path.display())).spawn()?;
    Ok(())
}

/// A toast. It is shown under PowerShell's name until the app is installed
/// with an identity of its own.
pub fn notify(title: &str, body: &str) {
    use tauri_winrt_notification::Toast;
    if let Err(e) = Toast::new(Toast::POWERSHELL_APP_ID).title(title).text1(body).show() {
        swiftdl_core::applog::error(format!("notification not shown: {e}"));
    }
}

pub fn message(text: &str) {
    // SAFETY: both strings outlive the call.
    unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("SwiftDL"), MB_OK | MB_ICONINFORMATION) };
}
