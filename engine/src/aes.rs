//! AES-128-CBC decryption for encrypted HLS (`#EXT-X-KEY:METHOD=AES-128`).
//!
//! Written out instead of pulling a crate: the engine already ships its own
//! hashes, and this keeps the binary (and the lockfile) small. Only decryption
//! is exposed publicly — CBC encryption exists here so the tests can round-trip.
//!
//! The S-box is *computed* from its finite-field definition rather than pasted
//! as a 256-byte table, so a typo cannot silently corrupt a download; the known
//! answer test below pins the whole pipeline to FIPS-197.

use anyhow::{anyhow, bail};

/// Multiplication in GF(2^8) modulo the AES polynomial (x^8+x^4+x^3+x+1).
fn gmul(mut a: u8, mut b: u8) -> u8 {
    let mut product = 0u8;
    for _ in 0..8 {
        if b & 1 != 0 {
            product ^= a;
        }
        let high = a & 0x80;
        a <<= 1;
        if high != 0 {
            a ^= 0x1b;
        }
        b >>= 1;
    }
    product
}

fn xtime(a: u8) -> u8 {
    gmul(a, 2)
}

/// Multiplicative inverse in GF(2^8); 0 maps to 0, as the S-box requires.
fn inverse(a: u8) -> u8 {
    if a == 0 {
        return 0;
    }
    // 255 candidates is nothing next to the segment it is decrypting.
    for candidate in 1..=255u8 {
        if gmul(a, candidate) == 1 {
            return candidate;
        }
    }
    0
}

/// S-box = inverse in GF(2^8) followed by the affine transform.
fn s_box(value: u8) -> u8 {
    let b = inverse(value);
    b ^ b.rotate_left(1) ^ b.rotate_left(2) ^ b.rotate_left(3) ^ b.rotate_left(4) ^ 0x63
}

struct Tables {
    forward: [u8; 256],
    inverse: [u8; 256],
}

fn tables() -> &'static Tables {
    use std::sync::OnceLock;
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut forward = [0u8; 256];
        let mut inverse = [0u8; 256];
        for value in 0..=255u8 {
            let mapped = s_box(value);
            forward[value as usize] = mapped;
            inverse[mapped as usize] = value;
        }
        Tables { forward, inverse }
    })
}

/// The eleven 16-byte round keys of an AES-128 key schedule.
struct Schedule {
    rounds: [[u8; 16]; 11],
}

impl Schedule {
    fn new(key: &[u8; 16]) -> Self {
        let tables = tables();
        let mut words = [0u8; 176];
        words[..16].copy_from_slice(key);
        let mut rcon = 1u8;
        for word in 4..44usize {
            let mut temp = [
                words[(word - 1) * 4],
                words[(word - 1) * 4 + 1],
                words[(word - 1) * 4 + 2],
                words[(word - 1) * 4 + 3],
            ];
            if word % 4 == 0 {
                temp.rotate_left(1);
                for byte in temp.iter_mut() {
                    *byte = tables.forward[*byte as usize];
                }
                temp[0] ^= rcon;
                rcon = xtime(rcon);
            }
            for offset in 0..4 {
                words[word * 4 + offset] = words[(word - 4) * 4 + offset] ^ temp[offset];
            }
        }
        let mut rounds = [[0u8; 16]; 11];
        for (index, round) in rounds.iter_mut().enumerate() {
            round.copy_from_slice(&words[index * 16..index * 16 + 16]);
        }
        Self { rounds }
    }

    fn add_round_key(&self, block: &mut [u8; 16], round: usize) {
        for (byte, key) in block.iter_mut().zip(self.rounds[round].iter()) {
            *byte ^= *key;
        }
    }

    #[cfg(test)]
    fn sub_bytes(&self, block: &mut [u8; 16]) {
        let tables = tables();
        for byte in block.iter_mut() {
            *byte = tables.forward[*byte as usize];
        }
    }

    fn inv_sub_bytes(&self, block: &mut [u8; 16]) {
        let tables = tables();
        for byte in block.iter_mut() {
            *byte = tables.inverse[*byte as usize];
        }
    }

    /// State bytes are laid out column by column: index = row + 4 * column.
    #[cfg(test)]
    fn shift_rows(&self, block: &mut [u8; 16]) {
        let old = *block;
        for row in 0..4 {
            for column in 0..4 {
                block[row + 4 * column] = old[row + 4 * ((column + row) % 4)];
            }
        }
    }

    fn inv_shift_rows(&self, block: &mut [u8; 16]) {
        let old = *block;
        for row in 0..4 {
            for column in 0..4 {
                block[row + 4 * column] = old[row + 4 * ((column + 4 - row) % 4)];
            }
        }
    }

    #[cfg(test)]
    fn mix_columns(&self, block: &mut [u8; 16]) {
        for column in 0..4 {
            let a0 = block[4 * column];
            let a1 = block[4 * column + 1];
            let a2 = block[4 * column + 2];
            let a3 = block[4 * column + 3];
            block[4 * column] = xtime(a0) ^ (xtime(a1) ^ a1) ^ a2 ^ a3;
            block[4 * column + 1] = a0 ^ xtime(a1) ^ (xtime(a2) ^ a2) ^ a3;
            block[4 * column + 2] = a0 ^ a1 ^ xtime(a2) ^ (xtime(a3) ^ a3);
            block[4 * column + 3] = (xtime(a0) ^ a0) ^ a1 ^ a2 ^ xtime(a3);
        }
    }

    fn inv_mix_columns(&self, block: &mut [u8; 16]) {
        for column in 0..4 {
            let a0 = block[4 * column];
            let a1 = block[4 * column + 1];
            let a2 = block[4 * column + 2];
            let a3 = block[4 * column + 3];
            block[4 * column] = gmul(a0, 14) ^ gmul(a1, 11) ^ gmul(a2, 13) ^ gmul(a3, 9);
            block[4 * column + 1] = gmul(a0, 9) ^ gmul(a1, 14) ^ gmul(a2, 11) ^ gmul(a3, 13);
            block[4 * column + 2] = gmul(a0, 13) ^ gmul(a1, 9) ^ gmul(a2, 14) ^ gmul(a3, 11);
            block[4 * column + 3] = gmul(a0, 11) ^ gmul(a1, 13) ^ gmul(a2, 9) ^ gmul(a3, 14);
        }
    }

    /// Only the tests encrypt, so this half of the cipher is test-only.
    #[cfg(test)]
    fn encrypt_block(&self, block: &mut [u8; 16]) {
        self.add_round_key(block, 0);
        for round in 1..10 {
            self.sub_bytes(block);
            self.shift_rows(block);
            self.mix_columns(block);
            self.add_round_key(block, round);
        }
        self.sub_bytes(block);
        self.shift_rows(block);
        self.add_round_key(block, 10);
    }

    fn decrypt_block(&self, block: &mut [u8; 16]) {
        self.add_round_key(block, 10);
        for round in (1..10).rev() {
            self.inv_shift_rows(block);
            self.inv_sub_bytes(block);
            self.add_round_key(block, round);
            self.inv_mix_columns(block);
        }
        self.inv_shift_rows(block);
        self.inv_sub_bytes(block);
        self.add_round_key(block, 0);
    }
}

fn schedule(key: &[u8]) -> anyhow::Result<Schedule> {
    if key.len() != 16 {
        return Err(anyhow!(
            "AES-128 needs a 16-byte key, this one is {} bytes",
            key.len()
        ));
    }
    let mut fixed = [0u8; 16];
    fixed.copy_from_slice(key);
    Ok(Schedule::new(&fixed))
}

/// CBC-encrypt `data` (PKCS#7 padded) — only used by the tests.
#[cfg(test)]
fn encrypt_cbc(key: &[u8], iv: &[u8; 16], data: &[u8]) -> anyhow::Result<Vec<u8>> {
    let schedule = schedule(key)?;
    let mut out = Vec::with_capacity(data.len() + 16);
    let mut previous = *iv;
    let pad = 16 - (data.len() % 16);
    let mut padded = data.to_vec();
    padded.extend(std::iter::repeat(pad as u8).take(pad));
    for chunk in padded.chunks(16) {
        let mut block = [0u8; 16];
        block.copy_from_slice(chunk);
        for (byte, chain) in block.iter_mut().zip(previous.iter()) {
            *byte ^= *chain;
        }
        schedule.encrypt_block(&mut block);
        previous = block;
        out.extend_from_slice(&block);
    }
    Ok(out)
}

/// Decrypt one AES-128-CBC segment and strip its PKCS#7 padding.
pub fn decrypt_cbc(key: &[u8], iv: &[u8; 16], data: &[u8]) -> anyhow::Result<Vec<u8>> {
    if data.is_empty() {
        bail!("AES-128 segment is empty");
    }
    if data.len() % 16 != 0 {
        bail!(
            "AES-128 segment is {} bytes, which is not a multiple of 16",
            data.len()
        );
    }
    let schedule = schedule(key)?;
    let mut out = Vec::with_capacity(data.len());
    let mut previous = *iv;
    for chunk in data.chunks(16) {
        let mut block = [0u8; 16];
        block.copy_from_slice(chunk);
        let cipher = block;
        schedule.decrypt_block(&mut block);
        for index in 0..16 {
            out.push(block[index] ^ previous[index]);
        }
        previous = cipher;
    }

    let pad = *out.last().unwrap_or(&0) as usize;
    let padding_ok = pad > 0
        && pad <= 16
        && pad <= out.len()
        && out[out.len() - pad..].iter().all(|byte| *byte as usize == pad);
    if !padding_ok {
        bail!("AES-128 segment has bad padding (wrong key or IV?)");
    }
    out.truncate(out.len() - pad);
    Ok(out)
}

/// Parse the `IV=0x…` attribute of `#EXT-X-KEY` into 16 bytes.
pub fn parse_iv(text: &str) -> Option<[u8; 16]> {
    let hex = text.trim().strip_prefix("0x").or_else(|| text.trim().strip_prefix("0X"))?;
    if hex.len() != 32 {
        return None;
    }
    let mut iv = [0u8; 16];
    for (index, slot) in iv.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(iv)
}

/// The implicit IV of an AES-128 segment: its media sequence number, 128-bit BE.
pub fn sequence_iv(sequence: u64) -> [u8; 16] {
    let mut iv = [0u8; 16];
    iv[8..].copy_from_slice(&sequence.to_be_bytes());
    iv
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len() / 2)
            .map(|index| u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn known_answer_fips_197() {
        // FIPS-197 appendix C.1.
        let schedule = Schedule::new(&{
            let mut key = [0u8; 16];
            key.copy_from_slice(&hex("000102030405060708090a0b0c0d0e0f"));
            key
        });
        let mut block = [0u8; 16];
        block.copy_from_slice(&hex("00112233445566778899aabbccddeeff"));
        schedule.encrypt_block(&mut block);
        assert_eq!(
            block.to_vec(),
            hex("69c4e0d86a7b0430d8cdb78070b4c55a"),
            "forward cipher"
        );
        schedule.decrypt_block(&mut block);
        assert_eq!(
            block.to_vec(),
            hex("00112233445566778899aabbccddeeff"),
            "inverse cipher"
        );
    }

    #[test]
    fn s_box_starts_like_the_standard_table() {
        let table = tables();
        assert_eq!(table.forward[0x00], 0x63);
        assert_eq!(table.forward[0x01], 0x7c);
        assert_eq!(table.forward[0x53], 0xed);
        assert_eq!(table.inverse[0x63], 0x00);
    }

    #[test]
    fn cbc_round_trip_strips_padding() {
        let key = hex("000102030405060708090a0b0c0d0e0f");
        let iv = sequence_iv(7);
        let plain = b"an HLS segment that is not a multiple of sixteen".to_vec();
        let sealed = encrypt_cbc(&key, &iv, &plain).unwrap();
        assert_eq!(sealed.len() % 16, 0);
        assert_ne!(sealed, plain);
        assert_eq!(decrypt_cbc(&key, &iv, &sealed).unwrap(), plain);
    }

    #[test]
    fn cbc_rejects_a_wrong_key() {
        let iv = sequence_iv(1);
        let sealed = encrypt_cbc(&hex("000102030405060708090a0b0c0d0e0f"), &iv, b"payload").unwrap();
        let wrong = decrypt_cbc(&hex("0f0e0d0c0b0a09080706050403020100"), &iv, &sealed);
        assert!(wrong.is_err());
    }

    #[test]
    fn iv_attribute_and_sequence_iv() {
        assert_eq!(
            parse_iv("0x000102030405060708090A0B0C0D0E0F"),
            Some({
                let mut iv = [0u8; 16];
                iv.copy_from_slice(&hex("000102030405060708090a0b0c0d0e0f"));
                iv
            })
        );
        assert_eq!(parse_iv("0x1234"), None);
        let mut expected = [0u8; 16];
        expected[15] = 4;
        assert_eq!(sequence_iv(4), expected);
    }
}
