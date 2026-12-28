//! SEC-12 — safe, in-process archive extraction (zip / tar / tar.gz).
//!
//! The AutoPilot `extract` step used to shell out to `unzip`/`tar` and hope
//! the system binaries refused traversal. They do — mostly — but "mostly" is
//! not a security boundary: `tar` creates hardlinks, `unzip` has honored
//! symlink entries, and both silently write outside the destination when a
//! member says `../..`. This module extracts inside the process, validates
//! every member name before a byte reaches disk, and refuses anything it
//! cannot fully bound:
//!
//! * names are normalized (both `/` and `\` are separators); absolute paths,
//!   `..` components, empty components other than separators, Windows drive
//!   prefixes (`C:`), and NULs are rejected;
//! * symlink and hardlink members are rejected outright — an archive never
//!   gets to make one inside the destination;
//! * duplicate entries (case-insensitively) are rejected;
//! * limits bound the blast radius: entry count, per-entry bytes, total
//!   uncompressed bytes — see [`ExtractLimits`]; a "zip bomb" is a
//!   `decompressed > cap` error, not a full disk;
//! * the destination must exist and be empty, and files are created with
//!   `create_new` — an archive never overwrites an existing file, even one
//!   planted inside the destination after the check (atomic refuse at the OS);
//! * reserved Windows device names and names with trailing dots/spaces are
//!   rejected before they reach the filesystem;
//! * every file's declared sizes must match what is actually decoded, and
//!   CRC-32 (zip) is verified; gzip members verify CRC-32 and ISIZE too;
//! * on any error the caller is told, and the partially extracted folder is
//!   removed rather than left looking like a success.
//!
//! Supported today: `.zip` (stored and DEFLATE members, ZIP64 end-of-central-
//! directory), `.tar`, `.tar.gz`/`.tgz`. Not supported, rejected loudly:
//! `.tar.xz` (no xz decoder in this build), encrypted members, multi-volume
//! archives, and every compression method other than stored/deflate.
//!
//! Failure philosophy: fail closed, delete the partial extraction, say why.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::inflate::{gunzip, inflate, Crc32};

#[derive(Debug, Clone, Copy)]
pub struct ExtractLimits {
    /// Maximum number of entries (files + directories) in one archive.
    pub max_entries: usize,
    /// Maximum total decompressed bytes across all entries.
    pub max_total_bytes: u64,
    /// Maximum decompressed bytes of a single entry.
    pub max_entry_bytes: u64,
}

impl Default for ExtractLimits {
    fn default() -> Self {
        ExtractLimits {
            max_entries: 10_000,
            max_total_bytes: 2 * 1024 * 1024 * 1024, // 2 GiB
            max_entry_bytes: 512 * 1024 * 1024,      // 512 MiB
        }
    }
}

/// The shape every extracted member takes after validation: plain relative
/// components, no separators.
type SafePath = Vec<String>;

fn safe_components(name: &str) -> Result<SafePath, String> {
    if name.contains('\0') {
        return Err("archive member name contains a NUL".to_string());
    }
    let normalized = name.replace('\\', "/");
    if normalized.starts_with('/') {
        return Err(format!("archive member is an absolute path ({name:?})"));
    }
    let mut parts = Vec::new();
    for part in normalized.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                return Err(format!(
                    "archive member escapes the destination ({name:?} contains `..`)"
                ))
            }
            component => {
                if component.starts_with(':') {
                    return Err(format!("archive member name is malformed ({component:?})"));
                }
                // A drive-prefixed first component ("C:", "z:") is a Windows
                // absolute path, and it must never be a relative one.
                if parts.is_empty() && component.len() == 2 && component.ends_with(':') {
                    return Err(format!(
                        "archive member has a drive prefix ({component:?})"
                    ));
                }
                if component.len() > 255 {
                    return Err(format!("archive member component exceeds 255 bytes ({component:?})"));
                }
                // Windows device names and trailing dots/spaces: on Windows
                // these resolve to devices, not files; elsewhere they shadow
                // names the user may expect. Refusing costs nothing.
                let stem = component.trim_end_matches(['.', ' ']);
                let device = stem.to_ascii_uppercase();
                let is_device = matches!(
                    device.as_str(),
                    "CON" | "PRN" | "AUX" | "NUL"
                        | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9"
                        | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9"
                );
                if is_device || stem.len() != component.len() {
                    return Err(format!(
                        "archive member component is a reserved name ({component:?})"
                    ));
                }
                parts.push(component.to_string());
            }
        }
    }
    if parts.len() > 64 {
        return Err("archive member nests deeper than 64 components".to_string());
    }
    Ok(parts)
}

fn join_under(folder: &Path, parts: &SafePath) -> PathBuf {
    let mut out = folder.to_path_buf();
    for part in parts {
        out.push(part);
    }
    out
}

/// Verify the fully formed path cannot escape `folder` — a defense in depth on
/// top of `safe_components`, for the day someone adds a name form we did not
/// foresee.
fn guard_inside(folder: &Path, target: &Path) -> Result<(), String> {
    if !target.starts_with(folder) {
        return Err(format!(
            "archive member resolved outside the destination ({target:?})"
        ));
    }
    Ok(())
}

fn create_parent_dir(target: &Path, canonical_folder: &Path) -> Result<(), String> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("cannot create {parent:?}: {error}"))?;
        let canonical = parent
            .canonicalize()
            .map_err(|error| format!("cannot resolve {parent:?}: {error}"))?;
        if !canonical.starts_with(canonical_folder) {
            return Err(format!(
                "archive member parent escapes the destination ({parent:?})"
            ));
        }
    }
    Ok(())
}

fn unique_case_insensitive(set: &mut HashSet<String>, candidate: &SafePath) -> Result<(), String> {
    let joined = candidate.join("/").to_lowercase();
    if set.contains(&joined) {
        return Err(format!("duplicate entry in archive ({joined})"));
    }
    set.insert(joined);
    Ok(())
}

/// Extract `path` (dispatched by file name: .zip / .tar / .tar.gz / .tgz) into
/// `folder`, which must exist and be empty. Total bytes written and entry
/// count are bounded by [`ExtractLimits::default`]. The folder is removed on
/// failure.
pub fn extract_into(path: &Path, folder: &Path) -> Result<(), String> {
    extract_with_limits(path, folder, &ExtractLimits::default())
}

pub fn extract_with_limits(
    path: &Path,
    folder: &Path,
    limits: &ExtractLimits,
) -> Result<(), String> {
    // SEC-05/SEC-12: the destination must exist and be EMPTY. This is the
    // no-overwrite contract: nothing already on disk is silently replaced,
    // and a hostile archive cannot ride a pre-planted file into a merge.
    // The check happens before the failure path that removes `folder`, so a
    // refusal here can never delete a folder that was not ours to begin with.
    let mut entries = fs::read_dir(folder)
        .map_err(|error| format!("cannot read the destination {folder:?}: {error}"))?;
    if entries.next().is_some() {
        return Err(format!(
            "the destination {folder:?} is not empty; refusing to extract into it"
        ));
    }
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let canonical_folder = folder
        .canonicalize()
        .map_err(|error| format!("cannot resolve the destination {folder:?}: {error}"))?;

    let result = if name.ends_with(".zip") {
        extract_zip(path, folder, &canonical_folder, limits)
    } else if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        let raw = fs::read(path).map_err(|error| format!("cannot read {path:?}: {error}"))?;
        let tar = gunzip(&raw, limits.max_total_bytes.max(1))
            .map_err(|error| format!("gzip decoding failed: {error}"))?;
        extract_tar_bytes(&tar, folder, &canonical_folder, limits)
    } else if name.ends_with(".tar.xz") {
        Err("tar.xz is not supported by this build (no xz decoder); use .tar or .zip".to_string())
    } else if name.ends_with(".tar") {
        // A tar's extracted bytes can never exceed the archive's own size, so
        // a metadata cap on reading keeps a hostile file from being slurped.
        let metadata_size = path
            .metadata()
            .map_err(|error| format!("cannot stat {path:?}: {error}"))?
            .len();
        if metadata_size > limits.max_total_bytes.max(1) * 2 {
            return Err(format!(
                "tar archive is {metadata_size} bytes; the safety cap for in-memory parsing is {}",
                limits.max_total_bytes * 2
            ));
        }
        let raw = fs::read(path).map_err(|error| format!("cannot read {path:?}: {error}"))?;
        extract_tar_bytes(&raw, folder, &canonical_folder, limits)
    } else {
        Err("not a zip/tar archive".to_string())
    };

    if let Err(error) = result {
        let _ = fs::remove_dir_all(folder);
        return Err(error);
    }
    Ok(())
}

// --------------------------------------------------------------------- zip

const EOCD_SIGNATURE: u32 = 0x0605_4B50;
const EOCD64_LOCATOR: u32 = 0x0706_4B50;
const EOCD64_SIGNATURE: u32 = 0x0606_4B50;
const CENTRAL_SIGNATURE: u32 = 0x0201_4B50;
const LOCAL_SIGNATURE: u32 = 0x0403_4B50;

fn le_u64(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes[..8].try_into().unwrap())
}

fn le_u32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[..4].try_into().unwrap())
}

fn le_u16(bytes: &[u8]) -> u16 {
    u16::from_le_bytes(bytes[..2].try_into().unwrap())
}

fn extract_zip(
    path: &Path,
    folder: &Path,
    canonical_folder: &Path,
    limits: &ExtractLimits,
) -> Result<(), String> {
    let mut file = File::open(path).map_err(|error| format!("cannot open {path:?}: {error}"))?;
    let file_len = file
        .metadata()
        .map_err(|error| format!("cannot stat {path:?}: {error}"))?
        .len();

    let tail_len = file_len.min(66_057) as usize;
    let mut tail = vec![0u8; tail_len];
    file.seek(SeekFrom::End(-(tail_len as i64)))
        .map_err(|error| format!("cannot seek in {path:?}: {error}"))?;
    file.read_exact(&mut tail)
        .map_err(|error| format!("cannot read the end of {path:?}: {error}"))?;

    // Scan every candidate EOCD from the end; the right one has a comment
    // length that lands exactly at EOF.
    let mut eocd = None;
    if tail_len >= 22 {
        let mut index = tail_len - 22;
        loop {
            if le_u32(&tail[index..index + 4]) == EOCD_SIGNATURE {
                let comment_length = le_u16(&tail[index + 20..index + 22]) as usize;
                if index + 22 + comment_length == tail_len {
                    eocd = Some(index);
                    break;
                }
            }
            if index == 0 {
                break;
            }
            index -= 1;
        }
    }
    let eocd = eocd.ok_or_else(|| "not a zip file (no end-of-central-directory record)".to_string())?;

    let disk_number = le_u16(&tail[eocd + 4..eocd + 6]);
    let cd_disk = le_u16(&tail[eocd + 6..eocd + 8]);
    if disk_number != 0 || cd_disk != 0 {
        return Err("multi-volume archives are not supported".to_string());
    }
    let total_entries_16 = le_u16(&tail[eocd + 10..eocd + 12]) as u64;
    let cd_size_32 = le_u32(&tail[eocd + 12..eocd + 16]) as u64;
    let cd_offset_32 = le_u32(&tail[eocd + 16..eocd + 20]) as u64;

    let (entry_count, cd_offset, cd_size) = if total_entries_16 == u16::MAX as u64
        || cd_size_32 == u32::MAX as u64
        || cd_offset_32 == u32::MAX as u64
    {
        // ZIP64: the locator sits immediately before the EOCD.
        let locator_at = eocd
            .checked_sub(20)
            .ok_or_else(|| "ZIP64 locator offset underflows".to_string())?;
        if le_u32(&tail[locator_at..locator_at + 4]) != EOCD64_LOCATOR {
            return Err("ZIP64 central directory expected but the locator is missing".to_string());
        }
        let eocd64_offset = le_u64(&tail[locator_at + 8..locator_at + 16]);
        let mut record = [0u8; 56];
        file.seek(SeekFrom::Start(eocd64_offset))
            .map_err(|error| format!("cannot seek to the ZIP64 end record: {error}"))?;
        file.read_exact(&mut record)
            .map_err(|error| format!("cannot read the ZIP64 end record: {error}"))?;
        if le_u32(&record[0..4]) != EOCD64_SIGNATURE {
            return Err("ZIP64 end record signature mismatch".to_string());
        }
        let entries = le_u64(&record[32..40]);
        let size = le_u64(&record[40..48]);
        let offset = le_u64(&record[48..56]);
        (entries, offset, size)
    } else {
        (
            total_entries_16,
            cd_offset_32,
            cd_size_32,
        )
    };

    if entry_count > limits.max_entries as u64 {
        return Err(format!(
            "archive holds {entry_count} entries; the limit is {}",
            limits.max_entries
        ));
    }
    if cd_offset + cd_size > file_len {
        return Err("central directory extends past the end of the file".to_string());
    }
    let mut cd = vec![0u8; cd_size as usize];
    file.seek(SeekFrom::Start(cd_offset))
        .map_err(|error| format!("cannot seek to the central directory: {error}"))?;
    file.read_exact(&mut cd)
        .map_err(|error| format!("cannot read the central directory: {error}"))?;

    let mut cursor = 0usize;
    let mut seen: HashSet<String> = HashSet::new();
    let mut total_bytes = 0u64;
    for _ in 0..entry_count {
        if cursor + 46 > cd.len() {
            return Err("central directory is truncated".to_string());
        }
        if le_u32(&cd[cursor..cursor + 4]) != CENTRAL_SIGNATURE {
            return Err("central directory entry signature mismatch".to_string());
        }
        let flags = le_u16(&cd[cursor + 8..cursor + 10]);
        let method = le_u16(&cd[cursor + 10..cursor + 12]);
        let crc_expected = le_u32(&cd[cursor + 16..cursor + 20]);
        let compressed_size = le_u32(&cd[cursor + 20..cursor + 24]) as u64;
        let uncompressed_size = le_u32(&cd[cursor + 24..cursor + 28]) as u64;
        let name_len = le_u16(&cd[cursor + 28..cursor + 30]) as usize;
        let extra_len = le_u16(&cd[cursor + 30..cursor + 32]) as usize;
        let comment_len = le_u16(&cd[cursor + 32..cursor + 34]) as usize;
        let external_attrs = le_u32(&cd[cursor + 38..cursor + 42]);
        let local_offset = le_u32(&cd[cursor + 42..cursor + 46]) as u64;

        if flags & 0b1 != 0 {
            return Err("encrypted zip entries are not supported".to_string());
        }
        if method != 0 && method != 8 {
            return Err(format!("unsupported compression method {method} (only stored/deflate)"));
        }
        // A unix mode in the high half of external attributes: S_IFLNK refuses.
        let unix_mode = external_attrs >> 16;
        if unix_mode != 0 && (unix_mode & 0o170_000) == 0o120_000 {
            return Err("zip entry is a symlink; refusing to extract it".to_string());
        }
        let name_start = cursor + 46;
        let name_end = name_start + name_len;
        if name_end > cd.len() {
            return Err("central directory entry name is truncated".to_string());
        }
        let name = String::from_utf8_lossy(&cd[name_start..name_end]);
        cursor = name_end + extra_len + comment_len;

        let parts = safe_components(&name)?;
        let is_dir = name.ends_with('/') || name.ends_with('\\');
        if parts.is_empty() && !is_dir {
            return Err(format!("archive member name is empty ({name:?})"));
        }
        if parts.is_empty() {
            continue; // an explicit "./" entry — nothing to make
        }
        unique_case_insensitive(&mut seen, &parts)?;

        if is_dir {
            let dir_target = join_under(folder, &parts);
            guard_inside(canonical_folder, &dir_target)?;
            fs::create_dir_all(&dir_target)
                .map_err(|error| format!("cannot create {dir_target:?}: {error}"))?;
            continue;
        }

        if uncompressed_size > limits.max_entry_bytes {
            return Err(format!(
                "zip entry {name:?} declares {uncompressed_size} bytes; the per-entry limit is {}",
                limits.max_entry_bytes
            ));
        }
        total_bytes = total_bytes
            .checked_add(uncompressed_size)
            .ok_or_else(|| "total declared size overflows".to_string())?;
        if total_bytes > limits.max_total_bytes {
            return Err(format!(
                "archive declares more than the {}-byte total limit",
                limits.max_total_bytes
            ));
        }
        if compressed_size > file_len {
            return Err("zip entry declares a compressed size past the file".to_string());
        }

        // Local header: the name/extra lengths there can differ from the
        // central directory's, so the data offset is recomputed from it.
        let mut local = [0u8; 30];
        file.seek(SeekFrom::Start(local_offset))
            .map_err(|error| format!("cannot seek to the local header of {name:?}: {error}"))?;
        file.read_exact(&mut local)
            .map_err(|error| format!("cannot read the local header of {name:?}: {error}"))?;
        if le_u32(&local[0..4]) != LOCAL_SIGNATURE {
            return Err(format!("local header signature mismatch for {name:?}"));
        }
        let local_name_len = le_u16(&local[26..28]) as u64;
        let local_extra_len = le_u16(&local[28..30]) as u64;
        let data_offset = local_offset + 30 + local_name_len + local_extra_len;
        if data_offset + compressed_size > file_len {
            return Err(format!("zip entry {name:?} runs past the end of the file"));
        }
        let mut compressed = vec![0u8; compressed_size as usize];
        file.seek(SeekFrom::Start(data_offset))
            .map_err(|error| format!("cannot seek to the data of {name:?}: {error}"))?;
        file.read_exact(&mut compressed)
            .map_err(|error| format!("cannot read the data of {name:?}: {error}"))?;

        let mut decoded = Vec::with_capacity(uncompressed_size.min(64 * 1024 * 1024) as usize);
        match method {
            0 => {
                if compressed.len() as u64 != uncompressed_size {
                    return Err(format!(
                        "stored zip entry {name:?} has mismatched sizes"
                    ));
                }
                decoded.extend_from_slice(&compressed);
            }
            8 => {
                inflate(&compressed, &mut decoded, limits.max_entry_bytes)
                    .map_err(|error| format!("deflating {name:?}: {error}"))?;
            }
            _ => unreachable!(),
        }
        if decoded.len() as u64 != uncompressed_size {
            return Err(format!(
                "zip entry {name:?} decoded to {} bytes; the header says {}",
                decoded.len(),
                uncompressed_size
            ));
        }
        if Crc32::of(&decoded) != crc_expected {
            return Err(format!("zip entry {name:?} fails its CRC-32 check"));
        }

        let target = join_under(folder, &parts);
        create_parent_dir(&target, canonical_folder)?;
        guard_inside(canonical_folder, &target)?;
        let mut out = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .map_err(|error| format!("cannot create {target:?} (exists already?): {error}"))?;
        out.write_all(&decoded)
            .map_err(|error| format!("cannot write {target:?}: {error}"))?;
    }

    Ok(())
}

// --------------------------------------------------------------------- tar

fn parse_octal(bytes: &[u8]) -> Result<u64, String> {
    // A base-256 value (high bit set in the first byte) carries big-endian
    // bytes — used for entries whose size does not fit the octal field.
    if bytes[0] & 0x80 != 0 {
        let mut value = (bytes[0] & 0x7F) as u64;
        for byte in &bytes[1..] {
            value = value
                .checked_mul(256)
                .and_then(|v| v.checked_add(*byte as u64))
                .ok_or_else(|| "base-256 size overflows".to_string())?;
        }
        return Ok(value);
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| "octal field is not utf-8".to_string())?
        .trim_matches(['\0', ' ']);
    if text.is_empty() {
        return Ok(0);
    }
    u64::from_str_radix(text, 8).map_err(|_| format!("invalid octal field {text:?}"))
}

fn tar_header_checksum_ok(block: &[u8; 512]) -> bool {
    let stored = parse_octal(&block[148..156]).unwrap_or(u64::MAX);
    let sum: u64 = block
        .iter()
        .enumerate()
        .map(|(index, byte)| {
            if (148..156).contains(&index) {
                b' ' as u64
            } else {
                *byte as u64
            }
        })
        .sum();
    sum == stored
}

fn tar_name(block: &[u8; 512]) -> Result<String, String> {
    let raw = &block[0..100];
    let end = raw.iter().position(|&byte| byte == 0).unwrap_or(100);
    let name = std::str::from_utf8(&raw[..end])
        .map_err(|_| "tar entry name is not utf-8".to_string())?
        .to_string();
    let magic = &block[257..265];
    if magic.starts_with(b"ustar") {
        let prefix_raw = &block[345..500];
        let prefix_end = prefix_raw
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(prefix_raw.len());
        if prefix_end > 0 {
            let prefix = std::str::from_utf8(&prefix_raw[..prefix_end])
                .map_err(|_| "tar entry prefix is not utf-8".to_string())?;
            return Ok(format!("{prefix}/{name}"));
        }
    }
    Ok(name)
}

fn extract_tar_bytes(
    bytes: &[u8],
    folder: &Path,
    canonical_folder: &Path,
    limits: &ExtractLimits,
) -> Result<(), String> {
    let mut cursor = 0usize;
    let mut seen: HashSet<String> = HashSet::new();
    let mut total_bytes = 0u64;
    let mut entry_count = 0usize;
    // pax/GNU long-name overrides for the next entry.
    let mut pending_path: Option<String> = None;
    let mut pending_size: Option<u64> = None;

    while cursor + 512 <= bytes.len() {
        let block: &[u8; 512] = bytes[cursor..cursor + 512]
            .try_into()
            .map_err(|_| "tar header is not a full block".to_string())?;
        // The two all-zero blocks that terminate an archive.
        if block.iter().all(|&byte| byte == 0) {
            break;
        }
        if !tar_header_checksum_ok(block) {
            return Err(format!("tar header checksum mismatch at offset {cursor}"));
        }
        let size = parse_octal(&block[124..136])?;
        let typeflag = block[156];
        let name = match pending_path.take() {
            Some(path) => path,
            None => tar_name(block)?,
        };
        let size = pending_size.take().unwrap_or(size);
        let data_offset = cursor + 512;
        if data_offset.checked_add(size as usize).map_or(true, |end| end > bytes.len()) {
            return Err("tar entry runs past the end of the archive".to_string());
        }
        let data = &bytes[data_offset..data_offset + size as usize];
        // Pad to the 512 boundary.
        let padded = (size as usize).div_ceil(512) * 512;
        cursor = data_offset + padded;

        entry_count += 1;
        if entry_count > limits.max_entries {
            return Err(format!(
                "archive holds more than {} entries",
                limits.max_entries
            ));
        }

        match typeflag {
            b'x' | b'g' => {
                // pax extended header: records are "len key=value\n".
                let text = std::str::from_utf8(data)
                    .map_err(|_| "pax header is not utf-8".to_string())?;
                let mut records = text;
                while !records.is_empty() {
                    let Some(space) = records.find(' ') else {
                        return Err("malformed pax record (no length)".to_string());
                    };
                    let record_len: usize = records[..space]
                        .parse()
                        .map_err(|_| "malformed pax record length".to_string())?;
                    if record_len == 0 || record_len > records.len() {
                        return Err("pax record length is invalid".to_string());
                    }
                    let record = &records[space + 1..record_len];
                    let body = record.trim_end_matches('\n');
                    if let Some(value) = body.strip_prefix("path=") {
                        pending_path = Some(value.to_string());
                    } else if let Some(value) = body.strip_prefix("size=") {
                        pending_size = Some(
                            value
                                .parse()
                                .map_err(|_| "pax size override is not a number".to_string())?,
                        );
                    }
                    // `linkpath` is deliberately not honored — see below.
                    records = &records[record_len..];
                }
                // pax headers do not count as entries; do not require names.
                entry_count -= 1;
                continue;
            }
            b'L' => {
                // GNU long name: the data is the name of the next entry.
                let raw = std::str::from_utf8(data).unwrap_or_default();
                pending_path = Some(raw.trim_end_matches('\0').to_string());
                entry_count -= 1;
                continue;
            }
            b'0' | 0 | b'7' | b'5' => {}
            _ => {
                return Err(format!(
                    "tar entry type {typeflag:?} is not a regular file or directory; refusing to create links or devices"
                ))
            }
        }

        let parts = safe_components(&name)?;
        let is_dir = typeflag == b'5' || name.ends_with('/');
        if parts.is_empty() {
            continue; // "./" entry
        }
        unique_case_insensitive(&mut seen, &parts)?;

        if is_dir {
            let dir_target = join_under(folder, &parts);
            guard_inside(canonical_folder, &dir_target)?;
            fs::create_dir_all(&dir_target)
                .map_err(|error| format!("cannot create {dir_target:?}: {error}"))?;
            continue;
        }

        total_bytes = total_bytes
            .checked_add(size)
            .ok_or_else(|| "total size overflows".to_string())?;
        if total_bytes > limits.max_total_bytes {
            return Err(format!(
                "archive exceeds the {}-byte total limit",
                limits.max_total_bytes
            ));
        }
        if size > limits.max_entry_bytes {
            return Err(format!(
                "tar entry {name:?} exceeds the {}-byte per-entry limit",
                limits.max_entry_bytes
            ));
        }

        let target = join_under(folder, &parts);
        create_parent_dir(&target, canonical_folder)?;
        guard_inside(canonical_folder, &target)?;
        let mut out = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .map_err(|error| format!("cannot create {target:?} (exists already?): {error}"))?;
        out.write_all(data)
            .map_err(|error| format!("cannot write {target:?}: {error}"))?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "getwort-archive-{tag}-{}-{}-{}",
            std::process::id(),
            nanos,
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A reference CRC-32 for the tests (independent of `inflate::Crc32`).
    fn crc32_bitwise(bytes: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &byte in bytes {
            crc ^= byte as u32;
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    /// Build a minimal ZIP (no data descriptors) with stored or deflate entries,
    /// exercising exactly the format paths `extract_zip` trusts.
    struct ZipEntry {
        name: &'static str,
        data: &'static [u8],
        /// 0 = stored, 8 = deflate (raw deflate expected in `data`).
        method: u16,
        /// unix mode in the high half (0 leaves it absent).
        unix_mode: u32,
    }

    fn build_zip(entries: &[ZipEntry]) -> Vec<u8> {
        let mut out: Vec<u8> = Vec::new();
        let mut central: Vec<u8> = Vec::new();
        for entry in entries {
            let offset = out.len() as u32;
            let uncompressed = entry.data.len() as u32; // tests always store raw payloads; CRC matches the payload
            let crc = crc32_bitwise(entry.data);
            // local header
            out.extend_from_slice(&LOCAL_SIGNATURE.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes()); // version needed
            out.extend_from_slice(&0u16.to_le_bytes()); // flags
            out.extend_from_slice(&entry.method.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // time
            out.extend_from_slice(&0u16.to_le_bytes()); // date
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&uncompressed.to_le_bytes()); // compressed size (stored deflate fixtures embed real sizes? see note)
            out.extend_from_slice(&uncompressed.to_le_bytes());
            out.extend_from_slice(&(entry.name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // extra len
            out.extend_from_slice(entry.name.as_bytes());
            out.extend_from_slice(entry.data);
            // central record
            central.extend_from_slice(&CENTRAL_SIGNATURE.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes()); // version made by
            central.extend_from_slice(&20u16.to_le_bytes()); // version needed
            central.extend_from_slice(&0u16.to_le_bytes()); // flags
            central.extend_from_slice(&entry.method.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&uncompressed.to_le_bytes());
            central.extend_from_slice(&uncompressed.to_le_bytes());
            central.extend_from_slice(&(entry.name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes()); // extra
            central.extend_from_slice(&0u16.to_le_bytes()); // comment
            central.extend_from_slice(&0u16.to_le_bytes()); // disk
            central.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
            central.extend_from_slice(&((entry.unix_mode << 16) as u32).to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(entry.name.as_bytes());
        }
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&EOCD_SIGNATURE.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // disk
        out.extend_from_slice(&0u16.to_le_bytes()); // cd disk
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // comment len
        out
    }

    fn extract_zip_bytes(data: &[u8], limits: &ExtractLimits) -> Result<PathBuf, String> {
        let dir = temp_dir("ziptest");
        let archive_path = dir.join("bundle.zip");
        std::fs::write(&archive_path, data).unwrap();
        let target = dir.join("out");
        std::fs::create_dir_all(&target).unwrap();
        match extract_with_limits(&archive_path, &target, limits) {
            Ok(()) => Ok(target),
            Err(error) => {
                let _ = std::fs::remove_dir_all(&dir);
                Err(error)
            }
        }
    }

    fn tar_block(header: [u8; 512], data: &[u8]) -> Vec<u8> {
        let pad = (512 - (data.len() % 512)) % 512;
        let mut block = header.to_vec();
        block.extend_from_slice(data);
        block.extend_from_slice(&vec![0u8; pad]);
        block
    }

    fn build_tar_header(name: &str, size: usize, typeflag: u8) -> [u8; 512] {
        let mut header = [0u8; 512];
        header[0..name.len()].copy_from_slice(name.as_bytes());
        header[100..108].copy_from_slice(b"0000644\0");
        header[108..116].copy_from_slice(b"0000000\0");
        header[116..124].copy_from_slice(b"0000000\0");
        header[124..136].copy_from_slice(format!("{:011o}\0", size).as_bytes());
        header[136..148].copy_from_slice(b"00000000000\0");
        header[156] = typeflag;
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        // checksum: sum of all bytes with chksum field as spaces
        for byte in &mut header[148..156] {
            *byte = b' ';
        }
        let sum: u64 = header.iter().map(|b| *b as u64).sum();
        header[148..156].copy_from_slice(format!("{:06o}\0 ", sum).as_bytes());
        header
    }

    fn build_tar(entries: &[(&str, &[u8], u8)]) -> Vec<u8> {
        let mut out = Vec::new();
        for (name, data, typeflag) in entries {
            let header = build_tar_header(name, data.len(), *typeflag);
            out.extend_from_slice(&tar_block(header, data));
        }
        out.extend_from_slice(&[0u8; 1024]);
        out
    }

    fn extract_tar_bytes_for_test(data: &[u8], limits: &ExtractLimits) -> Result<PathBuf, String> {
        let dir = temp_dir("tartest");
        let target = dir.join("out");
        std::fs::create_dir_all(&target).unwrap();
        let canonical = target.canonicalize().unwrap();
        match extract_tar_bytes(data, &target, &canonical, limits) {
            Ok(()) => Ok(target),
            Err(error) => {
                let _ = std::fs::remove_dir_all(&dir);
                Err(error)
            }
        }
    }

    #[test]
    fn a_stored_zip_extracts_and_verifies_crc() {
        let archive = build_zip(&[ZipEntry {
            name: "dir/hello.txt",
            data: b"hello zip\n",
            method: 0,
            unix_mode: 0,
        }]);
        let out = extract_zip_bytes(&archive, &ExtractLimits::default()).unwrap();
        assert_eq!(
            std::fs::read(out.join("dir/hello.txt")).unwrap(),
            b"hello zip\n"
        );
    }

    #[test]
    fn an_empty_zip_is_valid() {
        let archive = build_zip(&[]);
        let out = extract_zip_bytes(&archive, &ExtractLimits::default()).unwrap();
        assert!(std::fs::read_dir(&out).unwrap().next().is_none());
    }

    #[test]
    fn traversal_in_a_zip_is_refused() {
        for name in ["../evil.txt", "dir/../../evil.txt", "/abs.txt", "C:/win.txt", "..\\win.txt"] {
            let archive = build_zip(&[ZipEntry {
                name,
                data: b"nope",
                method: 0,
                unix_mode: 0,
            }]);
            let error = extract_zip_bytes(&archive, &ExtractLimits::default()).unwrap_err();
            assert!(
                error.contains("escapes") || error.contains("prefix") || error.contains("absolute") || error.contains("drive") || error.contains("NUL"),
                "name {name:?}: unexpected error {error:?}"
            );
        }
    }

    #[test]
    fn a_zip_symlink_entry_is_refused() {
        let archive = build_zip(&[ZipEntry {
            name: "link",
            data: b"target",
            method: 0,
            unix_mode: 0o120_777, // S_IFLNK | 0777
        }]);
        let error = extract_zip_bytes(&archive, &ExtractLimits::default()).unwrap_err();
        assert!(error.contains("symlink"), "unexpected error: {error}");
    }

    #[test]
    fn extraction_into_a_non_empty_folder_is_refused_and_keeps_the_folder() {
        let archive = build_zip(&[ZipEntry {
            name: "hello.txt",
            data: b"hi",
            method: 0,
            unix_mode: 0,
        }]);
        let source = std::env::temp_dir().join(format!(
            "getwort-archive-preexisting-{}-{}",
            std::process::id(),
            crate::util::now_ms()
        ));
        std::fs::write(&source, &archive).unwrap();
        let dest = temp_dir("nonempty");
        let sentinel = dest.join("keep-me.txt");
        std::fs::write(&sentinel, b"precious").unwrap();
        let result = extract_into(&source, &dest);
        assert!(result.is_err(), "a non-empty destination must be refused");
        assert!(
            sentinel.exists(),
            "a refused extraction must never delete a folder that was not ours"
        );
        let _ = std::fs::remove_file(&source);
        let _ = std::fs::remove_dir_all(&dest);
    }

    #[test]
    fn reserved_device_names_are_refused() {
        let archive = build_zip(&[ZipEntry {
            name: "NUL",
            data: b"hi",
            method: 0,
            unix_mode: 0,
        }]);
        let source = std::env::temp_dir().join(format!(
            "getwort-archive-device-{}-{}.zip",
            std::process::id(),
            crate::util::now_ms()
        ));
        std::fs::write(&source, &archive).unwrap();
        let dest = temp_dir("device");
        let result = extract_into(&source, &dest);
        let message = result.err().unwrap_or_default();
        assert!(
            message.contains("reserved name"),
            "the refusal must say why: {message}"
        );
        assert!(!dest.join("NUL").exists(), "a device name must never reach the disk");
        let _ = std::fs::remove_file(&source);
        let _ = std::fs::remove_dir_all(&dest);
    }

    #[test]
    fn a_trailing_dot_component_is_refused() {
        let archive = build_zip(&[ZipEntry {
            name: "folder./trailing.txt",
            data: b"hi",
            method: 0,
            unix_mode: 0,
        }]);
        let source = std::env::temp_dir().join(format!(
            "getwort-archive-trailingdot-{}-{}.zip",
            std::process::id(),
            crate::util::now_ms()
        ));
        std::fs::write(&source, &archive).unwrap();
        let dest = temp_dir("trailingdot");
        assert!(extract_into(&source, &dest).is_err());
        assert!(
            !dest.join("folder.").exists(),
            "a name with a trailing dot must never reach the disk"
        );
        let _ = std::fs::remove_file(&source);
        let _ = std::fs::remove_dir_all(&dest);
    }

    #[test]
    fn duplicate_entries_are_refused() {
        let archive = build_zip(&[
            ZipEntry { name: "a.txt", data: b"one", method: 0, unix_mode: 0 },
            ZipEntry { name: "A.txt", data: b"two", method: 0, unix_mode: 0 },
        ]);
        let error = extract_zip_bytes(&archive, &ExtractLimits::default()).unwrap_err();
        assert!(error.contains("duplicate"), "unexpected error: {error}");
    }

    #[test]
    fn the_total_limit_is_enforced() {
        let archive = build_zip(&[
            ZipEntry { name: "a.bin", data: &[0u8; 64], method: 0, unix_mode: 0 },
            ZipEntry { name: "b.bin", data: &[0u8; 64], method: 0, unix_mode: 0 },
        ]);
        let limits = ExtractLimits {
            max_entries: 10,
            max_total_bytes: 100,
            max_entry_bytes: 1000,
        };
        let error = extract_zip_bytes(&archive, &limits).unwrap_err();
        assert!(error.contains("total"), "unexpected error: {error}");
    }

    #[test]
    fn a_bad_crc_is_refused() {
        let mut archive = build_zip(&[ZipEntry {
            name: "hello.txt",
            data: b"hello",
            method: 0,
            unix_mode: 0,
        }]);
        // Corrupt one byte of the payload (local data offset is 30 + len("hello.txt")=39).
        let index = 30 + "hello.txt".len();
        archive[index] ^= 0xFF;
        let error = extract_zip_bytes(&archive, &ExtractLimits::default()).unwrap_err();
        assert!(error.contains("CRC"), "unexpected error: {error}");
    }

    #[test]
    fn an_encrypted_entry_is_refused() {
        let mut archive = build_zip(&[ZipEntry {
            name: "secret.txt",
            data: b"secret",
            method: 0,
            unix_mode: 0,
        }]);
        // Set the encryption flag (bit 0) in the local header and the central directory copy.
        archive[6] = 0b0000_0001;
        // find central signature and set its flag too
        let pos = archive
            .windows(4)
            .position(|w| w == CENTRAL_SIGNATURE.to_le_bytes())
            .unwrap();
        archive[pos + 8] = 0b0000_0001;
        let error = extract_zip_bytes(&archive, &ExtractLimits::default()).unwrap_err();
        assert!(error.contains("encrypted"), "unexpected error: {error}");
    }

    #[test]
    fn a_tar_extracts() {
        let data = build_tar(&[
            ("dir/", b"", b'5'),
            ("dir/hello.txt", b"hello tar\n", b'0'),
        ]);
        let out = extract_tar_bytes_for_test(&data, &ExtractLimits::default()).unwrap();
        assert_eq!(
            std::fs::read(out.join("dir/hello.txt")).unwrap(),
            b"hello tar\n"
        );
    }

    #[test]
    fn a_tar_with_traversal_is_refused() {
        let data = build_tar(&[("../evil.txt", b"nope", b'0')]);
        let error = extract_tar_bytes_for_test(&data, &ExtractLimits::default()).unwrap_err();
        assert!(error.contains("escapes"), "unexpected error: {error}");
    }

    #[test]
    fn a_tar_symlink_is_refused() {
        let data = build_tar(&[("link", b"target", b'2')]);
        let error = extract_tar_bytes_for_test(&data, &ExtractLimits::default()).unwrap_err();
        assert!(error.contains("not a regular file"), "unexpected error: {error}");
    }

    #[test]
    fn a_tar_with_a_bad_checksum_is_refused() {
        let mut data = build_tar(&[("file.txt", b"hello", b'0')]);
        data[0] ^= 0xFF; // name byte — the header checksum no longer matches
        let error = extract_tar_bytes_for_test(&data, &ExtractLimits::default()).unwrap_err();
        assert!(error.contains("checksum"), "unexpected error: {error}");
    }

    #[test]
    fn duplicate_tar_entries_are_refused() {
        let data = build_tar(&[
            ("a.txt", b"one", b'0'),
            ("a.txt", b"two", b'0'),
        ]);
        let error = extract_tar_bytes_for_test(&data, &ExtractLimits::default()).unwrap_err();
        assert!(error.contains("duplicate"), "unexpected error: {error}");
    }

    #[test]
    fn an_empty_tar_is_valid() {
        let data = vec![0u8; 1024];
        let out = extract_tar_bytes_for_test(&data, &ExtractLimits::default()).unwrap();
        assert!(std::fs::read_dir(&out).unwrap().next().is_none());
    }

    #[test]
    fn gnu_long_name_is_supported() {
        // A name > 100 bytes via the GNU 'L' extension.
        let long_name = format!("{}/{}", "verylongpath".repeat(10), "leaf.txt");
        let mut out = Vec::new();
        let mut long_data = long_name.as_bytes().to_vec();
        long_data.push(0);
        let header = build_tar_header("././@LongLink", long_data.len(), b'L');
        out.extend_from_slice(&tar_block(header, &long_data));
        let header = build_tar_header(&long_name[..100], 4, b'0');
        out.extend_from_slice(&tar_block(header, b"data"));
        out.extend_from_slice(&[0u8; 1024]);
        let target = extract_tar_bytes_for_test(&out, &ExtractLimits::default()).unwrap();
        assert_eq!(std::fs::read(target.join(&long_name)).unwrap(), b"data");
    }
}
