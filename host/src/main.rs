//! The native messaging host: what a browser starts when an extension calls
//! `chrome.runtime.connectNative("com.getwort.host")`.
//!
//! It is its own crate and its own executable on purpose. Until now this was a
//! flag on `getwort-server` (`--native-messaging`), which meant the program the
//! browser launched was *also* the REST server, the embedded UI host and the CLI
//! — so a manifest could point at anything, and "the host is installed" and "the
//! server is installed" were the same claim. Now:
//!
//! * the browser launches `getwort-host`, which does one thing: speak the native
//!   messaging protocol (4-byte little-endian length, then JSON) on stdin/stdout;
//! * the host finds the running engine (or starts the app), proxies `/api/…` over
//!   loopback, and supplies the bearer token **itself** from the `0600` token
//!   file — so an extension needs neither a port nor a pairing code;
//! * registration is the host's job too: `--install-native-host` writes the
//!   manifests and the Windows registry keys, `--uninstall-native-host` removes
//!   them, `--doctor` explains what is broken.
//!
//! The protocol code lives in `getwort_engine::native` because the engine's tests
//! cover it and the desktop app needs the same manifest writer. This binary is
//! the entry point, not a second implementation.

use std::process::ExitCode;

/// What this process was asked to do.
#[derive(Debug, PartialEq, Eq)]
enum Mode {
    /// Speak the native messaging protocol on stdin/stdout.
    Stdio,
    Install(String),
    Uninstall,
    Doctor,
    /// Nothing we understand: print the usage and fail.
    Unknown(String),
}

/// Decide from the argument list alone, because a browser decides it for us.
///
/// A browser does not launch the host with no arguments. Chromium passes the
/// caller's origin — `chrome-extension://<id>/` — and Firefox passes the manifest
/// path followed by a window handle. Both are positional, and treating one as a
/// typo made the host print its usage and exit 2: the browser then reports
/// "Native host has exited", which is exactly what the first real browser run
/// said. Anything that is not one of our own `--switches` means "run the pipe".
fn classify(args: &[String]) -> Mode {
    let Some(first) = args.first() else {
        return Mode::Stdio;
    };
    match first.as_str() {
        "--install-native-host" => Mode::Install(args.get(1).cloned().unwrap_or_default()),
        "--uninstall-native-host" => Mode::Uninstall,
        "--doctor" => Mode::Doctor,
        "--native-messaging" => Mode::Stdio,
        // The browser's own calling convention, and anything else positional.
        other if !other.starts_with("--") => Mode::Stdio,
        other => Mode::Unknown(other.to_string()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Said out loud, on stdout's sibling, because a browser owns this process's
    // stderr and *does* forward it to its own log: "the extension does nothing"
    // with this line in the log at least says whether the host ran at all, with
    // what arguments, and where it thinks its data directory is.
    eprintln!(
        "getwort-host {} pid={} argv={:?} data_dir={} engine_env={:?}",
        env!("CARGO_PKG_VERSION"),
        std::process::id(),
        args,
        getwort_engine::config::data_dir().display(),
        std::env::var("GETWORT_DATA_DIR").ok(),
    );
    let mode = classify(&args);

    let result = match mode {
        Mode::Stdio => getwort_engine::native::run_stdio(),
        Mode::Install(extension_id) => {
            getwort_engine::native::install(&extension_id).and_then(|report| {
                println!("  {} manifest(s) written for {}", report.written.len(), report.host);
                println!("  host binary {}", report.binary);
                println!("  Firefox matches the add-on id: {}", report.firefox_id);
                for path in &report.written {
                    println!("  · {path}");
                }
                for failure in &report.failed {
                    eprintln!("  ! {failure}");
                }
                if report.failed.is_empty() {
                    println!("  restart the browser to pick the host up");
                    Ok(())
                } else {
                    // Half an install is not an install. An exit code of 0 here
                    // told the installer (and CI) that everything was fine while a
                    // browser could not reach the host at all.
                    Err(anyhow::anyhow!(
                        "{} of {} steps failed — the host is only registered for the browsers listed above",
                        report.failed.len(),
                        report.written.len() + report.failed.len()
                    ))
                }
            })
        }
        Mode::Uninstall => getwort_engine::native::uninstall().and_then(|report| {
            println!("  {} manifest(s) removed", report.removed.len());
            for path in &report.removed {
                println!("  · {path}");
            }
            for failure in &report.failed {
                eprintln!("  ! {failure}");
            }
            if report.failed.is_empty() {
                Ok(())
            } else {
                Err(anyhow::anyhow!("{} step(s) failed", report.failed.len()))
            }
        }),
        Mode::Doctor => {
            print_doctor();
            Ok(())
        }
        Mode::Unknown(other) => {
            eprintln!(
                "unknown option {other}\n  getwort-host                       (what the browser launches)\n  getwort-host --install-native-host [id]\n  getwort-host --uninstall-native-host\n  getwort-host --doctor"
            );
            return ExitCode::from(2);
        }
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// One command, one report, no logs to read: every link in the chain the
/// extension needs, in the order it breaks.
fn print_doctor() {
    let status = getwort_engine::native::status();
    println!("GetWort host {}", env!("CARGO_PKG_VERSION"));
    println!("  host        {}", status.host);
    println!(
        "  binary      {}",
        status
            .binary
            .as_deref()
            .map(|path| path.to_string_lossy().to_string())
            .unwrap_or_else(|| "not found — run the installer or set GETWORT_HOST_BIN".to_string())
    );
    println!("  firefox id  {}", status.firefox_id);
    println!(
        "  app         {}",
        status.app.as_deref().unwrap_or("not found — the host cannot start it")
    );
    println!(
        "  listening   {}",
        status
            .listening
            .map(|port| format!("127.0.0.1:{port}"))
            .unwrap_or_else(|| "nothing — the app is not running".to_string())
    );
    println!(
        "  manifests   {} of {} written",
        status.installed.len(),
        status.manifests.len()
    );
    for problem in &status.problems {
        println!("  ! {problem}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|value| value.to_string()).collect()
    }

    #[test]
    fn a_browser_launches_the_host_with_arguments() {
        // The bug this pins: Chromium passes the caller's origin, Firefox passes a
        // manifest path. Both were read as a typo, so the host printed its usage
        // and exited 2 - and the browser said "Native host has exited" before a
        // single frame was exchanged. A real browser run found it; this keeps it
        // found.
        assert_eq!(
            classify(&args(&["chrome-extension://elejdlbdkkmokmoppaegakokkejkkgbb/"])),
            Mode::Stdio
        );
        assert_eq!(
            classify(&args(&[
                "/home/user/.mozilla/native-messaging-hosts/com.getwort.host.json",
                "12582912"
            ])),
            Mode::Stdio
        );
        assert_eq!(classify(&[]), Mode::Stdio);
    }

    #[test]
    fn our_own_switches_still_mean_what_they_say() {
        assert_eq!(classify(&args(&["--native-messaging"])), Mode::Stdio);
        assert_eq!(classify(&args(&["--doctor"])), Mode::Doctor);
        assert_eq!(classify(&args(&["--uninstall-native-host"])), Mode::Uninstall);
        assert_eq!(
            classify(&args(&["--install-native-host", "abcdefghijklmnopabcdefghijklmnop"])),
            Mode::Install("abcdefghijklmnopabcdefghijklmnop".to_string())
        );
        assert_eq!(
            classify(&args(&["--install-native-host"])),
            Mode::Install(String::new())
        );
        assert_eq!(
            classify(&args(&["--wat"])),
            Mode::Unknown("--wat".to_string())
        );
    }
}
