//! Translation of `src/odbc/getproperties.c`.

use crate::libmdb::fakeglib::*;
use crate::odbc::mdbodbc::*;
use std::os::raw::c_int;

/// int ODBCINSTGetProperties(HODBCINSTPROPERTY hLastProperty);
pub unsafe fn ODBCINSTGetProperties(mut hLastProperty: HODBCINSTPROPERTY) -> c_int {
    (*hLastProperty).pNext =
        g_malloc0(std::mem::size_of::<ODBCINSTPROPERTY>()) as *mut ODBCINSTPROPERTY;
    hLastProperty = (*hLastProperty).pNext;
    // g_malloc0 already zeroes the allocation; mirror the original memset(0)
    // for clarity.
    std::ptr::write_bytes(
        hLastProperty as *mut u8,
        0,
        std::mem::size_of::<ODBCINSTPROPERTY>(),
    );
    (*hLastProperty).nPromptType = ODBCINST_PROMPTTYPE_FILENAME;

    // strncpy(szName, "Database", INI_MAX_PROPERTY_NAME);
    copy_truncated(
        (*hLastProperty).szName.as_mut_ptr(),
        b"Database",
        INI_MAX_PROPERTY_NAME,
    );
    // strncpy(szValue, "", INI_MAX_PROPERTY_VALUE);
    copy_truncated(
        (*hLastProperty).szValue.as_mut_ptr(),
        b"",
        INI_MAX_PROPERTY_VALUE,
    );

    // strdup(...) — duplicate into a g_malloc'd buffer (matches the libc
    // strdup contract used here; the original called libc::strdup which the
    // caller is expected to libc::free, which now maps to g_free via the same
    // System allocator).
    (*hLastProperty).pszHelp = strdup_g(
        b"Filename and Path of MDB file to connect to.\nUse the full path to the database file.",
    );

    1
}

/// strncpy semantics: copy up to `n` bytes from `src` into `dst`. If `src` is
/// shorter than `n`, the remainder of `dst[..n]` is zero-filled. (libc strncpy
/// does not always NUL-terminate; the destination buffers here are large
/// enough that this works out the same.)
unsafe fn copy_truncated(dst: *mut std::os::raw::c_char, src: &[u8], n: usize) {
    let copy = src.len().min(n);
    if copy > 0 {
        std::ptr::copy_nonoverlapping(src.as_ptr(), dst as *mut u8, copy);
    }
    if copy < n {
        std::ptr::write_bytes(dst.add(copy) as *mut u8, 0, n - copy);
    }
}

/// strdup(s): allocate via g_malloc and copy `s` plus a NUL terminator.
unsafe fn strdup_g(src: &[u8]) -> *mut std::os::raw::c_char {
    let len = src.len();
    let p = g_malloc(len + 1) as *mut u8;
    if p.is_null() {
        return std::ptr::null_mut();
    }
    std::ptr::copy_nonoverlapping(src.as_ptr(), p, len);
    *p.add(len) = 0;
    p as *mut std::os::raw::c_char
}
