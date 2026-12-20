//! One download, from probe to atomic rename.
//!
//! Every segment is an independent task that writes at absolute offsets into a
//! single `<name>.getwort.part` file, so pause/resume and restarts never lose
//! already downloaded bytes.

use crate::manager::Shared;
use crate::probe::probe;
use crate::types::{Segment, Status};
use crate::util::{describe_error, now_ms, shorten, unique_path};
use anyhow::anyhow;
use futures_util::StreamExt;
use reqwest::header::{ACCEPT, ACCEPT_ENCODING, IF_RANGE, RANGE, USER_AGENT as UA};
use reqwest::{Client, StatusCode};
use serde_json::json;
use sha2::Digest;
use std::fs::{File, OpenOptions};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

use crate::net::USER_AGENT;

/// Never open a connection for less than this — it only adds handshake cost.
pub const MIN_SEGMENT: u64 = 512 * 1024;
pub const MAX_CONNECTIONS: u32 = 32;
const MAX_RETRIES: u32 = 8;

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
    let count = (connections.max(1) as u64).min(useful).min(MAX_CONNECTIONS as u64);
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

/// Positioned write — `seek` + `write` would be a data race across segments.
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
                shared.emit_download(&id, "status");
                shared.toast(&format!("Download failed: {message}"), "error");
            }
        }
    }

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
    let mut download = shared.get(id).ok_or_else(|| anyhow!("Download not found"))?;

    // 1. Probe once: size, range support and the real filename.
    if download.final_url.is_none() {
        shared.update(id, |record| record.status = Status::Probing);
        shared.emit_download(id, "status");

        let info = probe(&shared.client, &download.url, download.headers.as_ref()).await?;
        let auto_named = download.auto_named.unwrap_or(false);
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
                let (file_name, file_path) = unique_path(&record.dir, &name);
                record.file_name = file_name;
                record.file_path = file_path.clone();
                record.part_path = format!("{file_path}.getwort.part");
                record.auto_named = Some(false);
            }
        });
        download = shared.get(id).ok_or_else(|| anyhow!("Download not found"))?;
    }

    if *stop.borrow() {
        return Ok(());
    }

    // 2. Segment plan (kept across pause/resume).
    shared.update(id, |record| {
        if record.segments.is_empty() {
            record.segments = plan_segments(record.size, record.connections, record.resumable);
        }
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

    // 4. One worker per segment.
    let abort = Arc::new(AtomicBool::new(false));
    let mut handles = Vec::with_capacity(download.segments.len());
    for index in 0..download.segments.len() {
        handles.push(tokio::spawn(run_segment(
            shared.clone(),
            id.to_string(),
            index,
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

async fn run_segment(
    shared: Arc<Shared>,
    id: String,
    index: usize,
    file: Arc<File>,
    mut stop: watch::Receiver<bool>,
    abort: Arc<AtomicBool>,
) -> anyhow::Result<()> {
    let mut failures: u32 = 0;

    loop {
        if *stop.borrow() || abort.load(Ordering::Relaxed) {
            return Ok(());
        }
        let Some(record) = shared.get(&id) else {
            return Ok(());
        };
        let Some(segment) = record.segments.get(index).cloned() else {
            return Ok(());
        };
        if segment.end > 0 && segment.pos >= segment.end {
            return Ok(());
        }

        shared.update(&id, |record| {
            record.active_connections = record.active_connections.saturating_add(1)
        });
        let before = segment.pos;
        let outcome = fetch_segment(&shared, &id, index, &file, &mut stop, &abort).await;
        shared.update(&id, |record| {
            record.active_connections = record.active_connections.saturating_sub(1)
        });

        match outcome {
            Ok(()) => return Ok(()),
            Err(error) => {
                if *stop.borrow() || abort.load(Ordering::Relaxed) {
                    return Ok(());
                }
                let after = shared
                    .get(&id)
                    .and_then(|record| record.segments.get(index).map(|segment| segment.pos))
                    .unwrap_or(before);
                failures = if after > before { 1 } else { failures.saturating_add(1) };
                if failures > MAX_RETRIES {
                    return Err(error);
                }
                // 1s, 2s, 4s … capped at 15s, with a little jitter.
                let backoff = (500u64 << failures.min(5)).min(15_000);
                let jitter = now_ms() % 400;
                tokio::time::sleep(Duration::from_millis(backoff + jitter)).await;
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
) -> anyhow::Result<()> {
    let record = shared.get(id).ok_or_else(|| anyhow!("Download not found"))?;
    let segment = record
        .segments
        .get(index)
        .cloned()
        .ok_or_else(|| anyhow!("Segment disappeared"))?;
    let url = record
        .final_url
        .clone()
        .unwrap_or_else(|| record.url.clone());

    let client = &shared.client;
    let request = build_request(client, &url, &record, &segment)?;
    let response = request.send().await?;
    let status = response.status();

    if status == StatusCode::RANGE_NOT_SATISFIABLE && segment.end > 0 && segment.pos >= segment.end
    {
        return Ok(());
    }
    if status == StatusCode::OK && segment.pos > 0 {
        anyhow::bail!("The server ignored the resume request — retry restarting this download");
    }
    if status != StatusCode::PARTIAL_CONTENT
        && !(status == StatusCode::OK && segment.pos == 0)
    {
        anyhow::bail!("{}", crate::util::http_status_message(status.as_u16()));
    }

    let mut stream = response.bytes_stream();
    let mut position = segment.pos;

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
                        if segment.end > 0 {
                            take = take.min((segment.end - position) as usize);
                        }
                        if take == 0 {
                            break;
                        }

                        shared.limiter.consume(take as u64).await;
                        write_at(file, &chunk[..take], position)?;
                        position += take as u64;

                        shared.update(id, |record| {
                            if let Some(slot) = record.segments.get_mut(index) {
                                slot.pos = position;
                            }
                            record.downloaded = record.downloaded.saturating_add(take as u64);
                        });

                        if segment.end > 0 && position >= segment.end {
                            return Ok(());
                        }
                    }
                }
            }
        }
    }

    // Unknown length: the stream itself told us where the file ends.
    if segment.end == 0 {
        shared.update(id, |record| {
            if let Some(slot) = record.segments.get_mut(index) {
                slot.end = position;
            }
            record.size = position;
            record.downloaded = record.segments.iter().map(|s| s.pos.saturating_sub(s.start)).sum();
        });
        return Ok(());
    }

    if position < segment.end {
        anyhow::bail!("The connection closed before the file finished");
    }
    Ok(())
}

fn build_request(
    client: &Client,
    url: &str,
    record: &crate::types::Download,
    segment: &Segment,
) -> anyhow::Result<reqwest::RequestBuilder> {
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

    Ok(request)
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

    if let Some(expected) = record.checksum.clone() {
        let path = record.part_path.clone();
        let algorithm = record
            .checksum_type
            .clone()
            .unwrap_or_else(|| "sha256".to_string());
        let actual =
            tokio::task::spawn_blocking(move || hash_file(&path, &algorithm)).await??;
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

    if shared.settings().notify_on_complete {
        shared.toast(&format!("{} finished downloading", record.file_name), "success");
        shared.emit(json!({
            "type": "notify",
            "title": "Download complete",
            "body": record.file_name,
        }));
    }

    Ok(())
}

pub fn hash_file(path: &str, algorithm: &str) -> anyhow::Result<String> {
    use std::io::Read;

    fn digest_file<H: Digest>(file: &mut File, hasher: &mut H, buffer: &mut [u8]) -> anyhow::Result<()> {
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
    fn hex_encoding_is_lowercase() {
        assert_eq!(to_hex(&[0x00, 0x1f, 0xab]), "001fab");
    }
}
