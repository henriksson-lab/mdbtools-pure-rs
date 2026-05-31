//! Translation of `src/odbc/getproperties.c`.

use crate::odbc::mdbodbc::*;
use std::ffi::CString;

// NOTE: `ODBCINSTGetProperties` is an exported ODBC driver entry point. The
// unixODBC installer (libodbcinst) calls it, takes ownership of the linked-list
// node and help string it produces, and later releases them with libc `free()`.
// To keep the crate pure-Rust we allocate them through the global Rust
// allocator (`Box`/`CString`), which on every supported Unix platform forwards
// to the same `malloc`/`free` the installer uses — the same handoff convention
// the rest of the crate relies on for its `Box::into_raw` C-API objects.

/// int ODBCINSTGetProperties(HODBCINSTPROPERTY hLastProperty);
pub unsafe fn ODBCINSTGetProperties(mut hLastProperty: HODBCINSTPROPERTY) -> i32 {
    // Zeroed node handed to the caller (mirrors the original calloc + memset).
    let node: *mut ODBCINSTPROPERTY = Box::into_raw(Box::new(std::mem::zeroed::<ODBCINSTPROPERTY>()));
    (*hLastProperty).pNext = node;
    hLastProperty = node;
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

    // strdup(...) — owned C string handed to the caller, which frees it.
    (*hLastProperty).pszHelp = CString::new(
        &b"Filename and Path of MDB file to connect to.\nUse the full path to the database file."[..],
    )
    .unwrap()
    .into_raw();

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
