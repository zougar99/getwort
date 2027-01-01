//! R-14 — the authorization matrix, as one decision function.
//!
//! `docs/audit/GETWORT-AUTHORIZATION-MATRIX.md` defines six actions, one per
//! entry point, with one rule underneath all of them: **no entry point may be a
//! shortcut.** Until this module existed, the rules lived (or didn't) in
//! individual call sites — which is how an unauthenticated `PATCH
//! /api/settings` can arm `onCompleteCommand` and have the engine later run it
//! (F-20). This module is the single `Policy::decide` the matrix calls for; it
//! does not implement every cell of the matrix yet, and the honest status of
//! each action is in the table below and in `STAGE1-SEC-REGISTER.md`.
//!
//! | Action | decide() | Enforced today |
//! |---|---|---|
//! | A1 Capture | ✅ verdict | ✗ unenforced (capture is a request, not a start; gate-held) |
//! | A2 Start   | ✅ verdict | ✗ unenforced by `defaults to start:true` (P7-style gate; matrix flip pending) |
//! | A3 Destination | ✅ verdict | ✅ **enforced** in `POST /api/downloads` and `POST /api/open` when `approvedDownloadRoots` is armed |
//! | A4 Open (folder) | ✅ verdict | ✅ **enforced** under the same gate; URL targets keep the scheme allowlist |
//! | A5 Execute | ✅ verdict | ✅ always `RequireApproval` — the argv-hash-bound approval store executes or nothing does |
//! | A6 Native install | ✅ verdict | ✗ unenforced (authenticated caller only; gesture-token binding recorded as residual) |
//!
//! The gate for A3/A4 is **not armed by default**: `approvedDownloadRoots`
//! empty means "no confinement", exactly like `authRequired` ships false until
//! its compatibility matrix passes. Arming it is an authenticated settings
//! write; nothing in this module weakens any existing check.
//!
//! Two failure philosophies, deliberately different:
//!
//! * **Deny is for a caller we know broke a rule** (outside the roots, unknown
//!   action, automation originating a capture) — a 403, logged, not served.
//! * **RequireApproval is for a legal action with no standing grant** (executing
//!   a command, installing native host) — the answer is "not yet", and the only
//!   path forward is a human decision on exactly this argv.

use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Principal {
    /// The caller presented a credential, or mandatory auth is off (a trusted
    /// local UI on a loopback install — the documented legacy default).
    User,
    /// Automation (a pipeline, a webhook, the scheduler). May request; never decides.
    Automation,
    /// Nobody presented anything. Only reachable where the API gate is off or
    /// the action is explicitly allowed pre-auth; denied everywhere else.
    Unauthenticated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// A1 — create a pending download record (extension/browser capture).
    Capture,
    /// A2 — turn a record into bytes on disk.
    Start,
    /// A3 — change where the bytes land (`dir`).
    RetargetDir,
    /// A4 — hand a folder path to the OS handler.
    OpenPath,
    /// A5 — run a command the user may not have thought about anymore.
    ExecuteCommand,
    /// A6 — write a native-messaging host manifest (needs a human at the UI).
    NativeInstall,
}

pub struct Context<'a> {
    pub principal: Principal,
    /// The resource the action names (a download id, a path, a pipeline name…),
    /// used only for logging/diagnostics.
    pub resource: &'a str,
    /// A3/A4 only: the destination being asked for.
    pub destination: Option<&'a Path>,
    /// The approved roots for A3/A4 (from settings, persisted; empty = gate off).
    pub approved_roots: &'a [String],
    /// A2/A5 only: the caller asserts a user-authored rule covers this run.
    /// Never settable by the unauthenticated path — it is threaded from the
    /// pipeline runner, not from HTTP.
    pub automation_rule_ok: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Verdict {
    Allow { decided_by: &'static str },
    RequireApproval { reason: &'static str },
    Deny { reason: &'static str },
}

pub struct Policy;

impl Policy {
    pub fn decide(action: Action, ctx: &Context<'_>) -> Verdict {
        match action {
            Action::Capture => match ctx.principal {
                // Capture is a request, not a start — but automation may not
                // originate one even so (matrix A1, "forbidden").
                Principal::User => Verdict::Allow {
                    decided_by: "user",
                },
                Principal::Automation | Principal::Unauthenticated => Verdict::Deny {
                    reason: "automation cannot originate a capture",
                },
            },
            Action::Start => {
                // The boundary check runs at `Shared::add` — every start flows
                // through it. The human's click on "Download" (or the capture
                // → queue gesture) *is* the dialog for an interactive caller;
                // a bearer-holding caller is indistinguishable from the user
                // at the HTTP boundary, and that credential is the consent
                // signal by design (P7). Automation may start only through a
                // user-authored rule; anything else is refused, loudly.
                match ctx.principal {
                    Principal::Unauthenticated => Verdict::Deny {
                        reason: "a download may not start without a principal",
                    },
                    Principal::User => Verdict::Allow {
                        decided_by: "user",
                    },
                    Principal::Automation => {
                        if ctx.automation_rule_ok {
                            Verdict::Allow {
                                decided_by: "user", // a user-authored rule — recorded as user consent (matrix §A2)
                            }
                        } else {
                            Verdict::RequireApproval {
                                reason: "automation may start a download only through a user-authored rule",
                            }
                        }
                    }
                }
            }
            Action::RetargetDir => match ctx.destination {
                None => Verdict::Deny {
                    reason: "no destination was asked for",
                },
                Some(destination) => {
                    if ctx.principal == Principal::Unauthenticated {
                        return Verdict::Deny {
                            reason: "an unauthenticated caller may not retarget a download",
                        };
                    }
                    match within_roots(destination, ctx.approved_roots) {
                        WithinRoots::GateOff => Verdict::Allow {
                            decided_by: "gate-open", // approvedDownloadRoots not armed (P7-style)
                        },
                        WithinRoots::Inside => Verdict::Allow {
                            decided_by: "user",
                        },
                        WithinRoots::Outside => Verdict::Deny {
                            reason: "destination is outside the approved roots",
                        },
                    }
                }
            },
            Action::OpenPath => match ctx.destination {
                None => Verdict::Deny {
                    reason: "no path was asked for",
                },
                Some(destination) => {
                    if ctx.principal == Principal::Unauthenticated {
                        return Verdict::Deny {
                            reason: "an unauthenticated caller may not open a path",
                        };
                    }
                    match within_roots(destination, ctx.approved_roots) {
                        WithinRoots::GateOff => Verdict::Allow {
                            decided_by: "gate-open",
                        },
                        WithinRoots::Inside => Verdict::Allow {
                            decided_by: "user",
                        },
                        WithinRoots::Outside => Verdict::Deny {
                            reason: "path is outside the approved roots",
                        },
                    }
                }
            },
            // A5: never allowed outright. There is no standing grant, ever;
            // the only exit is the argv-hash-bound approval store.
            Action::ExecuteCommand => Verdict::RequireApproval {
                reason: "a command runs only after a human decision on this exact argv",
            },
            Action::NativeInstall => match ctx.principal {
                Principal::User => Verdict::Allow {
                    decided_by: "user",
                },
                Principal::Automation | Principal::Unauthenticated => Verdict::Deny {
                    reason: "native-host registration is a user gesture, never automation",
                },
            },
        }
    }
}

/// Filesystem-aware destination check — the heart of SEC-05/SEC-09.
///
/// The earlier lexical check refused `..` but was blind to symlinks: an
/// approved root containing a symlink to `/etc` turned "inside the root" into
/// "anywhere the symlink pointed". This version resolves the candidate the
/// way the kernel does — component by component, left to right, collapsing
/// each existing prefix with `canonicalize` (which resolves symlinks *and*
/// Windows junctions) and applying `..` to the *resolved* path rather than
/// the lexical one. That ordering is what keeps `root/link/../x` honest:
/// the `..` pops whatever `link` actually resolved to.
///
/// `ParentDir` never erases anything past the candidate's own prefix, and a
/// dangling symlink fails the per-component canonicalize and is carried as a
/// literal component — the OS will refuse to create below it.
///
/// Residual, documented: this resolves at check time, not at open time — a
/// TOCTOU window remains between a canonicalize and the eventual `open()`.
/// Closing it fully means openat2/RESOLVE_BENEATH-style handles on Linux or
/// opening-by-handle on Windows; no userspace string check closes it.
///
/// `GateOpen` when `roots` is empty (the documented disarmed gate),
/// `Inside(path)` with the resolved path otherwise, `Outside` when anything
/// about the candidate fails — including relative paths and NUL bytes.
pub enum Confinement {
    /// The gate is not armed (`approvedDownloadRoots` empty).
    GateOpen,
    /// The destination resolves inside an approved root. Carries the
    /// filesystem-resolved path (the tail components are lexical).
    Inside(PathBuf),
    Outside,
}

pub fn confine(candidate: &Path, roots: &[String]) -> Confinement {
    if roots.is_empty() {
        return Confinement::GateOpen;
    }
    let raw = candidate.as_os_str();
    if raw.is_empty() || raw.as_encoded_bytes().contains(&0) {
        return Confinement::Outside;
    }
    if !candidate.is_absolute() {
        // Approved roots are absolute; a relative candidate has no meaning
        // against them and must not be silently allowed.
        return Confinement::Outside;
    }
    let resolved = match resolve_kernel_style(candidate) {
        Some(resolved) => resolved,
        None => return Confinement::Outside,
    };
    for root in roots {
        let canonical_root = match resolve_kernel_style(Path::new(root)) {
            Some(canonical) => canonical,
            None => continue,
        };
        if path_within(&resolved, &canonical_root) {
            return Confinement::Inside(resolved);
        }
    }
    Confinement::Outside
}

/// Resolve an absolute path the way the kernel resolves it: components left
/// to right, each existing prefix collapsed through `canonicalize` (resolving
/// symlinks and Windows junctions), `..` applied to the *resolved* prefix,
/// `.` skipped. Non-existent components are carried literally — they cannot
/// be symlinks yet, and the OS will refuse to create below a dangling one.
/// Returns `None` only when even the root/prefix cannot be honored.
fn resolve_kernel_style(candidate: &Path) -> Option<PathBuf> {
    let mut resolved = PathBuf::new();
    for component in candidate.components() {
        match component {
            std::path::Component::Prefix(prefix) => {
                resolved = PathBuf::from(prefix.as_os_str());
                continue;
            }
            std::path::Component::RootDir => {
                resolved.push(component.as_os_str());
            }
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !resolved.pop() {
                    return None;
                }
            }
            std::path::Component::Normal(name) => {
                resolved.push(name);
            }
        }
        // Collapse symlinks in the prefix just built. A component that does
        // not exist fails canonicalize and stays literal, which is exactly
        // the property needed for not-yet-created tails.
        if let Ok(canonical) = std::fs::canonicalize(&resolved) {
            resolved = canonical;
        }
    }
    Some(resolved)
}

#[cfg(not(windows))]
fn path_within(candidate: &Path, root: &Path) -> bool {
    candidate == root || candidate.starts_with(root)
}

/// Windows: the comparison is component-wise and case-insensitive. `Path`
/// equality comparison in std would be byte-based on the components, which
/// gets `C:\X` vs `c:\x` wrong in the one dimension that matters here.
#[cfg(windows)]
fn path_within(candidate: &Path, root: &Path) -> bool {
    let mut candidate = candidate.components();
    for root_component in root.components() {
        let Some(actual) = candidate.next() else {
            return false;
        };
        let a = actual.as_os_str().to_string_lossy().to_lowercase();
        let b = root_component.as_os_str().to_string_lossy().to_lowercase();
        if a != b {
            return false;
        }
    }
    true
}

enum WithinRoots {
    /// `approvedDownloadRoots` is empty — the confinement gate is not armed.
    GateOff,
    Inside,
    Outside,
}

/// Decide whether `candidate` sits inside one of `roots`. Thin wrapper over
/// [`confine`] so `decide` keeps its small two-way answer.
fn within_roots(candidate: &Path, roots: &[String]) -> WithinRoots {
    match confine(candidate, roots) {
        Confinement::GateOpen => WithinRoots::GateOff,
        Confinement::Inside(_) => WithinRoots::Inside,
        Confinement::Outside => WithinRoots::Outside,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx<'a>(
        principal: Principal,
        destination: Option<&'a Path>,
        roots: &'a [String],
    ) -> Context<'a> {
        Context {
            principal,
            resource: "test",
            destination,
            approved_roots: roots,
            automation_rule_ok: false,
        }
    }

    fn roots(list: &[&str]) -> Vec<String> {
        list.iter().map(|root| root.to_string()).collect()
    }

    #[test]
    fn the_gate_off_is_explicit_not_silent() {
        let verdict = Policy::decide(
            Action::RetargetDir,
            &ctx(Principal::User, Some(Path::new("/anywhere")), &[]),
        );
        assert_eq!(verdict, Verdict::Allow { decided_by: "gate-open" });
    }

    #[test]
    fn inside_a_root_and_its_subdirs_is_allowed() {
        // The confinement compares against platform-absolute paths: on Windows
        // `/srv/downloads` has a root but no drive prefix, so it is not absolute
        // there and is refused by design (the tests for those candidates live in
        // `outside_a_root_is_denied...`). This test needs the platform's own
        // absolute-path spelling of the same layout.
        #[cfg(not(windows))]
        let (root, candidates) = (
            "/srv/downloads",
            [
                "/srv/downloads",
                "/srv/downloads/a/b",
                "/srv/downloads/./a",
                "/srv/downloads/a/../b",
            ],
        );
        #[cfg(windows)]
        let (root, candidates) = (
            r"C:\srv\downloads",
            [
                r"C:\srv\downloads",
                r"C:\srv\downloads\a\b",
                r"C:\srv\downloads\.\a",
                r"C:\srv\downloads\a\..\b",
            ],
        );
        let roots = roots(&[root]);
        for candidate in candidates {
            let verdict = Policy::decide(
                Action::RetargetDir,
                &ctx(Principal::User, Some(Path::new(candidate)), &roots),
            );
            assert_eq!(verdict, Verdict::Allow { decided_by: "user" }, "{candidate}");
        }
    }

    #[test]
    fn outside_a_root_is_denied_and_cannot_escape_with_dots() {
        let roots = roots(&["/srv/downloads"]);
        for candidate in [
            "/etc/passwd",
            "/srv/downloads/../escape",
            "/srv/downloadsfoo",
            "/srv",
        ] {
            let verdict = Policy::decide(
                Action::RetargetDir,
                &ctx(Principal::User, Some(Path::new(candidate)), &roots),
            );
            assert_eq!(
                verdict,
                Verdict::Deny { reason: "destination is outside the approved roots" },
                "{candidate}"
            );
        }
    }

    #[test]
    fn a_relative_root_never_confines_and_never_panics() {
        let roots = roots(&["relative/dir"]);
        let verdict = Policy::decide(
            Action::RetargetDir,
            &ctx(Principal::User, Some(Path::new("/anything/at/all")), &roots),
        );
        assert_eq!(
            verdict,
            Verdict::Deny { reason: "destination is outside the approved roots" }
        );
    }

    #[test]
    fn nul_bytes_are_outside_because_they_are_unparseable() {
        let roots = roots(&["/srv/downloads"]);
        let candidate = Path::new("/srv/downloads/a\0b");
        let verdict = Policy::decide(
            Action::RetargetDir,
            &ctx(Principal::User, Some(candidate), &roots),
        );
        assert!(matches!(verdict, Verdict::Deny { .. }));
    }

    #[test]
    fn automation_cannot_capture_and_nobody_is_never_allowed() {
        let roots = roots(&[]);
        assert_eq!(
            Policy::decide(Action::Capture, &ctx(Principal::Automation, None, &roots)),
            Verdict::Deny { reason: "automation cannot originate a capture" }
        );
        assert_eq!(
            Policy::decide(Action::NativeInstall, &ctx(Principal::Unauthenticated, None, &roots)),
            Verdict::Deny { reason: "native-host registration is a user gesture, never automation" }
        );
        assert_eq!(
            Policy::decide(Action::RetargetDir, &ctx(Principal::Unauthenticated, Some(Path::new("/x")), &roots)),
            Verdict::Deny { reason: "an unauthenticated caller may not retarget a download" }
        );
    }

    #[test]
    fn an_interactive_start_is_allowed_automation_needs_a_rule() {
        let roots = roots(&[]);
        assert_eq!(
            Policy::decide(Action::Start, &ctx(Principal::User, None, &roots)),
            Verdict::Allow { decided_by: "user" }
        );
        assert_eq!(
            Policy::decide(Action::Start, &ctx(Principal::Unauthenticated, None, &roots)),
            Verdict::Deny { reason: "a download may not start without a principal" }
        );
        let ctx_auto = Context {
            principal: Principal::Automation,
            resource: "watcher",
            destination: None,
            approved_roots: &roots,
            automation_rule_ok: false,
        };
        assert!(matches!(
            Policy::decide(Action::Start, &ctx_auto),
            Verdict::RequireApproval { .. }
        ));
        let ctx_ruled = Context { automation_rule_ok: true, ..ctx_auto };
        assert_eq!(
            Policy::decide(Action::Start, &ctx_ruled),
            Verdict::Allow { decided_by: "user" }
        );
    }

    #[cfg(unix)]
    #[test]
    fn confine_resolves_symlinks_not_just_lexically() {
        use std::os::unix::fs as unix_fs;
        let base = std::env::temp_dir().join(format!(
            "getwort-confine-{}-{}",
            std::process::id(),
            crate::util::now_ms()
        ));
        let inside = base.join("inside");
        let outside = base.join("outside");
        let evil = inside.join("doorway");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        unix_fs::symlink(&outside, &evil).unwrap();
        let roots = roots(&[inside.to_str().unwrap()]);

        // The symlink lives inside the root and points outside: refused.
        let verdict = Policy::decide(
            Action::RetargetDir,
            &ctx(Principal::User, Some(&evil.join("file.bin")), &roots),
        );
        assert_eq!(
            verdict,
            Verdict::Deny { reason: "destination is outside the approved roots" }
        );

        // A plain path inside the root (even through '.') still works.
        let verdict = Policy::decide(
            Action::RetargetDir,
            &ctx(Principal::User, Some(&inside.join("sub/../file.bin")), &roots),
        );
        assert_eq!(verdict, Verdict::Allow { decided_by: "user" });

        // A dangling symlink is not a way out either: it fails exists() and
        // the OS will refuse to create below it.
        let dangling = inside.join("dangling");
        unix_fs::symlink(base.join("does-not-exist"), &dangling).unwrap();
        let verdict = Policy::decide(
            Action::RetargetDir,
            &ctx(Principal::User, Some(&dangling.join("file.bin")), &roots),
        );
        assert_eq!(verdict, Verdict::Allow { decided_by: "user" }); // resolved path stays inside the root

        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn confine_walks_up_to_the_deepest_existing_ancestor() {
        use std::os::unix::fs as unix_fs;
        let base = std::env::temp_dir().join(format!(
            "getwort-confine2-{}-{}",
            std::process::id(),
            crate::util::now_ms()
        ));
        let root = base.join("root");
        let outside = base.join("outside");
        let link = root.join("sub");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        unix_fs::symlink(&outside, &link).unwrap();
        // root/sub/a/b/c must be caught via the symlink at `sub`.
        let roots = roots(&[root.to_str().unwrap()]);
        let verdict = Policy::decide(
            Action::RetargetDir,
            &ctx(Principal::User, Some(&root.join("sub/a/b/c")), &roots),
        );
        assert_eq!(
            verdict,
            Verdict::Deny { reason: "destination is outside the approved roots" }
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_root_that_does_not_exist_never_confines_anything() {
        let roots = roots(&["/definitely/not/a/real/dir-getwort-test"]);
        let verdict = Policy::decide(
            Action::RetargetDir,
            &ctx(Principal::User, Some(Path::new("/etc/passwd")), &roots),
        );
        assert_eq!(
            verdict,
            Verdict::Deny { reason: "destination is outside the approved roots" }
        );
    }

    #[test]
    fn execution_is_never_allowed_outright() {
        let roots = roots(&[]);
        for principal in [Principal::User, Principal::Automation, Principal::Unauthenticated] {
            assert_eq!(
                Policy::decide(Action::ExecuteCommand, &ctx(principal, None, &roots)),
                Verdict::RequireApproval {
                    reason: "a command runs only after a human decision on this exact argv"
                }
            );
        }
    }
}
