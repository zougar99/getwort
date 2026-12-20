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

fn usage() -> &'static str {
    "getwort — talk to a running GetWort engine

USAGE
  getwort add <url>... [--dir PATH] [--name NAME] [--limit MB] [--priority 0-2] [--paused]
  getwort list [--failed|--active|--done]
  getwort pause <id|all>          resume <id|all>
  getwort remove <id> [--file]    stats
  getwort turbo <minutes|off>     logs [n]
  getwort check <url>

ENV
  GETWORT_PORT   engine port (default 5178)
  GETWORT_HOST   defaults to 127.0.0.1
  GETWORT_TOKEN  API token, when the engine requires one"
}

fn token() -> Option<String> {
    std::env::var("GETWORT_TOKEN")
        .ok()
        .filter(|value| !value.trim().is_empty())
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
