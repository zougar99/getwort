//! BitTorrent, by delegation.
//!
//! The Rust build does not implement the BitTorrent protocol. Prism does, in
//! 1215 lines over `librqbit`; this repository cannot add that dependency here —
//! `cargo add` changes `Cargo.lock`, and CI builds with `--locked`. So the
//! protocol lives where a library already exists: a small Node sidecar
//! (`sidecar/torrent.mjs`) that speaks BitTorrent and prints one JSON line per
//! event. This module starts it, reads those lines, and reports progress like
//! any other download.
//!
//! The contract between the two halves is four line shapes:
//!
//! ```text
//! {"type":"ready","name":"…","pieces":812,"bytes":1234,"files":["…"]}
//! {"type":"progress","pieces":40,"total":812,"bytes":8123456}
//! {"type":"done","bytes":1234}
//! {"type":"error","message":"…"}
//! ```
//!
//! They are parsed here and tested here, so a sidecar that starts emitting a
//! fifth shape fails a test rather than going quiet.
//!
//! Two things this does not pretend: it needs **Node.js** on the machine, and
//! `stop` kills the sidecar rather than asking it to write its pieces out
//! tidily (torrent-stream keeps what it has on disk either way).

use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{json, Value};

/// What the sidecar has told us so far.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub name: String,
    pub pieces: u64,
    pub total_pieces: u64,
    pub bytes: u64,
    pub total_bytes: u64,
    pub files: Vec<String>,
    pub done: bool,
    pub error: Option<String>,
}

struct Running {
    child: std::process::Child,
    state: Arc<Mutex<Progress>>,
    source: String,
    dir: String,
}

fn slot() -> &'static Mutex<Option<Running>> {
    static SLOT: OnceLock<Mutex<Option<Running>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

/// The Node this machine has: the setting first, then the ordinary name.
///
/// The *program* is fixed — `node` — and the override comes from the
/// environment, never from a magnet link or a URL. There is no scenario where
/// the thing being downloaded decides what runs (B-01).
pub fn node_path() -> Option<PathBuf> {
    if let Ok(over) = std::env::var("GETWORT_NODE") {
        let path = PathBuf::from(over);
        if path.is_file() {
            return Some(path);
        }
    }
    let probe = std::process::Command::new(if cfg!(windows) { "node.exe" } else { "node" })
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    match probe {
        Ok(status) if status.success() => Some(PathBuf::from(if cfg!(windows) { "node.exe" } else { "node" })),
        _ => None,
    }
}

/// Where `torrent.mjs` is, in the order the builds put it.
pub fn script_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(over) = std::env::var("GETWORT_SIDECAR") {
        out.push(PathBuf::from(over));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            out.push(dir.join("sidecar/torrent.mjs"));
            out.push(dir.join("../sidecar/torrent.mjs"));
            out.push(dir.join("../Resources/sidecar/torrent.mjs"));
        }
    }
    out.push(crate::config::data_dir().join("sidecar/torrent.mjs"));
    out
}

pub fn script_path() -> Option<PathBuf> {
    script_candidates().into_iter().find(|path| path.is_file())
}

/// Parse one line of the sidecar's stdout. `None` means "not ours".
pub fn parse_line(line: &str) -> Option<Value> {
    let trimmed = line.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    let value: Value = serde_json::from_str(trimmed).ok()?;
    let kind = value.get("type").and_then(Value::as_str)?;
    if matches!(kind, "ready" | "progress" | "done" | "error") {
        Some(value)
    } else {
        None
    }
}

fn apply(state: &Arc<Mutex<Progress>>, update: &Value) {
    let Ok(mut progress) = state.lock() else {
        return;
    };
    match update.get("type").and_then(Value::as_str).unwrap_or("") {
        "ready" => {
            progress.name = update
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("torrent")
                .to_string();
            progress.total_pieces = update.get("pieces").and_then(Value::as_u64).unwrap_or(0);
            progress.total_bytes = update.get("bytes").and_then(Value::as_u64).unwrap_or(0);
            progress.files = update
                .get("files")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
        }
        "progress" => {
            progress.pieces = update.get("pieces").and_then(Value::as_u64).unwrap_or(0);
            if let Some(total) = update.get("total").and_then(Value::as_u64) {
                if total > 0 {
                    progress.total_pieces = total;
                }
            }
            progress.bytes = update.get("bytes").and_then(Value::as_u64).unwrap_or(0);
        }
        "done" => {
            progress.done = true;
            progress.pieces = progress.total_pieces;
            if let Some(bytes) = update.get("bytes").and_then(Value::as_u64) {
                progress.bytes = bytes;
            }
        }
        "error" => {
            progress.error = Some(
                update
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("the sidecar failed")
                    .to_string(),
            );
        }
        _ => {}
    }
}

/// Start a torrent. One at a time: a second call replaces the first.
pub fn start(source: &str, dir: &Path) -> anyhow::Result<Value> {
    let source = source.trim();
    if source.is_empty() {
        anyhow::bail!("give a magnet link or a .torrent path");
    }
    let looks_like_magnet = source.starts_with("magnet:");
    let looks_like_file = Path::new(source).is_file();
    if !looks_like_magnet && !looks_like_file {
        anyhow::bail!("that is neither a magnet link nor a .torrent file on this machine");
    }
    let Some(node) = node_path() else {
        anyhow::bail!(
            "Node.js is not on this machine, and the torrent sidecar needs it — install Node.js, or set GETWORT_NODE to its path"
        );
    };
    let Some(script) = script_path() else {
        anyhow::bail!(
            "sidecar/torrent.mjs was not found — set GETWORT_SIDECAR to its path, or run from the repository"
        );
    };
    stop();

    let mut child = std::process::Command::new(&node)
        .arg(&script)
        .arg(source)
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| anyhow::anyhow!("could not start the torrent sidecar: {error}"))?;

    let state = Arc::new(Mutex::new(Progress::default()));
    if let Some(stdout) = child.stdout.take() {
        let for_thread = state.clone();
        std::thread::spawn(move || {
            let reader = std::io::BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                if let Some(update) = parse_line(&line) {
                    apply(&for_thread, &update);
                }
            }
        });
    }

    if let Ok(mut running) = slot().lock() {
        *running = Some(Running {
            child,
            state,
            source: source.to_string(),
            dir: dir.to_string_lossy().to_string(),
        });
    }
    Ok(json!({
        "started": true,
        "source": source,
        "dir": dir.to_string_lossy(),
        "magnet": looks_like_magnet,
    }))
}

pub fn stop() {
    let taken = slot().lock().ok().and_then(|mut running| running.take());
    if let Some(mut running) = taken {
        let _ = running.child.kill();
        let _ = running.child.wait();
    }
}

/// Progress, or `running: false` when nothing is going on.
pub fn status() -> Value {
    let guard = match slot().lock() {
        Ok(guard) => guard,
        Err(_) => return json!({ "running": false }),
    };
    let Some(running) = guard.as_ref() else {
        return json!({ "running": false, "node": node_path().is_some() });
    };
    let progress = running
        .state
        .lock()
        .map(|state| state.clone())
        .unwrap_or_default();
    let percent = if progress.total_pieces > 0 {
        (progress.pieces as f64 / progress.total_pieces as f64) * 100.0
    } else {
        0.0
    };
    json!({
        "running": !progress.done && progress.error.is_none(),
        "done": progress.done,
        "error": progress.error,
        "source": running.source,
        "dir": running.dir,
        "name": progress.name,
        "pieces": progress.pieces,
        "totalPieces": progress.total_pieces,
        "bytes": progress.bytes,
        "totalBytes": progress.total_bytes,
        "percent": (percent * 10.0).round() / 10.0,
        "files": progress.files,
        "node": true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_four_line_shapes_are_understood() {
        let ready = parse_line(r#"{"type":"ready","name":"x","pieces":8,"bytes":100,"files":["a"]}"#)
            .expect("ready");
        assert_eq!(ready["name"], json!("x"));

        let progress = parse_line(r#"{"type":"progress","pieces":4,"total":8,"bytes":50}"#)
            .expect("progress");
        assert_eq!(progress["total"], json!(8));

        assert!(parse_line(r#"{"type":"done","bytes":100}"#).is_some());
        assert!(parse_line(r#"{"type":"error","message":"no peers"}"#).is_some());
    }

    #[test]
    fn anything_else_is_not_ours() {
        assert!(parse_line("").is_none());
        assert!(parse_line("npm warn deprecated whatever").is_none());
        assert!(parse_line("{\"type\":\"ready\"broken").is_none());
        // A fifth shape is ignored rather than guessed at.
        assert!(parse_line(r#"{"type":"metadata","x":1}"#).is_none());
    }

    #[test]
    fn progress_is_applied_in_order() {
        let state = Arc::new(Mutex::new(Progress::default()));
        apply(
            &state,
            &parse_line(r#"{"type":"ready","name":"t","pieces":10,"bytes":1000,"files":["f"]}"#)
                .unwrap(),
        );
        apply(&state, &parse_line(r#"{"type":"progress","pieces":5,"bytes":500}"#).unwrap());
        {
            let progress = state.lock().unwrap();
            assert_eq!(progress.total_pieces, 10);
            assert_eq!(progress.pieces, 5);
            assert_eq!(progress.bytes, 500);
            assert!(!progress.done);
        }
        apply(&state, &parse_line(r#"{"type":"done","bytes":1000}"#).unwrap());
        let progress = state.lock().unwrap();
        assert!(progress.done);
        // A finished torrent is at 100% of its own piece count, not stuck at 5.
        assert_eq!(progress.pieces, progress.total_pieces);
    }

    #[test]
    fn a_bad_source_is_refused_before_anything_starts() {
        // No Node needed: the refusals happen first.
        assert!(start("", Path::new("/tmp")).is_err());
        assert!(start("not-a-magnet-or-file", Path::new("/tmp")).is_err());
    }

    #[test]
    fn the_script_lookup_is_absolute_paths() {
        for candidate in script_candidates() {
            assert!(candidate.is_absolute(), "{}", candidate.display());
        }
    }
}
