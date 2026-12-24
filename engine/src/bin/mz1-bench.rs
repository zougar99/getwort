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

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde::Serialize;
use sha2::{Digest, Sha256};
use reqwest::header::{
    ACCEPT_RANGES, AUTHORIZATION, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE,
    ETAG, LAST_MODIFIED, RANGE,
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

/// `a1b2·c3d4` — the same shape the Finished page shows.
fn short_hash(hash: &str) -> String {
    if hash.len() < 8 {
        return hash.to_string();
    }
    format!("{}·{}", &hash[..4], &hash[4..8])
}

fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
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
    // relay / agent
    agent: Option<String>,
    token: Option<String>,
    bind: Option<String>,
    port: Option<u16>,
    dir: Option<String>,
    max_bytes: Option<u64>,
    direct_bps: Option<f64>,
    direct: bool,
    keep: bool,
    allow_loopback: bool,
    timeout: Option<u64>,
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
            "--agent" => opts.agent = Some(next("--agent")?),
            "--token" => opts.token = Some(next("--token")?),
            "--bind" => opts.bind = Some(next("--bind")?),
            "--port" => {
                opts.port = Some(
                    next("--port")?
                        .parse()
                        .map_err(|_| "--port wants a number".to_string())?,
                )
            }
            "--dir" => opts.dir = Some(next("--dir")?),
            "--max-bytes" => {
                let value = next("--max-bytes")?;
                opts.max_bytes =
                    Some(parse_size(&value).ok_or_else(|| format!("bad size: {value}"))?);
            }
            "--direct-bps" => {
                opts.direct_bps = Some(
                    next("--direct-bps")?
                        .parse()
                        .map_err(|_| "--direct-bps wants a number".to_string())?,
                )
            }
            "--timeout" => {
                opts.timeout = Some(
                    next("--timeout")?
                        .parse()
                        .map_err(|_| "--timeout wants a number".to_string())?,
                )
            }
            "--direct" => opts.direct = true,
            "--allow-loopback" => opts.allow_loopback = true,
            "--keep" => opts.keep = true,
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
        "check" | "measure" | "bench" | "relay" => {
            opts.url = positional.first().cloned();
        }
        "agent" => {}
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
  mz1-bench agent   --dir DIR --token T [--bind 0.0.0.0] [--port 5199] [--max-bytes 64GiB]
  mz1-bench relay   <url> --agent URL --token T [--direct | --direct-bps N] [--keep]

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

RELAY (phase 1 of docs/HYBRID.md: agent fetches once, you pull it back)
  --agent URL                the agent's base URL, e.g. http://vps.example:5199
  --token T                  the token the agent printed (bearer, both directions)
  --dir PATH                 agent: where the files land (default ./getwort-relay)
  --bind IP                  agent: default 127.0.0.1 (0.0.0.0 needs a good reason)
  --port N                   agent: default 5199
  --max-bytes 64GiB          agent: refuse anything bigger (disk guard)
  --direct                   relay: also measure the direct download for the gain
  --direct-bps N             relay: reuse a number from an earlier `measure`
  --keep                     relay: keep the job on the agent instead of deleting it
  --allow-loopback           agent: let jobs point at 127.0.0.1 (off by default)
  --timeout 7200             relay: give up waiting for the agent after N seconds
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
    /// SHA-256 of the bytes this run actually pulled, when it was asked to hash.
    /// Only meaningful when `bytes` covers the whole file.
    digest: Option<String>,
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
    hash: bool,
) -> Run {
    let budget = match size {
        Some(size) => budget.min(size),
        None => budget,
    };
    let connections = connections.max(1);
    let counter = Arc::new(AtomicU64::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let failure: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let hasher = Arc::new(Mutex::new(Sha256::new()));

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
        let hasher = hasher.clone();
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
                        if hash {
                            hasher.lock().unwrap().update(&bytes);
                        }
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
    let bytes = counter.load(Ordering::Relaxed);
    let digest = if hash && bytes > 0 {
        let mut guard = hasher.lock().unwrap();
        Some(to_hex(guard.finalize_reset().as_slice()))
    } else {
        None
    };
    Run {
        bytes,
        seconds: started.elapsed().as_secs_f64(),
        connections,
        timed_out,
        samples,
        error,
        digest,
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
    hash: bool,
) -> Vec<Run> {
    let mut runs = Vec::new();
    for index in 0..reps.max(1) {
        // Alternate nothing inside one arm: each run is the same shape, and the
        // best steady rate is what the origin actually gave us.
        let run = measure_once(client, url, size, budget, seconds, connections, hash).await;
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


// ----------------------------------------------------------------- relay agent
//
// Phase 1 of docs/HYBRID.md: a **relay** instead of a coordinator. The agent
// fetches the file once, hashes it, and serves it back with Range support, so
// the PC's last leg is the only thing between the VPS copy and the disk. It is
// the reference implementation of the speed claim and the simplest thing that
// can verify a round trip end to end.

mod agent {
    use super::*;
    use axum::body::{Body, Bytes};
    use axum::extract::{Path as AxumPath, State};
    use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
    use axum::response::{IntoResponse, Response};
    use axum::routing::{get, post};
    use axum::{middleware, Json, Router};
    use std::collections::HashMap;
    use std::path::PathBuf;
    use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt, SeekFrom};

    #[derive(Clone)]
    pub struct Config {
        pub dir: PathBuf,
        pub bind: String,
        pub port: u16,
        pub token: String,
        pub max_bytes: u64,
        /// Off by default: an agent is not a proxy for this machine's loopback.
        pub allow_loopback: bool,
    }

    /// What the PC sees about a job.
    #[derive(Clone, Debug, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct JobView {
        pub id: String,
        pub url: String,
        /// `fetching` | `ready` | `failed`
        pub state: String,
        pub bytes: u64,
        pub total: Option<u64>,
        pub etag: Option<String>,
        pub sha256: Option<String>,
        pub error: Option<String>,
        pub started_at: u64,
        pub finished_at: Option<u64>,
        pub file_name: String,
    }

    #[derive(Clone)]
    struct Job {
        view: JobView,
        path: PathBuf,
    }

    #[derive(Clone)]
    pub struct Agent {
        config: Config,
        jobs: Arc<Mutex<HashMap<String, Job>>>,
        client: reqwest::Client,
    }

    impl Agent {
        pub fn new(config: Config) -> anyhow::Result<Self> {
            std::fs::create_dir_all(&config.dir)?;
            let client = reqwest::Client::builder()
                .user_agent(concat!("getwort-agent/", env!("CARGO_PKG_VERSION")))
                .connect_timeout(Duration::from_secs(20))
                .build()?;
            Ok(Self {
                config,
                jobs: Arc::new(Mutex::new(HashMap::new())),
                client,
            })
        }

        fn view(&self, id: &str) -> Option<JobView> {
            self.jobs
                .lock()
                .unwrap()
                .get(id)
                .map(|job| job.view.clone())
        }

        fn update(&self, id: &str, patch: impl FnOnce(&mut JobView)) {
            if let Some(job) = self.jobs.lock().unwrap().get_mut(id) {
                patch(&mut job.view);
            }
        }

        pub fn job_count(&self) -> usize {
            self.jobs.lock().unwrap().len()
        }
    }

    fn now_ms() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis() as u64)
            .unwrap_or(0)
    }

    fn new_id() -> String {
        uuid::Uuid::new_v4()
            .simple()
            .to_string()
            .chars()
            .take(12)
            .collect()
    }

    /// Name it `problem`, not `error`: every handler also binds `Err(error)`, and
    /// a local binding shadows a function of the same name.
    fn problem(status: StatusCode, message: &str) -> Response {
        (status, Json(json!({ "error": message }))).into_response()
    }

    /// Bearer auth on every route. An agent with no token is refused at startup,
    /// not here, so this only ever compares.
    async fn require_token(
        State(config): State<Config>,
        request: axum::extract::Request,
        next: middleware::Next,
    ) -> Response {
        let presented = request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .map(str::trim)
            .unwrap_or_default();
        if presented == config.token {
            next.run(request).await
        } else {
            problem(StatusCode::UNAUTHORIZED, "missing or wrong bearer token")
        }
    }

    pub fn router(agent: Agent) -> Router {
        Router::new()
            .route("/health", get(health))
            .route("/job", post(create_job))
            .route("/job/:id", get(job_status).delete(delete_job))
            .route("/job/:id/data", get(job_data))
            .with_state(agent.clone())
            .layer(middleware::from_fn_with_state(agent.config.clone(), require_token))
    }

    pub async fn serve(config: Config) -> anyhow::Result<()> {
        let agent = Agent::new(config.clone())?;
        let app = router(agent.clone());
        let listener = tokio::net::TcpListener::bind((config.bind.as_str(), config.port)).await?;
        let address = listener.local_addr()?;
        println!(
            "agent listening on http://{address} · dir {} · max {} · token {}",
            config.dir.display(),
            format_bytes(config.max_bytes),
            config.token
        );
        if config.bind != "127.0.0.1" && config.bind != "localhost" {
            println!("warning: bound to {} — anyone with the token can use this machine", config.bind);
        }
        axum::serve(listener, app).await?;
        Ok(())
    }

    async fn health(State(agent): State<Agent>) -> Json<Value> {
        Json(json!({
            "ok": true,
            "tool": "mz1-bench-agent",
            "version": env!("CARGO_PKG_VERSION"),
            "jobs": agent.job_count(),
            "dir": agent.config.dir.to_string_lossy(),
            "maxBytes": agent.config.max_bytes,
        }))
    }

    async fn create_job(State(agent): State<Agent>, Json(body): Json<Value>) -> Response {
        let url = body
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return problem(StatusCode::BAD_REQUEST, "only http(s) URLs can be fetched");
        }
        // SSRF guard: this machine is not a proxy for whoever holds the token.
        if let Some(host) = url.split('/').nth(2) {
            let host = host.split(':').next().unwrap_or_default().to_ascii_lowercase();
            let loopback = host == "localhost"
                || host == "[::1]"
                || host == "::1"
                || host.starts_with("127.")
                || host.starts_with("169.254.");
            if loopback && !agent.config.allow_loopback {
                return problem(
                    StatusCode::BAD_REQUEST,
                    "loopback and link-local hosts are refused (start the agent with --allow-loopback if that is really what you want)",
                );
            }
        }
        let expected = body.get("expectedSize").and_then(Value::as_u64);
        if let Some(expected) = expected {
            if expected > agent.config.max_bytes {
                return problem(StatusCode::PAYLOAD_TOO_LARGE, "expectedSize is above the agent's max-bytes");
            }
        }

        let id = new_id();
        let path = agent.config.dir.join(format!("{id}.bin"));
        let file_name = url
            .split('?')
            .next()
            .unwrap_or(&url)
            .rsplit('/')
            .find(|part| !part.is_empty())
            .unwrap_or("file.bin")
            .to_string();
        let view = JobView {
            id: id.clone(),
            url: url.clone(),
            state: "fetching".to_string(),
            bytes: 0,
            total: expected,
            etag: None,
            sha256: None,
            error: None,
            started_at: now_ms(),
            finished_at: None,
            file_name,
        };
        agent.jobs.lock().unwrap().insert(
            id.clone(),
            Job {
                view: view.clone(),
                path: path.clone(),
            },
        );

        let fetch_agent = agent.clone();
        let fetch_id = id.clone();
        tokio::spawn(async move {
            fetch(fetch_agent, fetch_id, url, path).await;
        });

        (StatusCode::ACCEPTED, Json(json!(view))).into_response()
    }

    /// Download the whole file once, hash it, then publish it.
    async fn fetch(agent: Agent, id: String, url: String, path: PathBuf) {
        let part = path.with_extension("bin.part");
        let fail = |agent: &Agent, message: String| {
            agent.update(&id, |view| {
                view.state = "failed".to_string();
                view.error = Some(message);
                view.finished_at = Some(now_ms());
            });
        };

        let response = match agent.client.get(&url).send().await {
            Ok(response) => response,
            Err(error) => return fail(&agent, format!("request failed: {error}")),
        };
        let status = response.status().as_u16();
        if status != 200 && status != 206 {
            return fail(&agent, format!("origin answered {status}"));
        }
        let etag = response
            .headers()
            .get(header::ETAG)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let total = response
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok())
            .or_else(|| {
                response
                    .headers()
                    .get(header::CONTENT_RANGE)
                    .and_then(|value| value.to_str().ok())
                    .and_then(parse_content_range)
                    .and_then(|(_, _, total)| total)
            });
        if let Some(total) = total {
            if total > agent.config.max_bytes {
                return fail(
                    &agent,
                    format!(
                        "the file is {} but the agent's --max-bytes is {}",
                        format_bytes(total),
                        format_bytes(agent.config.max_bytes)
                    ),
                );
            }
        }
        agent.update(&id, |view| {
            view.etag = etag.clone();
            // 200 means Content-Length; a 206 without it is unusual, keep what we found.
            if view.total.is_none() {
                view.total = total;
            }
        });

        let mut file = match tokio::fs::File::create(&part).await {
            Ok(file) => file,
            Err(error) => return fail(&agent, format!("cannot write {}: {error}", part.display())),
        };
        let mut stream = response.bytes_stream();
        let mut written = 0u64;
        while let Some(chunk) = stream.next().await {
            let bytes = match chunk {
                Ok(bytes) => bytes,
                Err(error) => return fail(&agent, format!("read failed: {error}")),
            };
            written += bytes.len() as u64;
            if written > agent.config.max_bytes {
                drop(file);
                let _ = tokio::fs::remove_file(&part).await;
                return fail(&agent, "the download crossed --max-bytes, stopped".to_string());
            }
            if let Err(error) = file.write_all(&bytes).await {
                drop(file);
                let _ = tokio::fs::remove_file(&part).await;
                return fail(&agent, format!("write failed: {error}"));
            }
            agent.update(&id, |view| view.bytes = written);
        }
        if let Err(error) = file.flush().await {
            drop(file);
            let _ = tokio::fs::remove_file(&part).await;
            return fail(&agent, format!("flush failed: {error}"));
        }
        drop(file);

        if let Some(total) = total {
            if written != total {
                let _ = tokio::fs::remove_file(&part).await;
                return fail(
                    &agent,
                    format!("the origin sent {written} of {total} bytes"),
                );
            }
        }

        // Hash the file we are about to serve: this is what G5 compares against.
        let part_for_hash = part.clone();
        let hash = tokio::task::spawn_blocking(move || {
            getwort_engine::job::hash_file(&part_for_hash.to_string_lossy(), "sha256")
        })
        .await;
        let hash = match hash {
            Ok(Ok(hash)) => hash,
            Ok(Err(error)) => return fail(&agent, format!("hashing failed: {error}")),
            Err(error) => return fail(&agent, format!("hashing crashed: {error}")),
        };
        if let Err(error) = tokio::fs::rename(&part, &path).await {
            return fail(&agent, format!("cannot publish the file: {error}"));
        }
        agent.update(&id, |view| {
            view.state = "ready".to_string();
            view.bytes = written;
            view.total = Some(written);
            view.sha256 = Some(hash);
            view.finished_at = Some(now_ms());
        });
    }

    async fn job_status(State(agent): State<Agent>, AxumPath(id): AxumPath<String>) -> Response {
        match agent.view(&id) {
            Some(view) => Json(json!(view)).into_response(),
            None => problem(StatusCode::NOT_FOUND, "no such job"),
        }
    }

    async fn delete_job(State(agent): State<Agent>, AxumPath(id): AxumPath<String>) -> Response {
        let removed = agent.jobs.lock().unwrap().remove(&id);
        match removed {
            Some(job) => {
                let _ = tokio::fs::remove_file(&job.path).await;
                let _ = tokio::fs::remove_file(job.path.with_extension("bin.part")).await;
                Json(json!({ "ok": true, "id": id })).into_response()
            }
            None => problem(StatusCode::NOT_FOUND, "no such job"),
        }
    }

    /// Serve the finished file, with Range support: the PC's pull uses the same
    /// eight-connection measurement as any other URL.
    async fn job_data(
        State(agent): State<Agent>,
        AxumPath(id): AxumPath<String>,
        headers: HeaderMap,
    ) -> Response {
        let job = {
            let jobs = agent.jobs.lock().unwrap();
            jobs.get(&id).cloned()
        };
        let Some(job) = job else {
            return problem(StatusCode::NOT_FOUND, "no such job");
        };
        if job.view.state != "ready" {
            return problem(StatusCode::CONFLICT, "the job is not ready yet");
        }
        let total = match std::fs::metadata(&job.path) {
            Ok(meta) => meta.len(),
            Err(error) => return problem(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
        };
        if total == 0 {
            return problem(StatusCode::CONFLICT, "the file is empty");
        }

        let wanted = headers
            .get(header::RANGE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().strip_prefix("bytes="))
            .and_then(|spec| spec.split_once('-'))
            .map(|(start, end)| (start.trim().to_string(), end.trim().to_string()));

        let (start, end, partial) = match wanted {
            Some((start, end)) => {
                let start = start.parse::<u64>().unwrap_or(0);
                if start >= total {
                    let mut response = problem(StatusCode::RANGE_NOT_SATISFIABLE, "range beyond the file");
                    response.headers_mut().insert(
                        header::CONTENT_RANGE,
                        HeaderValue::from_str(&format!("bytes */{total}")).unwrap(),
                    );
                    return response;
                }
                let end = if end.is_empty() {
                    total - 1
                } else {
                    end.parse::<u64>().unwrap_or(total - 1).min(total - 1)
                };
                (start, end, true)
            }
            None => (0, total - 1, false),
        };
        let count = end - start + 1;

        let mut file = match tokio::fs::File::open(&job.path).await {
            Ok(file) => file,
            Err(error) => return problem(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
        };
        if start > 0 {
            if let Err(error) = file.seek(SeekFrom::Start(start)).await {
                return problem(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string());
            }
        }

        let stream = futures_util::stream::unfold((file, count), |(mut file, left)| async move {
            if left == 0 {
                return None;
            }
            let take = left.min(256 * 1024) as usize;
            let mut buffer = vec![0u8; take];
            match file.read_exact(&mut buffer).await {
                Ok(_) => {
                    let chunk: Bytes = Bytes::from(buffer);
                    Some((Ok::<Bytes, std::io::Error>(chunk), (file, left - take as u64)))
                }
                Err(error) => Some((Err(error), (file, 0))),
            }
        });

        let mut response = Response::new(Body::from_stream(stream));
        *response.status_mut() = if partial {
            StatusCode::PARTIAL_CONTENT
        } else {
            StatusCode::OK
        };
        let headers = response.headers_mut();
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/octet-stream"));
        headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
        headers.insert(
            header::CONTENT_LENGTH,
            HeaderValue::from_str(&count.to_string()).unwrap(),
        );
        if partial {
            headers.insert(
                header::CONTENT_RANGE,
                HeaderValue::from_str(&format!("bytes {start}-{end}/{total}")).unwrap(),
            );
        }
        if let Some(hash) = &job.view.sha256 {
            if let Ok(value) = HeaderValue::from_str(hash) {
                headers.insert(header::ETAG, value);
            }
        }
        response
    }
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
    let runs = measure(client, url, capability.size, budget, seconds, reps, connections, false).await;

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


// --------------------------------------------------------------- relay driver

fn random_token() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

async fn run_agent(opts: &Opts) -> Result<(), String> {
    let dir = opts
        .dir
        .clone()
        .unwrap_or_else(|| "getwort-relay".to_string());
    let bind = opts.bind.clone().unwrap_or_else(|| "127.0.0.1".to_string());
    let token = opts
        .token
        .clone()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(random_token);
    let config = agent::Config {
        dir: PathBuf::from(dir),
        bind,
        port: opts.port.unwrap_or(5199),
        token,
        max_bytes: opts.max_bytes.unwrap_or(64 * 1024 * MIB),
        allow_loopback: opts.allow_loopback,
    };
    if config.token.len() < 8 {
        return Err("--token must be at least 8 characters: it is the only door".to_string());
    }
    agent::serve(config).await.map_err(|error| error.to_string())
}

/// The PC side of phase 1: ask the agent to fetch the file, wait, then pull it
/// back over the same measurement path as every other URL.
async fn run_relay(client: &Client, url: &str, opts: &Opts) -> Result<Value, String> {
    let base = opts
        .agent
        .clone()
        .ok_or_else(|| "relay needs --agent http://vps:5199".to_string())?
        .trim_end_matches('/')
        .to_string();
    let token = opts
        .token
        .clone()
        .ok_or_else(|| "relay needs --token (the one the agent printed)".to_string())?;
    let bearer = format!("Bearer {token}");

    // 1. Ask for the job.
    let created = client
        .post(format!("{base}/job"))
        .header(AUTHORIZATION, bearer.clone())
        .header(CONTENT_TYPE, "application/json")
        .body(json!({ "url": url }).to_string())
        .send()
        .await
        .map_err(|error| format!("cannot reach the agent at {base}: {error}"))?;
    let status = created.status();
    let text = created.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("the agent refused the job ({status}): {text}"));
    }
    let view: Value = serde_json::from_str(&text).map_err(|error| format!("agent answered junk: {error}"))?;
    let id = view
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| "the agent did not return an id".to_string())?
        .to_string();
    let status_url = format!("{base}/job/{id}");
    if !opts.json {
        println!("relay — {url}");
        println!("  agent    {base} · job {id}");
    }

    // 2. Wait for the fetch, printing progress (this is the VPS→origin leg).
    let deadline = Duration::from_secs(opts.timeout.unwrap_or(7200));
    let started = Instant::now();
    let mut polls = 0u32;
    let view = loop {
        tokio::time::sleep(Duration::from_millis(750)).await;
        polls += 1;
        let response = client
            .get(&status_url)
            .header(AUTHORIZATION, bearer.clone())
            .send()
            .await
            .map_err(|error| format!("lost the agent: {error}"))?;
        let text = response.text().await.unwrap_or_default();
        let view: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        match view.get("state").and_then(Value::as_str).unwrap_or("") {
            "ready" => break view,
            "failed" => {
                return Err(format!(
                    "the agent could not fetch it: {}",
                    view.get("error").and_then(Value::as_str).unwrap_or("unknown")
                ))
            }
            "" => return Err(format!("the agent answered {text}")),
            _ => {
                if !opts.json && polls % 4 == 0 {
                    let bytes = view.get("bytes").and_then(Value::as_u64).unwrap_or(0);
                    let total = view.get("total").and_then(Value::as_u64);
                    let rate = bytes as f64 / started.elapsed().as_secs_f64().max(0.001);
                    match total {
                        Some(total) if total > 0 => println!(
                            "  fetch    {} / {} ({:.0}%) at {:.1} MB/s",
                            format_bytes(bytes),
                            format_bytes(total),
                            bytes as f64 / total as f64 * 100.0,
                            mb(rate)
                        ),
                        _ => println!("  fetch    {} at {:.1} MB/s", format_bytes(bytes), mb(rate)),
                    }
                }
            }
        }
        if started.elapsed() > deadline {
            return Err(format!(
                "the agent did not finish within {}s — it keeps fetching in the background, \
                 check `{status_url}` later",
                deadline.as_secs()
            ));
        }
    };

    let size = view.get("bytes").and_then(Value::as_u64).unwrap_or(0);
    let agent_hash = view.get("sha256").and_then(Value::as_str).map(str::to_string);
    let finished = view.get("finishedAt").and_then(Value::as_u64).unwrap_or(0);
    let agent_started = view.get("startedAt").and_then(Value::as_u64).unwrap_or(0);
    let fetch_seconds = finished.saturating_sub(agent_started) as f64 / 1000.0;
    let fetch_bps = if fetch_seconds > 0.0 {
        size as f64 / fetch_seconds
    } else {
        0.0
    };

    // 3. Pull it back. A small file is pulled whole on one connection, which is
    //    also what lets us verify the bytes; a big one is measured on N.
    let budget = opts.bytes.unwrap_or(64 * MIB);
    let seconds = opts.seconds.unwrap_or(30).clamp(1, 600);
    let whole_file = size > 0 && size <= budget;
    let connections = if whole_file {
        1
    } else {
        opts.connections.unwrap_or(8).clamp(1, 32)
    };
    let reps = if whole_file { 1 } else { opts.reps.unwrap_or(1).clamp(1, 10) };

    // The data endpoint is behind the token, so the measuring client carries it.
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        AUTHORIZATION,
        reqwest::header::HeaderValue::from_str(&bearer).map_err(|error| error.to_string())?,
    );
    let pull_client = Client::builder()
        .default_headers(headers)
        .user_agent(concat!("mz1-bench/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|error| error.to_string())?;
    let data_url = format!("{status_url}/data");
    let runs = measure(
        &pull_client,
        &data_url,
        Some(size),
        budget,
        seconds,
        reps,
        if whole_file { 1 } else { connections },
        whole_file,
    )
    .await;
    let pull_bps = best_steady(&runs);
    let pulled_digest = runs.iter().find_map(|run| run.digest.clone());
    let pulled_all = runs
        .iter()
        .filter(|run| run.error.is_none())
        .map(|run| run.bytes)
        .max()
        .unwrap_or(0);
    let pulled_seconds = runs
        .iter()
        .filter(|run| run.error.is_none())
        .map(|run| run.seconds)
        .fold(0.0, f64::max);
    let verified = whole_file
        && pulled_all == size
        && matches!((&pulled_digest, &agent_hash), (Some(ours), Some(theirs)) if ours == theirs);

    // 4. The comparison. Sequential relay is what phase 1 actually is; the
    //    pipelined number is the floor a coordinator could reach (phase 2).
    let relay_seconds = fetch_seconds + pulled_seconds;
    let pipelined_seconds = fetch_seconds.max(pulled_seconds);
    let direct_bps = if opts.direct {
        let capability = capability(client, url).await;
        let runs = measure(client, url, capability.size, budget, seconds, 1, connections, false).await;
        best_steady(&runs)
    } else {
        opts.direct_bps.unwrap_or(0.0)
    };
    let direct_seconds = if direct_bps > 0.0 {
        size as f64 / direct_bps
    } else {
        0.0
    };
    let gain_sequential = if direct_seconds > 0.0 {
        (direct_seconds - relay_seconds) / direct_seconds
    } else {
        0.0
    };
    let gain_pipelined = if direct_seconds > 0.0 {
        (direct_seconds - pipelined_seconds) / direct_seconds
    } else {
        0.0
    };

    let g3 = if direct_bps <= 0.0 {
        "manual"
    } else if gain_sequential >= 0.25 || gain_pipelined >= 0.25 {
        "pass"
    } else {
        "stop"
    };
    let g5 = if !whole_file {
        "manual"
    } else if verified {
        "pass"
    } else {
        "stop"
    };

    let value = json!({
        "schema": SCHEMA,
        "tool": "mz1-bench",
        "version": env!("CARGO_PKG_VERSION"),
        "mode": "relay",
        "url": url,
        "agent": base,
        "job": id,
        "size": size,
        "fetch": { "seconds": fetch_seconds, "bytesPerSecond": fetch_bps, "sha256": agent_hash },
        "pull": {
            "seconds": pulled_seconds,
            "bytesPerSecond": pull_bps,
            "bytes": pulled_all,
            "connections": connections,
            "wholeFile": whole_file,
            "sha256": pulled_digest,
            "errors": runs.iter().filter_map(|run| run.error.clone()).collect::<Vec<_>>(),
        },
        "relay": { "sequentialSeconds": relay_seconds, "pipelinedSeconds": pipelined_seconds },
        "direct": { "bytesPerSecond": direct_bps, "seconds": direct_seconds, "measured": opts.direct },
        "gain": { "sequential": gain_sequential, "pipelined": gain_pipelined },
        "verify": { "wholeFile": whole_file, "identical": verified },
        "gates": [ { "id": "G3", "status": g3 }, { "id": "G5", "status": g5 } ],
    });

    if !opts.json {
        println!(
            "\n  agent fetch  {} in {} → {:.1} MB/s   (B_origin_vps)",
            format_bytes(size),
            human_seconds(fetch_seconds),
            mb(fetch_bps)
        );
        println!(
            "  pull         {} in {} → {:.1} MB/s   ({} connection{})",
            format_bytes(pulled_all),
            human_seconds(pulled_seconds),
            mb(pull_bps),
            if whole_file { 1 } else { connections },
            if whole_file || connections == 1 { "" } else { "s" }
        );
        println!(
            "  relay total  {}   (fetch then pull, sequential — phase 1)",
            human_seconds(relay_seconds)
        );
        println!(
            "  pipelined    {}   (the floor a coordinator could reach — phase 2)",
            human_seconds(pipelined_seconds)
        );
        if direct_bps > 0.0 {
            println!(
                "  direct       {} at {:.1} MB/s{}",
                human_seconds(direct_seconds),
                mb(direct_bps),
                if opts.direct { " (measured now)" } else { " (from --direct-bps)" }
            );
            println!(
                "  gain         {:+.0}% sequential, {:+.0}% pipelined",
                gain_sequential * 100.0,
                gain_pipelined * 100.0
            );
        } else {
            println!("  direct       not measured — pass --direct (or --direct-bps N) to compare");
        }
        println!(
            "\n  sha256       {}",
            match (&pulled_digest, &agent_hash) {
                (Some(ours), Some(theirs)) if ours == theirs && verified =>
                    format!("{} — verified, identical to what the agent fetched", short_hash(ours)),
                (Some(ours), Some(theirs)) if ours == theirs =>
                    format!("{} — matches, but the pull was partial", short_hash(ours)),
                (Some(_), Some(_)) => "MISMATCH — do not trust this path".to_string(),
                _ => "not verified (pass --bytes ≥ the file size to hash the whole pull)".to_string(),
            }
        );
        println!("\n  gates: G3 {g3}, G5 {g5}");
        if g3 == "stop" {
            println!("  verdict: no gain over the direct download on this origin — the relay is not worth running here.");
        }
    }
    emit(&value, opts);

    // 5. Free the VPS disk unless asked to keep the job.
    if !opts.keep && verified {
        let _ = client
            .delete(&status_url)
            .header(AUTHORIZATION, bearer)
            .send()
            .await;
    } else if !opts.json {
        println!("  job left on the agent: {status_url} ({} to delete)", "DELETE".to_string());
    }
    Ok(value)
}

// ------------------------------------------------------------------------ main

async fn run(opts: Opts) -> Result<bool, String> {
    match opts.command.as_str() {
        "help" => {
            println!("{}", usage());
            Ok(true)
        }
        "compare" => run_compare(&opts),
        "agent" => match run_agent(&opts).await {
            Ok(()) => Ok(true),
            Err(error) => Err(error),
        },
        "relay" => {
            let url = opts
                .url
                .clone()
                .ok_or_else(|| "relay needs a URL to fetch".to_string())?;
            let client = Client::builder()
                .user_agent(concat!("mz1-bench/", env!("CARGO_PKG_VERSION")))
                .connect_timeout(Duration::from_secs(15))
                .build()
                .map_err(|error| error.to_string())?;
            run_relay(&client, &url, &opts).await.map(|_| true)
        }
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

    // ------------------------------------------------------- relay (phase 1)

    /// A source server that serves one payload, like the origin in a real run.
    async fn serve_payload(axum::extract::State(data): axum::extract::State<Arc<Vec<u8>>>) -> axum::response::Response {
        axum::response::Response::builder()
            .status(200)
            .header(CONTENT_LENGTH, data.len().to_string())
            .body(axum::body::Body::from(data.as_ref().clone()))
            .unwrap()
    }

    async fn spawn_source(payload: Vec<u8>) -> String {
        let router = axum::Router::new()
            .route("/file.bin", axum::routing::get(serve_payload))
            .with_state(Arc::new(payload));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        format!("http://{address}/file.bin")
    }

    /// Start an agent on a random port; returns its base URL and a handle.
    async fn spawn_agent(dir: &std::path::Path, token: &str, max_bytes: u64) -> (String, agent::Agent) {
        let config = agent::Config {
            dir: dir.to_path_buf(),
            bind: "127.0.0.1".to_string(),
            port: 0,
            token: token.to_string(),
            max_bytes,
            // the test origin lives on 127.0.0.1
            allow_loopback: true,
        };
        let agent = agent::Agent::new(config).unwrap();
        let app = agent::router(agent.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{address}"), agent)
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "getwort-relay-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_millis())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    async fn wait_ready(client: &Client, base: &str, id: &str, token: &str) -> Value {
        let bearer = format!("Bearer {token}");
        let mut view = Value::Null;
        for _ in 0..300 {
            tokio::time::sleep(Duration::from_millis(40)).await;
            let text = client
                .get(format!("{base}/job/{id}"))
                .header(AUTHORIZATION, bearer.clone())
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap();
            view = serde_json::from_str(&text).unwrap_or(Value::Null);
            match view.get("state").and_then(Value::as_str).unwrap_or("") {
                "ready" | "failed" => break,
                _ => {}
            }
        }
        view
    }

    /// G5 in miniature: what the agent fetches is exactly what the PC pulls back,
    /// byte for byte, and it says so with the same hash — including a ranged read.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_agent_fetches_hashes_and_serves_the_same_bytes() {
        let payload: Vec<u8> = (0..200_000u32).map(|index| (index % 251) as u8).collect();
        let source = spawn_source(payload.clone()).await;
        let dir = temp_dir("round-trip");
        let (base, agent) = spawn_agent(&dir, "test-token-123", 10 * MIB).await;
        let client = Client::new();
        let bearer = format!("Bearer {}", "test-token-123");

        // No token, no job.
        let refused = client
            .post(format!("{base}/job"))
            .header(CONTENT_TYPE, "application/json")
            .body(json!({ "url": source }).to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(refused.status().as_u16(), 401);

        // With the token: accepted, then ready.
        let created = client
            .post(format!("{base}/job"))
            .header(AUTHORIZATION, bearer.clone())
            .header(CONTENT_TYPE, "application/json")
            .body(json!({ "url": source }).to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(created.status().as_u16(), 202);
        let text = created.text().await.unwrap();
        let created: Value = serde_json::from_str(&text).unwrap();
        let id = created.get("id").and_then(Value::as_str).unwrap().to_string();

        let view = wait_ready(&client, &base, &id, "test-token-123").await;
        assert_eq!(view.get("state").and_then(Value::as_str), Some("ready"), "{view}");
        assert_eq!(view.get("bytes").and_then(Value::as_u64), Some(payload.len() as u64));
        assert_eq!(
            view.get("total").and_then(Value::as_u64),
            Some(payload.len() as u64)
        );
        let claimed = view.get("sha256").and_then(Value::as_str).unwrap().to_string();
        assert_eq!(claimed.len(), 64);

        // The whole file comes back identical.
        let whole = client
            .get(format!("{base}/job/{id}/data"))
            .header(AUTHORIZATION, bearer.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(whole.status().as_u16(), 200);
        let bytes = whole.bytes().await.unwrap();
        assert_eq!(bytes.as_ref(), payload.as_slice(), "the relay changed the bytes");
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        assert_eq!(to_hex(hasher.finalize().as_slice()), claimed, "the hash must match");

        // A range is honoured, so the PC can measure with 8 connections.
        let ranged = client
            .get(format!("{base}/job/{id}/data"))
            .header(AUTHORIZATION, bearer.clone())
            .header(RANGE, "bytes=100-199")
            .send()
            .await
            .unwrap();
        assert_eq!(ranged.status().as_u16(), 206);
        assert_eq!(
            ranged
                .headers()
                .get(CONTENT_RANGE)
                .and_then(|value| value.to_str().ok()),
            Some(format!("bytes 100-199/{}", payload.len()).as_str())
        );
        let slice = ranged.bytes().await.unwrap();
        assert_eq!(slice.as_ref(), &payload[100..200]);

        // Deleting frees the disk and the registry.
        let deleted = client
            .delete(format!("{base}/job/{id}"))
            .header(AUTHORIZATION, bearer)
            .send()
            .await
            .unwrap();
        assert_eq!(deleted.status().as_u16(), 200);
        assert_eq!(agent.job_count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The disk guard: an agent refuses a file bigger than it was told to hold.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_agent_refuses_a_file_over_max_bytes() {
        let payload = vec![7u8; 30_000];
        let source = spawn_source(payload).await;
        let dir = temp_dir("max-bytes");
        let (base, _agent) = spawn_agent(&dir, "test-token-123", 10_000).await;
        let client = Client::new();
        let bearer = format!("Bearer {}", "test-token-123");

        let created = client
            .post(format!("{base}/job"))
            .header(AUTHORIZATION, bearer)
            .header(CONTENT_TYPE, "application/json")
            .body(json!({ "url": source }).to_string())
            .send()
            .await
            .unwrap();
        let text = created.text().await.unwrap();
        let created: Value = serde_json::from_str(&text).unwrap();
        let id = created.get("id").and_then(Value::as_str).unwrap().to_string();

        let view = wait_ready(&client, &base, &id, "test-token-123").await;
        assert_eq!(view.get("state").and_then(Value::as_str), Some("failed"), "{view}");
        let error = view.get("error").and_then(Value::as_str).unwrap_or_default();
        assert!(error.contains("max-bytes"), "unexpected error: {error}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn short_hashes_and_hex_are_stable() {
        assert_eq!(short_hash("a1b2c3d4e5"), "a1b2·c3d4");
        assert_eq!(short_hash("abc"), "abc");
        assert_eq!(to_hex(&[0x00, 0x0f, 0xff]), "000fff");
        let mut hasher = Sha256::new();
        hasher.update(b"abc");
        // sha256("abc"), the vector the engine's own tests use.
        assert_eq!(
            to_hex(hasher.finalize().as_slice()),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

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
            digest: None,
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
