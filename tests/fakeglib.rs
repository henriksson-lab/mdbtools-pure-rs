//! Unit tests for the GLib shim in `src/libmdb/fakeglib.rs`.
//!
//! These exercise the remaining allocator and string utilities directly.
//! Everything is `unsafe` because the API mirrors the C ABI exactly. Each test
//! frees what it allocates.

use mdbtools::libmdb::fakeglib::*;
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_void};

/// Helper: build an owned C string and leak it as a `*mut c_char`. The caller
/// must free it with libc::free (it is allocated via CString -> into_raw is
/// NOT libc-free-compatible, so we instead strdup through libc here).
unsafe fn cdup(s: &str) -> *mut c_char {
    let cs = CString::new(s).unwrap();
    libc::strdup(cs.as_ptr())
}

/// Read a `*const c_char` back into a Rust String.
unsafe fn rstr(p: *const c_char) -> String {
    CStr::from_ptr(p).to_string_lossy().into_owned()
}

/* ------------------------------------------------------------------ */
/* GString                                                             */
/* ------------------------------------------------------------------ */
#[test]
fn test_gstring() {
    unsafe {
        let gs = g_string_new(b"abc\0".as_ptr() as *const c_char);
        assert_eq!(rstr((*gs).str_), "abc");
        assert_eq!((*gs).len, 3, "initial len");

        g_string_append(gs, b"def\0".as_ptr() as *const c_char);
        assert_eq!(rstr((*gs).str_), "abcdef", "append concatenates");
        assert_eq!((*gs).len, 6, "len grows after append");

        g_string_assign(gs, b"xy\0".as_ptr() as *const c_char);
        assert_eq!(rstr((*gs).str_), "xy", "assign replaces contents");
        assert_eq!((*gs).len, 2, "len reflects assigned value");

        // free with free_segment = TRUE frees the buffer and returns null
        let ret = g_string_free(gs, TRUE);
        assert!(ret.is_null(), "g_string_free(.., TRUE) returns null");
    }
}

#[test]
fn test_gstring_new_null() {
    unsafe {
        // new(NULL) yields an empty string
        let gs = g_string_new(std::ptr::null());
        assert_eq!(rstr((*gs).str_), "");
        assert_eq!((*gs).len, 0);
        // free with FALSE returns the buffer for the caller to free
        let buf = g_string_free(gs, FALSE);
        assert!(!buf.is_null());
        assert_eq!(rstr(buf), "");
        g_free(buf as *mut c_void);
    }
}

/* ------------------------------------------------------------------ */
/* string utilities                                                    */
/* ------------------------------------------------------------------ */
#[test]
fn test_g_strdup() {
    unsafe {
        let src = b"hello world\0".as_ptr() as *const c_char;
        let dup = g_strdup(src);
        assert!(!dup.is_null());
        assert_eq!(rstr(dup), "hello world");
        // independent allocation
        assert_ne!(dup as *const c_char, src);
        g_free(dup as *mut c_void);
    }
}

#[test]
fn test_g_strconcat() {
    unsafe {
        let first = b"foo\0".as_ptr() as *const c_char;
        // NULL-terminated slice of the remaining args
        let rest = [
            b"bar\0".as_ptr() as *const c_char,
            b"baz\0".as_ptr() as *const c_char,
            std::ptr::null(),
        ];
        let cat = g_strconcat(first, &rest);
        assert_eq!(rstr(cat), "foobarbaz");
        g_free(cat as *mut c_void);

        // empty tail (immediate NULL) -> just the first
        let only = g_strconcat(first, &[std::ptr::null()]);
        assert_eq!(rstr(only), "foo");
        g_free(only as *mut c_void);
    }
}

#[test]
fn test_g_strsplit() {
    unsafe {
        let haystack = b"a,bb,ccc\0".as_ptr() as *const c_char;
        let needle = b",\0".as_ptr() as *const c_char;
        // max_tokens is ignored by the shim; use 0 (unlimited).
        let parts = g_strsplit(haystack, needle, 0);

        // collect pieces until the NULL terminator
        let mut pieces: Vec<String> = Vec::new();
        let mut i = 0isize;
        while !(*parts.offset(i)).is_null() {
            pieces.push(rstr(*parts.offset(i)));
            i += 1;
        }
        assert_eq!(pieces, vec!["a", "bb", "ccc"], "split into 3 pieces");

        g_strfreev(parts);

        // no delimiter present -> single piece
        let parts2 = g_strsplit(b"whole\0".as_ptr() as *const c_char, needle, 0);
        assert_eq!(rstr(*parts2.offset(0)), "whole");
        assert!((*parts2.offset(1)).is_null());
        g_strfreev(parts2);
    }
}

#[test]
fn test_g_strdelimit() {
    unsafe {
        // replace any of the given delimiters with '_'
        let s = cdup("a-b c.d");
        let delims = b"-. \0".as_ptr() as *const c_char;
        let ret = g_strdelimit(s, delims, b'_' as c_char);
        assert_eq!(ret, s, "returns the same (in-place) buffer");
        assert_eq!(rstr(s), "a_b_c_d");
        libc::free(s as *mut c_void);

        // NULL delimiters uses the default G_STR_DELIMITERS set ("_-|> <.")
        let s2 = cdup("x>y<z");
        let ret2 = g_strdelimit(s2, std::ptr::null(), b'*' as c_char);
        assert_eq!(rstr(ret2), "x*y*z", "default delimiter set applied");
        libc::free(s2 as *mut c_void);
    }
}

#[test]
fn test_g_memdup() {
    unsafe {
        let data: [u8; 4] = [1, 2, 3, 4];
        let copy = g_memdup(data.as_ptr() as *const c_void, 4) as *mut u8;
        assert!(!copy.is_null());
        // contents copied
        for i in 0..4 {
            assert_eq!(*copy.add(i), data[i]);
        }
        // independent: mutating the copy does not touch the source
        *copy.add(0) = 99;
        assert_eq!(data[0], 1, "source unchanged after mutating copy");
        g_free(copy as *mut c_void);
    }
}

#[test]
fn test_g_str_equal() {
    unsafe {
        let a = b"same\0".as_ptr() as *const c_void;
        let b = b"same\0".as_ptr() as *const c_void;
        let c = b"diff\0".as_ptr() as *const c_void;
        assert_eq!(g_str_equal(a, b), TRUE, "equal strings");
        assert_eq!(g_str_equal(a, c), FALSE, "different strings");
    }
}
