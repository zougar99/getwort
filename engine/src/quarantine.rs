//! Quarantine — Issue #56 / R-10, the honest successor to the parked WIP.
//!
//! The rules, in order of importance:
//!
//! 1. **Nothing moves without an explicit user decision.** An `Infected` scan
//!    verdict marks the download row and stops there (Prism §M9: "marks, never
//!    deletes"). Quarantining is something the user asks for, per file, and so
//!    is restoring or deleting. No background task, no threshold, no heuristic
//!    moves or removes a user's file.
//! 2. **Quarantine never destroys.** The file bytes are moved into a store the
//!    engine owns, with a manifest that lets the user prove what the bytes were.
//!    Deletion is a separate, explicit decision.
//! 3. **Metadata and bytes move together, bytes first.** The `<id>` file is in
//!    place before `<id>.json` is written, so a crash can leave an *orphan*
//!    (listed, inspectable) but never a silently lost file.
//! 4. **No path a caller supplies is trusted.** Ids are validated
//!    (`^[0-9a-f]{32}$`, or `orphan-` + a restrictive filename charset), every
//!    path is built from the store root only, restore never overwrites (create-new),
//!    and a corrupt or incomplete entry is *reported*, never hidden, and never
//!    restored.
//!
//! Layout: `<data_dir>/quarantine/<id>` (file bytes) and `<id>.json` (manifest).
//! The store is the source of truth — nothing lives in memory, so a restart
//! loses nothing and a half-finished operation is detected on the next read.
//!
//! What is NOT here, on purpose: antivirus verdicts never quarantine
//! (see `antivirus.rs`); there is no automatic deletion of anything; the desktop
//! UI is the only caller that turns a click into a decision.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const META_VERSION: u32 = 1;
/// Hard cap on entries; beyond it, quarantining is refused (loudly). A
/// quarantine that grows without bound is a bug, not a feature.
const MAX_ENTRIES: usize = 1000;
const BUFFER: usize = 64 * 1024;

/// The quarantine store directory under a data root.
pub(crate) fn dir_in(root: &Path) -> PathBuf {
    root.join("quarantine")
}

/// One quarantined file's manifest (`<id>.json`).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuarantineEntry {
    pub version: u32,
    pub id: String,
    /// Where the bytes came from, canonicalized at quarantine time.
    pub original_path: String,
    pub original_name: String,
    pub size: u64,
    pub sha256: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub quarantined_at: u64,
}

/// What the UI renders for one entry. Corruption is a first-class state.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuarantineStatus {
    #[serde(flatten)]
    pub entry: QuarantineEntry,
    /// True only when the file exists and its size matches the manifest.
    /// sha256 is re-verified explicitly (restore always does it).
    pub size_ok: bool,
    /// True for entries the store synthesized for files without a manifest.
    pub orphan: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn sha256_buf(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let text: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    text[..16].to_string()
}

fn sha256_path(path: &Path) -> std::io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; BUFFER];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, bytes)?;
    // Same-dir rename is atomic on every platform the engine targets.
    fs::rename(&temp, path)
}

/// A safe single path component, for store file names synthesized from what is
/// already on disk. No separators, no leading dot, no `..`, no surprises.
fn safe_component(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('.')
        && !name.contains("..")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// Ids are never caller-supplied paths. Anything that fails this is refused
/// before a filesystem call happens.
///
/// Three shapes exist, all single path components, all built by the store:
/// `<32 lowercase hex>`    — a real entry; restore-capable
/// `orphan-<name>`        — a file with no manifest; honest name, never restores
/// `orphanmeta-<name>`    — a manifest with no usable id; honest name, never restores
fn valid_id(id: &str) -> bool {
    let regular = id.len() == 32 && id.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
    let orphan = id
        .strip_prefix("orphan-")
        .is_some_and(safe_component);
    let orphan_meta = id
        .strip_prefix("orphanmeta-")
        .is_some_and(safe_component);
    regular || orphan || orphan_meta
}

fn is_regular_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn metadata_path(root: &Path, id: &str) -> PathBuf {
    dir_in(root).join(format!("{id}.json"))
}

fn file_path(root: &Path, id: &str) -> PathBuf {
    dir_in(root).join(id)
}

/// Create the store with owner-only permissions.
fn ensure_dir(root: &Path) -> std::io::Result<PathBuf> {
    let dir = dir_in(root);
    fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(dir)
}

/// The result of hashing a stored file, for verify/restore decisions.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Integrity {
    pub size_ok: bool,
    pub sha256_ok: bool,
    pub actual_size: u64,
    pub actual_sha256: String,
}

/// Hash the stored bytes against the manifest. The only way to *prove* a
/// quarantined file is what the manifest claims.
pub(crate) fn verify_in(root: &Path, id: &str) -> Result<Integrity, String> {
    if !is_regular_id(id) {
        return Err("that id is not a quarantine entry".to_string());
    }
    let meta = read_manifest(root, id)?;
    let file = file_path(root, id);
    let metadata = fs::metadata(&file).map_err(|_| "the quarantined file is missing".to_string())?;
    let actual_size = metadata.len();
    let actual_sha256 = sha256_path(&file).map_err(|error| format!("the file could not be read: {error}"))?;
    Ok(Integrity {
        size_ok: actual_size == meta.size,
        sha256_ok: actual_sha256 == meta.sha256,
        actual_size,
        actual_sha256,
    })
}

fn read_manifest(root: &Path, id: &str) -> Result<QuarantineEntry, String> {
    let path = metadata_path(root, id);
    let text = fs::read_to_string(&path).map_err(|_| "no such quarantine entry".to_string())?;
    let mut entry: QuarantineEntry =
        serde_json::from_str(&text).map_err(|_| "the quarantine manifest is unreadable".to_string())?;
    if entry.version != META_VERSION {
        return Err(format!("unsupported manifest version {}", entry.version));
    }
    // The manifest must agree with the filename it rides on.
    entry.id = id.to_string();
    Ok(entry)
}

/// Move one finished file into the store. Explicit decision only (see module docs).
///
/// Steps, in order: read + hash the source, move it into the store, write the
/// manifest. A failure anywhere leaves either the source untouched or a
/// listed orphan — never a lost file.
pub(crate) fn quarantine_in(
    root: &Path,
    source: &Path,
    reason: &str,
    detail: Option<String>,
    source_id: Option<String>,
) -> Result<QuarantineEntry, String> {
    if reason.trim().is_empty() {
        return Err("a reason is required".to_string());
    }
    let canonical = source
        .canonicalize()
        .map_err(|_| "the file does not exist".to_string())?;
    let metadata = fs::metadata(&canonical).map_err(|_| "the file does not exist".to_string())?;
    if !metadata.is_file() {
        return Err("only regular files can be quarantined".to_string());
    }
    let name = canonical
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    let size = metadata.len();
    let sha256 = sha256_path(&canonical).map_err(|error| format!("the file could not be read: {error}"))?;

    let dir = ensure_dir(root).map_err(|error| format!("quarantine store unavailable: {error}"))?;
    let existing = count_in(root);
    if existing >= MAX_ENTRIES {
        return Err(format!("the quarantine store is full ({MAX_ENTRIES} entries)"));
    }

    let id = uuid::Uuid::new_v4().simple().to_string();
    let target = dir.join(&id);
    // Bytes move before the manifest exists — an orphan beats a missing file.
    move_file(&canonical, &target)?;
    let entry = QuarantineEntry {
        version: META_VERSION,
        id: id.clone(),
        original_path: canonical.to_string_lossy().to_string(),
        original_name: name,
        size,
        sha256,
        reason: reason.to_string(),
        source_id,
        detail,
        quarantined_at: now_ms(),
    };
    let json = serde_json::to_vec_pretty(&entry).map_err(|error| error.to_string())?;
    atomic_write(&dir.join(format!("{id}.json")), &json).map_err(|error| {
        format!("the file was moved into quarantine but its manifest could not be written: {error}")
    })?;
    Ok(entry)
}

/// Move across filesystems when rename cannot (EXDEV). Copy, verify, then remove.
fn move_file(from: &Path, to: &Path) -> Result<(), String> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let bytes = fs::read(from).map_err(|error| format!("the file could not be read: {error}"))?;
    fs::write(to, bytes).map_err(|error| format!("the file could not be moved into quarantine: {error}"))?;
    let expected = fs::metadata(from).ok().map(|m| m.len());
    if expected != fs::metadata(to).ok().map(|m| m.len()) {
        let _ = fs::remove_file(to);
        return Err("the copy did not match the source — refusing to quarantine".to_string());
    }
    fs::remove_file(from).map_err(|error| format!("the file was copied but the source could not be removed: {error}"))
}

/// Every entry the store currently holds, corrupt ones included.
pub(crate) fn list_in(root: &Path) -> Vec<QuarantineStatus> {
    let mut out = Vec::new();
    let dir = ensure_dir(root).ok();
    let Some(dir) = dir else { return out };
    let Ok(read_dir) = fs::read_dir(&dir) else { return out };

    let mut files: Vec<(String, PathBuf)> = Vec::new();
    let mut manifests: Vec<String> = Vec::new();
    for entry in read_dir.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        // The store is engine-owned; every file in it is either a real entry's
        // bytes, a real entry's manifest, or something a human put there by hand.
        // All three are listed — hidden corruption helps nobody.
        if let Some(base) = name.strip_suffix(".json") {
            if is_regular_id(base) {
                manifests.push(base.to_string());
            } else if safe_component(base) {
                out.push(QuarantineStatus {
                    entry: QuarantineEntry {
                        version: META_VERSION,
                        id: format!("orphanmeta-{base}"),
                        original_path: String::new(),
                        original_name: format!("{base}.json"),
                        size: fs::metadata(entry.path()).map(|m| m.len()).unwrap_or(0),
                        sha256: String::new(),
                        reason: "unknown".to_string(),
                        source_id: None,
                        detail: None,
                        quarantined_at: 0,
                    },
                    size_ok: false,
                    orphan: true,
                    problem: Some("manifest with a non-entry id — not written by GetWort, or the id was renamed".to_string()),
                });
            } else {
                out.push(QuarantineStatus {
                    entry: QuarantineEntry {
                        version: META_VERSION,
                        id: format!("unrecognized-{}", sha256_buf(name.as_bytes())),
                        original_path: String::new(),
                        original_name: name.clone(),
                        size: fs::metadata(entry.path()).map(|m| m.len()).unwrap_or(0),
                        sha256: String::new(),
                        reason: "unknown".to_string(),
                        source_id: None,
                        detail: None,
                        quarantined_at: 0,
                    },
                    size_ok: false,
                    orphan: true,
                    problem: Some("unrecognized entry — inspect the quarantine folder by hand".to_string()),
                });
            }
        } else {
            files.push((name, entry.path()));
        }
    }

    for (id, file) in &files {
        if !is_regular_id(id) && !safe_component(id) {
            out.push(QuarantineStatus {
                entry: QuarantineEntry {
                    version: META_VERSION,
                    id: format!("unrecognized-{}", sha256_buf(id.as_bytes())),
                    original_path: String::new(),
                    original_name: id.clone(),
                    size: fs::metadata(file).map(|m| m.len()).unwrap_or(0),
                    sha256: String::new(),
                    reason: "unknown".to_string(),
                    source_id: None,
                    detail: None,
                    quarantined_at: 0,
                },
                size_ok: false,
                orphan: true,
                problem: Some("unrecognized entry — inspect the quarantine folder by hand".to_string()),
            });
            continue;
        }
        let path = metadata_path(root, id);
        match fs::read_to_string(&path).ok().and_then(|text| serde_json::from_str::<QuarantineEntry>(&text).ok()) {
            Some(mut entry) => {
                if entry.version != META_VERSION {
                    out.push(QuarantineStatus {
                        size_ok: false,
                        orphan: false,
                        problem: Some(format!("unsupported manifest version {}", entry.version)),
                        entry,
                    });
                    continue;
                }
                entry.id = id.clone();
                let size_ok = fs::metadata(file).map(|m| m.len()).ok() == Some(entry.size);
                out.push(QuarantineStatus {
                    entry,
                    size_ok,
                    orphan: false,
                    problem: (!size_ok).then(|| "the stored file does not match its manifest size".to_string()),
                });
            }
            None => {
                let orphan_id = format!("orphan-{id}");
                let size = fs::metadata(file).map(|m| m.len()).unwrap_or(0);
                out.push(QuarantineStatus {
                    entry: QuarantineEntry {
                        version: META_VERSION,
                        id: orphan_id,
                        original_path: String::new(),
                        original_name: id.clone(),
                        size,
                        sha256: String::new(),
                        reason: "unknown".to_string(),
                        source_id: None,
                        detail: None,
                        quarantined_at: 0,
                    },
                    size_ok: false,
                    orphan: true,
                    problem: Some("no manifest — GetWort did not quarantine this, or it was written by hand".to_string()),
                });
            }
        }
    }

    for id in manifests {
        if !files.iter().any(|(file_id, _)| file_id == &id) {
            let manifest = read_manifest(root, &id);
            match manifest {
                Ok(entry) => out.push(QuarantineStatus {
                    entry,
                    size_ok: false,
                    orphan: false,
                    problem: Some("the quarantined file is missing".to_string()),
                }),
                Err(error) => out.push(QuarantineStatus {
                    entry: QuarantineEntry {
                        version: META_VERSION,
                        id: id.clone(),
                        original_path: String::new(),
                        original_name: "(unknown)".to_string(),
                        size: 0,
                        sha256: String::new(),
                        reason: "unknown".to_string(),
                        source_id: None,
                        detail: None,
                        quarantined_at: 0,
                    },
                    size_ok: false,
                    orphan: false,
                    problem: Some(format!("manifest unreadable: {error}")),
                }),
            }
        }
    }

    out.sort_by(|left, right| right.entry.quarantined_at.cmp(&left.entry.quarantined_at));
    out
}

fn count_in(root: &Path) -> usize {
    dir_in(root)
        .read_dir()
        .map(|entries| entries.flatten().filter(|entry| !entry.file_name().to_string_lossy().ends_with(".json")).count())
        .unwrap_or(0)
}

/// Restore one entry to its original path (or an explicit destination).
///
/// Integrity is re-proven first; a mismatch refuses the restore. The copy is
/// created with O_EXCL — an existing destination is never overwritten — and the
/// store entry disappears only after the copy is verified.
pub(crate) fn restore_in(root: &Path, id: &str, dest: Option<&Path>) -> Result<PathBuf, String> {
    if !is_regular_id(id) {
        return Err("that entry cannot be restored (no manifest)".to_string());
    }
    let manifest = read_manifest(root, id)?;
    let integrity = verify_in(root, id)?;
    if !integrity.size_ok || !integrity.sha256_ok {
        return Err(format!(
            "the quarantined file does not match its manifest (size_ok={} sha256_ok={}) — refusing to restore",
            integrity.size_ok, integrity.sha256_ok
        ));
    }

    let destination = match dest {
        Some(path) => {
            if !path.is_absolute() {
                return Err("the destination must be an absolute path".to_string());
            }
            if path.to_string_lossy().as_bytes().contains(&0) {
                return Err("the destination contains a NUL byte".to_string());
            }
            path.to_path_buf()
        }
        None => {
            let original = PathBuf::from(&manifest.original_path);
            if !original.is_absolute() {
                return Err("the manifest's original path is not absolute — pass an explicit destination".to_string());
            }
            match original.parent() {
                Some(parent) if parent.is_dir() => original,
                _ => return Err("the original directory no longer exists — pass an explicit destination".to_string()),
            }
        }
    };

    let stored = file_path(root, id);
    let mut created = false;
    let result = (|| -> Result<PathBuf, String> {
        copy_exclusive(&stored, &destination)?;
        created = true;
        let copied = sha256_path(&destination).map_err(|error| format!("the restored copy could not be read back: {error}"))?;
        if copied != integrity.actual_sha256 {
            return Err("the restored copy does not match the quarantined bytes — the store entry was kept".to_string());
        }
        fs::remove_file(&stored).map_err(|error| format!("the restored copy is in place, but the store file could not be removed: {error}"))?;
        fs::remove_file(metadata_path(root, id)).ok();
        Ok(destination.clone())
    })();
    if result.is_err() && created {
        // Best-effort rollback: only the file this call created, never anything else.
        let _ = fs::remove_file(&destination);
    }
    result
}

/// Copy with create-new semantics: an existing destination is never overwritten.
fn copy_exclusive(from: &Path, to: &Path) -> Result<(), String> {
    if to.exists() {
        return Err("a file already exists at the destination — refusing to overwrite".to_string());
    }
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("the destination directory could not be created: {error}"))?;
    }
    let mut source = fs::File::open(from).map_err(|error| format!("the quarantined file could not be read: {error}"))?;
    let mut target = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)
        .map_err(|error| format!("a file already exists at the destination — refusing to overwrite ({error})"))?;
    std::io::copy(&mut source, &mut target).map_err(|error| format!("the restore could not be written: {error}"))?;
    target.sync_all().ok();
    Ok(())
}

/// Delete one entry permanently. Explicit decision only (see module docs).
///
/// Deleting a corrupt entry is allowed — the user is deciding to be rid of it —
/// but the metadata is removed only after the bytes are gone, so a failure can
/// never orphan the decision.
pub(crate) fn delete_in(root: &Path, id: &str) -> Result<(), String> {
    if !valid_id(id) {
        return Err("that id is not a quarantine entry".to_string());
    }
    if let Some(orphan_name) = id.strip_prefix("orphan-") {
        let path = dir_in(root).join(orphan_name);
        return fs::remove_file(&path).map_err(|error| format!("the file could not be deleted: {error}"));
    }
    if let Some(meta_name) = id.strip_prefix("orphanmeta-") {
        let path = dir_in(root).join(format!("{meta_name}.json"));
        return fs::remove_file(&path).map_err(|error| format!("the manifest could not be deleted: {error}"));
    }
    let file = file_path(root, id);
    match fs::remove_file(&file) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            // Nothing to remove but the manifest — the decision is still recorded.
        }
        Err(error) => return Err(format!("the file could not be deleted: {error}")),
    }
    fs::remove_file(metadata_path(root, id)).map_err(|error| format!("the file is gone but the manifest could not be removed: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "getwort-quarantine-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn quarantine_sample(root: &Path, name: &str, bytes: &[u8]) -> QuarantineEntry {
        let source = root.join(name);
        fs::write(&source, bytes).unwrap();
        quarantine_in(root, &source, "antivirus", Some("test".to_string()), Some("dl-1".to_string())).unwrap()
    }

    #[test]
    fn quarantine_then_list_verify_restore_roundtrip() {
        let root = scratch("roundtrip");
        let entry = quarantine_sample(&root, "evil.exe", b"MZ-fake-but-real-bytes");
        assert!(!root.join("evil.exe").exists(), "source must be gone");

        let listed = list_in(&root);
        assert_eq!(listed.len(), 1);
        assert!(listed[0].size_ok);
        assert!(listed[0].problem.is_none());
        assert_eq!(listed[0].entry.original_name, "evil.exe");
        assert_eq!(listed[0].entry.source_id.as_deref(), Some("dl-1"));

        let integrity = verify_in(&root, &entry.id).unwrap();
        assert!(integrity.size_ok && integrity.sha256_ok);

        let restored = restore_in(&root, &entry.id, None).unwrap();
        assert_eq!(fs::read(&restored).unwrap(), b"MZ-fake-but-real-bytes");
        assert!(list_in(&root).is_empty(), "the store entry is gone after restore");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_never_overwrites_an_existing_destination() {
        let root = scratch("noclobber");
        let entry = quarantine_sample(&root, "evil.exe", b"payload");
        let dest = root.join("occupant.txt");
        fs::write(&dest, b"do-not-touch").unwrap();
        let error = restore_in(&root, &entry.id, Some(&dest.canonicalize().unwrap_or(dest.clone()))).unwrap_err();
        assert!(error.contains("refusing to overwrite"), "{error}");
        assert_eq!(fs::read(&dest).unwrap(), b"do-not-touch");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_corrupt_store_entry_is_reported_and_never_restored() {
        let root = scratch("corrupt");
        let entry = quarantine_sample(&root, "evil.exe", b"payload");
        fs::write(file_path(&root, &entry.id), b"tampered").unwrap();

        let listed = list_in(&root);
        assert_eq!(listed.len(), 1);
        assert!(!listed[0].size_ok);
        assert!(listed[0].problem.as_deref().unwrap_or("").contains("does not match"));

        let error = restore_in(&root, &entry.id, None).unwrap_err();
        assert!(error.contains("refusing to restore"), "{error}");

        // Delete still works — the user is deciding to be rid of it.
        delete_in(&root, &entry.id).unwrap();
        assert!(list_in(&root).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_orphan_file_is_listed_never_restored_and_can_be_forgotten() {
        let root = scratch("orphan");
        ensure_dir(&root).unwrap();
        fs::write(dir_in(&root).join("mystery"), b"bytes").unwrap();

        let listed = list_in(&root);
        assert_eq!(listed.len(), 1);
        assert!(listed[0].orphan);
        assert!(listed[0].problem.as_deref().unwrap_or("").contains("no manifest"));

        let error = restore_in(&root, "orphan-mystery", None).unwrap_err();
        assert!(error.contains("no manifest"), "{error}");

        delete_in(&root, "orphan-mystery").unwrap();
        assert!(list_in(&root).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_file_still_lists_and_can_be_forgotten() {
        let root = scratch("missing");
        let entry = quarantine_sample(&root, "evil.exe", b"payload");
        fs::remove_file(file_path(&root, &entry.id)).unwrap();

        let listed = list_in(&root);
        assert_eq!(listed.len(), 1);
        assert!(listed[0].problem.as_deref().unwrap_or("").contains("missing"));
        delete_in(&root, &entry.id).unwrap();
        assert!(list_in(&root).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn traversal_in_the_id_is_refused() {
        let root = scratch("traversal");
        assert!(restore_in(&root, "../state", None).is_err());
        assert!(delete_in(&root, "..\\state").is_err());
        assert!(verify_in(&root, "../state").is_err());
        assert!(delete_in(&root, &"g".repeat(32)).is_err(), "non-hex id refused");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn original_path_is_restored_only_into_an_existing_directory() {
        let root = scratch("original");
        let entry = quarantine_sample(&root, "evil.exe", b"payload");
        // Original directory is <root> (exists) — restore lands under root with the original name.
        let restored = restore_in(&root, &entry.id, None).unwrap();
        assert!(restored.ends_with("evil.exe"));
        let _ = fs::remove_dir_all(&root);
    }
}
