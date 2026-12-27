//! Where the window was, so it is where the window is next time.
//!
//! A desktop application that forgets its position is a desktop application you
//! re-arrange every morning. Tauri has a plugin for this (`tauri-plugin-window-state`,
//! Prism's D3), but the plugin is a dependency this workspace cannot lock from here
//! — so the rule lives in the engine, as a pure function, and the shell is a dozen
//! lines of glue around it.
//!
//! The rule is the part worth testing, and it is not "write down four numbers":
//!
//! * a saved position may be **off every screen** — the second monitor was
//!   unplugged, the resolution changed, the laptop was docked yesterday. Restoring
//!   it verbatim opens a window the user cannot see, which looks exactly like an app
//!   that did not start.
//! * a saved size may be **smaller than the window can be**, or larger than the
//!   screen, for the same reasons.
//! * and the maximised flag outranks both: a window that was maximised should come
//!   back maximised whatever the numbers say.
//!
//! So [`sanitise`] takes what was written down and the screen it will land on, and
//! returns a rectangle that is at least partly on that screen and at least the
//! minimum size. Everything else is preserved, because preserving it is the feature.

use std::path::{Path, PathBuf};

/// The window's size and position, as JSON.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowState {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub maximized: bool,
}

/// The smallest window the shell allows (`min_inner_size` in `src-tauri/src/main.rs`).
pub const MIN_WIDTH: u32 = 980;
pub const MIN_HEIGHT: u32 = 620;

/// The size a window gets when there is nothing saved and no screen to ask.
const FALLBACK_WIDTH: u32 = 1320;
const FALLBACK_HEIGHT: u32 = 860;

/// How much of the window must be on the screen for it to count as visible.
///
/// One hundred pixels of title bar is enough to grab; a window that overlaps the
/// screen by a single column is not.
const VISIBLE_MARGIN: i32 = 100;

impl WindowState {
    /// The size a first window gets, centred on `screen`.
    pub fn centred(screen: (i32, i32, u32, u32)) -> WindowState {
        let (sx, sy, sw, sh) = screen;
        let width = FALLBACK_WIDTH.min(sw).max(MIN_WIDTH.min(sw));
        let height = FALLBACK_HEIGHT.min(sh).max(MIN_HEIGHT.min(sh));
        WindowState {
            x: sx + ((sw as i32 - width as i32) / 2).max(0),
            y: sy + ((sh as i32 - height as i32) / 2).max(0),
            width,
            height,
            maximized: false,
        }
    }
}

/// What was saved, made safe for `screen` — `(x, y, width, height)` of the monitor.
///
/// `saved` is whatever the last session wrote; `None` means "first run", and the
/// answer is a centred window of the default size.
pub fn sanitise(saved: Option<WindowState>, screen: (i32, i32, u32, u32)) -> WindowState {
    let Some(saved) = saved else {
        return WindowState::centred(screen);
    };
    let (sx, sy, sw, sh) = screen;
    let screen_right = sx + sw as i32;
    let screen_bottom = sy + sh as i32;

    // Size first: it decides how much of the window could be visible at all.
    let width = saved.width.max(MIN_WIDTH).min(sw.max(MIN_WIDTH));
    let height = saved.height.max(MIN_HEIGHT).min(sh.max(MIN_HEIGHT));

    // Then position, clamped so that at least `VISIBLE_MARGIN` of the window is on
    // the screen — on the top and left edges the whole window may hang off, as long
    // as the title bar is reachable.
    let min_x = sx - width as i32 + VISIBLE_MARGIN;
    let max_x = screen_right - VISIBLE_MARGIN;
    let min_y = sy;
    let max_y = screen_bottom - VISIBLE_MARGIN;
    let x = saved.x.clamp(min_x.min(max_x), max_x.max(min_x));
    let y = saved.y.clamp(min_y.min(max_y), max_y.max(min_y));

    WindowState {
        x,
        y,
        width,
        height,
        maximized: saved.maximized,
    }
}

/// Where the shell keeps it: next to the engine's own files, not in a registry key.
pub fn path_in(data_dir: &Path) -> PathBuf {
    data_dir.join("window.json")
}

/// Read what the last session wrote. A file that does not parse is ignored, not
/// fatal: a corrupt window record must never be the reason an app does not open.
pub fn load(data_dir: &Path) -> Option<WindowState> {
    let text = std::fs::read_to_string(path_in(data_dir)).ok()?;
    serde_json::from_str::<WindowState>(&text).ok()
}

/// Write it down. Best effort: a read-only data folder is a reason to forget the
/// position, not a reason to fail a resize.
pub fn save(data_dir: &Path, state: &WindowState) -> std::io::Result<()> {
    std::fs::create_dir_all(data_dir)?;
    let text = serde_json::to_string_pretty(state).map_err(std::io::Error::other)?;
    std::fs::write(path_in(data_dir), text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: (i32, i32, u32, u32) = (0, 0, 1920, 1080);

    fn state(x: i32, y: i32, width: u32, height: u32) -> WindowState {
        WindowState {
            x,
            y,
            width,
            height,
            maximized: false,
        }
    }

    #[test]
    fn nothing_saved_means_a_centred_window() {
        let window = sanitise(None, SCREEN);
        assert_eq!(window.width, FALLBACK_WIDTH);
        assert_eq!(window.height, FALLBACK_HEIGHT);
        assert_eq!(window.x, (1920 - FALLBACK_WIDTH as i32) / 2);
        assert_eq!(window.y, (1080 - FALLBACK_HEIGHT as i32) / 2);
        assert!(!window.maximized);
    }

    #[test]
    fn what_is_on_screen_is_restored_exactly() {
        let saved = state(100, 80, 1200, 800);
        assert_eq!(sanitise(Some(saved.clone()), SCREEN), saved);
    }

    #[test]
    fn a_window_that_would_land_on_a_removed_monitor_is_pulled_back() {
        // The second monitor was at x = 3000 yesterday and is not there today.
        let saved = state(3200, 200, 1200, 800);
        let window = sanitise(Some(saved), SCREEN);
        assert!(
            window.x + window.width as i32 - VISIBLE_MARGIN <= 1920,
            "the window must be reachable: {window:?}"
        );
        assert!(window.x >= -1200 + VISIBLE_MARGIN, "and not pushed off the left");
    }

    #[test]
    fn a_saved_position_entirely_off_the_screen_keeps_a_grabbable_strip() {
        for saved in [state(9000, 9000, 1200, 800), state(-9000, -9000, 1200, 800)] {
            let window = sanitise(Some(saved), SCREEN);
            let visible_x = (window.x + window.width as i32).min(1920) - window.x.max(0);
            let visible_y = (window.y + window.height as i32).min(1080) - window.y.max(0);
            assert!(visible_x >= VISIBLE_MARGIN, "horizontal: {window:?}");
            assert!(visible_y >= VISIBLE_MARGIN, "vertical: {window:?}");
        }
    }

    #[test]
    fn a_window_smaller_than_the_minimum_grows() {
        let window = sanitise(Some(state(10, 10, 200, 100)), SCREEN);
        assert_eq!(window.width, MIN_WIDTH);
        assert_eq!(window.height, MIN_HEIGHT);
    }

    #[test]
    fn a_window_bigger_than_the_screen_shrinks_to_it() {
        let window = sanitise(Some(state(-50, -50, 8000, 6000)), SCREEN);
        assert_eq!(window.width, 1920);
        assert_eq!(window.height, 1080);
        assert!(window.x >= -(window.width as i32) + VISIBLE_MARGIN);
    }

    #[test]
    fn a_maximised_window_stays_maximised_whatever_the_numbers_say() {
        let saved = WindowState {
            maximized: true,
            ..state(0, 0, 10, 10)
        };
        let window = sanitise(Some(saved), SCREEN);
        assert!(window.maximized);
        assert_eq!(window.width, MIN_WIDTH, "and it still has a sane restore size");
    }

    #[test]
    fn a_screen_smaller_than_the_minimum_does_not_produce_an_impossible_window() {
        // 800×600 is a real thing to meet on a remote desktop session.
        let window = sanitise(None, (0, 0, 800, 600));
        assert!(window.width <= 800, "{window:?}");
        assert!(window.height <= 600, "{window:?}");
    }

    #[test]
    fn a_corrupt_record_is_ignored_rather_than_fatal() {
        let dir = std::env::temp_dir().join(format!("getwort-window-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(path_in(&dir), "{ this is not json").unwrap();
        assert_eq!(load(&dir), None, "an unreadable record means 'first run'");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_saved_window_round_trips_through_the_file() {
        let dir = std::env::temp_dir().join(format!("getwort-window-rt-{}", std::process::id()));
        let state = state(240, 160, 1440, 900);
        save(&dir, &state).expect("the data folder is writable in this test");
        assert_eq!(load(&dir), Some(state));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
