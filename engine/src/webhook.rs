//! One signed HTTP POST when a download ends.
//!
//! The receiver gets the payload plus `X-GetWort-Signature: sha256=<hex>`, an
//! HMAC of the exact body — the same idea as a GitHub webhook, hand-rolled on
//! top of `sha2` so no extra crate is needed.

use serde_json::Value;
use sha2::{Digest, Sha256};

const BLOCK: usize = 64;
const ATTEMPTS: u32 = 3;

/// `HMAC-SHA256(key, message)` as lowercase hex.
pub fn hmac_sha256_hex(secret: &[u8], message: &[u8]) -> String {
    let mut key = [0u8; BLOCK];
    if secret.len() > BLOCK {
        let digest = Sha256::digest(secret);
        key[..32].copy_from_slice(&digest);
    } else {
        key[..secret.len()].copy_from_slice(secret);
    }

    let inner_key: Vec<u8> = key.iter().map(|byte| byte ^ 0x36).collect();
    let mut inner = Sha256::new();
    inner.update(&inner_key);
    inner.update(message);
    let inner = inner.finalize();

    let outer_key: Vec<u8> = key.iter().map(|byte| byte ^ 0x5c).collect();
    let mut outer = Sha256::new();
    outer.update(&outer_key);
    outer.update(inner.as_slice());
    hex(&outer.finalize())
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// What came back from the receiver.
#[derive(Debug, Clone, Copy)]
pub struct Delivery {
    pub ok: bool,
    /// HTTP status of the last attempt (0 when the request never left).
    pub status: u16,
    pub attempts: u32,
}

/// POST `payload` to `url`, retrying twice with a growing pause. Bad URLs and
/// network failures come back as `ok: false` — a webhook must never break a
/// finished download.
pub async fn deliver(
    client: &reqwest::Client,
    url: &str,
    secret: &str,
    payload: Value,
) -> Delivery {
    if url.trim().is_empty() {
        return Delivery {
            ok: false,
            status: 0,
            attempts: 0,
        };
    }
    let body = payload.to_string();
    let signature = format!(
        "sha256={}",
        hmac_sha256_hex(secret.as_bytes(), body.as_bytes())
    );

    let mut status = 0;
    for attempt in 1..=ATTEMPTS {
        let response = client
            .post(url)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header("x-getwort-signature", signature.clone())
            .header("x-getwort-event", "download")
            .header(reqwest::header::USER_AGENT, crate::net::USER_AGENT)
            .body(body.clone())
            .send()
            .await;

        match response {
            Ok(response) => {
                status = response.status().as_u16();
                if response.status().is_success() {
                    return Delivery {
                        ok: true,
                        status,
                        attempts: attempt,
                    };
                }
                // A 4xx (except 429) will not get better by asking again.
                if status != 429 && (400..500).contains(&status) {
                    break;
                }
            }
            Err(_) => status = 0,
        }

        if attempt < ATTEMPTS {
            tokio::time::sleep(std::time::Duration::from_millis(400 * u64::from(attempt))).await;
        }
    }

    Delivery {
        ok: false,
        status,
        attempts: ATTEMPTS,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 4231, test case 1.
    #[test]
    fn hmac_matches_the_standard_vector() {
        let key = vec![0x0b_u8; 20];
        let digest = hmac_sha256_hex(&key, b"Hi There");
        assert_eq!(
            digest,
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
    }

    /// RFC 4231, test case 2: a short key.
    #[test]
    fn hmac_handles_a_short_key() {
        assert_eq!(
            hmac_sha256_hex(b"Jefe", b"what do ya want for nothing?"),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    /// RFC 4231, test case 6: a key longer than the block size.
    #[test]
    fn hmac_hashes_a_long_key_first() {
        let key = vec![0xaa_u8; 131];
        assert_eq!(
            hmac_sha256_hex(&key, b"Test Using Larger Than Block-Size Key - Hash Key First"),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn an_empty_secret_is_still_a_signature() {
        let digest = hmac_sha256_hex(b"", b"");
        assert_eq!(digest.len(), 64);
        assert_ne!(digest, hmac_sha256_hex(b"", b"x"));
    }
}
