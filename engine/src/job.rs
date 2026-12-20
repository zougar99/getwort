//! One download, from probe to atomic rename.
//!
//! A pool of workers claims byte ranges out of a shared segment list. Idle
//! workers *steal* the tail half of the largest remaining range, which is the
//! Connections keep multiplying while the file is still
//! big enough to share, and the plan stays balanced when the slowest host is
//! the bottleneck.

use crate::manager::Shared;
use crate::probe::probe;
use crate::types::{Download, Segment, Status};
use crate::util::{
    category_of, describe_error, http_status_message, now_ms, shorten, unique_path_avoiding,
};
use anyhow::anyhow;
use futures_util::StreamExt;
use reqwest::header::{ACCEPT, ACCEPT_ENCODING, IF_RANGE, RANGE, USER_AGENT as UA};
use reqwest::{Client, StatusCode};
use serde_json::json;
use sha2::Digest;
use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

use crate::net::USER_AGENT;

/// Never open a connection for less than this — it only adds handshake cost.
pub const MIN_SEGMENT: u64 = 512 * 1024;
pub const MAX_CONNECTIONS: u32 = 32;

pub fn plan_segments(size: u64, connections: u32, resumable: bool) -> Vec<Segment> {
    if size == 0 {
        return vec![Segment {
            start: 0,
            end: 0,
            pos: 0,
        }];
    }
    if !resumable {
        return vec![Segment {
            start: 0,
            end: size,
            pos: 0,
        }];
    }
    let useful = (size / MIN_SEGMENT).max(1);
    let count = (connections.max(1) as u64)
        .min(useful)
        .min(MAX_CONNECTIONS as u64);
    let chunk = size / count;
    let mut segments = Vec::with_capacity(count as usize);
    for index in 0..count {
        let start = index * chunk;
        let end = if index == count - 1 { size } else { start + chunk };
        segments.push(Segment {
            start,
            end,
            pos: start,
        });
    }
    segments
}

/// Hand out work to an idle worker.
///
/// 1. an incomplete range nobody is streaming is returned as-is;
/// 2. otherwise the largest range that is already being streamed is split in
///    half and its tail becomes the new work item.
pub fn claim_from(record: &mut Download, taken: &mut HashSet<usize>) -> Option<usize> {
    for (index, segment) in record.segments.iter().enumerate() {
        let incomplete = segment.end == 0 || segment.pos < segment.end;
        if incomplete && !taken.contains(&index) {
            taken.insert(index);
            return Some(index);
        }
    }

    let mut best: Option<(usize, u64)> = None;
    for (index, segment) in record.segments.iter().enumerate() {
        if segment.end == 0 {
            continue;
        }
        let remaining = segment.end.saturating_sub(segment.pos);
        if remaining > MIN_SEGMENT * 2 && best.map_or(true, |(_, most)| remaining > most) {
            best = Some((index, remaining));
        }
    }

    let (index, remaining) = best?;
    let mid = record.segments[index].pos + remaining / 2;
    let old_end = record.segments[index].end;
    record.segments[index].end = mid;
    record.segments.push(Segment {
        start: mid,
        end: old_end,
        pos: mid,
    });
    let new_index = record.segments.len() - 1;
    taken.insert(new_index);
    Some(new_index)
}

/// Positioned write — `seek` + `write` would be a data race across workers.
#[cfg(unix)]
fn write_at(file: &File, buffer: &[u8], position: u64) -> std::io::Result<()> {
    use std::os::unix::fs::FileExt;
    let mut written = 0usize;
    while written < buffer.len() {
        let count = file.write_at(&buffer[written..], position + written as u64)?;
        if count == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "disk write returned 0",
            ));
        }
        written += count;
    }
    Ok(())
}

#[cfg(windows)]
fn write_at(file: &File, buffer: &[u8], position: u64) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    let mut written = 0usize;
    while written < buffer.len() {
        let count = file.seek_write(&buffer[written..], position + written as u64)?;
        if count == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "disk write returned 0",
            ));
        }
        written += count;
    }
    Ok(())
}

pub async fn run_job(shared: Arc<Shared>, id: String, mut stop: watch::Receiver<bool>) {
    let result = run_inner(&shared, &id, &mut stop).await;
    let paused = *stop.borrow();

    match result {
        Ok(()) => {
            if paused {
                mark_paused(&shared, &id);
            }
        }
        Err(error) => {
            if paused {
                mark_paused(&shared, &id);
            } else {
                let message = describe_error(error.root_cause());
                shared.update(&id, |download| {
                    download.status = Status::Failed;
                    download.error = Some(message.clone());
                    download.speed = 0.0;
                    download.eta = None;
                    download.active_connections = 0;
                });
                shared.log("error", format!("{id} failed: {message}"));
                shared.emit_download(&id, "status");
                shared.toast(&format!("Download failed: {message}"), "error");
                if let Some(record) = shared.get(&id) {
                    shared.deliver_webhook("failed", &record);
                }
            }
        }
    }

    shared.clear_claims(&id);
    shared.save();
}

fn mark_paused(shared: &Arc<Shared>, id: &str) {
    shared.update(id, |download| {
        if download.status.is_active() {
            download.status = Status::Paused;
        }
        download.speed = 0.0;
        download.eta = None;
        download.active_connections = 0;
    });
    shared.emit_download(id, "paused");
}

async fn run_inner(
    shared: &Arc<Shared>,
    id: &str,
    stop: &mut watch::Receiver<bool>,
) -> anyhow::Result<()> {
    let download = shared.get(id).ok_or_else(|| anyhow!("Download not found"))?;

    // HLS playlists are a list of small files, not a byte range: take the
    // dedicated path (variant picking, segment loop, then the usual finish).
    if looks_like_hls(&download) {
        return run_hls(shared, id, stop).await;
    }

    // 1. Probe once: size, range support and the real filename. Mirrors are
    //    tried in order, so a dead first source still downloads.
    if download.final_url.is_none() {
        shared.update(id, |record| record.status = Status::Probing);
        shared.emit_download(id, "status");

        let sources = sources_of(&download);
        let mut info = None;
        let mut last_error = None;
        for source in &sources {
            let client = shared.client();
            match probe(&client, source, download.headers.as_ref()).await {
                Ok(found) => {
                    info = Some(found);
                    break;
                }
                Err(error) => last_error = Some(error),
            }
        }
        let info = match info {
            Some(info) => info,
            None => {
                return Err(last_error.unwrap_or_else(|| anyhow!("No usable mirror")));
            }
        };

        let auto_named = download.auto_named.unwrap_or(false);
        let reserved = shared.reserved_paths(Some(id));
        shared.update(id, |record| {
            record.final_url = Some(info.final_url.clone());
            if info.size > 0 {
                record.size = info.size;
            }
            record.resumable = info.resumable;
            record.etag = info.etag.clone();
            record.last_modified = info.last_modified.clone();
            record.content_type = info.content_type.clone();
            if auto_named {
                let suggested = info
                    .disposition
                    .clone()
                    .or_else(|| info.url_name.clone())
                    .unwrap_or_else(|| record.file_name.clone());
                let name = crate::util::sanitize_file_name(&suggested, "download");
                let (file_name, file_path) = unique_path_avoiding(&record.dir, &name, &reserved);
                record.file_name = file_name;
                record.file_path = file_path.clone();
                record.part_path = format!("{file_path}.getwort.part");
                record.auto_named = Some(false);
            }
            record.category =
                category_of(&record.file_name, record.content_type.as_deref()).to_string();
        });
    }

    if *stop.borrow() {
        return Ok(());
    }

    // 2. Segment plan (kept across pause/resume).
    shared.update(id, |record| {
        if record.segments.is_empty() {
            record.segments = plan_segments(record.size, record.connections, record.resumable);
        }
        record.category =
            category_of(&record.file_name, record.content_type.as_deref()).to_string();
        record.downloaded = record
            .segments
            .iter()
            .map(|segment| segment.pos.saturating_sub(segment.start))
            .sum();
    });
    let download = shared.get(id).ok_or_else(|| anyhow!("Download not found"))?;

    // 3. File is preallocated so offsets are always valid.
    std::fs::create_dir_all(&download.dir)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .open(&download.part_path)?;
    if download.size > 0 {
        file.set_len(download.size)?;
    }
    let file = Arc::new(file);

    shared.update(id, |record| record.status = Status::Downloading);
    shared.emit_download(id, "status");

    // 4. A pool of workers; the plan decides how much work exists.
    shared.clear_claims(id);
    let abort = Arc::new(AtomicBool::new(false));
    let single_stream = download.segments.len() <= 1
        && (download.size == 0 || !download.resumable || download.segments[0].end == 0);
    let workers = if single_stream {
        1
    } else {
        (download.connections.max(1) as usize).min(MAX_CONNECTIONS as usize)
    };

    let mut handles = Vec::with_capacity(workers);
    for _ in 0..workers {
        handles.push(tokio::spawn(run_worker(
            shared.clone(),
            id.to_string(),
            file.clone(),
            stop.clone(),
            abort.clone(),
        )));
    }

    let mut first_error: Option<anyhow::Error> = None;
    for handle in handles {
        match handle.await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                abort.store(true, Ordering::SeqCst);
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
            Err(join) => {
                abort.store(true, Ordering::SeqCst);
                if first_error.is_none() {
                    first_error = Some(anyhow!("Worker crashed: {join}"));
                }
            }
        }
    }

    if let Some(error) = first_error {
        return Err(error);
    }
    if *stop.borrow() {
        return Ok(());
    }

    // 5. fsync + rename.
    finish(shared, id, file).await
}

fn sources_of(download: &Download) -> Vec<String> {
    let mut sources: Vec<String> = download.urls.clone();
    if sources.is_empty() {
        sources.push(download.url.clone());
    }
    sources
}

fn mirror_url(download: &Download, mirror: usize) -> String {
    if mirror == 0 {
        return download
            .final_url
            .clone()
            .unwrap_or_else(|| download.url.clone());
    }
    download
        .urls
        .get(mirror)
        .cloned()
        .unwrap_or_else(|| download.url.clone())
}

async fn run_worker(
    shared: Arc<Shared>,
    id: String,
    file: Arc<File>,
    mut stop: watch::Receiver<bool>,
    abort: Arc<AtomicBool>,
) -> anyhow::Result<()> {
    let mut mirror = 0usize;
    let mut failures: u32 = 0;

    loop {
        if *stop.borrow() || abort.load(Ordering::Relaxed) {
            return Ok(());
        }

        let Some(index) = shared.claim_work(&id) else {
            return Ok(());
        };
        let before = shared.segment_pos(&id, index).unwrap_or(0);
        let outcome = fetch_segment(&shared, &id, index, &file, &mut stop, &abort, mirror).await;
        shared.release_claim(&id, index);

        match outcome {
            Ok(()) => {
                failures = 0;
                continue;
            }
            Err(error) => {
                if *stop.borrow() || abort.load(Ordering::Relaxed) {
                    return Ok(());
                }
                let record = match shared.get(&id) {
                    Some(record) => record,
                    None => return Ok(()),
                };
                let after = shared.segment_pos(&id, index).unwrap_or(before);
                failures = if after > before {
                    1
                } else {
                    failures.saturating_add(1)
                };
                if failures > record.max_retries.max(1) {
                    return Err(error);
                }

                // Another source may work where this one did not.
                let mirrors = sources_of(&record).len();
                if mirrors > 1 {
                    mirror = (mirror + 1) % mirrors;
                }

                // 1s, 2s, 4s … capped at 15s, with a little jitter.
                let backoff = (500u64 << failures.min(5)).min(15_000);
                tokio::time::sleep(Duration::from_millis(backoff + now_ms() % 400)).await;
            }
        }
    }
}

async fn fetch_segment(
    shared: &Arc<Shared>,
    id: &str,
    index: usize,
    file: &File,
    stop: &mut watch::Receiver<bool>,
    abort: &AtomicBool,
    mirror: usize,
) -> anyhow::Result<()> {
    let record = shared.get(id).ok_or_else(|| anyhow!("Download not found"))?;
    let segment = record
        .segments
        .get(index)
        .cloned()
        .ok_or_else(|| anyhow!("Segment disappeared"))?;
    let url = mirror_url(&record, mirror);

    let limiter = shared.limiter_for(id, record.limit);

    // One connection slot per host, shared by every download: a server gets at
    // most `maxPerHost` sockets no matter how many files are running.
    let host = reqwest::Url::parse(&url)
        .ok()
        .and_then(|parsed| parsed.host_str().map(str::to_string))
        .unwrap_or_default();
    let _permit = shared.hosts.acquire(&host).await;

    let request = build_request(&shared.client(), &url, &record, &segment);
    let response = match request.send().await {
        Ok(response) => response,
        Err(error) => {
            // A host that refuses a connection while several are open is telling
            // us something; remember it so the next worker starts lower.
            shared.hosts.record_refusal(&host);
            return Err(anyhow!("{}", describe_error(&error)));
        }
    };
    let status = response.status();
    if matches!(
        status,
        StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE
    ) {
        shared.hosts.record_refusal(&host);
        // `Retry-After` is the server telling us exactly when to come back.
        if let Some(seconds) = retry_after_seconds(&response) {
            let parked = shared.hosts.park(&host, Duration::from_secs(seconds));
            shared.log(
                "warn",
                format!(
                    "{} asked for {}s — that host is parked for {}s",
                    host,
                    seconds,
                    parked.as_secs()
                ),
            );
        }
    }

    if status == StatusCode::RANGE_NOT_SATISFIABLE && segment.end > 0 && segment.pos >= segment.end
    {
        return Ok(());
    }
    if status == StatusCode::OK && segment.pos > 0 {
        anyhow::bail!("The server ignored the resume request — retry restarting this download");
    }
    if status != StatusCode::PARTIAL_CONTENT && !(status == StatusCode::OK && segment.pos == 0) {
        anyhow::bail!("{}", http_status_message(status.as_u16()));
    }

    let mut stream = response.bytes_stream();
    let mut position = segment.pos;
    let mut end = segment.end;

    loop {
        tokio::select! {
            biased;
            _ = stop.changed() => return Ok(()),
            item = stream.next() => {
                match item {
                    None => break,
                    Some(Err(error)) => return Err(anyhow!("{}", describe_error(&error))),
                    Some(Ok(chunk)) => {
                        if abort.load(Ordering::Relaxed) {
                            return Ok(());
                        }
                        if chunk.is_empty() {
                            continue;
                        }
                        let mut take = chunk.len();
                        if end > 0 {
                            take = take.min(end.saturating_sub(position) as usize);
                        }
                        if take == 0 {
                            return Ok(());
                        }

                        limiter.consume(take as u64).await;
                        write_at(file, &chunk[..take], position)?;
                        position += take as u64;

                        shared.update(id, |record| {
                            if let Some(slot) = record.segments.get_mut(index) {
                                slot.pos = position;
                            }
                            record.downloaded = record.downloaded.saturating_add(take as u64);
                        });

                        if end > 0 {
                            // Another worker may have stolen the tail of this
                            // range: stop as soon as the new end is reached.
                            if let Some(current) = shared.segment_end(id, index) {
                                end = current;
                            }
                            if position >= end {
                                return Ok(());
                            }
                        }
                    }
                }
            }
        }
    }

    // Unknown length: the stream itself told us where the file ends.
    if end == 0 {
        shared.update(id, |record| {
            if let Some(slot) = record.segments.get_mut(index) {
                slot.end = position;
            }
            record.size = position;
            record.downloaded = record
                .segments
                .iter()
                .map(|item| item.pos.saturating_sub(item.start))
                .sum();
        });
        return Ok(());
    }

    if position < end {
        anyhow::bail!("The connection closed before the file finished");
    }
    Ok(())
}

fn build_request(
    client: &Client,
    url: &str,
    record: &Download,
    segment: &Segment,
) -> reqwest::RequestBuilder {
    let mut request = client
        .get(url)
        .header(UA, USER_AGENT)
        .header(ACCEPT, "*/*")
        .header(ACCEPT_ENCODING, "identity");

    if let Some(headers) = &record.headers {
        for (key, value) in headers {
            request = request.header(key.as_str(), value.as_str());
        }
    }

    if segment.end > 0 {
        request = request.header(RANGE, format!("bytes={}-{}", segment.pos, segment.end - 1));
        if record.resumable {
            if let Some(etag) = &record.etag {
                request = request.header(IF_RANGE, etag.clone());
            } else if let Some(modified) = &record.last_modified {
                request = request.header(IF_RANGE, modified.clone());
            }
        }
    } else if segment.pos > 0 {
        request = request.header(RANGE, format!("bytes={}-", segment.pos));
    }

    request
}

async fn finish(shared: &Arc<Shared>, id: &str, file: Arc<File>) -> anyhow::Result<()> {
    let record = shared.get(id).ok_or_else(|| anyhow!("Download not found"))?;

    if record
        .segments
        .iter()
        .any(|segment| segment.end > 0 && segment.pos < segment.end)
    {
        anyhow::bail!("Some bytes are still missing — retry the download");
    }

    file.sync_all()?;
    drop(file);

    finish_download(shared, id).await?;
    Ok(())
}


/// Shared tail of every successful download: checksum, rename, status,
/// hooks, notification and the optional power-off.
async fn finish_download(shared: &Arc<Shared>, id: &str) -> anyhow::Result<()> {
    let record = shared
        .get(id)
        .ok_or_else(|| anyhow!("Download not found"))?;
    if let Some(expected) = record.checksum.clone() {
        let path = record.part_path.clone();
        let algorithm = record
            .checksum_type
            .clone()
            .unwrap_or_else(|| "sha256".to_string());
        let actual = tokio::task::spawn_blocking(move || hash_file(&path, &algorithm)).await??;
        let verified = actual.eq_ignore_ascii_case(expected.trim());
        shared.update(id, |record| record.verified = Some(verified));
        if !verified {
            anyhow::bail!(
                "Checksum mismatch — expected {}, got {}",
                shorten(&expected),
                shorten(&actual)
            );
        }
    }

    if std::fs::rename(&record.part_path, &record.file_path).is_err() {
        let _ = std::fs::remove_file(&record.file_path);
        std::fs::rename(&record.part_path, &record.file_path)?;
    }

    shared.update(id, |record| {
        record.status = Status::Completed;
        record.completed_at = Some(now_ms());
        record.downloaded = record.size;
        record.speed = 0.0;
        record.eta = Some(0.0);
        record.active_connections = 0;
        record.error = None;
    });
    shared.emit_download(id, "completed");

    shared.add_finished_bytes(record.size);
    shared.log(
        "info",
        format!("{} finished ({} bytes)", record.file_name, record.size),
    );

    // One fresh copy for the history, the webhook and the command hook.
    let finished = shared.get(id).unwrap_or_else(|| record.clone());
    shared.record_finished(&finished);
    shared.deliver_webhook("finished", &finished);

    let settings = shared.settings();
    if !settings.on_complete_command.trim().is_empty() {
        crate::manager::run_completion_command(&settings.on_complete_command, &finished);
    }

    if shared.settings().notify_on_complete {
        shared.toast(&format!("{} finished downloading", record.file_name), "success");
        shared.emit(json!({
            "type": "notify",
            "title": "Download complete",
            "body": record.file_name,
        }));
    }

    // Power off only when this was the last thing in the queue, and never in
    // tests/headless runs by accident: it needs the explicit setting.
    if settings.shutdown_when_done {
        let pending = {
            let items = shared.downloads.lock().unwrap();
            items
                .iter()
                .any(|item| item.status.is_active() || item.status == Status::Queued)
        };
        if !pending {
            shared.toast("Queue finished — shutting down in a minute", "info");
            crate::manager::shutdown_machine();
            // One shot: never surprise the user on the next run.
            shared.update_settings(&json!({ "shutdownWhenDone": false }));
        }
    }

    shared.upload_after_finish(&record);
    Ok(())
}


/// `Retry-After` in seconds. The HTTP-date form is ignored: it is rare, and the
/// five-minute cap makes guessing safe.
fn retry_after_seconds(response: &reqwest::Response) -> Option<u64> {
    let raw = response
        .headers()
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?;
    let seconds: u64 = raw.trim().parse().ok()?;
    Some(seconds.clamp(1, 300))
}

/// True for an m3u8 playlist URL — the only thing we need to branch on.
fn looks_like_hls(download: &Download) -> bool {
    let path = download
        .url
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    path.ends_with(".m3u8") || path.ends_with(".m3u")
}

fn join(base: &reqwest::Url, uri: &str) -> anyhow::Result<String> {
    Ok(base.join(uri)?.to_string())
}

/// Walk a master playlist to its highest-bandwidth variant.
fn best_variant(text: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let mut best: Option<(u64, String)> = None;
    for (index, line) in lines.iter().enumerate() {
        let Some(rest) = line.trim().strip_prefix("#EXT-X-STREAM-INF:") else {
            continue;
        };
        let bandwidth = rest
            .split(',')
            .find_map(|attribute| attribute.trim().strip_prefix("BANDWIDTH="))
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0);
        let Some(uri) = lines.get(index + 1).map(|value| value.trim()) else {
            continue;
        };
        if uri.is_empty() || uri.starts_with('#') {
            continue;
        }
        if best.as_ref().map(|(current, _)| bandwidth > *current).unwrap_or(true) {
            best = Some((bandwidth, uri.to_string()));
        }
    }
    best.map(|(_, uri)| uri)
}

async fn run_hls(
    shared: &Arc<Shared>,
    id: &str,
    stop: &mut watch::Receiver<bool>,
) -> anyhow::Result<()> {
    use std::io::Write;

    shared.update(id, |record| {
        record.status = Status::Probing;
        record.error = None;
    });
    shared.emit_download(id, "status");

    let download = shared.get(id).ok_or_else(|| anyhow!("Download not found"))?;
    let client = shared.client();
    let base = reqwest::Url::parse(&download.url)?;
    let mut playlist = base.clone();
    let mut text = client
        .get(playlist.clone())
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;

    if text.contains("#EXT-X-STREAM-INF") {
        let variant = best_variant(&text).ok_or_else(|| anyhow!("Master playlist has no variants"))?;
        playlist = base.join(&variant.clone())?;
        text = client
            .get(playlist.clone())
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        shared.update(id, |record| record.final_url = Some(playlist.to_string()));
    }

    if text.contains("#EXT-X-KEY") && text.contains("AES-128") {
        anyhow::bail!("Encrypted HLS streams (AES-128) are not supported yet");
    }

    let mut init: Option<String> = None;
    let mut segments: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-MAP:") {
            if let Some(uri) = rest
                .split(',')
                .find_map(|attribute| attribute.trim().strip_prefix("URI=\""))
            {
                if let Some(end) = uri.find('"') {
                    init = Some(join(&playlist, &uri[..end])?);
                }
            }
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        segments.push(join(&playlist, line)?);
    }
    if segments.is_empty() {
        anyhow::bail!("That playlist has no segments");
    }

    std::fs::create_dir_all(&download.dir)?;
    let mut file = File::create(&download.part_path)?;
    let total_segments = segments.len() as u64;
    let mut written: u64 = 0;
    let mut fetched: u64 = 0;

    shared.update(id, |record| {
        record.status = Status::Downloading;
        record.segments.clear();
        record.size = 0;
        record.downloaded = 0;
        record.active_connections = 1;
    });
    shared.emit_download(id, "status");
    shared.log(
        "info",
        format!("HLS: {} segment(s) from {}", total_segments, playlist),
    );

    if let Some(init_uri) = init.as_ref() {
        let bytes = client.get(init_uri.clone()).send().await?.error_for_status()?.bytes().await?;
        file.write_all(&bytes)?;
        written += bytes.len() as u64;
    }

    for (index, uri) in segments.iter().enumerate() {
        if *stop.borrow() {
            break;
        }
        let bytes = client
            .get(uri.clone())
            .send()
            .await?
            .error_for_status()?
            .bytes()
            .await?;
        file.write_all(&bytes)?;
        written += bytes.len() as u64;
        fetched += 1;
        // We do not know the total size up front, so estimate from the average
        // segment and keep the bar honest as the stream grows.
        let estimate = written / (index as u64 + 1) * total_segments;
        shared.update(id, |record| {
            record.downloaded = written;
            record.size = estimate.max(written);
        });
        if index % 3 == 0 {
            shared.emit_download(id, "progress");
        }
    }

    file.sync_all()?;
    drop(file);

    if *stop.borrow() {
        return Ok(());
    }
    if fetched < total_segments {
        anyhow::bail!("{} of {} segments were not downloaded", total_segments - fetched, total_segments);
    }

    shared.update(id, |record| {
        record.size = written;
        record.downloaded = written;
        record.active_connections = 0;
    });
    finish_download(shared, id).await
}

pub fn hash_file(path: &str, algorithm: &str) -> anyhow::Result<String> {
    use std::io::Read;

    fn digest_file<H: Digest>(
        file: &mut File,
        hasher: &mut H,
        buffer: &mut [u8],
    ) -> anyhow::Result<()> {
        loop {
            let read = file.read(buffer)?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
        }
        Ok(())
    }

    let mut file = File::open(path)?;
    let mut buffer = vec![0u8; 1024 * 1024];

    let hex = match algorithm.to_lowercase().as_str() {
        "md5" => {
            let mut hasher = md5::Md5::new();
            digest_file(&mut file, &mut hasher, &mut buffer)?;
            to_hex(hasher.finalize().as_slice())
        }
        "sha1" => {
            let mut hasher = sha1::Sha1::new();
            digest_file(&mut file, &mut hasher, &mut buffer)?;
            to_hex(hasher.finalize().as_slice())
        }
        _ => {
            let mut hasher = sha2::Sha256::new();
            digest_file(&mut file, &mut hasher, &mut buffer)?;
            to_hex(hasher.finalize().as_slice())
        }
    };

    Ok(hex)
}

fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{
        default_category, default_priority, default_retries, Download, Status,
    };

    fn sample(segments: Vec<Segment>) -> Download {
        Download {
            id: "test".to_string(),
            url: "https://example.com/file.bin".to_string(),
            urls: vec!["https://example.com/file.bin".to_string()],
            category: default_category(),
            priority: default_priority(),
            limit: 0,
            max_retries: default_retries(),
            final_url: None,
            file_name: "file.bin".to_string(),
            dir: "/tmp".to_string(),
            file_path: "/tmp/file.bin".to_string(),
            part_path: "/tmp/file.bin.getwort.part".to_string(),
            size: 0,
            downloaded: 0,
            status: Status::Queued,
            created_at: 0,
            started_at: None,
            completed_at: None,
            speed: 0.0,
            eta: None,
            connections: 8,
            active_connections: 0,
            resumable: true,
            etag: None,
            last_modified: None,
            content_type: None,
            checksum: None,
            checksum_type: None,
            verified: None,
            error: None,
            attempts: 0,
            headers: None,
            manual_start: None,
            auto_named: None,
            segments,
        }
    }

    #[test]
    fn plans_one_segment_for_unknown_size() {
        let segments = plan_segments(0, 8, true);
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].end, 0);
    }

    #[test]
    fn splits_into_aligned_balanced_segments() {
        let size = 17_122_494u64;
        let segments = plan_segments(size, 8, true);
        assert_eq!(segments.len(), 8);
        assert_eq!(segments[0].start, 0);
        assert_eq!(segments.last().unwrap().end, size);
        for pair in segments.windows(2) {
            assert_eq!(pair[0].end, pair[1].start);
        }
        assert!(segments.iter().all(|segment| segment.pos == segment.start));
    }

    #[test]
    fn never_plans_tiny_segments() {
        let segments = plan_segments(300 * 1024, 8, true);
        assert_eq!(segments.len(), 1);
    }

    #[test]
    fn falls_back_to_a_single_stream_without_ranges() {
        let segments = plan_segments(10_000_000, 8, false);
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].end, 10_000_000);
    }

    #[test]
    fn workers_claim_then_steal_the_largest_tail() {
        let size = 8 * MIN_SEGMENT;
        let mut record = sample(vec![Segment {
            start: 0,
            end: size,
            pos: 0,
        }]);
        let mut taken = HashSet::new();

        assert_eq!(claim_from(&mut record, &mut taken), Some(0));

        // The second worker has nothing to claim, so it halves the big range.
        assert_eq!(claim_from(&mut record, &mut taken), Some(1));
        assert_eq!(record.segments[0].end, 4 * MIN_SEGMENT);
        assert_eq!(
            record.segments[1],
            Segment {
                start: 4 * MIN_SEGMENT,
                end: size,
                pos: 4 * MIN_SEGMENT
            }
        );

        // A third worker splits the first range again.
        assert_eq!(claim_from(&mut record, &mut taken), Some(2));
        assert_eq!(record.segments[0].end, 2 * MIN_SEGMENT);
        assert_eq!(record.segments[2].start, 2 * MIN_SEGMENT);
        assert_eq!(record.segments[2].end, 4 * MIN_SEGMENT);

        // Nothing is left to share once every range is under the floor.
        while claim_from(&mut record, &mut taken).is_some() {}
        for segment in &record.segments {
            assert!(segment.end - segment.start >= MIN_SEGMENT);
            assert!(segment.pos >= segment.start && segment.pos <= segment.end);
        }
        let mut bounds: Vec<(u64, u64)> = record
            .segments
            .iter()
            .map(|segment| (segment.start, segment.end))
            .collect();
        bounds.sort();
        for pair in bounds.windows(2) {
            assert!(pair[0].1 <= pair[1].0, "segments must not overlap");
        }
        assert_eq!(bounds.first().unwrap().0, 0);
        assert_eq!(bounds.last().unwrap().1, size);
    }

    #[test]
    fn never_steals_below_the_minimum_segment_size() {
        let mut record = sample(vec![Segment {
            start: 0,
            end: 2 * MIN_SEGMENT,
            pos: 0,
        }]);
        let mut taken = HashSet::new();
        taken.insert(0);
        assert_eq!(claim_from(&mut record, &mut taken), None);
    }

    #[test]
    fn hex_encoding_is_lowercase() {
        assert_eq!(to_hex(&[0x00, 0x1f, 0xab]), "001fab");
    }
}
