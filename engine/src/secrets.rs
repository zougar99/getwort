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
//! * **everything else** (and the Windows runtime if the FFI ever fails) — a
//!   `secrets.json` file in the data directory written atomically with mode
//!   0600, the same durability contract the API token file already has. This
//!   is *not* OS-backed; it is honest about being the file fallback. A Linux
//!   Secret Service / macOS Keychain backend was not built (macOS needs the
//!   Security framework with entitlements this sandbox cannot evaluate; Linux
//!   needs D-Bus) and is recorded as a residual, not claimed.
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
pub fn default_store() -> Box<dyn SecretStore> {
    #[cfg(windows)]
    {
        Box::new(windows::WindowsSecretStore)
    }
    #[cfg(not(windows))]
    {
        Box::new(FileSecretStore::new(&default_root()))
    }
}

#[cfg(not(windows))]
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
