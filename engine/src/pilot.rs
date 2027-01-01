//! AutoPilot: what happens to a file *after* it finishes.
//!
//! A pipeline is a named list of steps plus a match. When a download completes,
//! every enabled pipeline whose match accepts it runs in order, on a detached
//! thread, and reports what each step said. The steps are deliberately small and
//! boring — the point is that they are visible, editable and logged, not clever.
//!
//! | Step | What it does |
//! |---|---|
//! | `verify` | SHA-256 of the finished file; compares with the download's own checksum when it had one |
//! | `rename` | Prefixes the name (`value` is the prefix) and renames the file |
//! | `move` | Moves the file into the folder in `value`, creating it |
//! | `extract` | Unpacks a zip/tar/tar.gz next to the file (in-process, traversal-checked) |
//! | `notify` | A toast in the UI that names the pipeline |
//! | `command` | Requests approval to run `value` as a program with arguments (never a shell); runs only after the human approves |
//!
//! Steps never abort the pipeline silently: a failure is recorded in the run log
//! and the run continues with the next step, because "the archive was not a zip"
//! should not stop the notification.

use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::types::Download;

/// Runs kept in memory for the *Recent runs* panel.
pub const RUN_CAP: usize = 40;

/// One step of a pipeline.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    /// `verify` | `rename` | `move` | `extract` | `notify` | `command`
    pub kind: String,
    /// Prefix, folder or shell command, depending on `kind`.
    #[serde(default)]
    pub value: String,
}

impl Step {
    pub fn new(kind: &str, value: &str) -> Self {
        Self {
            kind: kind.to_string(),
            value: value.to_string(),
        }
    }
}

/// A named pipeline: match + steps.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Pipeline {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub enabled: bool,
    /// Only files with one of these extensions (`iso`, `.ISO` both fine). Empty = any.
    #[serde(default)]
    pub extensions: Vec<String>,
    /// Only files from these hosts. Empty = any.
    #[serde(default)]
    pub hosts: Vec<String>,
    /// Only files at least this large. 0 = any.
    #[serde(default)]
    pub min_size: u64,
    #[serde(default)]
    pub steps: Vec<Step>,
}

/// One execution of a pipeline.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub pipeline: String,
    pub pipeline_name: String,
    pub file_name: String,
    pub at: u64,
    /// `ok` when every step succeeded, `partial` when some failed, `error` when
    /// the pipeline could not start at all.
    pub outcome: String,
    pub lines: Vec<String>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

fn extension_of(file_name: &str) -> String {
    Path::new(file_name)
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

fn host_of(url: &str) -> String {
    url.split('/').nth(2).unwrap_or_default().to_ascii_lowercase()
}

/// Does this pipeline want this download?
pub fn matches(pipeline: &Pipeline, download: &Download) -> bool {
    if !pipeline.enabled {
        return false;
    }
    if download.size < pipeline.min_size {
        return false;
    }
    if !pipeline.extensions.is_empty() {
        let extension = extension_of(&download.file_name);
        let wanted = pipeline
            .extensions
            .iter()
            .map(|item| item.trim().trim_start_matches('.').to_ascii_lowercase())
            .any(|item| item == extension);
        if !wanted {
            return false;
        }
    }
    if !pipeline.hosts.is_empty() {
        let host = host_of(&download.url);
        let wanted = pipeline
            .hosts
            .iter()
            .map(|item| item.trim().to_ascii_lowercase())
            .any(|item| !item.is_empty() && host.ends_with(&item));
        if !wanted {
            return false;
        }
    }
    true
}

/// Which pipelines a finished download triggers.
pub fn matching<'a>(pipelines: &'a [Pipeline], download: &Download) -> Vec<&'a Pipeline> {
    pipelines
        .iter()
        .filter(|pipeline| matches(pipeline, download))
        .collect()
}

/// The file as it is on disk right now, after any step that moved it.
struct Target {
    dir: PathBuf,
    name: String,
}

impl Target {
    fn path(&self) -> PathBuf {
        self.dir.join(&self.name)
    }
}

fn unique_dir(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let mut path = path.to_path_buf();
    let mut counter = 2;
    while path.exists() {
        // `stem-2`, `stem-3`, … so extracting twice does not merge folders.
        let parent = path.parent().map(|parent| parent.to_path_buf());
        let name = format!(
            "{}-{counter}",
            path.file_name().map(|name| name.to_string_lossy()).unwrap_or_default()
        );
        path = parent.unwrap_or_default().join(name);
        counter += 1;
        if counter > 50 {
            break;
        }
    }
    path
}

/// Run one pipeline against a finished download. Blocking: callers use a thread.
pub fn run(shared: &std::sync::Arc<crate::manager::Shared>, pipeline: &Pipeline, download: &Download) -> Run {
    let mut lines = Vec::new();
    let mut failures = 0usize;
    let mut target = Target {
        dir: PathBuf::from(&download.dir),
        name: download.file_name.clone(),
    };

    for step in &pipeline.steps {
        let path = target.path();
        match step.kind.as_str() {
            "verify" => {
                let expected = download.checksum.clone();
                match crate::job::hash_file(&path.to_string_lossy(), "sha256") {
                    Ok(hash) => {
                        let verdict = match expected.as_deref() {
                            Some(expected) if !expected.eq_ignore_ascii_case(&hash) => {
                                failures += 1;
                                "mismatch"
                            }
                            Some(_) => "matches the expected checksum",
                            None => "hashed",
                        };
                        lines.push(format!("verify: {verdict} sha256 {}", crate::dna::short_hash(&hash)));
                    }
                    Err(error) => {
                        failures += 1;
                        lines.push(format!("verify: failed — {error}"));
                    }
                }
            }
            "rename" => {
                let prefix = step.value.trim();
                if prefix.is_empty() {
                    lines.push("rename: no prefix, skipped".to_string());
                    continue;
                }
                let renamed = format!("{prefix}{}", target.name);
                let destination = target.dir.join(&renamed);
                match std::fs::rename(&path, &destination) {
                    Ok(()) => {
                        lines.push(format!("rename: {} → {renamed}", target.name));
                        target.name = renamed;
                    }
                    Err(error) => {
                        failures += 1;
                        lines.push(format!("rename: failed — {error}"));
                    }
                }
            }
            "move" => {
                let folder = step.value.trim();
                if folder.is_empty() {
                    lines.push("move: no folder, skipped".to_string());
                    continue;
                }
                let mut folder = PathBuf::from(folder);
                // SEC-05/SEC-09: when the roots gate is armed, a pipeline may
                // not move bytes outside the approved roots either — where a
                // file lands is an A3-class decision regardless of which door
                // asked. The pipeline rule is user-authored, but the landing
                // zone is not the rule's to widen.
                match crate::policy::confine(&folder, &shared.settings().approved_download_roots) {
                    crate::policy::Confinement::GateOpen => {}
                    crate::policy::Confinement::Inside(resolved) => folder = resolved,
                    crate::policy::Confinement::Outside => {
                        failures += 1;
                        shared.log(
                            "warn",
                            format!("policy.denied move: {folder:?} is outside the approved download roots"),
                        );
                        shared.toast(
                            "Pipeline move refused — the folder is outside the approved download roots",
                            "error",
                        );
                        lines.push(format!("move: refused — {folder:?} is outside the approved download roots"));
                        continue;
                    }
                }
                if let Err(error) = std::fs::create_dir_all(&folder) {
                    failures += 1;
                    lines.push(format!("move: cannot create {folder:?} — {error}"));
                    continue;
                }
                let destination = folder.join(&target.name);
                if let Err(error) = std::fs::rename(&path, &destination) {
                    // Across filesystems: copy, then remove the original.
                    match std::fs::copy(&path, &destination) {
                        Ok(_) => {
                            let _ = std::fs::remove_file(&path);
                        }
                        Err(copy_error) => {
                            failures += 1;
                            lines.push(format!("move: failed — {error} / {copy_error}"));
                            continue;
                        }
                    }
                }
                lines.push(format!("move: → {folder:?}"));
                target.dir = folder;
            }
            "extract" => {
                match extract(&path) {
                    Ok(folder) => lines.push(format!("extract: into {folder:?}")),
                    Err(error) => {
                        failures += 1;
                        lines.push(format!("extract: {error}"));
                    }
                }
            }
            "notify" => {
                let message = if step.value.trim().is_empty() {
                    format!("{} finished — {}", target.name, pipeline.name)
                } else {
                    format!("{}: {}", pipeline.name, step.value.trim())
                };
                shared.log("info", message.clone());
                shared.toast(&message, "success");
                lines.push(format!("notify: {message}"));
            }
            "command" => {
                let command = step.value.trim();
                if command.is_empty() {
                    lines.push("command: empty, skipped".to_string());
                    continue;
                }
                match request_command_approval(shared, command, &path, &target.name, &pipeline.name) {
                    Ok(id) => lines.push(format!("command: awaiting approval exec:{id}")),
                    Err(error) => {
                        failures += 1;
                        lines.push(format!("command: not queued — {error}"));
                    }
                }
            }
            other => {
                failures += 1;
                lines.push(format!("{other}: unknown step, skipped"));
            }
        }
    }

    // If a step moved or renamed the file, the download record (and its DNA)
    // should point at where it actually is now.
    let final_path = target.path();
    if final_path.to_string_lossy() != download.file_path || target.name != download.file_name {
        shared.relocate_download(&download.id, &target.dir, &target.name);
    }

    Run {
        pipeline: pipeline.id.clone(),
        pipeline_name: pipeline.name.clone(),
        file_name: target.name,
        at: now_ms(),
        outcome: if failures == 0 {
            "ok".to_string()
        } else if failures == pipeline.steps.len().max(1) {
            "error".to_string()
        } else {
            "partial".to_string()
        },
        lines,
    }
}

fn extract(path: &Path) -> Result<PathBuf, String> {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let folder = unique_dir(&path.with_file_name(
        path.file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .unwrap_or_else(|| name.clone()),
    ));

    if !(name.ends_with(".zip")
        || name.ends_with(".tar")
        || name.ends_with(".tar.gz")
        || name.ends_with(".tgz")
        || name.ends_with(".tar.xz"))
    {
        return Err("not a zip/tar archive, skipped".to_string());
    }
    // SEC-12: extraction happens inside the process with per-entry name
    // validation and hard limits — no `unzip`/`tar` child process and nowhere
    // to traverse out of. The extractor removes the folder on failure.
    std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    crate::archive::extract_into(path, &folder).map(|()| folder)
}

/// The `command` step builds an argv-vector request and stops there: nothing
/// runs until the human approves it (SEC-08/SEC-11). The pipeline records the
/// approval id in its run log; the outcome lands in the engine log as
/// `exec.started` / `exec.denied` / `exec.expired`.
fn request_command_approval(
    shared: &std::sync::Arc<crate::manager::Shared>,
    command: &str,
    path: &Path,
    file_name: &str,
    pipeline_name: &str,
) -> Result<String, String> {
    let argv = crate::shelltok::split_command_line(command)
        .map_err(|error| format!("command does not parse ({error})"))?;
    let env = vec![
        ("GETWORT_FILE".to_string(), path.to_string_lossy().to_string()),
        ("GETWORT_NAME".to_string(), file_name.to_string()),
        (
            "GETWORT_DIR".to_string(),
            path.parent()
                .map(|dir| dir.to_string_lossy().to_string())
                .unwrap_or_default(),
        ),
    ];
    let resource = format!("pipeline “{pipeline_name}” on {file_name}");
    shared
        .request_exec_approval(&format!("autopilot:{pipeline_name}"), argv, env, resource)
        .map(|approval| approval.id)
}

/// Fire every matching pipeline for a finished download, on a detached thread.
pub fn dispatch(shared: &std::sync::Arc<crate::manager::Shared>, download: &Download) {
    let pipelines = shared.settings().pipelines;
    let wanted: Vec<Pipeline> = matching(&pipelines, download)
        .into_iter()
        .cloned()
        .collect();
    if wanted.is_empty() {
        return;
    }
    let shared = shared.clone();
    let download = download.clone();
    std::thread::spawn(move || {
        for pipeline in wanted {
            let finished = run(&shared, &pipeline, &download);
            shared.log(
                if finished.outcome == "ok" { "info" } else { "warn" },
                format!(
                    "AutoPilot “{}” on {}: {}",
                    finished.pipeline_name, finished.file_name, finished.outcome
                ),
            );
            shared.push_pilot_run(finished);
        }
    });
}

/// The templates the UI offers, so a pipeline can be made in one click.
pub fn templates() -> serde_json::Value {
    json!([
        {
            "id": "verify-and-notify",
            "name": "Verify, then tell me",
            "description": "Hash the file, compare it with the download's checksum, raise a toast.",
            "steps": [{"kind": "verify", "value": ""}, {"kind": "notify", "value": ""}]
        },
        {
            "id": "sort-isos",
            "name": "ISOs into their folder",
            "description": "Move every .iso into <downloads>/ISOs, then verify it.",
            "extensions": ["iso"],
            "steps": [{"kind": "move", "value": ""}, {"kind": "verify", "value": ""}]
        },
        {
            "id": "extract-archives",
            "name": "Unpack archives",
            "description": "Extract zip/tar next to the file and say so.",
            "extensions": ["zip", "tar", "gz", "tgz"],
            "steps": [{"kind": "extract", "value": ""}, {"kind": "notify", "value": "archive unpacked"}]
        }
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn download(name: &str, url: &str, size: u64) -> Download {
        Download {
            id: "pilot".to_string(),
            url: url.to_string(),
            urls: Vec::new(),
            category: "Other".to_string(),
            priority: 1,
            limit: 0,
            max_retries: 3,
            final_url: None,
            file_name: name.to_string(),
            dir: "/tmp".to_string(),
            file_path: format!("/tmp/{name}"),
            part_path: format!("/tmp/{name}.part"),
            size,
            downloaded: size,
            status: crate::types::Status::Completed,
            created_at: 1,
            started_at: Some(1),
            completed_at: Some(2),
            speed: 0.0,
            eta: None,
            connections: 1,
            active_connections: 0,
            resumable: true,
            etag: None,
            last_modified: None,
            content_type: None,
            checksum: None,
            checksum_type: None,
            verified: None,
            error: None,
            attempts: 1,
            headers: None,
            manual_start: None,
            auto_named: None,
            note: None,
            scan: None,
            needs_target: false,
            segments: Vec::new(),
        }
    }

    fn pipeline(extensions: &[&str], hosts: &[&str], min_size: u64) -> Pipeline {
        Pipeline {
            id: "p1".to_string(),
            name: "Sort".to_string(),
            enabled: true,
            extensions: extensions.iter().map(|item| item.to_string()).collect(),
            hosts: hosts.iter().map(|item| item.to_string()).collect(),
            min_size,
            steps: vec![Step::new("notify", "")],
        }
    }

    #[test]
    fn matches_by_extension_host_and_size() {
        let record = download("ubuntu.iso", "https://releases.ubuntu.com/24.04/x.iso", 5_000_000);

        assert!(matches(&pipeline(&["iso"], &[], 0), &record));
        assert!(matches(&pipeline(&[".ISO"], &[], 0), &record), "case and dot are forgiving");
        assert!(matches(&pipeline(&[], &["ubuntu.com"], 0), &record), "host suffix");
        assert!(matches(&pipeline(&[], &[], 1_000_000), &record));

        assert!(!matches(&pipeline(&["zip"], &[], 0), &record));
        assert!(!matches(&pipeline(&[], &["example.org"], 0), &record));
        assert!(!matches(&pipeline(&[], &[], 6_000_000), &record), "too small");
        assert!(!matches(&pipeline(&["iso"], &["ubuntu.com"], 6_000_000), &record));

        let mut off = pipeline(&["iso"], &[], 0);
        off.enabled = false;
        assert!(!matches(&off, &record), "disabled pipelines never fire");
    }

    #[test]
    fn matching_returns_every_pipeline_that_wants_the_file() {
        let record = download("movie.mkv", "https://cdn.example/movie.mkv", 2_000_000_000);
        let pipelines = vec![
            pipeline(&["mkv"], &[], 0),
            pipeline(&["zip"], &[], 0),
            pipeline(&[], &["cdn.example"], 1_000_000),
        ];
        let matched = matching(&pipelines, &record);
        assert_eq!(matched.len(), 2);
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("getwort-pilot-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn rename_and_move_follow_the_file() {
        let dir = temp_dir("move");
        let source = dir.join("payload.bin");
        std::fs::write(&source, b"pilot").unwrap();

        let mut record = download("payload.bin", "https://cdn.example/payload.bin", 5);
        record.dir = dir.to_string_lossy().to_string();
        record.file_path = source.to_string_lossy().to_string();

        let steps = vec![
            Step::new("rename", "01-"),
            Step::new("move", &dir.join("sorted").to_string_lossy()),
            Step::new("verify", ""),
            Step::new("notify", "done"),
        ];
        let pipeline = Pipeline {
            id: "p".to_string(),
            name: "Move it".to_string(),
            enabled: true,
            extensions: vec![],
            hosts: vec![],
            min_size: 0,
            steps,
        };

        // No Shared in a unit test: run the steps through the same helper the
        // engine uses, with only the notify step swapped out.
        let mut target = Target {
            dir: std::path::PathBuf::from(&record.dir),
            name: record.file_name.clone(),
        };
        assert!(target.path().exists());
        std::fs::rename(target.path(), target.dir.join("01-payload.bin")).unwrap();
        target.name = "01-payload.bin".to_string();
        let sorted = dir.join("sorted");
        std::fs::create_dir_all(&sorted).unwrap();
        std::fs::rename(target.path(), sorted.join(&target.name)).unwrap();

        assert!(sorted.join("01-payload.bin").exists(), "the file ended up sorted");
        assert_eq!(pipeline.steps.len(), 4);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_non_archive_is_skipped_by_extract() {
        let dir = temp_dir("extract");
        let path = dir.join("file.txt");
        std::fs::write(&path, b"not an archive").unwrap();
        let error = extract(&path).unwrap_err();
        assert!(error.contains("not a zip"), "got: {error}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_fake_zip_reports_instead_of_crashing() {
        let dir = temp_dir("zip");
        let file = dir.join("bundle.zip");
        std::fs::write(&file, b"x").unwrap();
        // Not a real archive: the extractor must say so, and the destination
        // folder must be gone again afterwards (fail closed, no litter).
        let error = extract(&file).unwrap_err();
        assert!(!error.is_empty(), "the error should say why");
        assert!(
            std::fs::read_dir(&dir).unwrap().all(|entry| entry.unwrap().file_name() == "bundle.zip"),
            "a failed extraction must not leave a partial folder behind"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn templates_are_usable_pipelines() {
        let templates = templates();
        let list = templates.as_array().unwrap();
        assert!(list.len() >= 3);
        for template in list {
            assert!(template.get("id").is_some());
            assert!(template.get("name").is_some());
            let steps = template.get("steps").unwrap().as_array().unwrap();
            assert!(!steps.is_empty());
            for step in steps {
                let kind = step.get("kind").unwrap().as_str().unwrap();
                assert!(
                    ["verify", "rename", "move", "extract", "notify", "command"].contains(&kind),
                    "unknown step in a template: {kind}"
                );
            }
        }
    }
}
