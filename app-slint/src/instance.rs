//! One running copy: a second launch hands its arguments to the first and
//! exits. The protocol is the Tauri single-instance plugin's, so that under the
//! same id the old app and the new one can hand over to each other.

use crate::links::forwarded_args;
use std::cell::RefCell;
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowW, GetWindowThreadProcessId,
    RegisterClassExW, SMTO_NORMAL, SendMessageTimeoutW, WINDOW_STYLE, WM_COPYDATA, WNDCLASSEXW,
    WS_EX_TOOLWINDOW,
};
use windows::core::{HSTRING, PCWSTR};

/// Arguments separated by NUL; `LEGACY` is the plugin's older `|` form.
const NUL_SEPARATED: usize = 1543;
const LEGACY: usize = 1542;

/// What to do with a second launch's arguments.
type OnLaunch = Box<dyn Fn(Vec<String>)>;

thread_local! {
    static ON_LAUNCH: RefCell<Option<OnLaunch>> = const { RefCell::new(None) };
    /// The mutex and window that mark this as the running copy.
    static CLAIMED: RefCell<Option<(HANDLE, HWND)>> = const { RefCell::new(None) };
}

/// Claims the app for this process. `false` means another copy already has it
/// and has been sent our arguments.
pub fn claim(id: &str) -> windows::core::Result<bool> {
    let class = HSTRING::from(format!("{id}-sic"));
    let title = HSTRING::from(format!("{id}-siw"));
    // SAFETY: plain Win32 calls; the strings outlive them. The mutex and the
    // window are meant to last until the process ends.
    unsafe {
        let mutex = CreateMutexW(None, true, &HSTRING::from(format!("{id}-sim")))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            forward(&class, &title);
            return Ok(false);
        }
        let instance = GetModuleHandleW(PCWSTR::null())?.into();
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        });
        let window = CreateWindowExW(WS_EX_TOOLWINDOW, &class, &title, WINDOW_STYLE(0), 0, 0, 0, 0, None, None, Some(instance), None)?;
        CLAIMED.set(Some((mutex, window)));
    }
    Ok(true)
}

/// Lets another copy become the running one. Call it on the thread that
/// claimed.
pub fn release() {
    if let Some((mutex, window)) = CLAIMED.take() {
        // SAFETY: both were made by `claim` and are closed this once.
        unsafe {
            let _ = DestroyWindow(window);
            let _ = CloseHandle(mutex);
        }
    }
}

/// Says what to do with a later launch's arguments.
pub fn on_launch(handler: impl Fn(Vec<String>) + 'static) {
    ON_LAUNCH.with_borrow_mut(|h| *h = Some(Box::new(handler)));
}

unsafe fn forward(class: &HSTRING, title: &HSTRING) {
    unsafe {
        // The first copy may still be starting and not have its window yet.
        let mut found = None;
        for _ in 0..40 {
            found = FindWindowW(class, title).ok();
            if found.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        let Some(window) = found else { return };

        // Only the process the user just started may bring a window forward.
        let mut process = 0;
        GetWindowThreadProcessId(window, Some(&mut process));
        let _ = AllowSetForegroundWindow(process);

        let mut data = std::env::current_dir().unwrap_or_default().to_string_lossy().into_owned();
        for arg in std::env::args_os() {
            data.push('\0');
            data.push_str(&arg.to_string_lossy());
        }
        let message = COPYDATASTRUCT {
            dwData: NUL_SEPARATED,
            cbData: data.len() as u32,
            lpData: data.as_ptr() as *mut _,
        };
        SendMessageTimeoutW(window, WM_COPYDATA, WPARAM(0), LPARAM(&message as *const _ as isize), SMTO_NORMAL, 10_000, None);
    }
}

unsafe extern "system" fn window_proc(window: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg != WM_COPYDATA {
        return unsafe { DefWindowProcW(window, msg, wparam, lparam) };
    }
    // SAFETY: WM_COPYDATA carries a COPYDATASTRUCT that lasts for the call.
    let message = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
    let separator = match message.dwData {
        NUL_SEPARATED => '\0',
        LEGACY => '|',
        _ => return LRESULT(1),
    };
    let data = if message.lpData.is_null() {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(message.lpData as *const u8, message.cbData as usize) }
    };
    let args = forwarded_args(data, separator);
    ON_LAUNCH.with_borrow(|handler| {
        if let Some(handler) = handler {
            handler(args);
        }
    });
    LRESULT(1)
}
