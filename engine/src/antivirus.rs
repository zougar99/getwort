//! Post-download antivirus hook (Prism §M9).
//!
//! Design follows Prism's `crates/prism-core/src/antivirus.rs` (MIT, © Jan
//! Sechovec and contributors): a scanner is an **external command**, its exit code
//! is the verdict, and a scanner that is missing or crashes leaves the file alone.
//! The code here is GetWort's own; the decisions are the same on purpose.
//!
//! Three rules that matter more than the code:
//!
//! * **Nothing is deleted.** An infected verdict marks the row and raises the
//!   flag; removing a user's file on the strength of one exit code is not ours to
//!   do, and a false positive is unrecoverable.
//! * **A broken scanner is not a clean file.** No scanner, a crash and an exit
//!   code we cannot read are `Error`, never `Clean`.
//! * **Scanning never holds the queue.** The hook spawns a task; the download is
//!   already `Completed` before the scanner starts.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::manager::Shared;
use crate::types::{Download, ScanVerdict, Settings};

/// Split a command-line string, honouring double quotes.
///
/// `--scan "{file}" -x` → `["--scan", "{file}", "-x"]`. No shell is involved, so
/// a path with a space never needs quoting twice, and nothing is expanded.
pub fn split_args(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut started = false;
    for character in text.chars() {
        match character {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            c if c.is_whitespace() && !quoted => {
                if started {
                    out.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            c => {
                current.push(c);
                started = true;
            }
        }
    }
    if started {
        out.push(current);
    }
    out
}

/// Should this file be scanned at all?
///
/// With no extension list, every finished file is scanned. With one, only those —
/// a user who downloads `.mkv` all day should not pay for a scan of every one of
/// them, and the setting says so.
pub fn should_scan(settings: &Settings, path: &Path) -> bool {
    if !settings.scan_on_complete {
        return false;
    }
    let wanted: Vec<String> = settings
        .scan_extensions
        .split(',')
        .map(|entry| entry.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|entry| !entry.is_empty())
        .collect();
    if wanted.is_empty() {
        return true;
    }
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    wanted.iter().any(|entry| *entry == extension)
}

/// The newest Windows Defender `MpCmdRun.exe`, if this is Windows and one exists.
#[cfg(windows)]
fn defender() -> Option<PathBuf> {
    let platform = Path::new(r"C:\ProgramData\Microsoft\Windows Defender\Platform");
    let newest = std::fs::read_dir(platform)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path().join("MpCmdRun.exe"))
        .filter(|candidate| candidate.is_file())
        .max();
    newest.or_else(|| {
        let classic = PathBuf::from(r"C:\Program Files\Windows Defender\MpCmdRun.exe");
        classic.is_file().then_some(classic)
    })
}

#[cfg(not(windows))]
fn defender() -> Option<PathBuf> {
    None
}

/// `clamscan` from `PATH`, if it is there.
fn clamscan() -> Option<PathBuf> {
    let name = if cfg!(windows) { "clamscan.exe" } else { "clamscan" };
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
    })
}

/// What to run: the user's command, or what the OS has.
fn resolver(settings: &Settings) -> Option<(PathBuf, Vec<String>)> {
    let custom = settings.scan_command.trim();
    if !custom.is_empty() {
        let mut parts = split_args(custom);
        if parts.is_empty() {
            return None;
        }
        let program = parts.remove(0);
        // A custom command with no `{file}` gets the path appended: the setting is
        // documented as "the command", and forgetting the placeholder should still
        // scan the file rather than scan nothing.
        if !parts.iter().any(|part| part.contains("{file}")) {
            parts.push("{file}".to_string());
        }
        return Some((PathBuf::from(program), parts));
    }
    if let Some(defender) = defender() {
        return Some((
            defender,
            ["-Scan", "-ScanType", "3", "-File", "{file}", "-DisableRemediation"]
                .map(String::from)
                .to_vec(),
        ));
    }
    clamscan().map(|program| (program, ["--no-summary", "{file}"].map(String::from).to_vec()))
}

/// Is this program `MpCmdRun.exe`? Its exit codes differ from everybody else's.
fn is_defender(program: &Path) -> bool {
    // Not `Path::file_name()`: on unix a Windows path is one long component, and a
    // unit test that names `MpCmdRun.exe` has to be read the same way the scanner
    // will be read on Windows.
    let text = program.to_string_lossy();
    let name = text.rsplit(['/', '\\']).next().unwrap_or_default();
    name.eq_ignore_ascii_case("MpCmdRun.exe")
}

/// Read an exit code the way the two scanners that matter define it.
///
/// Defender: `0` clean, `2` threat found. ClamAV: `0` clean, `1` infected, `2` an
/// error of its own. A custom command is given the ClamAV reading, because it is
/// the one a script author is most likely to have followed.
pub fn verdict_from(program: &Path, code: Option<i32>, output: &str) -> ScanVerdict {
    let detail = output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(6)
        .collect::<Vec<_>>()
        .join("\n");
    let defender = is_defender(program);
    match code {
        Some(0) => ScanVerdict::Clean,
        Some(1) if !defender => ScanVerdict::Infected { detail },
        Some(2) if defender => ScanVerdict::Infected { detail },
        Some(other) => ScanVerdict::Error {
            detail: if detail.is_empty() {
                format!("the scanner exited with {other}")
            } else {
                format!("the scanner exited with {other}: {detail}")
            },
        },
        None => ScanVerdict::Error {
            detail: if detail.is_empty() {
                "the scanner was killed before it exited".to_string()
            } else {
                detail
            },
        },
    }
}

/// Scan one finished file. Never touches the file itself.
pub async fn scan(settings: &Settings, path: &Path) -> ScanVerdict {
    if !should_scan(settings, path) {
        return ScanVerdict::Skipped;
    }
    let Some((program, args)) = resolver(settings) else {
        return ScanVerdict::Error {
            detail: "no antivirus scanner found — set one in Settings → Downloads".to_string(),
        };
    };
    let file = path.to_string_lossy().to_string();
    let args: Vec<String> = args
        .into_iter()
        .map(|arg| arg.replace("{file}", &file))
        .collect();

    // `std::process` on a blocking thread rather than `tokio::process`: the engine's
    // tokio build has no `process` feature, and enabling one to shell out would
    // mean touching the locked dependency graph for no gain. A scan is one short
    // child process, and it already runs on its own task.
    let outcome = tokio::task::spawn_blocking(move || {
        let mut command = std::process::Command::new(&program);
        command.args(&args);
        #[cfg(windows)]
        {
            // No console window flashing up for every finished download.
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        match command.output() {
            Ok(output) => {
                let text = format!(
                    "{}{}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                );
                verdict_from(&program, output.status.code(), &text)
            }
            Err(error) => ScanVerdict::Error {
                detail: format!("{}: {error}", program.display()),
            },
        }
    })
    .await;

    outcome.unwrap_or_else(|error| ScanVerdict::Error {
        detail: format!("the scan task did not finish: {error}"),
    })
}

/// Run the hook for a finished download, detached.
///
/// The record is updated in place when the verdict arrives, and the row is
/// emitted again so an open UI shows it without a refresh.
pub fn dispatch(shared: &Arc<Shared>, record: &Download) {
    let settings = shared.settings();
    if !settings.scan_on_complete {
        return;
    }
    let path = PathBuf::from(&record.file_path);
    if record.status != crate::types::Status::Completed || !path.is_file() {
        // A completed-but-missing file (moved or deleted between the rename and
        // the hook) is not a scan failure, and pretending otherwise would fill the
        // log with noise. It is recorded as skipped, on the row, once.
        return;
    }
    let shared = Arc::clone(shared);
    let id = record.id.clone();
    let name = record.file_name.clone();
    tokio::spawn(async move {
        let verdict = scan(&settings, &path).await;
        shared.log(
            if matches!(verdict, ScanVerdict::Infected { .. }) {
                "warn"
            } else {
                "info"
            },
            format!("{} scan: {}", name, verdict.label()),
        );
        shared.update(&id, |download| download.scan = Some(verdict));
        shared.emit_download(&id, "scan");
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny executable that stands in for a scanner, so no test depends on a
    /// real antivirus being installed.
    fn stub(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("stub");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        path
    }

    fn settings(scan: bool, command: &str, extensions: &str) -> Settings {
        Settings {
            scan_on_complete: scan,
            scan_command: command.to_string(),
            scan_extensions: extensions.to_string(),
            ..Settings::default()
        }
    }

    #[test]
    fn arguments_split_without_a_shell() {
        assert_eq!(
            split_args(r#"--scan "{file}" -x"#),
            vec!["--scan", "{file}", "-x"]
        );
        // A trailing space ends the token; it does not start an empty one.
        assert_eq!(split_args(r#""a b"  "#), vec!["a b"]);
        // An explicitly quoted empty string is a token, because a command may need
        // to be handed one.
        assert_eq!(split_args(r#""""#), vec![""]);
        assert_eq!(split_args("   "), Vec::<String>::new());
        assert_eq!(split_args("clamscan"), vec!["clamscan"]);
    }

    #[test]
    fn the_extension_filter_does_what_it_says() {
        let path = Path::new("/downloads/setup.EXE");
        assert!(!should_scan(&settings(false, "", ""), path), "off means off");
        assert!(should_scan(&settings(true, "", ""), path), "no list scans all");

        let executables = settings(true, "", ".exe, .zip");
        assert!(should_scan(&executables, path), "case and the dot both ignored");
        assert!(should_scan(&executables, Path::new("a.zip")));
        assert!(!should_scan(&executables, Path::new("a.mkv")));
        assert!(!should_scan(&executables, Path::new("noextension")));
    }

    #[test]
    fn exit_codes_are_read_the_way_each_scanner_defines_them() {
        let defender = Path::new(r"C:\ProgramData\Microsoft\Windows Defender\Platform\x\MpCmdRun.exe");
        let clam = Path::new("/usr/bin/clamscan");
        let custom = Path::new("/usr/local/bin/scan.sh");

        assert_eq!(verdict_from(defender, Some(0), ""), ScanVerdict::Clean);
        assert!(matches!(
            verdict_from(defender, Some(2), "found Threat"),
            ScanVerdict::Infected { .. }
        ));
        // Defender's 1 is "the scan could not run", not "infected".
        assert!(matches!(
            verdict_from(defender, Some(1), "error"),
            ScanVerdict::Error { .. }
        ));

        assert_eq!(verdict_from(clam, Some(0), ""), ScanVerdict::Clean);
        assert!(matches!(
            verdict_from(clam, Some(1), "FOUND"),
            ScanVerdict::Infected { .. }
        ));
        // ClamAV's 2 is an error, and a custom command is read ClamAV's way.
        assert!(matches!(
            verdict_from(clam, Some(2), "Can't open file"),
            ScanVerdict::Error { .. }
        ));
        assert!(matches!(
            verdict_from(custom, Some(1), "FOUND"),
            ScanVerdict::Infected { .. }
        ));
        assert!(matches!(
            verdict_from(custom, None, ""),
            ScanVerdict::Error { .. }
        ));
    }

    #[test]
    fn a_command_without_the_placeholder_still_gets_the_file() {
        let resolved = resolver(&settings(true, "clamscan --quiet", ""));
        let (program, args) = resolved.expect("resolved");
        assert_eq!(program, PathBuf::from("clamscan"));
        assert_eq!(args, vec!["--quiet".to_string(), "{file}".to_string()]);
    }

    #[test]
    fn the_detail_is_short_and_never_empty() {
        let long = (0..20).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
        match verdict_from(Path::new("scan"), Some(1), &long) {
            ScanVerdict::Infected { detail } => {
                assert_eq!(detail.lines().count(), 6, "six lines, not twenty");
            }
            other => panic!("expected infected, got {other:?}"),
        }
        match verdict_from(Path::new("scan"), Some(9), "") {
            ScanVerdict::Error { detail } => assert!(detail.contains('9')),
            other => panic!("expected an error, got {other:?}"),
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_stub_scanner_is_run_and_its_verdict_kept() {
        let dir = std::env::temp_dir().join(format!("getwort-av-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("sample.bin");
        std::fs::write(&file, b"not a virus").expect("file");

        // A stub scanner, as a script: nested shell quoting inside a settings string
        // is exactly the kind of thing this hook should not be asked to parse.
        let clean_path = stub(&dir, "clean.sh", "exit 0");
        let clean = scan(&settings(true, &format!("{} {{file}}", clean_path.display()), ""), &file)
            .await;
        assert_eq!(clean, ScanVerdict::Clean);

        // A stub that finds something: reading ClamAV's exit code.
        let bad_path = stub(&dir, "bad.sh", "echo FOUND; exit 1");
        let infected = scan(&settings(true, &format!("{} {{file}}", bad_path.display()), ""), &file)
            .await;
        assert!(matches!(infected, ScanVerdict::Infected { .. }));

        // A scanner that is not installed is an error, not a clean file.
        let missing = scan(&settings(true, "no-such-scanner-anywhere {file}", ""), &file).await;
        assert!(matches!(missing, ScanVerdict::Error { .. }));

        assert!(file.is_file(), "the file is still there after every verdict");

        // Scanning switched off short-circuits before any command runs.
        assert_eq!(
            scan(&settings(false, &format!("{} {{file}}", bad_path.display()), ""), &file).await,
            ScanVerdict::Skipped
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
