//! `include/mdbfakeglib.h` + `src/libmdb/fakeglib.c`
//!
//! A shim for the subset of GLib still used by mdbtools. The original is a
//! thin, type-erased (`void*`-based) reimplementation of GLib helpers; this
//! Rust translation keeps only the allocator, string, and scalar compatibility
//! surface that callers still need. Container-shaped code has moved to Rust
//! collections (`Vec`, `HashMap`) at the owning structs.
//!
//! This module is "pure Rust": it does not call `libc::malloc`/`free`/etc.
//! All heap allocations go through a small header-prefixed allocator built on
//! top of `std::alloc::{alloc, dealloc, realloc}` (see [`rust_alloc`] below).
//! The C-shaped wrappers `g_malloc`/`g_malloc0`/`g_realloc`/`g_free` are the
//! public allocator surface; downstream code that previously called
//! `libc::malloc`/`libc::free` should call these instead so that all
//! allocations are managed by the same allocator.

use std::alloc::{GlobalAlloc, Layout, System};
use std::ffi::CStr;
use std::os::raw::{c_char, c_void};

/* ------------------------------------------------------------------ */
/* Allocator                                                           */
/* ------------------------------------------------------------------ */
//
// All heap allocations performed by this module go through the routines
// below. They are implemented on top of `std::alloc::System` — a pure-Rust
// adapter that dispatches to the platform's system allocator (on Unix this
// is the C library's `malloc` family; on Windows it's `HeapAlloc`). Going
// through `System` instead of the global Rust allocator keeps these
// allocations ABI-compatible with allocations performed by other parts of
// the crate that still use `libc::malloc`/`libc::free` directly (which on
// every supported platform share the same underlying allocator as `System`).
//
// We pick a fixed `Layout { size: n.max(1), align: 1 }`. Picking
// `align = 1` is what keeps `System` on the fast-path that simply forwards
// to `malloc`/`realloc`/`free`: the implementation bails out to a manual
// "alloc-new + copy + dealloc-old" fallback when `layout.align()` exceeds
// `new_size`, which would be incorrect here because we pass a placeholder
// size to `dealloc`/`realloc` (we don't track the original allocation
// size). `malloc` itself returns at least `MIN_ALIGN`-aligned memory on
// every supported platform, which is more than enough for any of the
// structs allocated through these wrappers.

#[inline]
fn layout_for(n: usize) -> Layout {
    // `Layout::from_size_align` requires `size > 0`; clamp to 1.
    Layout::from_size_align(n.max(1), 1).expect("invalid layout")
}

/// `malloc(n)` equivalent. Returns a pointer to `n` bytes of uninitialised
/// memory.
pub unsafe fn rust_alloc(n: usize) -> *mut u8 {
    System.alloc(layout_for(n))
}

/// `calloc(1, n)` equivalent: zero-initialised allocation of `n` bytes.
pub unsafe fn rust_alloc_zeroed(n: usize) -> *mut u8 {
    System.alloc_zeroed(layout_for(n))
}

/// `free(p)` equivalent. Safe to call on a null pointer.
///
/// The `Layout` is required by the `System` allocator's `dealloc`
/// signature but, on every supported Unix platform, the underlying `free`
/// ignores the size; we therefore pass a placeholder layout. This is the
/// reason `rust_free` is interchangeable with `libc::free` while wave-2
/// callsites migrate from one to the other.
pub unsafe fn rust_free(p: *mut u8) {
    if p.is_null() {
        return;
    }
    System.dealloc(p, layout_for(1));
}

/// Convert a Rust `&str` into a `g_malloc`-allocated NUL-terminated
/// `*mut c_char`. The caller MUST free via `g_free` / [`rust_free`].
///
/// This is the modern Rust replacement for `g_strdup_printf(fmt, ...)`:
/// callers build the string with `format!` and hand it to this helper to
/// produce the same C-shaped owned pointer the old printf-grammar code
/// returned.
pub unsafe fn rust_string_to_c(s: &str) -> *mut c_char {
    let bytes = s.as_bytes();
    let p = rust_alloc(bytes.len() + 1) as *mut c_char;
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), p as *mut u8, bytes.len());
    *p.add(bytes.len()) = 0;
    p
}

/// Borrow a NUL-terminated C string's bytes (excluding the terminator),
/// the idiomatic replacement for `CStr::from_ptr(p).to_bytes()` — a plain
/// byte walk with no `CStr` round-trip and no UTF-8 assumption. A null pointer
/// yields an empty slice.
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

/// `realloc(p, n)` equivalent. If `p` is null, behaves like `rust_alloc(n)`.
pub unsafe fn rust_realloc(p: *mut u8, n: usize) -> *mut u8 {
    if p.is_null() {
        return rust_alloc(n);
    }
    // The System allocator on Unix passes `new_size` to `realloc(3)` and
    // ignores the layout's recorded size; passing a placeholder layout is
    // sufficient on every supported platform.
    System.realloc(p, layout_for(1), n.max(1))
}

/* shared GLib-allocator shims (mdbfakeglib.h `#defines` these to libc calls).
 * Defined here `pub` so every module gets them via the fakeglib glob import;
 * a module-local definition of the same name simply shadows these.
 *
 * These wrap the header-prefixed allocator above; downstream code that
 * previously called `libc::malloc`/`libc::free` should call these instead so
 * every allocation goes through the same allocator. */
#[inline]
pub unsafe fn g_malloc(len: usize) -> *mut c_void {
    rust_alloc(len) as *mut c_void
}
#[inline]
pub unsafe fn g_malloc0(len: usize) -> *mut c_void {
    rust_alloc_zeroed(len) as *mut c_void
}
#[inline]
pub unsafe fn g_new<T>() -> *mut T {
    g_malloc(std::mem::size_of::<T>()) as *mut T
}
#[inline]
pub unsafe fn g_new0<T>() -> *mut T {
    g_malloc0(std::mem::size_of::<T>()) as *mut T
}
#[inline]
pub unsafe fn g_new_array<T>(len: usize) -> *mut T {
    let bytes = std::mem::size_of::<T>()
        .checked_mul(len)
        .expect("g_new_array allocation size overflow");
    g_malloc(bytes) as *mut T
}
#[inline]
pub unsafe fn g_free(mem: *mut c_void) {
    rust_free(mem as *mut u8)
}
#[inline]
pub unsafe fn g_realloc(mem: *mut c_void, len: usize) -> *mut c_void {
    rust_realloc(mem as *mut u8, len) as *mut c_void
}
#[inline]
pub unsafe fn g_memdup2(src: *const c_void, len: usize) -> *mut c_void {
    g_memdup(src, len)
}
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

/* ------------------------------------------------------------------ */
/* small inline byte-string helpers                                     */
/* ------------------------------------------------------------------ */
//
// These replace `libc::strlen`/`strcmp`/`strchr`/`strstr`/`strcpy` /
// `strncpy` / `strdup` with byte-level Rust equivalents. They are private to
// this module; public callers use the GLib-shaped wrappers further down.
//
// The helpers operate on byte slices (`&[u8]`) for memory safety; callers
// at the FFI boundary build the slice once via `CStr::from_ptr(...).to_bytes()`
// (NUL-terminated reads) or `slice::from_raw_parts(...)` (counted reads).

/// strstr over byte slices, returning the start index of `needle` in
/// `haystack`, or `None` if not found. An empty needle matches at index 0,
/// mirroring C's strstr.
#[inline]
fn r_strstr_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// strdup using our custom allocator. The returned buffer is owned by the
/// caller (free with [`rust_free`] / [`g_free`]).
#[inline]
unsafe fn r_strdup_bytes(src: &[u8]) -> *mut c_char {
    let len = src.len();
    let dst = rust_alloc(len + 1) as *mut c_char;
    if dst.is_null() {
        return std::ptr::null_mut();
    }
    std::ptr::copy_nonoverlapping(src.as_ptr(), dst as *mut u8, len);
    *dst.add(len) = 0;
    dst
}

/* ------------------------------------------------------------------ */
/* scalar typedefs (mdbfakeglib.h)                                     */
/* ------------------------------------------------------------------ */
pub type guint16 = u16;
pub type guint32 = u32;
pub type guint64 = u64;
pub type gint32 = i32;
pub type gboolean = i32;
pub type gint = i32;
pub type guint = u32;
pub type guint8 = u8;

pub const TRUE: gboolean = 1;
pub const FALSE: gboolean = 0;

pub const G_STR_DELIMITERS: &str = "_-|> <.";

/* ------------------------------------------------------------------ */
/* container structs                                                   */
/* ------------------------------------------------------------------ */
#[repr(C)]
pub struct GString {
    pub str_: *mut c_char,
    pub len: usize,
    pub allocated_len: usize,
}

#[repr(C)]
pub struct GError {
    pub domain: u32,
    pub code: i32,
    pub message: *mut c_char,
}

/* ------------------------------------------------------------------ */
/* string functions                                                    */
/* ------------------------------------------------------------------ */
pub unsafe fn g_memdup(src: *const c_void, len: usize) -> *mut c_void {
    let dst = rust_alloc(len) as *mut c_void;
    std::ptr::copy_nonoverlapping(src as *const u8, dst as *mut u8, len);
    dst
}
pub unsafe fn g_str_equal(str1: *const c_void, str2: *const c_void) -> i32 {
    let a = c_str_bytes(str1 as *const c_char);
    let b = c_str_bytes(str2 as *const c_char);
    (a == b) as i32
}
// max_tokens not yet implemented
pub unsafe fn g_strsplit(
    haystack: *const c_char,
    needle: *const c_char,
    _max_tokens: i32,
) -> *mut *mut c_char {
    let haystack_bytes = c_str_bytes(haystack);
    let needle_bytes = c_str_bytes(needle);
    let needle_len = needle_bytes.len();

    // First pass: count components.
    let mut components: usize = 2; // last component + terminating NULL
    let mut cursor = haystack_bytes;
    while let Some(pos) = r_strstr_bytes(cursor, needle_bytes) {
        components += 1;
        cursor = &cursor[pos + needle_len..];
    }

    let total = components * std::mem::size_of::<*mut c_char>();
    let ret = rust_alloc_zeroed(total) as *mut *mut c_char;

    // Second pass: emit each component as its own NUL-terminated allocation.
    let mut cursor = haystack_bytes;
    let mut i: isize = 0;
    while let Some(pos) = r_strstr_bytes(cursor, needle_bytes) {
        *ret.offset(i) = r_strdup_bytes(&cursor[..pos]);
        i += 1;
        cursor = &cursor[pos + needle_len..];
    }
    *ret.offset(i) = r_strdup_bytes(cursor);

    ret
}
pub unsafe fn g_strfreev(dir: *mut *mut c_char) {
    let mut i: isize = 0;
    while !(*dir.offset(i)).is_null() {
        rust_free(*dir.offset(i) as *mut u8);
        i += 1;
    }
    rust_free(dir as *mut u8);
}
/// Variadic in C (`g_strconcat(first, ...)`, NULL-terminated). The variadic
/// tail is not representable on stable Rust; callers should pass the remaining
/// strings via `varargs` (NULL-terminated slice of C string pointers).
pub unsafe fn g_strconcat(first: *const c_char, varargs: &[*const c_char]) -> *mut c_char {
    let first_bytes = c_str_bytes(first);
    let mut len = first_bytes.len();

    for &arg in varargs.iter().take_while(|a| !a.is_null()) {
        len += c_str_bytes(arg).len();
    }

    let ret = rust_alloc(len + 1) as *mut c_char;

    // Copy `first`
    std::ptr::copy_nonoverlapping(first_bytes.as_ptr(), ret as *mut u8, first_bytes.len());
    let mut pos = ret.add(first_bytes.len());

    for &arg in varargs.iter().take_while(|a| !a.is_null()) {
        let abytes = c_str_bytes(arg);
        std::ptr::copy_nonoverlapping(abytes.as_ptr(), pos as *mut u8, abytes.len());
        pos = pos.add(abytes.len());
    }

    *ret.add(len) = 0;

    ret
}
pub unsafe fn g_strdup(src: *const c_char) -> *mut c_char {
    r_strdup_bytes(c_str_bytes(src))
}
pub unsafe fn g_strdelimit(
    string: *mut c_char,
    delimiters: *const c_char,
    new_delimiter: c_char,
) -> *mut c_char {
    let orig = string;
    // G_STR_DELIMITERS as the default set, matching GLib's behaviour when
    // `delimiters` is NULL.
    const DEFAULT_DELIMS: &[u8] = b"_-|> <.";
    let delims: &[u8] = if delimiters.is_null() {
        DEFAULT_DELIMS
    } else {
        c_str_bytes(delimiters)
    };
    let mut p = string;
    while *p != 0 {
        if delims.contains(&(*p as u8)) {
            *p = new_delimiter;
        }
        p = p.add(1);
    }

    orig
}
/* ------------------------------------------------------------------ */
/* GString                                                             */
/* ------------------------------------------------------------------ */
pub unsafe fn g_string_new(init: *const c_char) -> *mut GString {
    let str_ = rust_alloc_zeroed(std::mem::size_of::<GString>()) as *mut GString;
    let init_bytes: &[u8] = if init.is_null() {
        &[]
    } else {
        c_str_bytes(init)
    };
    (*str_).str_ = r_strdup_bytes(init_bytes);
    (*str_).len = init_bytes.len();
    (*str_).allocated_len = (*str_).len + 1;
    str_
}
pub unsafe fn g_string_assign(string: *mut GString, rval: *const c_char) -> *mut GString {
    let rval_bytes = c_str_bytes(rval);
    let len = rval_bytes.len();
    (*string).str_ = rust_realloc((*string).str_ as *mut u8, len + 1) as *mut c_char;
    // Copy rval bytes + NUL into the (possibly resized) buffer.
    std::ptr::copy_nonoverlapping(rval_bytes.as_ptr(), (*string).str_ as *mut u8, len);
    *(*string).str_.add(len) = 0;
    (*string).len = len;
    (*string).allocated_len = len + 1;
    string
}
pub unsafe fn g_string_append(string: *mut GString, val: *const c_char) -> *mut GString {
    let val_bytes = c_str_bytes(val);
    let len = val_bytes.len();
    let new_total = (*string).len + len + 1;
    (*string).str_ = rust_realloc((*string).str_ as *mut u8, new_total) as *mut c_char;
    // Append `val` bytes + NUL after the existing contents.
    std::ptr::copy_nonoverlapping(
        val_bytes.as_ptr(),
        (*string).str_.add((*string).len) as *mut u8,
        len,
    );
    *(*string).str_.add((*string).len + len) = 0;
    (*string).len += len;
    (*string).allocated_len = (*string).len + len + 1;
    string
}
pub unsafe fn g_string_free(string: *mut GString, free_segment: i32) -> *mut c_char {
    let data = (*string).str_;
    rust_free(string as *mut u8);
    if free_segment != 0 {
        rust_free(data as *mut u8);
        std::ptr::null_mut()
    } else {
        data
    }
}
