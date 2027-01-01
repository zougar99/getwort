// GetWort desktop shell: start the Rust engine on a free loopback port, point a
// native webview window at it, and keep a tray icon with a mini speed widget.
// No Node, no bundled Chromium.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;

use getwort_engine::single::{request_show, show_request_stamp};
use getwort_engine::{start_server, StartOptions};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

/// The window's IPC entry point.
///
/// The initialisation script is built once and injected on every load; that is
/// enough for the first paint, but not after the user rotates the token or the
/// pairing code from inside the app — the script would keep handing out the old
/// value. `web/src/desktop.ts` asks for `pairing_secrets` exactly in that case,
/// and this is the command it asks for. Same struct as the script uses, so the
/// two shapes cannot drift.
struct ShellState(std::sync::Arc<getwort_engine::manager::Shared>);

/// The Tauri event every engine frame is re-emitted on.
///
/// One constant, because the page hard-codes the same string in
/// `web/src/stream.ts` and a typo would be a silently dead interface.
const EVENT_CHANNEL: &str = "getwort-event";

/// The origin this shell started the engine on.
///
/// The page used to learn it from an injected global and then `fetch` it itself,
/// with the token in the header. It is kept here because the shell — not the page —
/// is what sends the request now.
struct EngineOrigin(String);

#[tauri::command]
fn pairing_secrets(
    state: tauri::State<'_, ShellState>,
) -> getwort_engine::desktop::ShellCredentials {
    getwort_engine::desktop::ShellCredentials::from_settings(&state.0.settings())
}

/// One request from the window, sent to the engine in process.
///
/// This is the whole of the desktop's API transport when `__GETWORT_IPC__` is set:
/// the page asks for `/api/state`, the shell adds the engine's own token (which the
/// page has never seen) and returns `{status, body}`. The policy — loopback only,
/// four methods, a path that is a path — lives in
/// `getwort_engine::desktop::proxied_request`, where the engine's test suite can
/// reach it; this function is the four lines of glue that Tauri requires.
///
/// An `Err` here is the shell failing, not the engine answering. The page treats it
/// as such (`web/src/api.ts`: status 0 means "fall back to HTTP"), so a shell
/// command that panics cannot white-screen the app.
#[tauri::command]
async fn api_request(
    state: tauri::State<'_, ShellState>,
    origin: tauri::State<'_, EngineOrigin>,
    method: String,
    path: String,
    body: Option<String>,
) -> Result<getwort_engine::desktop::ApiReply, String> {
    let token = state.0.settings().api_token;
    getwort_engine::desktop::proxied_request(&origin.0, &token, &method, &path, body.as_deref())
        .await
}

/// Extra WebView2 switches, from the environment, and empty by default.
///
/// WebView2's own `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` is honoured by the loader,
/// but Tauri builds its argument string itself and a value set there is not always
/// the one that reaches the browser process — which is why a CI job that set only
/// the environment variable found no DevTools endpoint at all. This passes whatever
/// `GETWORT_WEBVIEW2_ARGS` holds straight through, so the *product* decides, and a
/// normal launch passes an empty string and behaves exactly as before.
///
/// It exists for one purpose: `--remote-debugging-port=9222` on a test machine, so
/// `web/test/desktop-e2e.mjs` can look at the window instead of describing it.
fn webview_args() -> String {
    match std::env::var("GETWORT_WEBVIEW2_ARGS") {
        Ok(args) if !args.trim().is_empty() => {
            startup_log(&format!("webview2 args from the environment: {args}"));
            args
        }
        _ => String::new(),
    }
}

/// The window's geometry, remembered across runs.
///
/// The rule — clamp to the screen, keep the window grabbable, honour maximised — is
/// `getwort_engine::window_state::sanitise`, where it has tests. This is the glue:
/// read it once before the window is shown, write it back when it moves.
fn restore_window(window: &tauri::WebviewWindow, data_dir: &std::path::Path) {
    let screen = window
        .current_monitor()
        .ok()
        .flatten()
        .map(|monitor| {
            let position = monitor.position();
            let size = monitor.size();
            (position.x, position.y, size.width, size.height)
        })
        .unwrap_or((0, 0, 1920, 1080));
    let saved = getwort_engine::window_state::load(data_dir);
    let state = getwort_engine::window_state::sanitise(saved, screen);
    let _ = window.set_size(tauri::PhysicalSize::new(state.width, state.height));
    let _ = window.set_position(tauri::PhysicalPosition::new(state.x, state.y));
    if state.maximized {
        let _ = window.maximize();
    }
    // Written immediately as well as on every move: the first run normalises the
    // file, and a test (or a user asking "where did it save it?") can see it without
    // having to drag the window first.
    if let Err(error) = getwort_engine::window_state::save(data_dir, &state) {
        startup_log(&format!("could not write the window state: {error}"));
    }
    startup_log(&format!(
        "window at {}x{}+{}+{} (maximised: {})",
        state.width, state.height, state.x, state.y, state.maximized
    ));
}

/// Write the geometry down, at most twice a second.
///
/// A drag or a resize fires these events continuously; a file per pixel of mouse
/// movement would be a bug of its own, and the last write is the one that matters.
fn remember_window(window: &tauri::WebviewWindow, data_dir: &std::path::Path) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0);
    if now.saturating_sub(LAST.load(Ordering::Relaxed)) < 500 {
        return;
    }
    LAST.store(now, Ordering::Relaxed);

    let (Ok(position), Ok(size)) = (window.outer_position(), window.outer_size()) else {
        return;
    };
    let state = getwort_engine::window_state::WindowState {
        x: position.x,
        y: position.y,
        width: size.width,
        height: size.height,
        maximized: window.is_maximized().unwrap_or(false),
    };
    if let Err(error) = getwort_engine::window_state::save(data_dir, &state) {
        startup_log(&format!("could not remember the window position: {error}"));
    }
}

/// Milliseconds since the epoch, for log lines only.
fn stamp() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or(0)
}

/// A release build has no console (`windows_subsystem = "windows"`), so a
/// failure before the window exists gave the user nothing at all: no window, no
/// message, no trace. Every launch now appends a line to
/// `<temp>/getwort-startup.log`, which is the file to ask for when someone says
/// "it does not open".
fn startup_log(message: &str) {
    let line = format!("{} {message}\n", stamp());
    eprintln!("[getwort] {message}");
    let path = std::env::temp_dir().join("getwort-startup.log");
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = std::io::Write::write_all(&mut file, line.as_bytes());
    }
}

/// One file per crash, at a predictable path, so a silent death is recoverable.
fn install_crash_log() {
    std::panic::set_hook(Box::new(|info| {
        let text = format!("{} panic: {info}\n", stamp());
        eprintln!("[getwort] {text}");
        let path = std::env::temp_dir().join("getwort-crash.log");
        let _ = std::fs::write(path, text);
    }));
}

/// There is no console in a release build, so a fatal start-up failure used to be
/// a process that vanishes: no window, no message. This writes the reason to the
/// start-up log and, on Windows, opens that file — the one thing a double-click
/// on a broken app can still show. The path is fixed and built here, never from
/// anything the user or a download supplies (B-04).
fn fail(message: &str) -> ! {
    startup_log(&format!("FATAL: {message}"));
    #[cfg(target_os = "windows")]
    {
        let log = std::env::temp_dir().join("getwort-startup.log");
        let _ = std::process::Command::new("notepad")
            .arg(&log)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
    #[cfg(not(target_os = "windows"))]
    eprintln!("[getwort] FATAL: {message}");
    std::process::exit(1);
}

/// Portable mode: a `getwort.portable` marker next to the executable (or
/// `GETWORT_PORTABLE=1`) keeps everything — state, logs, settings — in a `data`
/// folder beside the binary instead of the OS config directory.
fn portable_data_dir() -> Option<PathBuf> {
    let forced = std::env::var("GETWORT_PORTABLE")
        .map(|value| value == "1" || value.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?.to_path_buf();

    if forced || dir.join("getwort.portable").exists() {
        let data = dir.join("data");
        let _ = std::fs::create_dir_all(&data);
        println!("[getwort] portable mode, data in {}", data.display());
        startup_log(&format!("portable mode, data in {}", data.display()));
        return Some(data);
    }

    None
}

/// The attention signal's bookkeeping (R-06A).
///
/// Two halves, fed only by engine frames: `shown` bounds the raise to one per
/// capture id (the probe re-announces the same row, and a re-announce must
/// not raise the window again), `pending` tracks which captures still want
/// an answer, which is what the tray tooltip tells the truth about.
#[derive(Default)]
struct CaptureWatch {
    shown: std::collections::HashSet<String>,
    pending: std::collections::HashSet<String>,
}

impl CaptureWatch {
    /// Returns `true` exactly once per capture id: the first frame that
    /// carries it. An id that was already raised, even by an earlier run of
    /// this process, is not raised again.
    fn record_waiting(&mut self, id: &str) -> bool {
        if self.shown.len() >= 256 {
            self.shown.clear();
        }
        let first = self.shown.insert(id.to_string());
        if first {
            self.pending.insert(id.to_string());
        }
        first
    }

    /// The row got an answer ("now" / "later"): drop it from pending, and
    /// report `true` only when the last pending capture resolved — the moment
    /// the tooltip goes back to neutral.
    fn record_resolved(&mut self, id: &str) -> bool {
        let removed = self.pending.remove(id);
        removed && self.pending.is_empty()
    }
}

const TRAY_NEUTRAL: &str = "GetWort — download manager";
const TRAY_WAITING: &str = "GetWort — a download is waiting for you";

/// The tray is the surface that is always visible. When the OS will not give
/// the page focus, the tooltip is the signal that something needs an answer.
/// Best effort only: a failure here breaks nothing.
fn set_tray_attention(app: &tauri::AppHandle, waiting: bool) {
    if let Some(tray) = app.tray_by_id("getwort-tray") {
        let tooltip = if waiting { TRAY_WAITING } else { TRAY_NEUTRAL };
        if let Err(error) = tray.set_tooltip(Some(tooltip)) {
            startup_log(&format!("could not set the tray tooltip: {error}"));
        }
    }
}

fn show_main(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn main() {
    install_crash_log();
    startup_log(&format!("starting, version {}", env!("CARGO_PKG_VERSION")));

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("could not start the async runtime");

    // The browser extension has to find the engine, and it can only guess a
    // port: bind the documented 5178 first and only walk upwards when something
    // else owns it. A random (port 0) bind stays as the last resort.
    let data_dir = portable_data_dir();

    // One engine per data folder. A second launch used to bind the next free
    // port and run a second scheduler over the same files; now it steps aside.
    // Prism does this with a plugin, which needs a Cargo.lock refresh; an
    // exclusive file lock needs nothing.
    let instance_dir = data_dir
        .clone()
        .unwrap_or_else(getwort_engine::config::data_dir);
    let _instance = match getwort_engine::InstanceLock::acquire(&instance_dir) {
        Some(lock) => lock,
        None => {
            // The first copy is almost certainly still running with its window
            // hidden in the tray — closing the window only hides it. Turning away
            // in silence is what made a second double-click look like a dead app,
            // so leave a note the first copy watches for, then step aside.
            let asked = request_show(&instance_dir);
            startup_log(&format!(
                "another GetWort owns this data folder; asked it to show its window ({})",
                match asked {
                    Ok(()) => "noted".to_string(),
                    Err(error) => format!("could not leave the note: {error}"),
                }
            ));
            return;
        }
    };

    let mut started = None;
    for port in (5178u16..=5197).chain(std::iter::once(0)) {
        match runtime.block_on(async {
            start_server(StartOptions {
                port,
                host: "127.0.0.1".to_string(),
                data_dir: data_dir.clone(),
                desktop: true,
                store: None,
            })
            .await
        }) {
            Ok(server) => {
                started = Some(server);
                break;
            }
            Err(error) => println!("[getwort] port {port} is unavailable ({error}), trying the next one"),
        }
    }
    let Some(server) = started else {
        fail("the engine could not bind a port from 5178 to 5197, nor a random one");
    };

    let url = server.url.clone();
    let shared = server.shared.clone();
    println!("[getwort] engine listening on {url}");
    startup_log(&format!("engine listening on {url}"));

    let engine = shared.clone();
    let settings_handle = shared.clone();
    let window_url = url.clone();

    // Built once, at window creation: the page cannot ask for a refresh, so the
    // UI falls back to the values it already generated when the user rotates a
    // code or a token from inside the app.
    //
    // The escaping and the navigation guard are engine functions, not shell code,
    // because the engine's test suite is the one that runs in CI: this file is
    // only compiled there. `docs/architecture/DESKTOP-BRIDGE.md`.
    // The window loads the bundle Tauri builds from `web/dist`, not the engine's
    // HTTP server: "desktop" used to mean "a browser tab pointed at localhost".
    // The engine's address travels in the script instead.
    let shell_script = getwort_engine::desktop::bootstrap_script(&shared.settings(), &window_url);
    let navigation_base = window_url.clone();

    // Where the window's own state lives: next to the engine's files, so a portable
    // folder carries its window with it.
    let window_dir = instance_dir.clone();

    let app = tauri::Builder::default()
        .manage(ShellState(shared.clone()))
        .manage(EngineOrigin(url.clone()))
        .invoke_handler(tauri::generate_handler![pairing_secrets, api_request])
        .setup(move |app| {
            // The init script is injected into every document this window loads,
            // so the window must never load anything but the app and the engine.
            // Without this guard, one navigation to a remote page would hand that
            // page the API token.
            let guard_base = navigation_base.clone();
            let main_window =
                WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .initialization_script(&shell_script)
                .on_navigation(move |target| {
                    let allowed = getwort_engine::desktop::shell_navigation_allowed(
                        target.as_str(),
                        &guard_base,
                    );
                    if !allowed {
                        startup_log(&format!("refused navigation to {target}"));
                    }
                    allowed
                })
                .title("GetWort")
                .inner_size(1320.0, 860.0)
                .min_inner_size(980.0, 620.0)
                .center()
                .additional_browser_args(&webview_args())
                .build()?;

            // Where the window was last time — or a centred default on a first run.
            restore_window(&main_window, &window_dir);

            // R-06A (dev flag, never in a build anyone ships): start with the
            // window hidden so the desktop end-to-end can prove that a capture
            // brings it back. The window is created, then hidden — the e2e
            // asserts on `document.visibilityState` before and after.
            if std::env::var("GETWORT_START_HIDDEN").map(|value| value == "1").unwrap_or(false) {
                startup_log("GETWORT_START_HIDDEN=1: the window starts hidden");
                let _ = main_window.hide();
            }

            // ------------------------------------------------- close to tray
            // Closing the window hides it; the engine keeps downloading and the
            // tray (or the mini widget) brings it back. Quit lives in the tray.
            let close_to_tray = settings_handle.clone();
            let window_for_event = main_window.clone();
            let remember_dir = window_dir.clone();
            let remember_window_handle = main_window.clone();
            main_window.on_window_event(move |event| {
                match event {
                    WindowEvent::CloseRequested { api, .. } => {
                        remember_window(&remember_window_handle, &remember_dir);
                        if close_to_tray.settings().close_to_tray {
                            api.prevent_close();
                            let _ = window_for_event.hide();
                        }
                    }
                    // The position is only worth remembering if the window moved or
                    // was resized; every other event would be a write for nothing.
                    WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
                        remember_window(&remember_window_handle, &remember_dir);
                    }
                    _ => {}
                }
            });

            // ---------------------------------------------------------- tray
            let show = MenuItem::with_id(app, "show", "Show GetWort", true, Some("CmdOrCtrl+Shift+G"))?;
            let mini = MenuItem::with_id(app, "mini", "Mini speed widget", true, Some("CmdOrCtrl+Shift+M"))?;
            let pause = MenuItem::with_id(app, "pause", "Pause all", true, Some("CmdOrCtrl+Shift+P"))?;
            let resume = MenuItem::with_id(app, "resume", "Resume all", true, Some("CmdOrCtrl+Shift+R"))?;
            let quit = MenuItem::with_id(app, "quit", "Quit GetWort", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &mini, &pause, &resume, &quit])?;

            let actions = engine.clone();
            let widget_url = window_url.clone();

            // The tray must have an icon: without one Windows registers the
            // entry but draws nothing. `bundle.icon` is embedded in the binary,
            // so `default_window_icon()` is the RGBA asset the installers ship.
            let Some(tray_icon) = app.default_window_icon().cloned() else {
                return Err("GetWort has no window icon: add one to bundle.icon in tauri.conf.json".into());
            };

            let tray = TrayIconBuilder::with_id("getwort-tray")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .tooltip("GetWort — download manager")
                .icon(tray_icon)
                .on_menu_event(move |app, event| match event.id().as_ref() {
                    "show" => show_main(app),
                    "mini" => {
                        if let Some(window) = app.get_webview_window("mini") {
                            let _ = window.show();
                            let _ = window.set_focus();
                        } else if let Ok(target) = format!("{widget_url}/?mini=1").parse() {
                            let _ = WebviewWindowBuilder::new(
                                app,
                                "mini",
                                WebviewUrl::External(target),
                            )
                            .title("GetWort")
                            .inner_size(336.0, 148.0)
                            .resizable(false)
                            .decorations(false)
                            .always_on_top(true)
                            .skip_taskbar(true)
                            .build();
                        }
                    }
                    "pause" => actions.pause_all(),
                    "resume" => actions.resume_all(),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_main(tray.app_handle());
                    }
                });

            tray.build(app)?;

            Ok(())
        })
        .build(tauri::generate_context!())
        .unwrap_or_else(|error| fail(&format!("the window could not be created: {error}")));

    // Watch for a second launch's note and bring the window back. A thread, not
    // a timer inside the webview, because the window may be hidden and the
    // webview may be asleep — this has to work when nothing else does.
    let watch_dir = instance_dir.clone();
    let show_handle = app.handle().clone();
    std::thread::spawn(move || {
        let mut seen = show_request_stamp(&watch_dir);
        loop {
            std::thread::sleep(std::time::Duration::from_millis(600));
            let now = show_request_stamp(&watch_dir);
            if now.is_some() && now != seen {
                seen = now;
                startup_log("a second launch asked for the window; showing it");
                show_main(&show_handle);
            }
        }
    });

    // The interface is live, and the page must not have to hold a token to stay
    // live: the shell reads the engine's event stream and re-emits every frame as a
    // Tauri event (`web/src/stream.ts` listens for it). That is the last piece of
    // the credential's journey out of the document — see
    // `docs/architecture/DESKTOP-BRIDGE.md`.
    //
    // Reconnect on both outcomes, and never in a tight loop: an engine that is
    // restarting is not an error the user should have to see, and a shell that
    // hammered a dead port would show up as a busy process in Task Manager.
    let relay_handle = app.handle().clone();
    let relay_origin = url.clone();
    let relay_token = shared.settings().api_token;
    // R-06A: the page has the save dialog, but only the shell can un-hide the
    // window. A capture waiting for "where do you want it?" raises the window
    // once per id — focus is best-effort, the tooltip is the fallback signal,
    // and neither depends on the webview running JavaScript.
    let capture_watch = std::sync::Arc::new(std::sync::Mutex::new(CaptureWatch::default()));
    tauri::async_runtime::spawn(async move {
        loop {
            let emitter = relay_handle.clone();
            let watch = capture_watch.clone();
            let outcome =
                getwort_engine::desktop::relay_events(&relay_origin, &relay_token, move |payload| {
                    if let Some(id) = getwort_engine::desktop::capture_waiting_id(payload) {
                        let first = watch.lock().map(|mut state| state.record_waiting(&id)).unwrap_or(false);
                        if first {
                            startup_log(&format!(
                                "a capture {id} is waiting for a folder; showing the window"
                            ));
                            show_main(&emitter);
                            set_tray_attention(&emitter, true);
                        }
                    } else if let Some(id) = getwort_engine::desktop::capture_resolved_id(payload) {
                        let cleared = watch.lock().map(|mut state| state.record_resolved(&id)).unwrap_or(false);
                        if cleared {
                            set_tray_attention(&emitter, false);
                        }
                    }
                    let _ = emitter.emit(EVENT_CHANNEL, payload.to_string());
                })
                .await;
            if let Err(error) = outcome {
                startup_log(&format!("the event stream stopped: {error}"));
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
    });

    app.run(move |handle, event| {
        if let tauri::RunEvent::ExitRequested { .. } = event {
            shared.save();
        }
        // The window exists but may start hidden behind another app.
        if let tauri::RunEvent::Ready = event {
            show_main(handle);
        }
    });
}
