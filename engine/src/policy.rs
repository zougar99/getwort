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
use std::path::{Component, Path, PathBuf};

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
                if ctx.principal == Principal::Unauthenticated {
                    return Verdict::Deny {
                        reason: "a download may not start without a principal",
                    };
                }
                if ctx.automation_rule_ok {
                    // Only reachable via a user-authored rule the runner marked;
                    // the matrix records it as decidedBy=user.
                    return Verdict::Allow {
                        decided_by: "user",
                    };
                }
                Verdict::RequireApproval {
                    reason: "turning a record into bytes is a decision (matrix A2)",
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

enum WithinRoots {
    /// `approvedDownloadRoots` is empty — the confinement gate is not armed.
    GateOff,
    Inside,
    Outside,
}

/// Lexically normalize (`.`, `..` without touching the filesystem) and decide
/// whether `candidate` sits inside one of `roots`.
fn within_roots(candidate: &Path, roots: &[String]) -> WithinRoots {
    if roots.is_empty() {
        return WithinRoots::GateOff;
    }
    if candidate.as_os_str().is_empty() || candidate.as_os_str().as_encoded_bytes().contains(&0) {
        return WithinRoots::Outside;
    }
    let Some(candidate) = lexically_normalize(candidate) else {
        return WithinRoots::Outside;
    };
    for root in roots {
        let root_path = Path::new(root);
        if !root_path.is_absolute() {
            // A relative root can never confine anything; refusing is safer
            // than silently ignoring it.
            continue;
        }
        let Some(root) = lexically_normalize(root_path) else {
            continue;
        };
        if candidate == root || candidate.starts_with(&root) {
            return WithinRoots::Inside;
        }
    }
    WithinRoots::Outside
}

/// Resolve `.` and `..` without touching the filesystem. `None` when the path
/// tries to climb above its prefix (which absolute paths here never should).
fn lexically_normalize(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => out.push(prefix.as_os_str()),
            Component::RootDir => out.push(Path::new("/")),
            Component::CurDir => {}
            Component::Normal(part) => {
                if part.as_encoded_bytes().contains(&0) {
                    return None;
                }
                out.push(part)
            }
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
        }
    }
    Some(out)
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
        let roots = roots(&["/srv/downloads"]);
        for candidate in ["/srv/downloads", "/srv/downloads/a/b", "/srv/downloads/./a", "/srv/downloads/a/../b"] {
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
