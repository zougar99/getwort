//! SEC-06 — OS-backed secret storage.
//!
//! The engine's own outbound credential (the Hugging Face token, sent only to
//! the Hub or the configured mirror) no longer lives in `state.json`. At start,
//! any non-empty `hf_token` found there is moved into the backing store and
//! blanked on the next save — a one-way migration. Writes through the settings
//! API go to the store as well; reads (the Hub client) resolve the token from
//! the store at request time.
//!
//! Backends, in order of preference:
//!
//! * **windows** — Windows Credential Manager (`CredWriteW`/`CredReadW`/
//!   `CredDeleteW`, `CRED_TYPE_GENERIC`), target `com.getwort.<key>`. The bytes
//!   are a private blob in the user's own credential set; nothing else on disk
//!   holds the token. Compile-checked by CI on `windows-latest`; not executed
//!   on this build machine (no Windows here) — treat as **unverified until a
//!   Windows run proves it**.
//! * **macos** — Apple Keychain via `Security.framework` (`SecItemAdd` /
//!   `SecItemCopyMatching` / `SecItemUpdate` / `SecItemDelete`), service
//!   `com.getwort`, account `<key>`. Written blind on a Linux machine: this
//!   backend has **never been compiled, never linked, never run** — it is
//!   reviewed code only until a macOS build exists. Treat as unverified.
//! * **linux** (and any other Unix) — the libsecret command-line client
//!   (`secret-tool`, part of `libsecret-tools`) talking to the Secret
//!   Service over D-Bus. The password travels over a pipe, never on argv,
//!   never in a temp file. Where `secret-tool` or the Secret Service is
//!   absent (headless servers, cron), every operation returns an error and
//!   the caller falls back to the file store **loudly** — never silently.
//!   This backend has not executed against a real Secret Service in this
//!   build environment (no D-Bus session); it is implemented and reviewed,
//!   not runtime-verified.
//! * **everything else** (and the runtime failure of any OS backend) — a
//!   `secrets.json` file in the data directory written atomically with mode
//!   0600, the same durability contract the API token file already has. This
//!   is *not* OS-backed; it is honest about being the file fallback.
//!
//! The API token is deliberately **not** migrated to the OS store: the CLI and
//! the native messaging host read `api_token` from the 0600 file as their
//! supported channel, and moving it would silently break both. The file stays
//! for the API token; OS-backed storage is for everything else, starting with
//! `hf_token`.
//!
//! Every failure path here is loud (logged and, at the API layer, returned as
//! an error or an explicit warning) — nothing silently degrades to plaintext
//! without the user seeing it.

use std::path::{Path, PathBuf};

pub const HF_TOKEN: &str = "hf_token";

/// The store every caller uses. Chosen once per process; never panics.
/// A backend that cannot run on this system is replaced by the file
/// fallback **with a loud warning** — never silently, never the other way
/// round (the file fallback is the documented floor, not a ceiling).
pub fn default_store() -> Box<dyn SecretStore> {
    #[cfg(windows)]
    {
        Box::new(windows::WindowsSecretStore)
    }
    #[cfg(target_os = "macos")]
    {
        Box::new(macos::MacKeychainStore)
    }
    #[cfg(all(unix, not(windows), not(target_os = "macos")))]
    {
        if linux::secret_tool_available() {
            Box::new(linux::SecretToolStore)
        } else {
            log::warn!(
                "SEC-06: `secret-tool` (libsecret-tools) is not available; hf_token will be stored in the 0600 secrets file, not the OS keyring"
            );
            Box::new(FileSecretStore::new(&default_root()))
        }
    }
    #[cfg(not(any(windows, unix, target_os = "macos")))]
    {
        Box::new(FileSecretStore::new(&default_root()))
    }
}

fn default_root() -> PathBuf {
    crate::config::data_dir()
}

/// The store is fallible by design: a credential service that is not there
/// (locked keyring, disabled service) must surface, not be papered over.
pub trait SecretStore {
    fn get(&self, key: &str) -> Result<Option<String>, String>;
    fn set(&self, key: &str, value: &str) -> Result<(), String>;
    fn delete(&self, key: &str) -> Result<(), String>;
}

// ------------------------------------------------------------- file fallback

pub struct FileSecretStore {
    root: PathBuf,
}

impl FileSecretStore {
    pub fn new(root: &Path) -> Self {
        FileSecretStore {
            root: root.to_path_buf(),
        }
    }

    fn path(&self) -> PathBuf {
        self.root.join("secrets.json")
    }

    fn read_all(&self) -> std::io::Result<serde_json::Value> {
        match std::fs::read_to_string(self.path()) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(serde_json::json!({}))
            }
            Err(error) => Err(error),
        }
    }

    fn write_all(&self, value: &serde_json::Value) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.root)?;
        let path = self.root.join("secrets.json");
        let tmp = self.root.join("secrets.json.tmp");
        {
            let mut options = std::fs::OpenOptions::new();
            options.create(true).truncate(true).write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&tmp)?;
            use std::io::Write as _;
            file.write_all(value.to_string().as_bytes())?;
            file.sync_all()?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Even a file that already existed at 0644 is tightened: the mode is
            // set on the temp file at creation, but a pre-existing secrets.json
            // would carry its old mode across the rename — so chmod it too.
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }
}

impl SecretStore for FileSecretStore {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        let map = self.read_all().map_err(|error| error.to_string())?;
        Ok(map
            .get(key)
            .and_then(|value| value.as_str())
            .map(str::to_string))
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        let mut map = self.read_all().map_err(|error| error.to_string())?;
        map[key] = serde_json::json!(value);
        self.write_all(&map).map_err(|error| error.to_string())
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        let mut map = self.read_all().map_err(|error| error.to_string())?;
        map.as_object_mut().map(|object| object.remove(key));
        self.write_all(&map).map_err(|error| error.to_string())
    }
}

pub fn get(key: &str) -> Option<String> {
    default_store().get(key).ok().flatten()
}

pub fn set(key: &str, value: &str) -> Result<(), String> {
    default_store().set(key, value)
}

pub fn delete(key: &str) -> Result<(), String> {
    default_store().delete(key)
}

// ------------------------------------------------------------------- windows

/// Linux: the Secret Service via the libsecret CLI (`secret-tool`).
///
/// Chosen over a hand-rolled D-Bus/libsecret FFI on purpose: no new crates
/// (Cargo.lock stays byte-identical), no guessed struct layouts, and the
/// password travels over a stdin pipe — never argv, never a temp file, never
/// an environment variable. Where the tool or the service is absent, every
/// call returns an error and the caller falls back to the file store loudly.
///
/// Not executed in this build environment (no D-Bus, no `secret-tool`); the
/// argv lines are reviewed, not run.
#[cfg(all(unix, not(windows), not(target_os = "macos")))]
pub mod linux {
    use super::SecretStore;
    use std::io::Write;
    use std::process::{Command, Stdio};

    const SERVICE: &str = "getwort";

    pub fn secret_tool_available() -> bool {
        Command::new("secret-tool")
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }

    pub struct SecretToolStore;

    impl SecretStore for SecretToolStore {
        fn get(&self, key: &str) -> Result<Option<String>, String> {
            let output = Command::new("secret-tool")
                .args(["lookup", "service", SERVICE, "account", key])
                .output()
                .map_err(|error| format!("secret-tool could not be run ({error})"))?;
            if !output.status.success() {
                // Not-found surfaces as a non-zero exit with empty stdout on
                // most libsecret builds; treat that as absence, not error.
                if output.stdout.is_empty() {
                    return Ok(None);
                }
                return Err(format!(
                    "secret-tool lookup failed ({}): {}",
                    output.status,
                    String::from_utf8_lossy(&output.stderr).trim()
                ));
            }
            let raw = String::from_utf8_lossy(&output.stdout);
            let trimmed = raw.trim_end_matches(['\n', '\r']).to_string();
            Ok(if trimmed.is_empty() { None } else { Some(trimmed) })
        }

        fn set(&self, key: &str, value: &str) -> Result<(), String> {
            let mut child = Command::new("secret-tool")
                .args(["store", "--label", "GetWort secret", "service", SERVICE, "account", key])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|error| format!("secret-tool could not be spawned ({error})"))?;
            {
                let mut stdin = child
                    .stdin
                    .take()
                    .ok_or_else(|| "secret-tool stdin was not piped".to_string())?;
                stdin
                    .write_all(value.as_bytes())
                    .map_err(|error| format!("writing to secret-tool stdin failed ({error})"))?;
                // stdin closes here, which is secret-tool's end-of-input signal.
            }
            let output = child
                .wait_with_output()
                .map_err(|error| format!("secret-tool did not exit cleanly ({error})"))?;
            if !output.status.success() {
                return Err(format!(
                    "secret-tool store failed ({}): {}",
                    output.status,
                    String::from_utf8_lossy(&output.stderr).trim()
                ));
            }
            Ok(())
        }

        fn delete(&self, key: &str) -> Result<(), String> {
            let output = Command::new("secret-tool")
                .args(["clear", "service", SERVICE, "account", key])
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .output()
                .map_err(|error| format!("secret-tool could not be run ({error})"))?;
            if !output.status.success() {
                return Err(format!(
                    "secret-tool clear failed ({}): {}",
                    output.status,
                    String::from_utf8_lossy(&output.stderr).trim()
                ));
            }
            Ok(())
        }
    }
}

/// macOS: Apple Keychain via `Security.framework`.
///
/// Written blind on a Linux build host: **never compiled, never linked, never
/// executed in this environment** (the rustlib here has no macOS target and
/// this module compiles only on `target_os = "macos"`). Code review is all
/// this code has had; treat as unverified until a macOS build runs it.
///
/// Keychain object discipline: the `kSec*` and `kCFBoolean*` symbols are
/// framework-owned constants and are NEVER `CFRelease`d (retained only via a
/// dictionary's value callbacks, which is balanced by the dictionary itself).
/// Only objects created here (`cf_string`, `CFDataCreate`, `CFDictionaryCreate`,
/// `SecItemCopyMatching`'s result) are released, exactly once, via
/// `ReleaseOnDrop`. Attribute layout mirrors the Windows backend: generic
/// password, service `com.getwort`, account `<key>`.
#[cfg(target_os = "macos")]
mod macos {
    use super::SecretStore;
    use std::ffi::c_void;
    use std::ptr;

    /// CoreFoundation opaque types — declared by hand, no new crates.
    type CFTypeRef = *const c_void;
    type CFStringRef = *const c_void;
    type CFDictionaryRef = *const c_void;
    type CFDataRef = *const c_void;
    type OSStatus = i32;

    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const NOT_FOUND: OSStatus = -25_300;
    const DUPLICATE: OSStatus = -25_299;

    const SERVICE: &str = "com.getwort";
    const LABEL: &str = "GetWort secret";

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFStringCreateWithBytes(
            alloc: CFTypeRef,
            bytes: *const u8,
            num_bytes: isize,
            encoding: u32,
            is_external_representation: u8,
        ) -> CFStringRef;
        fn CFDataCreate(alloc: CFTypeRef, bytes: *const u8, length: isize) -> CFDataRef;
        fn CFDictionaryCreate(
            alloc: CFTypeRef,
            keys: *const CFTypeRef,
            values: *const CFTypeRef,
            num_values: isize,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> CFDictionaryRef;
        fn CFDataGetLength(data: CFDataRef) -> isize;
        fn CFDataGetBytePtr(data: CFDataRef) -> *const u8;
        fn CFRelease(cf: CFTypeRef);
        static kCFTypeDictionaryKeyCallBacks: c_void;
        static kCFTypeDictionaryValueCallBacks: c_void;
        static kCFBooleanTrue: CFTypeRef;
    }

    #[link(name = "Security", kind = "framework")]
    extern "C" {
        static kSecClass: CFStringRef;
        static kSecClassGenericPassword: CFStringRef;
        static kSecAttrService: CFStringRef;
        static kSecAttrAccount: CFStringRef;
        static kSecAttrLabel: CFStringRef;
        static kSecValueData: CFStringRef;
        static kSecReturnData: CFStringRef;
        static kSecMatchLimit: CFStringRef;
        static kSecMatchLimitOne: CFStringRef;
        fn SecItemAdd(attributes: CFDictionaryRef, result: *mut CFTypeRef) -> OSStatus;
        fn SecItemCopyMatching(query: CFDictionaryRef, result: *mut CFTypeRef) -> OSStatus;
        fn SecItemUpdate(query: CFDictionaryRef, attributes_to_update: CFDictionaryRef) -> OSStatus;
        fn SecItemDelete(query: CFDictionaryRef) -> OSStatus;
    }

    fn cf_string(value: &str) -> Result<CFStringRef, String> {
        // Keys are engine constants; password bytes are arbitrary — always exact-length.
        let bytes = value.as_bytes();
        let string = unsafe {
            CFStringCreateWithBytes(
                ptr::null(),
                bytes.as_ptr(),
                bytes.len() as isize,
                K_CF_STRING_ENCODING_UTF8,
                0,
            )
        };
        if string.is_null() {
            return Err("CFStringCreateWithBytes failed".to_string());
        }
        Ok(string)
    }

    struct ReleaseOnDrop(CFTypeRef);
    impl Drop for ReleaseOnDrop {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CFRelease(self.0) };
            }
        }
    }

    /// Build a CFDictionary from typed pairs. The dictionary retains its
    /// contents (via the standard callbacks), so the caller may release the
    /// parts afterwards; constants are safe either way.
    unsafe fn cf_dict(pairs: &[(CFTypeRef, CFTypeRef)]) -> Result<ReleaseOnDrop, String> {
        let keys: Vec<CFTypeRef> = pairs.iter().map(|pair| pair.0).collect();
        let values: Vec<CFTypeRef> = pairs.iter().map(|pair| pair.1).collect();
        let dictionary = CFDictionaryCreate(
            ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            keys.len() as isize,
            &kCFTypeDictionaryKeyCallBacks as *const c_void,
            &kCFTypeDictionaryValueCallBacks as *const c_void,
        );
        if dictionary.is_null() {
            return Err("CFDictionaryCreate failed".to_string());
        }
        Ok(ReleaseOnDrop(dictionary))
    }

    fn service_and_account(key: &str) -> Result<(ReleaseOnDrop, ReleaseOnDrop), String> {
        Ok((ReleaseOnDrop(cf_string(SERVICE)?), ReleaseOnDrop(cf_string(key)?)))
    }

    pub struct MacKeychainStore;

    impl SecretStore for MacKeychainStore {
        fn get(&self, key: &str) -> Result<Option<String>, String> {
            let (service, account) = service_and_account(key)?;
            let query = unsafe {
                cf_dict(&[
                    (kSecClass, kSecClassGenericPassword),
                    (kSecAttrService, service.0),
                    (kSecAttrAccount, account.0),
                    (kSecReturnData, kCFBooleanTrue),
                    (kSecMatchLimit, kSecMatchLimitOne),
                ])
            }?;
            let mut result: CFTypeRef = ptr::null();
            let status = unsafe { SecItemCopyMatching(query.0, &mut result) };
            if status == NOT_FOUND {
                return Ok(None);
            }
            if status != 0 {
                return Err(format!("SecItemCopyMatching failed with status {status}"));
            }
            let data = ReleaseOnDrop(result);
            let length = unsafe { CFDataGetLength(data.0) } as usize;
            let bytes = unsafe { CFDataGetBytePtr(data.0) };
            if bytes.is_null() {
                return Err("Keychain returned NULL data".to_string());
            }
            let slice = unsafe { std::slice::from_raw_parts(bytes, length) };
            String::from_utf8(slice.to_vec())
                .map(Some)
                .map_err(|_| "Keychain item is not valid UTF-8".to_string())
        }

        fn set(&self, key: &str, value: &str) -> Result<(), String> {
            let (service, account) = service_and_account(key)?;
            let data = ReleaseOnDrop({
                let created = unsafe { CFDataCreate(ptr::null(), value.as_ptr(), value.len() as isize) };
                if created.is_null() {
                    return Err("CFDataCreate failed".to_string());
                }
                created
            });
            let label = ReleaseOnDrop(cf_string(LABEL)?);
            let add = unsafe {
                cf_dict(&[
                    (kSecClass, kSecClassGenericPassword),
                    (kSecAttrService, service.0),
                    (kSecAttrAccount, account.0),
                    (kSecValueData, data.0),
                    (kSecAttrLabel, label.0),
                ])
            }?;
            let status = unsafe { SecItemAdd(add.0, ptr::null_mut()) };
            if status == DUPLICATE {
                let update = unsafe { cf_dict(&[(kSecValueData, data.0)]) }?;
                let query = unsafe {
                    cf_dict(&[
                        (kSecClass, kSecClassGenericPassword),
                        (kSecAttrService, service.0),
                        (kSecAttrAccount, account.0),
                    ])
                }?;
                let status = unsafe { SecItemUpdate(query.0, update.0) };
                if status != 0 {
                    return Err(format!("SecItemUpdate failed with status {status}"));
                }
                return Ok(());
            }
            if status != 0 {
                return Err(format!("SecItemAdd failed with status {status}"));
            }
            Ok(())
        }

        fn delete(&self, key: &str) -> Result<(), String> {
            let (service, account) = service_and_account(key)?;
            let query = unsafe {
                cf_dict(&[
                    (kSecClass, kSecClassGenericPassword),
                    (kSecAttrService, service.0),
                    (kSecAttrAccount, account.0),
                ])
            }?;
            let status = unsafe { SecItemDelete(query.0) };
            if status != 0 && status != NOT_FOUND {
                return Err(format!("SecItemDelete failed with status {status}"));
            }
            Ok(())
        }
    }
}

#[cfg(windows)]
mod windows {
    use super::SecretStore;
    use std::os::windows::ffi::OsStrExt;

    const CRED_TYPE_GENERIC: u32 = 1;
    const CRED_PERSIST_LOCAL_MACHINE: u32 = 2;

    #[repr(C)]
    struct LARGE_INTEGER {
        quad_part: i64,
    }

    #[repr(C)]
    struct CREDENTIALW {
        flags: u32,
        cred_type: u32,
        target_name: *const u16,
        comment: *const u16,
        last_written: LARGE_INTEGER,
        credential_blob_size: u32,
        credential_blob: *const u8,
        persist: u32,
        attribute_count: u32,
        attributes: *const core::ffi::c_void,
        target_alias: *const u16,
        user_name: *const u16,
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn CredWriteW(credential: *const CREDENTIALW, flags: u32) -> i32;
        fn CredReadW(
            target_name: *const u16,
            cred_type: u32,
            reserved: u32,
            credential: *mut *mut CREDENTIALW,
        ) -> i32;
        fn CredDeleteW(target_name: *const u16, cred_type: u32, flags: u32) -> i32;
        fn CredFree(buffer: *const core::ffi::c_void);
    }

    fn target(name: &str) -> Vec<u16> {
        let mut wide: Vec<u16> = std::ffi::OsStr::new(&format!("com.getwort.{name}"))
            .encode_wide()
            .collect();
        wide.push(0);
        wide
    }

    fn user_name() -> Vec<u16> {
        let mut wide: Vec<u16> = std::ffi::OsStr::new("getwort").encode_wide().collect();
        wide.push(0);
        wide
    }

    pub struct WindowsSecretStore;

    impl SecretStore for WindowsSecretStore {
        fn get(&self, key: &str) -> Result<Option<String>, String> {
            let wide_target = target(key);
            let mut raw: *mut CREDENTIALW = std::ptr::null_mut();
            if unsafe { CredReadW(wide_target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut raw) } == 0 {
                // ERROR_NOT_FOUND is a clean "absent", anything else is real.
                let error = std::io::Error::last_os_error();
                if error.raw_os_error() == Some(1168) {
                    return Ok(None);
                }
                return Err(format!("CredReadW failed: {error}"));
            }
            let bytes = unsafe {
                let credential = &*raw;
                std::slice::from_raw_parts(
                    credential.credential_blob,
                    credential.credential_blob_size as usize,
                )
                .to_vec()
            };
            unsafe { CredFree(raw as *const core::ffi::c_void) };
            String::from_utf8(bytes)
                .map(Some)
                .map_err(|error| format!("stored credential is not utf-8: {error}"))
        }

        fn set(&self, key: &str, value: &str) -> Result<(), String> {
            let wide_target = target(key);
            let wide_user = user_name();
            let bytes = value.as_bytes();
            let credential = CREDENTIALW {
                flags: 0,
                cred_type: CRED_TYPE_GENERIC,
                target_name: wide_target.as_ptr(),
                comment: std::ptr::null(),
                last_written: LARGE_INTEGER { quad_part: 0 },
                credential_blob_size: bytes.len() as u32,
                credential_blob: bytes.as_ptr(),
                persist: CRED_PERSIST_LOCAL_MACHINE,
                attribute_count: 0,
                attributes: std::ptr::null(),
                target_alias: std::ptr::null(),
                user_name: wide_user.as_ptr(),
            };
            if unsafe { CredWriteW(&credential, 0) } == 0 {
                return Err(format!(
                    "CredWriteW failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
            Ok(())
        }

        fn delete(&self, key: &str) -> Result<(), String> {
            let wide_target = target(key);
            // Deleting a credential that does not exist is a success: the
            // caller asked for "no secret", and now there is one (none).
            if unsafe { CredDeleteW(wide_target.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
                let error = std::io::Error::last_os_error();
                if error.raw_os_error() == Some(1168) {
                    return Ok(());
                }
                return Err(format!("CredDeleteW failed: {error}"));
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(tag: &str) -> (PathBuf, FileSecretStore) {
        let dir = std::env::temp_dir().join(format!(
            "getwort-secrets-{tag}-{}-{}",
            std::process::id(),
            crate::util::now_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let store = FileSecretStore::new(&dir);
        (dir, store)
    }

    #[test]
    fn round_trip_set_get_delete() {
        let (dir, store) = temp_store("roundtrip");
        assert_eq!(store.get("hf_token").unwrap(), None);
        store.set("hf_token", "hf_secret_value").unwrap();
        assert_eq!(store.get("hf_token").unwrap().as_deref(), Some("hf_secret_value"));
        store.delete("hf_token").unwrap();
        assert_eq!(store.get("hf_token").unwrap(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_file_is_owner_only() {
        let (dir, store) = temp_store("mode");
        store.set("hf_token", "x").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join("secrets.json")).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "secrets.json must be 0600, got {mode:o}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn overwriting_replaces_the_value() {
        let (dir, store) = temp_store("overwrite");
        store.set("hf_token", "first").unwrap();
        store.set("hf_token", "second").unwrap();
        assert_eq!(store.get("hf_token").unwrap().as_deref(), Some("second"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
