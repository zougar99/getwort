//! `getwort` — a tiny command-line client for a running engine.
//!
//! Handy on a server: `getwort add https://… --dir /srv/media --limit 5`.
//! Everything goes through the same local REST API the UI uses, so a headless
//! engine and the desktop app behave identically.

use std::process::ExitCode;

use serde_json::{json, Value};

fn port() -> u16 {
    std::env::var("GETWORT_PORT")
        .or_else(|_| std::env::var("PORT"))
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(5178)
}

/// Percent-encode what has to be encoded in a query value, and nothing else.
fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        let keep = byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'_' | b'.' | b'~' | b'/' | b':' | b'?' | b'=' | b'&' | b'#' | b'+');
        if keep {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn usage() -> &'static str {
    "getwort — talk to a running GetWort engine

USAGE
  getwort add <url>... [--dir PATH] [--name NAME] [--limit MB] [--priority 0-2] [--paused]
  getwort list [--failed|--active|--done]
  getwort pause <id|all>          resume <id|all>
  getwort remove <id> [--file]    stats
  getwort turbo <minutes|off>     logs [n]
  getwort check <url>
  getwort mux <video> <audio> [--out PATH] [--container EXT]
  getwort lan [status|start --pin 123456|stop]   # receive from a phone (LocalSend)
  getwort torrent <magnet|file.torrent> [--dir PATH] | status | stop
  getwort lan send <file>... --to HOST[:PORT] [--pin 123456]
  getwort video <page-url> [--format ID | --audio] [--dir PATH] [--dry]
  getwort hf <owner/repo|hf:owner/repo/file> [--path FILE] [--dir PATH] [--dry]
  getwort mcp                    # Model Context Protocol server on stdin/stdout

ENV
  GETWORT_PORT   engine port (default 5178)
  GETWORT_HOST   defaults to 127.0.0.1
  GETWORT_TOKEN  API token, when the engine requires one (wins over the file)
  GETWORT_DATA_DIR  where the engine keeps state.json and api_token"
}

/// `GETWORT_TOKEN` wins, because that is what the documentation said before the
/// file existed and what every container sets; the 0600 file the engine writes is
/// the source when the variable is unset.
///
/// The resolution is a pure function so the order can be tested without touching
/// the process environment of a test binary.
fn resolve_token(env: Option<String>, file: Option<String>) -> Option<String> {
    let env = env
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    env.or(file)
}

fn token() -> Option<String> {
    let from_env = std::env::var("GETWORT_TOKEN").ok();
    let from_file = getwort_engine::store::read_token(&getwort_engine::config::data_dir());
    resolve_token(from_env, from_file)
}

fn base() -> String {
    let host = std::env::var("GETWORT_HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    format!("http://{host}:{}", port())
}

async fn call(method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
    let client = reqwest::Client::new();
    let mut request = match method {
        "POST" => client.post(format!("{}{path}", base())),
        "PATCH" => client.patch(format!("{}{path}", base())),
        "DELETE" => client.delete(format!("{}{path}", base())),
        _ => client.get(format!("{}{path}", base())),
    };
    if let Some(token) = token() {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    if let Some(body) = body {
        // reqwest's `json` feature is not enabled in this crate, and the body is
        // already serde_json — send it as-is.
        request = request
            .header("content-type", "application/json")
            .body(body.to_string());
    }
    let response = request
        .send()
        .await
        .map_err(|error| format!("cannot reach the engine on {}: {error}", base()))?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        let message = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|value| value.get("error").and_then(|error| error.as_str()).map(str::to_string))
            .unwrap_or(text);
        return Err(format!("{status}: {message}"));
    }
    Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
}

fn human(bytes: f64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes.max(0.0);
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn print_hf_file(row: &Value) {
    let path = row.get("path").and_then(Value::as_str).unwrap_or("?");
    let size = row.get("size").and_then(Value::as_f64).unwrap_or(0.0);
    let verified = if row.get("sha256").and_then(Value::as_str).is_some() {
        "  sha256"
    } else {
        ""
    };
    println!("  {:>10}  {}{}", human(size), path, verified);
}

fn print_download(row: &Value) {
    let name = row.get("fileName").and_then(Value::as_str).unwrap_or("—");
    let status = row.get("status").and_then(Value::as_str).unwrap_or("?");
    let size = row.get("size").and_then(Value::as_f64).unwrap_or(0.0);
    let done = row.get("downloaded").and_then(Value::as_f64).unwrap_or(0.0);
    let percent = if size > 0.0 { done / size * 100.0 } else { 0.0 };
    let speed = row.get("speed").and_then(Value::as_f64).unwrap_or(0.0);
    println!(
        "{:<12} {:>6.1}%  {:>10}  {:>10}/s  {}",
        status,
        percent,
        human(size),
        human(speed),
        name
    );
}

async fn run(args: Vec<String>) -> Result<(), String> {
    let Some(command) = args.first().map(String::as_str) else {
        println!("{}", usage());
        return Ok(());
    };

    match command {
        "-h" | "--help" | "help" => {
            println!("{}", usage());
        }
        "add" => {
            let mut urls: Vec<String> = Vec::new();
            let mut dir: Option<String> = None;
            let mut name: Option<String> = None;
            let mut limit: Option<u64> = None;
            let mut priority: Option<u8> = None;
            let mut start = true;
            let mut index = 1;
            while index < args.len() {
                match args[index].as_str() {
                    "--dir" => {
                        dir = args.get(index + 1).cloned();
                        index += 2;
                    }
                    "--name" => {
                        name = args.get(index + 1).cloned();
                        index += 2;
                    }
                    "--limit" => {
                        limit = args
                            .get(index + 1)
                            .and_then(|value| value.parse::<f64>().ok())
                            .map(|mb| (mb * 1024.0 * 1024.0) as u64);
                        index += 2;
                    }
                    "--priority" => {
                        priority = args.get(index + 1).and_then(|value| value.parse().ok());
                        index += 2;
                    }
                    "--paused" => {
                        start = false;
                        index += 1;
                    }
                    other => {
                        urls.push(other.to_string());
                        index += 1;
                    }
                }
            }
            if urls.is_empty() {
                return Err("add needs at least one URL".to_string());
            }
            let body = json!({
                "urls": urls,
                "dir": dir,
                "fileName": name,
                "limit": limit,
                "priority": priority,
                "start": start,
            });
            let result = call("POST", "/api/downloads", Some(body)).await?;
            let added = result.get("added").and_then(Value::as_array).cloned().unwrap_or_default();
            for row in &added {
                print_download(row);
            }
            if let Some(errors) = result.get("errors").and_then(Value::as_array) {
                for error in errors {
                    eprintln!("skipped {}: {}", error["url"], error["error"]);
                }
            }
            if added.is_empty() {
                return Err("nothing was added".to_string());
            }
        }
        "hf" => {
            // A model repository: list it, then queue one file.
            let mut input = String::new();
            let mut path: Option<String> = None;
            let mut dir: Option<String> = None;
            let mut dry = false;
            let mut index = 1;
            while index < args.len() {
                match args[index].as_str() {
                    "--path" | "-p" => {
                        path = args.get(index + 1).cloned();
                        index += 2;
                    }
                    "--dir" => {
                        dir = args.get(index + 1).cloned();
                        index += 2;
                    }
                    "--dry" => {
                        dry = true;
                        index += 1;
                    }
                    other => {
                        input = other.to_string();
                        index += 1;
                    }
                }
            }
            if input.is_empty() {
                return Err("hf needs a repository (`owner/name`) or a link".to_string());
            }
            let listing = call("GET", &format!("/api/hf?input={}", encode(&input)), None).await?;
            let repo = listing
                .get("repo")
                .and_then(Value::as_str)
                .unwrap_or("?")
                .to_string();
            let revision = listing
                .get("revision")
                .and_then(Value::as_str)
                .unwrap_or("main");
            if dry {
                println!("{repo} @ {revision}");
                match listing.get("file").filter(|value| value.is_object()) {
                    Some(file) => print_hf_file(file),
                    None => {
                        for row in listing
                            .get("files")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default()
                        {
                            print_hf_file(&row);
                        }
                    }
                }
                return Ok(());
            }
            if path.is_none() && listing.get("file").is_none() {
                return Err(
                    "Which file? Pass --path <file> (run with --dry to see the list)".to_string(),
                );
            }
            let result = call(
                "POST",
                "/api/hf/add",
                Some(json!({ "input": input, "path": path, "dir": dir })),
            )
            .await?;
            if let Some(row) = result.get("download") {
                print_download(row);
            }
            if let Some(resolved) = result.get("resolved") {
                println!(
                    "{} · {}{}",
                    resolved.get("path").and_then(Value::as_str).unwrap_or("?"),
                    human(resolved.get("size").and_then(Value::as_f64).unwrap_or(0.0)),
                    if resolved.get("sha256").and_then(Value::as_str).is_some() {
                        " · sha256 published"
                    } else {
                        ""
                    }
                );
            }
        }
        "mcp" => {
            // Model Context Protocol over stdio: an agent's way in. Every tool
            // is a REST call the UI already makes.
            use std::io::{BufRead, Write};
            let rest = getwort_engine::mcp::Rest::new(base(), token());
            let mut server = getwort_engine::mcp::Server::new(rest, env!("CARGO_PKG_VERSION"));
            let stdin = std::io::stdin();
            let mut stdout = std::io::stdout();
            for line in stdin.lock().lines() {
                let Ok(line) = line else {
                    break;
                };
                if let Some(answer) = server.handle_line(&line).await {
                    let _ = writeln!(stdout, "{answer}");
                    let _ = stdout.flush();
                }
            }
        }
        "video" => {
            // A page, not a file: yt-dlp resolves it, the engine downloads it.
            let mut url = String::new();
            let mut format: Option<String> = None;
            let mut mode = "video";
            let mut dir: Option<String> = None;
            let mut dry = false;
            let mut index = 1;
            while index < args.len() {
                match args[index].as_str() {
                    "--format" | "-f" => {
                        format = args.get(index + 1).cloned();
                        index += 2;
                    }
                    "--audio" => {
                        mode = "audio";
                        index += 1;
                    }
                    "--dir" => {
                        dir = args.get(index + 1).cloned();
                        index += 2;
                    }
                    "--dry" => {
                        dry = true;
                        index += 1;
                    }
                    other => {
                        url = other.to_string();
                        index += 1;
                    }
                }
            }
            if url.is_empty() {
                return Err("video needs a page URL".to_string());
            }
            let probe = call(
                "GET",
                &format!("/api/video?url={}", encode(&url)),
                None,
            )
            .await?;
            if probe.get("available").and_then(Value::as_bool) != Some(true) {
                return Err(probe
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("yt-dlp is not available")
                    .to_string());
            }
            let info = probe.get("info").cloned().unwrap_or(Value::Null);
            if let Some(error) = probe.get("error").and_then(Value::as_str) {
                return Err(error.to_string());
            }
            let title = info.get("title").and_then(Value::as_str).unwrap_or("video");
            let formats = info
                .get("formats")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if formats.is_empty() {
                return Err("no downloadable format".to_string());
            }
            match &format {
                Some(chosen) if !formats.iter().any(|row| row["id"] == chosen.as_str()) => {
                    return Err(format!("`{chosen}` is not one of the offered formats"))
                }
                _ => {}
            }
            if dry {
                println!("{title}");
                for row in &formats {
                    println!(
                        "  {:<10} {:<8} {:>10}  {}",
                        row.get("id").and_then(Value::as_str).unwrap_or("?"),
                        row.get("label").and_then(Value::as_str).unwrap_or(""),
                        human(row.get("filesize").and_then(Value::as_f64).unwrap_or(0.0)),
                        row.get("kind").and_then(Value::as_str).unwrap_or(""),
                    );
                }
                return Ok(());
            }
            let result = call(
                "POST",
                "/api/video/add",
                Some(json!({ "url": url, "formatId": format, "mode": mode, "dir": dir })),
            )
            .await?;
            if let Some(row) = result.get("download") {
                print_download(row);
            }
            if let Some(resolved) = result.get("resolved") {
                println!(
                    "{} → format {}",
                    resolved.get("fileName").and_then(Value::as_str).unwrap_or("?"),
                    resolved.get("formatId").and_then(Value::as_str).unwrap_or("?")
                );
            }
        }
        "list" => {
            let filter = args.get(1).map(String::as_str).unwrap_or("");
            let result = call("GET", "/api/downloads", None).await?;
            let rows = result.get("downloads").and_then(Value::as_array).cloned().unwrap_or_default();
            for row in rows {
                let status = row.get("status").and_then(Value::as_str).unwrap_or("");
                let keep = match filter {
                    "--failed" => status == "failed",
                    "--active" => status == "downloading" || status == "probing",
                    "--done" => status == "completed",
                    _ => true,
                };
                if keep {
                    print_download(&row);
                }
            }
        }
        "pause" | "resume" => {
            let target = args.get(1).ok_or("give a download id, or `all`")?;
            if target == "all" {
                let action = if command == "pause" { "pause-all" } else { "resume-all" };
                call("POST", "/api/downloads/actions", Some(json!({ "action": action }))).await?;
                println!("{command}d every download");
            } else {
                call(
                    "POST",
                    &format!("/api/downloads/{target}/action"),
                    Some(json!({ "action": command })),
                )
                .await?;
                println!("{command}d {target}");
            }
        }
        "remove" => {
            let id = args.get(1).ok_or("remove needs a download id")?;
            let file = args.iter().any(|arg| arg == "--file");
            call("DELETE", &format!("/api/downloads/{id}?file={}", u8::from(file)), None).await?;
            println!("removed {id}");
        }
        "stats" => {
            let result = call("GET", "/api/stats", None).await?;
            let stats = result.get("stats").cloned().unwrap_or(Value::Null);
            println!(
                "active {} · queued {} · done {} · failed {} · {} total · {}/s",
                stats["active"],
                stats["queued"],
                stats["completed"],
                stats["failed"],
                human(stats["allTimeDownloaded"].as_f64().unwrap_or(0.0)),
                human(stats["currentSpeed"].as_f64().unwrap_or(0.0))
            );
        }
        "turbo" => {
            let value = args.get(1).map(String::as_str).unwrap_or("30");
            let minutes: u64 = if value == "off" { 0 } else { value.parse().map_err(|_| "minutes?")? };
            call("POST", "/api/turbo", Some(json!({ "minutes": minutes }))).await?;
            println!("{}", if minutes == 0 { "turbo off".to_string() } else { format!("turbo for {minutes} min") });
        }
        "logs" => {
            let count = args.get(1).and_then(|value| value.parse::<usize>().ok()).unwrap_or(15);
            let result = call("GET", "/api/logs", None).await?;
            let rows = result.get("logs").and_then(Value::as_array).cloned().unwrap_or_default();
            for row in rows.iter().rev().take(count) {
                println!(
                    "[{}] {}",
                    row.get("level").and_then(Value::as_str).unwrap_or("info"),
                    row.get("message").and_then(Value::as_str).unwrap_or("")
                );
            }
        }
        "mux" => {
            // Combine a split video: the page gave 1080p as two files, or the
            // audio of one and the picture of another.
            let mut video = None;
            let mut audio = None;
            let mut out = None;
            let mut container = None;
            let mut index = 1;
            while index < args.len() {
                match args[index].as_str() {
                    "--out" => {
                        out = args.get(index + 1).cloned();
                        index += 2;
                    }
                    "--container" => {
                        container = args.get(index + 1).cloned();
                        index += 2;
                    }
                    other if video.is_none() => {
                        video = Some(other.to_string());
                        index += 1;
                    }
                    other => {
                        audio = Some(other.to_string());
                        index += 1;
                    }
                }
            }
            let (Some(video), Some(audio)) = (video, audio) else {
                return Err("mux needs two files: getwort mux <video> <audio> [--out PATH]".to_string());
            };
            let body = json!({
                "video": video,
                "audio": audio,
                "out": out,
                "container": container,
            });
            let result = call("POST", "/api/tools/mux", Some(body)).await?;
            println!(
                "{} -> {} ({} bytes)",
                video,
                result.get("out").and_then(|value| value.as_str()).unwrap_or("?"),
                result.get("bytes").and_then(|value| value.as_u64()).unwrap_or(0)
            );
        }
        "lan" => {
            // Receiving from a phone: LocalSend protocol, unencrypted mode.
            let action = args.get(1).map(String::as_str).unwrap_or("status");
            match action {
                "status" => {
                    let result = call("GET", "/api/lan", None).await?;
                    println!("{}", serde_json::to_string_pretty(&result).unwrap_or_default());
                }
                "start" => {
                    let mut body = json!({});
                    let mut index = 2;
                    while index < args.len() {
                        match args[index].as_str() {
                            "--pin" => {
                                body["pin"] = json!(args.get(index + 1).cloned().unwrap_or_default());
                                index += 2;
                            }
                            "--port" => {
                                body["port"] = json!(args
                                    .get(index + 1)
                                    .and_then(|value| value.parse::<u16>().ok())
                                    .unwrap_or(53317));
                                index += 2;
                            }
                            "--dir" => {
                                body["dir"] = json!(args.get(index + 1).cloned().unwrap_or_default());
                                index += 2;
                            }
                            "--alias" => {
                                body["alias"] = json!(args.get(index + 1).cloned().unwrap_or_default());
                                index += 2;
                            }
                            _ => index += 1,
                        }
                    }
                    let result = call("POST", "/api/lan/start", Some(body)).await?;
                    println!("{}", serde_json::to_string_pretty(&result).unwrap_or_default());
                    if result.get("pin") == Some(&json!(false)) {
                        println!("  no PIN: anyone on this network who sees the device can send a file");
                    }
                }
                "stop" => {
                    let result = call("POST", "/api/lan/stop", None).await?;
                    println!("{}", serde_json::to_string_pretty(&result).unwrap_or_default());
                }
                "send" => {
                    // The other direction: a finished file goes to a phone that
                    // is running LocalSend, over the same protocol.
                    let mut to = None;
                    let mut pin = None;
                    let mut files: Vec<String> = Vec::new();
                    let mut index = 2;
                    while index < args.len() {
                        match args[index].as_str() {
                            "--to" => {
                                to = args.get(index + 1).cloned();
                                index += 2;
                            }
                            "--pin" => {
                                pin = args.get(index + 1).cloned();
                                index += 2;
                            }
                            other => {
                                files.push(other.to_string());
                                index += 1;
                            }
                        }
                    }
                    let Some(to) = to else {
                        return Err("lan send needs --to <host[:port]>".to_string());
                    };
                    if files.is_empty() {
                        return Err("lan send needs at least one file".to_string());
                    }
                    let body = json!({ "to": to, "pin": pin, "files": files });
                    let result = call("POST", "/api/lan/send", Some(body)).await?;
                    println!(
                        "sent {} file(s) to {}",
                        result.get("sent").and_then(|value| value.as_u64()).unwrap_or(0),
                        result.get("target").and_then(|value| value.as_str()).unwrap_or("?")
                    );
                }
                other => return Err(format!("lan {other}: use status, start or stop")),
            }
        }
        "torrent" => {
            // One at a time, like `lan`: start, watch, stop.
            let action = args.get(1).map(String::as_str).unwrap_or("status");
            match action {
                "status" => {
                    let result = call("GET", "/api/torrent", None).await?;
                    println!("{}", serde_json::to_string_pretty(&result).unwrap_or_default());
                }
                "stop" => {
                    let result = call("DELETE", "/api/torrent", None).await?;
                    println!("{}", serde_json::to_string_pretty(&result).unwrap_or_default());
                }
                other => {
                    let mut dir = None;
                    let mut index = 1;
                    let mut source = None;
                    while index < args.len() {
                        match args[index].as_str() {
                            "--dir" => {
                                dir = args.get(index + 1).cloned();
                                index += 2;
                            }
                            value if source.is_none() => {
                                source = Some(value.to_string());
                                index += 1;
                            }
                            _ => index += 1,
                        }
                    }
                    let Some(source) = source else {
                        return Err(format!(
                            "torrent {other}: give a magnet link or a .torrent file"
                        ));
                    };
                    let body = json!({ "source": source, "dir": dir });
                    let result = call("POST", "/api/torrent", Some(body)).await?;
                    println!("{}", serde_json::to_string_pretty(&result).unwrap_or_default());
                }
            }
        }
        "check" => {
            let url = args.get(1).ok_or("check needs a URL")?;
            let result = call("POST", "/api/tools/check", Some(json!({ "url": url }))).await?;
            println!(
                "{} · {} · {} ms · {}",
                result.get("status").and_then(Value::as_i64).unwrap_or(0),
                human(result.get("size").and_then(Value::as_f64).unwrap_or(0.0)),
                result.get("ms").and_then(Value::as_i64).unwrap_or(0),
                if result.get("resumable").and_then(Value::as_bool).unwrap_or(false) {
                    "resumable"
                } else {
                    "single stream"
                }
            );
        }
        other => return Err(format!("unknown command `{other}` — try `getwort help`")),
    }
    Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(args).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("getwort: {message}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::resolve_token;

    #[test]
    fn the_environment_wins_over_the_file() {
        assert_eq!(
            resolve_token(Some("from-env".into()), Some("from-file".into())).as_deref(),
            Some("from-env")
        );
    }

    #[test]
    fn a_blank_variable_falls_through_to_the_file() {
        // `GETWORT_TOKEN=""` is what a shell leaves behind after `unset`-less
        // cleanup, and it must not shadow a token the engine wrote.
        assert_eq!(
            resolve_token(Some("   ".into()), Some("from-file".into())).as_deref(),
            Some("from-file")
        );
        assert_eq!(resolve_token(None, Some("from-file".into())).as_deref(), Some("from-file"));
        assert_eq!(resolve_token(None, None), None);
    }

    #[test]
    fn the_token_is_trimmed_before_it_is_used() {
        // A file read with a trailing newline is the normal case.
        assert_eq!(
            resolve_token(Some("  abc123\n".into()), None).as_deref(),
            Some("abc123")
        );
    }
}
