use getwort_engine::{start_server, StartOptions};

fn main() -> anyhow::Result<()> {
    // Two modes that never start a server: the browser's native messaging pipe,
    // and the installer that tells the browser the pipe exists.
    let mut args = std::env::args().skip(1);
    let mode = args.next();
    match mode.as_deref() {
        Some("--native-messaging") => {
            // Chrome appends the calling origin as an argument; nothing to parse.
            return getwort_engine::native::run_stdio();
        }
        Some("--install-native-host") => {
            let extension_id = args.next().unwrap_or_default();
            let report = getwort_engine::native::install(&extension_id)?;
            println!("  {} manifest(s) written for {}", report.written.len(), report.host);
            println!("  Firefox matches the add-on id: {}", report.firefox_id);
            for path in &report.written {
                println!("  · {path}");
            }
            for failure in &report.failed {
                eprintln!("  ! {failure}");
            }
            println!("  restart the browser to pick the host up");
            return Ok(());
        }
        Some("--doctor") => {
            // One command, one report, no logs to read. Every line is a link in
            // the chain the extension needs, in the order it breaks.
            let status = getwort_engine::native::status();
            println!("GetWort {}", env!("CARGO_PKG_VERSION"));
            println!("  host        {}", status.host);
            println!("  binary      {}", status.binary);
            println!("  firefox id  {}", status.firefox_id);
            println!(
                "  app         {}",
                status.app.as_deref().unwrap_or("not found — the host cannot start it")
            );
            println!(
                "  listening   {}",
                status
                    .listening
                    .map(|port| format!("127.0.0.1:{port}"))
                    .unwrap_or_else(|| "nothing — the app is not running".to_string())
            );
            println!(
                "  manifests   {} of {} written",
                status.installed.len(),
                status.manifests.len()
            );
            // The torrent sidecar needs a Node on this machine; say so here
            // rather than at the first magnet link.
            println!(
                "  node        {}",
                match getwort_engine::torrent::node_path() {
                    Some(path) => path.to_string_lossy().to_string(),
                    None => "not found — torrents need Node.js (or GETWORT_NODE)".to_string(),
                }
            );
            println!(
                "  torrent     {}",
                match getwort_engine::torrent::script_path() {
                    Some(path) => path.to_string_lossy().to_string(),
                    None => "sidecar/torrent.mjs not found".to_string(),
                }
            );
            if status.problems.is_empty() {
                println!("  problems    none");
            } else {
                for problem in &status.problems {
                    println!("  ! {problem}");
                }
            }
            return Ok(());
        }
        Some("--fix-native-host") => {
            let done = getwort_engine::native::ensure();
            if done.is_empty() {
                println!("  nothing to repair: every manifest already matches this build");
            } else {
                for line in done {
                    println!("  {line}");
                }
            }
            println!("  restart the browser so it reads them again");
            return Ok(());
        }
        Some("--native-status") => {
            let status = getwort_engine::native::status();
            println!("{}", serde_json::to_string_pretty(&status)?);
            return Ok(());
        }
        _ => {}
    }

    // Only the server mode needs a reactor: the native-messaging loop owns its
    // own (and starting one inside another would panic).
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(serve())
}

async fn serve() -> anyhow::Result<()> {
    let port = std::env::var("GETWORT_PORT")
        .or_else(|_| std::env::var("PORT"))
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(5178);
    let host = std::env::var("GETWORT_HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let data_dir = std::env::var("GETWORT_DATA_DIR")
        .ok()
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from);

    let server = start_server(StartOptions {
        port,
        host,
        data_dir,
        desktop: false,
        store: None,
    })
    .await?;

    let settings = server.shared.settings();
    println!();
    println!("  GetWort — Rust engine {}", env!("CARGO_PKG_VERSION"));
    println!("  ──────────────────────────────────────");
    println!("  UI + API   {}", server.url);
    println!("  Data       {}", server.shared.data_dir.display());
    println!("  Downloads  {}", settings.download_dir);
    println!();
    println!("  Press Ctrl+C to stop.");
    println!();

    tokio::signal::ctrl_c().await?;
    server.shared.save();
    Ok(())
}
