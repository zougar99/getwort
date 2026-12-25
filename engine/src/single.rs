//! One window per data folder, and a way back to it.
//!
//! Closing the window hides it (`close_to_tray`, on by default), so GetWort is
//! still running with a tray icon. Double-clicking the shortcut then starts a
//! *second* process, which `InstanceLock` turns away — and until now it turned
//! away **silently**: no window, no message, nothing. From the outside that is
//! "the application does not work any more", and it is the state a user reaches
//! by closing the window once.
//!
//! So the second process leaves a note instead of dying: `show.request` in the
//! data folder. The first process watches that file and brings its window
//! forward. A file, not a socket, because it costs no crate, cannot be blocked
//! by a firewall, and survives the owner being busy for a moment.
//!
//! `stamp` is (length, modified) rather than the contents: the request is
//! append-only, so either number changes on every request, and neither can be
//! confused with "the same request still sitting there from last week".

use std::io::Write;
use std::path::{Path, PathBuf};

/// Where the second instance leaves the note.
pub fn request_path(data_dir: &Path) -> PathBuf {
    data_dir.join("show.request")
}

/// Ask the running instance to show its window.
///
/// Append, never truncate: the first process may be reading at this moment, and
/// a zero-length window between truncate and write would look like "no request"
/// rather than "a request".
pub fn request_show(data_dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(data_dir)?;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(request_path(data_dir))?;
    // The nonce makes every request distinct even if a filesystem has coarse
    // timestamps; the watcher compares the pair, so a repeated value is the only
    // thing that could swallow a request.
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    file.write_all(format!("{nonce}\n").as_bytes())?;
    file.flush()
}

/// The current note, as (bytes, milliseconds since the epoch).
///
/// `None` means nobody has ever asked. A file that exists but cannot be
/// inspected (a permission problem, a network folder that went away) is also
/// `None`: a watcher that cannot read the note must not pretend to have seen it.
pub fn show_request_stamp(data_dir: &Path) -> Option<(u64, u64)> {
    let meta = std::fs::metadata(request_path(data_dir)).ok()?;
    let modified = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis() as u64;
    Some((meta.len(), modified))
}

#[cfg(test)]
mod tests {
    use super::{request_show, show_request_stamp};
    use std::path::PathBuf;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("getwort-single-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn no_note_means_nobody_asked() {
        let dir = temp_dir("empty");
        assert_eq!(show_request_stamp(&dir), None);
        assert_eq!(show_request_stamp(&dir.join("missing")), None);
    }

    #[test]
    fn a_request_changes_the_stamp_every_time() {
        // The watcher shows the window when the pair changes, so two different
        // requests must never produce the same pair - otherwise the second click
        // on the shortcut does nothing, which is the bug this exists to fix.
        let dir = temp_dir("changes");
        request_show(&dir).expect("first request");
        let first = show_request_stamp(&dir).expect("a note exists after asking");
        request_show(&dir).expect("second request");
        let second = show_request_stamp(&dir).expect("still there");
        assert_ne!(first, second);
        // Length only ever grows: the note is appended, never rewritten.
        assert!(second.0 > first.0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_note_is_inside_the_data_folder_named_for_it() {
        let dir = temp_dir("path");
        assert_eq!(
            super::request_path(&dir).file_name().and_then(|name| name.to_str()),
            Some("show.request")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
