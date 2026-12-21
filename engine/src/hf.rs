//! Hugging Face model downloads, by name, link or page.
//!
//! Prism ships a whole model browser. The part that actually matters for a
//! downloader is smaller than it looks: turn `hf:owner/repo/file.gguf` (or a
//! `huggingface.co` link) into a real download, and carry the **per-file
//! SHA-256** the Hub publishes for LFS files into the download's checksum — so
//! the bytes are verified by the same code that verifies every other file.
//!
//! Two details are not optional for real use:
//!
//! * **gated repositories** need a token, sent as a bearer header on the tree
//!   call *and* on the download itself, and nowhere else;
//! * **mirrors** (`hf-mirror.com` and friends) are a different base URL for the
//!   same layout, so the host is a setting rather than a hard-coded constant.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Used when the setting is empty.
pub const DEFAULT_HOST: &str = "https://huggingface.co";

/// Where a link points: a repository, a revision, and possibly one file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    /// `owner/name`.
    pub repo: String,
    /// Branch, tag or commit. `main` unless the link says otherwise.
    pub revision: String,
    /// `None` = the whole repository: the UI lists the files first.
    pub path: Option<String>,
}

/// One downloadable file in a repository.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub path: String,
    pub size: u64,
    /// The Hub's SHA-256 for this file, when it is stored with LFS.
    pub sha256: Option<String>,
    /// Small files are plain git blobs, with no SHA-256 to check against.
    pub lfs: bool,
}

/// Cheap check: could this be a Hugging Face reference at all? Used to decide
/// whether the UI offers the panel, so it must not need a network call.
pub fn looks_like(input: &str) -> bool {
    let text = input.trim().to_ascii_lowercase();
    text.starts_with("hf:")
        || text.starts_with("hf://")
        || text.contains("huggingface.co/")
        || text.contains("hf-mirror.com/")
}

fn encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        let keep = byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'_' | b'.' | b'~' | b'/');
        if keep {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// `owner/repo`, `owner/repo@rev/file`, `owner/repo/file`, a `huggingface.co`
/// link, a `/resolve/` or `/blob/` link, or a `/tree/` link.
pub fn parse(input: &str) -> Result<Target, String> {
    let mut text = input.trim();
    if text.is_empty() {
        return Err("Empty link".to_string());
    }
    for prefix in [
        "hf://",
        "hf:",
        "https://huggingface.co/",
        "http://huggingface.co/",
        "https://hf-mirror.com/",
        "http://hf-mirror.com/",
        "huggingface.co/",
        "hf-mirror.com/",
    ] {
        if let Some(rest) = text.strip_prefix(prefix) {
            text = rest;
            break;
        }
    }
    let text = text
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .trim();
    // A trailing slash is harmless; a leading one would hide an empty owner.
    let text = text.trim_end_matches('/');
    if text.is_empty() {
        return Err("That link has no repository in it".to_string());
    }

    let mut parts = text.split('/');
    let owner = parts.next().unwrap_or_default().trim();
    let mut name = parts.next().unwrap_or_default().trim();
    let rest: Vec<&str> = parts.collect();

    if owner.is_empty() || name.is_empty() {
        return Err("A repository is written `owner/name`".to_string());
    }
    if owner.contains(char::is_whitespace) || name.contains(char::is_whitespace) {
        return Err("That does not look like a repository name".to_string());
    }

    // `repo@revision`
    let mut revision = "main".to_string();
    if let Some((head, tail)) = name.split_once('@') {
        if head.is_empty() || tail.is_empty() {
            return Err("That revision is incomplete".to_string());
        }
        name = head;
        revision = tail.to_string();
    }

    // `/resolve/<rev>/<path>`, `/blob/<rev>/<path>`, `/tree/<rev>[/<dir>]`
    let mut path: Option<String> = None;
    let mut tail: &[&str] = &rest;
    if let Some(first) = rest.first() {
        if (*first == "resolve" || *first == "blob" || *first == "tree") && rest.len() >= 2 {
            revision = rest[1].to_string();
            tail = &rest[2..];
            // A tree link points at a directory, not a file.
            if *first == "tree" {
                tail = &[];
            }
        }
    }
    let joined = tail.join("/");
    let joined = joined.trim_matches('/');
    if !joined.is_empty() {
        path = Some(joined.to_string());
    }

    if revision.trim().is_empty() {
        return Err("That revision is empty".to_string());
    }

    Ok(Target {
        repo: format!("{owner}/{name}"),
        revision,
        path,
    })
}

fn host(configured: &str) -> String {
    let trimmed = configured.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        DEFAULT_HOST.to_string()
    } else if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    }
}

/// Where one file actually lives: `<host>/<repo>/resolve/<rev>/<path>`.
pub fn file_url(target: &Target, configured_host: &str) -> Result<String, String> {
    let path = target
        .path
        .as_deref()
        .ok_or_else(|| "This reference has no file in it yet".to_string())?;
    Ok(format!(
        "{}/{}/resolve/{}/{}",
        host(configured_host),
        target.repo,
        target.revision,
        encode_path(path)
    ))
}

/// Where the file list lives: the Hub's own tree endpoint.
pub fn tree_url(target: &Target, configured_host: &str) -> String {
    format!(
        "{}/api/models/{}/tree/{}",
        host(configured_host),
        target.repo,
        target.revision
    )
}

/// Turn the tree response into what a person needs to choose a file.
/// Directories, READMEs and other non-downloads stay in the list: hiding them
/// would be guessing what the caller wants.
pub fn parse_tree(json: &Value) -> Vec<Entry> {
    let mut out = Vec::new();
    let rows = json.as_array().cloned().unwrap_or_default();
    for row in rows {
        if row.get("type").and_then(Value::as_str).unwrap_or("file") != "file" {
            continue;
        }
        let Some(path) = row.get("path").and_then(Value::as_str) else {
            continue;
        };
        let lfs = row.get("lfs").filter(|value| value.is_object()).cloned();
        let size = lfs
            .as_ref()
            .and_then(|value| value.get("size"))
            .and_then(Value::as_u64)
            .or_else(|| row.get("size").and_then(Value::as_u64))
            .unwrap_or(0);
        // `oid` is a git blob SHA-1 for small files and a SHA-256 for LFS ones;
        // only the second is something we can verify against.
        let sha256 = lfs
            .as_ref()
            .and_then(|value| value.get("oid"))
            .and_then(Value::as_str)
            .map(|oid| oid.trim().to_ascii_lowercase())
            .filter(|oid| oid.len() == 64 && oid.chars().all(|character| character.is_ascii_hexdigit()));
        out.push(Entry {
            path: path.to_string(),
            size,
            sha256,
            lfs: lfs.is_some(),
        });
    }
    // Biggest first: the reason someone opens a model repository is the weights.
    out.sort_by(|left, right| {
        right
            .size
            .cmp(&left.size)
            .then_with(|| left.path.cmp(&right.path))
    });
    out
}

/// Find exactly one file, by path (exact, then case-insensitive).
pub fn pick(entries: &[Entry], path: &str) -> Option<Entry> {
    let wanted = path.trim().trim_start_matches('/');
    entries
        .iter()
        .find(|entry| entry.path == wanted)
        .or_else(|| {
            entries
                .iter()
                .find(|entry| entry.path.eq_ignore_ascii_case(wanted))
        })
        .cloned()
}

fn token_header(token: &str) -> Option<(&'static str, String)> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(("Authorization", format!("Bearer {trimmed}")))
    }
}

/// Read the tree from the Hub (or its mirror). Public repositories need no
/// token; gated ones do, and the answer says so instead of "404".
pub async fn fetch_tree(
    client: &reqwest::Client,
    target: &Target,
    configured_host: &str,
    token: &str,
) -> Result<Vec<Entry>, String> {
    let url = tree_url(target, configured_host);
    let mut request = client.get(&url).header("accept", "application/json");
    if let Some((key, value)) = token_header(token) {
        request = request.header(key, value);
    }
    let response = request
        .send()
        .await
        .map_err(|error| format!("Hugging Face did not answer: {error}"))?;
    match response.status().as_u16() {
        200 => {}
        401 | 403 => {
            return Err(format!(
                "`{}` is gated: add a Hugging Face token in Settings → Automation",
                target.repo
            ))
        }
        404 => {
            return Err(format!(
                "`{}` (revision `{}`) does not exist, or is private",
                target.repo, target.revision
            ))
        }
        other => {
            return Err(format!(
                "Hugging Face answered {other} for `{}`",
                target.repo
            ))
        }
    }
    // reqwest is built without the `json` feature here, so the body is parsed
    // by hand — which also gives a better message when a mirror answers HTML.
    let text = response
        .text()
        .await
        .map_err(|error| format!("Hugging Face sent something unreadable: {error}"))?;
    let json: Value = serde_json::from_str(&text)
        .map_err(|_| format!("`{}` did not answer with a file list", target.repo))?;
    Ok(parse_tree(&json))
}

/// Headers a download of a gated repository needs.
pub fn download_headers(token: &str) -> Option<std::collections::HashMap<String, String>> {
    let (key, value) = token_header(token)?;
    let mut headers = std::collections::HashMap::new();
    headers.insert(key.to_string(), value);
    Some(headers)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_name_a_link_and_a_resolve_url_all_parse() {
        let short = parse("hf:TheBloke/Mistral-7B-Instruct-v0.2-GGUF/mistral-7b.Q4_K_M.gguf").unwrap();
        assert_eq!(short.repo, "TheBloke/Mistral-7B-Instruct-v0.2-GGUF");
        assert_eq!(short.revision, "main");
        assert_eq!(short.path.as_deref(), Some("mistral-7b.Q4_K_M.gguf"));

        let link = parse("https://huggingface.co/openai-community/gpt2/resolve/main/config.json").unwrap();
        assert_eq!(link.repo, "openai-community/gpt2");
        assert_eq!(link.revision, "main");
        assert_eq!(link.path.as_deref(), Some("config.json"));

        let blob = parse("https://huggingface.co/o/r/blob/v2.0/weights/model.safetensors").unwrap();
        assert_eq!(blob.revision, "v2.0");
        assert_eq!(blob.path.as_deref(), Some("weights/model.safetensors"));

        let at = parse("hf:o/r@dev/sub/dir/file.bin").unwrap();
        assert_eq!(at.revision, "dev");
        assert_eq!(at.path.as_deref(), Some("sub/dir/file.bin"));
    }

    #[test]
    fn a_repository_alone_lists_files() {
        let repo = parse("hf:mlx-community/Llama-3.2-1B-4bit").unwrap();
        assert_eq!(repo.repo, "mlx-community/Llama-3.2-1B-4bit");
        assert_eq!(repo.path, None);

        let tree = parse("https://huggingface.co/o/r/tree/main/gguf").unwrap();
        assert_eq!(tree.revision, "main");
        assert_eq!(tree.path, None, "a tree link is a directory");

        let trimmed = parse("  hf:o/r/  ").unwrap();
        assert_eq!(trimmed.path, None);
    }

    #[test]
    fn nonsense_is_refused() {
        assert!(parse("").is_err());
        assert!(parse("hf:").is_err());
        assert!(parse("hf:owner").is_err());
        assert!(parse("hf:owner//file").is_err());
        assert!(parse("hf:/name/file").is_err());
        assert!(parse("hf:o/r@/file").is_err());
        assert!(parse("hf:o r/repo").is_err());
        assert!(parse("hf:o/r?tab=files").is_ok(), "query is dropped");
    }

    #[test]
    fn urls_follow_the_host() {
        let target = parse("hf:o/r/sub dir/model.gguf").unwrap();
        assert_eq!(
            file_url(&target, "").unwrap(),
            "https://huggingface.co/o/r/resolve/main/sub%20dir/model.gguf"
        );
        assert_eq!(
            file_url(&target, "https://hf-mirror.com/").unwrap(),
            "https://hf-mirror.com/o/r/resolve/main/sub%20dir/model.gguf"
        );
        assert_eq!(
            tree_url(&target, "hf.example"),
            "https://hf.example/api/models/o/r/tree/main"
        );
        let repo = parse("hf:o/r").unwrap();
        assert!(file_url(&repo, "").is_err(), "no file chosen yet");
    }

    #[test]
    fn a_tree_becomes_choices() {
        let json = json!([
            { "type": "file", "path": "README.md", "size": 1200 },
            { "type": "directory", "path": "gguf" },
            { "type": "file", "path": "model-q4.gguf", "size": 4_000_000_000u64,
              "lfs": { "oid": "aa".repeat(32), "size": 4_000_000_000u64 } },
            { "type": "file", "path": "config.json", "size": 900,
              "lfs": { "oid": "0123456789abcdef0123456789abcdef0123456", "size": 900 } }
        ]);
        let entries = parse_tree(&json);
        assert_eq!(entries.len(), 3, "directories are not files");
        assert_eq!(entries[0].path, "model-q4.gguf", "biggest first");
        assert!(entries[0].lfs);
        assert_eq!(entries[0].size, 4_000_000_000);
        assert_eq!(entries[0].sha256.as_deref(), Some("aa".repeat(32).as_str()));
        assert_eq!(entries[1].path, "README.md");
        assert_eq!(entries[1].sha256, None);
        // A file the Hub lists under LFS but with a 40-character oid: it is LFS,
        // yet the hash is a git SHA-1 and verifying against it would be wrong.
        assert_eq!(entries[2].path, "config.json");
        assert!(entries[2].lfs);
        assert_eq!(entries[2].sha256, None);
    }

    #[test]
    fn choosing_a_file_is_forgiving_about_case_but_not_about_typos() {
        let entries = vec![
            Entry { path: "Model.Q4.gguf".to_string(), size: 1, sha256: None, lfs: false },
            Entry { path: "gguf/small.gguf".to_string(), size: 2, sha256: None, lfs: false },
        ];
        assert_eq!(pick(&entries, "model.q4.gguf").map(|entry| entry.path).as_deref(), Some("Model.Q4.gguf"));
        assert_eq!(pick(&entries, "/gguf/small.gguf").map(|entry| entry.size), Some(2));
        assert!(pick(&entries, "nope.gguf").is_none());
    }

    #[test]
    fn the_panel_offers_itself_only_for_hub_links() {
        assert!(looks_like("hf:o/r"));
        assert!(looks_like("https://huggingface.co/o/r"));
        assert!(looks_like("https://hf-mirror.com/o/r"));
        assert!(!looks_like("https://example.com/file.iso"));
        assert!(!looks_like("hfbservatory.example/o/r"));
    }

    #[test]
    fn a_gated_repository_needs_a_token() {
        assert!(download_headers("").is_none());
        assert!(download_headers("   ").is_none());
        let headers = download_headers(" hf_abc ").unwrap();
        assert_eq!(headers.get("Authorization").map(String::as_str), Some("Bearer hf_abc"));
    }
}
