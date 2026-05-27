//! Translation of `src/libmdb/stats.c`

use std::os::raw::c_char;
use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;

unsafe fn stdout_file() -> *mut libc::FILE {
    extern "C" {
        static mut stdout: *mut libc::FILE;
    }
    stdout
}

/// void mdb_stats_on(MdbHandle *mdb)
///
/// Begins collection of statistics on an MDBHandle.
pub unsafe fn mdb_stats_on(mdb: *mut MdbHandle) {
    if (*mdb).stats.is_null() {
        // g_malloc0(sizeof(MdbStatistics)) == calloc(1, ...)
        (*mdb).stats = libc::calloc(1, std::mem::size_of::<MdbStatistics>()) as *mut MdbStatistics;
    }

    (*(*mdb).stats).collect = TRUE;
}

/// void mdb_stats_off(MdbHandle *mdb)
///
/// Turns off statistics collection.
pub unsafe fn mdb_stats_off(mdb: *mut MdbHandle) {
    if (*mdb).stats.is_null() {
        return;
    }

    (*(*mdb).stats).collect = FALSE;
}

/// void mdb_dump_stats(MdbHandle *mdb)
///
/// Dumps current statistics to stdout.
pub unsafe fn mdb_dump_stats(mdb: *mut MdbHandle) {
    if (*mdb).stats.is_null() {
        return;
    }

    libc::fprintf(
        stdout_file(),
        b"Physical Page Reads: %lu\n\0".as_ptr() as *const c_char,
        (*(*mdb).stats).pg_reads,
    );
}
