// GetWort desktop shell: start the Rust engine on a free loopback port and
// point a native webview window at it. No Node, no bundled Chromium.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use getwort_engine::{start_server, StartOptions};
use tauri::{WebviewUrl, WebviewWindowBuilder};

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

    let app = tauri::Builder::default()
        .setup(move |app| {
            let parsed: tauri::Url = url.parse()?;
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(parsed))
                .title("GetWort")
                .inner_size(1320.0, 860.0)
                .min_inner_size(980.0, 620.0)
                .center()
                .build()?;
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
