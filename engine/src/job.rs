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
use std::collections::{HashMap, HashSet};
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

    // DASH manifests are planned into the same URL list, then downloaded the
    // same way: parallel segments, per-host limits, resume.
    if crate::dash::looks_like_dash(&download.url) {
        return run_dash(shared, id, stop).await;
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
        // A 200 where a range was asked for means one of two things, and both of
        // them mean "the bytes arriving start at zero": the file changed since the
        // `If-Range` was taken, or this server never honoured ranges. One segment
        // can take the whole body as it is; several cannot, because the others are
        // writing into the same file at the same time.
        if record.segments.len() > 1 {
            anyhow::bail!(
                "The file changed on the server while it was downloading — start it again to get the new copy"
            );
        }
        return adopt_full_body(shared, id, index, file, response, stop, abort, limiter.as_ref())
            .await;
    }
    if status != StatusCode::PARTIAL_CONTENT && !(status == StatusCode::OK && segment.pos == 0) {
        anyhow::bail!("{}", http_status_message(status.as_u16()));
    }

    // The host served us: that is the signal the AIMD loop climbs on.
    shared.hosts.record_success(&host);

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

/// A ranged request came back `200 OK`: the whole file, from the first byte.
///
/// That is what a server says when the file **changed** under an `If-Range` — the
/// download was resumed against a copy that no longer exists — and what a server
/// that never honoured ranges says to everything. Either way the bytes arriving
/// start at zero, so the plan has to start at zero with them.
///
/// Refusing was the old behaviour, and it turned a file that changed overnight into
/// a download the user had to notice, delete and start again. The bytes here are
/// the same bytes the server is already sending; the only cost is that progress
/// starts over, which is the truth of the situation and not a corruption.
async fn adopt_full_body(
    shared: &Arc<Shared>,
    id: &str,
    index: usize,
    file: &File,
    response: reqwest::Response,
    stop: &mut watch::Receiver<bool>,
    abort: &AtomicBool,
    limiter: &crate::ratelimit::SpeedLimiter,
) -> anyhow::Result<()> {
    let announced = response.content_length().unwrap_or(0);
    let etag = header_of(&response, reqwest::header::ETAG);
    let last_modified = header_of(&response, reqwest::header::LAST_MODIFIED);
    let mut stream = response.bytes_stream();
    let mut position: u64 = 0;
    let mut failure: Option<String> = None;

    loop {
        tokio::select! {
            biased;
            _ = stop.changed() => break,
            item = stream.next() => {
                match item {
                    None => break,
                    Some(Err(error)) => {
                        failure = Some(describe_error(&error));
                        break;
                    }
                    Some(Ok(chunk)) => {
                        if abort.load(Ordering::Relaxed) {
                            break;
                        }
                        if chunk.is_empty() {
                            continue;
                        }
                        limiter.consume(chunk.len() as u64).await;
                        write_at(file, &chunk, position)?;
                        position += chunk.len() as u64;
                        // The plan is rewritten as the bytes land, so a pause or a
                        // kill in the middle of this leaves a plan that matches the
                        // file instead of one describing the file that used to exist.
                        shared.update(id, |record| {
                            record.downloaded = position;
                            if let Some(slot) = record.segments.get_mut(index) {
                                slot.pos = position;
                            }
                        });
                    }
                }
            }
        }
    }

    // A body that ended by itself is the whole new file; a body that stopped
    // because of an error, a pause or a cancel is however much of it arrived.
    let complete = failure.is_none() && (announced == 0 || position >= announced);
    let total = if announced > 0 { announced } else { position };

    if complete {
        // The old copy may have been longer than the new one.
        file.set_len(total)?;
        shared.update(id, |record| {
            record.size = total;
            record.downloaded = total;
            record.segments = vec![Segment {
                start: 0,
                end: total,
                pos: total,
            }];
            record.etag = etag.clone();
            record.last_modified = last_modified.clone();
        });
        shared.log(
            "warn",
            "The file changed on the server — kept the new copy, from the start".to_string(),
        );
        return Ok(());
    }

    shared.update(id, |record| {
        if announced > 0 {
            record.size = announced;
        }
        record.downloaded = position;
        record.segments = vec![Segment {
            start: 0,
            end: announced,
            pos: position,
        }];
        record.etag = etag.clone();
        record.last_modified = last_modified.clone();
    });

    match failure {
        Some(message) => Err(anyhow!("{message}")),
        None => Ok(()),
    }
}

/// A header as text, or nothing: a server that sends no ETag sends no ETag.
fn header_of(response: &reqwest::Response, name: reqwest::header::HeaderName) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.to_string())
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


/// R-05 (SEC-13): the only sanctioned way a completed download reaches its final
/// path. Fails closed — it never deletes or overwrites the destination, on any
/// platform. The previous fallback removed a pre-existing file at `file_path` and
/// retried; that path destroyed data that was not the download's to manage.
fn finalize_rename(part_path: &str, file_path: &str) -> anyhow::Result<()> {
    if std::path::Path::new(file_path).exists() {
        anyhow::bail!(
            "Destination '{}' already exists — refusing to overwrite it. The completed download is preserved at '{}'.",
            file_path,
            part_path
        );
    }
    std::fs::rename(part_path, file_path).map_err(|error| {
        anyhow::anyhow!(
            "Could not finalise '{}' ({}). The completed download is preserved at '{}'.",
            file_path,
            error,
            part_path
        )
    })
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

    finalize_rename(&record.part_path, &record.file_path)?;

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
    // Antivirus hook (Prism §M9): detached, and it only ever writes a verdict —
    // the file is already complete and is never touched (see `antivirus.rs`).
    crate::antivirus::dispatch(shared, &finished);

    // File DNA: remember what this file *is*, then let the AutoPilot pipelines
    // take over (each on its own thread, so a slow step cannot hold the queue).
    {
        let mut dna = shared.dna.lock().unwrap();
        dna.record(&finished, now_ms());
        let _ = shared.store.save_dna(&dna);
    }
    crate::pilot::dispatch(shared, &finished);

    // The toggle used to be stored and never read. `reveal_in_folder` is the
    // opener the rest of the app already uses, so this adds no new process
    // launch site.
    if shared.settings().open_folder_on_complete {
        crate::manager::reveal_in_folder(&finished.file_path);
    }

    let settings = shared.settings();
    if !settings.on_complete_command.trim().is_empty() {
        crate::manager::run_completion_command(shared, &settings.on_complete_command, &finished);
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

/// How many HLS segments may be in flight at once, whatever the settings say.
const MAX_HLS_WINDOW: u32 = 8;

/// Write every buffered segment that is now contiguous, in playlist order.
/// Returns how many bytes were written.
fn drain_in_order<W: std::io::Write>(
    buffer: &mut std::collections::BTreeMap<usize, Vec<u8>>,
    next: &mut usize,
    writer: &mut W,
) -> std::io::Result<u64> {
    let mut written = 0u64;
    while let Some(chunk) = buffer.remove(next) {
        writer.write_all(&chunk)?;
        written += chunk.len() as u64;
        *next += 1;
    }
    Ok(written)
}

/// Host of a URL, or an empty string when it cannot be parsed.
fn host_of_url(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|parsed| parsed.host_str().map(str::to_string))
        .unwrap_or_default()
}

/// One entry of a media playlist, together with whatever encrypts it.
#[derive(Clone, Debug, PartialEq)]
struct HlsSegment {
    uri: String,
    /// The AES-128 key that covers this segment, `None` while it is clear.
    key: Option<String>,
    /// IV spelled out in `#EXT-X-KEY`, when the playlist bothers to send one.
    iv: Option<[u8; 16]>,
    /// Media sequence number — the implicit IV, and how a resume notices a
    /// playlist that has shifted under it.
    sequence: u64,
}

#[derive(Debug, Default)]
struct MediaPlaylist {
    init: Option<String>,
    segments: Vec<HlsSegment>,
}

/// Read one attribute out of a comma-separated `#EXT-X-…` attribute list.
/// Quoted values may contain commas (`CODECS="avc1.4d401f,mp4a.40.2"`).
fn attr(list: &str, name: &str) -> Option<String> {
    let bytes = list.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        while index < bytes.len() && (bytes[index] == b',' || bytes[index] == b' ') {
            index += 1;
        }
        let key_start = index;
        while index < bytes.len() && bytes[index] != b'=' {
            index += 1;
        }
        if index >= bytes.len() {
            return None;
        }
        let key = list[key_start..index].trim();
        index += 1;
        let value = if index < bytes.len() && bytes[index] == b'"' {
            index += 1;
            let value_start = index;
            while index < bytes.len() && bytes[index] != b'"' {
                index += 1;
            }
            let value = list[value_start..index].to_string();
            index += 1;
            value
        } else {
            let value_start = index;
            while index < bytes.len() && bytes[index] != b',' {
                index += 1;
            }
            list[value_start..index].trim().to_string()
        };
        if key == name {
            return Some(value);
        }
    }
    None
}

/// Turn a media playlist into URLs, resolving keys and the init section.
fn parse_media_playlist(text: &str, playlist: &reqwest::Url) -> anyhow::Result<MediaPlaylist> {
    let mut parsed = MediaPlaylist::default();
    let mut sequence: u64 = 0;
    let mut key: Option<(String, Option<[u8; 16]>)> = None;

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            sequence = rest.trim().parse::<u64>().unwrap_or(0);
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-MAP:") {
            if let Some(uri) = attr(rest, "URI") {
                parsed.init = Some(join(playlist, &uri)?);
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-KEY:") {
            let method = attr(rest, "METHOD")
                .unwrap_or_default()
                .to_ascii_uppercase();
            match method.as_str() {
                "NONE" | "" => key = None,
                "AES-128" => {
                    let uri = attr(rest, "URI")
                        .ok_or_else(|| anyhow!("AES-128 key declared without a URI"))?;
                    let iv = attr(rest, "IV").as_deref().and_then(crate::aes::parse_iv);
                    key = Some((join(playlist, &uri)?, iv));
                }
                other => anyhow::bail!(
                    "This stream uses {other} encryption, not AES-128 — GetWort cannot decrypt it"
                ),
            }
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        parsed.segments.push(HlsSegment {
            uri: join(playlist, line)?,
            key: key.as_ref().map(|(uri, _)| uri.clone()),
            iv: key.as_ref().and_then(|(_, iv)| *iv),
            sequence,
        });
        sequence += 1;
    }

    Ok(parsed)
}

/// Where a part file remembers how far it got (`file.mp4.part.hls.json`).
fn checkpoint_path(part_path: &str) -> String {
    format!("{part_path}.hls.json")
}

#[derive(serde::Serialize, serde::Deserialize)]
struct HlsCheckpoint {
    /// The resolved media playlist, so a different rendition starts over.
    playlist: String,
    /// First media sequence of that playlist; a live window that moved starts over.
    sequence: u64,
    /// Segments already appended (index into the parsed list).
    next: usize,
    /// Bytes in the part file that they occupy.
    written: u64,
}

fn save_checkpoint(path: &str, checkpoint: &HlsCheckpoint) {
    let Ok(text) = serde_json::to_string(checkpoint) else {
        return;
    };
    let temp = format!("{path}.tmp");
    if std::fs::write(&temp, text).is_ok() {
        let _ = std::fs::rename(&temp, path);
    }
}

fn read_checkpoint(path: &str) -> Option<HlsCheckpoint> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

async fn run_hls(
    shared: &Arc<Shared>,
    id: &str,
    stop: &mut watch::Receiver<bool>,
) -> anyhow::Result<()> {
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

    let parsed = parse_media_playlist(&text, &playlist)?;
    let MediaPlaylist { init, segments } = parsed;
    if segments.is_empty() {
        anyhow::bail!("That playlist has no segments");
    }

    // Every distinct key is fetched once, before the segment race starts, so the
    // download itself stays a plain data path.
    let mut keys: HashMap<String, Vec<u8>> = HashMap::new();
    for segment in &segments {
        let Some(uri) = segment.key.as_ref() else {
            continue;
        };
        if keys.contains_key(uri) {
            continue;
        }
        let bytes = client
            .get(uri.clone())
            .send()
            .await?
            .error_for_status()?
            .bytes()
            .await?;
        if bytes.len() != 16 {
            anyhow::bail!(
                "The AES-128 key is {} bytes, not 16 — is the key URL right?",
                bytes.len()
            );
        }
        keys.insert(uri.clone(), bytes.to_vec());
    }
    let plan = StreamPlan {
        label: playlist.to_string(),
        init,
        segments,
        keys,
    };
    run_plan(shared, id, stop, &download, client, plan).await
}

/// Read a `.mpd`, pick a rendition and hand the URLs to the segment pipeline.
async fn run_dash(
    shared: &Arc<Shared>,
    id: &str,
    stop: &mut watch::Receiver<bool>,
) -> anyhow::Result<()> {
    shared.update(id, |record| {
        record.status = Status::Probing;
        record.error = None;
    });
    shared.emit_download(id, "status");

    let download = shared.get(id).ok_or_else(|| anyhow!("Download not found"))?;
    let client = shared.client();
    let text = client
        .get(download.url.clone())
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    let plan = crate::dash::plan(&text, &download.url)?;

    shared.log(
        "info",
        format!(
            "DASH: {} segment(s) from {}",
            plan.segments.len(),
            plan.label
        ),
    );

    let segments = plan
        .segments
        .into_iter()
        .enumerate()
        .map(|(index, uri)| HlsSegment {
            uri,
            key: None,
            iv: None,
            sequence: index as u64,
        })
        .collect();

    run_plan(
        shared,
        id,
        stop,
        &download,
        client,
        StreamPlan {
            label: plan.label,
            init: plan.init,
            segments,
            keys: HashMap::new(),
        },
    )
    .await
}

/// Everything one streaming download needs once the manifest has been read.
struct StreamPlan {
    /// Identifies the manifest in the checkpoint (a different rendition starts over).
    label: String,
    init: Option<String>,
    segments: Vec<HlsSegment>,
    /// Fetched AES-128 keys, by URL. Empty for clear streams.
    keys: HashMap<String, Vec<u8>>,
}

async fn run_plan(
    shared: &Arc<Shared>,
    id: &str,
    stop: &mut watch::Receiver<bool>,
    download: &Download,
    client: Client,
    plan: StreamPlan,
) -> anyhow::Result<()> {
    use std::io::{Seek, SeekFrom, Write};

    let StreamPlan {
        label,
        init,
        segments,
        keys,
    } = plan;
    let playlist = label;
    let encrypted = !keys.is_empty();
    std::fs::create_dir_all(&download.dir)?;
    let state_path = checkpoint_path(&download.part_path);
    let first_sequence = segments.first().map(|segment| segment.sequence).unwrap_or(0);

    // The part file is an append log of whole segments, so a checkpoint is just
    // "these bytes cover the first N segments".
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&download.part_path)?;
    let mut written: u64 = 0;
    let mut next_write: usize = 0;
    let mut resumed = false;
    if let Some(saved) = read_checkpoint(&state_path) {
        if saved.playlist == playlist.to_string()
            && saved.sequence == first_sequence
            && saved.next > 0
            && saved.next <= segments.len()
        {
            file.set_len(saved.written)?;
            written = saved.written;
            next_write = saved.next;
            resumed = true;
        }
    }
    if !resumed {
        file.set_len(0)?;
        let _ = std::fs::remove_file(&state_path);
    }
    file.seek(SeekFrom::Start(written))?;

    let total_segments = segments.len() as u64;
    shared.update(id, |record| {
        record.status = Status::Downloading;
        record.segments.clear();
        record.size = written;
        record.downloaded = written;
        record.active_connections = 1;
    });
    shared.emit_download(id, "status");
    shared.log(
        "info",
        format!(
            "HLS: {} segment(s) from {}{}{}",
            total_segments,
            playlist,
            if encrypted { " (AES-128)" } else { "" },
            if resumed {
                format!(", resuming at {}", next_write + 1)
            } else {
                String::new()
            }
        ),
    );

    if !resumed {
        if let Some(init_uri) = init.as_ref() {
            let mut bytes = client
                .get(init_uri.clone())
                .send()
                .await?
                .error_for_status()?
                .bytes()
                .await?
                .to_vec();
            if let Some(segment) = segments.first() {
                if let Some(key_uri) = segment.key.as_ref() {
                    if let Some(key) = keys.get(key_uri) {
                        let iv = segment.iv.unwrap_or_else(|| crate::aes::sequence_iv(segment.sequence));
                        bytes = crate::aes::decrypt_cbc(key, &iv, &bytes)?;
                    }
                }
            }
            file.write_all(&bytes)?;
            written += bytes.len() as u64;
            save_checkpoint(
                &state_path,
                &HlsCheckpoint {
                    playlist: playlist.to_string(),
                    sequence: first_sequence,
                    next: 0,
                    written,
                },
            );
        }
    }

    // Segments are fetched several at a time but always written in playlist
    // order: a small reorder buffer holds the ones that finished early, and the
    // part file stays a plain append (which is what makes a resume possible).
    let window = download.connections.clamp(1, MAX_HLS_WINDOW) as usize;
    let mut in_flight = futures_util::stream::FuturesUnordered::new();
    let mut buffer: std::collections::BTreeMap<usize, Vec<u8>> = std::collections::BTreeMap::new();
    let mut next_fetch = next_write;

    loop {
        while next_fetch < segments.len() && in_flight.len() < window {
            let index = next_fetch;
            let segment = segments[index].clone();
            let client = client.clone();
            let shared = shared.clone();
            let host = host_of_url(&segment.uri);
            let key = segment
                .key
                .as_ref()
                .and_then(|uri| keys.get(uri).cloned());
            in_flight.push(async move {
                // One slot per host, exactly like a chunked download.
                let _permit = shared.hosts.acquire(&host).await;
                let response = client.get(segment.uri).send().await?.error_for_status()?;
                shared.hosts.record_success(&host);
                let mut bytes = response.bytes().await?.to_vec();
                if let Some(key) = key {
                    let iv = segment
                        .iv
                        .unwrap_or_else(|| crate::aes::sequence_iv(segment.sequence));
                    bytes = crate::aes::decrypt_cbc(&key, &iv, &bytes)?;
                }
                Ok::<(usize, Vec<u8>), anyhow::Error>((index, bytes))
            });
            next_fetch += 1;
        }

        if in_flight.is_empty() {
            break;
        }

        let Some(finished) = in_flight.next().await else {
            break;
        };
        let (index, bytes) = finished?;
        buffer.insert(index, bytes);

        let before = next_write;
        let appended = drain_in_order(&mut buffer, &mut next_write, &mut file)?;
        written += appended;
        if next_write != before {
            save_checkpoint(
                &state_path,
                &HlsCheckpoint {
                    playlist: playlist.to_string(),
                    sequence: first_sequence,
                    next: next_write,
                    written,
                },
            );
        }

        // We do not know the total size up front, so estimate from the average
        // segment and keep the bar honest as the stream grows.
        let average = written / (next_write.max(1) as u64);
        let estimate = average * total_segments;
        shared.update(id, |record| {
            record.downloaded = written;
            record.size = estimate.max(written);
        });
        if next_write % 3 == 0 {
            shared.emit_download(id, "progress");
        }

        if *stop.borrow() {
            break;
        }
    }

    file.sync_all()?;
    drop(file);

    if *stop.borrow() {
        // The checkpoint stays behind so play resumes where it stopped.
        return Ok(());
    }
    if next_write < segments.len() {
        anyhow::bail!(
            "{} of {} segments were not downloaded",
            segments.len() - next_write,
            segments.len()
        );
    }

    let _ = std::fs::remove_file(&state_path);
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
    #[test]
    fn segments_are_written_in_playlist_order() {
        use std::collections::BTreeMap;

        let mut buffer = BTreeMap::new();
        buffer.insert(2usize, b"three".to_vec());
        buffer.insert(0usize, b"one".to_vec());
        buffer.insert(1usize, b"two".to_vec());

        let mut next = 0usize;
        let mut out: Vec<u8> = Vec::new();
        let written = drain_in_order(&mut buffer, &mut next, &mut out).unwrap();

        assert_eq!(String::from_utf8_lossy(&out), "onetwothree");
        assert_eq!(written, 11);
        assert_eq!(next, 3);
        assert!(buffer.is_empty());

        // A gap stops the writer: out-of-order arrivals wait for their turn.
        let mut buffer = BTreeMap::new();
        buffer.insert(2usize, b"c".to_vec());
        let mut next = 1usize;
        let mut out: Vec<u8> = Vec::new();
        assert_eq!(drain_in_order(&mut buffer, &mut next, &mut out).unwrap(), 0);
        assert_eq!(next, 1);
        assert_eq!(buffer.len(), 1);
    }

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
            note: None,
            scan: None,
            needs_target: false,
            segments,
        }
    }

    #[test]
    fn finalize_rename_refuses_to_delete_an_existing_destination() {
        let dir = std::env::temp_dir().join(format!("getwort-sec13-collide-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("file.bin.getwort.part");
        let dest = dir.join("file.bin");
        std::fs::write(&part, b"downloaded bytes").unwrap();
        std::fs::write(&dest, b"pre-existing user data").unwrap();

        let part = part.to_string_lossy().to_string();
        let dest = dest.to_string_lossy().to_string();
        let error = finalize_rename(&part, &dest).unwrap_err();

        assert!(error.to_string().contains("already exists"), "unexpected error: {error}");
        // The privacy-relevant property: neither file was touched.
        assert_eq!(std::fs::read(&dest).unwrap(), b"pre-existing user data");
        assert_eq!(std::fs::read(&part).unwrap(), b"downloaded bytes");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn finalize_rename_moves_when_destination_is_absent() {
        let dir = std::env::temp_dir().join(format!("getwort-sec13-clean-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("file.bin.getwort.part");
        let dest = dir.join("file.bin");
        std::fs::write(&part, b"downloaded bytes").unwrap();

        let part = part.to_string_lossy().to_string();
        let dest = dest.to_string_lossy().to_string();
        finalize_rename(&part, &dest).unwrap();

        assert!(!std::path::Path::new(&part).exists());
        assert_eq!(std::fs::read(&dest).unwrap(), b"downloaded bytes");

        std::fs::remove_dir_all(&dir).unwrap();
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

    #[test]
    fn playlist_attributes_survive_quoted_commas() {
        let list = "METHOD=AES-128,URI=\"key.bin\",IV=0x000102030405060708090A0B0C0D0E0F";
        assert_eq!(attr(list, "METHOD").as_deref(), Some("AES-128"));
        assert_eq!(attr(list, "URI").as_deref(), Some("key.bin"));
        assert_eq!(attr(list, "IV").as_deref(), Some("0x000102030405060708090A0B0C0D0E0F"));
        assert_eq!(attr(list, "MISSING"), None);

        let codecs = "BANDWIDTH=800000,CODECS=\"avc1.4d401f,mp4a.40.2\",RESOLUTION=640x360";
        assert_eq!(attr(codecs, "CODECS").as_deref(), Some("avc1.4d401f,mp4a.40.2"));
        assert_eq!(attr(codecs, "RESOLUTION").as_deref(), Some("640x360"));
        assert_eq!(attr(codecs, "BANDWIDTH").as_deref(), Some("800000"));
    }

    #[test]
    fn media_playlist_resolves_segments_keys_and_sequence() {
        let playlist = reqwest::Url::parse("https://cdn.example/hls/index.m3u8").unwrap();
        let text = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:6\n#EXT-X-MEDIA-SEQUENCE:40\n\
                    #EXT-X-KEY:METHOD=AES-128,URI=\"../k/key.bin\",IV=0x00000000000000000000000000000028\n\
                    #EXTINF:6.0,\nseg40.ts\n#EXTINF:6.0,\nhttps://other.example/seg41.ts\n\
                    #EXT-X-KEY:METHOD=NONE\n#EXTINF:6.0,\nseg42.ts\n#EXT-X-ENDLIST\n";
        let parsed = parse_media_playlist(text, &playlist).unwrap();

        assert_eq!(parsed.init, None);
        assert_eq!(parsed.segments.len(), 3);
        assert_eq!(
            parsed.segments[0].uri,
            "https://cdn.example/hls/seg40.ts".to_string()
        );
        assert_eq!(
            parsed.segments[0].key.as_deref(),
            Some("https://cdn.example/k/key.bin")
        );
        assert_eq!(parsed.segments[0].sequence, 40);
        assert_eq!(
            parsed.segments[0].iv,
            crate::aes::parse_iv("0x00000000000000000000000000000028")
        );
        // Absolute segment URLs stay absolute, and the sequence keeps counting.
        assert_eq!(parsed.segments[1].uri, "https://other.example/seg41.ts");
        assert_eq!(parsed.segments[1].sequence, 41);
        // METHOD=NONE turns encryption off again.
        assert_eq!(parsed.segments[2].key, None);
        assert_eq!(parsed.segments[2].sequence, 42);
    }

    #[test]
    fn media_playlist_picks_up_the_init_section() {
        let playlist = reqwest::Url::parse("https://cdn.example/hls/index.m3u8").unwrap();
        let text = "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:4,\nseg1.m4s\n";
        let parsed = parse_media_playlist(text, &playlist).unwrap();
        assert_eq!(parsed.init.as_deref(), Some("https://cdn.example/hls/init.mp4"));
        assert_eq!(parsed.segments.len(), 1);
    }

    #[test]
    fn unsupported_encryption_is_refused_with_a_useful_message() {
        let playlist = reqwest::Url::parse("https://cdn.example/hls/index.m3u8").unwrap();
        let text = "#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://key\"\n#EXTINF:4,\nseg1.ts\n";
        let error = parse_media_playlist(text, &playlist).unwrap_err().to_string();
        assert!(error.contains("SAMPLE-AES"), "got: {error}");
    }

    /// A tiny deterministic PRNG: property tests here need a spread of sizes and
    /// connection counts, not cryptographic randomness (and no new dependency).
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            // xorshift64*
            let mut state = self.0;
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            self.0 = state;
            state.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
    }

    #[test]
    fn every_plan_covers_the_file_exactly_once() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        for round in 0..2_000u64 {
            let size = rng.next() % (512 * 1024 * 1024);
            let connections = (rng.next() % 40) as u32;
            let resumable = round % 7 != 0;
            let plan = plan_segments(size, connections, resumable);

            assert!(!plan.is_empty(), "a plan always has work in it");
            let mut cursor = 0u64;
            for segment in &plan {
                assert_eq!(segment.start, cursor, "no gap and no overlap");
                assert_eq!(segment.pos, segment.start, "a fresh plan starts where it begins");
                assert!(segment.end >= segment.start, "no backwards range");
                cursor = segment.end;
            }
            assert_eq!(cursor, size, "the plan reaches the last byte");
        }
    }

    #[test]
    fn a_plan_never_fragments_a_small_file() {
        let mut rng = Rng(0x1234_5678_9ABC_DEF0);
        for _ in 0..1_000 {
            let size = rng.next() % (64 * 1024 * 1024);
            let connections = (rng.next() % 64) as u32;
            let plan = plan_segments(size, connections, true);
            assert!(
                plan.len() as u64 <= connections.max(1) as u64,
                "never more ranges than connections"
            );
            assert!(plan.len() as u64 <= MAX_CONNECTIONS as u64);
            if size >= MIN_SEGMENT {
                let useful = (size / MIN_SEGMENT).max(1);
                assert!(plan.len() as u64 <= useful, "each range is at least MIN_SEGMENT");
                for segment in &plan {
                    assert!(
                        segment.end - segment.start >= MIN_SEGMENT,
                        "size {size} with {connections} connections made a {}-byte range",
                        segment.end - segment.start
                    );
                }
            } else {
                assert_eq!(plan.len(), 1, "a file under MIN_SEGMENT is one range");
            }
        }
    }

    #[test]
    fn claiming_never_hands_out_bytes_twice() {
        let mut rng = Rng(0xDEAD_BEEF_CAFE_F00D);
        for _ in 0..300 {
            let size = rng.next() % (256 * 1024 * 1024);
            if size < MIN_SEGMENT {
                // A file with no room to split is covered by the planner test.
                continue;
            }
            let connections = (rng.next() % 32) as u32;
            let window = connections.clamp(1, 8) as usize;
            let plan = plan_segments(size, connections, true);
            let mut record = sample(plan);
            let mut taken = HashSet::new();
            let mut in_flight: Vec<usize> = Vec::new();
            let mut claims = 0usize;

            loop {
                // Fill the worker pool.
                while in_flight.len() < window {
                    match claim_from(&mut record, &mut taken) {
                        Some(index) => {
                            assert!(index < record.segments.len(), "a claim is a real range");
                            let segment = &record.segments[index];
                            assert!(
                                segment.end > segment.start,
                                "a claim always has bytes in it"
                            );
                            in_flight.push(index);
                            claims += 1;
                            assert!(claims < 100_000, "claiming has to terminate");
                        }
                        None => break,
                    }
                }
                if in_flight.is_empty() {
                    break;
                }
                // One worker finishes its slot; the range is done.
                let index = in_flight.remove(0);
                record.segments[index].pos = record.segments[index].end;
                taken.remove(&index);

                let covered: u64 = record
                    .segments
                    .iter()
                    .map(|segment| segment.end - segment.start)
                    .sum();
                assert_eq!(covered, size, "stealing redistributes bytes, never invents them");
            }

            let mut bounds: Vec<(u64, u64)> = record
                .segments
                .iter()
                .map(|segment| (segment.start, segment.end))
                .collect();
            bounds.sort();
            for pair in bounds.windows(2) {
                assert!(pair[0].1 <= pair[1].0, "stolen tails never overlap");
            }
            assert_eq!(bounds.first().unwrap().0, 0);
            assert_eq!(bounds.last().unwrap().1, size);
            assert!(
                record.segments.iter().all(|segment| segment.pos >= segment.end),
                "every range ends up downloaded"
            );
        }
    }

    #[test]
    fn a_checkpoint_only_resumes_the_playlist_it_belongs_to() {
        let dir = std::env::temp_dir().join(format!("getwort-hls-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("movie.mp4.getwort.part");

        let state = checkpoint_path(part.to_str().unwrap());
        let checkpoint = HlsCheckpoint {
            playlist: "https://cdn.example/hls/index.m3u8".to_string(),
            sequence: 40,
            next: 7,
            written: 4096,
        };
        save_checkpoint(&state, &checkpoint);
        let loaded = read_checkpoint(&state).unwrap();
        assert_eq!(loaded.playlist, checkpoint.playlist);
        assert_eq!(loaded.next, 7);
        assert_eq!(loaded.written, 4096);

        std::fs::remove_file(&state).unwrap();
        assert!(read_checkpoint(&state).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
