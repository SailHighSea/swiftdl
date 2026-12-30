//! SwiftDL's backend: downloads, settings, the browser hand-off, the API and
//! updates. It has no interface of its own; the app around it is its [`Host`].

pub mod actions;
pub mod applog;
pub mod autostart;
pub mod batch;
pub mod browser;
pub mod datafiles;
pub mod debrid;
pub mod extract;
pub mod ftp;
pub mod grabber;
pub mod host;
pub mod manager;
pub mod mcp;
pub mod media;
pub mod metalink;
pub mod native_host;
pub mod official;
pub mod phone;
pub mod power;
pub mod rpc;
pub mod rt;
pub mod settings;
pub mod stream;
pub mod torrent;
pub mod trayart;
pub mod updater;
pub mod updates;
pub mod webseed;

pub use host::Host;
