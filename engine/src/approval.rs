//! The approval store behind SEC-08: explicit, single-use, expiring consent
//! bound to `(action, resource, argv-hash)`.
//!
//! An approval is a short-lived capability, not a setting. It is created by a
//! requester (the completion hook, an AutoPilot pipeline), surfaced to the
//! human through the UI, and consumed exactly once by a decision. Anything the
//! human cannot see does not run.
//!
//! Properties, in the order the matrix lists them (A1–A6 / §7):
//!
//! * **Explicit.** An approval names the exact `argv` that will exec, the
//!   environment it will see, the resource it acts on, and where the request
//!   came from. There is no "the user probably meant yes".
//! * **Bound.** `argv_hash` is computed over the argv *before* it is stored and
//!   recomputed at decision time; a mismatch refuses the action even if the
//!   record somehow survived tampering.
//! * **Single-use.** Deciding (approve or deny) removes the record. Replaying
//!   the same decision is refused because the record is gone.
//! * **Expiring.** Approvals live [`APPROVAL_TTL_MS`] (default 5 minutes, the
//!   matrix default). Expired records are swept on every access and reported,
//!   so a queued "allow?" cannot rot into a standing grant.
//! * **Capped.** At most [`APPROVAL_CAP`] pending approvals; beyond that, new
//!   requests are refused loudly instead of silently queueing forever.
//!
//! State is deliberately in-memory. A restart voids every pending approval
//! (fail closed) — never a reason to execute something.

/// How long an approval stays valid, per the authorization matrix §7.3.
pub const APPROVAL_TTL_MS: u64 = 5 * 60 * 1000;

/// Pending approvals kept at once. A hundred concurrent "may I run this?"
/// questions would already mean something is asking in a loop.
pub const APPROVAL_CAP: usize = 10;

/// What the human is asked to consent to. The full argv and environment travel
/// inside the record; only the display form reaches the wire.
#[derive(Clone, Debug, PartialEq)]
pub struct Approval {
    pub id: String,
    /// The action family. Only `exec` exists today (A5).
    pub action: String,
    /// The exact argument vector that will be exec'd — `argv[0]` is the program.
    pub argv: Vec<String>,
    /// Lowercase-hex SHA-256 over `argv`, joined by NUL bytes. Displayed short,
    /// verified in full at decision time.
    pub argv_hash: String,
    /// The environment the spawned process will see, in addition to inheriting
    /// the engine's own. Shown to the user; miniature hostage negotiations are
    /// not the goal, honesty is.
    pub env: Vec<(String, String)>,
    /// Human-readable statement of what this acts on
    /// ("finishes `report.pdf`", "pipeline “Invoices” on `march.pdf`").
    pub resource: String,
    /// Where the request came from (`on-complete-command`, `autopilot:Invoices`).
    pub source: String,
    pub created_ms: u64,
    pub expires_ms: u64,
}

impl Approval {
    pub fn new(
        id: String,
        action: String,
        argv: Vec<String>,
        argv_hash: String,
        env: Vec<(String, String)>,
        resource: String,
        source: String,
        now: u64,
    ) -> Self {
        Self {
            id,
            action,
            argv,
            argv_hash,
            env,
            resource,
            source,
            created_ms: now,
            expires_ms: now.saturating_add(APPROVAL_TTL_MS),
        }
    }

    pub fn is_expired(&self, now: u64) -> bool {
        now >= self.expires_ms
    }
}

/// In-memory pending approvals. Not persisted, not shared across processes:
/// consent does not survive the process that asked for it.
#[derive(Default)]
pub struct ApprovalStore {
    approvals: Vec<Approval>,
}
impl ApprovalStore {
    pub fn new() -> Self {
        Self {
            approvals: Vec::new(),
        }
    }

    /// Drop everything past its expiry and return the expired records so the
    /// caller can log them (`exec.expired`). Called on every access.
    pub fn sweep_expired(&mut self, now: u64) -> Vec<Approval> {
        let (expired, live): (Vec<Approval>, Vec<Approval>) =
            self.approvals.drain(..).partition(|a| a.is_expired(now));
        self.approvals = live;
        expired
    }

    /// Enqueue an approval for the human to decide. Refuses when the store is
    /// full — denied is loud, never a silent queue.
    pub fn request(&mut self, now: u64, approval: Approval) -> Result<&Approval, String> {
        self.sweep_expired(now);
        if self.approvals.len() >= APPROVAL_CAP {
            return Err(format!(
                "too many pending approvals ({APPROVAL_CAP}); resolve one before asking again"
            ));
        }
        self.approvals.push(approval);
        Ok(self.approvals.last().expect("just pushed"))
    }

    /// Unexpired pending approvals, oldest first. Callers sweep first.
    pub fn list(&self) -> &[Approval] {
        &self.approvals
    }

    /// Consume an approval by deciding yes. `rehash` recomputes the argv hash
    /// over the stored argv; a mismatch refuses the decision even though the
    /// record is consumed (fail closed, single use).
    pub fn approve(
        &mut self,
        now: u64,
        id: &str,
        rehash: impl FnOnce(&[String]) -> String,
    ) -> Result<Approval, String> {
        self.sweep_expired(now);
        let Some(index) = self.approvals.iter().position(|a| a.id == id) else {
            return Err("approval not found or already decided or expired".to_string());
        };
        let approval = self.approvals.remove(index);
        let recomputed = rehash(&approval.argv);
        if recomputed != approval.argv_hash {
            return Err(format!(
                "approval {id} refused: the command changed since it was shown (hash mismatch)"
            ));
        }
        Ok(approval)
    }

    /// Consume an approval by deciding no. Same single-use semantics; nothing
    /// executes.
    pub fn deny(&mut self, now: u64, id: &str) -> Result<Approval, String> {
        self.sweep_expired(now);
        let Some(index) = self.approvals.iter().position(|a| a.id == id) else {
            return Err("approval not found or already decided or expired".to_string());
        };
        Ok(self.approvals.remove(index))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sha(argv: &[String]) -> String {
        // Stand-in for the engine's SHA-256: deterministic and order-sensitive.
        argv.join("\u{0}")
    }

    fn approval(id: &str, argv: &[&str], now: u64) -> Approval {
        let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
        Approval::new(
            id.to_string(),
            "exec".to_string(),
            argv.clone(),
            sha(&argv),
            vec![("GETWORT_FILE".to_string(), "/tmp/x".to_string())],
            "resource".to_string(),
            "test".to_string(),
            now,
        )
    }

    #[test]
    fn request_then_approve_returns_the_bound_argv() {
        let mut store = ApprovalStore::new();
        store.request(1_000, approval("a", &["program", "--flag", "value"], 1_000)).unwrap();
        let done = store.approve(1_100, "a", sha).unwrap();
        assert_eq!(done.argv, ["program", "--flag", "value"]);
    }

    #[test]
    fn approving_twice_is_refused() {
        let mut store = ApprovalStore::new();
        store.request(1_000, approval("a", &["x"], 1_000)).unwrap();
        assert!(store.approve(1_100, "a", sha).is_ok());
        assert!(store.approve(1_200, "a", sha).is_err());
    }

    #[test]
    fn denying_then_approving_is_refused() {
        let mut store = ApprovalStore::new();
        store.request(1_000, approval("a", &["x"], 1_000)).unwrap();
        assert!(store.deny(1_100, "a").is_ok());
        assert!(store.approve(1_200, "a", sha).is_err());
    }

    #[test]
    fn a_tampered_argv_is_refused() {
        let mut store = ApprovalStore::new();
        let mut entry = approval("a", &["program", "safe"], 1_000);
        entry.argv = vec!["program".to_string(), "rm -rf /".to_string()]; // hash now stale
        store.request(1_000, entry).unwrap();
        assert!(store.approve(1_100, "a", sha).is_err());
        // The decision consumed the record: nothing left to replay either.
        assert!(store.approve(1_100, "a", sha).is_err());
    }

    #[test]
    fn expired_approvals_are_swept_and_refused() {
        let mut store = ApprovalStore::new();
        store.request(1_000, approval("a", &["x"], 1_000)).unwrap();
        let expired = store.sweep_expired(1_000 + APPROVAL_TTL_MS);
        assert_eq!(expired.len(), 1);
        assert!(store.approve(1_500 + APPROVAL_TTL_MS, "a", sha).is_err());
    }

    #[test]
    fn the_cap_refuses_loudly() {
        let mut store = ApprovalStore::new();
        for i in 0..APPROVAL_CAP {
            store
                .request(1_000, approval(&format!("id-{i}"), &["x"], 1_000))
                .unwrap();
        }
        let full = store.request(1_000, approval("one-too-many", &["x"], 1_000));
        assert!(full.is_err());
    }

    #[test]
    fn list_returns_only_unexpired() {
        let mut store = ApprovalStore::new();
        store.request(1_000, approval("a", &["x"], 1_000)).unwrap();
        store.sweep_expired(1_000 + APPROVAL_TTL_MS);
        assert!(store.list().is_empty());
    }
}
