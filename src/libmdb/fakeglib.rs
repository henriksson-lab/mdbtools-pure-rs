//! `include/mdbfakeglib.h` + `src/libmdb/fakeglib.c`
//!
//! A shim for the subset of GLib still used by mdbtools. The original is a
//! thin, type-erased (`void*`-based) reimplementation of GLib helpers; this
//! Rust translation keeps only the small compatibility surface that callers
//! still need: NUL-terminated byte borrowing, an ASCII case-insensitive
//! compare, and the scalar typedefs.
//!
//! Everything allocator- and container-shaped is gone: the crate no longer
//! performs any manual heap allocation through this module. Owned data lives
//! in Rust collections (`Vec`, `Box`, `String`, `CString`, `HashMap`) at the
//! owning structs, all managed by the global Rust allocator.

use std::os::raw::c_char;

/// Borrow a NUL-terminated C string's bytes (excluding the terminator),
/// the idiomatic replacement for `CStr::from_ptr(p).to_bytes()` — a plain
/// byte walk with no `CStr` round-trip and no UTF-8 assumption. A null pointer
/// yields an empty slice.
///
/// # Safety
/// Each non-null pointer must address a readable NUL-terminated string.
/// The storage must remain valid and immutable for the returned lifetime.
#[inline]
pub unsafe fn c_str_bytes<'a>(p: *const c_char) -> &'a [u8] {
    if p.is_null() {
        return &[];
    }
    let mut len = 0usize;
    while *p.add(len) != 0 {
        len += 1;
    }
    std::slice::from_raw_parts(p as *const u8, len)
}

/// Like [`c_str_bytes`] but includes the trailing NUL terminator (replacement
/// for `CStr::from_ptr(p).to_bytes_with_nul()`). A null pointer yields `&[0]`.
///
/// # Safety
/// Each non-null pointer must address a readable NUL-terminated string.
/// The storage must remain valid and immutable for the returned lifetime.
#[inline]
pub unsafe fn c_str_bytes_with_nul<'a>(p: *const c_char) -> &'a [u8] {
    if p.is_null() {
        return &[0];
    }
    let mut len = 0usize;
    while *p.add(len) != 0 {
        len += 1;
    }
    std::slice::from_raw_parts(p as *const u8, len + 1)
}

///
/// # Safety
/// Each non-null pointer must address a readable NUL-terminated string.
/// The storage must remain valid and immutable for the returned lifetime.
#[inline]
pub unsafe fn g_ascii_strcasecmp(a: *const c_char, b: *const c_char) -> i32 {
    // ASCII-only case-insensitive compare. Treats every byte until either
    // string's NUL terminator as ASCII; non-ASCII bytes compare bytewise.
    let abytes = c_str_bytes(a);
    let bbytes = c_str_bytes(b);
    ascii_strcasecmp_bytes(abytes, bbytes)
}

/// ASCII-range case-insensitive byte-slice comparison returning a
/// `strcmp`-shaped `c_int` (sign carries ordering). Both inputs are treated
/// as NUL-terminated at the slice end; the final implicit NUL is compared
/// equal on both sides so a prefix-vs-longer-string comparison returns
/// `0 - (next-byte)` like C's `strcasecmp` would.
#[inline]
fn ascii_strcasecmp_bytes(a: &[u8], b: &[u8]) -> i32 {
    let n = a.len().max(b.len());
    for i in 0..n {
        let ca = a.get(i).copied().unwrap_or(0);
        let cb = b.get(i).copied().unwrap_or(0);
        let la = ca.to_ascii_lowercase();
        let lb = cb.to_ascii_lowercase();
        if la != lb {
            return la as i32 - lb as i32;
        }
    }
    0
}
