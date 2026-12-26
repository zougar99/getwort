use getwort_engine::{start_server, StartOptions};

fn main() -> anyhow::Result<()> {
    // One program, one job: serve HTTP. The browser's pipe lives in its own
    // executable (`getwort-host`, `host/`), so a manifest can never point a
    // browser at the server by accident, and `--native-messaging` no longer
    // exists here.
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
