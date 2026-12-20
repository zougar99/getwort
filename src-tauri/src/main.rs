// GetWort desktop shell: start the Rust engine on a free loopback port and
// point a native webview window at it. No Node, no bundled Chromium.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use getwort_engine::{start_server, StartOptions};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

fn main() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("could not start the async runtime");

    let server = runtime
        .block_on(async {
            start_server(StartOptions {
                port: 0,
                host: "127.0.0.1".to_string(),
                data_dir: None,
                desktop: true,
            })
            .await
        })
        .expect("could not start the GetWort engine");

    let url = server.url.clone();
    let shared = server.shared.clone();
    println!("[getwort] engine listening on {url}");

    let engine = shared.clone();
    let window_url = url.clone();

    let app = tauri::Builder::default()
        .setup(move |app| {
            let parsed: tauri::Url = window_url.parse()?;
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(parsed))
                .title("GetWort")
                .inner_size(1320.0, 860.0)
                .min_inner_size(980.0, 620.0)
                .center()
                .build()?;

            // ---------------------------------------------------------- tray
            let show = MenuItem::with_id(app, "show", "Show GetWort", true, Some("CmdOrCtrl+Shift+G"))?;
            let mini = MenuItem::with_id(app, "mini", "Mini speed widget", true, Some("CmdOrCtrl+Shift+M"))?;
            let pause = MenuItem::with_id(app, "pause", "Pause all", true, Some("CmdOrCtrl+Shift+P"))?;
            let resume = MenuItem::with_id(app, "resume", "Resume all", true, Some("CmdOrCtrl+Shift+R"))?;
            let quit = MenuItem::with_id(app, "quit", "Quit GetWort", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &mini, &pause, &resume, &quit])?;

            let actions = engine.clone();
            let widget_url = window_url.clone();

            let mut tray = TrayIconBuilder::with_id("getwort-tray")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .tooltip("GetWort")
                .on_menu_event(move |app, event| match event.id().as_ref() {
                    "show" => {
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.unminimize();
                            let _ = window.set_focus();
                        }
                    }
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
                        let app = tray.app_handle();
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                });

            if let Some(icon) = app.default_window_icon().cloned() {
                tray = tray.icon(icon);
            }
            tray.build(app)?;

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building the GetWort window");

    app.run(move |_handle, event| {
        if let tauri::RunEvent::ExitRequested { .. } = event {
            shared.save();
        }
    });
}
