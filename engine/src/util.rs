//! Small helpers: filenames, HTTP header parsing, time.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Windows is the stricter platform, so one sanitizer keeps names portable.
pub fn sanitize_file_name(name: &str, fallback: &str) -> String {
    let base = Path::new(name)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| name.to_string());

    let mut clean: String = base
        .chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if (c as u32) < 0x20 => '_',
            c => c,
        })
        .collect();

    clean = clean.trim_matches(|c: char| c == '.' || c == ' ').to_string();
    clean = clean.trim_start_matches('.').to_string();

    if clean.is_empty() {
        return fallback.to_string();
    }

    let lower = clean.to_lowercase();
    let reserved = ["con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7",
        "com8", "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9"];
    let stem = lower.split('.').next().unwrap_or("").to_string();
    if reserved.contains(&stem.as_str()) {
        clean = format!("_{clean}");
    }

    if clean.len() > 180 {
        let ext = Path::new(&clean)
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        let ext = if ext.len() > 16 { String::new() } else { ext };
        let keep = 180usize.saturating_sub(ext.len());
        let mut truncated: String = clean.chars().take(keep).collect();
        truncated.push_str(&ext);
        clean = truncated;
    }

    clean
}

/// Pick a free path, appending " (1)", " (2)"… like a browser would.
pub fn unique_path(dir: &str, file_name: &str) -> (String, String) {
    unique_path_avoiding(dir, file_name, &HashSet::new())
}

/// Same, but also skips paths that other queued downloads already reserved.
pub fn unique_path_avoiding(
    dir: &str,
    file_name: &str,
    reserved: &HashSet<String>,
) -> (String, String) {
    let ext = Path::new(file_name)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let stem = if ext.is_empty() {
        file_name.to_string()
    } else {
        file_name[..file_name.len().saturating_sub(ext.len())].to_string()
    };

    let mut candidate = Path::new(dir).join(file_name);
    let mut index = 1;
    loop {
        let path = candidate.to_string_lossy().to_string();
        let part = PathBuf::from(format!("{path}.getwort.part"));
        if !candidate.exists() && !part.exists() && !reserved.contains(&path) {
            break;
        }
        candidate = Path::new(dir).join(format!("{stem} ({index}){ext}"));
        index += 1;
        if index > 999 {
            break;
        }
    }

    let name = candidate
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| file_name.to_string());
    (name, candidate.to_string_lossy().to_string())
}

/// `bytes 0-0/12345` → (0, 0, 12345)
pub fn parse_content_range(value: &str) -> Option<(u64, u64, u64)> {
    let v = value.trim();
    let rest = v.strip_prefix("bytes").or_else(|| v.strip_prefix("BYTES"))?;
    let rest = rest.trim();
    let (range, total) = rest.split_once('/')?;
    let (start, end) = range.split_once('-')?;
    let start = start.trim().parse::<u64>().ok()?;
    let end = end.trim().parse::<u64>().ok()?;
    let total = if total.trim() == "*" {
        0
    } else {
        total.trim().parse::<u64>().ok()?
    };
    Some((start, end, total))
}

pub fn parse_content_disposition(value: &str) -> Option<String> {
    // RFC 5987: filename*=UTF-8''name
    for part in value.split(';') {
        let part = part.trim();
        if let Some(rest) = part.strip_prefix("filename*=") {
            let rest = rest.trim_matches('"');
            let encoded = rest.split("''").nth(1).unwrap_or(rest);
            let decoded = percent_decode(encoded);
            if !decoded.is_empty() {
                return Some(decoded);
            }
        }
    }
    for part in value.split(';') {
        let part = part.trim();
        if let Some(rest) = part.strip_prefix("filename=") {
            let name = rest.trim().trim_matches('"').trim_matches('\'');
            if !name.is_empty() {
                return Some(name.to_string());
            }
        }
    }
    None
}

pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let high = (bytes[i + 1] as char).to_digit(16);
            let low = (bytes[i + 2] as char).to_digit(16);
            if let (Some(high), Some(low)) = (high, low) {
                out.push((high * 16 + low) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

pub fn file_name_from_url(url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(url).ok()?;
    let segments: Vec<&str> = parsed.path_segments()?.filter(|s| !s.is_empty()).collect();
    if let Some(last) = segments.last() {
        let decoded = percent_decode(last);
        if !decoded.is_empty() {
            return Some(sanitize_file_name(&decoded, "download"));
        }
    }
    let host = parsed.host_str().unwrap_or("download");
    Some(sanitize_file_name(host, "download"))
}

pub fn http_status_message(status: u16) -> String {
    match status {
        400 => "The server rejected the request (400)".to_string(),
        401 => "Authentication required (401)".to_string(),
        403 => "Access denied by the server (403)".to_string(),
        404 => "File not found on the server (404)".to_string(),
        410 => "The file was removed from the server (410)".to_string(),
        429 => "The server is rate limiting us (429) — try fewer connections".to_string(),
        500..=599 => format!("The server had a problem ({status})"),
        other => format!("Unexpected server response ({other})"),
    }
}

/// Short human-readable reason for a transport error.
pub fn describe_error(err: &dyn std::error::Error) -> String {
    let text = err.to_string();
    let lower = text.to_lowercase();
    if lower.contains("not enough space") || lower.contains("no space left") {
        return "Not enough disk space".to_string();
    }
    if lower.contains("permission denied") {
        return "Permission denied".to_string();
    }
    if lower.contains("connection refused") {
        return "Connection refused".to_string();
    }
    if lower.contains("timed out") || lower.contains("timeout") {
        return "Connection timed out".to_string();
    }
    if lower.contains("dns") || lower.contains("failed to lookup") {
        return "Host not found".to_string();
    }
    if lower.contains("connection reset") {
        return "Connection reset by the server".to_string();
    }
    text
}

pub fn format_bytes(bytes: u64) -> String {
    if bytes == 0 {
        return "0 B".to_string();
    }
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut index = 0;
    while value >= 1024.0 && index < units.len() - 1 {
        value /= 1024.0;
        index += 1;
    }
    if index == 0 {
        format!("{} {}", bytes, units[index])
    } else if value >= 100.0 {
        format!("{value:.0} {}", units[index])
    } else if value >= 10.0 {
        format!("{value:.1} {}", units[index])
    } else {
        format!("{value:.2} {}", units[index])
    }
}

/// Coarse bucket used by the UI to group downloads (Gopeed/ABDM style).
pub fn category_of(file_name: &str, content_type: Option<&str>) -> &'static str {
    let extension = std::path::Path::new(file_name)
        .extension()
        .map(|value| value.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    match extension.as_str() {
        "mp4" | "mkv" | "avi" | "mov" | "webm" | "m4v" | "flv" | "wmv" | "mpg" | "mpeg" | "ts"
        | "m3u8" => "video",
        "mp3" | "flac" | "wav" | "ogg" | "m4a" | "aac" | "opus" | "wma" => "audio",
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "svg" | "bmp" | "heic" | "tiff" => "image",
        "zip" | "rar" | "7z" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "iso" | "cab"
        | "whl" => "archive",
        "pdf" | "epub" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md"
        | "csv" | "rtf" => "document",
        "exe" | "msi" | "deb" | "rpm" | "appimage" | "apk" | "dmg" | "pkg" | "jar" => "program",
        _ => match content_type {
            Some(value) if value.starts_with("video/") => "video",
            Some(value) if value.starts_with("audio/") => "audio",
            Some(value) if value.starts_with("image/") => "image",
            Some(value) if value.starts_with("text/") => "document",
            Some(value) if value.contains("zip") || value.contains("tar") => "archive",
            Some(value) if value.contains("compressed") => "archive",
            Some(value) if value.contains("pdf") || value.contains("word") || value.contains("sheet") => {
                "document"
            }
            _ => "other",
        },
    }
}

pub fn shorten(text: &str) -> String {
    text.chars().take(12).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_windows_hostile_names() {
        assert_eq!(sanitize_file_name("a/b:c*d?.zip", "x"), "b_c_d_.zip");
        assert_eq!(sanitize_file_name("..", "fallback"), "fallback");
        assert_eq!(sanitize_file_name("CON.txt", "x"), "_CON.txt");
    }

    #[test]
    fn parses_content_range_and_disposition() {
        assert_eq!(parse_content_range("bytes 0-0/17122494"), Some((0, 0, 17122494)));
        assert_eq!(
            parse_content_disposition("attachment; filename=\"report final.pdf\""),
            Some("report final.pdf".to_string())
        );
        assert_eq!(
            parse_content_disposition("attachment; filename*=UTF-8''na%C3%AFve.txt"),
            Some("naïve.txt".to_string())
        );
    }

    #[test]
    fn decodes_percent_escapes() {
        assert_eq!(percent_decode("hello%20world"), "hello world");
        assert_eq!(percent_decode("100%"), "100%");
    }

    #[test]
    fn buckets_into_categories() {
        assert_eq!(category_of("movie.mkv", None), "video");
        assert_eq!(category_of("podcast.MP3", None), "audio");
        assert_eq!(category_of("photo.png", None), "image");
        assert_eq!(category_of("archive.tar.gz", None), "archive");
        assert_eq!(category_of("paper.pdf", None), "document");
        assert_eq!(category_of("setup.exe", None), "program");
        assert_eq!(category_of("file.bin", Some("video/mp4")), "video");
        assert_eq!(category_of("file.bin", None), "other");
    }

    #[test]
    fn formats_bytes() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1536), "1.50 KB");
        assert_eq!(format_bytes(17_122_494), "16.3 MB");
    }
}

/// `"HH:MM"` → minutes since midnight. Returns `None` for anything else.
pub fn minutes_of_day(text: &str) -> Option<i64> {
    let (hours, minutes) = text.trim().split_once(':')?;
    let hours: i64 = hours.trim().parse().ok()?;
    let minutes: i64 = minutes.trim().parse().ok()?;
    if !(0..24).contains(&hours) || !(0..60).contains(&minutes) {
        return None;
    }
    Some(hours * 60 + minutes)
}

/// Folder name used by the auto-sort feature.
pub fn category_folder(category: &str) -> &'static str {
    match category {
        "video" => "Video",
        "audio" => "Audio",
        "image" => "Images",
        "archive" => "Archives",
        "document" => "Documents",
        "program" => "Programs",
        _ => "Other",
    }
}

#[cfg(test)]
mod clock_tests {
    use super::*;

    #[test]
    fn parses_hh_mm() {
        assert_eq!(minutes_of_day("00:00"), Some(0));
        assert_eq!(minutes_of_day("7:5"), Some(425));
        assert_eq!(minutes_of_day("23:59"), Some(1439));
        assert_eq!(minutes_of_day("24:00"), None);
        assert_eq!(minutes_of_day("12"), None);
        assert_eq!(minutes_of_day("noon"), None);
    }

    #[test]
    fn maps_categories_to_folders() {
        assert_eq!(category_folder("video"), "Video");
        assert_eq!(category_folder("archive"), "Archives");
        assert_eq!(category_folder("nope"), "Other");
    }
}
