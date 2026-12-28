//! Unit tests for the pure parts of the API: the input parsers, the version
//! comparison and the Host/Origin decision table. They moved here with the code
//! they exercise; none of them boots a server.

use crate::api::guard::{authority_ok, host_part, origin_ok};
use crate::api::handlers::{parse_aria2_input, parse_getwort_export, parse_metalink, parse_rate};
use crate::api::handlers::version_is_newer;

#[test]
fn parses_aria2_input_files() {
    let text = "https://example.com/a.iso\n  dir=/tmp/x\n  out=a.iso\n  split=8\n  max-download-limit=2M\n  header=Referer: https://example.com\n# a comment\nhttps://example.com/b.zip\n  pause=true\n";
    let inputs = parse_aria2_input(text, true).expect("should parse");
    assert_eq!(inputs.len(), 2);
    assert_eq!(inputs[0].dir.as_deref(), Some("/tmp/x"));
    assert_eq!(inputs[0].file_name.as_deref(), Some("a.iso"));
    assert_eq!(inputs[0].connections, Some(8));
    assert_eq!(inputs[0].limit, Some(2 * 1024 * 1024));
    assert_eq!(
        inputs[0]
            .headers
            .as_ref()
            .and_then(|headers| headers.get("Referer"))
            .map(String::as_str),
        Some("https://example.com")
    );
    assert!(!inputs[1].start);
}

#[test]
fn parses_getwort_exports() {
    let text = r#"{"downloads":[{"url":"https://e.com/a.bin","urls":["https://e.com/a.bin","https://m.com/a.bin"],"priority":0,"limit":1048576,"connections":4}]}"#;
    let inputs = parse_getwort_export(text, true).expect("should parse");
    assert_eq!(inputs.len(), 1);
    assert_eq!(inputs[0].mirrors, vec!["https://m.com/a.bin".to_string()]);
    assert_eq!(inputs[0].priority, Some(0));
    assert_eq!(inputs[0].connections, Some(4));
}

#[test]
fn compares_versions() {
    assert!(version_is_newer("1.2.10", "1.2.9"));
    assert!(version_is_newer("v2.0.0", "1.9.9"));
    assert!(!version_is_newer("1.0.0", "1.0.0"));
    assert!(!version_is_newer("0.9.0", "1.0.0"));
    assert!(version_is_newer("1.1", "1.0.4"));
}

#[test]
fn parses_metalink_files() {
    let xml = r#"<?xml version="1.0"?>
<metalink xmlns="urn:ietf:params:xml:ns:metalink">
  <file name="ubuntu.iso">
    <hash type="sha-256">ABCDEF0123</hash>
    <url priority="1">https://a.example/ubuntu.iso</url>
    <url priority="2">https://b.example/ubuntu.iso</url>
  </file>
  <file name="notes.txt">
    <hash type="md5">00ff00ff</hash>
    <url>https://c.example/notes.txt</url>
  </file>
</metalink>"#;
    let inputs = parse_metalink(xml, true).expect("metalink");
    assert_eq!(inputs.len(), 2);
    assert_eq!(inputs[0].file_name.as_deref(), Some("ubuntu.iso"));
    assert_eq!(inputs[0].url, "https://a.example/ubuntu.iso");
    assert_eq!(inputs[0].mirrors, vec!["https://b.example/ubuntu.iso".to_string()]);
    assert_eq!(inputs[0].checksum.as_deref(), Some("ABCDEF0123"));
    assert_eq!(inputs[0].checksum_type.as_deref(), Some("sha256"));
    assert_eq!(inputs[1].checksum_type.as_deref(), Some("md5"));
    assert!(parse_metalink("<metalink></metalink>", true).is_err());
}

#[test]
fn parses_aria2_rates() {
    assert_eq!(parse_rate("2M"), Some(2 * 1024 * 1024));
    assert_eq!(parse_rate("500K"), Some(500 * 1024));
    assert_eq!(parse_rate("0"), Some(0));
    assert_eq!(parse_rate("123"), Some(123));
    assert_eq!(parse_rate("nope"), None);
}

#[test]
fn versions_compare_numerically_not_lexically() {
    assert!(version_is_newer("1.2.10", "1.2.9"));
    assert!(!version_is_newer("1.2.9", "1.2.10"));
    assert!(version_is_newer("v1.6.1", "1.6.0"));
    assert!(version_is_newer("1.10", "1.9"));
    assert!(version_is_newer("2", "1.9.9"));
    assert!(!version_is_newer("1.6.0", "1.6.0"));
    // The live case: the newest published tag was older than this build.
    assert!(!version_is_newer("1.0.2", "1.6.0"));
    assert!(version_is_newer("1.6.0", "1.0.2"));
    // Junk is a zero, not a panic.
    assert!(!version_is_newer("", "1.0.0"));
    assert!(!version_is_newer("not-a-version", "1.0.0"));
}

// ---- P1: the Host/Origin gate (Stage 2A finding S2) ----------------------
// Pure-function tests: they prove the decision table, not the wiring.

#[test]
fn host_header_splits_name_from_port() {
    assert_eq!(host_part("127.0.0.1:7878"), "127.0.0.1");
    assert_eq!(host_part("localhost:7878"), "localhost");
    assert_eq!(host_part("[::1]:7878"), "::1");
    assert_eq!(host_part("127.0.0.1"), "127.0.0.1");
    assert_eq!(host_part("evil.example:7878"), "evil.example");
    assert_eq!(host_part("evil.example"), "evil.example");
    // A colon with no digits after it is not a port.
    assert_eq!(host_part("::1"), "::1");
}

#[test]
fn loopback_hosts_pass_and_rebinding_hosts_fail() {
    assert!(authority_ok("127.0.0.1:7878", false));
    assert!(authority_ok("localhost:7878", false));
    assert!(authority_ok("[::1]:7878", false));
    assert!(authority_ok("LOCALHOST:7878", false));
    // The attack this exists for: the page's own name arrives as Host.
    assert!(!authority_ok("evil.example:7878", false));
    assert!(!authority_ok("attacker.test", false));
    assert!(!authority_ok("127.0.0.1.nip.io:7878", false));
    // A LAN address is not local unless LAN mode is on.
    assert!(!authority_ok("192.168.1.7:7878", false));
    assert!(authority_ok("192.168.1.7:7878", true));
    // ...and a LAN-mode engine still refuses hostnames.
    assert!(!authority_ok("evil.example:7878", true));
}

#[test]
fn origins_are_the_extension_the_shell_or_loopback() {
    assert!(origin_ok("moz-extension://abc-123", false, ""));
    assert!(origin_ok("chrome-extension://abcdef", false, ""));
    assert!(origin_ok("tauri://localhost", false, ""));
    assert!(origin_ok("http://tauri.localhost", false, ""));
    assert!(origin_ok("http://127.0.0.1:7878", false, ""));
    assert!(origin_ok("http://localhost:7878", false, ""));
    assert!(origin_ok("", false, ""));
    assert!(!origin_ok("https://evil.example", false, ""));
    assert!(!origin_ok("http://192.168.1.7:7878", false, ""));
    assert!(origin_ok("http://192.168.1.7:7878", true, ""));
    assert!(!origin_ok("null", false, ""));
    assert!(!origin_ok("file://", false, ""));
}

#[test]
fn a_paired_extension_origin_is_the_only_extension_origin() {
    // Nothing paired yet: the legacy prefix stands (documented residual).
    assert!(origin_ok("chrome-extension://attacker", false, ""));
    // Once a pair recorded the exact origin, every other extension is refused.
    let paired = "chrome-extension://abcdefghijklmnop";
    assert!(origin_ok(paired, false, paired));
    assert!(origin_ok("chrome-extension://attacker", false, paired) == false);
    assert!(!origin_ok("moz-extension://abcdefghijklmnop", false, paired));
    // A trailing slash on either side does not change the answer.
    assert!(origin_ok("chrome-extension://abcdefghijklmnop/", false, paired));
    // A hostname is never saved by a paired extension origin.
    assert!(!origin_ok("https://evil.example", false, paired));
}

#[test]
fn extension_origins_normalise_the_way_the_pair_handler_stores_them() {
    use crate::api::pairing::normalise_extension_origin;

    assert_eq!(
        normalise_extension_origin("chrome-extension://abcdefghijklmnopqrstuvwx/").as_deref(),
        Some("chrome-extension://abcdefghijklmnopqrstuvwx")
    );
    assert_eq!(
        normalise_extension_origin("moz-extension://abc123").as_deref(),
        Some("moz-extension://abc123")
    );
    assert_eq!(
        normalise_extension_origin("chrome-extension://abc123/popup.html").as_deref(),
        Some("chrome-extension://abc123")
    );
    // Not extension origins: refused, never pinned.
    assert_eq!(normalise_extension_origin("https://evil.example"), None);
    assert_eq!(normalise_extension_origin("chrome-extension://us er@host"), None);
    assert_eq!(normalise_extension_origin("chrome-extension://host:8080"), None);
    assert_eq!(normalise_extension_origin("chrome-extension://"), None);
}
