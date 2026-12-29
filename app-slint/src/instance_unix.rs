//! One running copy on Linux and macOS: a second launch hands its arguments to
//! the first through a socket and exits.

use crate::links::forwarded_args;
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Mutex;

/// What to do with a second launch's arguments.
type OnLaunch = Box<dyn Fn(Vec<String>) + Send>;

#[derive(Default)]
struct State {
    handler: Option<OnLaunch>,
    /// Launches that arrived before there was a handler.
    waiting: Vec<Vec<String>>,
    socket: Option<PathBuf>,
}

static STATE: Mutex<State> = Mutex::new(State { handler: None, waiting: Vec::new(), socket: None });

/// In the user's own runtime folder where there is one; a shared temporary
/// folder needs the name to tell users apart.
fn socket_path(id: &str) -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(dir) => PathBuf::from(dir).join(format!("{id}.sock")),
        None => std::env::temp_dir().join(format!("{id}-{}.sock", std::env::var("USER").unwrap_or_default())),
    }
}

fn message() -> Vec<u8> {
    let mut data = std::env::current_dir().unwrap_or_default().to_string_lossy().into_owned();
    for arg in std::env::args_os() {
        data.push('\0');
        data.push_str(&arg.to_string_lossy());
    }
    data.into_bytes()
}

/// Claims the app for this process. `false` means another copy already has it
/// and has been sent our arguments.
pub fn claim(id: &str) -> std::io::Result<bool> {
    let path = socket_path(id);
    if let Ok(mut running) = UnixStream::connect(&path) {
        running.write_all(&message())?;
        return Ok(false);
    }
    // Nobody is listening: a socket left by a copy that crashed.
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    STATE.lock().unwrap().socket = Some(path);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut data = Vec::new();
            // A launch's arguments are small; anything longer is not one.
            if stream.take(64 * 1024).read_to_end(&mut data).is_err() {
                continue;
            }
            let args = forwarded_args(&data, '\0');
            let mut guard = STATE.lock().unwrap();
            let state = &mut *guard;
            match &state.handler {
                Some(handler) => handler(args),
                None => state.waiting.push(args),
            }
        }
    });
    Ok(true)
}

/// Says what to do with a later launch's arguments.
pub fn on_launch(handler: impl Fn(Vec<String>) + Send + 'static) {
    let mut state = STATE.lock().unwrap();
    for args in state.waiting.drain(..) {
        handler(args);
    }
    state.handler = Some(Box::new(handler));
}

/// Lets another copy become the running one.
pub fn release() {
    if let Some(path) = STATE.lock().unwrap().socket.take() {
        let _ = std::fs::remove_file(path);
    }
}
