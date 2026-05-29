//! Translation of `src/fuzz/fuzz_mdb.c` - the fuzzing harness.

use crate::libmdb::catalog::*;
use crate::libmdb::data::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
use crate::libmdb::table::*;
use crate::mdbtools::*;
use std::os::raw::c_void;

/// int LLVMFuzzerTestOneInput(const uint8_t *Data, size_t Size)
pub unsafe fn LLVMFuzzerTestOneInput(Data: *const u8, Size: usize) -> i32 {
    let mdb: *mut MdbHandle = mdb_open_buffer(Data as *mut c_void, Size, MdbFileFlags::MDB_NOFLAGS);
    if !mdb.is_null() {
        mdb_read_catalog(mdb, MDB_TABLE);
        let mut j = 0;
        while j < (*mdb).num_catalog {
            let entry: *mut MdbCatalogEntry =
                g_ptr_array_item::<MdbCatalogEntry>((*mdb).catalog, j as usize);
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
