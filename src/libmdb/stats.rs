//! Translation of `src/libmdb/stats.c`

use crate::libmdb::fakeglib::*;
use crate::mdbtools::*;
use std::io::Write;

/// void mdb_stats_on(MdbHandle *mdb)
///
/// Begins collection of statistics on an MDBHandle.
pub unsafe fn mdb_stats_on(mdb: *mut MdbHandle) {
    let mdb = &mut *mdb;
    if mdb.stats.is_null() {
        // g_malloc0(sizeof(MdbStatistics)) == calloc(1, ...)
        mdb.stats = g_malloc0(std::mem::size_of::<MdbStatistics>()) as *mut MdbStatistics;
    }

    (*mdb.stats).collect = TRUE;
}

/// void mdb_stats_off(MdbHandle *mdb)
///
/// Turns off statistics collection.
pub unsafe fn mdb_stats_off(mdb: *mut MdbHandle) {
    let mdb = &mut *mdb;
    if mdb.stats.is_null() {
        return;
    }

    (*mdb.stats).collect = FALSE;
}

/// void mdb_dump_stats(MdbHandle *mdb, FILE *outfile)
///
/// Dumps current statistics to `outfile`.
///
/// (The C original wrote unconditionally to `stdout`; the Rust port takes any
///  `std::io::Write` for testability.)
pub unsafe fn mdb_dump_stats(mdb: *mut MdbHandle, outfile: &mut dyn Write) {
    let mdb = &*mdb;
    if mdb.stats.is_null() {
        return;
    }

    let _ = writeln!(outfile, "Physical Page Reads: {}", (*mdb.stats).pg_reads);
}
