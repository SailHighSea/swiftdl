//! swiftdl-engine: segmented, resumable, multi-connection HTTP downloads.
//!
//! Front ends (the CLI and the desktop app) build a [`Request`], hand it to
//! [`run`] together with a [`Progress`] they can poll, a cancellation token
//! (pause), and a shared [`SpeedLimiter`].

mod download;
mod limiter;
mod pace;
pub mod probe;
mod segment;
mod state;

/// An answer from a server, for code that reads one itself.
pub use reqwest::Response;

pub use download::{Outcome, Progress, Request, build_client, build_client_opts, build_client_with, part_path, rebase_saved, resolve_dest, run, saved_bytes_match, saved_match, saved_remaining};
pub use limiter::SpeedLimiter;
pub use probe::{RemoteFile, probe};
pub use reqwest::{Client, Url, header};
pub use tokio_util::sync::CancellationToken;
