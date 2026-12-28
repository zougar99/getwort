//! Shared data types. Field names are camelCase on the wire so the React UI
//! can consume them unchanged.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Queued,
    Probing,
    Downloading,
    Paused,
    Completed,
    Failed,
    Canceled,
}

impl Status {
    pub fn is_active(self) -> bool {
        matches!(self, Status::Probing | Status::Downloading)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Status::Queued => "queued",
            Status::Probing => "probing",
            Status::Downloading => "downloading",
            Status::Paused => "paused",
            Status::Completed => "completed",
            Status::Failed => "failed",
            Status::Canceled => "canceled",
        }
    }
}

/// A byte range of the remote file. `end` is exclusive; `end == 0` means the
/// server did not tell us the size and the stream defines the end.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Segment {
    pub start: u64,
    pub end: u64,
    pub pos: u64,
}

/// Queue priority, lower runs first.
pub const PRIORITY_HIGH: u8 = 0;
pub const PRIORITY_NORMAL: u8 = 1;
pub const PRIORITY_LOW: u8 = 2;

pub fn default_priority() -> u8 {
    PRIORITY_NORMAL
}

pub fn default_retries() -> u32 {
    8
}

pub fn default_low_speed_seconds() -> u64 {
    30
}

pub fn default_low_speed_action() -> String {
    "pause".to_string()
}

pub fn default_schedule_start() -> String {
    "01:00".to_string()
}

pub fn default_schedule_end() -> String {
    "07:00".to_string()
}

pub fn default_category() -> String {
    "other".to_string()
}

pub fn default_true() -> bool {
    true
}

/// Eight sockets to one server is enough to saturate most links without looking
/// like an attack; 0 in the settings turns the per-host cap off.
pub fn default_per_host() -> u32 {
    8
}

/// Which cue set the app plays: `chime`, `soft`, `blip` or `arcade`.
pub fn default_sound_pack() -> String {
    "chime".to_string()
}

/// Comfortable default volume; 0-100, the UI slider writes the same numbers.
pub fn default_sound_volume() -> u32 {
    55
}

pub fn default_language() -> String {
    "en".to_string()
}

/// A watched page or feed: new matching links are added automatically.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Watcher {
    #[serde(default)]
    pub name: String,
    /// RSS/Atom feed or a plain HTML page.
    #[serde(default)]
    pub url: String,
    /// Substring or `*`-glob the link must match (empty = everything).
    #[serde(default)]
    pub pattern: String,
    #[serde(default)]
    pub dir: String,
    #[serde(default)]
    pub enabled: bool,
    /// Links already queued or skipped; capped so state.json stays small.
    #[serde(default)]
    pub seen: Vec<String>,
    /// Unix ms of the last successful check.
    #[serde(default)]
    pub last_check: u64,
}

/// One "packagizer" rule: when the URL or the file name matches, override the
/// folder, priority, limit or connection count for that download.
///
/// Kept deliberately simple — a case-insensitive substring or glob — because a
/// rules engine you cannot read at a glance is a rules engine nobody uses.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// `url`, `host`, `name` or `ext`.
    #[serde(default)]
    pub field: String,
    /// Substring to look for; `*` works as a wildcard at both ends.
    #[serde(default)]
    pub pattern: String,
    /// Empty = keep the folder the download would have used anyway.
    #[serde(default)]
    pub dir: String,
    #[serde(default)]
    pub priority: Option<u8>,
    #[serde(default)]
    pub limit: Option<u64>,
    #[serde(default)]
    pub connections: Option<u32>,
}

/// The outcome of scanning a finished file (Prism §M9).
///
/// Serialised with a `result` tag so the UI can switch on it without guessing:
/// `{ "result": "infected", "detail": "…" }`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "result", rename_all = "lowercase")]
pub enum ScanVerdict {
    /// The scanner said the file is fine.
    Clean,
    /// The scanner named a threat. The file is **not** deleted: the user decides.
    Infected { detail: String },
    /// No scanner, a crashed scanner, or an exit code we cannot read. The file is
    /// left exactly where it is and the row says why.
    Error { detail: String },
    /// Switched off, or this file type is excluded from scanning.
    Skipped,
}

impl ScanVerdict {
    /// One word for a log line or a badge.
    pub fn label(&self) -> &'static str {
        match self {
            ScanVerdict::Clean => "clean",
            ScanVerdict::Infected { .. } => "infected",
            ScanVerdict::Error { .. } => "error",
            ScanVerdict::Skipped => "skipped",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Download {
    pub id: String,
    pub url: String,
    /// All sources for this file; `urls[0]` is what the user pasted.
    #[serde(default)]
    pub urls: Vec<String>,
    #[serde(default = "default_category")]
    pub category: String,
    #[serde(default = "default_priority")]
    pub priority: u8,
    /// Per-download ceiling in bytes/second; 0 means "use the global limit".
    #[serde(default)]
    pub limit: u64,
    #[serde(default = "default_retries")]
    pub max_retries: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub final_url: Option<String>,
    pub file_name: String,
    pub dir: String,
    pub file_path: String,
    pub part_path: String,
    pub size: u64,
    pub downloaded: u64,
    pub status: Status,
    pub created_at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<u64>,
    pub speed: f64,
    pub eta: Option<f64>,
    pub connections: u32,
    pub active_connections: u32,
    pub resumable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_modified: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checksum: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checksum_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verified: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub attempts: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headers: Option<HashMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manual_start: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_named: Option<bool>,
    /// Free-form note the user typed in the save dialog ("shown in the list").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Antivirus verdict for the finished file, when scanning is on (Prism §M9).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan: Option<ScanVerdict>,
    /// A captured link waiting for the user to say where it should go. It sits
    /// Paused; `POST /api/downloads/:id/target` clears this and starts it.
    #[serde(default)]
    pub needs_target: bool,
    pub segments: Vec<Segment>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub download_dir: String,
    pub max_concurrent: u32,
    pub connections: u32,
    pub speed_limit: u64,
    pub auto_resume: bool,
    pub theme: String,
    pub accent: String,
    pub notify_on_complete: bool,
    pub clipboard_watch: bool,
    pub launch_at_login: bool,
    /// Custom `User-Agent`; empty means the built-in one.
    #[serde(default)]
    pub user_agent: String,
    /// Proxy URL (`http://host:port`, `socks5://…`); empty means direct.
    #[serde(default)]
    pub proxy: String,
    /// Retry budget applied to new downloads.
    #[serde(default = "default_retries")]
    pub max_retries: u32,
    /// Put finished files into a per-category subfolder.
    #[serde(default)]
    pub auto_sort: bool,
    /// Refuse a URL that is already queued or downloading.
    #[serde(default)]
    pub duplicate_check: bool,
    /// Time window (local minutes) where a different speed limit applies.
    #[serde(default)]
    pub schedule_enabled: bool,
    #[serde(default = "default_schedule_start")]
    pub schedule_start: String,
    #[serde(default = "default_schedule_end")]
    pub schedule_end: String,
    #[serde(default)]
    pub schedule_limit: u64,
    /// Minutes east of UTC, sent by the UI so the schedule follows the clock.
    #[serde(default)]
    pub utc_offset_minutes: i64,
    /// Power the machine off once the queue is empty.
    #[serde(default)]
    pub shutdown_when_done: bool,
    /// Shell command run after a download completes.
    #[serde(default)]
    pub on_complete_command: String,
    /// Low-speed watchdog: below this rate (B/s) a download is considered stuck.
    #[serde(default)]
    pub low_speed_limit: u64,
    /// How long the download may stay below `low_speed_limit` before acting.
    #[serde(default = "default_low_speed_seconds")]
    pub low_speed_seconds: u64,
    /// `pause` or `retry` when the watchdog fires.
    #[serde(default = "default_low_speed_action")]
    pub low_speed_action: String,
    /// Packagizer rules, applied in order; the first match wins per field.
    #[serde(default)]
    pub rules: Vec<Rule>,
    /// Refuse to start a download when the disk has less than this many bytes
    /// free (0 = no guard). Protects big queues on small disks.
    #[serde(default)]
    pub min_free_disk: u64,
    /// UI language: `en`, `ar` (right-to-left) or `fr`.
    #[serde(default = "default_language")]
    pub language: String,
    /// Trim connections when the throughput collapses (per download).
    #[serde(default = "default_true")]
    pub adaptive_connections: bool,
    /// Sockets allowed to one host, shared by every download (0 = unlimited).
    #[serde(default = "default_per_host")]
    pub max_per_host: u32,
    /// Audio cues for downloads that finish, fail or drain the queue.
    #[serde(default = "default_true")]
    pub sound_enabled: bool,
    /// Desktop shell/UI: reveal the file in its folder the moment it finishes.
    #[serde(default)]
    pub open_folder_on_complete: bool,
    /// Queue every link list dropped into the inbox folder.
    #[serde(default)]
    pub inbox_enabled: bool,
    /// Inbox folder; empty means `<downloadDir>/inbox`.
    #[serde(default)]
    pub inbox_dir: String,
    /// POST a JSON body here when a download ends (empty = off).
    #[serde(default)]
    pub webhook_url: String,
    /// HMAC key for `X-GetWort-Signature` (empty = unsigned).
    #[serde(default)]
    pub webhook_secret: String,
    #[serde(default = "default_sound_pack")]
    pub sound_pack: String,
    /// 0-100; the UI slider writes it directly.
    #[serde(default = "default_sound_volume")]
    pub sound_volume: u32,
    #[serde(default = "default_true")]
    pub sound_on_complete: bool,
    #[serde(default = "default_true")]
    pub sound_on_error: bool,
    #[serde(default = "default_true")]
    pub sound_on_all_done: bool,
    /// A short blip when a link is accepted (off by default: it gets old fast).
    #[serde(default)]
    pub sound_on_add: bool,
    /// Watched feeds/pages, polled by the engine.
    #[serde(default)]
    pub watchers: Vec<Watcher>,
    /// When set, every /api call needs `Authorization: Bearer <token>`.
    #[serde(default)]
    pub api_token: String,
    /// Scan finished files with an external antivirus scanner (Prism §M9).
    #[serde(default)]
    pub scan_on_complete: bool,
    /// The scanner command. `{file}` is replaced by the path; empty means "use
    /// what the OS has" — Windows Defender, or `clamscan` from `PATH`.
    #[serde(default)]
    pub scan_command: String,
    /// Comma-separated extensions to scan (`.exe, .zip`). Empty scans everything.
    #[serde(default)]
    pub scan_extensions: String,
    /// Short code the browser extension trades for the API token (`/api/pair`).
    /// Generated on first run; read it in Settings → Browser integration.
    #[serde(default)]
    pub pairing_code: String,
    /// Unix ms when `pairing_code` stops working, or 0 when no window is open.
    ///
    /// The code used to live forever and was never cleared after a successful
    /// pair, which made it a permanent password to the API token (audit S4).
    #[serde(default)]
    pub pairing_expires_at: u64,
    /// The exact origin the paired browser extension presented at pair time
    /// (e.g. `chrome-extension://<id>`). `""` means "no origin recorded yet" —
    /// either the extension never sent one (older build) or nobody has paired
    /// since this field existed; the Host/Origin gate then falls back to the
    /// legacy scheme prefix and says so in the log. Once a pair records it,
    /// only this exact origin is served (audit F-03 / SEC-03).
    #[serde(default)]
    pub paired_extension_origin: String,
    /// Category → folder, learned by the "remember this folder" checkbox in the
    /// save dialog. Consulted before the auto-sort subfolder.
    #[serde(default)]
    pub category_dirs: HashMap<String, String>,
    /// Ask "where should this go?" when the browser extension captures a link.
    #[serde(default = "default_true")]
    pub ask_where_to_save: bool,
    /// Show the "Download complete" dialog when a file finishes.
    #[serde(default = "default_true")]
    pub done_dialog: bool,
    /// Hugging Face token, for gated repositories. Sent only to the Hub.
    #[serde(default)]
    pub hf_token: String,
    /// Hub base URL, e.g. `https://hf-mirror.com`. Empty = huggingface.co.
    #[serde(default)]
    pub hf_mirror: String,
    /// Where `yt-dlp` lives, for video/audio pages. Empty = "yt-dlp" on PATH.
    #[serde(default)]
    pub yt_dlp_bin: String,
    /// AutoPilot pipelines: what happens to a file after it finishes.
    #[serde(default)]
    pub pipelines: Vec<crate::pilot::Pipeline>,
    /// Destination confinement (R-05 / SEC-05, gate **not armed** until a UI
    /// lands): absolute directories downloads may be pointed at. Empty = no
    /// confinement — exactly like `authRequired` ships false until its
    /// compatibility matrix passes. Armed by an authenticated settings write;
    /// an empty list is "gate open", never "broken".
    #[serde(default)]
    pub approved_download_roots: Vec<String>,
    /// Mandatory authentication (SEC-01 / P7, default **off** until the P7
    /// compatibility matrix is complete and the flip is explicitly authorized).
    /// When set, every `/api` call except the discovery surface requires
    /// `Authorization: Bearer <token>`; an install with no token gets one
    /// minted at start (safe migration), so "required" never means "locked
    /// out forever" — the pairing flow is the door back in.
    #[serde(default)]
    pub auth_required: bool,
    /// Bind on every interface instead of loopback (pair it with a token).
    #[serde(default)]
    pub allow_lan: bool,
    /// Desktop shell: closing the window hides it to the tray instead of quitting.
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
    /// WebDAV collection to upload finished files to (empty = off).
    #[serde(default)]
    pub upload_url: String,
    #[serde(default)]
    pub upload_user: String,
    #[serde(default)]
    pub upload_password: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            download_dir: crate::config::default_download_dir_string(),
            max_concurrent: 3,
            connections: 8,
            speed_limit: 0,
            auto_resume: true,
            theme: "dark".to_string(),
            accent: "violet".to_string(),
            notify_on_complete: true,
            clipboard_watch: false,
            launch_at_login: false,
            user_agent: String::new(),
            proxy: String::new(),
            max_retries: default_retries(),
            auto_sort: false,
            duplicate_check: false,
            schedule_enabled: false,
            schedule_start: default_schedule_start(),
            schedule_end: default_schedule_end(),
            schedule_limit: 0,
            utc_offset_minutes: 0,
            shutdown_when_done: false,
            on_complete_command: String::new(),
            low_speed_limit: 0,
            low_speed_seconds: default_low_speed_seconds(),
            low_speed_action: default_low_speed_action(),
            rules: Vec::new(),
            min_free_disk: 0,
            language: default_language(),
            adaptive_connections: true,
            max_per_host: default_per_host(),
            sound_enabled: true,
            open_folder_on_complete: false,
            inbox_enabled: false,
            inbox_dir: String::new(),
            webhook_url: String::new(),
            webhook_secret: String::new(),
            sound_pack: default_sound_pack(),
            sound_volume: default_sound_volume(),
            sound_on_complete: true,
            sound_on_error: true,
            sound_on_all_done: true,
            sound_on_add: false,
            watchers: Vec::new(),
            api_token: String::new(),
            scan_on_complete: false,
            scan_command: String::new(),
            scan_extensions: String::new(),
            pairing_code: String::new(),
            paired_extension_origin: String::new(),
            auth_required: false,
            approved_download_roots: Vec::new(),
            pairing_expires_at: 0,
            yt_dlp_bin: String::new(),
            category_dirs: HashMap::new(),
            ask_where_to_save: true,
            done_dialog: true,
            hf_token: String::new(),
            hf_mirror: String::new(),
            pipelines: Vec::new(),
            allow_lan: false,
            close_to_tray: true,
            upload_url: String::new(),
            upload_user: String::new(),
            upload_password: String::new(),
        }
    }
}

/// Settings as a browser is allowed to see them: everything except the two
/// credentials.
///
/// The keys are **removed**, not blanked (audit S3/C4). A `""` in `apiToken` reads
/// like "no token is set", which is a different and dangerous statement; the
/// facts a browser may have live in `security` (`tokenRequired`, `pairing`).
/// `skip_serializing` on the fields would be wrong for the other direction:
/// `state.json` has to keep both.
pub fn settings_for_client(settings: &Settings) -> Value {
    let mut value = serde_json::to_value(settings).unwrap_or(Value::Null);
    if let Some(object) = value.as_object_mut() {
        object.remove("apiToken");
        object.remove("pairingCode");
        // SEC-06: the HF token now lives in the backing store, never in
        // state.json — but if a legacy install still carries one (store
        // failure at migration), it must not cross HTTP either.
        object.remove("hfToken");
    }
    value
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfo {
    pub platform: String,
    pub arch: String,
    pub hostname: String,
    pub cpu_count: usize,
    pub total_memory: u64,
    pub free_memory: u64,
    pub data_dir: String,
    pub download_dir: String,
    pub free_disk: u64,
    pub total_disk: u64,
    pub engine: String,
    pub version: String,
    pub desktop: bool,
    pub uptime: u64,
    /// Size of `state.json`, shown in Settings → About.
    #[serde(default)]
    pub state_bytes: u64,
    /// Unix ms until the speed limit is bypassed, or 0.
    #[serde(default)]
    pub turbo_until: u64,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    /// Bytes finished since the engine started.
    #[serde(default)]
    pub session_downloaded: u64,
    /// Bytes finished across every run, persisted in state.json.
    #[serde(default)]
    pub all_time_downloaded: u64,
    pub total: u64,
    pub active: u64,
    pub queued: u64,
    pub completed: u64,
    pub failed: u64,
    pub paused: u64,
    pub total_downloaded: u64,
    pub current_speed: f64,
}
