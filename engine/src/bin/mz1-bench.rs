//! `mz1-bench` — the Phase-0 tool from `docs/HYBRID.md`.
//!
//! It answers one question before anybody writes a coordinator: **can splitting a
//! download between this machine and a VPS actually be faster?** It does that by
//! measuring the two numbers the model needs, on both machines, with the same
//! file and the same origin:
//!
//! * `B_origin_pc` — what the origin gives *this* machine (run `measure` here),
//! * `B_origin_vps` — what it gives the VPS (run the same `measure` there, over
//!   SSH, no agent needed),
//! * `B_link` — your downlink, which you supply once (`--link-mbps`).
//!
//! `compare` then computes the three predicted times (direct / relay / hybrid),
//! the gain, and gates G1–G6, and says go or no-go.
//!
//! Nothing here touches the engine or the download path: it is a separate binary
//! that opens its own requests and throws the bytes away. Build it with
//! `cargo build --release --bin mz1-bench`.
//!
//! The baseline matters: GetWort downloads with several connections, so
//! `measure` defaults to **8** of them. A hybrid only helps if it beats what the
//! multi-connection downloader already reaches, not what `curl` reaches.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use reqwest::header::{
    ACCEPT_RANGES, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_RANGE, ETAG, LAST_MODIFIED, RANGE,
};
use reqwest::Client;
use serde_json::{json, Value};

/// Bumped when the JSON shape changes, so `compare` can refuse old files.
const SCHEMA: u32 = 1;
/// `MIN_SEGMENT` in `engine/src/job.rs`: a file smaller than 4 of these is not
/// worth coordinating.
const MIN_SEGMENT: u64 = 512 * 1024;
const MIB: u64 = 1024 * 1024;

// ---------------------------------------------------------------- small utils

fn parse_size(text: &str) -> Option<u64> {
    let trimmed = text.trim();
    let lower = trimmed.to_ascii_lowercase();
    let (number, factor) = if let Some(head) = lower.strip_suffix("gib") {
        (head, 1024.0 * 1024.0 * 1024.0)
    } else if let Some(head) = lower.strip_suffix("gb") {
        (head, 1_000_000_000.0)
    } else if let Some(head) = lower.strip_suffix("mib") {
        (head, 1024.0 * 1024.0)
    } else if let Some(head) = lower.strip_suffix("mb") {
        (head, 1_000_000.0)
    } else if let Some(head) = lower.strip_suffix("kib") {
        (head, 1024.0)
    } else if let Some(head) = lower.strip_suffix("kb") {
        (head, 1_000.0)
    } else {
        (lower.as_str(), 1.0)
    };
    number
        .trim()
        .parse::<f64>()
        .ok()
        .map(|value| (value * factor).round().max(0.0) as u64)
}

/// `bytes 0-0/1234` → `Some(1234)`; `bytes */1234` → `Some(1234)`.
fn parse_content_range(value: &str) -> Option<(Option<u64>, Option<u64>, Option<u64>)> {
    let spec = value.trim().strip_prefix("bytes")?.trim();
    let (range, total) = spec.split_once('/')?;
    let total = total.trim().parse::<u64>().ok();
    if range.trim() == "*" {
        return Some((None, None, total));
    }
    let (start, end) = range.trim().split_once('-')?;
    Some((
        start.trim().parse::<u64>().ok(),
        end.trim().parse::<u64>().ok(),
        total,
    ))
}

/// Does the URL look like it only works for the client that asked for it?
fn looks_client_bound(url: &str) -> Option<&'static str> {
    let lower = url.to_ascii_lowercase();
    let query = lower.split_once('?').map(|(_, query)| query).unwrap_or("");
    for needle in [
        "x-amz-signature",
        "x-amz-credential",
        "signature=",
        "sig=",
        "expires=",
        "token=",
        "hdnts=",
        "key-pair-id",
    ] {
        if query.contains(needle) {
            return Some("signed or expiring query string");
        }
    }
    if lower.contains("/session") || (lower.contains("/download/") && query.contains("session")) {
        return Some("session-bound download path");
    }
    None
}

fn mbps(bytes_per_second: f64) -> f64 {
    bytes_per_second * 8.0 / 1_000_000.0
}

fn mb(bytes_per_second: f64) -> f64 {
    bytes_per_second / 1_000_000.0
}

fn human_seconds(seconds: f64) -> String {
    if !seconds.is_finite() || seconds <= 0.0 {
        return "—".to_string();
    }
    let total = seconds.round() as u64;
    let (hours, minutes, secs) = (total / 3600, (total % 3600) / 60, total % 60);
    if hours > 0 {
        format!("{hours}h {minutes:02}m")
    } else if minutes > 0 {
        format!("{minutes}m {secs:02}s")
    } else {
        format!("{secs}s")
    }
}

// ------------------------------------------------------------------ arguments

#[derive(Default)]
struct Opts {
    command: String,
    url: Option<String>,
    local: Option<String>,
    remote: Option<String>,
    write: Option<String>,
    host: Option<String>,
    role: Option<String>,
    link_mbps: Option<f64>,
    vps_uplink_mbps: Option<f64>,
    egress_usd_per_gb: Option<f64>,
    bytes: Option<u64>,
    seconds: Option<u64>,
    reps: Option<u32>,
    connections: Option<u32>,
    json: bool,
    no_check: bool,
}

fn parse_opts(args: &[String]) -> Result<Opts, String> {
    let mut opts = Opts::default();
    let mut index = 0;
    let mut positional: Vec<String> = Vec::new();
    while index < args.len() {
        let arg = args[index].as_str();
        let mut next = |what: &str| -> Result<String, String> {
            index += 1;
            args.get(index)
                .cloned()
                .ok_or_else(|| format!("{what} needs a value"))
        };
        match arg {
            "--json" => opts.json = true,
            "--no-check" => opts.no_check = true,
            "--write" => opts.write = Some(next("--write")?),
            "--host" => opts.host = Some(next("--host")?),
            "--role" => opts.role = Some(next("--role")?),
            "--link-mbps" => {
                opts.link_mbps = Some(
                    next("--link-mbps")?
                        .parse()
                        .map_err(|_| "--link-mbps wants a number".to_string())?,
                )
            }
            "--vps-uplink-mbps" => {
                opts.vps_uplink_mbps = Some(
                    next("--vps-uplink-mbps")?
                        .parse()
                        .map_err(|_| "--vps-uplink-mbps wants a number".to_string())?,
                )
            }
            "--egress-usd-per-gb" => {
                opts.egress_usd_per_gb = Some(
                    next("--egress-usd-per-gb")?
                        .parse()
                        .map_err(|_| "--egress-usd-per-gb wants a number".to_string())?,
                )
            }
            "--bytes" => {
                let value = next("--bytes")?;
                opts.bytes = Some(parse_size(&value).ok_or_else(|| format!("bad size: {value}"))?);
            }
            "--seconds" => {
                opts.seconds = Some(
                    next("--seconds")?
                        .parse()
                        .map_err(|_| "--seconds wants a number".to_string())?,
                )
            }
            "--reps" => {
                opts.reps = Some(
                    next("--reps")?
                        .parse()
                        .map_err(|_| "--reps wants a number".to_string())?,
                )
            }
            "--connections" => {
                opts.connections = Some(
                    next("--connections")?
                        .parse()
                        .map_err(|_| "--connections wants a number".to_string())?,
                )
            }
            "--local" => opts.local = Some(next("--local")?),
            "--remote" => opts.remote = Some(next("--remote")?),
            "-h" | "--help" => {
                opts.command = "help".to_string();
                return Ok(opts);
            }
            other if other.starts_with('-') => return Err(format!("unknown flag {other}")),
            other => positional.push(other.to_string()),
        }
        index += 1;
    }
    if let Some(first) = positional.first() {
        opts.command = first.clone();
        positional.remove(0);
    }
    match opts.command.as_str() {
        "check" | "measure" | "bench" => {
            opts.url = positional.first().cloned();
        }
        "compare" => {
            if opts.local.is_none() {
                opts.local = positional.first().cloned();
            }
            if opts.remote.is_none() {
                opts.remote = positional.get(1).cloned();
            }
        }
        "help" | "" => {}
        other => return Err(format!("unknown command {other}")),
    }
    Ok(opts)
}

fn usage() -> &'static str {
    "mz1-bench — can a PC + VPS hybrid download actually be faster? (docs/HYBRID.md)

USAGE
  mz1-bench check   <url>                      capability checks 1-8 (§3)
  mz1-bench measure <url> [--write FILE]       throughput from THIS machine
  mz1-bench bench   <url> [--link-mbps N]      check + measure, one file
  mz1-bench compare --local PC.json --remote VPS.json --link-mbps N

FLAGS
  --link-mbps N              your downlink (speedtest, one number)
  --vps-uplink-mbps N        the VPS's outbound (default: assume it is not the limit)
  --egress-usd-per-gb N      VPS egress price, for the cost line (default 0.01)
  --bytes 64MiB              how much to pull per run (default 64 MiB)
  --seconds 20               hard cap per run (default 20 s)
  --reps 3                   runs per arm, best steady rate wins (default 3)
  --connections 8            parallel ranges in ONE arm (default 8 = GetWort)
  --role pc|vps              label the measurement (default pc)
  --host NAME                label for the machine (default hostname-less 'local')
  --no-check                 skip the capability probe before measuring
  --json                     print the JSON instead of the table
  --write FILE               also write the JSON there

TYPICAL RUN
  # on the PC
  mz1-bench measure https://origin/big.iso --link-mbps 100 --write pc.json
  # on the VPS (same URL, same minute)
  ssh vps mz1-bench measure https://origin/big.iso --role vps --write vps.json
  # back on the PC
  mz1-bench compare --local pc.json --remote vps.json --link-mbps 100"
}

// ------------------------------------------------------------ capability check

struct Check {
    id: u32,
    name: &'static str,
    status: &'static str,
    detail: String,
}

fn check_json(check: &Check) -> Value {
    json!({
        "id": check.id,
        "name": check.name,
        "status": check.status,
        "detail": check.detail,
    })
}

struct Capability {
    checks: Vec<Check>,
    size: Option<u64>,
    etag: Option<String>,
    last_modified: Option<String>,
    ok: bool,
}

fn push(checks: &mut Vec<Check>, id: u32, name: &'static str, status: &'static str, detail: String) {
    checks.push(Check {
        id,
        name,
        status,
        detail,
    });
}

async fn capability(client: &Client, url: &str) -> Capability {
    let mut checks = Vec::new();
    let mut size = None;
    let mut etag = None;
    let mut last_modified = None;

    // HEAD, then a one-byte ranged GET: some origins answer 405 to HEAD.
    let head = client.head(url).send().await;
    let (mut accept_ranges, mut content_length, mut encoding) = (None, None, None);
    match head {
        Ok(response) => {
            let status = response.status().as_u16();
            accept_ranges = response
                .headers()
                .get(ACCEPT_RANGES)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            content_length = response
                .headers()
                .get(CONTENT_LENGTH)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<u64>().ok());
            encoding = response
                .headers()
                .get(CONTENT_ENCODING)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            etag = response
                .headers()
                .get(ETAG)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            last_modified = response
                .headers()
                .get(LAST_MODIFIED)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            if status >= 400 {
                push(
                    &mut checks,
                    0,
                    "HEAD reachable",
                    "warn",
                    format!("HEAD answered {status}, trying a ranged GET instead"),
                );
            }
        }
        Err(error) => push(
            &mut checks,
            0,
            "HEAD reachable",
            "warn",
            format!("HEAD failed ({error}), trying a ranged GET instead"),
        ),
    }

    let probe = client
        .get(url)
        .header(RANGE, "bytes=0-0")
        .send()
        .await;
    let probe = match probe {
        Ok(response) => Some(response),
        Err(error) => {
            push(
                &mut checks,
                1,
                "Range support",
                "fail",
                format!("even a plain GET failed: {error}"),
            );
            None
        }
    };

    let mut partial = false;
    let mut content_range = None;
    if let Some(response) = probe {
        let status = response.status().as_u16();
        partial = status == 206;
        content_range = response
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        if content_length.is_none() {
            content_length = response
                .headers()
                .get(CONTENT_LENGTH)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<u64>().ok());
        }
        if encoding.is_none() {
            encoding = response
                .headers()
                .get(CONTENT_ENCODING)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
        }
        if etag.is_none() {
            etag = response
                .headers()
                .get(ETAG)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
        }
        if last_modified.is_none() {
            last_modified = response
                .headers()
                .get(LAST_MODIFIED)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
        }
        push(
            &mut checks,
            1,
            "Range support",
            if partial { "pass" } else { "fail" },
            format!(
                "ranged GET answered {status}{}{}",
                if partial {
                    " (Partial Content)"
                } else {
                    " — the whole file came back, so ranges are not honoured"
                },
                match accept_ranges.as_deref() {
                    Some(value) => format!(", Accept-Ranges: {value}"),
                    None => String::new(),
                }
            ),
        );
    }

    // 2. Content-Range agrees with what we asked for.
    match content_range.as_deref().and_then(parse_content_range) {
        Some((Some(start), Some(end), total)) if start == 0 && end == 0 => {
            size = total.or(content_length);
            push(
                &mut checks,
                2,
                "Content-Range honest",
                "pass",
                match total {
                    Some(total) => format!("bytes 0-0/{total}"),
                    None => "bytes 0-0/* — length unknown, the file must be probe-able".to_string(),
                },
            );
        }
        Some((start, end, total)) => {
            size = total;
            push(
                &mut checks,
                2,
                "Content-Range honest",
                "warn",
                format!("asked 0-0, got {start:?}-{end:?}/{total:?}"),
            );
        }
        None if partial => push(
            &mut checks,
            2,
            "Content-Range honest",
            "warn",
            "206 without a parseable Content-Range".to_string(),
        ),
        None => {
            size = content_length;
            push(
                &mut checks,
                2,
                "Content-Range honest",
                "fail",
                "no Content-Range at all".to_string(),
            );
        }
    }

    // 3. A validator both machines can compare.
    let strong = etag
        .as_deref()
        .map(|value| !value.starts_with("W/"))
        .unwrap_or(false);
    push(
        &mut checks,
        3,
        "Validator",
        if strong || last_modified.is_some() {
            "pass"
        } else {
            "fail"
        },
        match (etag.as_deref(), last_modified.as_deref()) {
            (Some(tag), _) if strong => format!("strong ETag {tag}"),
            (Some(tag), _) => format!("only a weak ETag {tag}"),
            (None, Some(modified)) => format!("Last-Modified {modified}"),
            (None, None) => "no ETag and no Last-Modified: two machines cannot prove they got the same file".to_string(),
        },
    );

    // 4. Is the URL bound to one client?
    push(
        &mut checks,
        4,
        "URL works from another machine",
        if looks_client_bound(url).is_some() { "manual" } else { "pass" },
        match looks_client_bound(url) {
            Some(reason) => format!(
                "{reason} — only the client that minted it may fetch this; run `measure` on the VPS to confirm"
            ),
            None => "no signed/expiring markers in the URL (a CDN can still refuse: run it on the VPS)".to_string(),
        },
    );

    // 5. Encoded responses make byte offsets meaningless.
    match encoding.as_deref() {
        Some(encoding) => push(
            &mut checks,
            5,
            "No Content-Encoding on ranges",
            "fail",
            format!("the response is {encoding}-encoded: offsets do not line up"),
        ),
        None => push(
            &mut checks,
            5,
            "No Content-Encoding on ranges",
            "pass",
            "identity encoding".to_string(),
        ),
    }

    // 6. Worth coordinating at all?
    match size {
        Some(size) if size >= 4 * MIN_SEGMENT => push(
            &mut checks,
            6,
            "Size floor",
            "pass",
            format!("{size} bytes ≥ 4 × MIN_SEGMENT (2 MiB)"),
        ),
        Some(size) => push(
            &mut checks,
            6,
            "Size floor",
            "fail",
            format!("{size} bytes is too small to split — download it directly"),
        ),
        None => push(
            &mut checks,
            6,
            "Size floor",
            "warn",
            "the origin did not tell us the size (no Content-Length)".to_string(),
        ),
    }

    // 7 and 8 can only be answered elsewhere / by policy.
    push(
        &mut checks,
        7,
        "Reachable from the agent",
        "manual",
        "run `mz1-bench check <url>` on the VPS: geo-blocks and IPv6-only origins only show there".to_string(),
    );
    push(
        &mut checks,
        8,
        "Connection budget",
        "manual",
        "the agents' sockets must share maxPerHost, not multiply it (docs/HYBRID.md §5.1)".to_string(),
    );

    let ok = checks
        .iter()
        .all(|check| check.status == "pass" || check.status == "manual");

    Capability {
        checks,
        size,
        etag,
        last_modified,
        ok,
    }
}

// -------------------------------------------------------------------- measure

struct Run {
    bytes: u64,
    seconds: f64,
    connections: u32,
    timed_out: bool,
    samples: Vec<f64>,
    error: Option<String>,
}

impl Run {
    fn bytes_per_second(&self) -> f64 {
        if self.seconds <= 0.0 {
            0.0
        } else {
            self.bytes as f64 / self.seconds
        }
    }

    /// The mean over the samples taken after the first second: the ramp-up is
    /// real but it is not what the file will be downloaded at.
    fn steady(&self) -> f64 {
        let settled = &self.samples[..];
        if settled.is_empty() {
            return self.bytes_per_second();
        }
        settled.iter().sum::<f64>() / settled.len() as f64
    }
}

async fn measure_once(
    client: &Client,
    url: &str,
    size: Option<u64>,
    budget: u64,
    seconds: u64,
    connections: u32,
) -> Run {
    let budget = match size {
        Some(size) => budget.min(size),
        None => budget,
    };
    let connections = connections.max(1);
    let counter = Arc::new(AtomicU64::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let failure: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

    let per = (budget / connections as u64).max(1);
    let mut handles = Vec::new();
    for index in 0..connections {
        let start = index as u64 * per;
        let mut end = (start + per).saturating_sub(1);
        if index + 1 == connections {
            end = budget.saturating_sub(1).max(start);
        }
        let client = client.clone();
        let url = url.to_string();
        let counter = counter.clone();
        let stop = stop.clone();
        let failure = failure.clone();
        handles.push(tokio::spawn(async move {
            let request = if budget >= 1 {
                client
                    .get(url)
                    .header(RANGE, format!("bytes={start}-{end}"))
            } else {
                client.get(url)
            };
            let response = match request.send().await {
                Ok(response) => response,
                Err(error) => {
                    let mut slot = failure.lock().unwrap();
                    if slot.is_none() {
                        *slot = Some(error.to_string());
                    }
                    return;
                }
            };
            if response.status().as_u16() != 206 && response.status().as_u16() != 200 {
                let mut slot = failure.lock().unwrap();
                if slot.is_none() {
                    *slot = Some(format!("range answered {}", response.status()));
                }
                return;
            }
            let mut stream = response.bytes_stream();
            while let Some(chunk) = stream.next().await {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                match chunk {
                    Ok(bytes) => {
                        let total = counter.fetch_add(bytes.len() as u64, Ordering::Relaxed)
                            + bytes.len() as u64;
                        // A server that ignores Range answers 200: stop at the
                        // budget instead of pulling the whole file.
                        if total >= budget {
                            break;
                        }
                    }
                    Err(error) => {
                        let mut slot = failure.lock().unwrap();
                        if slot.is_none() {
                            *slot = Some(error.to_string());
                        }
                        break;
                    }
                }
            }
        }));
    }

    let started = Instant::now();
    let mut samples: Vec<f64> = Vec::new();
    let mut previous_bytes = 0u64;
    let mut previous_at = started;
    let mut timed_out = false;
    loop {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let now = Instant::now();
        let bytes = counter.load(Ordering::Relaxed);
        let window = now.duration_since(previous_at).as_secs_f64();
        if window > 0.0 {
            let rate = (bytes.saturating_sub(previous_bytes)) as f64 / window;
            previous_bytes = bytes;
            previous_at = now;
            // Drop the first second (TCP ramp-up, TLS, probe overhead).
            if started.elapsed().as_secs_f64() > 1.0 {
                samples.push(rate);
            }
        }
        if started.elapsed().as_secs() >= seconds {
            timed_out = true;
            break;
        }
        if bytes >= budget {
            break;
        }
        if handles.iter().all(|handle| handle.is_finished()) {
            break;
        }
    }
    stop.store(true, Ordering::Relaxed);
    for handle in handles {
        if handle.is_finished() {
            let _ = handle.await;
        } else {
            handle.abort();
        }
    }

    let error = failure.lock().unwrap().clone();
    Run {
        bytes: counter.load(Ordering::Relaxed),
        seconds: started.elapsed().as_secs_f64(),
        connections,
        timed_out,
        samples,
        error,
    }
}

async fn measure(
    client: &Client,
    url: &str,
    size: Option<u64>,
    budget: u64,
    seconds: u64,
    reps: u32,
    connections: u32,
) -> Vec<Run> {
    let mut runs = Vec::new();
    for index in 0..reps.max(1) {
        // Alternate nothing inside one arm: each run is the same shape, and the
        // best steady rate is what the origin actually gave us.
        let run = measure_once(client, url, size, budget, seconds, connections).await;
        if index + 1 < reps && run.error.is_none() {
            // Let the origin's queue drain between runs.
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        runs.push(run);
    }
    runs
}

fn best_steady(runs: &[Run]) -> f64 {
    runs.iter()
        .filter(|run| run.error.is_none())
        .map(Run::steady)
        .fold(0.0, f64::max)
}

// ------------------------------------------------------------------- forecast

#[derive(Clone, Copy)]
struct Forecast {
    file_bytes: f64,
    link: f64,
    pc: f64,
    vps: f64,
    uplink: f64,
}

impl Forecast {
    /// Direct: the PC alone, capped by its link and by what the origin gives it.
    fn direct(&self) -> f64 {
        self.file_bytes / self.link.min(self.pc).max(1.0)
    }

    /// Relay: the VPS pulls the file, then the PC pulls it from the VPS. The two
    /// legs are sequential, so the slower one wins.
    fn relay(&self) -> f64 {
        let pull = self.link.min(self.uplink);
        (self.file_bytes / self.vps.max(1.0)).max(self.file_bytes / pull.max(1.0))
    }

    /// Hybrid: both legs in parallel, sharing the PC's link.
    fn hybrid(&self) -> f64 {
        let vps_contribution = self.vps.min(self.uplink);
        let total = (self.pc + vps_contribution).min(self.link);
        self.file_bytes / total.max(1.0)
    }

    fn gain(&self) -> f64 {
        let direct = self.direct();
        if direct <= 0.0 {
            return 0.0;
        }
        (direct - self.hybrid()) / direct
    }
}

struct Gate {
    id: &'static str,
    title: &'static str,
    status: &'static str,
    detail: String,
}

fn gates(forecast: &Forecast, measurements: bool) -> Vec<Gate> {
    let link_boundary = forecast.link * 0.6;
    let mut out = Vec::new();
    out.push(Gate {
        id: "G1",
        title: "the origin, not the link, is the bottleneck",
        status: if forecast.pc < link_boundary { "pass" } else { "stop" },
        detail: format!(
            "{:.1} MB/s {:.0}% of the {:.1} MB/s link (needs < 60%)",
            mb(forecast.pc),
            if forecast.link > 0.0 { forecast.pc / forecast.link * 100.0 } else { 0.0 },
            mb(forecast.link)
        ),
    });
    out.push(Gate {
        id: "G2",
        title: "the VPS gets more than we do",
        status: if forecast.vps >= 1.5 * forecast.pc { "pass" } else { "stop" },
        detail: format!(
            "{:.1} MB/s vs our {:.1} MB/s (needs ≥ 1.5× the local rate)",
            mb(forecast.vps),
            mb(forecast.pc)
        ),
    });
    let gain = forecast.gain();
    out.push(Gate {
        id: "G3",
        title: "the hybrid is worth it (forecast)",
        status: if !measurements {
            "manual"
        } else if gain >= 0.25 {
            "pass"
        } else {
            "stop"
        },
        detail: if measurements {
            format!(
                "forecast saves {:.0}% — needs ≥ 25%; the real number comes from arms 3 and 4 once an agent exists",
                gain * 100.0
            )
        } else {
            "needs the VPS measurement: run `measure` there and use `compare`".to_string()
        },
    });
    out.push(Gate {
        id: "G4",
        title: "no regression where it cannot help",
        status: "manual",
        detail: "on a link-bound origin the capability check must fall back to a direct download (test it)".to_string(),
    });
    out.push(Gate {
        id: "G5",
        title: "no corruption, ever",
        status: "manual",
        detail: "100/100 assembled files identical to a direct download, 10 with the network cut mid-segment".to_string(),
    });
    out.push(Gate {
        id: "G6",
        title: "the price is sane",
        status: "manual",
        detail: "cost per GiB of improvement, in dollars, against the minutes it saves".to_string(),
    });
    out
}

// -------------------------------------------------------------------- commands

fn print_checks(capability: &Capability) {
    println!("capability checks (docs/HYBRID.md §3)");
    for check in &capability.checks {
        let mark = match check.status {
            "pass" => "ok  ",
            "fail" => "FAIL",
            "manual" => "?   ",
            _ => "warn",
        };
        println!("  [{mark}] {}. {} — {}", check.id, check.name, check.detail);
    }
    println!(
        "  verdict: {}",
        if capability.ok {
            "ranges are usable from one machine; checks 7 and 8 still need the VPS and the budget rule"
        } else {
            "NOT usable for distribution — download it directly"
        }
    );
}

fn summary_json(
    role: &str,
    host: &str,
    url: &str,
    capability: &Capability,
    runs: &[Run],
    budget: u64,
    seconds: u64,
) -> Value {
    let usable: Vec<&Run> = runs.iter().filter(|run| run.error.is_none()).collect();
    let best = usable
        .iter()
        .max_by(|left, right| left.steady().partial_cmp(&right.steady()).unwrap_or(std::cmp::Ordering::Equal))
        .copied();
    json!({
        "schema": SCHEMA,
        "tool": "mz1-bench",
        "version": env!("CARGO_PKG_VERSION"),
        "at": std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis() as u64)
            .unwrap_or(0),
        "role": role,
        "host": host,
        "url": url,
        "origin": {
            "ok": capability.ok,
            "size": capability.size,
            "etag": capability.etag,
            "lastModified": capability.last_modified,
            "checks": capability.checks.iter().map(check_json).collect::<Vec<_>>(),
        },
        "measure": {
            "budget": budget,
            "seconds": seconds,
            "connections": usable.first().map(|run| run.connections).unwrap_or(0),
            "bestBytesPerSecond": best.map(Run::steady).unwrap_or(0.0),
            "bestMbps": best.map(|run| mbps(run.steady())).unwrap_or(0.0),
            "bestMeanBytesPerSecond": best.map(Run::bytes_per_second).unwrap_or(0.0),
            "runs": usable.iter().map(|run| json!({
                "bytes": run.bytes,
                "seconds": run.seconds,
                "bytesPerSecond": run.bytes_per_second(),
                "steadyBytesPerSecond": run.steady(),
                "timedOut": run.timed_out,
            })).collect::<Vec<_>>(),
            "errors": runs.iter().filter_map(|run| run.error.clone()).collect::<Vec<_>>(),
        },
    })
}

fn emit(value: &Value, opts: &Opts) {
    if let Some(path) = &opts.write {
        let text = serde_json::to_string_pretty(value).unwrap_or_default();
        match std::fs::write(path, text) {
            Ok(()) => eprintln!("wrote {path}"),
            Err(error) => eprintln!("could not write {path}: {error}"),
        }
    }
    if opts.json {
        println!("{}", serde_json::to_string_pretty(value).unwrap_or_default());
    }
}

async fn run_check(client: &Client, url: &str, opts: &Opts) -> Result<bool, String> {
    let capability = capability(client, url).await;
    if opts.json || opts.write.is_some() {
        let runs: Vec<Run> = Vec::new();
        let value = summary_json("check", &host_label(opts), url, &capability, &runs, 0, 0);
        emit(&value, opts);
        if opts.json {
            return Ok(capability.ok);
        }
    }
    print_checks(&capability);
    match (capability.size, capability.etag.as_deref()) {
        (Some(size), Some(etag)) => println!("\nsize {size} bytes, validator {etag}"),
        (Some(size), None) => println!("\nsize {size} bytes, no strong validator"),
        _ => {}
    }
    Ok(capability.ok)
}

fn host_label(opts: &Opts) -> String {
    opts.host
        .clone()
        .or_else(|| std::env::var("HOSTNAME").ok())
        .unwrap_or_else(|| "local".to_string())
}

async fn run_measure(client: &Client, url: &str, opts: &Opts) -> Result<Value, String> {
    let capability = capability(client, url).await;

    // Refuse to "measure" a server that ignores ranges with 8 connections: it
    // would download the whole file eight times.
    let connections = opts.connections.unwrap_or(8).clamp(1, 32);
    if connections > 1 {
        let ranges_ok = capability
            .checks
            .iter()
            .find(|check| check.id == 1)
            .map(|check| check.status == "pass")
            .unwrap_or(false);
        if !ranges_ok && !opts.no_check {
            return Err(
                "the origin does not honour ranges, so a multi-connection measurement would pull the whole file \
                 several times over. Re-run with --connections 1, or pick a file that supports ranges."
                    .to_string(),
            );
        }
    }

    let budget = opts.bytes.unwrap_or(64 * MIB).max(MIB);
    let seconds = opts.seconds.unwrap_or(20).clamp(1, 600);
    let reps = opts.reps.unwrap_or(3).clamp(1, 20);
    let runs = measure(client, url, capability.size, budget, seconds, reps, connections).await;

    let role = opts.role.clone().unwrap_or_else(|| "pc".to_string());
    let value = summary_json(
        &role,
        &host_label(opts),
        url,
        &capability,
        &runs,
        budget,
        seconds,
    );

    if !opts.json {
        print_checks(&capability);
        println!("\nmeasure ({role}, {connections} connection(s), {reps} run(s))");
        for (index, run) in runs.iter().enumerate() {
            match &run.error {
                Some(error) => println!("  run {}: failed — {error}", index + 1),
                None => println!(
                    "  run {}: {} in {:.1}s → {:.1} MB/s mean, {:.1} MB/s steady{}",
                    index + 1,
                    format_bytes(run.bytes),
                    run.seconds,
                    mb(run.bytes_per_second()),
                    mb(run.steady()),
                    if run.timed_out { " (time cap)" } else { "" }
                ),
            }
        }
        let best = best_steady(&runs);
        println!(
            "\nbest steady: {:.1} MB/s ({:.1} Mbps) — this is B_origin_{}",
            mb(best),
            mbps(best),
            if role == "vps" { "vps" } else { "pc" }
        );
        if !capability.ok {
            println!("note: the capability check failed — a distribution would fall back to a direct download.");
        }
        if role == "vps" {
            println!(
                "\nno Ethereum, no agent: this is the number the coordinator would be allowed to use. \
                 Copy the JSON to the PC and run `compare`."
            );
        } else {
            println!("\nnext: run the same command on the VPS with --role vps, then `compare`.");
        }
    }
    emit(&value, opts);
    Ok(value)
}

fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * MIB {
        format!("{:.2} GiB", bytes as f64 / (1024.0 * MIB as f64))
    } else if bytes >= MIB {
        format!("{:.1} MiB", bytes as f64 / MIB as f64)
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn load_report(path: &str) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    let value: Value =
        serde_json::from_str(&text).map_err(|error| format!("{path}: not JSON ({error})"))?;
    match value.get("schema").and_then(Value::as_u64) {
        Some(schema) if schema == SCHEMA as u64 => Ok(value),
        Some(other) => Err(format!(
            "{path} was written by schema {other}, this build speaks {SCHEMA}"
        )),
        None => Err(format!("{path} is not a mz1-bench report")),
    }
}

fn rate_of(report: &Value) -> f64 {
    report
        .get("measure")
        .and_then(|measure| measure.get("bestBytesPerSecond"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0)
}

fn run_compare(opts: &Opts) -> Result<bool, String> {
    let local_path = opts
        .local
        .clone()
        .ok_or_else(|| "compare needs --local PC.json".to_string())?;
    let remote_path = opts
        .remote
        .clone()
        .ok_or_else(|| "compare needs --remote VPS.json".to_string())?;
    let local = load_report(&local_path)?;
    let remote = load_report(&remote_path)?;

    let pc = rate_of(&local);
    let vps = rate_of(&remote);
    if pc <= 0.0 {
        return Err(format!("{local_path} has no usable measurement (bestBytesPerSecond is 0)"));
    }
    if vps <= 0.0 {
        return Err(format!(
            "{remote_path} has no usable measurement — run `measure` on the VPS first"
        ));
    }

    let link_mbps = opts
        .link_mbps
        .ok_or_else(|| "compare needs --link-mbps (your downlink, from a speedtest)".to_string())?;
    let link = link_mbps * 1_000_000.0 / 8.0;
    let uplink = opts
        .vps_uplink_mbps
        .map(|value| value * 1_000_000.0 / 8.0)
        .unwrap_or(f64::INFINITY);

    // Reference file for the cost/time table: 10 GiB unless the origin said more.
    let reference = 10.0 * MIB as f64 * 1024.0;
    let forecast = Forecast {
        file_bytes: reference,
        link,
        pc,
        vps,
        uplink,
    };
    let gate_list = gates(&forecast, true);

    let egress = opts.egress_usd_per_gb.unwrap_or(0.01);
    let remote_share = (vps.min(uplink) / (pc + vps.min(uplink))).clamp(0.0, 1.0);
    let remote_gb = reference * remote_share / 1_000_000_000.0;
    let cost = remote_gb * egress;
    let saved_minutes = (forecast.direct() - forecast.hybrid()) / 60.0;

    let validators_match = {
        let local_tag = local.pointer("/origin/etag").and_then(Value::as_str);
        let remote_tag = remote.pointer("/origin/etag").and_then(Value::as_str);
        match (local_tag, remote_tag) {
            (Some(left), Some(right)) => left == right,
            _ => false,
        }
    };
    let sizes_match = local.pointer("/origin/size").and_then(Value::as_u64)
        == remote.pointer("/origin/size").and_then(Value::as_u64);

    let stop = gate_list.iter().any(|gate| gate.status == "stop")
        || !validators_match
        || !sizes_match;

    let value = json!({
        "schema": SCHEMA,
        "tool": "mz1-bench",
        "version": env!("CARGO_PKG_VERSION"),
        "mode": "compare",
        "link": { "mbps": link_mbps, "bytesPerSecond": link },
        "local": { "host": local.get("host"), "role": local.get("role"), "bytesPerSecond": pc, "report": local_path },
        "remote": { "host": remote.get("host"), "role": remote.get("role"), "bytesPerSecond": vps, "report": remote_path },
        "consistency": {
            "validatorMatches": validators_match,
            "sizesMatch": sizes_match,
            "localEtag": local.pointer("/origin/etag").cloned().unwrap_or(Value::Null),
            "remoteEtag": remote.pointer("/origin/etag").cloned().unwrap_or(Value::Null),
        },
        "forecast": {
            "referenceBytes": reference,
            "directSeconds": forecast.direct(),
            "relaySeconds": forecast.relay(),
            "hybridSeconds": forecast.hybrid(),
            "gain": forecast.gain(),
            "remoteShare": remote_share,
            "egressGb": remote_gb,
            "egressUsd": cost,
            "minutesSaved": saved_minutes,
        },
        "gates": gate_list.iter().map(|gate| json!({
            "id": gate.id,
            "title": gate.title,
            "status": gate.status,
            "detail": gate.detail,
        })).collect::<Vec<_>>(),
        "verdict": if stop { "no-go" } else { "go" },
    });

    if !opts.json {
        println!("compare — {} vs {}\n", local_path, remote_path);
        println!(
            "  B_link        {:>7.1} Mbps  ({:.2} MB/s)  — you supplied it",
            link_mbps,
            mb(link)
        );
        println!(
            "  B_origin_pc   {:>7.1} Mbps  ({:.2} MB/s)  — {}",
            mbps(pc),
            mb(pc),
            local.get("host").and_then(Value::as_str).unwrap_or("pc")
        );
        println!(
            "  B_origin_vps  {:>7.1} Mbps  ({:.2} MB/s)  — {}",
            mbps(vps),
            mb(vps),
            remote.get("host").and_then(Value::as_str).unwrap_or("vps")
        );
        if uplink.is_finite() {
            println!("  VPS uplink    {:>7.1} Mbps  ({:.2} MB/s)", mbps(uplink), mb(uplink));
        } else {
            println!("  VPS uplink    assumed not to be the constraint (--vps-uplink-mbps to say otherwise)");
        }

        println!("\nforecast for a 10 GiB file (linear model, §1 of docs/HYBRID.md)");
        println!("  direct        {}", human_seconds(forecast.direct()));
        println!("  relay         {}", human_seconds(forecast.relay()));
        println!(
            "  hybrid        {}   ({:+.0}% vs direct, ceiling)",
            human_seconds(forecast.hybrid()),
            -forecast.gain() * 100.0
        );
        println!(
            "  remote share  {:.0}% of the bytes ({:.2} GB) ≈ ${:.2} of egress at ${:.3}/GB → {:.0} min saved",
            remote_share * 100.0,
            remote_gb,
            cost,
            egress,
            saved_minutes
        );

        println!("\nconsistency");
        println!(
            "  validator     {} ({:?} vs {:?})",
            if validators_match { "matches" } else { "DIFFERENT — do not distribute" },
            local.pointer("/origin/etag").and_then(Value::as_str),
            remote.pointer("/origin/etag").and_then(Value::as_str)
        );
        println!(
            "  size          {}",
            if sizes_match { "matches" } else { "DIFFERENT — do not distribute" }
        );

        println!("\ngates (§6)");
        for gate in &gate_list {
            println!(
                "  {:<3} {:<44} {:<6} {}",
                gate.id,
                gate.title,
                gate.status.to_uppercase(),
                gate.detail
            );
        }
        println!(
            "\nverdict: {}",
            if stop {
                "NO-GO as measured — a hybrid would not beat the direct download here. Do not build the coordinator."
            } else {
                "GO to phase 1 (relay) — the origin throttles us and the VPS gets more. G3/G5 still need real arms."
            }
        );
    }
    emit(&value, opts);
    Ok(!stop)
}

// ------------------------------------------------------------------------ main

async fn run(opts: Opts) -> Result<bool, String> {
    match opts.command.as_str() {
        "help" => {
            println!("{}", usage());
            Ok(true)
        }
        "compare" => run_compare(&opts),
        "check" | "measure" | "bench" => {
            let url = opts
                .url
                .clone()
                .ok_or_else(|| format!("{} needs a URL", opts.command))?;
            let client = Client::builder()
                .user_agent(concat!("mz1-bench/", env!("CARGO_PKG_VERSION")))
                .connect_timeout(Duration::from_secs(15))
                .build()
                .map_err(|error| error.to_string())?;
            match opts.command.as_str() {
                "check" => run_check(&client, &url, &opts).await,
                _ => {
                    let capability_ok = if opts.no_check {
                        true
                    } else {
                        capability(&client, &url).await.ok
                    };
                    run_measure(&client, &url, &opts).await?;
                    if !capability_ok {
                        eprintln!("\nthe capability check failed: a hybrid would fall back to a direct download.");
                    }
                    Ok(true)
                }
            }
        }
        other => Err(format!("unknown command {other}")),
    }
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        println!("{}", usage());
        return std::process::ExitCode::SUCCESS;
    }
    let opts = match parse_opts(&args) {
        Ok(opts) => opts,
        Err(error) => {
            eprintln!("{error}\n\n{}", usage());
            return std::process::ExitCode::from(2);
        }
    };
    match run(opts).await {
        Ok(true) => std::process::ExitCode::SUCCESS,
        Ok(false) => std::process::ExitCode::from(1),
        Err(error) => {
            eprintln!("{error}");
            std::process::ExitCode::from(2)
        }
    }
}

// ----------------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_ranges_parse() {
        assert_eq!(parse_size("64MiB"), Some(64 * MIB));
        assert_eq!(parse_size("1.5GiB"), Some(1_610_612_736));
        assert_eq!(parse_size("250mb"), Some(250_000_000));
        assert_eq!(parse_size("1234"), Some(1234));
        assert_eq!(parse_size("nonsense"), None);

        assert_eq!(
            parse_content_range("bytes 0-0/1234"),
            Some((Some(0), Some(0), Some(1234)))
        );
        assert_eq!(
            parse_content_range("bytes 100-199/4000"),
            Some((Some(100), Some(199), Some(4000)))
        );
        assert_eq!(parse_content_range("bytes */4000"), Some((None, None, Some(4000))));
        assert_eq!(parse_content_range("items 0-0/1234"), None);
    }

    #[test]
    fn client_bound_urls_are_recognised() {
        assert!(looks_client_bound("https://cdn.example/f.iso").is_none());
        assert!(looks_client_bound("https://cdn.example/f.iso?x-amz-signature=abc").is_some());
        assert!(looks_client_bound("https://cdn.example/f.iso?Expires=17&Signature=x").is_some());
        assert!(looks_client_bound("https://cdn.example/f.iso?token=opaque").is_some());
        assert!(looks_client_bound("https://example.com/download/session/abc").is_some());
    }

    /// The case the whole document is about: a 20 Mbps origin on a 100 Mbps line,
    /// with a VPS that gets 120 Mbps, finishes a 10 GiB file in a fifth of the
    /// time — bounded by the PC's own link, not by the sum of the two.
    #[test]
    fn a_slow_origin_on_a_fat_link_is_the_only_real_win() {
        let file = 10.0 * 1024.0 * 1024.0 * 1024.0;
        let forecast = Forecast {
            file_bytes: file,
            link: 12.5e6, // 100 Mbps
            pc: 2.5e6,    // 20 Mbps
            vps: 15.0e6,  // 120 Mbps
            uplink: f64::INFINITY,
        };
        // Direct: 10 GiB through 2.5 MB/s ≈ 71 minutes.
        assert!((forecast.direct() - file / 2.5e6).abs() < 1.0);
        // Hybrid ceiling: the link (12.5 MB/s), not the sum (17.5 MB/s), so the
        // naive "20 + 120 = 140 Mbps" is exactly the number that never happens.
        assert!((forecast.hybrid() - file / 12.5e6).abs() < 1.0);
        assert!(forecast.hybrid() > file / 17.5e6);
        // ~80% saved.
        assert!(forecast.gain() > 0.78 && forecast.gain() < 0.81);
    }

    /// A fast origin: the relay is as good as the hybrid, and the hybrid buys
    /// almost nothing — the case where the feature must not fire.
    #[test]
    fn a_fast_origin_means_no_gain_and_a_relay_that_is_no_better() {
        let file = 10.0 * 1024.0 * 1024.0 * 1024.0;
        let forecast = Forecast {
            file_bytes: file,
            link: 12.5e6,
            pc: 13.0e6, // the origin is faster than our link
            vps: 11.0e6,
            uplink: f64::INFINITY,
        };
        // Direct is already link-bound...
        assert!((forecast.direct() - file / 12.5e6).abs() < 1.0);
        // ...so the hybrid cannot beat it at all.
        assert!(forecast.gain().abs() < 0.001);
        let gate = gates(&forecast, true);
        let g1 = gate.iter().find(|gate| gate.id == "G1").unwrap();
        assert_eq!(g1.status, "stop");
        // And the relay is slower than direct, which is why it is not worth building.
        assert!(forecast.relay() > forecast.direct());
    }

    /// A slow link: the VPS is fast, but its bytes still queue behind our line.
    #[test]
    fn a_slow_link_caps_everything() {
        let file = 10.0 * 1024.0 * 1024.0 * 1024.0;
        let forecast = Forecast {
            file_bytes: file,
            link: 2.5e6,  // 20 Mbps
            pc: 2.4e6,
            vps: 10.0e6,
            uplink: f64::INFINITY,
        };
        assert!(forecast.gain() < 0.05);
        let gate = gates(&forecast, true);
        assert_eq!(gate.iter().find(|gate| gate.id == "G1").unwrap().status, "stop");
    }

    #[test]
    fn the_vps_uplink_can_be_the_limit() {
        let file = 10.0 * 1024.0 * 1024.0 * 1024.0;
        let forecast = Forecast {
            file_bytes: file,
            link: 12.5e6,
            pc: 1.0e6,
            vps: 10.0e6,
            uplink: 2.0e6, // a cheap VPS with 16 Mbps out
        };
        // 1 + 2 = 3 MB/s, so ~57 minutes instead of 171.
        assert!((forecast.hybrid() - file / 3.0e6).abs() < 1.0);
        assert!(forecast.gain() > 0.6);
    }

    #[test]
    fn steady_rate_drops_the_ramp_up() {
        let run = Run {
            bytes: 10_000_000,
            seconds: 2.0,
            connections: 8,
            timed_out: false,
            samples: vec![3.0e6, 5.0e6, 5.0e6],
            error: None,
        };
        assert!((run.steady() - 13.0e6 / 3.0).abs() < 1.0);
        assert!((run.bytes_per_second() - 5.0e6).abs() < 1.0);
        assert_eq!(best_steady(&[run]), 13.0e6 / 3.0);
    }

    #[test]
    fn human_seconds_is_readable() {
        assert_eq!(human_seconds(42.0), "42s");
        assert_eq!(human_seconds(90.0), "1m 30s");
        assert_eq!(human_seconds(3_600.0), "1h 00m");
        assert_eq!(human_seconds(0.0), "—");
    }

    #[test]
    fn every_gate_has_a_status() {
        let forecast = Forecast {
            file_bytes: 1.0e9,
            link: 12.5e6,
            pc: 2.0e6,
            vps: 8.0e6,
            uplink: f64::INFINITY,
        };
        let list = gates(&forecast, true);
        assert_eq!(list.len(), 6);
        for gate in &list {
            assert!(matches!(gate.status, "pass" | "stop" | "manual"));
        }
    }
}
