//! Parsers for the three input formats the UI accepts.
//!
//! Aria2 input files, GetWort's own export, and Metalink. Pure functions over
//! text: they return `AddInput` values or an `ApiError`, and never touch state,
//! which is what makes them testable without a running manager.

use crate::api::prelude::*;

/// Minimal metalink reader: `<file name="…">` with `<url>` mirrors and a
/// `<hash type="sha-256">`. Enough for the .meta4 files aria2 and mirror sites
/// publish, without pulling an XML dependency into the engine.
pub(crate) fn parse_metalink(data: &str, start: bool) -> Result<Vec<AddInput>, ApiError> {
    fn attribute(tag: &str, name: &str) -> Option<String> {
        let index = tag.find(&format!("{name}="))?;
        let rest = &tag[index + name.len() + 1..];
        let quote = rest.chars().next()?;
        if quote != '"' && quote != '\'' {
            return None;
        }
        let body = &rest[1..];
        let end = body.find(quote)?;
        Some(body[..end].to_string())
    }

    let mut inputs = Vec::new();
    for block in data.split("<file").skip(1) {
        let name = attribute(block, "name").unwrap_or_default();

        let mut urls: Vec<String> = Vec::new();
        let mut rest = block;
        while let Some(open) = rest.find("<url") {
            let after = &rest[open..];
            let Some(tag_end) = after.find('>') else { break };
            let body = &after[tag_end + 1..];
            let Some(close) = body.find("</url>") else { break };
            let url = body[..close].trim().to_string();
            if url.starts_with("http") && !urls.iter().any(|known| known == &url) {
                urls.push(url);
            }
            rest = &body[close + 6..];
        }

        if urls.is_empty() {
            continue;
        }

        let mut checksum = None;
        let mut checksum_type = None;
        let mut hashes = block;
        while let Some(open) = hashes.find("<hash") {
            let after = &hashes[open..];
            let Some(tag_end) = after.find('>') else { break };
            let tag = &after[..tag_end];
            let body = &after[tag_end + 1..];
            let Some(close) = body.find("</hash>") else { break };
            let algorithm = attribute(tag, "type").unwrap_or_default().to_lowercase();
            let value = body[..close].trim().to_string();
            if !value.is_empty() {
                let mapped = match algorithm.as_str() {
                    "sha-256" | "sha256" => Some("sha256"),
                    "sha-1" | "sha1" => Some("sha1"),
                    "md5" => Some("md5"),
                    _ => None,
                };
                if let Some(mapped) = mapped {
                    checksum = Some(value);
                    checksum_type = Some(mapped.to_string());
                    break;
                }
            }
            hashes = &body[close + 7..];
        }

        inputs.push(AddInput {
            url: urls[0].clone(),
            mirrors: urls[1..].to_vec(),
            priority: None,
            limit: None,
            max_retries: None,
            dir: None,
            file_name: if name.trim().is_empty() { None } else { Some(name) },
            connections: None,
            checksum,
            checksum_type,
            headers: None,
            start,
        });
    }

    if inputs.is_empty() {
        return Err(ApiError::bad_request("No <file> entries in that metalink"));
    }
    Ok(inputs)
}

pub(crate) fn parse_getwort_export(data: &str, start: bool) -> Result<Vec<AddInput>, ApiError> {
    let parsed: Value = serde_json::from_str(data)
        .map_err(|_| ApiError::bad_request("That is not a GetWort export file"))?;
    let list = parsed
        .get("downloads")
        .and_then(|value| value.as_array())
        .cloned()
        .or_else(|| parsed.as_array().cloned())
        .ok_or_else(|| ApiError::bad_request("That is not a GetWort export file"))?;

    Ok(list
        .into_iter()
        .filter_map(|entry| {
            let url = entry.get("url").and_then(|value| value.as_str())?.to_string();
            let mut mirrors: Vec<String> = entry
                .get("urls")
                .and_then(|value| value.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str())
                        .map(|item| item.to_string())
                        .collect()
                })
                .unwrap_or_default();
            mirrors.retain(|mirror| mirror != &url);
            Some(AddInput {
                url,
                mirrors,
                priority: entry
                    .get("priority")
                    .and_then(|value| value.as_u64())
                    .map(|value| value as u8),
                limit: entry.get("limit").and_then(|value| value.as_u64()),
                max_retries: entry
                    .get("maxRetries")
                    .and_then(|value| value.as_u64())
                    .map(|value| value as u32),
                dir: entry
                    .get("dir")
                    .and_then(|value| value.as_str())
                    .map(|value| value.to_string()),
                file_name: entry
                    .get("fileName")
                    .and_then(|value| value.as_str())
                    .map(|value| value.to_string()),
                connections: entry
                    .get("connections")
                    .and_then(|value| value.as_u64())
                    .map(|value| value as u32),
                checksum: entry
                    .get("checksum")
                    .and_then(|value| value.as_str())
                    .map(|value| value.to_string()),
                checksum_type: entry
                    .get("checksumType")
                    .and_then(|value| value.as_str())
                    .map(|value| value.to_string()),
                headers: entry.get("headers").and_then(|value| {
                    value.as_object().map(|object| {
                        object
                            .iter()
                            .filter_map(|(key, value)| {
                                value.as_str().map(|value| (key.clone(), value.to_string()))
                            })
                            .collect()
                    })
                }),
                start,
            })
        })
        .collect())
}

/// aria2's `-i` input file: bare URLs plus indented `key=value` options.
pub(crate) fn parse_aria2_input(data: &str, start: bool) -> Result<Vec<AddInput>, ApiError> {
    let mut inputs: Vec<AddInput> = Vec::new();
    for raw in data.lines() {
        let line = raw.trim_end();
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let indented = line.starts_with(' ') || line.starts_with('\t');
        if !indented && (line.starts_with("http://") || line.starts_with("https://")) {
            inputs.push(AddInput {
                url: line.trim().to_string(),
                mirrors: Vec::new(),
                priority: None,
                limit: None,
                max_retries: None,
                dir: None,
                file_name: None,
                connections: None,
                checksum: None,
                checksum_type: None,
                headers: None,
                start,
            });
            continue;
        }
        let Some(entry) = inputs.last_mut() else {
            continue;
        };
        let Some((key, value)) = line.trim().split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "dir" => entry.dir = Some(value.to_string()),
            "out" => entry.file_name = Some(value.to_string()),
            "split" | "max-connection-per-server" => {
                entry.connections = value.parse::<u32>().ok().map(|value| value.clamp(1, 32));
            }
            "max-download-limit" => {
                entry.limit = parse_rate(value);
            }
            "max-tries" => {
                entry.max_retries = value.parse::<u32>().ok().map(|value| value.clamp(1, 50));
            }
            "checksum" => {
                // aria2 writes "sha-256=<hex>"
                if let Some((kind, hash)) = value.split_once('=') {
                    entry.checksum = Some(hash.trim().to_string());
                    entry.checksum_type = Some(kind.trim().replace('-', "").to_lowercase());
                }
            }
            "referer" | "http-referer" => {
                let headers = entry.headers.get_or_insert_with(HashMap::new);
                headers.insert("Referer".to_string(), value.to_string());
            }
            "user-agent" => {
                let headers = entry.headers.get_or_insert_with(HashMap::new);
                headers.insert("User-Agent".to_string(), value.to_string());
            }
            "header" => {
                if let Some((name, header_value)) = value.split_once(':') {
                    let headers = entry.headers.get_or_insert_with(HashMap::new);
                    headers.insert(name.trim().to_string(), header_value.trim().to_string());
                }
            }
            "pause" => {
                if value == "true" {
                    entry.start = false;
                }
            }
            _ => {}
        }
    }
    Ok(inputs)
}

/// aria2 accepts `1M`, `500K`, `2M`… for rates.
pub(crate) fn parse_rate(value: &str) -> Option<u64> {
    let text = value.trim();
    if text.is_empty() || text == "0" {
        return Some(0);
    }
    let (number, scale) = match text.chars().last()? {
        'k' | 'K' => (&text[..text.len() - 1], 1024f64),
        'm' | 'M' => (&text[..text.len() - 1], 1024f64 * 1024.0),
        'g' | 'G' => (&text[..text.len() - 1], 1024f64 * 1024.0 * 1024.0),
        _ => (text, 1.0),
    };
    number
        .trim()
        .parse::<f64>()
        .ok()
        .map(|number| (number * scale).max(0.0) as u64)
}
