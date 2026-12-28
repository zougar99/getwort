//! Queue, scheduler, settings and events — the glue around `job`.

use crate::config;
use crate::job;
use crate::approval::Approval;
use crate::ratelimit::SpeedLimiter;
use crate::types::{
    Download, Settings, Stats, Status, SystemInfo, PRIORITY_LOW, PRIORITY_NORMAL,
};
use crate::util::{
    category_folder, category_of, file_name_from_url, now_ms, sanitize_file_name,
    unique_path_avoiding,
};
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, watch};

pub struct AddInput {
    pub url: String,
    /// Extra sources tried when the primary one fails.
    pub mirrors: Vec<String>,
    pub priority: Option<u8>,
    pub limit: Option<u64>,
    pub max_retries: Option<u32>,
    pub dir: Option<String>,
    pub file_name: Option<String>,
    pub connections: Option<u32>,
    pub checksum: Option<String>,
    pub checksum_type: Option<String>,
    pub headers: Option<HashMap<String, String>>,
    pub start: bool,
}

pub struct Shared {
    pub downloads: Mutex<Vec<Download>>,
    pub settings: Mutex<Settings>,
    pub events: broadcast::Sender<String>,
    pub limiter: Arc<SpeedLimiter>,
    /// Rebuilt when the proxy or user agent changes.
    pub client: RwLock<Client>,
    /// Lifetime bytes, mirrored into state.json.
    pub all_time: AtomicU64,
    /// Bytes finished since this process started.
    pub session: AtomicU64,
    /// (timestamp ms, total speed B/s) samples for the statistics chart.
    pub history: Mutex<Vec<(u64, f64)>>,
    /// Recent human-readable lines, shown in Settings → Tools.
    pub logs: Mutex<VecDeque<(u64, String, String)>>,
    /// Unix ms until the global limit is bypassed (turbo mode), or 0.
    pub turbo_until: AtomicU64,
    /// Downloads currently sitting below the low-speed threshold.
    pub slow_since: Mutex<HashMap<String, Instant>>,
    /// 1/0 cache of the disk guard, refreshed every few seconds.
    pub disk_ok: AtomicU64,
    pub disk_checked_at: AtomicU64,
    pub disk_warned_at: AtomicU64,
    /// Best speed ever seen per download, for the adaptive connection trimmer.
    pub peaks: Mutex<HashMap<String, f64>>,
    /// Last time the watchers were polled (unix ms).
    pub watchers_checked_at: AtomicU64,
    /// Last time the inbox folder was scanned (unix ms).
    pub inbox_checked_at: AtomicU64,
    /// Per-host connection accounting shared by every download.
    pub hosts: Arc<crate::hosts::HostLimits>,
    /// Finished downloads, the calendar and the per-host totals (history.json).
    pub finished: Mutex<crate::history::History>,
    /// File DNA: the identity of every finished file (dna.json).
    pub dna: Mutex<crate::dna::Dna>,
    /// The last AutoPilot runs, newest first (in memory: it is a feed, not a log).
    pub pilot_runs: Mutex<std::collections::VecDeque<crate::pilot::Run>>,
    /// SEC-08: pending user approvals (in-memory by design — consent does not
    /// survive the process that asked for it). Single-use, 5-minute TTL, capped.
    pub approvals: Mutex<crate::approval::ApprovalStore>,
    pub data_dir: PathBuf,
    pub desktop: bool,
    pub dirty: AtomicBool,
    pub stops: Mutex<HashMap<String, watch::Sender<bool>>>,
    pub jobs: Mutex<HashSet<String>>,
    pub samples: Mutex<HashMap<String, (u64, Instant)>>,
    /// Which worker is streaming which segment (`id` → segment indexes).
    pub claims: Mutex<HashMap<String, HashSet<usize>>>,
    /// Per-download limiters, keyed by download id, with their rate.
    pub limiters: Mutex<HashMap<String, (u64, Arc<SpeedLimiter>)>>,
    pub started: Instant,
    pub last_save: Mutex<Instant>,
    /// Fingerprint of the per-host lessons already on disk, so `hosts.json` is
    /// only rewritten when a server actually taught us something new.
    pub remembered: Mutex<String>,
    /// (failed pairing attempts, window start in unix ms) — audit S4: the code
    /// was 40 bits with no rate limit, so it had to be guessed rather than met.
    pub pair_attempts: Mutex<(u32, u64)>,
    /// Short-lived single-use tickets for the event stream (F-07b / #63): the API
    /// token must never ride in a URL, so the browser trades a Bearer request for
    /// one of these first. `(ticket, issued_ms)`.
    pub event_tickets: Mutex<Vec<(String, u64)>>,
    /// Every persisted document goes through this (Stage 1, #34). `data_dir` stays
    /// for paths the user sees — downloads, the native host manifest — but nothing
    /// imports a `store::save_*` function any more.
    pub store: Arc<dyn crate::store::Store>,
}

impl Shared {
    // ------------------------------------------------------------- accessors

    pub fn settings(&self) -> Settings {
        self.settings.lock().unwrap().clone()
    }

    /// Count one failed pairing attempt; `false` means "too many, answer 429".
    pub fn note_pair_attempt(&self, now: u64) -> bool {
        let mut guard = self.pair_attempts.lock().unwrap();
        let (count, start) = *guard;
        if start == 0 || now.saturating_sub(start) >= PAIR_WINDOW_MS {
            *guard = (1, now);
            return true;
        }
        let made = count.saturating_add(1);
        *guard = (made, start);
        // The twentieth wrong code is still answered as "wrong"; the next one is
        // the one that says "stop asking" — a human mistyping is not an attack.
        made <= PAIR_MAX_ATTEMPTS
    }

    /// Mint a single-use ticket for `/api/events`, valid for 30 seconds.
    /// Expired entries are dropped on every mint and use.
    pub fn issue_event_ticket(&self) -> String {
        let now = now_ms();
        let mut guard = self.event_tickets.lock().unwrap();
        guard.retain(|(_, issued)| now.saturating_sub(*issued) < EVENT_TICKET_TTL_MS);
        if guard.len() + 1 > EVENT_TICKET_LIMIT {
            let excess = guard.len() + 1 - EVENT_TICKET_LIMIT;
            guard.drain(..excess);
        }
        let ticket = uuid::Uuid::new_v4().simple().to_string();
        guard.push((ticket.clone(), now));
        ticket
    }

    /// Spend a ticket. `true` exactly once per ticket, and only within its
    /// lifetime.
    pub fn consume_event_ticket(&self, ticket: &str) -> bool {
        let now = now_ms();
        let mut guard = self.event_tickets.lock().unwrap();
        guard.retain(|(_, issued)| now.saturating_sub(*issued) < EVENT_TICKET_TTL_MS);
        if let Some(position) = guard.iter().position(|(known, _)| known == ticket) {
            guard.remove(position);
            return true;
        }
        false
    }

    /// Clear the attempt counter — a successful pair, or a freshly generated code.
    pub fn clear_pair_attempts(&self) {
        let mut guard = self.pair_attempts.lock().unwrap();
        *guard = (0, 0);
    }

    /// Put a new code in place with a fresh window, and return it.
    ///
    /// Called after a successful pair: the code that was just used is dead, so a
    /// second caller holding it learns nothing.
    pub fn rotate_pairing_code(&self) -> String {
        let code = new_pairing_code();
        let now = now_ms();
        {
            let mut settings = self.settings.lock().unwrap();
            settings.pairing_code = code.clone();
            settings.pairing_expires_at = pairing_window_end(now);
        }
        self.clear_pair_attempts();
        self.mark_dirty();
        code
    }

    /// Cheap clone of the HTTP client (reqwest clients are `Arc` inside).
    pub fn client(&self) -> Client {
        self.client.read().unwrap().clone()
    }

    pub fn rebuild_client(&self) {
        let settings = self.settings();
        let client = crate::net::build_client(&settings.user_agent, &settings.proxy);
        *self.client.write().unwrap() = client;
    }

    /// Byte total that survives restarts.
    pub fn all_time(&self) -> u64 {
        self.all_time.load(Ordering::Relaxed)
    }

    pub fn session_total(&self) -> u64 {
        self.session.load(Ordering::Relaxed)
    }

    /// Record finished bytes: bumps both counters and persists lazily.
    pub fn add_finished_bytes(&self, bytes: u64) {
        self.all_time.fetch_add(bytes, Ordering::Relaxed);
        self.session.fetch_add(bytes, Ordering::Relaxed);
        self.mark_dirty();
    }

    /// One finished download → history entry, day bucket, host totals.
    pub fn record_finished(&self, record: &Download) {
        let completed_at = record.completed_at.unwrap_or_else(now_ms);
        let average = match record.started_at {
            Some(started) if completed_at > started => {
                record.size as f64 / ((completed_at - started) as f64 / 1000.0)
            }
            _ => 0.0,
        };
        let entry = crate::history::HistoryEntry {
            id: record.id.clone(),
            file_name: record.file_name.clone(),
            dir: record.dir.clone(),
            url: record.url.clone(),
            host: host_of(&record.url),
            size: record.size,
            started_at: record.started_at,
            completed_at,
            average,
            checksum: record.checksum.clone(),
            verified: record.verified,
        };
        let mut finished = self.finished.lock().unwrap();
        finished.record(entry);
        let _ = self.store.save_history(&finished);
    }

    /// POST the configured webhook for `event`, if one is set. Detached: a slow
    /// receiver must never hold up a finished download.
    pub fn deliver_webhook(self: &Arc<Self>, event: &str, record: &Download) {
        let settings = self.settings();
        let url = settings.webhook_url.trim().to_string();
        if url.is_empty() {
            return;
        }
        let secret = settings.webhook_secret.clone();
        let payload = json!({
            "event": event,
            "file": {
                "name": record.file_name,
                "path": record.file_path,
                "dir": record.dir,
                "size": record.size,
                "url": record.url,
            },
            "download": {
                "id": record.id,
                "checksum": record.checksum,
                "verified": record.verified,
                "error": record.error,
            },
            "at": now_ms(),
        });
        let shared = self.clone();
        let event = event.to_string();
        tokio::spawn(async move {
            let delivery = crate::webhook::deliver(&shared.client(), &url, &secret, payload).await;
            let message = if delivery.ok {
                format!("webhook {event} → {url} ok ({} attempt(s))", delivery.attempts)
            } else {
                format!(
                    "webhook {event} → {url} failed (status {}, {} attempt(s))",
                    delivery.status, delivery.attempts
                )
            };
            shared.log(if delivery.ok { "info" } else { "warn" }, message);
        });
    }

    /// Speed history, newest last.
    pub fn history(&self) -> Vec<Value> {
        self.history
            .lock()
            .unwrap()
            .iter()
            .map(|(at, speed)| json!({ "t": at, "speed": speed }))
            .collect()
    }

    pub fn get(&self, id: &str) -> Option<Download> {
        self.downloads
            .lock()
            .unwrap()
            .iter()
            .find(|download| download.id == id)
            .cloned()
    }

    /// Paths already owned by queued/downloading entries, so two downloads of
    /// the same filename never write into the same file.
    pub fn reserved_paths(&self, except: Option<&str>) -> HashSet<String> {
        self.downloads
            .lock()
            .unwrap()
            .iter()
            .filter(|download| Some(download.id.as_str()) != except)
            .map(|download| download.file_path.clone())
            .collect()
    }

    pub fn list(&self) -> Vec<Download> {
        let mut items = self.downloads.lock().unwrap().clone();
        items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        items
    }

    pub fn update<F>(&self, id: &str, change: F)
    where
        F: FnOnce(&mut Download),
    {
        let changed = {
            let mut items = self.downloads.lock().unwrap();
            match items.iter_mut().find(|download| download.id == id) {
                Some(download) => {
                    change(download);
                    true
                }
                None => false,
            }
        };
        if changed {
            // A change to a record is a change worth writing down. Progress is
            // recorded through here for every chunk, so without this a process
            // that is killed - not paused, killed - leaves the *plan* on disk
            // with its positions at zero and re-downloads what it already had.
            // `maybe_save` throttles the write to once every 1.5 s.
            self.mark_dirty();
        }
    }

    pub fn stats(&self) -> Stats {
        let items = self.downloads.lock().unwrap();
        let mut stats = Stats {
            total: items.len() as u64,
            session_downloaded: self.session_total(),
            all_time_downloaded: self.all_time(),
            ..Stats::default()
        };
        for download in items.iter() {
            match download.status {
                Status::Probing | Status::Downloading => {
                    stats.active += 1;
                    stats.current_speed += download.speed;
                }
                Status::Queued => stats.queued += 1,
                Status::Completed => stats.completed += 1,
                Status::Failed => stats.failed += 1,
                Status::Paused => stats.paused += 1,
                Status::Canceled => {}
            }
            stats.total_downloaded += if download.status == Status::Completed {
                download.size
            } else {
                download.downloaded
            };
        }
        stats
    }

    pub fn system(&self) -> SystemInfo {
        let mut info = config::system_info(&self.settings(), &self.data_dir, self.desktop, self.started);
        info.turbo_until = self.turbo_until();
        info
    }

    // ---------------------------------------------------------------- events

    pub fn emit(&self, value: Value) {
        let _ = self.events.send(value.to_string());
    }

    pub fn emit_download(&self, id: &str, reason: &str) {
        if let Some(download) = self.get(id) {
            self.emit(json!({ "type": "download", "download": download, "reason": reason }));
        }
    }

    /// Append a line to the in-memory log (newest last, capped at 300).
    pub fn log(&self, level: &str, message: impl Into<String>) {
        let mut logs = self.logs.lock().unwrap();
        logs.push_back((now_ms(), level.to_string(), message.into()));
        while logs.len() > 300 {
            logs.pop_front();
        }
    }

    // -------------------------------------------------------------- approvals
    //
    // SEC-08 (A5). The engine never executes a command on its own behalf: a
    // requester builds the argv, the human decides in the UI, and only the
    // decision consumes the approval. Single-use, five minutes, capped.

    /// SHA-256 of the argv, NUL-separated. The full hash is the binding; the UI
    /// shows a slice of it.
    pub(crate) fn argv_sha256(argv: &[String]) -> String {
        use sha2::Digest;
        let mut hasher = sha2::Sha256::new();
        for part in argv {
            hasher.update(part.as_bytes());
            hasher.update([0u8]);
        }
        let digest = hasher.finalize();
        let mut out = String::with_capacity(digest.len() * 2);
        for byte in digest {
            use std::fmt::Write;
            let _ = write!(out, "{byte:02x}");
        }
        out
    }

    /// POSIX-ish quoting for the *display* of an argument vector. Never fed
    /// back to a shell — there is no shell.
    fn shell_quote_display(part: &str) -> String {
        if part.chars().any(|c| c.is_whitespace() || c == '\'' || c == '"') {
            format!("'{}'", part.replace('\'', "'\\''"))
        } else {
            part.to_string()
        }
    }

    /// What the UI sees. The argv is shown whole: the human is being asked to
    /// authorize exactly this, so hiding part of it would defeat the point.
    fn approval_public(approval: &Approval) -> Value {
        let env: std::collections::BTreeMap<String, String> =
            approval.env.iter().cloned().collect();
        json!({
            "id": approval.id,
            "action": approval.action,
            "argv": approval.argv,
            "argvDisplay": approval.argv.iter().map(|part| Self::shell_quote_display(part)).collect::<Vec<_>>().join(" "),
            "argvHash": &approval.argv_hash[..approval.argv_hash.len().min(16)],
            "resource": approval.resource,
            "source": approval.source,
            "env": env,
            "createdMs": approval.created_ms,
            "expiresMs": approval.expires_ms,
        })
    }

    /// Sweep and report expired approvals. Every access point calls this first,
    /// so a pending question can never rot into a standing grant.
    fn sweep_expired_approvals(&self, now: u64) {
        let mut store = self.approvals.lock().unwrap();
        for old in store.sweep_expired(now) {
            self.log(
                "info",
                format!("exec.expired id={} argv={}", old.id, old.argv.join(" ")),
            );
        }
    }

    /// Turn a configured command into a pending approval. Never executes
    /// anything; the human decides through `/api/approvals/:id/approve|deny`.
    pub fn request_exec_approval(
        &self,
        source: &str,
        argv: Vec<String>,
        env: Vec<(String, String)>,
        resource: String,
    ) -> Result<Approval, String> {
        if argv.is_empty() {
            return Err("command is empty".to_string());
        }
        self.request_approval(source, "exec", argv, env, resource)
    }

    /// The general approval request; `action` is "exec" (A5) or
    /// "native-install" (A6). Nothing executes until a decision consumes the
    /// record — see `approve_exec_approval`.
    pub fn request_approval(
        &self,
        source: &str,
        action: &str,
        argv: Vec<String>,
        env: Vec<(String, String)>,
        resource: String,
    ) -> Result<Approval, String> {
        if argv.is_empty() {
            return Err("approval request is empty".to_string());
        }
        let now = now_ms();
        self.sweep_expired_approvals(now);
        let hash = Self::argv_sha256(&argv);
        let approval = Approval::new(
            uuid::Uuid::new_v4().simple().to_string(),
            action.to_string(),
            argv,
            hash,
            env,
            resource,
            source.to_string(),
            now,
        );
        let outcome = {
            let mut store = self.approvals.lock().unwrap();
            store
                .request(now, approval)
                .map(|stored| (stored.clone(), Self::approval_public(stored)))
        };
        match outcome {
            Ok((approval, public)) => {
                self.log(
                    "info",
                    format!(
                        "{}.requested id={} source={} argv={}",
                        approval.action,
                        approval.id,
                        approval.source,
                        approval.argv.join(" ")
                    ),
                );
                self.emit(json!({ "type": "awaiting_approval", "approval": public }));
                Ok(approval)
            }
            Err(error) => {
                self.log("warn", format!("{action}.not-queued source={source} reason={error}"));
                Err(error)
            }
        }
    }

    /// Pending (unexpired) approvals, oldest first — what the UI renders.
    pub fn pending_approvals_json(&self) -> Vec<Value> {
        self.sweep_expired_approvals(now_ms());
        let store = self.approvals.lock().unwrap();
        store.list().iter().map(Self::approval_public).collect()
    }

    /// Consume an approval by deciding yes, then exec the bound argv — no shell,
    /// detached thread, exit logged. Refused (loudly) when the grant is gone or
    /// the argv no longer hashes to what the human saw.
    pub fn approve_exec_approval(
        self: &Arc<Self>,
        id: &str,
    ) -> Result<Approval, String> {
        let now = now_ms();
        self.sweep_expired_approvals(now);
        let result = {
            let mut store = self.approvals.lock().unwrap();
            store.approve(now, id, Self::argv_sha256)
        };
        match result {
            Ok(approval) => {
                self.log(
                    "info",
                    format!(
                        "{}.started id={} argv={}",
                        approval.action,
                        approval.id,
                        approval.argv.join(" ")
                    ),
                );
                self.emit(json!({ "type": "approval_resolved", "id": approval.id, "outcome": "started" }));
                let shared = Arc::clone(self);
                let task = approval.clone();
                std::thread::spawn(move || {
                    if task.action == "native-install" {
                        // A6: consenting to the install *is* the decision; the id
                        // was validated before the approval was queued, and the
                        // manifest content is built by `native::install` — never
                        // caller-supplied.
                        let extension_id = task.argv.get(1).cloned().unwrap_or_default();
                        match crate::native::install(&extension_id) {
                            Ok(report) => shared.log(
                                "info",
                                format!(
                                    "native.installed id={} files={} failed={}",
                                    task.id,
                                    report.written.len(),
                                    report.failed.len()
                                ),
                            ),
                            Err(error) => shared.log(
                                "warn",
                                format!("native.install-failed id={} error={error}", task.id),
                            ),
                        }
                        return;
                    }
                    let env = task
                        .env
                        .iter()
                        .map(|(key, value)| (key.clone(), value.clone()));
                    let outcome = Command::new(&task.argv[0])
                        .args(&task.argv[1..])
                        .envs(env)
                        .status();
                    match outcome {
                        Ok(status) => shared.log(
                            "info",
                            format!(
                                "exec.finished id={} code={}",
                                task.id,
                                status
                                    .code()
                                    .map(|code| code.to_string())
                                    .unwrap_or_else(|| "signal".to_string())
                            ),
                        ),
                        Err(error) => shared.log(
                            "warn",
                            format!("exec.spawn-failed id={} error={error}", task.id),
                        ),
                    }
                });
                Ok(approval)
            }
            Err(error) => {
                self.log("warn", format!("exec.refused id={id} reason={error}"));
                self.emit(json!({ "type": "approval_resolved", "id": id, "outcome": "refused" }));
                Err(error)
            }
        }
    }

    /// Consume an approval by deciding no. Nothing executes; the refusal is
    /// logged so the audit trail shows a decision, not just silence.
    pub fn deny_exec_approval(&self, id: &str) -> Result<Approval, String> {
        let now = now_ms();
        self.sweep_expired_approvals(now);
        let result = {
            let mut store = self.approvals.lock().unwrap();
            store.deny(now, id)
        };
        match &result {
            Ok(approval) => self.log(
                "info",
                format!("{}.denied id={} argv={}", approval.action, approval.id, approval.argv.join(" ")),
            ),
            Err(error) => self.log("warn", format!("exec.refused id={id} reason={error}")),
        }
        let outcome = if result.is_ok() { "denied" } else { "refused" };
        let resolved_id = result.as_ref().map(|a| a.id.clone()).unwrap_or_else(|_| id.to_string());
        self.emit(json!({ "type": "approval_resolved", "id": resolved_id, "outcome": outcome }));
        result
    }

    pub fn logs(&self) -> Vec<Value> {
        self.logs
            .lock()
            .unwrap()
            .iter()
            .map(|(at, level, message)| json!({ "at": at, "level": level, "message": message }))
            .collect()
    }

    /// Unix ms until the global limit is bypassed (0 = not in turbo).
    pub fn turbo_until(&self) -> u64 {
        self.turbo_until.load(Ordering::Relaxed)
    }

    /// Bypass the global limit for `minutes`, or stop it with 0.
    pub fn set_turbo(&self, minutes: u64) {
        let until = if minutes == 0 {
            0
        } else {
            now_ms() + minutes * 60_000
        };
        self.turbo_until.store(until, Ordering::Relaxed);
        if minutes == 0 {
            self.log("info", "Turbo mode stopped");
            self.toast("Speed limit back on", "info");
        } else {
            self.log("info", format!("Turbo mode: no global limit for {minutes} min"));
            self.toast(&format!("Turbo for {minutes} min — limit off"), "success");
        }
        self.emit(json!({ "type": "turbo", "until": until }));
    }

    /// Record one AutoPilot run in the in-memory feed.
    pub fn push_pilot_run(&self, run: crate::pilot::Run) {
        {
            let mut runs = self.pilot_runs.lock().unwrap();
            runs.push_front(run.clone());
            while runs.len() > crate::pilot::RUN_CAP {
                runs.pop_back();
            }
        }
        self.emit(json!({ "type": "pilot", "run": run }));
    }

    /// A pipeline moved or renamed a finished file: keep the record (and its
    /// DNA entry) pointing at the real path.
    pub fn relocate_download(&self, id: &str, dir: &std::path::Path, file_name: &str) {
        let dir_string = dir.to_string_lossy().to_string();
        let path = dir.join(file_name).to_string_lossy().to_string();
        {
            let mut downloads = self.downloads.lock().unwrap();
            if let Some(record) = downloads.iter_mut().find(|record| record.id == id) {
                record.dir = dir_string.clone();
                record.file_name = file_name.to_string();
                record.file_path = path.clone();
                record.part_path = format!("{path}.getwort.part");
            }
        }
        {
            let mut dna = self.dna.lock().unwrap();
            dna.relocate(id, &dir_string, file_name, &path);
            let _ = self.store.save_dna(&dna);
        }
        self.mark_dirty();
        self.emit_download(id, "relocated");
    }

    pub fn toast(&self, message: &str, level: &str) {
        self.emit(json!({ "type": "toast", "level": level, "message": message }));
    }

    // ----------------------------------------------------------- persistence

    pub fn mark_dirty(&self) {
        self.dirty.store(true, Ordering::SeqCst);
    }

    pub fn save(&self) {
        let settings = self.settings();
        let downloads = self.downloads.lock().unwrap().clone();
        let all_time = self.all_time();
        // Both writes report why they failed; a save that cannot happen is worth a
        // log line once, not a swallowed error (`StoreError` carries the path).
        if let Err(error) = self.store.save_state(&settings, &downloads, all_time) {
            self.log("error", format!("could not save state: {error}"));
        }
        // The CLI and the MCP server read the token from here, not from an
        // environment variable that every child process inherits (audit S13).
        let _ = self.store.save_token(&settings.api_token);
        self.save_remembered();
        self.dirty.store(false, Ordering::SeqCst);
        *self.last_save.lock().unwrap() = Instant::now();
    }

    /// `hosts.json`: what each server taught us about how many sockets it
    /// tolerates, so a restart does not start the lesson over.
    pub fn save_remembered(&self) {
        let learned = self.hosts.learned();
        let fingerprint = learned
            .iter()
            .map(|(host, limit)| format!("{host}={limit}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut written = self.remembered.lock().unwrap();
        if *written == fingerprint {
            return;
        }
        let _ = self.store.save_hosts(&learned);
        *written = fingerprint;
    }

    pub fn maybe_save(&self) {
        if !self.dirty.load(Ordering::SeqCst) {
            return;
        }
        let elapsed = self.last_save.lock().unwrap().elapsed();
        if elapsed >= Duration::from_millis(1500) {
            self.save();
        }
    }

    // ------------------------------------------------------------------ add

    /// First enabled rule whose pattern matches this download, if any.
    fn match_rule<'a>(&self, rules: &'a [crate::types::Rule], url: &str, name: &str) -> Option<&'a crate::types::Rule> {
        let host = reqwest::Url::parse(url)
            .ok()
            .and_then(|parsed| parsed.host_str().map(|value| value.to_string()))
            .unwrap_or_default();
        let extension = name
            .rsplit_once('.')
            .map(|(_, tail)| tail.to_lowercase())
            .unwrap_or_default();

        rules.iter().find(|rule| {
            if !rule.enabled || rule.pattern.trim().is_empty() {
                return false;
            }
            let needle = rule.pattern.trim().to_lowercase();
            let haystack = match rule.field.as_str() {
                "host" => host.to_lowercase(),
                "name" => name.to_lowercase(),
                "ext" => extension.clone(),
                _ => url.to_lowercase(),
            };
            // `*` is allowed at both ends; everything else is a plain substring.
            haystack.contains(needle.trim_matches('*'))
        })
    }

    /// The start boundary (matrix A2). Every entry point funnels into
    /// [`Self::add_with_consent`]; the plain `add` is the interactive-caller
    /// path (the human's click is the consent). Automation (inbox scan,
    /// watchers) must pass its own principal and whether the user actually
    /// authored the rule.
    pub fn add(self: &Arc<Self>, input: AddInput) -> Result<Download, String> {
        self.add_with_consent(
            input,
            crate::policy::Principal::User,
            false,
        )
    }

    pub fn add_with_consent(
        self: &Arc<Self>,
        input: AddInput,
        principal: crate::policy::Principal,
        automation_rule_ok: bool,
    ) -> Result<Download, String> {
        // A2: automation may start only through a user-authored rule;
        // unauthenticated starts are refused outright. The interactive
        // caller's click on "Download" (and the capture -> queue gesture) IS
        // the dialog — see the matrix and `policy::Policy::decide`.
        let verdict = crate::policy::Policy::decide(
            crate::policy::Action::Start,
            &crate::policy::Context {
                principal,
                resource: input.url.trim(),
                destination: None,
                approved_roots: &[],
                automation_rule_ok,
            },
        );
        if let crate::policy::Verdict::Allow { .. } = verdict {
            // fall through — the decision is recorded in the log below
        } else {
            let reason = match &verdict {
                crate::policy::Verdict::Deny { reason }
                | crate::policy::Verdict::RequireApproval { reason } => reason,
                crate::policy::Verdict::Allow { .. } => unreachable!(),
            };
            self.log(
                "warn",
                format!("policy.denied start: {reason} (url={:?})", input.url.trim()),
            );
            return Err(format!("start refused: {reason}"));
        }
        let parsed = reqwest::Url::parse(input.url.trim())
            .map_err(|_| format!("Invalid link: {}", input.url))?;
        if parsed.scheme() != "http" && parsed.scheme() != "https" {
            return Err("Only http:// and https:// links are supported".to_string());
        }
        let url = parsed.to_string();
        let settings = self.settings();

        if settings.duplicate_check {
            let existing = self.downloads.lock().unwrap().iter().any(|download| {
                download.url == url
                    && !matches!(
                        download.status,
                        Status::Completed | Status::Failed | Status::Canceled
                    )
            });
            if existing {
                return Err("Already in the list".to_string());
            }
        }

        let explicit_dir = input
            .dir
            .clone()
            .filter(|value| !value.trim().is_empty());
        let dir = explicit_dir
            .clone()
            .unwrap_or_else(|| settings.download_dir.clone());

        let requested = match input.file_name.as_deref() {
            Some(name) if !name.trim().is_empty() => sanitize_file_name(name.trim(), "download"),
            _ => file_name_from_url(&url).unwrap_or_else(|| "download".to_string()),
        };

        // Packagizer: the first matching rule can redirect the folder, the
        // priority, the per-download limit or the connection count.
        let rule = self.match_rule(&settings.rules, &url, &requested);
        let mut dir = dir;
        if let Some(rule) = rule {
            if !rule.dir.trim().is_empty() {
                let target = std::path::Path::new(rule.dir.trim());
                if std::fs::create_dir_all(target).is_ok() {
                    dir = target.to_string_lossy().to_string();
                }
            }
        }
        let auto_named = input
            .file_name
            .as_deref()
            .map(|name| name.trim().is_empty())
            .unwrap_or(true);
        // Auto-sort puts each file in a per-category folder, but only when the
        // user did not pick a folder themselves.
        let rule_dir = rule.is_some_and(|rule| !rule.dir.trim().is_empty());
        // "Remember this folder for <Category>": a folder the user chose once in
        // the save dialog outranks the auto-sort subfolder, but never a folder
        // the caller passed explicitly.
        let remembered = if explicit_dir.is_none() && !rule_dir {
            settings
                .category_dirs
                .get(category_of(&requested, None))
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        } else {
            None
        };
        let dir = match remembered {
            Some(folder) if std::fs::create_dir_all(&folder).is_ok() => folder,
            _ if settings.auto_sort && !rule_dir && explicit_dir.is_none() => {
                let folder = category_folder(category_of(&requested, None));
                let target = std::path::Path::new(&dir).join(folder);
                let _ = std::fs::create_dir_all(&target);
                target.to_string_lossy().to_string()
            }
            _ => dir,
        };

        let reserved = self.reserved_paths(None);
        let (file_name, file_path) = unique_path_avoiding(&dir, &requested, &reserved);
        let connections = input
            .connections
            .or_else(|| rule.and_then(|rule| rule.connections))
            .unwrap_or(settings.connections)
            .clamp(1, 32);

        let created_at = {
            let items = self.downloads.lock().unwrap();
            let latest = items.iter().map(|item| item.created_at).max().unwrap_or(0);
            now_ms().max(latest + 1)
        };

        let mut sources = vec![url.clone()];
        for mirror in &input.mirrors {
            let mirror = mirror.trim();
            if mirror.is_empty() || sources.iter().any(|known| known == mirror) {
                continue;
            }
            if matches!(
                reqwest::Url::parse(mirror).map(|parsed| parsed.scheme().to_string()),
                Ok(scheme) if scheme == "http" || scheme == "https"
            ) {
                sources.push(mirror.to_string());
            }
        }

        let record = Download {
            id: uuid::Uuid::new_v4().to_string(),
            url,
            urls: sources,
            category: category_of(&file_name, None).to_string(),
            priority: input
                .priority
                .or_else(|| rule.and_then(|rule| rule.priority))
                .unwrap_or(PRIORITY_NORMAL)
                .min(PRIORITY_LOW),
            limit: input
                .limit
                .or_else(|| rule.and_then(|rule| rule.limit))
                .unwrap_or(0),
            max_retries: input
                .max_retries
                .unwrap_or(settings.max_retries)
                .max(1),
            final_url: None,
            file_name,
            dir,
            part_path: format!("{file_path}.getwort.part"),
            file_path,
            size: 0,
            downloaded: 0,
            status: if input.start {
                Status::Queued
            } else {
                Status::Paused
            },
            created_at,
            started_at: None,
            completed_at: None,
            speed: 0.0,
            eta: None,
            connections,
            active_connections: 0,
            resumable: false,
            etag: None,
            last_modified: None,
            content_type: None,
            checksum: input
                .checksum
                .clone()
                .filter(|value| !value.trim().is_empty()),
            checksum_type: input
                .checksum_type
                .clone()
                .filter(|_| input.checksum.is_some()),
            verified: None,
            error: None,
            attempts: 0,
            headers: input.headers.clone(),
            manual_start: Some(!input.start),
            auto_named: Some(auto_named),
            note: None,
            scan: None,
            needs_target: false,
            segments: Vec::new(),
        };

        self.downloads.lock().unwrap().push(record.clone());
        self.log(
            "info",
            format!("Added {} ({})", record.file_name, record.id.chars().take(8).collect::<String>()),
        );
        self.emit_download(&record.id, "added");
        self.save();
        self.tick();
        Ok(record)
    }

    /// A captured link that is waiting for "where do I put this?".
    ///
    /// The download already exists (so the UI has an id and the queue has a row),
    /// but it is Paused and marked, and `tick()` will not start it.
    pub fn mark_needs_target(&self, id: &str) -> Result<(), String> {
        let mut found = false;
        {
            let mut items = self.downloads.lock().unwrap();
            if let Some(download) = items.iter_mut().find(|item| item.id == id) {
                download.needs_target = true;
                download.status = Status::Paused;
                download.speed = 0.0;
                download.eta = None;
                download.active_connections = 0;
                found = true;
            }
        }
        if !found {
            return Err("Download not found".to_string());
        }
        self.emit_download(id, "target");
        self.save();
        Ok(())
    }

    /// Store what the one-byte probe learned, so the save dialog can show the
    /// size, the MIME type and range support before anything starts.
    ///
    /// Runs *behind* the dialog (the extension only waits 1.2 s for the capture
    /// call), so it also renames the file when the server's `Content-Disposition`
    /// knows better than the URL did — but only while the question is still open
    /// and only when the name came from the URL in the first place.
    pub fn probe_capture(&self, id: &str, result: &crate::probe::ProbeResult, auto_named: bool) {
        self.update(id, |download| {
            if result.size > 0 {
                download.size = result.size;
            }
            download.resumable = result.resumable;
            if result.content_type.is_some() {
                download.content_type = result.content_type.clone();
            }
            if result.etag.is_some() {
                download.etag = result.etag.clone();
            }
            if result.last_modified.is_some() {
                download.last_modified = result.last_modified.clone();
            }
            if !result.final_url.is_empty() {
                download.final_url = Some(result.final_url.clone());
            }
            download.category =
                category_of(&download.file_name, download.content_type.as_deref()).to_string();
        });

        if auto_named {
            let rename = self.get(id).filter(|download| download.needs_target).and_then(|record| {
                let suggested = result
                    .disposition
                    .clone()
                    .or_else(|| result.url_name.clone())
                    .map(|name| sanitize_file_name(&name, "download"))?;
                (suggested != record.file_name).then_some((record.dir.clone(), suggested))
            });
            if let Some((dir, requested)) = rename {
                let reserved = self.reserved_paths(Some(id));
                let (file_name, file_path) = unique_path_avoiding(&dir, &requested, &reserved);
                self.update(id, |download| {
                    download.category = category_of(&file_name, download.content_type.as_deref())
                        .to_string();
                    download.file_name = file_name.clone();
                    download.file_path = file_path.clone();
                    download.part_path = format!("{file_path}.getwort.part");
                });
            }
        }
        self.emit_download(id, "probe");
    }

    /// "Remember this folder for Compressed" — one map entry, applied by `add`.
    pub fn remember_folder(&self, category: &str, dir: &str) -> Settings {
        let mut settings = self.settings();
        let category = category.trim();
        if category.is_empty() || dir.trim().is_empty() {
            return settings;
        }
        settings
            .category_dirs
            .insert(category.to_string(), dir.trim().to_string());
        *self.settings.lock().unwrap() = settings.clone();
        self.save();
        self.log("info", format!("Remembered {} for {}", dir.trim(), category));
        self.emit(json!({
            "type": "settings",
            "settings": crate::types::settings_for_client(&settings),
        }));
        settings
    }

    /// Answer the question above: folder, name, and whether to start.
    ///
    /// The path is computed by the same helper `add()` uses, so two files with
    /// the same name never land on each other — the dialog cannot break that.
    pub fn set_target(
        self: &Arc<Self>,
        id: &str,
        dir: Option<String>,
        file_name: Option<String>,
        start: bool,
        category: Option<String>,
        note: Option<String>,
    ) -> Result<Download, String> {
        let record = self.get(id).ok_or_else(|| "Download not found".to_string())?;
        if !record.needs_target {
            return Err("That download is already on its way".to_string());
        }
        let dir = dir
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| record.dir.clone());
        if std::fs::create_dir_all(&dir).is_err() {
            return Err(format!("Could not create the folder {dir}"));
        }
        let requested = file_name
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .map(|value| sanitize_file_name(&value, "download"))
            .unwrap_or_else(|| record.file_name.clone());
        let reserved = self.reserved_paths(Some(id));
        let (file_name, file_path) = unique_path_avoiding(&dir, &requested, &reserved);
        // The dialog's Category select wins when it names a real bucket.
        let requested_category = category
            .map(|value| value.trim().to_ascii_lowercase())
            .filter(|value| {
                matches!(
                    value.as_str(),
                    "video" | "audio" | "image" | "archive" | "document" | "program" | "other"
                )
            });
        let category = requested_category.unwrap_or_else(|| {
            crate::util::category_of(&file_name, record.content_type.as_deref()).to_string()
        });

        self.update(id, |download| {
            download.dir = dir.clone();
            download.file_name = file_name.clone();
            download.file_path = file_path.clone();
            download.part_path = format!("{file_path}.getwort.part");
            download.category = category.clone();
            download.needs_target = false;
            download.note = note
                .as_deref()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .map(|value| value.chars().take(500).collect());
            download.manual_start = Some(!start);
            download.status = if start { Status::Queued } else { Status::Paused };
            download.error = None;
        });
        self.log(
            "info",
            format!("Saving {file_name} to {dir}{}", if start { "" } else { " (paused)" }),
        );
        self.emit_download(id, "target");
        self.save();
        if start {
            self.tick();
        }
        self.get(id).ok_or_else(|| "Download not found".to_string())
    }

    // ------------------------------------------------------------- controls

    pub fn pause(&self, id: &str) -> Result<Download, String> {
        let mut found = false;
        {
            let mut items = self.downloads.lock().unwrap();
            if let Some(download) = items.iter_mut().find(|download| download.id == id) {
                found = true;
                if download.status == Status::Queued {
                    download.status = Status::Paused;
                }
                download.manual_start = Some(true);
            }
        }
        if !found {
            return Err("Download not found".to_string());
        }
        if let Some(sender) = self.stops.lock().unwrap().get(id) {
            let _ = sender.send(true);
        }
        self.log("info", format!("Paused {id}"));
        self.update(id, |download| {
            if download.status.is_active() {
                download.status = Status::Paused;
            }
            download.speed = 0.0;
            download.eta = None;
            download.active_connections = 0;
        });
        self.emit_download(id, "paused");
        self.save();
        self.get(id).ok_or_else(|| "Download not found".to_string())
    }

    pub fn resume(self: &Arc<Self>, id: &str) -> Result<Download, String> {
        {
            let mut items = self.downloads.lock().unwrap();
            let Some(download) = items.iter_mut().find(|download| download.id == id) else {
                return Err("Download not found".to_string());
            };
            if download.status == Status::Completed {
                return Ok(download.clone());
            }
            // A capture with no folder yet must be answered by the dialog, not
            // quietly started in the default folder.
            if download.needs_target {
                return Err("Choose a folder for this file first".to_string());
            }
            download.status = Status::Queued;
            download.error = None;
            download.manual_start = Some(false);
        }
        self.log("info", format!("Resumed {id}"));
        self.emit_download(id, "resumed");
        self.tick();
        self.get(id).ok_or_else(|| "Download not found".to_string())
    }

    pub fn retry(self: &Arc<Self>, id: &str) -> Result<Download, String> {
        {
            let mut items = self.downloads.lock().unwrap();
            let Some(download) = items.iter_mut().find(|download| download.id == id) else {
                return Err("Download not found".to_string());
            };
            download.error = None;
            download.status = Status::Queued;
            download.manual_start = Some(false);
        }
        self.emit_download(id, "retry");
        self.tick();
        self.get(id).ok_or_else(|| "Download not found".to_string())
    }

    pub fn start_now(self: &Arc<Self>, id: &str) -> Result<Download, String> {
        self.resume(id)
    }

    pub fn remove(self: &Arc<Self>, id: &str, delete_file: bool) -> Result<(), String> {
        let removed = {
            let mut items = self.downloads.lock().unwrap();
            match items.iter().position(|download| download.id == id) {
                Some(index) => Some(items.remove(index)),
                None => None,
            }
        };
        let Some(record) = removed else {
            return Err("Download not found".to_string());
        };
        if let Some(sender) = self.stops.lock().unwrap().remove(id) {
            let _ = sender.send(true);
        }
        self.claims.lock().unwrap().remove(id);
        self.limiters.lock().unwrap().remove(id);
        self.samples.lock().unwrap().remove(id);
        self.emit(json!({ "type": "removed", "id": id }));
        self.save();

        let shared = self.clone();
        let part_path = record.part_path.clone();
        let file_path = record.file_path.clone();
        let delete_final = delete_file && record.status == Status::Completed;
        tokio::spawn(async move {
            // Give the worker a moment to drop its file handle (Windows).
            tokio::time::sleep(Duration::from_millis(300)).await;
            let _ = std::fs::remove_file(&part_path);
            if delete_final {
                let _ = std::fs::remove_file(&file_path);
            }
            shared.tick();
        });
        Ok(())
    }

    pub fn pause_all(&self) {
        let ids: Vec<String> = {
            let items = self.downloads.lock().unwrap();
            items
                .iter()
                .filter(|download| download.status.is_active() || download.status == Status::Queued)
                .map(|download| download.id.clone())
                .collect()
        };
        for id in ids {
            let _ = self.pause(&id);
        }
    }

    pub fn resume_all(self: &Arc<Self>) {
        let ids: Vec<String> = {
            let mut items = self.downloads.lock().unwrap();
            let mut ids = Vec::new();
            for download in items.iter_mut() {
                // Pending captures keep waiting: they have no answer yet.
                if download.needs_target {
                    continue;
                }
                if download.status == Status::Paused || download.status == Status::Failed {
                    download.status = Status::Queued;
                    download.error = None;
                    download.manual_start = Some(false);
                    ids.push(download.id.clone());
                }
            }
            ids
        };
        for id in ids {
            self.emit_download(&id, "resumed");
        }
        self.tick();
    }

    pub fn clear_completed(self: &Arc<Self>) {
        let ids: Vec<String> = {
            let items = self.downloads.lock().unwrap();
            items
                .iter()
                .filter(|download| {
                    download.status == Status::Completed || download.status == Status::Canceled
                })
                .map(|download| download.id.clone())
                .collect()
        };
        for id in ids {
            let _ = self.remove(&id, false);
        }
    }

    pub fn open_item(&self, id: &str) -> Result<(), String> {
        let download = self.get(id).ok_or_else(|| "Download not found".to_string())?;
        if download.status == Status::Completed {
            open_external(&download.file_path);
        } else {
            open_external(&download.dir);
        }
        Ok(())
    }

    pub fn reveal_item(&self, id: &str) -> Result<(), String> {
        let download = self.get(id).ok_or_else(|| "Download not found".to_string())?;
        if download.status == Status::Completed {
            reveal_in_folder(&download.file_path);
        } else {
            reveal_in_folder(&download.part_path);
        }
        Ok(())
    }

    // ------------------------------------------------------------ work pool

    /// Which worker is streaming which range (used by the queue of workers).
    pub fn claim_work(&self, id: &str) -> Option<usize> {
        let mut downloads = self.downloads.lock().unwrap();
        let record = downloads.iter_mut().find(|download| download.id == id)?;
        let mut claims = self.claims.lock().unwrap();
        let taken = claims.entry(id.to_string()).or_default();
        job::claim_from(record, taken)
    }

    pub fn release_claim(&self, id: &str, index: usize) {
        if let Some(taken) = self.claims.lock().unwrap().get_mut(id) {
            taken.remove(&index);
        }
    }

    pub fn clear_claims(&self, id: &str) {
        self.claims.lock().unwrap().remove(id);
    }

    pub fn segment_pos(&self, id: &str, index: usize) -> Option<u64> {
        let downloads = self.downloads.lock().unwrap();
        let record = downloads.iter().find(|download| download.id == id)?;
        record.segments.get(index).map(|segment| segment.pos)
    }

    pub fn segment_end(&self, id: &str, index: usize) -> Option<u64> {
        let downloads = self.downloads.lock().unwrap();
        let record = downloads.iter().find(|download| download.id == id)?;
        record.segments.get(index).map(|segment| segment.end)
    }

    /// The token bucket a worker must pass through: the per-download limit when
    /// one is set, otherwise the global one.
    pub fn limiter_for(&self, id: &str, limit: u64) -> Arc<SpeedLimiter> {
        if limit == 0 {
            return self.limiter.clone();
        }
        let mut limiters = self.limiters.lock().unwrap();
        if let Some((rate, limiter)) = limiters.get(id).cloned() {
            if rate == limit {
                return limiter;
            }
            limiter.set_rate(limit);
            limiters.insert(id.to_string(), (limit, limiter.clone()));
            return limiter;
        }
        let limiter = Arc::new(SpeedLimiter::new(limit));
        limiters.insert(id.to_string(), (limit, limiter.clone()));
        limiter
    }

    // ------------------------------------------------------------- settings

    pub fn update_settings(&self, patch: &Value) -> Settings {
        let mut settings = self.settings();
        let previous_agent = settings.user_agent.clone();
        let previous_proxy = settings.proxy.clone();
        if let Some(dir) = patch.get("downloadDir").and_then(|value| value.as_str()) {
            if !dir.trim().is_empty() {
                settings.download_dir = dir.trim().to_string();
            }
        }
        if let Some(value) = patch.get("maxConcurrent").and_then(|value| value.as_u64()) {
            settings.max_concurrent = (value as u32).clamp(1, 20);
        }
        if let Some(value) = patch.get("connections").and_then(|value| value.as_u64()) {
            settings.connections = (value as u32).clamp(1, 32);
        }
        if let Some(value) = patch.get("speedLimit") {
            let limit = value
                .as_u64()
                .or_else(|| value.as_f64().map(|number| number.max(0.0) as u64))
                .unwrap_or(settings.speed_limit);
            settings.speed_limit = limit;
        }
        if let Some(value) = patch.get("autoResume").and_then(|value| value.as_bool()) {
            settings.auto_resume = value;
        }
        if let Some(value) = patch.get("notifyOnComplete").and_then(|value| value.as_bool()) {
            settings.notify_on_complete = value;
        }
        if let Some(value) = patch.get("theme").and_then(|value| value.as_str()) {
            if matches!(value, "dark" | "light" | "system") {
                settings.theme = value.to_string();
            }
        }
        if let Some(value) = patch.get("accent").and_then(|value| value.as_str()) {
            if matches!(value, "violet" | "cyan" | "emerald" | "amber" | "rose" | "blue") {
                settings.accent = value.to_string();
            }
        }
        if let Some(value) = patch.get("clipboardWatch").and_then(|value| value.as_bool()) {
            settings.clipboard_watch = value;
        }
        if let Some(value) = patch.get("launchAtLogin").and_then(|value| value.as_bool()) {
            settings.launch_at_login = value;
            apply_autostart(value);
        }
        if let Some(value) = patch.get("userAgent").and_then(|value| value.as_str()) {
            settings.user_agent = value.trim().to_string();
        }
        if let Some(value) = patch.get("proxy").and_then(|value| value.as_str()) {
            settings.proxy = value.trim().to_string();
        }
        if let Some(value) = patch.get("maxRetries").and_then(|value| value.as_u64()) {
            settings.max_retries = (value as u32).clamp(1, 50);
        }
        if let Some(value) = patch.get("autoSort").and_then(|value| value.as_bool()) {
            settings.auto_sort = value;
        }
        if let Some(value) = patch.get("duplicateCheck").and_then(|value| value.as_bool()) {
            settings.duplicate_check = value;
        }
        if let Some(value) = patch.get("scheduleEnabled").and_then(|value| value.as_bool()) {
            settings.schedule_enabled = value;
        }
        if let Some(value) = patch.get("scheduleStart").and_then(|value| value.as_str()) {
            if crate::util::minutes_of_day(value).is_some() || value.is_empty() {
                settings.schedule_start = value.to_string();
            }
        }
        if let Some(value) = patch.get("scheduleEnd").and_then(|value| value.as_str()) {
            if crate::util::minutes_of_day(value).is_some() || value.is_empty() {
                settings.schedule_end = value.to_string();
            }
        }
        if let Some(value) = patch.get("scheduleLimit") {
            let limit = value
                .as_u64()
                .or_else(|| value.as_f64().map(|number| number.max(0.0) as u64))
                .unwrap_or(settings.schedule_limit);
            settings.schedule_limit = limit;
        }
        if let Some(value) = patch.get("utcOffsetMinutes").and_then(|value| value.as_i64()) {
            settings.utc_offset_minutes = value.clamp(-14 * 60, 14 * 60);
        }
        if let Some(value) = patch.get("shutdownWhenDone").and_then(|value| value.as_bool()) {
            settings.shutdown_when_done = value;
        }
        if let Some(value) = patch.get("onCompleteCommand").and_then(|value| value.as_str()) {
            // The command never reaches a shell (SEC-11), but refuse to persist
            // a line that cannot even be tokenized — say so, then keep the old
            // value rather than storing something that can never run.
            match crate::shelltok::split_command_line(value) {
                Ok(_) => settings.on_complete_command = value.to_string(),
                Err(error) => {
                    self.log(
                        "warn",
                        format!("settings.onCompleteCommand rejected ({error}); keeping previous value"),
                    );
                    self.toast(&format!("Completion command not saved: {error}"), "error");
                }
            }
        }
        if let Some(value) = patch.get("lowSpeedLimit") {
            let limit = value
                .as_u64()
                .or_else(|| value.as_f64().map(|number| number.max(0.0) as u64))
                .unwrap_or(settings.low_speed_limit);
            settings.low_speed_limit = limit;
        }
        if let Some(value) = patch.get("lowSpeedSeconds").and_then(|value| value.as_u64()) {
            settings.low_speed_seconds = value.clamp(5, 3600);
        }
        if let Some(value) = patch.get("lowSpeedAction").and_then(|value| value.as_str()) {
            if matches!(value, "pause" | "retry") {
                settings.low_speed_action = value.to_string();
            }
        }
        if let Some(value) = patch.get("turboMinutes").and_then(|value| value.as_u64()) {
            self.set_turbo(value);
        }
        if let Some(value) = patch.get("adaptiveConnections").and_then(|value| value.as_bool()) {
            settings.adaptive_connections = value;
        }
        if let Some(value) = patch.get("allowLan").and_then(|value| value.as_bool()) {
            settings.allow_lan = value;
        }
        if let Some(value) = patch.get("closeToTray").and_then(|value| value.as_bool()) {
            settings.close_to_tray = value;
        }
        if let Some(value) = patch.get("maxPerHost").and_then(|value| value.as_u64()) {
            settings.max_per_host = value.min(64) as u32;
            self.hosts.set_cap(settings.max_per_host);
        }
        if let Some(value) = patch.get("soundEnabled").and_then(|value| value.as_bool()) {
            settings.sound_enabled = value;
        }
        if let Some(value) = patch.get("openFolderOnComplete").and_then(|value| value.as_bool()) {
            settings.open_folder_on_complete = value;
        }
        if let Some(value) = patch.get("inboxEnabled").and_then(|value| value.as_bool()) {
            settings.inbox_enabled = value;
        }
        if let Some(value) = patch.get("inboxDir").and_then(|value| value.as_str()) {
            settings.inbox_dir = value.trim().to_string();
        }
        if let Some(value) = patch.get("scanOnComplete").and_then(|value| value.as_bool()) {
            settings.scan_on_complete = value;
        }
        if let Some(value) = patch.get("scanCommand").and_then(|value| value.as_str()) {
            settings.scan_command = value.trim().to_string();
        }
        if let Some(value) = patch.get("scanExtensions").and_then(|value| value.as_str()) {
            settings.scan_extensions = value.trim().to_string();
        }
        if let Some(value) = patch.get("webhookUrl").and_then(|value| value.as_str()) {
            settings.webhook_url = value.trim().to_string();
        }
        if let Some(value) = patch.get("webhookSecret").and_then(|value| value.as_str()) {
            settings.webhook_secret = value.trim().to_string();
        }
        if let Some(value) = patch.get("soundPack").and_then(|value| value.as_str()) {
            if matches!(value, "chime" | "soft" | "blip" | "arcade") {
                settings.sound_pack = value.to_string();
            }
        }
        if let Some(value) = patch.get("soundVolume").and_then(|value| value.as_u64()) {
            settings.sound_volume = value.min(100) as u32;
        }
        if let Some(value) = patch.get("soundOnComplete").and_then(|value| value.as_bool()) {
            settings.sound_on_complete = value;
        }
        if let Some(value) = patch.get("soundOnError").and_then(|value| value.as_bool()) {
            settings.sound_on_error = value;
        }
        if let Some(value) = patch.get("soundOnAllDone").and_then(|value| value.as_bool()) {
            settings.sound_on_all_done = value;
        }
        if let Some(value) = patch.get("soundOnAdd").and_then(|value| value.as_bool()) {
            settings.sound_on_add = value;
        }
        if let Some(value) = patch.get("apiToken").and_then(|value| value.as_str()) {
            let before = settings.api_token.clone();
            settings.api_token = value.trim().to_string();
            if settings.api_token.is_empty() && !before.is_empty() {
                self.toast("API token removed — the loopback API is open again", "error");
            } else if settings.api_token != before {
                self.toast("API token updated — every call now needs it", "info");
            }
        }
        if let Some(value) = patch.get("pairingCode").and_then(|value| value.as_str()) {
            let code = normalise_pairing_code(value);
            if code.len() == 8 && code != settings.pairing_code {
                // Typing or generating a code in Settings opens a fresh window;
                // without this the UI would show a code the engine already refuses.
                settings.pairing_code = code;
                settings.pairing_expires_at = pairing_window_end(now_ms());
            }
        }
        if let Some(value) = patch.get("askWhereToSave").and_then(|value| value.as_bool()) {
            settings.ask_where_to_save = value;
        }
        if let Some(value) = patch.get("doneDialog").and_then(|value| value.as_bool()) {
            settings.done_dialog = value;
        }
        if let Some(value) = patch.get("hfToken").and_then(|value| value.as_str()) {
            // SEC-06: the token never reaches state.json; secrets live in the
            // backing store (OS credential store / 0600 secrets file). On store
            // failure this falls back to plaintext persistence — loudly —
            // because silently dropping the user's token is worse.
            let trimmed = value.trim();
            if trimmed.is_empty() {
                if let Err(error) = crate::secrets::delete(crate::secrets::HF_TOKEN) {
                    log::warn!("SEC-06: the secret store refused to delete hf_token ({error})");
                    self.toast("The token was cleared from the UI but the secret store refused to delete it", "error");
                } else {
                    self.toast("Hugging Face token removed from the secret store", "info");
                }
            } else if let Err(error) = crate::secrets::set(crate::secrets::HF_TOKEN, trimmed) {
                log::warn!(
                    "SEC-06: the secret store refused to write hf_token ({error}); keeping it in state.json unprotected until the store works"
                );
                settings.hf_token = trimmed.to_string();
                self.toast("The secret store refused the token — kept unprotected in state.json; fix the store", "error");
            } else {
                self.toast("Hugging Face token stored in the OS credential store / secrets file", "info");
            }
            if trimmed.is_empty() || crate::secrets::get(crate::secrets::HF_TOKEN).as_deref() == Some(trimmed) {
                settings.hf_token.clear();
            }
        }
        if let Some(value) = patch.get("hfMirror").and_then(|value| value.as_str()) {
            settings.hf_mirror = value.trim().to_string();
        }
        if let Some(value) = patch.get("ytDlpBin").and_then(|value| value.as_str()) {
            settings.yt_dlp_bin = value.trim().to_string();
        }
        // The exact extension origin recorded at pair time (F-03 / SEC-03). The
        // pair handler normalises it before sending; empty clears the pin and
        // returns the gate to the legacy prefix behaviour.
        if let Some(value) = patch.get("pairedExtensionOrigin").and_then(|value| value.as_str()) {
            settings.paired_extension_origin = value.trim().to_string();
        }
        // AutoPilot pipelines: the UI sends the whole list, so replacing it is
        // the only operation. Invalid entries are dropped instead of failing the
        // whole save.
        if let Some(value) = patch.get("pipelines") {
            if let Some(list) = value.as_array() {
                let mut pipelines: Vec<crate::pilot::Pipeline> = Vec::new();
                for item in list {
                    if let Ok(pipeline) = serde_json::from_value::<crate::pilot::Pipeline>(item.clone()) {
                        if !pipeline.name.trim().is_empty() {
                            pipelines.push(pipeline);
                        }
                    }
                }
                pipelines.truncate(40);
                settings.pipelines = pipelines;
            }
        }
        if let Some(value) = patch.get("uploadUrl").and_then(|value| value.as_str()) {
            settings.upload_url = value.trim().to_string();
        }
        if let Some(value) = patch.get("uploadUser").and_then(|value| value.as_str()) {
            settings.upload_user = value.trim().to_string();
        }
        if let Some(value) = patch.get("uploadPassword").and_then(|value| value.as_str()) {
            settings.upload_password = value.to_string();
        }
        if let Some(value) = patch.get("watchers") {
            if let Ok(watchers) = serde_json::from_value::<Vec<crate::types::Watcher>>(value.clone()) {
                settings.watchers = watchers.into_iter().take(30).collect();
            }
        }
        if let Some(value) = patch.get("language").and_then(|value| value.as_str()) {
            if matches!(value, "en" | "ar" | "fr") {
                settings.language = value.to_string();
            }
        }
        if let Some(value) = patch.get("rules") {
            if let Ok(rules) = serde_json::from_value::<Vec<crate::types::Rule>>(value.clone()) {
                settings.rules = rules.into_iter().take(50).collect();
            }
        }
        // The save dialog's "remember this folder" map, edited from Settings.
        if let Some(value) = patch.get("categoryDirs").and_then(|value| value.as_object()) {
            settings.category_dirs = value
                .iter()
                .filter_map(|(key, value)| {
                    let key = key.trim().to_ascii_lowercase();
                    let dir = value.as_str().unwrap_or_default().trim().to_string();
                    (!key.is_empty() && !dir.is_empty()).then_some((key, dir))
                })
                .collect();
        }
        if let Some(value) = patch.get("minFreeDisk") {
            let bytes = value
                .as_u64()
                .or_else(|| value.as_f64().map(|number| number.max(0.0) as u64))
                .unwrap_or(settings.min_free_disk);
            settings.min_free_disk = bytes;
        }
        // SEC-01 / P7 (candidate): the mandatory-auth gate itself. The default
        // flip stays behind the P7 compatibility matrix; this is how it gets
        // turned on for a candidate install.
        if let Some(value) = patch.get("approvedDownloadRoots").and_then(|value| value.as_array()) {
            // Absolute paths only, no NUL bytes, bounded — an armed confinement
            // is a real boundary and must not carry a junk root that silently
            // means "nowhere" either.
            let mut roots: Vec<String> = Vec::new();
            let mut valid = true;
            for item in value {
                let Some(text) = item.as_str() else {
                    valid = false;
                    continue;
                };
                let trimmed = text.trim();
                let path = std::path::Path::new(trimmed);
                if trimmed.is_empty()
                    || trimmed.as_bytes().contains(&0)
                    || !path.is_absolute()
                    || roots.len() >= 32
                {
                    valid = false;
                    continue;
                }
                if !roots.iter().any(|existing: &String| existing == trimmed) {
                    roots.push(trimmed.to_string());
                }
            }
            if valid {
                let count = roots.len();
                if count == 0 {
                    self.toast("Destination confinement off — downloads may point anywhere", "error");
                } else {
                    self.toast(&format!("Download destinations confined to {count} approved root(s)"), "info");
                }
                settings.approved_download_roots = roots;
            } else {
                log::warn!("SEC-05: approvedDownloadRoots update refused (needs absolute paths, <= 32 entries, no NUL)");
                self.toast("Approved roots refused — every entry must be an absolute path", "error");
            }
        }
        if let Some(value) = patch.get("authRequired").and_then(|value| value.as_bool()) {
            if value != settings.auth_required {
                self.toast(
                    if value {
                        "Authentication required — every /api call now needs the Bearer token"
                    } else {
                        "Authentication disabled — the loopback API is open again"
                    },
                    if value { "info" } else { "error" },
                );
            }
            settings.auth_required = value;
        }
        // Flipping it on (or any write while it is on) must never strand the
        // install without credentials — mint a token in the same breath. The
        // pairing flow remains the way a second client gets one.
        if settings.auth_required && settings.api_token.trim().is_empty() {
            settings.api_token = new_api_token();
        }

        let network_changed = settings.user_agent != previous_agent
            || settings.proxy != previous_proxy;
        *self.settings.lock().unwrap() = settings.clone();
        self.limiter.set_rate(self.effective_speed_limit());
        if network_changed {
            self.rebuild_client();
        }
        self.save();
        self.log("info", "Settings updated");
        self.emit(json!({
            "type": "settings",
            "settings": crate::types::settings_for_client(&settings),
        }));
        settings
    }

    /// Speed limit that should be in force right now: the schedule window can
    /// override the plain global limit ("slow at night").
    pub fn effective_speed_limit(&self) -> u64 {
        if self.turbo_until() > now_ms() {
            return 0;
        }
        let settings = self.settings();
        if !settings.schedule_enabled || settings.schedule_limit == 0 {
            return settings.speed_limit;
        }
        let start = crate::util::minutes_of_day(&settings.schedule_start).unwrap_or(60);
        let end = crate::util::minutes_of_day(&settings.schedule_end).unwrap_or(420);
        let local = (now_ms() as i64 / 60_000 + settings.utc_offset_minutes).rem_euclid(1440);
        let inside = if start <= end {
            local >= start && local < end
        } else {
            local >= start || local < end
        };
        if inside {
            settings.schedule_limit
        } else {
            settings.speed_limit
        }
    }

    pub fn set_priority(self: &Arc<Self>, id: &str, priority: u8) -> Result<Download, String> {
        if self.get(id).is_none() {
            return Err("Download not found".to_string());
        }
        let priority = priority.min(PRIORITY_LOW);
        self.update(id, |download| download.priority = priority);
        self.emit_download(id, "status");
        self.save();
        self.tick();
        self.get(id).ok_or_else(|| "Download not found".to_string())
    }

    pub fn set_limit(&self, id: &str, limit: u64) -> Result<Download, String> {
        if self.get(id).is_none() {
            return Err("Download not found".to_string());
        }
        self.update(id, |download| download.limit = limit);
        {
            let mut limiters = self.limiters.lock().unwrap();
            if limit == 0 {
                limiters.remove(id);
            } else {
                limiters.insert(id.to_string(), (limit, Arc::new(SpeedLimiter::new(limit))));
            }
        }
        self.emit_download(id, "status");
        self.save();
        self.get(id).ok_or_else(|| "Download not found".to_string())
    }


    // ------------------------------------------------------------- watchers

    /// Poll watched feeds/pages at most once a minute; each watcher has its own
    /// 10-minute interval. Called from `tick`, so the UI never has to.
    /// Drop a link list (`links.txt`, a `.url`, an `.m3u8`) into the inbox folder
    /// and the ticker queues it, then archives the file to `inbox/.done/`.
    /// Only plain text lists are read here; JSON/metalink go through
    /// `POST /api/downloads/import` so one parser stays authoritative.
    fn check_inbox(self: &Arc<Self>) {
        let now = now_ms();
        {
            let last = self.inbox_checked_at.load(Ordering::Relaxed);
            if now.saturating_sub(last) < 60_000 {
                return;
            }
            self.inbox_checked_at.store(now, Ordering::Relaxed);
        }
        let settings = self.settings();
        if !settings.inbox_enabled {
            return;
        }
        let dir = if settings.inbox_dir.trim().is_empty() {
            std::path::PathBuf::from(&settings.download_dir).join("inbox")
        } else {
            std::path::PathBuf::from(settings.inbox_dir.trim())
        };
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let extension = path
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if !matches!(extension.as_str(), "txt" | "url" | "list" | "m3u" | "m3u8") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let mut added = 0;
            for line in text.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                if !(line.starts_with("http://") || line.starts_with("https://")) {
                    continue;
                }
                let input = AddInput {
                    url: line.to_string(),
                    mirrors: Vec::new(),
                    priority: None,
                    limit: None,
                    max_retries: None,
                    dir: None,
                    file_name: None,
                    connections: None,
                    checksum: None,
                    checksum_type: None,
                    headers: None,
                    start: true,
                };
                if self
                    .add_with_consent(input, crate::policy::Principal::Automation, true)
                    .is_ok()
                {
                    added += 1;
                }
            }
            let done = dir.join(".done");
            let _ = std::fs::create_dir_all(&done);
            if let Some(name) = path.file_name() {
                let _ = std::fs::rename(&path, done.join(name));
            }
            let name = path
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or("?")
                .to_string();
            self.log(
                "info",
                format!("inbox: {added} link(s) queued from {name}"),
            );
        }
    }

    pub fn check_watchers(self: &Arc<Self>) {
        let settings = self.settings();
        if settings.watchers.is_empty() {
            return;
        }
        let now = now_ms();
        if now.saturating_sub(self.watchers_checked_at.load(Ordering::Relaxed)) < 60_000 {
            return;
        }
        self.watchers_checked_at.store(now, Ordering::Relaxed);

        let due: Vec<usize> = settings
            .watchers
            .iter()
            .enumerate()
            .filter(|(_, watcher)| {
                watcher.enabled
                    && !watcher.url.trim().is_empty()
                    && now.saturating_sub(watcher.last_check) > 10 * 60_000
            })
            .map(|(index, _)| index)
            .collect();

        for index in due {
            let shared = self.clone();
            tokio::spawn(async move {
                shared.poll_watcher(index).await;
            });
        }
    }

    /// Force every watcher to run now (Settings → “Check now”).
    pub fn check_watchers_now(self: &Arc<Self>) {
        let count = self.settings().watchers.len();
        for index in 0..count {
            let shared = self.clone();
            tokio::spawn(async move {
                shared.poll_watcher(index).await;
            });
        }
    }

    async fn poll_watcher(self: Arc<Self>, index: usize) {
        let settings = self.settings();
        let Some(watcher) = settings.watchers.get(index).cloned() else {
            return;
        };
        let label = if watcher.name.trim().is_empty() {
            watcher.url.clone()
        } else {
            watcher.name.clone()
        };

        let client = self.client();
        let text = match client.get(&watcher.url).send().await {
            Ok(response) => match response.text().await {
                Ok(body) => body,
                Err(error) => {
                    self.log("warn", format!("Watcher {label}: {error}"));
                    return;
                }
            },
            Err(error) => {
                self.log("warn", format!("Watcher {label}: cannot fetch ({error})"));
                return;
            }
        };

        let needle = watcher.pattern.trim().trim_matches('*').to_lowercase();
        let mut seen = watcher.seen.clone();
        let mut added = 0usize;

        for url in extract_links(&text) {
            if !needle.is_empty() && !url.to_lowercase().contains(&needle) {
                continue;
            }
            if seen.iter().any(|known| known == &url) {
                continue;
            }
            let input = AddInput {
                url: url.clone(),
                mirrors: Vec::new(),
                priority: None,
                limit: None,
                max_retries: None,
                dir: if watcher.dir.trim().is_empty() {
                    None
                } else {
                    Some(watcher.dir.clone())
                },
                file_name: None,
                connections: None,
                checksum: None,
                checksum_type: None,
                headers: None,
                start: true,
            };
            match self.add_with_consent(input, crate::policy::Principal::Automation, true) {
                Ok(download) => {
                    added += 1;
                    seen.push(url);
                    self.log("success", format!("Watcher {label} → {}", download.file_name));
                }
                Err(_) => {
                    // Duplicate or invalid: remember it so we stop trying.
                    seen.push(url);
                }
            }
            if added >= 20 {
                break;
            }
        }

        let mut current = self.settings();
        if let Some(entry) = current.watchers.get_mut(index) {
            entry.last_check = now_ms();
            if seen.len() > 200 {
                let excess = seen.len() - 200;
                seen.drain(0..excess);
            }
            entry.seen = seen;
        }
        *self.settings.lock().unwrap() = current.clone();
        self.save();
        self.emit(json!({
            "type": "settings",
            "settings": crate::types::settings_for_client(&current),
        }));
        if added == 0 {
            self.log("info", format!("Watcher {label}: nothing new"));
        }
    }

    // --------------------------------------------------------------- upload

    /// Optional WebDAV upload once a file is complete (Nextcloud, ownCloud, a
    /// NAS…). Failures are logged, never fatal for the download.
    pub fn upload_after_finish(self: &Arc<Self>, record: &Download) {
        let settings = self.settings();
        if settings.upload_url.trim().is_empty() {
            return;
        }
        let shared = self.clone();
        let record = record.clone();
        let base = settings.upload_url.trim().trim_end_matches('/').to_string();
        let file_name = record.file_name.clone();
        let file_path = record.file_path.clone();
        let user = settings.upload_user.clone();
        let password = settings.upload_password.clone();

        tokio::spawn(async move {
            let target = format!(
                "{}/{}",
                base,
                file_name.replace(' ', "%20").replace('#', "%23")
            );
            let bytes = match tokio::fs::read(&file_path).await {
                Ok(bytes) => bytes,
                Err(error) => {
                    shared.log("warn", format!("Upload {file_name}: cannot read file ({error})"));
                    return;
                }
            };
            let size = bytes.len() as u64;
            let mut request = shared.client().put(&target).body(bytes);
            if !user.is_empty() {
                request = request.basic_auth(&user, Some(&password));
            }
            match request.send().await {
                Ok(response) if response.status().is_success() => {
                    shared.log(
                        "success",
                        format!(
                            "Uploaded {} ({}) to {}",
                            file_name,
                            crate::util::format_bytes(size),
                            base
                        ),
                    );
                }
                Ok(response) => shared.log(
                    "warn",
                    format!("Upload {file_name}: server said {}", response.status()),
                ),
                Err(error) => shared.log("warn", format!("Upload {file_name}: {error}")),
            }
        });
    }

    // ---------------------------------------------------------------- queue

    /// `false` when the configured free-space floor is not met. Cheap: the
    /// filesystem is asked at most once every three seconds.
    fn disk_guard_ok(&self, settings: &crate::types::Settings) -> bool {
        if settings.min_free_disk == 0 {
            return true;
        }
        let now = now_ms();
        if now.saturating_sub(self.disk_checked_at.load(Ordering::Relaxed)) < 3_000 {
            return self.disk_ok.load(Ordering::Relaxed) == 1;
        }
        let ok = fs2::available_space(&settings.download_dir)
            .map(|free| free >= settings.min_free_disk)
            .unwrap_or(true);
        self.disk_ok.store(u64::from(ok), Ordering::Relaxed);
        self.disk_checked_at.store(now, Ordering::Relaxed);
        ok
    }

    pub fn tick(self: &Arc<Self>) {
        let desired = self.effective_speed_limit();
        if self.limiter.rate() != desired {
            self.limiter.set_rate(desired);
        }
        let guard_settings = self.settings();
        let disk_ok = self.disk_guard_ok(&guard_settings);
        if !disk_ok {
            let now = now_ms();
            if now.saturating_sub(self.disk_warned_at.load(Ordering::Relaxed)) > 60_000 {
                self.disk_warned_at.store(now, Ordering::Relaxed);
                let free = fs2::available_space(&guard_settings.download_dir).unwrap_or(0);
                self.log(
                    "warn",
                    format!(
                        "Disk guard: {} free, below the {} floor — holding new downloads",
                        crate::util::format_bytes(free),
                        crate::util::format_bytes(guard_settings.min_free_disk)
                    ),
                );
            }
        }
        loop {
            if !disk_ok {
                break;
            }
            let max_concurrent = self.settings().max_concurrent.max(1) as usize;
            let (active, next) = {
                let items = self.downloads.lock().unwrap();
                let active = items
                    .iter()
                    .filter(|download| download.status.is_active())
                    .count();
                let next = items
                    .iter()
                    .filter(|download| {
                        download.status == Status::Queued && download.manual_start != Some(true)
                    })
                    .min_by_key(|download| (download.priority, download.created_at))
                    .map(|download| download.id.clone());
                (active, next)
            };
            if active >= max_concurrent {
                break;
            }
            let Some(id) = next else {
                break;
            };
            self.start_job(id);
        }
        self.measure_speeds();
        self.record_history();
        self.check_watchers();
        self.check_inbox();
        self.maybe_save();
    }

    /// One sample every ~2 seconds, capped at five minutes of history.
    fn record_history(&self) {
        let speed = {
            let items = self.downloads.lock().unwrap();
            items
                .iter()
                .filter(|download| download.status.is_active())
                .map(|download| download.speed)
                .sum::<f64>()
        };
        let mut history = self.history.lock().unwrap();
        if let Some((at, _)) = history.last() {
            if now_ms().saturating_sub(*at) < 1_900 {
                return;
            }
        }
        history.push((now_ms(), speed));
        let len = history.len();
        if len > 150 {
            history.drain(0..len - 150);
        }
    }

    fn start_job(self: &Arc<Self>, id: String) {
        if self.jobs.lock().unwrap().contains(&id) {
            return;
        }
        {
            let mut items = self.downloads.lock().unwrap();
            let Some(record) = items.iter_mut().find(|download| download.id == id) else {
                return;
            };
            if record.status != Status::Queued {
                return;
            }
            record.status = Status::Probing;
            record.error = None;
            record.speed = 0.0;
            record.attempts += 1;
            if record.started_at.is_none() {
                record.started_at = Some(now_ms());
            }
        }

        let (sender, receiver) = watch::channel(false);
        self.stops.lock().unwrap().insert(id.clone(), sender);
        self.jobs.lock().unwrap().insert(id.clone());
        self.emit_download(&id, "started");

        let shared = self.clone();
        tokio::spawn(async move {
            job::run_job(shared.clone(), id.clone(), receiver).await;
            shared.jobs.lock().unwrap().remove(&id);
            shared.stops.lock().unwrap().remove(&id);
            shared.emit_download(&id, "status");
            shared.save();
            shared.tick();
        });
    }

    fn measure_speeds(self: &Arc<Self>) {
        let now = Instant::now();
        let active: Vec<(String, u64, u64)> = {
            let items = self.downloads.lock().unwrap();
            items
                .iter()
                .filter(|download| download.status.is_active())
                .map(|download| (download.id.clone(), download.downloaded, download.size))
                .collect()
        };

        let mut samples = self.samples.lock().unwrap();
        let mut updates: Vec<(String, f64, Option<f64>)> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();

        for (id, bytes, size) in active {
            seen.insert(id.clone());
            match samples.get(&id).copied() {
                Some((previous, at)) => {
                    let elapsed = now.duration_since(at).as_secs_f64();
                    if elapsed >= 0.2 {
                        let instant = bytes.saturating_sub(previous) as f64 / elapsed;
                        let previous_speed = self
                            .get(&id)
                            .map(|download| download.speed)
                            .unwrap_or(0.0);
                        let speed = if previous_speed <= 0.0 {
                            instant
                        } else {
                            previous_speed * 0.65 + instant * 0.35
                        };
                        let eta = if size > 0 && speed > 1024.0 {
                            Some(size.saturating_sub(bytes) as f64 / speed)
                        } else {
                            None
                        };
                        updates.push((id.clone(), speed, eta));
                        samples.insert(id, (bytes, now));
                    }
                }
                None => {
                    samples.insert(id, (bytes, now));
                }
            }
        }
        samples.retain(|key, _| seen.contains(key));
        drop(samples);

        for (id, speed, eta) in updates {
            self.update(&id, |download| {
                download.speed = speed;
                download.eta = eta;
            });
            self.emit_download(&id, "progress");
        }

        self.guard_low_speed();
        self.adapt_connections(&self.settings());
    }

    /// Trim connections when a download's throughput collapses against its own
    /// peak — a busy origin often rewards fewer, fatter streams.
    fn adapt_connections(&self, settings: &crate::types::Settings) {
        if !settings.adaptive_connections {
            return;
        }
        let mut trims: Vec<(String, u32, f64, f64)> = Vec::new();
        {
            let mut peaks = self.peaks.lock().unwrap();
            let mut items = self.downloads.lock().unwrap();
            for download in items.iter_mut() {
                if !download.status.is_active() {
                    continue;
                }
                let peak = peaks
                    .entry(download.id.clone())
                    .or_insert_with(|| download.speed);
                if download.speed > *peak {
                    *peak = download.speed;
                }
                if download.connections > 2
                    && *peak > 1_500_000.0
                    && download.speed > 0.0
                    && download.speed < *peak * 0.45
                {
                    download.connections -= 2;
                    trims.push((
                        download.id.clone(),
                        download.connections,
                        download.speed,
                        *peak,
                    ));
                }
            }
            let live: Vec<String> = items.iter().map(|download| download.id.clone()).collect();
            peaks.retain(|id, _| live.contains(id));
        }
        for (id, connections, speed, peak) in trims {
            let name = self
                .get(&id)
                .map(|download| download.file_name)
                .unwrap_or_else(|| id.clone());
            self.log(
                "info",
                format!(
                    "Adaptive: {} dropped to {} connections ({:.1} MB/s vs {:.1} MB/s peak)",
                    name,
                    connections,
                    speed / 1_048_576.0,
                    peak / 1_048_576.0
                ),
            );
            self.emit_download(&id, "status");
            self.save();
        }
    }

    /// Watchdog: a download that stays under the configured
    /// rate for long enough is either paused or restarted from scratch.
    fn guard_low_speed(self: &Arc<Self>) {
        let settings = self.settings();
        if settings.low_speed_limit == 0 {
            self.slow_since.lock().unwrap().clear();
            return;
        }

        let now = Instant::now();
        let active: Vec<(String, f64)> = {
            let items = self.downloads.lock().unwrap();
            items
                .iter()
                .filter(|download| download.status == Status::Downloading)
                .map(|download| (download.id.clone(), download.speed))
                .collect()
        };

        let mut fired: Vec<String> = Vec::new();
        {
            let mut slow = self.slow_since.lock().unwrap();
            let mut seen: HashSet<String> = HashSet::new();
            for (id, speed) in &active {
                seen.insert(id.clone());
                if *speed < settings.low_speed_limit as f64 {
                    let since = *slow.entry(id.clone()).or_insert(now);
                    if now.duration_since(since).as_secs() >= settings.low_speed_seconds {
                        fired.push(id.clone());
                    }
                } else {
                    slow.remove(id);
                }
            }
            slow.retain(|key, _| seen.contains(key));
        }

        for id in fired {
            self.slow_since.lock().unwrap().remove(&id);
            let name = self
                .get(&id)
                .map(|download| download.file_name)
                .unwrap_or_else(|| id.clone());
            if settings.low_speed_action == "retry" {
                self.log("warn", format!("{name}: too slow, restarting from scratch"));
                self.toast(&format!("{name} is too slow — restarting"), "info");
                if let Some(sender) = self.stops.lock().unwrap().get(&id) {
                    let _ = sender.send(true);
                }
                self.update(&id, |download| {
                    download.segments.clear();
                    download.downloaded = 0;
                    download.status = Status::Queued;
                    download.speed = 0.0;
                    download.eta = None;
                    download.active_connections = 0;
                });
                self.emit_download(&id, "status");
            } else {
                self.log("warn", format!("{name}: too slow, pausing"));
                self.toast(&format!("{name} is too slow — paused"), "info");
                let _ = self.pause(&id);
            }
        }
    }
}

// ------------------------------------------------------------- OS integration

/// Spawn an opener without ever blocking the engine or panicking when the
/// program is missing (headless Linux boxes have no `xdg-open`).
fn launch(candidates: Vec<(String, Vec<String>)>) {
    std::thread::spawn(move || {
        for (program, args) in candidates {
            match Command::new(&program).args(&args).status() {
                Ok(status) if status.success() => return,
                _ => continue,
            }
        }
    });
}

/// Eight characters from an unambiguous alphabet (`A1B2C3D4`); the extension
/// compares the normalised form, so `a1b2-c3d4` works too.
pub fn new_pairing_code() -> String {
    // No 0/O/1/I: the code is meant to be read out loud or typed on a phone.
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let bytes = uuid::Uuid::new_v4().into_bytes();
    bytes
        .iter()
        .take(8)
        .map(|byte| ALPHABET[(*byte as usize) % ALPHABET.len()] as char)
        .collect()
}

/// How long a pairing code stays usable after it is generated.
///
/// Ten minutes is long enough to read a code off the desktop and type it into a
/// browser, and short enough that a code photographed last week is worthless.
pub const PAIR_WINDOW_MS: u64 = 10 * 60 * 1000;

/// Wrong codes one window tolerates; the attempt after the twentieth is 429.
pub const PAIR_MAX_ATTEMPTS: u32 = 20;

/// How long an event-stream ticket lives. Long enough for a page to open the
/// stream after the request that minted it returns; short enough that a ticket
/// found in a log a minute later is worthless.
pub const EVENT_TICKET_TTL_MS: u64 = 30 * 1000;

/// Tickets kept in memory at once. A page opens one stream; a hundred concurrent
/// tickets is already an abuse signal, so the store is hard-capped.
pub const EVENT_TICKET_LIMIT: usize = 100;

/// Is `expires_at` in the past? `0` means "no window was ever opened", which is
/// treated the same way: a code nobody timetabled cannot be trusted.
pub fn pairing_expired(expires_at: u64, now: u64) -> bool {
    expires_at == 0 || now >= expires_at
}

/// End of a window that starts now.
pub fn pairing_window_end(now: u64) -> u64 {
    now.saturating_add(PAIR_WINDOW_MS)
}

/// May the caller try another code? `count` is how many wrong codes were tried
/// in the window that began at `window_start`. A stale window resets itself.
pub fn pairing_attempt_allowed(count: u32, window_start: u64, now: u64) -> bool {
    if window_start == 0 || now.saturating_sub(window_start) >= PAIR_WINDOW_MS {
        return true;
    }
    count < PAIR_MAX_ATTEMPTS
}

/// Strip the dashes and spaces a human types along with the code.
pub fn normalise_pairing_code(raw: &str) -> String {
    raw.chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase()
}

/// A 32-character bearer token for the extension (only generated while pairing).
pub fn new_api_token() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Host part of a URL, or an empty string when the URL is unusable.
fn host_of(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|parsed| parsed.host_str().map(str::to_string))
        .unwrap_or_default()
}

/// Turn the configured completion hook into a pending approval. Nothing runs
/// here — the human decides in the UI, and only the approval consumes itself.
/// The shell is never involved: the command is tokenized into argv and exec'd
/// directly (audit F-20 / SEC-11).
pub fn run_completion_command(shared: &std::sync::Arc<Shared>, command: &str, download: &Download) {
    let command = command.trim();
    if command.is_empty() {
        return;
    }
    let argv = match crate::shelltok::split_command_line(command) {
        Ok(argv) => argv,
        Err(error) => {
            shared.log(
                "warn",
                format!("exec.invalid onCompleteCommand ({error}); the command was not queued"),
            );
            return;
        }
    };
    let env = vec![
        ("GETWORT_FILE".to_string(), download.file_path.clone()),
        ("GETWORT_NAME".to_string(), download.file_name.clone()),
        ("GETWORT_DIR".to_string(), download.dir.clone()),
        ("GETWORT_URL".to_string(), download.url.clone()),
        ("GETWORT_SIZE".to_string(), download.size.to_string()),
    ];
    let resource = format!("completion of {}", download.file_name);
    if let Err(error) =
        shared.request_exec_approval("on-complete-command", argv, env, resource)
    {
        shared.log("warn", format!("exec.not-queued ({error})"));
    }
}

/// Ask the OS to power off. The caller decides *when* (empty queue only).
pub fn shutdown_machine() {
    std::thread::spawn(move || {
        #[cfg(target_os = "windows")]
        let _ = Command::new("shutdown").args(["/s", "/t", "60"]).status();
        #[cfg(not(target_os = "windows"))]
        {
            if Command::new("systemctl").arg("poweroff").status().is_err() {
                let _ = Command::new("shutdown").arg("-h").arg("now").status();
            }
        }
    });
}

/// The `reg` argv for the per-user Run key.
///
/// Pure on purpose: the string is the part that can be wrong, and a test on
/// another platform can still assert it without touching a registry. Only the
/// Windows build calls it outside tests, so it does not exist on other release
/// targets.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn autostart_run_key_args(exe: &str, enabled: bool) -> Vec<String> {
    let run_key = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    if enabled {
        vec![
            "add".to_string(),
            run_key.to_string(),
            "/v".to_string(),
            "GetWort".to_string(),
            "/t".to_string(),
            "REG_SZ".to_string(),
            "/d".to_string(),
            exe.to_string(),
            "/f".to_string(),
        ]
    } else {
        vec![
            "delete".to_string(),
            run_key.to_string(),
            "/v".to_string(),
            "GetWort".to_string(),
            "/f".to_string(),
        ]
    }
}

/// The XDG autostart file body. Quoted, because a path with spaces is the
/// normal case on a desktop.
pub(crate) fn autostart_desktop_entry(exe: &str) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=GetWort\nComment=Download manager\nExec=\"{exe}\"\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
    )
}

/// Start with the system, or stop doing that.
///
/// Windows: the per-user `Run` key. Linux: an XDG autostart entry. Both are
/// best-effort — a locked-down machine may refuse, and that must never stop the
/// engine from running. The path is the executable that is running now, so a
/// portable folder keeps pointing at itself.
pub fn apply_autostart(enabled: bool) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let exe = exe.to_string_lossy().to_string();

    #[cfg(target_os = "windows")]
    {
        // `reg` with a fixed argv, never through a shell: the only variable part
        // is our own executable path.
        launch(vec![(
            "reg".to_string(),
            autostart_run_key_args(&exe, enabled),
        )]);
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let Some(home) = std::env::var_os("HOME") else {
            return;
        };
        let dir = std::path::PathBuf::from(home).join(".config/autostart");
        let file = dir.join("getwort.desktop");
        if enabled {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(file, autostart_desktop_entry(&exe));
        } else {
            let _ = std::fs::remove_file(file);
        }
    }

    #[cfg(target_os = "macos")]
    {
        // A LaunchAgent plist would go in ~/Library/LaunchAgents. Not written
        // here: it needs launchd to load it, and nothing tests that.
        let _ = (enabled, exe);
    }
}

pub fn open_external(path: &str) {
    #[cfg(target_os = "windows")]
    // `explorer.exe <target>` handles both files and http(s) URLs as a single
    // argv element. `cmd /c start` re-parsed the target as command lines, which
    // made a path with `&` or `%` an injection vector (audit F-04).
    let candidates = vec![(
        "explorer.exe".to_string(),
        vec![path.to_string()],
    )];
    #[cfg(target_os = "macos")]
    let candidates = vec![("open".to_string(), vec![path.to_string()])];
    #[cfg(all(unix, not(target_os = "macos")))]
    let candidates = vec![
        ("xdg-open".to_string(), vec![path.to_string()]),
        ("gio".to_string(), vec!["open".to_string(), path.to_string()]),
    ];
    launch(candidates);
}

pub fn reveal_in_folder(path: &str) {
    #[cfg(target_os = "windows")]
    let candidates = vec![(
        "explorer.exe".to_string(),
        vec![format!("/select,{path}")],
    )];
    #[cfg(target_os = "macos")]
    let candidates = vec![("open".to_string(), vec!["-R".to_string(), path.to_string()])];
    #[cfg(all(unix, not(target_os = "macos")))]
    let candidates = {
        let folder = std::path::Path::new(path)
            .parent()
            .map(|parent| parent.to_string_lossy().to_string())
            .unwrap_or_else(|| ".".to_string());
        vec![
            ("xdg-open".to_string(), vec![folder.clone()]),
            ("gio".to_string(), vec!["open".to_string(), folder]),
        ]
    };
    launch(candidates);
}


/// Pull http(s) links out of an RSS/Atom feed or an HTML page. Deliberately
/// tiny: `<link>`, `<enclosure url>`, `href=` and `url=` attributes.
pub fn extract_links(text: &str) -> Vec<String> {
    fn push(list: &mut Vec<String>, value: &str) {
        let value = value.trim().trim_matches(|c| c == '"' || c == '\'').trim();
        if (value.starts_with("http://") || value.starts_with("https://"))
            && !list.iter().any(|known| known == value)
        {
            list.push(value.to_string());
        }
    }

    let mut links: Vec<String> = Vec::new();

    // <link href="…"> (Atom) and <link>…</link> (RSS)
    let mut rest = text;
    while let Some(open) = rest.find("<link") {
        let after = &rest[open..];
        let Some(tag_end) = after.find('>') else { break };
        let tag = &after[..tag_end];
        if let Some(start) = tag.find("href=\"") {
            let value = &tag[start + 6..];
            if let Some(end) = value.find('"') {
                push(&mut links, &value[..end]);
            }
        } else {
            let body = &after[tag_end + 1..];
            if let Some(close) = body.find("</link>") {
                push(&mut links, &body[..close]);
            }
        }
        rest = &after[tag_end + 1..];
    }

    // <enclosure url="…"> and every href= on the page.
    for marker in ["url=\"", "href=\""] {
        let mut cursor = 0;
        while let Some(found) = text[cursor..].find(marker) {
            let start = cursor + found + marker.len();
            let tail = &text[start..];
            let Some(end) = tail.find('"') else { break };
            push(&mut links, &tail[..end]);
            cursor = start + end + 1;
        }
    }

    links
}

#[cfg(test)]
mod manager_tests {
    use super::*;

    #[test]
    fn extracts_links_from_feeds_and_pages() {
        let rss = r#"
            <rss><channel>
              <item><title>Ep 12</title><link>https://cdn.example/ep12.mp3</link></item>
              <item><enclosure url="https://cdn.example/ep13.mp3" type="audio/mpeg"/></item>
            </channel></rss>"#;
        let links = extract_links(rss);
        assert!(links.iter().any(|link| link == "https://cdn.example/ep12.mp3"));
        assert!(links.iter().any(|link| link == "https://cdn.example/ep13.mp3"));

        let page = r#"<a href="https://files.example/a.iso">a</a><a href="/relative">b</a>"#;
        let links = extract_links(page);
        assert_eq!(links, vec!["https://files.example/a.iso".to_string()]);

        // No duplicates, and js: links are ignored.
        let twice = r#"<a href="https://x.example/1.zip">1</a><a href="https://x.example/1.zip">1</a><a href="javascript:void(0)">j</a>"#;
        assert_eq!(extract_links(twice).len(), 1);
    }
}

#[cfg(test)]
mod autostart_tests {
    use super::{autostart_desktop_entry, autostart_run_key_args};

    #[test]
    fn enabling_writes_the_run_key() {
        let args = autostart_run_key_args("C:\\Apps\\getwort.exe", true);
        assert_eq!(args[0], "add");
        assert_eq!(args[1], "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run");
        assert_eq!(args[2], "/v");
        assert_eq!(args[3], "GetWort");
        assert_eq!(args[6], "/d");
        assert_eq!(args[7], "C:\\Apps\\getwort.exe");
        assert_eq!(args.last().map(String::as_str), Some("/f"));
    }

    #[test]
    fn disabling_deletes_the_run_key() {
        let args = autostart_run_key_args("/opt/getwort", false);
        assert_eq!(args[0], "delete");
        assert_eq!(args[3], "GetWort");
        assert!(args.contains(&"/f".to_string()));
        // Deleting must never carry a value: that would recreate the key.
        assert!(!args.contains(&"/d".to_string()));
    }

    #[test]
    fn the_desktop_entry_quotes_a_path_with_spaces() {
        let entry = autostart_desktop_entry("/home/me/My Apps/getwort");
        assert!(entry.starts_with("[Desktop Entry]\n"));
        assert!(entry.contains("Exec=\"/home/me/My Apps/getwort\""));
        assert!(entry.contains("Type=Application"));
        assert!(entry.ends_with("\n"));
    }

    #[test]
    fn the_desktop_entry_has_one_line_per_key() {
        let entry = autostart_desktop_entry("/usr/bin/getwort");
        let lines: Vec<&str> = entry.lines().collect();
        assert_eq!(lines[0], "[Desktop Entry]");
        assert!(lines.iter().all(|line| !line.trim().is_empty()));
        assert!(lines.iter().filter(|line| line.contains('=')).count() >= 5);
    }
}

/// Audit S4: the pair code is a 40-bit secret, so it gets a lifetime and a
/// ceiling on guesses. These are the pure decisions behind `/api/pair`.
#[cfg(test)]
mod pairing_tests {
    use super::*;

    const NOW: u64 = 1_700_000_000_000;

    #[test]
    fn pairing_expires_at_the_boundary() {
        // No window recorded is not an open window.
        assert!(pairing_expired(0, NOW));
        assert!(!pairing_expired(NOW + 1, NOW));
        assert!(pairing_expired(NOW, NOW));
        assert!(pairing_expired(NOW - 1, NOW));
    }

    #[test]
    fn window_lasts_ten_minutes() {
        assert_eq!(PAIR_WINDOW_MS, 600_000);
        assert_eq!(pairing_window_end(NOW), NOW + 600_000);
        // The code stops working exactly when the window does.
        assert!(!pairing_expired(pairing_window_end(NOW), NOW));
        assert!(pairing_expired(pairing_window_end(NOW), NOW + 600_000));
    }

    #[test]
    fn guesses_are_capped_inside_one_window() {
        // `count` is how many wrong codes the caller has already tried: twenty of
        // them are tolerated, and the twenty-first is the one that is refused.
        assert!(pairing_attempt_allowed(0, NOW, NOW));
        assert!(pairing_attempt_allowed(PAIR_MAX_ATTEMPTS - 1, NOW, NOW));
        assert!(!pairing_attempt_allowed(PAIR_MAX_ATTEMPTS, NOW, NOW));
        assert!(!pairing_attempt_allowed(u32::MAX, NOW, NOW));
    }

    #[test]
    fn a_stale_window_forgets_the_attempts() {
        assert!(pairing_attempt_allowed(PAIR_MAX_ATTEMPTS, 0, NOW));
        assert!(pairing_attempt_allowed(
            PAIR_MAX_ATTEMPTS,
            NOW - PAIR_WINDOW_MS,
            NOW
        ));
        assert!(pairing_attempt_allowed(
            u32::MAX,
            NOW - PAIR_WINDOW_MS - 1,
            NOW
        ));
    }

    #[test]
    fn a_fresh_code_opens_a_window() {
        let code = new_pairing_code();
        // Spaces and capital letters are what a human types; they must all
        // normalise to the same eight characters the engine stores and compares.
        let typed = format!(" {} ", code.to_uppercase());
        assert_eq!(normalise_pairing_code(&typed), normalise_pairing_code(&code));
        assert_eq!(normalise_pairing_code(&typed).len(), 8);
        assert!(!normalise_pairing_code(&code).is_empty());
        assert!(pairing_expired(0, NOW), "a code with no window is refused");
    }
}
