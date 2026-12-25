//! Video and audio pages, through `yt-dlp` — resolve first, download here.
//!
//! Prism (and every other "IDM alternative") ships a video downloader; this is
//! the honest version of one for GetWort: **`yt-dlp` finds the direct URL, the
//! engine downloads it**. Nothing is re-implemented: the resolved URL goes
//! through `Shared::add`, so a video gets the same 32 connections, resume,
//! crash safety, per-host budget, File DNA entry and AutoPilot pipeline as any
//! other file. `yt-dlp` is a lookup tool here, not a downloader.
//!
//! The binary is optional and never bundled: `probe` and `resolve` return a
//! sentence a person can act on when it is missing, and the UI shows that
//! sentence instead of a broken button.
//!
//! Fragmented qualities (HLS `.m3u8`, DASH `.mpd`) are **not** refused: the
//! engine already has a segment path for both (`job::run_hls`,
//! `job::run_dash`), so the manifest URL simply goes there. What GetWort does
//! not ship is ffmpeg: a page that only offers split video and audio streams
//! gives you two files, and `crate::mux` combines them with `-c copy` when an
//! ffmpeg is present (never bundled, same as `yt-dlp`), or says what is missing
//! when it is not.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Used when the setting is empty.
pub const DEFAULT_BIN: &str = "yt-dlp";

/// One selectable quality from a page.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Format {
    pub id: String,
    pub ext: String,
    /// `video` | `audio`
    pub kind: String,
    /// `1080p60`, `audio 128k`, … — what the UI shows.
    pub label: String,
    pub height: Option<u64>,
    pub fps: Option<u64>,
    pub vcodec: Option<String>,
    pub acodec: Option<String>,
    pub filesize: Option<u64>,
    /// kbit/s, when the page reports it.
    pub tbr: Option<f64>,
    pub protocol: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VideoInfo {
    pub title: String,
    pub uploader: Option<String>,
    pub duration: Option<u64>,
    pub thumbnail: Option<String>,
    pub webpage_url: String,
    pub formats: Vec<Format>,
}

/// What a resolution hands back to the caller: a plain URL the engine can fetch.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Resolved {
    pub url: String,
    pub file_name: String,
    pub headers: HashMap<String, String>,
    pub format_id: String,
    /// The URL is a playlist/manifest, so the engine's segment path takes it.
    pub stream: bool,
}

pub fn binary(configured: &str) -> String {
    let trimmed = configured.trim();
    if trimmed.is_empty() {
        DEFAULT_BIN.to_string()
    } else {
        trimmed.to_string()
    }
}

/// Turn a title into something a filesystem will accept on every platform.
pub fn safe_name(title: &str, ext: &str) -> String {
    let mut name = String::with_capacity(title.len());
    for character in title.chars() {
        let ok = !matches!(
            character,
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\n' | '\r' | '\t'
        ) && !character.is_control();
        name.push(if ok { character } else { ' ' });
    }
    // Collapse runs of spaces, trim, and never return an empty stem.
    let collapsed = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut stem: String = collapsed.chars().take(120).collect();
    while stem.ends_with('.') || stem.ends_with(' ') {
        stem.pop();
    }
    if stem.is_empty() {
        stem = "video".to_string();
    }
    let extension = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    if extension.is_empty() {
        stem
    } else {
        format!("{stem}.{extension}")
    }
}

/// The formats a human would actually pick: real video with a picture, real
/// audio with sound, and only protocols the engine can fetch itself.
pub fn parse_info(json: &Value) -> VideoInfo {
    let title = json
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("video")
        .to_string();
    let webpage_url = json
        .get("webpage_url")
        .and_then(Value::as_str)
        .or_else(|| json.get("original_url").and_then(Value::as_str))
        .unwrap_or_default()
        .to_string();

    let mut formats = Vec::new();
    let list = json.get("formats").and_then(Value::as_array).cloned();
    for entry in list.unwrap_or_default() {
        let protocol = entry
            .get("protocol")
            .and_then(Value::as_str)
            .map(str::to_string);
        // Plain HTTP(S) is the file path; m3u8/MPD is the segment path. Anything
        // else (`mhtml` storyboards, `rtmp`, `ism`) is not a download we can make.
        if let Some(protocol) = &protocol {
            let playable = protocol.starts_with("http")
                || protocol.contains("m3u8")
                || protocol.contains("dash")
                || protocol.contains("mpd");
            if !playable {
                continue;
            }
        }
        let note = entry
            .get("format_note")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if note.eq_ignore_ascii_case("storyboard") {
            continue;
        }
        let vcodec = entry
            .get("vcodec")
            .and_then(Value::as_str)
            .filter(|value| *value != "none")
            .map(str::to_string);
        let acodec = entry
            .get("acodec")
            .and_then(Value::as_str)
            .filter(|value| *value != "none")
            .map(str::to_string);
        if vcodec.is_none() && acodec.is_none() {
            continue;
        }
        // A direct URL is required: we are not going to re-run yt-dlp per chunk.
        let has_url = entry.get("url").and_then(Value::as_str).is_some()
            || entry
                .get("fragments")
                .and_then(Value::as_array)
                .map(|fragments| !fragments.is_empty())
                .unwrap_or(false);
        if !has_url {
            continue;
        }
        let id = entry
            .get("format_id")
            .and_then(Value::as_str)
            .unwrap_or("?")
            .to_string();
        let mut ext = entry
            .get("ext")
            .and_then(Value::as_str)
            .unwrap_or("mp4")
            .to_string();
        if let Some(protocol) = &protocol {
            if protocol.contains("m3u8") {
                ext = "m3u8".to_string();
            } else if protocol.contains("dash") || protocol.contains("mpd") {
                ext = "mpd".to_string();
            }
        }
        let height = entry.get("height").and_then(Value::as_u64);
        let fps = entry
            .get("fps")
            .and_then(Value::as_f64)
            .map(|value| value.round() as u64);
        let tbr = entry.get("tbr").and_then(Value::as_f64);
        let filesize = entry
            .get("filesize")
            .and_then(Value::as_u64)
            .or_else(|| entry.get("filesize_approx").and_then(Value::as_u64));

        let kind = if vcodec.is_some() { "video" } else { "audio" }.to_string();
        let label = match (&kind[..], height) {
            ("video", Some(height)) => match fps {
                Some(fps) if fps >= 50 => format!("{height}p{fps}"),
                _ => format!("{height}p"),
            },
            ("video", None) => format!("video {}", ext),
            _ => match entry.get("abr").and_then(Value::as_f64) {
                Some(abr) if abr > 0.0 => format!("audio {:.0}k", abr),
                _ => format!("audio {}", ext),
            },
        };

        formats.push(Format {
            id,
            ext,
            kind,
            label,
            height,
            fps,
            vcodec,
            acodec,
            filesize,
            tbr,
            protocol,
        });
    }

    // Best first: taller wins, then bitrate.
    formats.sort_by(|left, right| {
        right
            .height
            .unwrap_or(0)
            .cmp(&left.height.unwrap_or(0))
            .then_with(|| {
                right
                    .tbr
                    .unwrap_or(0.0)
                    .partial_cmp(&left.tbr.unwrap_or(0.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });

    VideoInfo {
        title,
        uploader: json
            .get("uploader")
            .and_then(Value::as_str)
            .map(str::to_string),
        duration: json
            .get("duration")
            .and_then(Value::as_f64)
            .map(|value| value.round() as u64),
        thumbnail: json
            .get("thumbnail")
            .and_then(Value::as_str)
            .map(str::to_string),
        webpage_url,
        formats,
    }
}

/// Is this URL one file, or a playlist the segment path has to walk? And what
/// extension should the finished file carry?
///
/// An HLS manifest holds MPEG-TS segments, so the joined output is `.ts`; a DASH
/// manifest holds fMP4, so `.mp4` is honest. Anything else keeps the extension
/// yt-dlp reported.
pub fn target_kind(url: &str, reported_ext: &str) -> (bool, String) {
    let lower = url.to_ascii_lowercase();
    let clean = lower.split(['?', '#']).next().unwrap_or_default();
    if clean.ends_with(".m3u8") || clean.ends_with(".m3u") {
        return (true, "ts".to_string());
    }
    if clean.ends_with(".mpd") {
        return (true, "mp4".to_string());
    }
    let ext = reported_ext.trim().trim_start_matches('.');
    if ext.is_empty() {
        (false, "mp4".to_string())
    } else {
        (false, ext.to_string())
    }
}

/// The single best format for a mode, used when the caller does not name one.
pub fn best(info: &VideoInfo, mode: &str) -> Option<Format> {
    let wanted = if mode == "audio" { "audio" } else { "video" };
    info.formats
        .iter()
        .filter(|format| format.kind == wanted)
        .max_by(|left, right| {
            left.height
                .unwrap_or(0)
                .cmp(&right.height.unwrap_or(0))
                .then_with(|| {
                    left.tbr
                        .unwrap_or(0.0)
                        .partial_cmp(&right.tbr.unwrap_or(0.0))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
        })
        .cloned()
        .or_else(|| {
            // A progressive format carries both, so it can serve either mode.
            info.formats.first().cloned()
        })
}

// ------------------------------------------------------------------- running

/// `yt-dlp --version`, or a sentence explaining what to install.
pub async fn version(bin: &str) -> Result<String, String> {
    let bin = bin.to_string();
    let command = bin.clone();
    let joined = tokio::task::spawn_blocking(move || {
        std::process::Command::new(&command).arg("--version").output()
    })
    .await
    .map_err(|error| format!("could not run yt-dlp: {error}"))?;

    match joined {
        Ok(output) if output.status.success() => Ok(String::from_utf8_lossy(&output.stdout)
            .trim()
            .to_string()),
        Ok(output) => Err(format!(
            "`{bin} --version` exited {}. Get it from https://github.com/yt-dlp/yt-dlp#installation",
            output.status
        )),
        Err(error) => Err(format!(
            "`{bin}` was not found ({error}). Install yt-dlp, or set its path in Settings → Automation."
        )),
    }
}

async fn run_json(bin: &str, args: Vec<String>) -> Result<Value, String> {
    let bin_owned = bin.to_string();
    let joined = tokio::task::spawn_blocking(move || {
        std::process::Command::new(&bin_owned).args(&args).output()
    })
    .await
    .map_err(|error| format!("could not run yt-dlp: {error}"))?;

    let output = match joined {
        Ok(output) => output,
        Err(error) => {
            return Err(format!(
                "`{bin}` was not found ({error}). Install yt-dlp, or set its path in Settings → Automation."
            ))
        }
    };
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr);
        let first = message
            .lines()
            .find(|line| line.starts_with("ERROR"))
            .unwrap_or_else(|| message.lines().last().unwrap_or("yt-dlp failed"));
        return Err(first.trim().to_string());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    serde_json::from_str(text.trim())
        .map_err(|error| format!("yt-dlp printed something that is not JSON: {error}"))
}

/// Ask yt-dlp what is behind a page.
pub async fn probe(bin: &str, url: &str) -> Result<VideoInfo, String> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("Only http(s) links can be resolved".to_string());
    }
    let json = run_json(
        bin,
        vec![
            "-J".to_string(),
            "--no-warnings".to_string(),
            "--no-playlist".to_string(),
            url.to_string(),
        ],
    )
    .await?;
    let info = parse_info(&json);
    if info.formats.is_empty() {
        return Err("yt-dlp found no downloadable format for this page".to_string());
    }
    Ok(info)
}

/// Resolve one format into a URL the engine can fetch, with the headers the
/// origin expects (a `Referer` is often the difference between 200 and 403).
pub async fn resolve(bin: &str, url: &str, format: &str) -> Result<Resolved, String> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("Only http(s) links can be resolved".to_string());
    }
    let json = run_json(
        bin,
        vec![
            "-J".to_string(),
            "--no-warnings".to_string(),
            "--no-playlist".to_string(),
            "-f".to_string(),
            format.to_string(),
            url.to_string(),
        ],
    )
    .await?;
    let info = parse_info(&json);

    // What yt-dlp picked, from the selected format's own record. This is where
    // the direct CDN URL and the headers that CDN expects live.
    let mut direct_url = String::new();
    let mut ext = String::new();
    let mut entry = Value::Null;
    if let Some(downloads) = json.get("requested_downloads").and_then(Value::as_array) {
        if let Some(first) = downloads.first() {
            direct_url = first
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            ext = first
                .get("ext")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            entry = first.clone();
        }
    }
    if direct_url.is_empty() {
        // Some extractors only fill the format list.
        if let Some(list) = json.get("formats").and_then(Value::as_array) {
            if let Some(found) = list.iter().find(|item| {
                item.get("format_id").and_then(Value::as_str) == Some(format)
                    && item.get("url").and_then(Value::as_str).is_some()
            }) {
                direct_url = found
                    .get("url")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                ext = found
                    .get("ext")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                entry = found.clone();
            }
        }
    }

    if direct_url.is_empty() {
        // Last resort: plain `-g`, the URL only, no metadata.
        let bin_owned = bin.to_string();
        let target = url.to_string();
        let format_owned = format.to_string();
        let joined = tokio::task::spawn_blocking(move || {
            std::process::Command::new(&bin_owned)
                .args([
                    "-g",
                    "--no-warnings",
                    "--no-playlist",
                    "-f",
                    &format_owned,
                    &target,
                ])
                .output()
        })
        .await
        .map_err(|error| format!("could not run yt-dlp: {error}"))?;
        let output = joined.map_err(|error| format!("`{bin}` was not found ({error})"))?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
        }
        direct_url = String::from_utf8_lossy(&output.stdout)
            .lines()
            .next()
            .unwrap_or_default()
            .trim()
            .to_string();
        if direct_url.is_empty() {
            return Err("yt-dlp returned no URL for that format".to_string());
        }
    }
    if ext.is_empty() {
        ext = info
            .formats
            .iter()
            .find(|item| item.id == format)
            .map(|item| item.ext.clone())
            .unwrap_or_else(|| "mp4".to_string());
    }

    // A fragmented quality resolves to a playlist or manifest. The engine has a
    // path for both (`run_hls` / `run_dash`), so it becomes a normal download
    // whose name carries the right extension.
    let (stream, file_ext) = target_kind(&direct_url, &ext);

    let mut headers = HashMap::new();
    for (key, value) in entry
        .get("http_headers")
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .filter_map(|(key, value)| value.as_str().map(|value| (key.clone(), value.to_string())))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
    {
        // The engine sets its own User-Agent; only carry what matters.
        if key.eq_ignore_ascii_case("user-agent") {
            continue;
        }
        headers.insert(key, value);
    }
    if !headers.keys().any(|key| key.eq_ignore_ascii_case("referer")) {
        headers.insert("Referer".to_string(), url.to_string());
    }

    let title = if info.title.is_empty() {
        "video".to_string()
    } else {
        info.title.clone()
    };
    Ok(Resolved {
        url: direct_url,
        file_name: safe_name(&title, &file_ext),
        headers,
        format_id: format.to_string(),
        stream,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Value {
        json!({
            "title": "A  video: with/slashes? and \"quotes\"",
            "uploader": "Some Channel",
            "duration": 612.4,
            "thumbnail": "https://i.example/thumb.jpg",
            "webpage_url": "https://video.example/watch?v=abc",
            "formats": [
                { "format_id": "sb0", "ext": "mhtml", "protocol": "mhtml",
                  "format_note": "storyboard", "vcodec": "none", "acodec": "none" },
                { "format_id": "140", "ext": "m4a", "protocol": "https", "vcodec": "none",
                  "acodec": "mp4a.40.2", "abr": 128.0, "tbr": 129.5,
                  "url": "https://cdn.example/audio.m4a", "filesize": 9_800_000 },
                { "format_id": "18", "ext": "mp4", "protocol": "https", "height": 360,
                  "vcodec": "avc1", "acodec": "mp4a", "tbr": 600.0, "fps": 30,
                  "url": "https://cdn.example/360.mp4", "filesize": 30_000_000 },
                { "format_id": "137", "ext": "mp4", "protocol": "https", "height": 1080,
                  "vcodec": "avc1", "acodec": "none", "tbr": 4_500.0, "fps": 60,
                  "url": "https://cdn.example/1080.mp4", "filesize": 400_000_000 },
                { "format_id": "hls", "ext": "mp4", "protocol": "m3u8_native",
                  "height": 2160, "vcodec": "avc1", "acodec": "none",
                  "url": "https://cdn.example/hls/2160.m3u8" }
            ]
        })
    }

    #[test]
    fn formats_are_filtered_and_sorted() {
        let info = parse_info(&sample());
        assert_eq!(info.title, "A  video: with/slashes? and \"quotes\"");
        assert_eq!(info.uploader.as_deref(), Some("Some Channel"));
        assert_eq!(info.duration, Some(612));
        // storyboard dropped; the HLS quality stays, because the engine has a
        // segment path for it.
        assert_eq!(info.formats.len(), 4, "{:?}", info.formats);
        // best first
        assert_eq!(info.formats[0].id, "hls");
        assert_eq!(info.formats[0].ext, "m3u8");
        assert_eq!(info.formats[0].label, "2160p");
        assert_eq!(info.formats[1].id, "137");
        assert_eq!(info.formats[1].label, "1080p60");
        assert_eq!(info.formats[2].label, "360p");
        assert_eq!(info.formats[3].label, "audio 128k");
        assert_eq!(info.formats[3].kind, "audio");
    }

    #[test]
    fn best_picks_by_mode() {
        let info = parse_info(&sample());
        // Quality first: the 2160p stream beats the 1080p file.
        assert_eq!(best(&info, "video").map(|format| format.id), Some("hls".to_string()));
        assert_eq!(best(&info, "audio").map(|format| format.id), Some("140".to_string()));
        // An unknown mode behaves like video.
        assert_eq!(best(&info, "nonsense").map(|format| format.id), Some("hls".to_string()));
    }

    #[test]
    fn names_are_safe_on_every_platform() {
        assert_eq!(
            safe_name("A  video: with/slashes? and \"quotes\"", "mp4"),
            "A video with slashes and quotes.mp4"
        );
        // Extensions are normalised to lower case.
        assert_eq!(safe_name("dots... ", "MP4"), "dots.mp4");
        assert_eq!(safe_name("   ", "mp4"), "video.mp4");
        assert_eq!(safe_name("name", ""), "name");
        assert!(!safe_name("a/b", "mp4").contains('/'));
    }

    #[test]
    fn a_missing_binary_says_what_to_install() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let error = runtime
            .block_on(version("/nonexistent/yt-dlp-for-tests"))
            .unwrap_err();
        assert!(error.contains("/nonexistent/yt-dlp-for-tests"), "{error}");
        assert!(error.contains("Install yt-dlp"), "{error}");
    }

    #[test]
    fn a_bad_link_is_refused_before_spawning() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let error = runtime
            .block_on(probe("/nonexistent/yt-dlp-for-tests", "file:///etc/passwd"))
            .unwrap_err();
        assert!(error.contains("Only http(s)"), "{error}");
    }

    #[test]
    fn a_playlist_is_a_stream_and_a_file_is_a_file() {
        assert_eq!(
            target_kind("https://cdn.example/hls/720.m3u8?token=abc", "mp4"),
            (true, "ts".to_string())
        );
        assert_eq!(
            target_kind("https://cdn.example/v/master.M3U8", ""),
            (true, "ts".to_string())
        );
        assert_eq!(
            target_kind("https://cdn.example/dash/manifest.mpd", "mp4"),
            (true, "mp4".to_string())
        );
        assert_eq!(
            target_kind("https://cdn.example/v/720.mp4", "mp4"),
            (false, "mp4".to_string())
        );
        assert_eq!(
            target_kind("https://cdn.example/v/track", ".m4a"),
            (false, "m4a".to_string())
        );
        assert_eq!(
            target_kind("https://cdn.example/v/track", "  "),
            (false, "mp4".to_string())
        );
    }

    #[test]
    fn the_configured_binary_wins() {
        assert_eq!(binary(""), DEFAULT_BIN);
        assert_eq!(binary("   "), DEFAULT_BIN);
        assert_eq!(binary(" /opt/yt-dlp "), "/opt/yt-dlp");
    }
}
