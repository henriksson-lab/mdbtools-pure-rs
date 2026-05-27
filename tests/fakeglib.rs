//! Unit tests for the GLib shim in `src/libmdb/fakeglib.rs`.
//!
//! These exercise the type-erased (raw-pointer) containers and string
//! utilities directly. Everything is `unsafe` because the API mirrors the C
//! ABI exactly. Each test frees what it allocates.

use mdbtools::libmdb::fakeglib::*;
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};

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
/* GPtrArray                                                           */
/* ------------------------------------------------------------------ */
#[test]
fn test_gptrarray() {
    unsafe {
        let arr = g_ptr_array_new();
        assert_eq!((*arr).len, 0, "new array has len 0");

        let a = cdup("alpha");
        let b = cdup("beta");
        let c = cdup("gamma");

        g_ptr_array_add(arr, a as *mut c_void);
        assert_eq!((*arr).len, 1);
        g_ptr_array_add(arr, b as *mut c_void);
        g_ptr_array_add(arr, c as *mut c_void);
        assert_eq!((*arr).len, 3, "len grows with each add");

        // index returns elements in insertion order
        assert_eq!(g_ptr_array_index(arr, 0), a as *mut c_void);
        assert_eq!(g_ptr_array_index(arr, 1), b as *mut c_void);
        assert_eq!(g_ptr_array_index(arr, 2), c as *mut c_void);
        assert_eq!(rstr(g_ptr_array_index(arr, 1) as *const c_char), "beta");

        // remove the middle element -> shifts the tail down
        let removed = g_ptr_array_remove(arr, b as *mut c_void);
        assert_eq!(removed, TRUE);
        assert_eq!((*arr).len, 2, "len shrinks after remove");
        assert_eq!(g_ptr_array_index(arr, 0), a as *mut c_void);
        assert_eq!(g_ptr_array_index(arr, 1), c as *mut c_void, "tail shifted");

        // removing something not present returns FALSE
        let missing = cdup("missing");
        assert_eq!(g_ptr_array_remove(arr, missing as *mut c_void), FALSE);
        assert_eq!((*arr).len, 2);
        libc::free(missing as *mut c_void);

        g_ptr_array_free(arr, TRUE);
        libc::free(a as *mut c_void);
        libc::free(b as *mut c_void);
        libc::free(c as *mut c_void);
    }
}

/// Comparator for sorting an array of `int*` ascending. qsort passes pointers
/// to the array elements, i.e. `*const (*const c_int)`.
unsafe extern "C" fn cmp_int_ptr(pa: gconstpointer, pb: gconstpointer) -> c_int {
    let a = *(pa as *const *const c_int);
    let b = *(pb as *const *const c_int);
    *a - *b
}

#[test]
fn test_gptrarray_sort() {
    unsafe {
        let arr = g_ptr_array_new();

        // store boxed ints, push in unsorted order
        let vals = [40i32, 10, 30, 20];
        let mut boxes: Vec<*mut c_int> = Vec::new();
        for &v in &vals {
            let p = libc::malloc(std::mem::size_of::<c_int>()) as *mut c_int;
            *p = v;
            boxes.push(p);
            g_ptr_array_add(arr, p as *mut c_void);
        }

        g_ptr_array_sort(arr, Some(cmp_int_ptr));

        let got: Vec<i32> = (0..(*arr).len)
            .map(|i| *(g_ptr_array_index(arr, i as usize) as *const c_int))
            .collect();
        assert_eq!(got, vec![10, 20, 30, 40], "elements sorted ascending");

        g_ptr_array_free(arr, TRUE);
        for p in boxes {
            libc::free(p as *mut c_void);
        }
    }
}

/* ------------------------------------------------------------------ */
/* GHashTable                                                          */
/* ------------------------------------------------------------------ */
#[test]
fn test_ghashtable() {
    unsafe {
        // hash func is ignored by the shim; equality via g_str_equal.
        let table = g_hash_table_new(None, Some(g_str_equal_wrap));

        let k1 = cdup("one");
        let v1 = cdup("first");
        let k2 = cdup("two");
        let v2 = cdup("second");

        g_hash_table_insert(table, k1 as *mut c_void, v1 as *mut c_void);
        g_hash_table_insert(table, k2 as *mut c_void, v2 as *mut c_void);

        // lookup by an independent key string with the same contents
        let probe = cdup("one");
        let found = g_hash_table_lookup(table, probe as *const c_void);
        assert!(!found.is_null(), "existing key found");
        assert_eq!(rstr(found as *const c_char), "first");

        // missing key -> null
        let miss = cdup("nope");
        assert!(
            g_hash_table_lookup(table, miss as *const c_void).is_null(),
            "missing key returns null"
        );

        // lookup_extended returns orig key + value
        let mut orig_key: *mut c_void = std::ptr::null_mut();
        let mut value: *mut c_void = std::ptr::null_mut();
        let ok = g_hash_table_lookup_extended(
            table,
            probe as *const c_void,
            &mut orig_key,
            &mut value,
        );
        assert_eq!(ok, TRUE);
        assert_eq!(orig_key, k1 as *mut c_void, "orig stored key returned");
        assert_eq!(rstr(value as *const c_char), "first");

        // remove existing key
        assert_eq!(g_hash_table_remove(table, probe as *const c_void), TRUE);
        assert!(
            g_hash_table_lookup(table, probe as *const c_void).is_null(),
            "removed key no longer found"
        );
        // other key still present
        let probe2 = cdup("two");
        assert_eq!(
            rstr(g_hash_table_lookup(table, probe2 as *const c_void) as *const c_char),
            "second"
        );

        // removing a missing key -> FALSE
        assert_eq!(g_hash_table_remove(table, miss as *const c_void), FALSE);

        g_hash_table_destroy(table);

        // keys/values are not owned by the table; free them ourselves.
        libc::free(k1 as *mut c_void);
        libc::free(v1 as *mut c_void);
        libc::free(k2 as *mut c_void);
        libc::free(v2 as *mut c_void);
        libc::free(probe as *mut c_void);
        libc::free(probe2 as *mut c_void);
        libc::free(miss as *mut c_void);
    }
}

/// `g_str_equal` has signature `(*const c_void, *const c_void) -> c_int`,
/// which is ABI-compatible with `GEqualFunc` (`-> gboolean`, an alias of
/// `c_int`). Wrap it to get the exact pointer type the type alias wants.
unsafe extern "C" fn g_str_equal_wrap(a: gconstpointer, b: gconstpointer) -> gboolean {
    g_str_equal(a, b)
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
        libc::free(buf as *mut c_void);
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
        libc::free(dup as *mut c_void);
    }
}

#[test]
fn test_g_strndup() {
    unsafe {
        let src = b"hello world\0".as_ptr() as *const c_char;
        // truncate to 5 chars
        let dup = g_strndup(src, 5);
        assert_eq!(rstr(dup), "hello", "truncated to n bytes");
        libc::free(dup as *mut c_void);

        // n larger than the string -> full copy, no overrun
        let dup2 = g_strndup(src, 100);
        assert_eq!(rstr(dup2), "hello world");
        libc::free(dup2 as *mut c_void);

        // null src -> null
        assert!(g_strndup(std::ptr::null(), 5).is_null());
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
        libc::free(cat as *mut c_void);

        // empty tail (immediate NULL) -> just the first
        let only = g_strconcat(first, &[std::ptr::null()]);
        assert_eq!(rstr(only), "foo");
        libc::free(only as *mut c_void);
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
        libc::free(copy as *mut c_void);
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

/* ------------------------------------------------------------------ */
/* GList                                                               */
/* ------------------------------------------------------------------ */
#[test]
fn test_glist() {
    unsafe {
        // g_list_append in this shim prepends (new node becomes head and
        // points to the old list), so build it and inspect via traversal.
        let d1 = cdup("n1");
        let d2 = cdup("n2");
        let d3 = cdup("n3");

        let mut list: *mut GList = std::ptr::null_mut();
        list = g_list_append(list, d1 as *mut c_void);
        list = g_list_append(list, d2 as *mut c_void);
        list = g_list_append(list, d3 as *mut c_void);

        // count nodes
        let mut count = 0;
        let mut p = list;
        while !p.is_null() {
            count += 1;
            p = (*p).next;
        }
        assert_eq!(count, 3, "three nodes appended");

        // g_list_last walks to the tail (the node whose next is null)
        let last = g_list_last(list);
        assert!(!last.is_null());
        assert!((*last).next.is_null(), "tail has no next");
        // the tail is the first-appended node (d1) given the prepend behavior
        assert_eq!((*last).data, d1 as *mut c_void);

        // remove the head's data node and verify it is gone
        let head_data = (*list).data;
        list = g_list_remove(list, head_data);
        let mut count2 = 0;
        let mut found_removed = false;
        let mut q = list;
        while !q.is_null() {
            if (*q).data == head_data {
                found_removed = true;
            }
            count2 += 1;
            q = (*q).next;
        }
        assert_eq!(count2, 2, "one node removed");
        assert!(!found_removed, "removed data not present");

        g_list_free(list);
        libc::free(d1 as *mut c_void);
        libc::free(d2 as *mut c_void);
        libc::free(d3 as *mut c_void);
    }
}
