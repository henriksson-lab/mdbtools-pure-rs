//! Tests for the RC4 stream cipher translation (`src/libmdb/rc4.rs`).
//!
//! RC4 is a symmetric stream cipher (XOR with a keystream): applying it twice
//! with the same key returns the original plaintext.

use mdbtools::libmdb::fakeglib::*;
use mdbtools::libmdb::rc4::*;

/// Run `mdbi_rc4` over a copy of `data` with `key`, returning the transformed bytes.
fn rc4(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut key_buf = key.to_vec();
    let mut buf = data.to_vec();
    unsafe {
        mdbi_rc4(
            key_buf.as_mut_ptr(),
            key_buf.len() as guint32,
            buf.as_mut_ptr(),
            buf.len() as guint32,
        );
    }
    buf
}

/// Decode an even-length hex string into bytes.
fn unhex(s: &str) -> Vec<u8> {
    assert_eq!(s.len() % 2, 0, "hex string must have even length");
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("valid hex"))
        .collect()
}

/// Canonical RC4 known-answer vectors (key, plaintext, ciphertext-hex).
fn known_answer_vectors() -> Vec<(&'static [u8], &'static [u8], &'static str)> {
    vec![
        (b"Key", b"Plaintext", "BBF316E8D940AF0AD3"),
        (b"Wiki", b"pedia", "1021BF0420"),
        (b"Secret", b"Attack at dawn", "45A01F645FC35B383552544B9BF5"),
    ]
}

#[test]
fn known_answer_vectors_match() {
    for (key, plaintext, expected_hex) in known_answer_vectors() {
        let expected = unhex(expected_hex);
        let ct = rc4(key, plaintext);
        assert_eq!(
            ct,
            expected,
            "RC4 encrypt mismatch for key {:?} plaintext {:?}: got {} expected {}",
            String::from_utf8_lossy(key),
            String::from_utf8_lossy(plaintext),
            hex(&ct),
            expected_hex
        );
    }
}

#[test]
fn known_answer_vectors_decrypt() {
    // Applying RC4 to the canonical ciphertext recovers the plaintext.
    for (key, plaintext, expected_hex) in known_answer_vectors() {
        let ciphertext = unhex(expected_hex);
        let recovered = rc4(key, &ciphertext);
        assert_eq!(
            recovered,
            plaintext.to_vec(),
            "RC4 decrypt mismatch for key {:?}",
            String::from_utf8_lossy(key)
        );
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02X}", b)).collect()
}

#[test]
fn round_trip_various_sizes() {
    // Build deterministic pseudo-random-ish data of a given length.
    fn make_data(len: usize) -> Vec<u8> {
        (0..len).map(|i| ((i * 31 + 7) & 0xff) as u8).collect()
    }

    let keys: &[&[u8]] = &[b"k", b"Key", b"Secret", b"a-longer-rc4-key-1234567890"];
    let sizes = [0usize, 1, 5, 16, 255, 256, 257, 512, 1000];

    for key in keys {
        for &size in &sizes {
            let original = make_data(size);

            // Encrypt.
            let encrypted = rc4(key, &original);
            assert_eq!(
                encrypted.len(),
                original.len(),
                "length must be preserved (key {:?}, size {})",
                String::from_utf8_lossy(key),
                size
            );

            // Decrypt by applying RC4 again with the same key.
            let decrypted = rc4(key, &encrypted);
            assert_eq!(
                decrypted,
                original,
                "round-trip failed for key {:?}, size {}",
                String::from_utf8_lossy(key),
                size
            );

            // For non-empty data the ciphertext should differ from plaintext
            // (a sanity check that something actually happened).
            if size > 0 {
                assert_ne!(
                    encrypted,
                    original,
                    "ciphertext equals plaintext for key {:?}, size {}",
                    String::from_utf8_lossy(key),
                    size
                );
            }
        }
    }
}

#[test]
fn determinism_same_input_same_output() {
    let key = b"determinism-key";
    let data: Vec<u8> = (0..300u32).map(|i| (i % 251) as u8).collect();

    let first = rc4(key, &data);
    for _ in 0..5 {
        let again = rc4(key, &data);
        assert_eq!(again, first, "RC4 output was not deterministic");
    }
}

#[test]
fn empty_buffer_is_noop() {
    let out = rc4(b"anykey", &[]);
    assert!(out.is_empty(), "empty buffer should stay empty");
}
