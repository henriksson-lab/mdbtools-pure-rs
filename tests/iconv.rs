//! Tests for `src/libmdb/iconv.rs` — charset conversion used when reading text
//! columns. These use *real* handles from `mdb_open` so that the `iconv_in` /
//! `iconv_out` descriptors set up by `mdb_iconv_init` are valid.
//!
//! Behavior (from `iconv.c`, HAVE_ICONV branch):
//!  * `mdb_target_charset` -> "UTF-8" when `MDBICONV` is unset.
//!  * `mdb_ascii2unicode` converts the target charset (UTF-8) to the on-disk
//!    encoding: UCS-2LE for Jet4 (then "unicode compressed"), the code page
//!    for Jet3. Returns the number of bytes written to `dest`.
//!  * `mdb_unicode2ascii` does the reverse, writing a NUL-terminated UTF-8
//!    string and returning its length (excluding the terminator).

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};

use mdbtools::libmdb::fakeglib::*;
use mdbtools::libmdb::file::{mdb_close, mdb_open};
use mdbtools::libmdb::iconv::*;
use mdbtools::mdbtools::*;

fn jet3_path() -> CString {
    CString::new(format!(
        "{}/tests/data/nwind.mdb",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}
fn jet4_path() -> CString {
    CString::new(format!(
        "{}/tests/data/ASampleDatabase.accdb",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

unsafe fn open(path: &CString) -> *mut MdbHandle {
    let mdb = mdb_open(path.to_bytes(), MdbFileFlags::MDB_NOFLAGS)
        .expect("mdb_open failed")
        .as_ptr();
    assert!(!mdb.is_null(), "mdb_open returned NULL for {:?}", path);
    mdb
}

unsafe fn jet_version(mdb: *mut MdbHandle) -> guint32 {
    (*mdb).f.as_ref().unwrap().borrow().jet_version
}

/// Helper: ascii2unicode then unicode2ascii, returning the recovered UTF-8
/// string plus the intermediate (on-disk-encoded) byte count.
unsafe fn round_trip(mdb: *mut MdbHandle, input: &str) -> (String, c_int, c_int) {
    let src = CString::new(input).unwrap();
    let src_bytes = src.as_bytes(); // not incl NUL

    // Encode to on-disk form. Give a generously sized buffer.
    let mut enc = vec![0u8; 4096];
    let enc_len = mdb_ascii2unicode(
        &mut *mdb,
        src.as_ptr(),
        src_bytes.len(),
        enc.as_mut_ptr() as *mut c_char,
        enc.len(),
    );
    assert!(enc_len >= 0, "ascii2unicode returned negative");

    // Decode back to UTF-8.
    let mut dec = vec![0u8; 4096];
    let dec_len = mdb_unicode2ascii(
        &mut *mdb,
        enc.as_ptr() as *const c_char,
        enc_len as usize,
        dec.as_mut_ptr() as *mut c_char,
        dec.len(),
    );
    assert!(dec_len >= 0, "unicode2ascii returned negative");

    let recovered = CStr::from_ptr(dec.as_ptr() as *const c_char)
        .to_string_lossy()
        .into_owned();
    // The reported length should match the NUL-terminated string length.
    assert_eq!(
        dec_len as usize,
        recovered.len(),
        "unicode2ascii return value disagrees with strlen of result"
    );
    (recovered, enc_len, dec_len)
}

/// 1. `mdb_target_charset` returns "UTF-8" for an open handle.
#[test]
fn test_target_charset() {
    unsafe {
        // MDBICONV must be unset for the default to apply.
        assert!(
            std::env::var_os("MDBICONV").is_none(),
            "MDBICONV is set in the environment; test expects the default"
        );
        for path in [jet3_path(), jet4_path()] {
            let mdb = open(&path);
            let cs = mdb_target_charset(&*mdb);
            assert!(!cs.is_empty(), "mdb_target_charset returned empty");
            let s = String::from_utf8_lossy(cs).into_owned();
            assert_eq!(s, "UTF-8", "unexpected target charset");
            mdb_close(mdb);
        }
    }
}

/// 2. ASCII round-trip on a Jet4 (.accdb) handle.
#[test]
fn test_ascii_roundtrip_jet4() {
    unsafe {
        let mdb = open(&jet4_path());
        // The .accdb is a post-Jet3 format (ACCDB_2007 here). In iconv.c the
        // only relevant distinction is IS_JET3 vs not; every non-Jet3 version
        // uses the UCS-2LE on-disk path.
        assert_ne!(
            jet_version(mdb),
            MDB_VER_JET3 as guint32,
            "ASampleDatabase.accdb is expected to use the non-Jet3 (UCS-2LE) path"
        );

        let input = "Hello";
        let (recovered, enc_len, _) = round_trip(mdb, input);
        assert_eq!(recovered, input, "Jet4 ASCII round-trip failed");

        // For Jet4 the on-disk form is UCS-2LE, so before "unicode
        // compression" a pure-ASCII string occupies 2 bytes per char.
        // The compression step (only applied when dlen>4) rewrites a
        // compressible (all-ASCII) string as: 0xff 0xfe + one byte per
        // char. So the reported encoded length for "Hello" (5 chars) is
        // either 10 (uncompressed) or 7 (compressed).
        assert!(
            enc_len == 2 * input.len() as c_int || enc_len == input.len() as c_int + 2,
            "unexpected Jet4 encoded length {} for {} ASCII chars",
            enc_len,
            input.len()
        );

        // Also verify a short string that skips the compression branch
        // (dlen<=4 after conversion): "Hi" -> 4 UCS-2LE bytes, no prefix.
        let (rec2, enc2, _) = round_trip(mdb, "Hi");
        assert_eq!(rec2, "Hi");
        assert_eq!(enc2, 4, "2-char ASCII should be 4 UCS-2LE bytes on Jet4");

        mdb_close(mdb);
    }
}

/// 3. ASCII round-trip on a Jet3 (nwind) handle (single-byte path).
#[test]
fn test_ascii_roundtrip_jet3() {
    unsafe {
        let mdb = open(&jet3_path());
        assert_eq!(
            jet_version(mdb),
            MDB_VER_JET3 as guint32,
            "nwind.mdb is expected to be Jet3"
        );

        let input = "Hello, world!";
        let (recovered, enc_len, _) = round_trip(mdb, input);
        assert_eq!(recovered, input, "Jet3 ASCII round-trip failed");
        // Jet3 single-byte code page: 1 byte per ASCII char, no compression.
        assert_eq!(
            enc_len,
            input.len() as c_int,
            "Jet3 ASCII should encode 1 byte per char"
        );

        mdb_close(mdb);
    }
}

/// 4. Non-ASCII round-trip with accented characters.
#[test]
fn test_nonascii_roundtrip() {
    unsafe {
        // Words from the Northwind data set with Latin-1 accents.
        let samples = ["México", "Bolívar", "Köln", "Århus"];

        // Jet4: UCS-2LE on disk can represent all of Latin-1, so a full
        // round-trip through UTF-8 -> UCS-2LE -> UTF-8 is lossless.
        let mdb4 = open(&jet4_path());
        for s in samples {
            let (recovered, enc_len, _) = round_trip(mdb4, s);
            assert_eq!(recovered, s, "Jet4 non-ASCII round-trip failed for {s:?}");
            assert!(enc_len > 0, "empty Jet4 encoding for {s:?}");
        }
        mdb_close(mdb4);

        // Jet3: nwind.mdb uses code page 1252 (WINDOWS-1252), which covers
        // Latin-1 accented letters, so these also round-trip losslessly.
        let mdb3 = open(&jet3_path());
        // NOTE: exact survival depends on the chars being representable in
        // the database code page (1252 here). Characters outside it would be
        // replaced by '?' by iconv's reverse step; the chosen samples are all
        // within CP1252.
        for s in samples {
            let (recovered, enc_len, _) = round_trip(mdb3, s);
            assert_eq!(recovered, s, "Jet3 non-ASCII round-trip failed for {s:?}");
            assert!(enc_len > 0, "empty Jet3 encoding for {s:?}");
        }
        mdb_close(mdb3);
    }
}

/// 5a. Empty-string input on both handles.
#[test]
fn test_empty_string() {
    unsafe {
        for path in [jet3_path(), jet4_path()] {
            let mdb = open(&path);
            // slen=0 with a NUL-terminated empty string: strlen() -> 0.
            let src = CString::new("").unwrap();
            let mut enc = vec![0u8; 64];
            let enc_len = mdb_ascii2unicode(
                &mut *mdb,
                src.as_ptr(),
                0,
                enc.as_mut_ptr() as *mut c_char,
                enc.len(),
            );
            assert_eq!(enc_len, 0, "empty ascii2unicode should write 0 bytes");

            let mut dec = vec![0u8; 64];
            let dec_len = mdb_unicode2ascii(
                &mut *mdb,
                enc.as_ptr() as *const c_char,
                enc_len as usize,
                dec.as_mut_ptr() as *mut c_char,
                dec.len(),
            );
            assert_eq!(dec_len, 0, "empty unicode2ascii should write 0 bytes");
            assert_eq!(dec[0], 0, "result must be NUL-terminated");
            mdb_close(mdb);
        }
    }
}

/// 5b. NULL/zero-dlen guards return 0 without crashing.
#[test]
fn test_null_and_zero_guards() {
    unsafe {
        let mdb = open(&jet4_path());
        let src = CString::new("abc").unwrap();
        let mut buf = vec![0u8; 16];

        // dlen == 0 -> early return 0.
        assert_eq!(
            mdb_ascii2unicode(&mut *mdb, src.as_ptr(), 3, buf.as_mut_ptr() as *mut c_char, 0),
            0
        );
        assert_eq!(
            mdb_unicode2ascii(&mut *mdb, src.as_ptr(), 3, buf.as_mut_ptr() as *mut c_char, 0),
            0
        );
        // NULL src -> 0.
        assert_eq!(
            mdb_ascii2unicode(
                &mut *mdb,
                std::ptr::null(),
                3,
                buf.as_mut_ptr() as *mut c_char,
                buf.len()
            ),
            0
        );
        // NULL dest -> 0.
        assert_eq!(
            mdb_unicode2ascii(&mut *mdb, src.as_ptr(), 3, std::ptr::null_mut(), 16),
            0
        );
        mdb_close(mdb);
    }
}

/// 5c. Exactly-sized destination buffer: the conversion must NUL-terminate
/// within `dlen` and never write past it.
#[test]
fn test_exact_sized_dest() {
    unsafe {
        let mdb = open(&jet3_path()); // single-byte path keeps sizing simple
        let input = "ABCD"; // 4 ASCII bytes -> 4 on-disk bytes (CP1252)

        // Encode.
        let src = CString::new(input).unwrap();
        let mut enc = vec![0u8; 16];
        let enc_len = mdb_ascii2unicode(
            &mut *mdb,
            src.as_ptr(),
            input.len(),
            enc.as_mut_ptr() as *mut c_char,
            enc.len(),
        );
        assert_eq!(enc_len, 4);

        // Decode into a buffer sized to hold exactly the 4 chars + NUL, with a
        // guard byte after it to detect overflow.
        let mut dec = [0xAAu8; 6]; // [0..5] usable as dlen=5, [5] is the guard
        let dec_len = mdb_unicode2ascii(
            &mut *mdb,
            enc.as_ptr() as *const c_char,
            enc_len as usize,
            dec.as_mut_ptr() as *mut c_char,
            5, // exactly len + 1 (for the NUL)
        );
        assert_eq!(dec_len, 4, "exact-sized decode length wrong");
        assert_eq!(&dec[0..4], b"ABCD");
        assert_eq!(dec[4], 0, "missing NUL terminator at dlen-1");
        assert_eq!(dec[5], 0xAA, "wrote past the destination buffer!");

        mdb_close(mdb);
    }
}
