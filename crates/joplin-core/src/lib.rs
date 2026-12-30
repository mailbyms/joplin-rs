//! Non-GUI core of joplin-rs.
//!
//! Everything that does not need a window lives here: the SQLite working copy,
//! the WebDAV sync engine, Markdown rendering, search and the service layer
//! that the GUI calls directly (there is no IPC boundary any more).
//!
//! All runtime data lives under [`paths::data_dir`] — the same layout the Tauri
//! build used, so existing profiles keep working unchanged.

pub mod commands;
pub mod db;
pub mod error;
pub mod markdown;
pub mod model;
pub mod paths;
pub mod search;
pub mod state;
pub mod sync;

use std::{fs, fs::OpenOptions, io::Write};

/// Append a line to `startup.log` inside our own data directory and to stderr.
pub fn startup_log(msg: &str) {
    let line = format!("[{}] {}\n", chrono::Utc::now().to_rfc3339(), msg);
    eprint!("{line}");
    let path = paths::log_path();
    if let Some(dir) = path.parent() {
        if fs::create_dir_all(dir).is_ok() {
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
                let _ = f.write_all(line.as_bytes());
            }
        }
    }
}
