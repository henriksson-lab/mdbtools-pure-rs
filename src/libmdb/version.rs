//! Translation of `src/libmdb/version.c`

use std::os::raw::c_char;

/// MDB_VERSION_NO from mdbver.h (configure.ac sets VERSION to 1.0.1)
const MDB_VERSION_NO: &[u8] = b"1.0.1\0";

/// const char *mdb_get_version()
pub unsafe fn mdb_get_version() -> *const c_char {
    MDB_VERSION_NO.as_ptr() as *const c_char
}
