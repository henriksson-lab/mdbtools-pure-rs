//! Translation of `src/fuzz/fuzz_mdb.c` - the fuzzing harness.

use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
use crate::libmdb::catalog::*;
use crate::libmdb::table::*;
use crate::libmdb::data::*;
use std::os::raw::{c_int, c_uchar, c_void};

/// int LLVMFuzzerTestOneInput(const uint8_t *Data, size_t Size)
pub unsafe fn LLVMFuzzerTestOneInput(Data: *const c_uchar, Size: usize) -> c_int {
    let mdb: *mut MdbHandle =
        mdb_open_buffer(Data as *mut c_void, Size, MdbFileFlags::MDB_NOFLAGS);
    if !mdb.is_null() {
        mdb_read_catalog(mdb, MDB_TABLE);
        let mut j: c_int = 0;
        while j < (*mdb).num_catalog as c_int {
            let entry: *mut MdbCatalogEntry =
                g_ptr_array_index((*mdb).catalog, j as usize) as *mut MdbCatalogEntry;
            let table: *mut MdbTableDef = mdb_read_table(entry);
            if !table.is_null() {
                mdb_read_columns(table);
                mdb_rewind_table(table);
                while mdb_fetch_row(table) != 0 {}
                mdb_free_tabledef(table);
            }
            j += 1;
        }
        mdb_close(mdb);
    }
    0
}
