//! What happens to a download when the process is killed, not paused.
//!
//! Every other test in this repository asks the engine nicely: pause, resume,
//! cancel. A user whose machine loses power, or whose app is ended from Task
//! Manager, does none of those things. So this test starts a real engine process,
//! lets it get megabytes into a file, sends it `SIGKILL`, then starts a second
//! process on the same data folder and asks the fixture server what it was asked
//! for.
//!
//! Two things are being measured, and they are different:
//!
//! 1. **Recovery**: the download finishes after a kill, and the file on disk is
//!    byte-for-byte the file the server has, with the checksum the user asked for.
//! 2. **Resumption**: the second process asked for the bytes it did not have —
//!    `Range` starting well past zero — and sent `If-Range` with the ETag, so a
//!    file that changed overnight is not stitched together from two files.
//!
//! The resume point cannot be read directly here: the default store is SQLite
//! (`getwort.db`) and this test does not link a SQLite client. So it is
//! *bracketed* instead — the engine cannot resume from further than the progress
//! it reported a moment before the kill, and it must resume from at least the
//! floor, because a save happens every 1.5 s and the download is deliberately
//! slow enough that 1.5 s is a known number of bytes. A restart from zero would
//! land outside the bracket, and would also be visible as the whole file being
//! served twice.
//!
//! The fixture is a hand-written HTTP server so it can be slow on purpose (slow
//! enough to kill mid-transfer) and so it can record exactly what was requested.
//! No new dependency: `cargo test --locked` has to keep working.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// Big enough that a kill lands in the middle of it at any plausible speed.
const SIZE: usize = 16 * 1024 * 1024;
/// Rate the first download is held to, so "1.5 s of unsaved progress" is a known
/// number of bytes rather than a guess about the runner's disk and CPU.
const RATE: u64 = 2 * 1024 * 1024;
/// The kill happens once the engine reports this much.
const KILL_AFTER: u64 = 12 * 1024 * 1024;
/// And it must resume from at least this much: six seconds of download at
/// [`RATE`] cannot leave less than three megabytes unsaved, so four is a floor
/// that a restart from zero cannot reach.
const RESUME_FLOOR: u64 = 4 * 1024 * 1024;
/// How much of the file a piece of the fixture body is worth.
const CHUNK: usize = 64 * 1024;
/// 64 KiB every 2 ms when the rate limiter is off: about 32 MiB/s, fast enough
/// that the engine is not waiting on the fixture.
const TICK: Duration = Duration::from_millis(2);
const ETAG_V1: &str = "\"getwort-v1\"";

// ---------------------------------------------------------------- the fixture

struct Hit {
    range: Option<String>,
    if_range: Option<String>,
    status: u16,
    served: usize,
}

impl Hit {
    fn start(&self) -> Option<u64> {
        let range = self.range.as_deref()?;
        let spec = range.trim().strip_prefix("bytes=")?;
        let (start, _) = spec.split_once('-')?;
        start.trim().parse().ok()
    }
}

struct Fixture {
    body: Mutex<Vec<u8>>,
    etag: Mutex<String>,
    hits: Mutex<Vec<Hit>>,
    connections: AtomicUsize,
}

impl Fixture {
    fn new(body: Vec<u8>) -> Arc<Fixture> {
        Arc::new(Fixture {
            body: Mutex::new(body),
            etag: Mutex::new(ETAG_V1.to_string()),
            hits: Mutex::new(Vec::new()),
            connections: AtomicUsize::new(0),
        })
    }

    fn replace(&self, body: Vec<u8>, etag: &str) {
        *self.body.lock().unwrap() = body;
        *self.etag.lock().unwrap() = etag.to_string();
    }

    fn hits(&self) -> Vec<Hit> {
        self.hits
            .lock()
            .unwrap()
            .iter()
            .map(|hit| Hit {
                range: hit.range.clone(),
                if_range: hit.if_range.clone(),
                status: hit.status,
                served: hit.served,
            })
            .collect()
    }

    fn summary(&self) -> Vec<(u16, Option<String>, Option<String>)> {
        self.hits()
            .iter()
            .map(|hit| (hit.status, hit.range.clone(), hit.if_range.clone()))
            .collect()
    }
}

/// A pattern, not zeros: a resume that writes at the wrong offset has to show up
/// as wrong bytes rather than as plausible ones.
fn pattern(size: usize, seed: usize) -> Vec<u8> {
    (0..size).map(|index| ((index * 7 + seed) % 251) as u8).collect()
}

fn parse_range(spec: &str, total: usize) -> Option<(usize, usize)> {
    let list = spec.trim().strip_prefix("bytes=")?;
    let (start, end) = list.split_once('-')?;
    let start: usize = start.trim().parse().ok()?;
    let last = total.checked_sub(1)?;
    let end: usize = if end.trim().is_empty() {
        last
    } else {
        end.trim().parse::<usize>().ok()?.min(last)
    };
    (start <= end).then_some((start, end))
}

fn serve(fixture: Arc<Fixture>, mut stream: TcpStream) {
    fixture.connections.fetch_add(1, Ordering::Relaxed);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));

    let mut buffer = Vec::new();
    let mut piece = [0u8; 4096];
    loop {
        match stream.read(&mut piece) {
            Ok(0) => return,
            Ok(count) => {
                buffer.extend_from_slice(&piece[..count]);
                if buffer.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
                if buffer.len() > 64 * 1024 {
                    return;
                }
            }
            Err(_) => return,
        }
    }

    let text = String::from_utf8_lossy(&buffer).to_string();
    let mut lines = text.split("\r\n");
    let _request = lines.next().unwrap_or("");
    let mut headers: HashMap<String, String> = HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }

    let body = fixture.body.lock().unwrap().clone();
    let etag = fixture.etag.lock().unwrap().clone();
    let range = headers.get("range").cloned();
    let if_range = headers.get("if-range").cloned();
    // RFC 9110: an `If-Range` that does not match means "send the whole thing".
    let validator_matches = if_range.as_ref().map_or(true, |value| value == &etag);

    let sliced = match (&range, validator_matches) {
        (Some(spec), true) => parse_range(spec, body.len()),
        _ => None,
    };

    let (status, first, count) = match sliced {
        Some((first, end)) => (206u16, first, end - first + 1),
        None => (200u16, 0, body.len()),
    };

    let mut head = String::new();
    head.push_str(&format!(
        "HTTP/1.1 {} {}\r\n",
        status,
        if status == 206 { "Partial Content" } else { "OK" }
    ));
    head.push_str(&format!("content-length: {count}\r\n"));
    if status == 206 {
        head.push_str(&format!(
            "content-range: bytes {first}-{}/{}\r\n",
            first + count - 1,
            body.len()
        ));
    }
    head.push_str("accept-ranges: bytes\r\n");
    head.push_str(&format!("etag: {etag}\r\n"));
    head.push_str("connection: close\r\n\r\n");
    if stream.write_all(head.as_bytes()).is_err() {
        return;
    }

    let mut served = 0usize;
    let mut offset = first;
    while served < count {
        let end = (offset + CHUNK).min(first + count);
        let slice = &body[offset..end];
        // A killed client shows up here: the write fails and the fixture records
        // how much it had managed to send, which is what "mid-transfer" means.
        if stream.write_all(slice).is_err() || stream.flush().is_err() {
            break;
        }
        served += slice.len();
        offset = end;
        std::thread::sleep(TICK);
    }
    let _ = stream.shutdown(std::net::Shutdown::Both);

    fixture.hits.lock().unwrap().push(Hit {
        range: range.or_else(|| {
            // Record the range we actually answered, so a test can look for the
            // resume request without depending on what the client sent verbatim.
            (status == 206).then(|| format!("bytes={first}-{}", first + count - 1))
        }),
        if_range,
        status,
        served,
    });
}

fn start_fixture(fixture: Arc<Fixture>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port for the fixture");
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let fixture = fixture.clone();
            std::thread::spawn(move || serve(fixture, stream));
        }
    });
    format!("http://127.0.0.1:{port}/file.bin")
}

// ------------------------------------------------------------------ the engine

struct Engine {
    child: Child,
    port: u16,
    dir: PathBuf,
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn unique_dir(tag: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("getwort-recovery-{tag}-{stamp}"));
    std::fs::create_dir_all(dir.join("downloads")).expect("a writable temp folder");
    dir
}

fn start_engine(dir: &Path) -> Engine {
    // The previous process may have published a port from the same folder; that
    // file is not evidence about *this* process.
    let _ = std::fs::remove_file(dir.join("ipc.json"));
    let child = Command::new(env!("CARGO_BIN_EXE_getwort-server"))
        .env("GETWORT_PORT", "0")
        .env("GETWORT_HOST", "127.0.0.1")
        .env("GETWORT_DATA_DIR", dir)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log_file(&dir.join("engine-out.log"))))
        .stderr(Stdio::from(log_file(&dir.join("engine-err.log"))))
        .spawn()
        .expect("the engine binary is built by cargo test");

    let port = wait_for_port(dir);
    Engine {
        child,
        port,
        dir: dir.to_path_buf(),
    }
}

fn log_file(path: &Path) -> std::fs::File {
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .expect("a log file next to the data folder")
}

fn wait_for_port(dir: &Path) -> u16 {
    let path = dir.join("ipc.json");
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(value) = serde_json::from_str::<Value>(&text) {
                if let Some(port) = value.get("port").and_then(|port| port.as_u64()) {
                    if port > 0 {
                        return port as u16;
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("the engine never published a port in {path:?}");
}

/// Everything a failure needs to explain itself: what the engine says about the
/// download, what it wrote in its own log, and what is on disk.
fn diagnose(port: u16, dir: &Path) -> String {
    let (_, downloads) = request(port, "GET", "/api/downloads", None, dir);
    let (_, logs) = request(port, "GET", "/api/logs", None, dir);
    let err = std::fs::read_to_string(dir.join("engine-err.log")).unwrap_or_default();
    let out = std::fs::read_to_string(dir.join("engine-out.log")).unwrap_or_default();
    let db = std::fs::metadata(dir.join("getwort.db"))
        .map(|meta| format!("{} bytes", meta.len()))
        .unwrap_or_else(|_| "<no getwort.db>".to_string());
    let files: Vec<String> = std::fs::read_dir(dir.join("downloads"))
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| {
                    let length = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
                    format!("{} ({length} bytes)", entry.file_name().to_string_lossy())
                })
                .collect()
        })
        .unwrap_or_default();
    format!(
        "downloads: {downloads}\nlogs: {logs}\nstore: {db}\ndownload folder: {files:?}\n\
         engine stderr: {}\nengine stdout: {}",
        tail(&err, 3000),
        tail(&out, 1500)
    )
}

fn tail(text: &str, limit: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    let start = chars.len().saturating_sub(limit);
    chars[start..].iter().collect()
}

// ------------------------------------------------------------- a small client

fn request(port: u16, method: &str, path: &str, body: Option<&str>, dir: &Path) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("the engine answers");
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let mut head =
        format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
    if let Some(body) = body {
        head.push_str("content-type: application/json\r\n");
        head.push_str(&format!("content-length: {}\r\n", body.len()));
    }
    // The engine under these tests may be running the mandatory-auth candidate
    // build, whose startup migration mints a token in the data folder. Read it
    // the same way the CLI does (the file is the supported channel) and present
    // it; under the committed default no token exists and this sends no header.
    if let Ok(token) = std::fs::read_to_string(dir.join("api_token")) {
        let token = token.trim().to_string();
        if !token.is_empty() {
            head.push_str(&format!("authorization: Bearer {token}\r\n"));
        }
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).unwrap();
    if let Some(body) = body {
        stream.write_all(body.as_bytes()).unwrap();
    }

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("a response with a header block");
    let headers = String::from_utf8_lossy(&raw[..split]).to_string();
    let status: u16 = headers
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    let payload = &raw[split + 4..];
    let chunked = headers
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked");
    let text = if chunked {
        decode_chunks(payload)
    } else {
        String::from_utf8_lossy(payload).to_string()
    };
    (status, text)
}

fn decode_chunks(payload: &[u8]) -> String {
    let mut out = Vec::new();
    let mut rest = payload;
    loop {
        let Some(end) = rest.windows(2).position(|window| window == b"\r\n") else {
            break;
        };
        let size = usize::from_str_radix(String::from_utf8_lossy(&rest[..end]).trim(), 16)
            .unwrap_or(0);
        rest = &rest[end + 2..];
        if size == 0 || rest.len() < size {
            break;
        }
        out.extend_from_slice(&rest[..size]);
        rest = &rest[(size + 2).min(rest.len())..];
    }
    String::from_utf8_lossy(&out).to_string()
}

fn only(port: u16, dir: &Path) -> Value {
    let (status, body) = request(port, "GET", "/api/downloads", None, dir);
    assert!(status == 200, "GET /api/downloads answered {status}: {body}");
    let value: Value = serde_json::from_str(&body).expect("downloads is JSON");
    let list = value
        .get("downloads")
        .and_then(|list| list.as_array())
        .cloned()
        .expect("an array of downloads");
    assert_eq!(list.len(), 1, "exactly one download: {list:?}");
    list[0].clone()
}

fn status_of(record: &Value) -> String {
    record
        .get("status")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string()
}

fn downloaded_of(record: &Value) -> u64 {
    record
        .get("downloaded")
        .and_then(|value| value.as_u64())
        .unwrap_or(0)
}

/// Wait until the running engine reports this much progress, and return what it
/// reported: the resume point can be no further than that.
fn wait_for_progress(engine: &Engine, dir: &Path, threshold: u64) -> u64 {
    let deadline = Instant::now() + Duration::from_secs(180);
    let mut last = String::new();
    while Instant::now() < deadline {
        let record = only(engine.port, dir);
        last = record.to_string();
        let status = status_of(&record);
        let downloaded = downloaded_of(&record);
        if status == "failed" || status == "canceled" || status == "completed" {
            // Reaching the end before the kill point would make the test measure
            // nothing: there was no crash to recover from.
            panic!(
                "the download reached {status} before the kill point:\n{last}\n---\n{}",
                diagnose(engine.port, dir)
            );
        }
        if downloaded >= threshold {
            return downloaded;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!(
        "timed out after 180s waiting for {threshold} bytes of progress\n\
         last record: {last}\n---\n{}",
        diagnose(engine.port, dir)
    );
}

/// Wait for the restarted engine to reach a conclusion, and say what happened if
/// it never does.
fn wait_for_outcome(engine: &Engine, dir: &Path, what: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(180);
    let mut last = String::new();
    while Instant::now() < deadline {
        let record = only(engine.port, dir);
        last = record.to_string();
        match status_of(&record).as_str() {
            "completed" | "failed" | "canceled" => return record,
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!(
        "timed out after 180s waiting for {what}\nlast record: {last}\n---\n{}",
        diagnose(engine.port, dir)
    );
}

fn add(port: u16, url: &str, dir: &Path, checksum: Option<&str>, limit: Option<u64>) -> Value {
    let mut body = json!({
        "url": url,
        "dir": dir.join("downloads").to_string_lossy(),
        "fileName": "big.bin",
        "connections": 1,
    });
    if let Some(checksum) = checksum {
        body["checksum"] = json!(checksum);
        body["checksumType"] = json!("sha256");
    }
    if let Some(limit) = limit {
        body["limit"] = json!(limit);
    }
    let (status, text) = request(port, "POST", "/api/downloads", Some(&body.to_string()), dir);
    assert!(
        status == 200 || status == 201,
        "POST /api/downloads answered {status}: {text}"
    );
    serde_json::from_str(&text).unwrap_or(Value::Null)
}

// -------------------------------------------------------------------- sha-256

/// The engine is asked to verify a SHA-256, so the test needs its own: verifying
/// the engine's hash with the engine's own code would prove nothing.
fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut message = data.to_vec();
    let bits = (data.len() as u64) * 8;
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bits.to_be_bytes());

    for block in message.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (index, word) in w.iter_mut().take(16).enumerate() {
            *word = u32::from_be_bytes([
                block[index * 4],
                block[index * 4 + 1],
                block[index * 4 + 2],
                block[index * 4 + 3],
            ]);
        }
        for index in 16..64 {
            let s0 =
                w[index - 15].rotate_right(7) ^ w[index - 15].rotate_right(18) ^ (w[index - 15] >> 3);
            let s1 =
                w[index - 2].rotate_right(17) ^ w[index - 2].rotate_right(19) ^ (w[index - 2] >> 10);
            w[index] = w[index - 16]
                .wrapping_add(s0)
                .wrapping_add(w[index - 7])
                .wrapping_add(s1);
        }
        let mut v = h;
        for (index, constant) in K.iter().enumerate() {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ ((!v[4]) & v[6]);
            let temp1 = v[7]
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(*constant)
                .wrapping_add(w[index]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let temp2 = s0.wrapping_add(maj);
            v[7] = v[6];
            v[6] = v[5];
            v[5] = v[4];
            v[4] = v[3].wrapping_add(temp1);
            v[3] = v[2];
            v[2] = v[1];
            v[1] = v[0];
            v[0] = temp1.wrapping_add(temp2);
        }
        for index in 0..8 {
            h[index] = h[index].wrapping_add(v[index]);
        }
    }

    h.iter().map(|word| format!("{word:08x}")).collect()
}

// --------------------------------------------------------------------- tests

fn kill(engine: &mut Engine) {
    // SIGKILL on unix, TerminateProcess on windows: no handler, no flush, no
    // chance to write anything down. This is the power cut in miniature.
    engine.child.kill().expect("the engine can be killed");
    let _ = engine.child.wait();
}

#[test]
fn a_download_survives_the_process_being_killed() {
    let dir = unique_dir("kill");
    let body = pattern(SIZE, 0);
    let fixture = Fixture::new(body.clone());
    let url = start_fixture(fixture.clone());

    let mut engine = start_engine(&dir);
    // The checksum is the user's, checked by the engine after the recovery: a
    // resumed file that is subtly wrong must not be presented as finished.
    add(engine.port, &url, &dir, Some(&sha256_hex(&body)), Some(RATE));
    let reported = wait_for_progress(&engine, &dir, KILL_AFTER);

    kill(&mut engine);

    // What the dead process left behind: a part file, preallocated to the full
    // size (so its length proves nothing about progress), and the store's own
    // record of how far the segments had got.
    let part = dir.join("downloads").join("big.bin.getwort.part");
    assert!(part.exists(), "a killed download keeps its .part for the retry");
    assert_eq!(
        std::fs::metadata(&part).map(|meta| meta.len()).unwrap_or(0),
        SIZE as u64,
        "the part file is preallocated, which is exactly why its length is not progress"
    );
    let served_before: usize = fixture.hits().iter().map(|hit| hit.served).sum();

    let reconnected = start_engine(&dir);
    let record = wait_for_outcome(&reconnected, &dir, "the restarted engine to finish it");

    let status = status_of(&record);
    assert_eq!(
        status, "completed",
        "the restarted engine did not finish it: {record}\n---\n{}",
        diagnose(reconnected.port, &dir)
    );
    assert_eq!(
        record.get("verified").and_then(|value| value.as_bool()),
        Some(true),
        "the checksum is verified after a recovery, not only after a clean run: {record}"
    );

    let file = dir.join("downloads").join("big.bin");
    let on_disk = std::fs::read(&file).expect("the finished file exists");
    assert_eq!(on_disk, body, "the bytes after a recovery are the bytes the server has");
    assert!(
        !part.exists(),
        "a completed download has no .part left behind"
    );

    // The measurement that makes this a resume and not a restart.
    let hits = fixture.hits();
    let resumed = hits
        .iter()
        .find(|hit| {
            hit.status == 206
                && hit.if_range.as_deref() == Some(ETAG_V1)
                && hit
                    .start()
                    .is_some_and(|start| start >= RESUME_FLOOR && start <= reported)
        })
        .unwrap_or_else(|| {
            panic!(
                "expected a resume request between {RESUME_FLOOR} and {reported} bytes \
                 carrying If-Range {ETAG_V1}; the server saw {:?}",
                fixture.summary()
            )
        });
    let resume_at = resumed.start().unwrap_or(0);
    let remaining = SIZE as u64 - resume_at;
    assert!(
        resumed.served as u64 <= remaining + 1024 * 1024,
        "the resume sent {remaining}+ bytes for the {remaining} that were missing \
         (it started at {resume_at})"
    );

    let served: usize = hits.iter().map(|hit| hit.served).sum();
    // Printed, not just asserted: a number in a passing log is evidence, and the
    // CI job greps these lines into the pull request.
    println!(
        "getwort-measure: killed at {reported} bytes, resumed at {resume_at} of {SIZE}, \
         {served} bytes served in total across {} requests, checksum verified",
        hits.len()
    );
    assert!(
        served <= SIZE + 10 * 1024 * 1024,
        "the file was served twice: {served} bytes for a {SIZE} byte file across {} \
         requests, {served_before} of them before the kill (a restart from zero would \
         be about {})",
        hits.len(),
        SIZE + served_before
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_that_changed_while_the_app_was_closed_is_taken_from_the_start() {
    const OLD: usize = 4 * 1024 * 1024;
    const NEW: usize = 3 * 1024 * 1024;

    let dir = unique_dir("changed");
    let old = pattern(OLD, 0);
    let new = pattern(NEW, 13);
    let fixture = Fixture::new(old);
    let url = start_fixture(fixture.clone());

    let mut engine = start_engine(&dir);
    add(engine.port, &url, &dir, None, Some(1024 * 1024));
    wait_for_progress(&engine, &dir, 2 * 1024 * 1024);

    kill(&mut engine);

    // The file is replaced while nobody is looking: a new ETag and different
    // bytes, so the `If-Range` the engine sends can no longer match.
    fixture.replace(new.clone(), "\"getwort-v2\"");

    let reconnected = start_engine(&dir);
    let record = wait_for_outcome(&reconnected, &dir, "the restarted engine to deal with it");

    let status = status_of(&record);
    assert_eq!(
        status, "completed",
        "a file that changed is not an error the user has to fix by hand: {record}\n---\n{}",
        diagnose(reconnected.port, &dir)
    );
    assert_eq!(
        record.get("size").and_then(|value| value.as_u64()),
        Some(new.len() as u64),
        "the size follows the file that exists now"
    );

    let file = dir.join("downloads").join("big.bin");
    let on_disk = std::fs::read(&file).expect("the finished file exists");
    assert_eq!(
        on_disk, new,
        "the new copy, whole: not the old bytes with the new tail stitched on"
    );

    let hits = fixture.hits();
    let stale = hits
        .iter()
        .find(|hit| hit.status == 200 && hit.if_range.as_deref() == Some(ETAG_V1));
    assert!(
        stale.is_some(),
        "the server should have answered the stale resume with the whole new file; it saw {:?}",
        fixture.summary()
    );
    println!(
        "getwort-measure: the file changed {OLD} -> {NEW} bytes across the kill; the stale \
         If-Range {ETAG_V1} fetched {} bytes of the new copy and the file on disk is the new \
         copy whole",
        stale.map(|hit| hit.served).unwrap_or(0)
    );

    let _ = std::fs::remove_dir_all(&dir);
}
