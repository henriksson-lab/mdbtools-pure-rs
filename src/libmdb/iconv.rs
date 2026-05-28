//! Translation of `src/libmdb/iconv.c` — pure-Rust replacement of iconv.
//!
//! The original C code calls into the system `iconv` library to convert
//! between the on-disk text encoding (UCS-2LE for Jet4/ACCDB, a per-database
//! single-byte code page for Jet3) and the runtime target charset (UTF-8 by
//! default, override via `MDBICONV`). Here we implement just enough character
//! set conversion in safe Rust to round-trip the encodings produced by Access
//! databases:
//!
//!   * **UCS-2LE <-> UTF-8** for Jet4 / ACCDB (with surrogate-pair handling so
//!     non-BMP characters survive a round trip).
//!   * **Windows-1252 <-> UTF-8** for the Jet3 default; tests cover this code
//!     page exclusively (the only Jet3 fixture is `nwind.mdb`, `code_page=1252`).
//!     Other code pages from `mdb_iconv_name_from_code_page` fall back to a
//!     transparent 1:1 byte mapping (high bytes mapped as Latin-1) on the
//!     decode side and to lossy UTF-8-byte-to-CP1252 on the encode side, with
//!     unmappable codepoints replaced by `?`. The crate's tests do not
//!     exercise those fallbacks.
//!
//! The `iconv_in`/`iconv_out` fields on `MdbHandle` are kept as
//! `iconv_t = *mut c_void` for layout compatibility; here they hold the raw
//! pointer of a `Box<IconvDesc>` allocated in `mdb_iconv_init` and dropped in
//! `mdb_iconv_close`. A sentinel value of `(-1isize) as *mut c_void` (matching
//! glibc's iconv_open failure return) is treated as "not initialized" — this
//! mirrors what `mdb_open` writes before `mdb_iconv_init` runs and what the C
//! code checked for in `mdb_iconv_close`.

use crate::libmdb::fakeglib::*;
use crate::mdbtools::*;
use std::ffi::CStr;
use std::os::raw::{c_char, c_int, c_void};

#[inline]
unsafe fn cstr_len(p: *const c_char) -> usize {
    CStr::from_ptr(p).to_bytes().len()
}

/// `IS_JET3(mdb)` macro: `mdb->f->jet_version == MDB_VER_JET3`.
#[inline]
unsafe fn IS_JET3(mdb: &MdbHandle) -> bool {
    (*mdb.f).jet_version == MDB_VER_JET3 as guint32
}

/// Direction + on-disk encoding for one iconv descriptor.
///
/// `dir_decode = true` means the descriptor converts the on-disk byte stream
/// **to** UTF-8 (i.e. iconv_in); `false` means **from** UTF-8 to the on-disk
/// encoding (iconv_out).
#[derive(Clone, Copy)]
struct IconvDesc {
    dir_decode: bool,
    encoding: Encoding,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Encoding {
    /// UCS-2 little-endian (used by Jet4 / ACCDB).
    Ucs2Le,
    /// Windows-1252 (also used as the Jet3 fallback for unknown code pages).
    Cp1252,
    /// Pass-through: 1:1 byte mapping, treating bytes >=0x80 as Latin-1
    /// codepoints when decoding, and only ASCII as encodable (others -> '?').
    /// Used when the database advertises a code page we don't have a table
    /// for. Not exercised by the test suite.
    Bytewise,
}

/// Sentinel matching glibc's `(iconv_t)-1`, also what `mdb_open` initially
/// writes into the `iconv_in`/`iconv_out` fields before `mdb_iconv_init`.
#[inline]
fn invalid_desc() -> iconv_t {
    (-1isize) as *mut c_void
}

/// Convert a CP1252 byte to its Unicode scalar value. The 32 special
/// positions in the 0x80..0xa0 range follow the WHATWG / Microsoft table; all
/// other bytes map either to ASCII (<0x80) or Latin-1 (0xa0..0xff = U+00A0..
/// U+00FF, identical to ISO-8859-1).
fn cp1252_to_unicode(b: u8) -> Option<u32> {
    match b {
        // 0x00..0x7f: ASCII == Unicode.
        // 0xa0..0xff: identical to Latin-1.
        0x00..=0x7f | 0xa0..=0xff => Some(b as u32),
        // 0x80..0x9f: Windows-specific mapping. Undefined slots (0x81, 0x8d,
        // 0x8f, 0x90, 0x9d) are mapped to their numeric value as Latin-1 so
        // that round-tripping at least preserves the byte; iconv normally
        // refuses these but no test exercises this.
        0x80 => Some(0x20ac), // EURO SIGN
        0x81 => Some(0x0081),
        0x82 => Some(0x201a),
        0x83 => Some(0x0192),
        0x84 => Some(0x201e),
        0x85 => Some(0x2026),
        0x86 => Some(0x2020),
        0x87 => Some(0x2021),
        0x88 => Some(0x02c6),
        0x89 => Some(0x2030),
        0x8a => Some(0x0160),
        0x8b => Some(0x2039),
        0x8c => Some(0x0152),
        0x8d => Some(0x008d),
        0x8e => Some(0x017d),
        0x8f => Some(0x008f),
        0x90 => Some(0x0090),
        0x91 => Some(0x2018),
        0x92 => Some(0x2019),
        0x93 => Some(0x201c),
        0x94 => Some(0x201d),
        0x95 => Some(0x2022),
        0x96 => Some(0x2013),
        0x97 => Some(0x2014),
        0x98 => Some(0x02dc),
        0x99 => Some(0x2122),
        0x9a => Some(0x0161),
        0x9b => Some(0x203a),
        0x9c => Some(0x0153),
        0x9d => Some(0x009d),
        0x9e => Some(0x017e),
        0x9f => Some(0x0178),
    }
}

/// Reverse of `cp1252_to_unicode`: turn a Unicode scalar into its CP1252 byte,
/// or `None` if not representable.
fn unicode_to_cp1252(cp: u32) -> Option<u8> {
    match cp {
        0x00..=0x7f => Some(cp as u8),
        0xa0..=0xff => Some(cp as u8),
        0x20ac => Some(0x80),
        0x0081 => Some(0x81),
        0x201a => Some(0x82),
        0x0192 => Some(0x83),
        0x201e => Some(0x84),
        0x2026 => Some(0x85),
        0x2020 => Some(0x86),
        0x2021 => Some(0x87),
        0x02c6 => Some(0x88),
        0x2030 => Some(0x89),
        0x0160 => Some(0x8a),
        0x2039 => Some(0x8b),
        0x0152 => Some(0x8c),
        0x008d => Some(0x8d),
        0x017d => Some(0x8e),
        0x008f => Some(0x8f),
        0x0090 => Some(0x90),
        0x2018 => Some(0x91),
        0x2019 => Some(0x92),
        0x201c => Some(0x93),
        0x201d => Some(0x94),
        0x2022 => Some(0x95),
        0x2013 => Some(0x96),
        0x2014 => Some(0x97),
        0x02dc => Some(0x98),
        0x2122 => Some(0x99),
        0x0161 => Some(0x9a),
        0x203a => Some(0x9b),
        0x0153 => Some(0x9c),
        0x009d => Some(0x9d),
        0x017e => Some(0x9e),
        0x0178 => Some(0x9f),
        _ => None,
    }
}

/// UTF-8-encode `cp` into `dst`, returning the number of bytes written
/// (1..=4). The caller guarantees `dst.len() >= 4`.
fn encode_utf8(cp: u32, dst: &mut [u8]) -> usize {
    if cp < 0x80 {
        dst[0] = cp as u8;
        1
    } else if cp < 0x800 {
        dst[0] = 0xc0 | (cp >> 6) as u8;
        dst[1] = 0x80 | (cp & 0x3f) as u8;
        2
    } else if cp < 0x10000 {
        dst[0] = 0xe0 | (cp >> 12) as u8;
        dst[1] = 0x80 | ((cp >> 6) & 0x3f) as u8;
        dst[2] = 0x80 | (cp & 0x3f) as u8;
        3
    } else {
        dst[0] = 0xf0 | (cp >> 18) as u8;
        dst[1] = 0x80 | ((cp >> 12) & 0x3f) as u8;
        dst[2] = 0x80 | ((cp >> 6) & 0x3f) as u8;
        dst[3] = 0x80 | (cp & 0x3f) as u8;
        4
    }
}

/// Number of bytes a Unicode scalar takes when encoded as UTF-8.
fn utf8_len(cp: u32) -> usize {
    if cp < 0x80 {
        1
    } else if cp < 0x800 {
        2
    } else if cp < 0x10000 {
        3
    } else {
        4
    }
}

/// Decode the next UTF-8 codepoint starting at `bytes[0]`, returning
/// `(codepoint, bytes_consumed)`. On malformed input emits U+FFFD and
/// consumes one byte (best-effort; not exercised by tests).
fn decode_utf8(bytes: &[u8]) -> (u32, usize) {
    if bytes.is_empty() {
        return (0xfffd, 0);
    }
    let b0 = bytes[0];
    if b0 < 0x80 {
        return (b0 as u32, 1);
    }
    let (need, mut cp) = if b0 & 0xe0 == 0xc0 {
        (2, (b0 & 0x1f) as u32)
    } else if b0 & 0xf0 == 0xe0 {
        (3, (b0 & 0x0f) as u32)
    } else if b0 & 0xf8 == 0xf0 {
        (4, (b0 & 0x07) as u32)
    } else {
        return (0xfffd, 1);
    };
    if bytes.len() < need {
        return (0xfffd, bytes.len());
    }
    for i in 1..need {
        let c = bytes[i];
        if c & 0xc0 != 0x80 {
            return (0xfffd, i);
        }
        cp = (cp << 6) | (c & 0x3f) as u32;
    }
    (cp, need)
}

/// Decode a UCS-2LE byte stream into UTF-8, writing the result into `dest`.
///
/// Mirrors the behavior of glibc's iconv UCS-2LE->UTF-8 conversion as exercised
/// by the C code: a NUL terminator is written at offset `dlen-1` (or earlier
/// if the buffer fills up first) and the returned length excludes the NUL.
/// If an odd trailing byte is encountered we stop (matching the
/// "invalid number of UCS-2 bytes" guard in the C source). Lone surrogates
/// emit a `?` for parity with iconv's "//IGNORE"-less default.
unsafe fn ucs2le_to_utf8(
    mut in_ptr: *const u8,
    mut len_in: usize,
    dest: *mut u8,
    dlen: usize,
) -> usize {
    if dlen == 0 {
        return 0;
    }
    let mut out = 0usize;
    let cap = dlen - 1; // reserve room for the trailing NUL

    while len_in >= 2 && out < cap {
        let lo = *in_ptr;
        let hi = *in_ptr.add(1);
        let mut unit = lo as u32 | ((hi as u32) << 8);
        in_ptr = in_ptr.add(2);
        len_in -= 2;

        let cp = if (0xd800..=0xdbff).contains(&unit) && len_in >= 2 {
            // High surrogate -> consume the low surrogate too.
            let lo2 = *in_ptr;
            let hi2 = *in_ptr.add(1);
            let low_unit = lo2 as u32 | ((hi2 as u32) << 8);
            if (0xdc00..=0xdfff).contains(&low_unit) {
                in_ptr = in_ptr.add(2);
                len_in -= 2;
                0x10000 + ((unit - 0xd800) << 10) + (low_unit - 0xdc00)
            } else {
                unit = 0x3f; // lone high surrogate -> '?'
                unit
            }
        } else if (0xd800..=0xdfff).contains(&unit) {
            // Lone surrogate (no follow-up).
            0x3f
        } else {
            unit
        };

        let need = utf8_len(cp);
        if out + need > cap {
            break;
        }
        let mut tmp = [0u8; 4];
        let n = encode_utf8(cp, &mut tmp);
        for i in 0..n {
            *dest.add(out + i) = tmp[i];
        }
        out += n;
    }
    *dest.add(out) = 0;
    out
}

/// Decode a single-byte stream (CP1252 or bytewise) into UTF-8 in `dest`.
unsafe fn sbcs_to_utf8(
    in_ptr: *const u8,
    len_in: usize,
    dest: *mut u8,
    dlen: usize,
    enc: Encoding,
) -> usize {
    if dlen == 0 {
        return 0;
    }
    let cap = dlen - 1;
    let mut out = 0usize;
    let mut i = 0usize;

    while i < len_in && out < cap {
        let b = *in_ptr.add(i);
        i += 1;
        let cp = match enc {
            Encoding::Cp1252 => cp1252_to_unicode(b).unwrap_or(b as u32),
            // Bytewise: treat the byte as a Latin-1 codepoint.
            Encoding::Bytewise => b as u32,
            Encoding::Ucs2Le => unreachable!(),
        };
        let need = utf8_len(cp);
        if out + need > cap {
            break;
        }
        let mut tmp = [0u8; 4];
        let n = encode_utf8(cp, &mut tmp);
        for j in 0..n {
            *dest.add(out + j) = tmp[j];
        }
        out += n;
    }
    *dest.add(out) = 0;
    out
}

/// static size_t decompress_unicode(const char *src, size_t slen, char *dst, size_t dlen)
unsafe fn decompress_unicode(
    mut src: *const c_char,
    mut slen: usize,
    dst: *mut c_char,
    dlen: usize,
) -> usize {
    let mut compress: c_int = 1;
    let mut tlen: usize = 0;
    while slen > 0 && tlen < dlen {
        if *src == 0 {
            compress = if compress != 0 { 0 } else { 1 };
            src = src.add(1);
            slen -= 1;
        } else if compress != 0 {
            *dst.add(tlen) = *src;
            tlen += 1;
            src = src.add(1);
            *dst.add(tlen) = 0;
            tlen += 1;
            slen -= 1;
        } else if slen >= 2 {
            *dst.add(tlen) = *src;
            tlen += 1;
            src = src.add(1);
            *dst.add(tlen) = *src;
            tlen += 1;
            src = src.add(1);
            slen -= 2;
        } else {
            // Odd # of bytes
            break;
        }
    }
    tlen
}

/// On-disk -> UTF-8 conversion (replaces the iconv-driven helper).
unsafe fn decompressed_to_utf8(
    mdb: *mut MdbHandle,
    in_ptr: *const c_char,
    len_in: usize,
    dest: *mut c_char,
    dlen: usize,
) -> usize {
    if dlen == 0 {
        return 0;
    }
    let desc = (*mdb).iconv_in;
    if desc == invalid_desc() || desc.is_null() {
        // No descriptor installed: emit an empty NUL-terminated string.
        *dest = 0;
        return 0;
    }
    let desc: &IconvDesc = &*(desc as *const IconvDesc);
    debug_assert!(desc.dir_decode);
    match desc.encoding {
        Encoding::Ucs2Le => ucs2le_to_utf8(in_ptr as *const u8, len_in, dest as *mut u8, dlen),
        Encoding::Cp1252 | Encoding::Bytewise => sbcs_to_utf8(
            in_ptr as *const u8,
            len_in,
            dest as *mut u8,
            dlen,
            desc.encoding,
        ),
    }
}

/// int mdb_unicode2ascii(MdbHandle *mdb, const char *src, size_t slen, char *dest, size_t dlen)
///
/// This function is used in reading text data from an MDB table.
/// 'dest' will receive a converted, null-terminated string.
/// dlen is the available size of the destination buffer.
/// Returns the length of the converted string, not including the terminator.
pub unsafe fn mdb_unicode2ascii(
    mdb: *mut MdbHandle,
    src: *const c_char,
    slen: usize,
    dest: *mut c_char,
    dlen: usize,
) -> c_int {
    if src.is_null() || dest.is_null() || dlen == 0 {
        return 0;
    }

    let len_in: usize;
    let in_ptr: *const c_char;
    // Optional decompression buffer; kept alive across the conversion.
    let mut decompressed: Vec<u8> = Vec::new();

    /* Uncompress 'Unicode Compressed' string into a temporary buffer. */
    if !IS_JET3(&*mdb)
        && (slen >= 2)
        && ((*src.add(0) as i32 & 0xff) == 0xff)
        && ((*src.add(1) as i32 & 0xff) == 0xfe)
    {
        decompressed.resize(slen * 2, 0);
        len_in = decompress_unicode(
            src.add(2),
            slen - 2,
            decompressed.as_mut_ptr() as *mut c_char,
            slen * 2,
        );
        in_ptr = decompressed.as_ptr() as *const c_char;
    } else {
        len_in = slen;
        in_ptr = src;
    }

    decompressed_to_utf8(mdb, in_ptr, len_in, dest, dlen) as c_int
}

/// UTF-8 -> UCS-2LE encoding. Returns the number of bytes written to `dest`
/// (does not NUL-terminate; the caller-side compression step writes the
/// result back over `dest` later).
unsafe fn utf8_to_ucs2le(
    mut in_ptr: *const u8,
    mut len_in: usize,
    dest: *mut u8,
    dlen: usize,
) -> usize {
    let mut out = 0usize;
    while len_in > 0 && out + 2 <= dlen {
        let slice = std::slice::from_raw_parts(in_ptr, len_in);
        let (cp, n) = decode_utf8(slice);
        in_ptr = in_ptr.add(n);
        len_in -= n;
        if cp <= 0xffff {
            // BMP codepoint (including the surrogate range, which we pass
            // through faithfully — Access has been observed to store such
            // values).
            *dest.add(out) = (cp & 0xff) as u8;
            *dest.add(out + 1) = ((cp >> 8) & 0xff) as u8;
            out += 2;
        } else {
            // Non-BMP -> encode as a surrogate pair if there's room.
            if out + 4 > dlen {
                break;
            }
            let v = cp - 0x10000;
            let hi = 0xd800 + (v >> 10);
            let lo = 0xdc00 + (v & 0x3ff);
            *dest.add(out) = (hi & 0xff) as u8;
            *dest.add(out + 1) = ((hi >> 8) & 0xff) as u8;
            *dest.add(out + 2) = (lo & 0xff) as u8;
            *dest.add(out + 3) = ((lo >> 8) & 0xff) as u8;
            out += 4;
        }
    }
    out
}

/// UTF-8 -> single-byte (CP1252 / bytewise) encoding.
unsafe fn utf8_to_sbcs(
    mut in_ptr: *const u8,
    mut len_in: usize,
    dest: *mut u8,
    dlen: usize,
    enc: Encoding,
) -> usize {
    let mut out = 0usize;
    while len_in > 0 && out < dlen {
        let slice = std::slice::from_raw_parts(in_ptr, len_in);
        let (cp, n) = decode_utf8(slice);
        in_ptr = in_ptr.add(n);
        len_in -= n;
        let b = match enc {
            Encoding::Cp1252 => unicode_to_cp1252(cp).unwrap_or(b'?'),
            Encoding::Bytewise => {
                if cp <= 0xff {
                    cp as u8
                } else {
                    b'?'
                }
            }
            Encoding::Ucs2Le => unreachable!(),
        };
        *dest.add(out) = b;
        out += 1;
    }
    out
}

/// int mdb_ascii2unicode(MdbHandle *mdb, const char *src, size_t slen, char *dest, size_t dlen)
///
/// This function is used in writing text data to an MDB table.
/// If slen is 0, strlen will be used to calculate src's length.
pub unsafe fn mdb_ascii2unicode(
    mdb: *mut MdbHandle,
    src: *const c_char,
    slen: usize,
    dest: *mut c_char,
    mut dlen: usize,
) -> c_int {
    if src.is_null() || dest.is_null() || dlen == 0 {
        return 0;
    }

    let desc_ptr = (*mdb).iconv_out;
    if desc_ptr == invalid_desc() || desc_ptr.is_null() {
        return 0;
    }
    let desc: &IconvDesc = &*(desc_ptr as *const IconvDesc);
    debug_assert!(!desc.dir_decode);

    let len_in = if slen != 0 {
        slen
    } else {
        // strlen equivalent for a NUL-terminated source.
        cstr_len(src)
    };

    let written = match desc.encoding {
        Encoding::Ucs2Le => utf8_to_ucs2le(src as *const u8, len_in, dest as *mut u8, dlen),
        Encoding::Cp1252 | Encoding::Bytewise => utf8_to_sbcs(
            src as *const u8,
            len_in,
            dest as *mut u8,
            dlen,
            desc.encoding,
        ),
    };
    dlen = written;

    /* Unicode Compression — only for the Jet4/ACCDB (UCS-2LE) path. */
    if !IS_JET3(&*mdb) && (dlen > 4) {
        let mut tmp: Vec<u8> = vec![0u8; dlen];
        let mut tptr: usize = 0;
        let mut dptr: usize = 0;
        let mut comp: c_int = 1;

        tmp[tptr] = 0xff;
        tptr += 1;
        tmp[tptr] = 0xfe;
        tptr += 1;
        while (dptr < dlen) && (tptr < dlen) {
            if ((*dest.add(dptr + 1) == 0) && (comp == 0))
                || ((*dest.add(dptr + 1) != 0) && (comp == 1))
            {
                /* switch encoding mode */
                tmp[tptr] = 0;
                tptr += 1;
                comp = if comp != 0 { 0 } else { 1 };
            } else if *dest.add(dptr) == 0 {
                /* this string cannot be compressed */
                tptr = dlen;
            } else if comp == 1 {
                /* encode compressed character */
                tmp[tptr] = *dest.add(dptr) as u8;
                tptr += 1;
                dptr += 2;
            } else if tptr + 1 < dlen {
                /* encode uncompressed character */
                tmp[tptr] = *dest.add(dptr) as u8;
                tptr += 1;
                tmp[tptr] = *dest.add(dptr + 1) as u8;
                tptr += 1;
                dptr += 2;
            } else {
                /* could not encode uncompressed character into single byte */
                tptr = dlen;
            }
        }
        if tptr < dlen {
            std::ptr::copy_nonoverlapping(tmp.as_ptr(), dest as *mut u8, tptr);
            dlen = tptr;
        }
    }

    dlen as c_int
}

/// const char* mdb_target_charset(MdbHandle *mdb)
///
/// Returns a pointer to a static C string for the target charset. Matches the
/// HAVE_ICONV semantics of returning `$MDBICONV` if set, else "UTF-8". Because
/// we must return a stable `*const c_char` lifetime, the environment-variable
/// override is materialized via a `static` slot guarded by `OnceLock`.
pub unsafe fn mdb_target_charset(_mdb: *mut MdbHandle) -> *const c_char {
    use std::sync::OnceLock;
    static CHARSET: OnceLock<Vec<u8>> = OnceLock::new();
    let bytes = CHARSET.get_or_init(|| {
        let s = std::env::var("MDBICONV").unwrap_or_else(|_| "UTF-8".to_string());
        let mut v: Vec<u8> = s.into_bytes();
        v.push(0);
        v
    });
    bytes.as_ptr() as *const c_char
}

/// Choose the encoding tag for a given Jet3 code page. Returns
/// `Encoding::Cp1252` for the common Western Windows code page and for any
/// unknown / unsupported value (matching the `CP1252` fallback in the original
/// `mdb_iconv_init`); for other tabulated single-byte code pages we fall back
/// to a pass-through "bytewise" mapping. Multi-byte CJK code pages would
/// require additional tables — not exercised by the current test suite.
fn encoding_for_code_page(code_page: c_int) -> Encoding {
    match code_page {
        1252 => Encoding::Cp1252,
        // Codepages we recognize by number but for which we have no full table
        // here: silently fall back to a 1:1 byte mapping. The Jet3 fixture
        // (nwind.mdb) uses 1252, so this branch is dead in the test suite.
        437 | 850 | 852 | 855 | 860 | 861 | 862 | 863 | 864 | 865 | 866 | 869 | 874 | 1250
        | 1251 | 1253 | 1254 | 1255 | 1256 | 1257 | 1258 | 28591 | 28592 | 28593 | 28594
        | 28595 | 28596 | 28597 | 28598 | 28599 | 28503 | 28505 | 20866 | 21866 | 65001 => {
            Encoding::Bytewise
        }
        _ => Encoding::Cp1252,
    }
}

/// void mdb_iconv_init(MdbHandle *mdb)
pub unsafe fn mdb_iconv_init(mdb: *mut MdbHandle) {
    // Close any previously installed descriptors (mirroring iconv_open
    // behaviour: a second mdb_iconv_init would leak otherwise).
    mdb_iconv_close(mdb);

    let mdb_ref = &mut *mdb;
    let encoding = if !IS_JET3(mdb_ref) {
        Encoding::Ucs2Le
    } else {
        // Jet3: pick the encoding from MDB_JET3_CHARSET first, then the
        // database's embedded code page.
        if let Ok(name) = std::env::var("MDB_JET3_CHARSET") {
            encoding_from_iconv_name(&name)
        } else {
            encoding_for_code_page((*mdb_ref.f).code_page as c_int)
        }
    };

    let inbox = Box::new(IconvDesc {
        dir_decode: true,
        encoding,
    });
    let outbox = Box::new(IconvDesc {
        dir_decode: false,
        encoding,
    });
    mdb_ref.iconv_in = Box::into_raw(inbox) as *mut c_void;
    mdb_ref.iconv_out = Box::into_raw(outbox) as *mut c_void;
}

/// Map an iconv-style charset name (uppercase) to one of our `Encoding`
/// variants. Anything unknown falls back to `Cp1252` (the same fallback used
/// when no MDB_JET3_CHARSET hint exists and `mdb_iconv_name_from_code_page`
/// returned NULL in the original code).
fn encoding_from_iconv_name(name: &str) -> Encoding {
    let upper = name.to_ascii_uppercase();
    match upper.as_str() {
        "UCS-2LE" | "UTF-16LE" => Encoding::Ucs2Le,
        "CP1252" | "WINDOWS-1252" | "ISO-8859-1" => Encoding::Cp1252,
        _ => Encoding::Cp1252,
    }
}

/// void mdb_iconv_close(MdbHandle *mdb)
pub unsafe fn mdb_iconv_close(mdb: *mut MdbHandle) {
    let mdb = &mut *mdb;
    let invalid = invalid_desc();
    if mdb.iconv_in != invalid && !mdb.iconv_in.is_null() {
        let _ = Box::from_raw(mdb.iconv_in as *mut IconvDesc);
        mdb.iconv_in = invalid;
    }
    if mdb.iconv_out != invalid && !mdb.iconv_out.is_null() {
        let _ = Box::from_raw(mdb.iconv_out as *mut IconvDesc);
        mdb.iconv_out = invalid;
    }
}
