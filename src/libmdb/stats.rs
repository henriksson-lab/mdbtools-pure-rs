//! Translation of `src/libmdb/stats.c`

use crate::libmdb::fakeglib::*;
use crate::mdbtools::*;
use std::io::Write;

/// void mdb_stats_on(MdbHandle *mdb)
///
/// Begins collection of statistics on an MDBHandle.
pub fn mdb_stats_on(mdb: &mut MdbHandle) {
    mdb.stats.get_or_insert_with(MdbStatistics::default).collect = TRUE;
}

/// void mdb_stats_off(MdbHandle *mdb)
///
/// Turns off statistics collection.
pub fn mdb_stats_off(mdb: &mut MdbHandle) {
    if let Some(s) = &mut mdb.stats {
        s.collect = FALSE;
    }
}

/// void mdb_dump_stats(MdbHandle *mdb, FILE *outfile)
///
/// Dumps current statistics to `outfile`.
///
/// (The C original wrote unconditionally to `stdout`; the Rust port takes any
///  `std::io::Write` for testability.)
pub fn mdb_dump_stats(mdb: &MdbHandle, outfile: &mut dyn Write) {
    if let Some(s) = &mdb.stats {
        let _ = writeln!(outfile, "Physical Page Reads: {}", s.pg_reads);
    }
}
