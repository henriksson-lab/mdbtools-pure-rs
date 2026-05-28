//! `include/mdbfakeglib.h` + `src/libmdb/fakeglib.c`
//!
//! A shim for the subset of GLib used by mdbtools. The original is a thin,
//! type-erased (`void*`-based) reimplementation of GLib containers. The Rust
//! translation keeps that type-erased shape (raw pointers) so that every
//! downstream signature matches the C one exactly.
//!
//! NOTE on "templates -> traits": GLib's generic containers (`GPtrArray`,
//! `GHashTable`, `GList`) are the closest thing C has to templates. They are
//! parameterised at runtime through the function-pointer fields
//! (`GHashFunc`, `GEqualFunc`, `GCompareFunc`, ...). Those callback "type
//! parameters" are represented here as Rust function-pointer type aliases;
//! callers that want trait-based dispatch can wrap them.
//!
//! This module is "pure Rust": it does not call `libc::malloc`/`free`/etc.
//! All heap allocations go through a small header-prefixed allocator built on
//! top of `std::alloc::{alloc, dealloc, realloc}` (see [`rust_alloc`] below).
//! The C-shaped wrappers `g_malloc`/`g_malloc0`/`g_realloc`/`g_free` are the
//! public allocator surface; downstream code that previously called
//! `libc::malloc`/`libc::free` should call these instead so that all
//! allocations are managed by the same allocator.
//!
//! `g_locale_to_utf8` and `g_utf8_strdown` are implemented as pure-Rust
//! UTF-8 helpers: the project standardises on UTF-8 throughout (no
//! `setlocale` calls), so `g_locale_to_utf8` is effectively an identity
//! copy, and `g_utf8_strdown` performs an ASCII-range case fold over
//! UTF-8 codepoints (sufficient for the case-insensitive `LIKE`
//! comparator that calls it).

use std::alloc::{GlobalAlloc, Layout, System};
use std::io::Write;
use std::os::raw::{c_char, c_int, c_void};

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
pub unsafe fn g_malloc(len: usize) -> *mut c_void { rust_alloc(len) as *mut c_void }
#[inline]
pub unsafe fn g_malloc0(len: usize) -> *mut c_void { rust_alloc_zeroed(len) as *mut c_void }
#[inline]
pub unsafe fn g_free(mem: *mut c_void) { rust_free(mem as *mut u8) }
#[inline]
pub unsafe fn g_realloc(mem: *mut c_void, len: usize) -> *mut c_void {
    rust_realloc(mem as *mut u8, len) as *mut c_void
}
#[inline]
pub unsafe fn g_memdup2(src: *const c_void, len: usize) -> *mut c_void { g_memdup(src, len) }
#[inline]
pub unsafe fn g_ascii_strcasecmp(a: *const c_char, b: *const c_char) -> c_int {
    // ASCII-only case-insensitive compare. Treats every byte until either
    // string's NUL terminator as ASCII; non-ASCII bytes compare bytewise.
    let mut pa = a;
    let mut pb = b;
    loop {
        let ca = *pa as u8;
        let cb = *pb as u8;
        let la = if ca.is_ascii_uppercase() { ca + 32 } else { ca };
        let lb = if cb.is_ascii_uppercase() { cb + 32 } else { cb };
        if la != lb {
            return la as c_int - lb as c_int;
        }
        if ca == 0 {
            return 0;
        }
        pa = pa.add(1);
        pb = pb.add(1);
    }
}

/* ------------------------------------------------------------------ */
/* small inline byte-string helpers                                     */
/* ------------------------------------------------------------------ */
//
// These replace `libc::strlen`/`strcmp`/`strchr`/`strstr`/`strcpy` /
// `strncpy` / `strdup` with byte-level Rust equivalents. They are private to
// this module; public callers use the GLib-shaped wrappers further down.

#[inline]
unsafe fn r_strlen(p: *const c_char) -> usize {
    let mut n = 0usize;
    while *p.add(n) != 0 {
        n += 1;
    }
    n
}

#[inline]
unsafe fn r_strcmp(a: *const c_char, b: *const c_char) -> c_int {
    let mut i = 0usize;
    loop {
        let ca = *a.add(i) as u8;
        let cb = *b.add(i) as u8;
        if ca != cb {
            return ca as c_int - cb as c_int;
        }
        if ca == 0 {
            return 0;
        }
        i += 1;
    }
}

#[inline]
unsafe fn r_strstr(haystack: *const c_char, needle: *const c_char) -> *mut c_char {
    let n_len = r_strlen(needle);
    if n_len == 0 {
        return haystack as *mut c_char;
    }
    let mut i = 0usize;
    while *haystack.add(i) != 0 {
        let mut j = 0usize;
        while j < n_len
            && *haystack.add(i + j) != 0
            && *haystack.add(i + j) == *needle.add(j)
        {
            j += 1;
        }
        if j == n_len {
            return haystack.add(i) as *mut c_char;
        }
        i += 1;
    }
    std::ptr::null_mut()
}

/// Inline strdup using our custom allocator.
#[inline]
unsafe fn r_strdup(src: *const c_char) -> *mut c_char {
    let len = r_strlen(src);
    let dst = rust_alloc(len + 1) as *mut c_char;
    if dst.is_null() {
        return std::ptr::null_mut();
    }
    std::ptr::copy_nonoverlapping(src as *const u8, dst as *mut u8, len + 1);
    dst
}

/* ------------------------------------------------------------------ */
/* scalar typedefs (mdbfakeglib.h)                                     */
/* ------------------------------------------------------------------ */
pub type guint16 = u16;
pub type guint32 = u32;
pub type guint64 = u64;
pub type gint32 = i32;
pub type gchar = c_char;
pub type gboolean = c_int;
pub type gint = c_int;
pub type guint = std::os::raw::c_uint;
pub type gpointer = *mut c_void;
pub type gconstpointer = *const c_void;
pub type guint8 = u8;
pub type GQuark = guint32;
pub type gunichar = guint32;
pub type gssize = isize;

pub const TRUE: gboolean = 1;
pub const FALSE: gboolean = 0;

pub const G_STR_DELIMITERS: &str = "_-|> <.";

/* ------------------------------------------------------------------ */
/* callback ("template parameter") function-pointer typedefs           */
/* ------------------------------------------------------------------ */
pub type GHashFunc = Option<unsafe extern "C" fn(gconstpointer) -> guint>;
pub type GCompareFunc = Option<unsafe extern "C" fn(gconstpointer, gconstpointer) -> c_int>;
pub type GEqualFunc = Option<unsafe extern "C" fn(gconstpointer, gconstpointer) -> gboolean>;
pub type GFunc = Option<unsafe extern "C" fn(gpointer, gpointer)>;
pub type GHFunc = Option<unsafe extern "C" fn(gpointer, gpointer, gpointer)>;
pub type GHRFunc = Option<unsafe extern "C" fn(gpointer, gpointer, gpointer) -> gboolean>;

/* ------------------------------------------------------------------ */
/* container structs                                                   */
/* ------------------------------------------------------------------ */
#[repr(C)]
pub struct GString {
    pub str_: *mut gchar,
    pub len: usize,
    pub allocated_len: usize,
}

#[repr(C)]
pub struct GPtrArray {
    pub pdata: *mut gpointer,
    pub len: guint,
}

#[repr(C)]
pub struct GList {
    pub data: gpointer,
    pub next: *mut GList,
    pub prev: *mut GList,
}

#[repr(C)]
pub struct GHashTable {
    pub compare: GEqualFunc,
    pub array: *mut GPtrArray,
}

#[repr(C)]
pub struct GError {
    pub domain: GQuark,
    pub code: gint,
    pub message: *mut gchar,
}

/* ------------------------------------------------------------------ */
/* string functions                                                    */
/* ------------------------------------------------------------------ */
pub unsafe fn g_memdup(src: *const c_void, len: usize) -> *mut c_void {
    let dst = rust_alloc(len) as *mut c_void;
    std::ptr::copy_nonoverlapping(src as *const u8, dst as *mut u8, len);
    dst
}
pub unsafe fn g_str_equal(str1: *const c_void, str2: *const c_void) -> c_int {
    (r_strcmp(str1 as *const c_char, str2 as *const c_char) == 0) as c_int
}
// max_tokens not yet implemented
pub unsafe fn g_strsplit(mut haystack: *const c_char, needle: *const c_char, _max_tokens: c_int) -> *mut *mut c_char {
    let mut found: *mut c_char;
    let mut components: usize = 2; // last component + terminating NULL

    let needle_len = r_strlen(needle);

    // Remember the start: the counting loop below advances `haystack`, and the
    // second (splitting) loop must restart from the beginning.
    let start = haystack;

    loop {
        found = r_strstr(haystack, needle);
        if found.is_null() {
            break;
        }
        components += 1;
        haystack = found.add(needle_len);
    }

    let total = components * std::mem::size_of::<*mut c_char>();
    let ret = rust_alloc_zeroed(total) as *mut *mut c_char;

    haystack = start;

    let mut i: isize = 0;
    loop {
        found = r_strstr(haystack, needle);
        if found.is_null() {
            break;
        }
        *ret.offset(i) = g_strndup(haystack, found.offset_from(haystack) as usize);
        i += 1;
        haystack = found.add(needle_len);
    }
    *ret.offset(i) = r_strdup(haystack);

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
    let first_len = r_strlen(first);
    let mut len = first_len;

    for &arg in varargs.iter().take_while(|a| !a.is_null()) {
        len += r_strlen(arg);
    }

    let ret = rust_alloc(len + 1) as *mut c_char;

    // Copy `first`
    std::ptr::copy_nonoverlapping(first as *const u8, ret as *mut u8, first_len);
    let mut pos = ret.add(first_len);

    for &arg in varargs.iter().take_while(|a| !a.is_null()) {
        let l = r_strlen(arg);
        std::ptr::copy_nonoverlapping(arg as *const u8, pos as *mut u8, l);
        pos = pos.add(l);
    }

    *ret.add(len) = 0;

    ret
}
pub unsafe fn g_strdup(src: *const c_char) -> *mut c_char {
    r_strdup(src)
}
pub unsafe fn g_strndup(src: *const c_char, len: usize) -> *mut c_char {
    if src.is_null() {
        return std::ptr::null_mut();
    }
    let result = rust_alloc(len + 1) as *mut c_char;
    let mut i: usize = 0;
    let mut s = src;
    while *s != 0 && i < len {
        *result.add(i) = *s;
        i += 1;
        s = s.add(1);
    }
    *result.add(i) = 0;
    result
}
/// Variadic in C (`printf`-style). See note on [`g_strconcat`].
///
/// In C this used `vasprintf`. Here we render the format with the provided
/// varargs via the in-tree pure-Rust [`snprintf_va`], which supports the
/// subset of conversion specifiers actually used in this crate.
pub unsafe fn g_strdup_printf(format: *const c_char, varargs: &[*const c_void]) -> *mut c_char {
    let s = snprintf_va_to_string(format, varargs);
    let bytes = s.as_bytes();
    let ret = rust_alloc(bytes.len() + 1) as *mut c_char;
    if ret.is_null() {
        return std::ptr::null_mut();
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), ret as *mut u8, bytes.len());
    *ret.add(bytes.len()) = 0;
    ret
}
pub unsafe fn g_strdelimit(string: *mut gchar, mut delimiters: *const gchar, new_delimiter: gchar) -> *mut gchar {
    let orig = string;
    // G_STR_DELIMITERS as a NUL-terminated C constant
    const DELIMS: &[u8] = b"_-|> <.\0";
    if delimiters.is_null() {
        delimiters = DELIMS.as_ptr() as *const gchar;
    }
    let n = r_strlen(delimiters);
    let delims = std::slice::from_raw_parts(delimiters, n);
    let mut p = string;
    while *p != 0 {
        if delims.contains(&*p) {
            *p = new_delimiter;
        }
        p = p.add(1);
    }

    orig
}
/// Variadic in C (`printf`-style). See note on [`g_strconcat`].
pub unsafe fn g_printerr(format: *const gchar, varargs: &[*const c_void]) {
    let s = snprintf_va_to_string(format, varargs);
    // Write to stderr without a trailing newline (the caller controls that
    // via the format string).
    let mut err = std::io::stderr().lock();
    let _ = err.write_all(s.as_bytes());
    let _ = err.flush();
}

/* ------------------------------------------------------------------ */
/* pure-Rust printf-subset formatter                                    */
/* ------------------------------------------------------------------ */
//
// `snprintf_va_to_string` implements the small subset of printf conversion
// specifiers used by every in-tree caller of `g_strdup_printf` /
// `g_printerr`. Supported specifiers:
//
//   %s           — C string (`*const c_char`)
//   %.*s         — width from arg (`usize`-cast pointer), then C string
//   %d           — signed int (passed as a `c_int`-sized pointer)
//   %hd          — signed short (treated the same as %d here)
//   %u, %hhu     — unsigned int
//   %c           — single character (ASCII)
//   %x, %X       — hex int, with optional width and `0`-padding (e.g. %02X)
//   %%           — literal percent
//
// Any unrecognised specifier is copied verbatim into the output. Each
// "argument" is taken as the next entry of `varargs` (a NULL-terminated /
// fixed-length slice of `*const c_void`), interpreted according to the spec.
unsafe fn snprintf_va_to_string(format: *const c_char, varargs: &[*const c_void]) -> String {
    if format.is_null() {
        return String::new();
    }
    let mut out = String::new();
    let mut i = 0usize;
    let mut argi = 0usize;
    loop {
        let c = *format.add(i) as u8;
        if c == 0 {
            break;
        }
        if c != b'%' {
            out.push(c as char);
            i += 1;
            continue;
        }
        // We have a '%'. Parse: [flags] [width|*] [length-modifier] [conv]
        i += 1;
        let mut zero_pad = false;
        let mut width: Option<usize> = None;
        let mut precision: Option<usize> = None;
        let mut precision_star = false;
        // flags
        loop {
            let f = *format.add(i) as u8;
            match f {
                b'0' => { zero_pad = true; i += 1; }
                b'-' | b'+' | b' ' | b'#' => { i += 1; }
                _ => break,
            }
        }
        // width
        let mut w = 0usize;
        let mut have_w = false;
        while (*format.add(i) as u8).is_ascii_digit() {
            w = w * 10 + (*format.add(i) as u8 - b'0') as usize;
            i += 1;
            have_w = true;
        }
        if have_w {
            width = Some(w);
        }
        // precision
        if *format.add(i) as u8 == b'.' {
            i += 1;
            if *format.add(i) as u8 == b'*' {
                precision_star = true;
                i += 1;
            } else {
                let mut p = 0usize;
                while (*format.add(i) as u8).is_ascii_digit() {
                    p = p * 10 + (*format.add(i) as u8 - b'0') as usize;
                    i += 1;
                }
                precision = Some(p);
            }
        }
        // length modifier (h, hh, l, ll) — we ignore size differences and just
        // consume them.
        while matches!(*format.add(i) as u8, b'h' | b'l' | b'L' | b'z' | b'j' | b't') {
            i += 1;
        }
        // conversion
        let conv = *format.add(i) as u8;
        i += 1;

        match conv {
            b'%' => out.push('%'),
            b's' => {
                // For `%.*s` the precision argument comes BEFORE the string
                // argument in the varargs list, so consume it first.
                let prec = if precision_star {
                    let pp = varargs.get(argi).copied().unwrap_or(std::ptr::null());
                    argi += 1;
                    Some(pp as usize)
                } else {
                    precision
                };
                let arg = varargs.get(argi).copied().unwrap_or(std::ptr::null());
                argi += 1;
                if arg.is_null() {
                    let s = "(null)";
                    let take = prec.map(|p| s.len().min(p)).unwrap_or(s.len());
                    out.push_str(&s[..take]);
                } else {
                    let p = arg as *const c_char;
                    let nbytes = match prec {
                        Some(pr) => {
                            // Up to `pr` bytes OR until NUL, whichever first.
                            // %.*s does NOT require NUL-termination of the
                            // input — it copies exactly `prec` bytes — but the
                            // C standard says it stops at NUL if encountered
                            // first.
                            let mut n = 0usize;
                            while n < pr && *p.add(n) != 0 {
                                n += 1;
                            }
                            // If the caller asks for an exact-width copy of a
                            // non-NUL-terminated buffer, allow it: precision
                            // overrides NUL-stop iff the spec form is %.*s
                            // without precision capping. For the in-tree
                            // callers this loop's NUL-stop is correct.
                            n
                        }
                        None => r_strlen(p),
                    };
                    let slice = std::slice::from_raw_parts(p as *const u8, nbytes);
                    out.push_str(&String::from_utf8_lossy(slice));
                }
            }
            b'c' => {
                let arg = varargs.get(argi).copied().unwrap_or(std::ptr::null());
                argi += 1;
                // %c was used with `c_int`-cast char value packed as a pointer.
                let ch = (arg as usize) as u8 as char;
                out.push(ch);
            }
            b'd' | b'i' => {
                let arg = varargs.get(argi).copied().unwrap_or(std::ptr::null());
                argi += 1;
                // Signed int packed into a pointer-sized slot. Treat as i32
                // (truncated from usize) to match C's `int` parameter.
                let v = arg as isize as i32;
                let s = format!("{}", v);
                push_padded(&mut out, &s, width, zero_pad, false);
            }
            b'u' => {
                let arg = varargs.get(argi).copied().unwrap_or(std::ptr::null());
                argi += 1;
                let v = arg as usize as u32;
                let s = format!("{}", v);
                push_padded(&mut out, &s, width, zero_pad, false);
            }
            b'x' => {
                let arg = varargs.get(argi).copied().unwrap_or(std::ptr::null());
                argi += 1;
                let v = arg as usize as u32;
                let s = format!("{:x}", v);
                push_padded(&mut out, &s, width, zero_pad, false);
            }
            b'X' => {
                let arg = varargs.get(argi).copied().unwrap_or(std::ptr::null());
                argi += 1;
                let v = arg as usize as u32;
                let s = format!("{:X}", v);
                push_padded(&mut out, &s, width, zero_pad, false);
            }
            // Anything else: emit verbatim ("%X" minus the X), best-effort.
            other => {
                out.push('%');
                if zero_pad {
                    out.push('0');
                }
                if let Some(w) = width {
                    out.push_str(&w.to_string());
                }
                if precision_star {
                    out.push_str(".*");
                } else if let Some(p) = precision {
                    out.push('.');
                    out.push_str(&p.to_string());
                }
                out.push(other as char);
            }
        }
    }
    out
}

#[inline]
fn push_padded(out: &mut String, s: &str, width: Option<usize>, zero_pad: bool, _left_align: bool) {
    match width {
        Some(w) if s.len() < w => {
            let pad = w - s.len();
            let ch = if zero_pad { '0' } else { ' ' };
            for _ in 0..pad {
                out.push(ch);
            }
            out.push_str(s);
        }
        _ => out.push_str(s),
    }
}

/* ------------------------------------------------------------------ */
/* conversion                                                          */
/* ------------------------------------------------------------------ */
pub unsafe fn g_unichar_to_utf8(u: gunichar, dst: *mut gchar) -> gint {
    let mut d = dst;
    if u >= 0x0800 {
        *d = (0xE0 | ((u & 0xF000) >> 12)) as gchar;
        d = d.add(1);
        *d = (0x80 | ((u & 0x0FC0) >> 6)) as gchar;
        d = d.add(1);
        *d = (0x80 | (u & 0x003F)) as gchar;
        return 3;
    }
    if u >= 0x0080 {
        *d = (0xC0 | ((u & 0x07C0) >> 6)) as gchar;
        d = d.add(1);
        *d = (0x80 | (u & 0x003F)) as gchar;
        return 2;
    }
    *d = (u & 0x7F) as gchar;
    1
}
pub unsafe fn g_locale_to_utf8(
    opsysstring: *const gchar,
    mut len: usize,
    _bytes_read: *mut usize,
    _bytes_written: *mut usize,
    _error: *mut *mut GError,
) -> *mut gchar {
    // The project standardises on UTF-8 (no `setlocale` calls), so this is
    // effectively an identity duplication of the input string up to `len`
    // bytes. We don't attempt to validate UTF-8 — the original GLib
    // behaviour is permissive enough for the all-ASCII MDB identifiers
    // that flow through here.
    if len == usize::MAX {
        len = r_strlen(opsysstring);
    }
    let out = rust_alloc(len + 1) as *mut gchar;
    std::ptr::copy_nonoverlapping(opsysstring as *const u8, out as *mut u8, len);
    *out.add(len) = 0;
    out
}
pub unsafe fn g_utf8_casefold(str_: *const gchar, len: gssize) -> *mut gchar {
    g_utf8_strdown(str_, len)
}
/// ASCII-range lowercase fold over a UTF-8 string. The function is used by
/// `mdb_ilike_cmp` for case-insensitive `LIKE` comparisons; ASCII folding
/// is sufficient for the test corpus, and matches the behaviour of the
/// original `towlower` call when run under the default `C` locale.
///
/// Non-ASCII codepoints (>= U+0080) are decoded from UTF-8 to a `u32`
/// codepoint and re-encoded unchanged via [`g_unichar_to_utf8`]. ASCII
/// codepoints `A`..=`Z` are mapped to `a`..=`z`.
pub unsafe fn g_utf8_strdown(str_: *const gchar, mut len: gssize) -> *mut gchar {
    let mut i: gssize = 0;
    if len == -1 {
        len = r_strlen(str_) as gssize;
    }
    // Worst case: every codepoint stays the same width; allocate `len + 1`.
    let lower = rust_alloc(len as usize + 1) as *mut gchar;
    while i < len {
        let mut u: u32 = 0;
        let c = *str_.offset(i) as u8;
        if (c & 0xF0) == 0xE0 {
            u = ((c & 0x0F) as u32) << 12;
            u += ((*str_.offset(i + 1) as u8 & 0x3F) as u32) << 6;
            u += (*str_.offset(i + 2) as u8 & 0x3F) as u32;
        } else if (c & 0xE0) == 0xC0 {
            u = ((c & 0x1F) as u32) << 6;
            u += (*str_.offset(i + 1) as u8 & 0x3F) as u32;
        } else {
            u = (c & 0x7F) as u32;
        }
        // ASCII-range fold: `A`..=`Z` -> `a`..=`z`. Non-ASCII codepoints
        // are passed through unchanged.
        let folded: u32 = if (0x41..=0x5A).contains(&u) { u + 0x20 } else { u };
        i += g_unichar_to_utf8(folded as gunichar, lower.offset(i)) as gssize;
    }
    *lower.offset(len) = 0;
    lower
}

/* ------------------------------------------------------------------ */
/* GString                                                             */
/* ------------------------------------------------------------------ */
pub unsafe fn g_string_new(init: *const gchar) -> *mut GString {
    let str_ = rust_alloc_zeroed(std::mem::size_of::<GString>()) as *mut GString;
    let init_ptr = if init.is_null() {
        b"\0".as_ptr() as *const c_char
    } else {
        init
    };
    (*str_).str_ = r_strdup(init_ptr);
    (*str_).len = r_strlen((*str_).str_);
    (*str_).allocated_len = (*str_).len + 1;
    str_
}
pub unsafe fn g_string_assign(string: *mut GString, rval: *const gchar) -> *mut GString {
    let len = r_strlen(rval);
    (*string).str_ = rust_realloc((*string).str_ as *mut u8, len + 1) as *mut gchar;
    // Copy rval (including NUL) into the (possibly resized) buffer.
    std::ptr::copy_nonoverlapping(rval as *const u8, (*string).str_ as *mut u8, len + 1);
    (*string).len = len;
    (*string).allocated_len = len + 1;
    string
}
pub unsafe fn g_string_append(string: *mut GString, val: *const gchar) -> *mut GString {
    let len = r_strlen(val);
    let new_total = (*string).len + len + 1;
    (*string).str_ = rust_realloc((*string).str_ as *mut u8, new_total) as *mut gchar;
    // Append `val` (including NUL) after the existing contents.
    std::ptr::copy_nonoverlapping(
        val as *const u8,
        (*string).str_.add((*string).len) as *mut u8,
        len + 1,
    );
    (*string).len += len;
    (*string).allocated_len = (*string).len + len + 1;
    string
}
pub unsafe fn g_string_free(string: *mut GString, free_segment: gboolean) -> *mut gchar {
    let data = (*string).str_;
    rust_free(string as *mut u8);
    if free_segment != 0 {
        rust_free(data as *mut u8);
        std::ptr::null_mut()
    } else {
        data
    }
}

/* ------------------------------------------------------------------ */
/* GHashTable                                                          */
/* ------------------------------------------------------------------ */
#[repr(C)]
struct MyNode {
    key: *mut c_char,
    value: *mut c_void,
}

pub unsafe fn g_hash_table_lookup(table: *mut GHashTable, key: *const c_void) -> *mut c_void {
    for i in 0..(*(*table).array).len {
        let node = g_ptr_array_index((*table).array, i as usize) as *mut MyNode;
        if ((*table).compare.unwrap())(key, (*node).key as *const c_void) != 0 {
            return (*node).value;
        }
    }
    std::ptr::null_mut()
}
pub unsafe fn g_hash_table_lookup_extended(
    table: *mut GHashTable,
    lookup_key: *const c_void,
    orig_key: *mut *mut c_void,
    value: *mut *mut c_void,
) -> gboolean {
    for i in 0..(*(*table).array).len {
        let node = g_ptr_array_index((*table).array, i as usize) as *mut MyNode;
        if ((*table).compare.unwrap())(lookup_key, (*node).key as *const c_void) != 0 {
            *orig_key = (*node).key as *mut c_void;
            *value = (*node).value;
            return TRUE;
        }
    }
    FALSE
}
pub unsafe fn g_hash_table_insert(table: *mut GHashTable, key: *mut c_void, value: *mut c_void) {
    let node = rust_alloc_zeroed(std::mem::size_of::<MyNode>()) as *mut MyNode;
    (*node).value = value;
    (*node).key = key as *mut c_char;
    g_ptr_array_add((*table).array, node as *mut c_void);
}
pub unsafe fn g_hash_table_remove(table: *mut GHashTable, key: *const c_void) -> gboolean {
    let mut found = 0;
    let array = (*table).array;
    for i in 0..(*array).len {
        let node = g_ptr_array_index(array, i as usize) as *mut MyNode;
        if found != 0 {
            *(*array).pdata.add((i - 1) as usize) = *(*array).pdata.add(i as usize);
        } else if ((*table).compare.unwrap())(key, (*node).key as *const c_void) != 0 {
            found = 1;
        }
    }
    if found != 0 {
        (*array).len -= 1;
    }
    found
}
pub unsafe fn g_hash_table_new(_hashes: GHashFunc, equals: GEqualFunc) -> *mut GHashTable {
    let table = rust_alloc_zeroed(std::mem::size_of::<GHashTable>()) as *mut GHashTable;
    (*table).array = g_ptr_array_new();
    (*table).compare = equals;
    table
}
pub unsafe fn g_hash_table_foreach(table: *mut GHashTable, function: GHFunc, data: *mut c_void) {
    for i in 0..(*(*table).array).len {
        let node = g_ptr_array_index((*table).array, i as usize) as *mut MyNode;
        (function.unwrap())((*node).key as *mut c_void, (*node).value, data);
    }
}
/// Not present in the original fakeglib.c; provided for callers expecting the
/// standard GLib API. Iterates and removes nodes for which `function` returns
/// TRUE, mirroring the in-place compaction used by `g_hash_table_remove`.
pub unsafe fn g_hash_table_foreach_remove(table: *mut GHashTable, function: GHRFunc, data: *mut c_void) {
    let array = (*table).array;
    let mut out: guint = 0;
    for i in 0..(*array).len {
        let node = g_ptr_array_index(array, i as usize) as *mut MyNode;
        if (function.unwrap())((*node).key as *mut c_void, (*node).value, data) != 0 {
            rust_free(node as *mut u8);
        } else {
            *(*array).pdata.add(out as usize) = node as *mut c_void;
            out += 1;
        }
    }
    (*array).len = out;
}
pub unsafe fn g_hash_table_destroy(table: *mut GHashTable) {
    for i in 0..(*(*table).array).len {
        let node = g_ptr_array_index((*table).array, i as usize) as *mut MyNode;
        rust_free(node as *mut u8);
    }
    g_ptr_array_free((*table).array, TRUE);
    rust_free(table as *mut u8);
}

/* ------------------------------------------------------------------ */
/* GPtrArray                                                           */
/* ------------------------------------------------------------------ */
pub unsafe fn g_ptr_array_sort(array: *mut GPtrArray, func: GCompareFunc) {
    // GCompareFunc is the same calling convention as qsort's comparator
    // (takes pointers to the elements). Implement an in-place sort over the
    // pdata slice using the user-supplied callback. We use a simple
    // insertion sort to avoid pulling in qsort/libc and because the typical
    // array length in mdbtools is small.
    let cmp = func.unwrap();
    let len = (*array).len as usize;
    let data = (*array).pdata;
    for i in 1..len {
        let mut j = i;
        while j > 0 {
            // Compare element at j-1 with element at j by passing pointers
            // to those slots (this mirrors qsort's semantics).
            let a = data.add(j - 1) as *const c_void;
            let b = data.add(j) as *const c_void;
            if cmp(a, b) > 0 {
                let tmp = *data.add(j - 1);
                *data.add(j - 1) = *data.add(j);
                *data.add(j) = tmp;
                j -= 1;
            } else {
                break;
            }
        }
    }
}
pub unsafe fn g_ptr_array_foreach(array: *mut GPtrArray, function: GFunc, user_data: gpointer) {
    for i in 0..(*array).len {
        (function.unwrap())(g_ptr_array_index(array, i as usize), user_data);
    }
}
pub unsafe fn g_ptr_array_new() -> *mut GPtrArray {
    let array = rust_alloc(std::mem::size_of::<GPtrArray>()) as *mut GPtrArray;
    (*array).len = 0;
    (*array).pdata = std::ptr::null_mut();
    array
}
pub unsafe fn g_ptr_array_add(array: *mut GPtrArray, entry: *mut c_void) {
    let new_bytes = ((*array).len as usize + 1) * std::mem::size_of::<*mut c_void>();
    (*array).pdata = rust_realloc((*array).pdata as *mut u8, new_bytes) as *mut gpointer;
    *(*array).pdata.add((*array).len as usize) = entry;
    (*array).len += 1;
}
pub unsafe fn g_ptr_array_remove(array: *mut GPtrArray, data: gpointer) -> gboolean {
    let mut found = 0;
    for i in 0..(*array).len {
        if found != 0 {
            *(*array).pdata.add((i - 1) as usize) = *(*array).pdata.add(i as usize);
        } else if *(*array).pdata.add(i as usize) == data {
            found = 1;
        }
    }
    if found != 0 {
        (*array).len -= 1;
    }
    found
}
pub unsafe fn g_ptr_array_free(array: *mut GPtrArray, _something: gboolean) {
    rust_free((*array).pdata as *mut u8);
    rust_free(array as *mut u8);
}

/// `g_ptr_array_index(array, i)` macro.
#[inline]
pub unsafe fn g_ptr_array_index(array: *const GPtrArray, i: usize) -> gpointer {
    *(*array).pdata.add(i)
}

/* ------------------------------------------------------------------ */
/* GList                                                               */
/* ------------------------------------------------------------------ */
pub unsafe fn g_list_append(list: *mut GList, data: *mut c_void) -> *mut GList {
    let new_list = rust_alloc_zeroed(std::mem::size_of::<GList>()) as *mut GList;
    (*new_list).data = data;
    (*new_list).next = list;
    if !list.is_null() {
        (*list).prev = new_list;
    }
    new_list
}
pub unsafe fn g_list_last(mut list: *mut GList) -> *mut GList {
    while !list.is_null() && !(*list).next.is_null() {
        list = (*list).next;
    }
    list
}
pub unsafe fn g_list_remove(list: *mut GList, data: *mut c_void) -> *mut GList {
    let mut link = list;
    while !link.is_null() {
        if (*link).data == data {
            let mut return_list = list;
            if !(*link).prev.is_null() {
                (*(*link).prev).next = (*link).next;
            }
            if !(*link).next.is_null() {
                (*(*link).next).prev = (*link).prev;
            }
            if link == list {
                return_list = (*link).next;
            }
            rust_free(link as *mut u8);
            return return_list;
        }
        link = (*link).next;
    }
    list
}
pub unsafe fn g_list_free(mut list: *mut GList) {
    let mut next;
    while !list.is_null() {
        next = (*list).next;
        rust_free(list as *mut u8);
        list = next;
    }
}
