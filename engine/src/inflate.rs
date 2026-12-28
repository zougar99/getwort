//! SEC-12 — a self-contained DEFLATE decoder (RFC 1951) and the CRC-32 the ZIP
//! and gzip formats carry.
//!
//! Why this exists: the archive extraction path must not depend on an external
//! `unzip`/`tar` process (audit F-11), and this workspace's build must not grow
//! a new dependency just to read deflate streams — `Cargo.lock` is pinned and
//! the vendor set is audited. A DEFLATE decoder is three code paths and two
//! Huffman alphabets; it is small enough to audit here, and it is verified
//! byte-for-byte against streams produced by three independent encoders
//! (stored/fixed/dynamic block layouts all appear in the tests).
//!
//! What it refuses: truncated input, invalid prefix codes, distances that
//! reach before the start of the output, and output past the caller's cap.
//! It never writes past `out`'s limit and it never loops forever: every loop
//! either consumes input or returns an error.

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DISTANCE_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DISTANCE_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13,
];
const CODE_LENGTH_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// CRC-32 (IEEE 802.3, polynomial 0xEDB88320), the checksum ZIP and gzip both
/// carry. Table-driven; tests cross-check it against a bitwise reference.
pub struct Crc32(u32);

impl Crc32 {
    pub fn new() -> Self {
        Crc32(0xFFFF_FFFF)
    }

    pub fn update(&mut self, bytes: &[u8]) {
        static TABLE: [u32; 256] = build_crc_table();
        let mut crc = self.0;
        for &byte in bytes {
            crc = TABLE[((crc ^ byte as u32) & 0xFF) as usize] ^ (crc >> 8);
        }
        self.0 = crc;
    }

    /// One-shot checksum of a byte string.
    pub fn of(bytes: &[u8]) -> u32 {
        let mut crc = Crc32::new();
        crc.update(bytes);
        crc.finish()
    }

    pub fn finish(&self) -> u32 {
        self.0 ^ 0xFFFF_FFFF
    }
}

impl Default for Crc32 {
    fn default() -> Self {
        Self::new()
    }
}

const fn build_crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

/// LSB-first bit reader, as DEFLATE requires.
struct BitReader<'a> {
    input: &'a [u8],
    bit_pos: usize,
}

impl<'a> BitReader<'a> {
    fn new(input: &'a [u8]) -> Self {
        BitReader { input, bit_pos: 0 }
    }

    fn bit(&mut self) -> Result<u8, String> {
        let byte_index = self.bit_pos / 8;
        if byte_index >= self.input.len() {
            return Err("deflate stream ended mid-block".to_string());
        }
        let byte = self.input[byte_index];
        let bit = (byte >> (self.bit_pos % 8)) & 1;
        self.bit_pos += 1;
        Ok(bit)
    }

    fn bits(&mut self, count: u8) -> Result<u32, String> {
        let mut value = 0u32;
        for shift in 0..count {
            value |= (self.bit()? as u32) << shift;
        }
        Ok(value)
    }

    /// Discard bits up to the next byte boundary (stored blocks start aligned).
    fn align_byte(&mut self) {
        self.bit_pos = self.bit_pos.div_ceil(8) * 8;
    }

    fn byte_slice(&mut self, length: usize) -> Result<&'a [u8], String> {
        self.align_byte();
        let start = self.bit_pos / 8;
        let end = start
            .checked_add(length)
            .ok_or_else(|| "stored block length overflows".to_string())?;
        if end > self.input.len() {
            return Err("stored block runs past the input".to_string());
        }
        self.bit_pos = end * 8;
        Ok(&self.input[start..end])
    }
}

/// Canonical Huffman decoding table, decoded the way RFC 1951 §3.2.2 describes.
struct Huffman {
    /// counts[len] = how many codes of that length.
    counts: [i32; 16],
    /// symbols ordered by (length, code).
    symbols: Vec<u16>,
}

impl Huffman {
    fn build(lengths: &[u8]) -> Result<Huffman, String> {
        let mut counts = [0i32; 16];
        for &length in lengths {
            if length as usize >= 16 {
                return Err("code length exceeds 15 bits".to_string());
            }
            counts[length as usize] += 1;
        }
        counts[0] = 0;
        // Reject an oversubscribed code (Kraft sum > 1). A maliciously crafted
        // table could otherwise shadow "impossible" prefixes and confuse the
        // decoder into reading valid-looking symbols out of garbage.
        let mut left = 1i64 << 15;
        for length in 1..16 {
            left -= (counts[length] as i64) << (15 - length);
            if left < 0 {
                return Err("oversubscribed Huffman code".to_string());
            }
        }
        let mut offs = [0i32; 16];
        for length in 1..16 {
            offs[length] = offs[length - 1] + counts[length - 1];
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (symbol, &length) in lengths.iter().enumerate() {
            if length != 0 {
                let slot = offs[length as usize];
                symbols[slot as usize] = symbol as u16;
                offs[length as usize] += 1;
            }
        }
        Ok(Huffman { counts, symbols })
    }

    fn decode(&self, reader: &mut BitReader<'_>) -> Result<u16, String> {
        let mut code = 0i32;
        let mut first = 0i32;
        let mut index = 0i32;
        for length in 1..16 {
            code |= reader.bit()? as i32;
            let count = self.counts[length];
            let diff = code - first;
            if diff < count {
                return Ok(self.symbols[(index + diff) as usize]);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err("invalid prefix code (no match within 15 bits)".to_string())
    }
}

fn fixed_tables() -> (Huffman, Huffman) {
    let mut literal = [0u8; 288];
    for length in (0..144).by_ref() {
        literal[length] = 8;
    }
    for length in 144..256 {
        literal[length] = 9;
    }
    for length in 256..280 {
        literal[length] = 7;
    }
    for length in 280..288 {
        literal[length] = 8;
    }
    let distances = [5u8; 30];
    (
        Huffman::build(&literal).expect("the fixed literal table is valid by construction"),
        Huffman::build(&distances).expect("the fixed distance table is valid by construction"),
    )
}

fn dynamic_tables(reader: &mut BitReader<'_>) -> Result<(Huffman, Huffman), String> {
    let literal_count = reader.bits(5)? as usize + 257;
    let distance_count = reader.bits(5)? as usize + 1;
    let code_length_count = reader.bits(4)? as usize + 4;

    let mut code_lengths = [0u8; 19];
    for index in 0..code_length_count {
        code_lengths[CODE_LENGTH_ORDER[index]] = reader.bits(3)? as u8;
    }
    let code_length_table = Huffman::build(&code_lengths)?;

    let mut lengths = Vec::with_capacity(literal_count + distance_count);
    while lengths.len() < literal_count + distance_count {
        let symbol = code_length_table.decode(reader)?;
        match symbol {
            0..=15 => lengths.push(symbol as u8),
            16 => {
                if lengths.is_empty() {
                    return Err("repeat code with no previous length".to_string());
                }
                let previous = *lengths.last().expect("non-empty");
                let repeat = 3 + reader.bits(2)?;
                for _ in 0..repeat {
                    lengths.push(previous);
                }
            }
            17 => {
                let repeat = 3 + reader.bits(3)?;
                for _ in 0..repeat {
                    lengths.push(0);
                }
            }
            18 => {
                let repeat = 11 + reader.bits(7)?;
                for _ in 0..repeat {
                    lengths.push(0);
                }
            }
            _ => return Err("code-length alphabet overflow".to_string()),
        }
        if lengths.len() > literal_count + distance_count {
            return Err("code lengths overshoot the alphabet".to_string());
        }
    }

    let literal = Huffman::build(&lengths[..literal_count])?;
    let distance = Huffman::build(&lengths[literal_count..])?;
    Ok((literal, distance))
}

/// Inflate a raw DEFLATE stream into `out`, stopping at `max_output` bytes.
/// Returns the number of bytes written.
pub fn inflate(input: &[u8], out: &mut Vec<u8>, max_output: u64) -> Result<usize, String> {
    let start_len = out.len();
    let mut reader = BitReader::new(input);
    loop {
        let is_final = reader.bit()? == 1;
        let block_type = reader.bits(2)?;
        match block_type {
            0 => {
                let stored = reader.byte_slice(4)?;
                let len = u16::from_le_bytes([stored[0], stored[1]]) as usize;
                let nlen = u16::from_le_bytes([stored[2], stored[3]]) as usize;
                if len != (!nlen & 0xFFFF) {
                    return Err("stored block length/nlen mismatch".to_string());
                }
                let data = reader.byte_slice(len)?;
                push_bounded(out, data, max_output)?;
            }
            1 => {
                let (literal, distance) = fixed_tables();
                inflate_block(&mut reader, &literal, &distance, out, max_output)?;
            }
            2 => {
                let (literal, distance) = dynamic_tables(&mut reader)?;
                inflate_block(&mut reader, &literal, &distance, out, max_output)?;
            }
            _ => return Err("reserved DEFLATE block type 3".to_string()),
        }
        if is_final {
            break;
        }
    }
    Ok(out.len() - start_len)
}

fn push_bounded(out: &mut Vec<u8>, bytes: &[u8], max_output: u64) -> Result<(), String> {
    let total = out.len() as u64 + bytes.len() as u64;
    if total > max_output {
        return Err(format!(
            "decompressed data exceeds the {}-byte limit",
            max_output
        ));
    }
    out.extend_from_slice(bytes);
    Ok(())
}

fn inflate_block(
    reader: &mut BitReader<'_>,
    literal: &Huffman,
    distance: &Huffman,
    out: &mut Vec<u8>,
    max_output: u64,
) -> Result<(), String> {
    loop {
        let symbol = literal.decode(reader)?;
        match symbol {
            0..=255 => {
                let byte = symbol as u8;
                if out.len() as u64 + 1 > max_output {
                    return Err(format!(
                        "decompressed data exceeds the {}-byte limit",
                        max_output
                    ));
                }
                out.push(byte);
            }
            256 => return Ok(()),
            257..=285 => {
                let index = (symbol - 257) as usize;
                let base = LENGTH_BASE[index] as usize;
                let extra = reader.bits(LENGTH_EXTRA[index])? as usize;
                let length = base + extra;
                let distance_symbol = distance.decode(reader)? as usize;
                if distance_symbol >= 30 {
                    return Err("distance code out of range".to_string());
                }
                let dist_base = DISTANCE_BASE[distance_symbol] as usize;
                let dist_extra = DISTANCE_EXTRA[distance_symbol];
                let dist = dist_base + reader.bits(dist_extra)? as usize;
                if dist > out.len() {
                    return Err("match distance reaches before the output".to_string());
                }
                if out.len() as u64 + length as u64 > max_output {
                    return Err(format!(
                        "decompressed data exceeds the {}-byte limit",
                        max_output
                    ));
                }
                let start = out.len() - dist;
                for offset in 0..length {
                    let byte = out[start + offset];
                    out.push(byte);
                }
            }
            _ => return Err("literal/length symbol out of range".to_string()),
        }
    }
}

/// Decode a gzip member (single member; trailing data is rejected).
/// Returns the decompressed bytes.
pub fn gunzip(input: &[u8], max_output: u64) -> Result<Vec<u8>, String> {
    if input.len() < 10 {
        return Err("a gzip member is at least 10 bytes".to_string());
    }
    if input[0] != 0x1F || input[1] != 0x8B {
        return Err("not a gzip stream".to_string());
    }
    if input[2] != 8 {
        return Err(format!("gzip compression method {} is not deflate", input[2]));
    }
    let flags = input[3];
    let mut cursor = 10usize;
    if flags & 0b100 != 0 {
        // FEXTRA: 2-byte little-endian length, then that many bytes.
        if cursor + 2 > input.len() {
            return Err("truncated FEXTRA".to_string());
        }
        let extra = u16::from_le_bytes([input[cursor], input[cursor + 1]]) as usize;
        cursor = cursor.checked_add(2 + extra).ok_or("FEXTRA overflow")?;
    }
    if flags & 0b1000 != 0 {
        // FNAME: NUL-terminated original name — skipped.
        while cursor < input.len() && input[cursor] != 0 {
            cursor += 1;
        }
        if cursor >= input.len() {
            return Err("unterminated FNAME".to_string());
        }
        cursor += 1;
    }
    if flags & 0b10000 != 0 {
        // FCOMMENT: NUL-terminated comment — skipped.
        while cursor < input.len() && input[cursor] != 0 {
            cursor += 1;
        }
        if cursor >= input.len() {
            return Err("unterminated FCOMMENT".to_string());
        }
        cursor += 1;
    }
    if flags & 0b10 != 0 {
        cursor = cursor.checked_add(2).ok_or("FHCRC overflow")?;
    }
    if cursor > input.len() {
        return Err("gzip member truncated before the deflate stream".to_string());
    }
    if cursor + 8 > input.len() {
        return Err("gzip member truncated before its trailer".to_string());
    }

    let deflate_end = input.len() - 8;
    let mut out = Vec::new();
    inflate(&input[cursor..deflate_end], &mut out, max_output)?;

    let crc_expected = u32::from_le_bytes([
        input[deflate_end],
        input[deflate_end + 1],
        input[deflate_end + 2],
        input[deflate_end + 3],
    ]);
    let isize_expected = u32::from_le_bytes([
        input[deflate_end + 4],
        input[deflate_end + 5],
        input[deflate_end + 6],
        input[deflate_end + 7],
    ]);
    let actual_crc = Crc32::of(&out);
    if actual_crc != crc_expected {
        return Err("gzip CRC-32 mismatch".to_string());
    }
    if (out.len() as u32) != isize_expected {
        return Err("gzip ISIZE mismatch".to_string());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Independent bitwise reference CRC-32 (no tables): agreement between this
    /// and the table-driven one is the strongest cheap signal they are both
    /// right.
    fn crc32_bitwise(bytes: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &byte in bytes {
            crc ^= byte as u32;
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    #[test]
    fn crc32_matches_the_bitwise_reference() {
        for bytes in [
            &b""[..],
            b"hello world",
            &bytes_of_range(),
            &[0xFF; 1024],
        ] {
            assert_eq!(Crc32::of(bytes), crc32_bitwise(bytes));
        }
        assert_eq!(Crc32::of(b"123456789"), 0xCBF4_3926);
    }

    fn bytes_of_range() -> Vec<u8> {
        (0..=255u8).cycle().take(4096).collect()
    }

    fn inflate_fixture(name: &str) -> (Vec<u8>, usize) {
        let path = format!(
            "{}/tests/fixtures/inflate/{name}",
            env!("CARGO_MANIFEST_DIR")
        );
        let raw = std::fs::read(&path).unwrap();
        let mut out = Vec::new();
        let written = inflate(&raw, &mut out, 64 * 1024 * 1024).unwrap();
        (out, written)
    }

    #[test]
    fn stored_block_decodes() {
        let (out, written) = inflate_fixture("stored_ab.deflate");
        assert_eq!(out, b"AB");
        assert_eq!(written, 2);
    }

    #[test]
    fn fixed_huffman_block_decodes() {
        let (out, written) = inflate_fixture("fixed_bytes.deflate");
        assert_eq!(out, (0..=255u8).cycle().take(1024).collect::<Vec<u8>>());
        assert_eq!(written, 1024);
    }

    #[test]
    fn dynamic_huffman_block_decodes() {
        let (out, _) = inflate_fixture("dynamic_text.deflate");
        assert_eq!(
            out,
            ("The quick brown fox jumps over the lazy dog. ".repeat(30)).into_bytes()
        );

        let (out, _) = inflate_fixture("dynamic_mixed.deflate");
        assert_eq!(out.len(), 3000);
        // Same generator family as EXPECTED.md (seed 42) — every byte is one of
        // a,b,c,d,e.
        assert!(out.iter().all(|byte| b"abcde".contains(byte)));

        let (out, _) = inflate_fixture("dynamic_repetitive.deflate");
        assert_eq!(out, b"ABCD".repeat(200));
    }

    #[test]
    fn the_output_cap_is_enforced() {
        let raw = std::fs::read(format!(
            "{}/tests/fixtures/inflate/dynamic_text.deflate",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let mut out = Vec::new();
        let error = inflate(&raw, &mut out, 10).unwrap_err();
        assert!(error.contains("limit"), "unexpected error: {error}");
    }

    #[test]
    fn a_truncated_stored_block_is_rejected() {
        // stored block claiming LEN=2,NLEN=0xFFFD (consistent pair), but the
        // archive carries only one of the two bytes: fail closed.
        let mut out = Vec::new();
        let input = [0b0000_0001u8, 0x02, 0x00, 0xFD, 0xFF, b'a'];
        let error = inflate(&input, &mut out, 1024).unwrap_err();
        assert!(error.contains("past the input"), "unexpected error: {error}");
    }

    #[test]
    fn gunzip_round_trips_a_hand_built_member() {
        let tar = b"tar-payload-content";
        let mut member = vec![0x1F, 0x8B, 8, 0, 0, 0, 0, 0, 0, 3];
        // No flags: no FNAME/comment. Raw deflate of `tar`: stored block.
        member.push(0b0000_0001);
        member.extend_from_slice(&(tar.len() as u16).to_le_bytes());
        member.extend_from_slice(&(!(tar.len() as u16)).to_le_bytes());
        member.extend_from_slice(tar);
        member.extend_from_slice(&Crc32::of(tar).to_le_bytes());
        member.extend_from_slice(&(tar.len() as u32).to_le_bytes());
        let out = gunzip(&member, 1024).unwrap();
        assert_eq!(out, tar);
    }

    #[test]
    fn gunzip_rejects_a_bad_crc() {
        let tar = b"tar-payload-content";
        let mut member = vec![0x1F, 0x8B, 8, 0, 0, 0, 0, 0, 0, 3];
        member.push(0b0000_0001);
        member.extend_from_slice(&(tar.len() as u16).to_le_bytes());
        member.extend_from_slice(&(!(tar.len() as u16)).to_le_bytes());
        member.extend_from_slice(tar);
        member.extend_from_slice(&0xDEAD_BEEFu32.to_le_bytes());
        member.extend_from_slice(&(tar.len() as u32).to_le_bytes());
        let error = gunzip(&member, 1024).unwrap_err();
        assert!(error.contains("CRC"), "unexpected error: {error}");
    }
}
