//! Per-host connection accounting.
//!
//! `reqwest` keeps its own idle-connection pool but has no notion of "at most N
//! sockets to one host", and a download manager with 8 connections per file and
//! three files running will happily open 24 to the same server — the fastest way
//! to get throttled or blocked. Every worker therefore takes a permit for the
//! host it is about to talk to and gives it back when the request is over.
//!
//! Two limits combine:
//!
//! * the **configured** cap (`maxPerHost`, 0 = unlimited), and
//! * a **learned** cap: when a host refuses a connection (connection reset,
//!   429, 503) while N sockets are open, we remember `N - 1` for that host and
//!   stay under it for a while. A server that quietly tolerates only four
//!   connections teaches us that once instead of being hammered on every run.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::Notify;

/// How long a learned limit stays in force.
pub const LEARNED_TTL: Duration = Duration::from_secs(30 * 60);

/// A `Retry-After` longer than this is clamped: five minutes is already a lot.
pub const MAX_PARK: Duration = Duration::from_secs(300);

/// Clean requests a host must answer before we probe upward by one socket.
pub const PROBE_AFTER: u32 = 12;

/// ...and how long to wait between two upward probes.
pub const PROBE_INTERVAL: Duration = Duration::from_secs(60);

/// `usize::MAX` means "no cap".
const UNLIMITED: usize = usize::MAX;

#[derive(Debug, Default, Clone, Copy)]
struct Entry {
    /// Connections the host refused to accept at once, and when we learned it.
    learned: Option<(usize, Instant)>,
    /// Permits currently handed out for this host.
    active: usize,
    /// The host asked us to come back later (`Retry-After`).
    parked_until: Option<Instant>,
    /// Requests answered without a refusal since the limit last moved — the
    /// "additive increase" half of the loop.
    clean: u32,
    /// When the learned limit was last raised (None = never since learning).
    raised_at: Option<Instant>,
}

#[derive(Debug)]
pub struct HostLimits {
    inner: Mutex<HashMap<String, Entry>>,
    changed: Notify,
    cap: AtomicUsize,
    /// Permits handed out over the lifetime of the process (diagnostics/tests).
    granted: AtomicUsize,
    /// Times we made a worker wait for a slot (diagnostics/tests).
    waits: AtomicUsize,
}

/// What one host looks like right now, for `/api/hosts` and the UI.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostBudget {
    pub host: String,
    /// Sockets held (or waited for) right now.
    pub active: usize,
    /// Limit actually in force (`None` = unlimited).
    pub limit: Option<usize>,
    /// Limit learned from this host, if any, and how old it is in seconds.
    pub learned: Option<usize>,
    pub learned_seconds: Option<u64>,
    /// Seconds left before the host accepts connections again (`Retry-After`).
    pub parked_seconds: Option<u64>,
    /// Clean requests towards the next upward probe.
    pub clean: u32,
    /// Seconds since the learned limit was last raised.
    pub raised_seconds: Option<u64>,
    /// Clean requests needed for the next probe (`PROBE_AFTER`).
    pub probe_after: u32,
}

/// One connection slot for a host; released on drop.
#[derive(Debug)]
pub struct HostPermit {
    limits: Arc<HostLimits>,
    host: String,
}

impl Drop for HostPermit {
    fn drop(&mut self) {
        {
            let mut table = self.limits.inner.lock().expect("host limit lock");
            if let Some(entry) = table.get_mut(&self.host) {
                entry.active = entry.active.saturating_sub(1);
            }
        }
        self.limits.changed.notify_waiters();
    }
}

impl HostLimits {
    pub fn new(cap: u32) -> Arc<Self> {
        let limits = Arc::new(Self {
            inner: Mutex::new(HashMap::new()),
            changed: Notify::new(),
            cap: AtomicUsize::new(UNLIMITED),
            granted: AtomicUsize::new(0),
            waits: AtomicUsize::new(0),
        });
        limits.set_cap(cap);
        limits
    }

    /// `0` clears the cap.
    pub fn set_cap(&self, cap: u32) {
        let value = if cap == 0 { UNLIMITED } else { cap as usize };
        self.cap.store(value, Ordering::Release);
        self.changed.notify_waiters();
    }

    fn configured_cap(&self) -> usize {
        self.cap.load(Ordering::Acquire)
    }

    fn effective_limit(&self, entry: &Entry) -> usize {
        let learned = entry
            .learned
            .filter(|(_, at)| at.elapsed() < LEARNED_TTL)
            .map(|(connections, _)| connections)
            .unwrap_or(UNLIMITED);
        learned.min(self.configured_cap())
    }

    /// Current limit for `host` (`None` = unlimited).
    pub fn limit_for(&self, host: &str) -> Option<usize> {
        let table = self.inner.lock().expect("host limit lock");
        let limit = table
            .get(host)
            .map(|entry| self.effective_limit(entry))
            .unwrap_or_else(|| self.configured_cap());
        (limit != UNLIMITED).then_some(limit)
    }

    /// Wait until a connection to `host` is allowed, then hold the slot.
    pub async fn acquire(self: &Arc<Self>, host: &str) -> HostPermit {
        loop {
            // Registering before the check is what makes a release between the
            // check and the wait impossible to miss.
            let notified = self.changed.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            let mut granted = false;
            let mut parked_for: Option<Duration> = None;
            {
                let mut table = self.inner.lock().expect("host limit lock");
                let entry = table.entry(host.to_string()).or_default();
                let limit = self.effective_limit(entry);
                let parked = entry
                    .parked_until
                    .and_then(|until| until.checked_duration_since(Instant::now()));
                match parked {
                    // `Retry-After` wins over an empty slot: the host said no.
                    Some(left) => parked_for = Some(left),
                    None => {
                        if entry.active < limit {
                            entry.active += 1;
                            granted = true;
                        }
                    }
                }
            }
            if granted {
                self.granted.fetch_add(1, Ordering::Relaxed);
                return HostPermit {
                    limits: self.clone(),
                    host: host.to_string(),
                };
            }

            self.waits.fetch_add(1, Ordering::Relaxed);
            match parked_for {
                Some(left) => {
                    // Wake up when the parking expires, but a release can also
                    // shorten the wait: whichever comes first.
                    tokio::select! {
                        _ = notified => {}
                        _ = tokio::time::sleep(left.max(Duration::from_millis(50))) => {}
                    }
                }
                None => notified.await,
            }
        }
    }

    /// The host refused a connection while `active` were open: remember the
    /// number that apparently works (always at least one).
    pub fn record_refusal(&self, host: &str) {
        let active = {
            let table = self.inner.lock().expect("host limit lock");
            table.get(host).map(|entry| entry.active).unwrap_or(1)
        };
        if active <= 1 {
            // One connection refused means the host is down, not crowded.
            return;
        }
        {
            // The next upward probe has to earn its way back from zero.
            let mut table = self.inner.lock().expect("host limit lock");
            if let Some(entry) = table.get_mut(host) {
                entry.clean = 0;
            }
        }
        self.learn(host, active - 1);
    }

    /// A request to `host` finished cleanly. Enough of them in a row, spaced
    /// out, raise a learned limit by one connection (AIMD: the decrease is
    /// `record_refusal`, the increase is this). The configured cap is never
    /// exceeded, and a fresh refusal resets the count.
    pub fn record_success(&self, host: &str) -> Option<usize> {
        let raised = {
            let mut table = self.inner.lock().expect("host limit lock");
            let entry = table.entry(host.to_string()).or_default();
            let Some((learned, learned_at)) = entry.learned else {
                return None;
            };
            if learned_at.elapsed() >= LEARNED_TTL || learned >= self.configured_cap() {
                entry.clean = 0;
                return None;
            }
            entry.clean = entry.clean.saturating_add(1);
            let spaced_out = entry
                .raised_at
                .map(|at| at.elapsed() >= PROBE_INTERVAL)
                .unwrap_or(true);
            if entry.clean < PROBE_AFTER || !spaced_out {
                return None;
            }
            let next = (learned + 1).min(self.configured_cap());
            entry.learned = Some((next, learned_at));
            entry.clean = 0;
            entry.raised_at = Some(Instant::now());
            next
        };
        self.changed.notify_waiters();
        Some(raised)
    }

    /// The host answered `429`/`503` with a `Retry-After`: nobody talks to it
    /// until the deadline. Returns how long it was parked for.
    pub fn park(&self, host: &str, wait: Duration) -> Duration {
        let wait = wait.min(MAX_PARK);
        {
            let mut table = self.inner.lock().expect("host limit lock");
            let entry = table.entry(host.to_string()).or_default();
            let until = Instant::now() + wait;
            // Never shorten an existing deadline.
            if entry.parked_until.map_or(true, |current| current < until) {
                entry.parked_until = Some(until);
            }
        }
        self.changed.notify_waiters();
        wait
    }

    /// Seconds left on a host's parking, if any.
    pub fn parked_for(&self, host: &str) -> Option<u64> {
        let table = self.inner.lock().expect("host limit lock");
        table
            .get(host)
            .and_then(|entry| entry.parked_until)
            .and_then(|until| until.checked_duration_since(Instant::now()))
            .map(|left| left.as_secs())
    }

    /// Force a learned limit (used by tests and by an explicit override).
    pub fn learn(&self, host: &str, connections: usize) {
        {
            let mut table = self.inner.lock().expect("host limit lock");
            let entry = table.entry(host.to_string()).or_default();
            let current = entry
                .learned
                .filter(|(_, at)| at.elapsed() < LEARNED_TTL)
                .map(|(connections, _)| connections)
                .unwrap_or(UNLIMITED);
            entry.learned = Some((connections.max(1).min(current), Instant::now()));
            // A fresh limit starts a fresh count: the requests that pushed the
            // host over the edge are not evidence that it recovered.
            entry.clean = 0;
        }
        self.changed.notify_waiters();
    }

    /// Hosts with a limit we learned from the server, newest first.
    pub fn learned(&self) -> Vec<(String, usize)> {
        let table = self.inner.lock().expect("host limit lock");
        let mut out: Vec<(String, usize)> = table
            .iter()
            .filter_map(|(host, entry)| {
                entry
                    .learned
                    .filter(|(_, at)| at.elapsed() < LEARNED_TTL)
                    .map(|(connections, _)| (host.clone(), connections))
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// Every host we have seen, busiest first — what `/api/hosts` reports.
    pub fn list(&self) -> Vec<HostBudget> {
        let table = self.inner.lock().expect("host limit lock");
        let cap = self.configured_cap();
        let mut out: Vec<HostBudget> = table
            .iter()
            .map(|(host, entry)| {
                let learned = entry
                    .learned
                    .filter(|(_, at)| at.elapsed() < LEARNED_TTL)
                    .map(|(connections, at)| (connections, at.elapsed().as_secs()));
                let limit = learned
                    .map(|(connections, _)| connections)
                    .unwrap_or(cap)
                    .min(cap);
                let parked = entry
                    .parked_until
                    .and_then(|until| until.checked_duration_since(Instant::now()))
                    .map(|left| left.as_secs());
                HostBudget {
                    host: host.clone(),
                    active: entry.active,
                    limit: (limit != UNLIMITED).then_some(limit),
                    learned: learned.map(|(connections, _)| connections),
                    learned_seconds: learned.map(|(_, seconds)| seconds),
                    parked_seconds: parked,
                    clean: entry.clean,
                    raised_seconds: entry.raised_at.map(|at| at.elapsed().as_secs()),
                    probe_after: PROBE_AFTER,
                }
            })
            .collect();
        out.sort_by(|a, b| b.active.cmp(&a.active).then_with(|| a.host.cmp(&b.host)));
        out
    }

    /// Drop a learned limit so the host gets the configured cap again. Returns
    /// whether anything was actually forgotten.
    pub fn forget(&self, host: &str) -> bool {
        let cleared = {
            let mut table = self.inner.lock().expect("host limit lock");
            match table.get_mut(host) {
                Some(entry) if entry.learned.is_some() => {
                    entry.learned = None;
                    entry.clean = 0;
                    entry.raised_at = None;
                    true
                }
                _ => false,
            }
        };
        if cleared {
            self.changed.notify_waiters();
        }
        cleared
    }

    /// Forget every learned limit at once.
    pub fn forget_all(&self) -> usize {
        let cleared = {
            let mut table = self.inner.lock().expect("host limit lock");
            let mut count = 0;
            for entry in table.values_mut() {
                if entry.learned.take().is_some() {
                    entry.clean = 0;
                    entry.raised_at = None;
                    count += 1;
                }
            }
            count
        };
        if cleared > 0 {
            self.changed.notify_waiters();
        }
        cleared
    }

    /// Slots in flight and lifetime counters, cheap enough for `/api/state`.
    pub fn snapshot(&self) -> (usize, usize, usize) {
        let table = self.inner.lock().expect("host limit lock");
        let active = table.values().map(|entry| entry.active).sum();
        (
            active,
            self.granted.load(Ordering::Relaxed),
            self.waits.load(Ordering::Relaxed),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(url: &str) -> String {
        url.parse::<reqwest::Url>()
            .ok()
            .and_then(|parsed| parsed.host_str().map(str::to_string))
            .unwrap_or_default()
    }

    #[test]
    fn parses_hosts_from_urls() {
        assert_eq!(host("https://cdn.example.com/a/b.iso"), "cdn.example.com");
        assert_eq!(host("http://127.0.0.1:5178/x"), "127.0.0.1");
    }

    #[tokio::test]
    async fn cap_is_shared_between_holders() {
        let limits = HostLimits::new(2);
        let a = limits.acquire("host").await;
        let b = limits.acquire("host").await;
        assert_eq!(limits.snapshot().0, 2);
        assert!(limits.limit_for("host") == Some(2));

        // A third acquire must wait for a release, so race it against a timeout.
        let waiting = tokio::time::timeout(Duration::from_millis(50), limits.acquire("host")).await;
        assert!(waiting.is_err(), "the third permit should not be granted yet");

        drop(a);
        let c = tokio::time::timeout(Duration::from_millis(200), limits.acquire("host"))
            .await
            .expect("a released slot is reused");
        assert_eq!(limits.snapshot().0, 2);
        drop(b);
        drop(c);
        assert_eq!(limits.snapshot().0, 0);
    }

    #[tokio::test]
    async fn other_hosts_are_not_blocked() {
        let limits = HostLimits::new(1);
        let _a = limits.acquire("one.example").await;
        let _b = tokio::time::timeout(Duration::from_millis(100), limits.acquire("two.example"))
            .await
            .expect("a different host has its own budget");
    }

    #[tokio::test]
    async fn a_refusal_teaches_a_lower_limit() {
        let limits = HostLimits::new(8);
        let held: Vec<HostPermit> = {
            let mut permits = Vec::new();
            for _ in 0..4 {
                permits.push(limits.acquire("busy.example").await);
            }
            permits
        };
        assert_eq!(limits.limit_for("busy.example"), Some(8));

        limits.record_refusal("busy.example");
        // Four sockets were open when the server refused one: remember three.
        assert_eq!(limits.limit_for("busy.example"), Some(3));
        assert_eq!(limits.learned(), vec![("busy.example".to_string(), 3)]);
        drop(held);
    }

    #[tokio::test]
    async fn a_lone_refusal_is_not_a_limit() {
        let limits = HostLimits::new(8);
        let _permit = limits.acquire("dead.example").await;
        limits.record_refusal("dead.example");
        assert_eq!(limits.limit_for("dead.example"), Some(8), "one refusal is a dead host, not a crowd");
    }

    #[tokio::test]
    async fn a_host_can_forget_what_it_learned() {
        let limits = HostLimits::new(8);
        let held: Vec<HostPermit> = {
            let mut permits = Vec::new();
            for _ in 0..5 {
                permits.push(limits.acquire("strict.example").await);
            }
            permits
        };
        limits.record_refusal("strict.example");

        let listed = limits.list();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].host, "strict.example");
        assert_eq!(listed[0].active, 5);
        assert_eq!(listed[0].limit, Some(4));
        assert_eq!(listed[0].learned, Some(4));

        assert!(limits.forget("strict.example"));
        assert!(!limits.forget("strict.example"), "nothing left to forget");
        assert_eq!(limits.limit_for("strict.example"), Some(8));
        assert_eq!(limits.forget_all(), 0);
        drop(held);
    }

    #[test]
    fn forgetting_a_stranger_is_harmless() {
        let limits = HostLimits::new(0);
        assert!(!limits.forget("nobody.example"));
        assert_eq!(limits.forget_all(), 0);
        assert!(limits.list().is_empty());
    }

    #[tokio::test]
    async fn a_parked_host_hands_out_nothing_until_the_deadline() {
        let limits = HostLimits::new(4);
        let wait = limits.park("busy.example", Duration::from_millis(150));
        assert_eq!(wait, Duration::from_millis(150));
        assert!(limits.parked_for("busy.example").is_some());
        assert_eq!(limits.list()[0].parked_seconds, Some(0));

        let started = Instant::now();
        let _permit = limits.acquire("busy.example").await;
        assert!(
            started.elapsed() >= Duration::from_millis(100),
            "a parked host must not hand out a slot straight away"
        );
        assert!(limits.parked_for("busy.example").is_none());
    }

    #[test]
    fn parking_is_clamped_and_never_shortened() {
        let limits = HostLimits::new(4);
        assert_eq!(limits.park("x.example", Duration::from_secs(9_000)), MAX_PARK);
        limits.park("x.example", Duration::from_secs(1));
        assert!(limits.parked_for("x.example").unwrap_or(0) >= 299);
    }

    #[tokio::test]
    async fn success_raises_a_learned_limit_one_socket_at_a_time() {
        let limits = HostLimits::new(8);
        let held: Vec<HostPermit> = {
            let mut permits = Vec::new();
            for _ in 0..4 {
                permits.push(limits.acquire("slow.example").await);
            }
            permits
        };
        limits.record_refusal("slow.example");
        assert_eq!(limits.limit_for("slow.example"), Some(3));

        // The decrease happened; now the increase has to be earned.
        for _ in 0..PROBE_AFTER - 1 {
            assert_eq!(limits.record_success("slow.example"), None);
        }
        assert_eq!(limits.limit_for("slow.example"), Some(3));
        assert_eq!(limits.record_success("slow.example"), Some(4), "twelve clean requests");
        assert_eq!(limits.limit_for("slow.example"), Some(4));

        // The next raise needs time as well as requests.
        for _ in 0..PROBE_AFTER * 2 {
            assert_eq!(limits.record_success("slow.example"), None);
        }
        assert_eq!(limits.limit_for("slow.example"), Some(4), "one probe per minute");
        drop(held);
    }

    #[tokio::test]
    async fn a_refusal_restarts_the_clean_count() {
        let limits = HostLimits::new(8);
        let held: Vec<HostPermit> = {
            let mut permits = Vec::new();
            for _ in 0..3 {
                permits.push(limits.acquire("mixed.example").await);
            }
            permits
        };
        limits.record_refusal("mixed.example");
        assert_eq!(limits.limit_for("mixed.example"), Some(2));

        for _ in 0..PROBE_AFTER - 1 {
            limits.record_success("mixed.example");
        }
        // A new refusal wipes the progress instead of resuming it.
        limits.record_refusal("mixed.example");
        assert_eq!(limits.record_success("mixed.example"), None);
        assert_eq!(limits.list()[0].clean, 1);
        drop(held);
    }

    #[test]
    fn the_probe_never_passes_the_configured_cap() {
        let limits = HostLimits::new(4);
        limits.learn("fast.example", 4);
        for _ in 0..PROBE_AFTER * 3 {
            assert_eq!(limits.record_success("fast.example"), None);
        }
        assert_eq!(limits.limit_for("fast.example"), Some(4));
        assert_eq!(limits.list()[0].probe_after, PROBE_AFTER);

        // No learned limit at all: a clean request has nothing to raise.
        limits.forget("fast.example");
        assert_eq!(limits.record_success("fast.example"), None);
    }

    #[test]
    fn zero_means_unlimited() {
        let limits = HostLimits::new(0);
        assert_eq!(limits.limit_for("anything"), None);
        limits.set_cap(4);
        assert_eq!(limits.limit_for("anything"), Some(4));
    }
}
