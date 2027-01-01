# inflate test vectors

Produced once with CPython `zlib` (strategy `Z_FILTERED`/default, raw deflate via
`wbits=-15`), committed as fixtures so tests never depend on the fixture's
encoder availability:

- `dynamic_text.deflate` — `("The quick brown fox jumps over the lazy dog. " * 30).encode()`, dynamic Huffman block.
- `dynamic_mixed.deflate` — 3000 bytes drawn from `bytes(random.choice(b"abcde") ...)` with `random.seed(42)`, dynamic block.
- `dynamic_repetitive.deflate` — `b"ABCD" * 200`, dynamic block.
- `fixed_bytes.deflate` — `bytes(range(256)) * 4`, fixed Huffman block (BFINAL=1, BTYPE=01).
- `stored_ab.deflate` — hand-built stored block containing `AB`: `0x01 0x02 0x00 0xFD 0xFF 'A' 'B'`.

Expected decoded content for each is stated in `engine/src/inflate.rs`'s tests.
`