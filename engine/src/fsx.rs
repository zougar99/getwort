//! SEC-05/SEC-12 — race-free host file creation for archive extraction.
//!
//! The previous flow (lexical join → guard_inside → `create_new`) closed
//! *path syntax* escapes but checked the destination at one moment and opened
//! it at another: a symlink/junction swapped in between check and open could
//! redirect the write (TOCTOU). On Linux this module closes that gap with
//! `openat2(2)`: every component of a member path is resolved **relative to
//! the extraction root's file descriptor** with
//! `RESOLVE_BENEATH | RESOLVE_NO_MAGICLINKS | RESOLVE_NO_SYMLINKS`. A
//! concurrent rename/swap of a directory inside the destination cannot
//! redirect anything — the write goes to the directory inode we hold the
//! descriptor to, and a symlink (or a `..` that would climb through one)
//! fails resolution outright, before any bytes are written. Overwrite is
//! refused everywhere (`O_EXCL`), in both worlds.
//!
//! Other platforms have no such syscall exposed to us today:
//! * **Windows** — reparse points (junctions/symlinks) are resolved by
//!   `canonicalize` for the *parent* check (`create_parent_dir`), so a
//!   planted junction pointing outside is detected at check time; the residual
//!   is the classic check-time/open-time swap, the same as any userspace
//!   string check. Closing it needs `CreateFile2`/`FILE_FLAG_OPEN_REPARSE_POINT`
//!   + `BY_HANDLE_FILE_INFORMATION` verification or handle-based opens; not
//!   shipped here, deliberately not claimed.
//! * **macOS** — APFS honours `O_NOFOLLOW`, but per-component fd-relative
//!   creation would need the `openat` family with `AT_RESOLVE_…` (unavailable)
//!   or `*at`-syscall dance; the parent-canonicalization + `create_new`
//!   residual stands, documented, unverified.
//!
//! The non-Linux implementation preserves the round-3 semantics exactly
//! (`create_parent_dir` + `guard_inside` + `create_new`).

use std::fs::File;
use std::path::{Path, PathBuf};

/// The verified extraction root: the canonicalized destination, held open.
/// All member creation goes through it.
pub struct ExtractionRoot {
    /// Used by the non-Linux fallback; on Linux the fd is authoritative and
    /// the path is diagnostic-only.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    canonical: PathBuf,
    #[cfg(target_os = "linux")]
    fd: std::os::unix::io::RawFd,
}

impl ExtractionRoot {
    /// `canonical_folder` must already be the canonicalized destination (the
    /// caller canonicalizes it for the archive name checks). Linux opens it
    /// with `O_DIRECTORY | O_CLOEXEC | O_NOFOLLOW`-equivalent resolution
    /// (`RESOLVE_NO_MAGICLINKS`); other platforms keep only the path.
    pub fn open(canonical_folder: &Path) -> Result<Self, String> {
        #[cfg(target_os = "linux")]
        {
            let fd = linux::open_root(canonical_folder)?;
            Ok(Self {
                canonical: canonical_folder.to_path_buf(),
                fd,
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            Ok(Self {
                canonical: canonical_folder.to_path_buf(),
            })
        }
    }

    /// Create `parts` — already traversal-validated by the caller (`safe_components`)
    /// and revalidated here (defense in depth) — as a new file under the root.
    /// `O_EXCL` everywhere: an existing file is an error, never an overwrite.
    pub fn create_member_file(&self, parts: &[String]) -> Result<File, String> {
        validate_parts(parts)?;
        #[cfg(target_os = "linux")]
        {
            linux::create_file(self.fd, parts)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let target = join_under(&self.canonical, parts);
            create_parent_dir(&target, &self.canonical)?;
            guard_inside(&self.canonical, &target)?;
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)
                .map_err(|error| format!("cannot create {target:?} (exists already?): {error}"))
        }
    }

    /// Create `parts` as a directory under the root. Idempotent for existing
    /// dirs (archives carry both explicit `dir/` entries and implicit parent
    /// prefixes); a symlink is never followed.
    pub fn create_member_dir(&self, parts: &[String]) -> Result<(), String> {
        validate_parts(parts)?;
        #[cfg(target_os = "linux")]
        {
            linux::create_dir(self.fd, parts)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let target = join_under(&self.canonical, parts);
            guard_inside(&self.canonical, &target)?;
            std::fs::create_dir_all(&target)
                .map_err(|error| format!("cannot create {target:?}: {error}"))
        }
    }

}

impl Drop for ExtractionRoot {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        unsafe {
            linux::close_fd(self.fd)
        }
    }
}

/// Components must be plain names — no traversal, no separators, no NUL, no
/// dot-only names. The archive layer already guarantees this; fsx re-checks
/// because it is the last line before the kernel.
fn validate_parts(parts: &[String]) -> Result<(), String> {
    if parts.is_empty() {
        return Err("no path components to create".to_string());
    }
    for part in parts {
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.contains('/')
            || part.contains('\\')
            || part.as_bytes().contains(&0)
        {
            return Err(format!("unsafe path component {part:?}"));
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ non-Linux fallback

#[cfg(not(target_os = "linux"))]
fn join_under(folder: &Path, parts: &[String]) -> PathBuf {
    let mut out = folder.to_path_buf();
    for part in parts {
        out.push(part);
    }
    out
}

/// Verify the fully formed path cannot escape `folder` — a defense in depth on
/// top of `safe_components`, for the day someone adds a name form we did not
/// foresee.
#[cfg(not(target_os = "linux"))]
fn guard_inside(folder: &Path, target: &Path) -> Result<(), String> {
    if !target.starts_with(folder) {
        return Err(format!(
            "archive member resolved outside the destination ({target:?})"
        ));
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn create_parent_dir(target: &Path, canonical_folder: &Path) -> Result<(), String> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("cannot create {parent:?}: {error}"))?;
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

// ------------------------------------------------------------------ Linux openat2

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::CString;
    use std::io;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::io::{FromRawFd, RawFd};
    use std::path::Path;

    // Syscall numbers (asm-generic / x86_64 agree on these).
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "riscv64"))]
    const SYS_OPENAT2: isize = 437;
    // The kernel refuses O_CREAT|O_DIRECTORY — directory creation is its own syscall.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "riscv64"))]
    const SYS_MKDIRAT: isize = 258;
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "riscv64")))]
    compile_error!("fsx openat2 path is implemented for x86_64/aarch64/riscv64 only");

    extern "C" {
        fn syscall(number: isize, ...) -> isize;
        fn close(fd: RawFd) -> RawFd;
    }

    const AT_FDCWD: isize = -100;

    const O_RDONLY: u64 = 0;
    const O_WRONLY: u64 = 1;
    const O_CREAT: u64 = 0o100;
    const O_EXCL: u64 = 0o200;
    const O_DIRECTORY: u64 = 0o200_000;
    const O_CLOEXEC: u64 = 0o2_000_000;

    const RESOLVE_BENEATH: u64 = 0x08;
    const RESOLVE_NO_MAGICLINKS: u64 = 0x02;
    const RESOLVE_NO_SYMLINKS: u64 = 0x04;

    const RESOLVE_STRICT_EXTRACT: u64 = RESOLVE_BENEATH | RESOLVE_NO_MAGICLINKS | RESOLVE_NO_SYMLINKS;

    #[repr(C)]
    struct OpenHow {
        flags: u64,
        mode: u64,
        resolve: u64,
    }

    pub unsafe fn close_fd(fd: RawFd) {
        let _ = close(fd);
    }

    fn how_open(dirfd: RawFd, name: &str, flags: u64, mode: u64, resolve: u64) -> Result<RawFd, String> {
        let c_name = CString::new(name.as_bytes())
            .map_err(|_| format!("path component {name:?} contains a NUL byte"))?;
        let how = OpenHow { flags, mode, resolve };
        let result = unsafe {
            syscall(
                SYS_OPENAT2,
                dirfd,
                c_name.as_ptr(),
                &how as *const OpenHow,
                std::mem::size_of::<OpenHow>(),
            )
        };
        if result < 0 {
            let error = io::Error::last_os_error();
            return Err(match error.raw_os_error() {
                Some(18) | Some(40) /* EXDEV | ELOOP */ => format!(
                    "component {name:?} would escape the destination ({error})"
                ),
                Some(17) => format!("{name:?} already exists ({error})"),
                _ => format!("cannot open {name:?} under the destination ({error})"),
            });
        }
        Ok(result as RawFd)
    }

    pub fn open_root(canonical_folder: &Path) -> Result<RawFd, String> {
        let c_path = CString::new(canonical_folder.as_os_str().as_bytes())
            .map_err(|_| "destination path contains a NUL byte".to_string())?;
        let how = OpenHow {
            flags: O_RDONLY | O_DIRECTORY | O_CLOEXEC,
            mode: 0,
            resolve: RESOLVE_NO_MAGICLINKS,
        };
        let result = unsafe {
            syscall(
                SYS_OPENAT2,
                AT_FDCWD,
                c_path.as_ptr(),
                &how as *const OpenHow,
                std::mem::size_of::<OpenHow>(),
            )
        };
        if result < 0 {
            let error = io::Error::last_os_error();
            return Err(format!("cannot open the destination {canonical_folder:?} ({error})"));
        }
        Ok(result as RawFd)
    }

    const ENOENT: i32 = 2;
    const EEXIST: i32 = 17;
    const ENOTDIR: i32 = 20;
    const EXDEV: i32 = 18;
    const ELOOP: i32 = 40;

    fn open_dir_at(dirfd: RawFd, name: &str, create: bool) -> Result<RawFd, String> {
        let c_name = CString::new(name.as_bytes())
            .map_err(|_| format!("path component {name:?} contains a NUL byte"))?;
        let how = OpenHow {
            flags: O_RDONLY | O_DIRECTORY | O_CLOEXEC,
            mode: 0,
            resolve: RESOLVE_STRICT_EXTRACT,
        };
        let opened = unsafe {
            syscall(
                SYS_OPENAT2,
                dirfd,
                c_name.as_ptr(),
                &how as *const OpenHow,
                std::mem::size_of::<OpenHow>(),
            )
        };
        if opened >= 0 {
            return Ok(opened as RawFd);
        }
        let error = io::Error::last_os_error();
        let raw = error.raw_os_error().unwrap_or(0);
        if create && raw == ENOENT {
            // Create the directory, then re-open it. EEXIST means another
            // thread/process won the same race — that is fine, proceed.
            let created = unsafe { syscall(SYS_MKDIRAT, dirfd, c_name.as_ptr(), 0o777u64) };
            if created < 0 {
                let mkdir_error = io::Error::last_os_error();
                if mkdir_error.raw_os_error() != Some(EEXIST) {
                    return Err(format!(
                        "cannot create directory {name:?} under the destination ({mkdir_error})"
                    ));
                }
            }
            let reopened = unsafe {
                syscall(
                    SYS_OPENAT2,
                    dirfd,
                    c_name.as_ptr(),
                    &how as *const OpenHow,
                    std::mem::size_of::<OpenHow>(),
                )
            };
            if reopened >= 0 {
                return Ok(reopened as RawFd);
            }
            return Err(format!(
                "cannot re-open new directory {name:?} ({})",
                io::Error::last_os_error()
            ));
        }
        Err(match raw {
            ENOTDIR => format!("{name:?} is not a directory"),
            EXDEV | ELOOP => format!("component {name:?} would escape the destination ({error})"),
            _ => format!("cannot open directory {name:?} under the destination ({error})"),
        })
    }

    /// Walk `parts` relative to `root_fd`, creating/opening directories as
    /// intermediate components. The root fd is borrowed, never closed.
    fn walk_dirs(root_fd: RawFd, parts: &[String]) -> Result<RawFd, String> {
        let mut current = root_fd;
        for part in parts {
            let next = match open_dir_at(current, part, true) {
                Ok(next) => next,
                Err(error) => {
                    if current != root_fd {
                        unsafe { close_fd(current) };
                    }
                    return Err(error);
                }
            };
            if current != root_fd {
                unsafe { close_fd(current) };
            }
            current = next;
        }
        Ok(current)
    }

    /// Create `parts` as a directory tree under the root (idempotent).
    pub fn create_dir(root_fd: RawFd, parts: &[String]) -> Result<(), String> {
        let fd = walk_dirs(root_fd, parts)?;
        unsafe { close_fd(fd) };
        Ok(())
    }

    /// Create `parts` with the final component as a brand-new file (O_EXCL).
    pub fn create_file(root_fd: RawFd, parts: &[String]) -> Result<std::fs::File, String> {
        let (parents, file_name) = parts.split_at(parts.len() - 1);
        let parent = walk_dirs(root_fd, parents)?;
        let next = how_open(
            parent,
            &file_name[0],
            O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC,
            0o666,
            RESOLVE_STRICT_EXTRACT,
        );
        // The root fd is borrowed and must survive; only intermediate dir fds are closed.
        if parent != root_fd {
            unsafe { close_fd(parent) };
        }
        let fd = next?;
        Ok(unsafe { std::fs::File::from_raw_fd(fd) })
    }
}

// ------------------------------------------------------------------ tests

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
            "getwort-fsx-{tag}-{}-{}-{}",
            std::process::id(),
            nanos,
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn create_member_file_creates_nested_and_refuses_duplicates() {
        let root = temp_dir("nested");
        let canonical = root.canonicalize().unwrap();
        let extraction = ExtractionRoot::open(&canonical).unwrap();
        {
            use std::io::Write;
            let mut file = extraction
                .create_member_file(&["a".to_string(), "b".to_string(), "f.txt".to_string()])
                .expect("creates nested member");
            file.write_all(b"payload").unwrap();
        }
        assert_eq!(
            std::fs::read(root.join("a").join("b").join("f.txt")).unwrap(),
            b"payload"
        );
        let duplicate = extraction.create_member_file(&["a".to_string(), "b".to_string(), "f.txt".to_string()]);
        assert!(duplicate.is_err(), "O_EXCL must refuse the existing file");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn create_member_file_refuses_unsafe_components() {
        let root = temp_dir("unsafe");
        let canonical = root.canonicalize().unwrap();
        let extraction = ExtractionRoot::open(&canonical).unwrap();
        for bad in ["", ".", "..", "a/b", "a\\b"] {
            let result = extraction.create_member_file(&[bad.to_string()]);
            assert!(result.is_err(), "component {bad:?} must be refused");
        }
        assert!(extraction.create_member_file(&["..".to_string(), "escape".to_string()]).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn create_member_dir_is_idempotent_and_refuses_files() {
        let root = temp_dir("dir");
        let canonical = root.canonicalize().unwrap();
        let extraction = ExtractionRoot::open(&canonical).unwrap();
        extraction.create_member_dir(&["x".to_string(), "y".to_string()]).unwrap();
        extraction.create_member_dir(&["x".to_string(), "y".to_string()]).unwrap();
        {
            use std::io::Write;
            let mut file = extraction
                .create_member_file(&["x".to_string(), "y".to_string(), "file.txt".to_string()])
                .unwrap();
            file.write_all(b"data").unwrap();
        }
        // A file cannot become a directory, and a file cannot be created inside a file.
        assert!(extraction.create_member_dir(&["x".to_string(), "y".to_string(), "file.txt".to_string()]).is_err());
        assert!(extraction.create_member_file(&["x".to_string(), "y".to_string(), "file.txt".to_string()]).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_parent_is_never_followed() {
        use std::os::unix::fs as unix_fs;
        let root = temp_dir("symlink");
        let outside = temp_dir("outside");
        let canonical = root.canonicalize().unwrap();
        unix_fs::symlink(&outside, root.join("doorway")).unwrap();
        let extraction = ExtractionRoot::open(&canonical).unwrap();
        let result = extraction.create_member_file(&["doorway".to_string(), "sentinel.bin".to_string()]);
        assert!(result.is_err(), "a symlink component must be refused");
        assert!(
            !outside.join("sentinel.bin").exists(),
            "nothing may be written through the symlink"
        );
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }
}
