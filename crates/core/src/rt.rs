//! The tokio runtime the backend's work runs on. The app hands over its own
//! with [`set`]; without that (tests, a helper process) one is started on first
//! use. Unlike `tokio::spawn`, these work from any thread.

use std::future::Future;
use std::sync::OnceLock;
use tokio::runtime::{Handle, Runtime};
use tokio::task::JoinHandle;

static HANDLE: OnceLock<Handle> = OnceLock::new();

/// Uses the app's runtime. Call it before anything else here; later calls do
/// nothing.
pub fn set(handle: Handle) {
    let _ = HANDLE.set(handle);
}

fn handle() -> &'static Handle {
    HANDLE.get_or_init(|| {
        static OWN: OnceLock<Runtime> = OnceLock::new();
        OWN.get_or_init(|| Runtime::new().expect("couldn't start the async runtime")).handle().clone()
    })
}

pub fn spawn<F>(task: F) -> JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    handle().spawn(task)
}

pub fn spawn_blocking<F, R>(task: F) -> JoinHandle<R>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    handle().spawn_blocking(task)
}

pub fn block_on<F: Future>(task: F) -> F::Output {
    handle().block_on(task)
}

#[cfg(test)]
mod tests {
    #[test]
    fn runs_work_without_an_app() {
        let got = super::block_on(async { super::spawn(async { 2 }).await.unwrap() + super::spawn_blocking(|| 3).await.unwrap() });
        assert_eq!(got, 5);
    }
}
