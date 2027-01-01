//! Translation of `src/fuzz/fuzz_mdb.c` - the fuzzing harness.

use crate::libmdb::catalog::*;
use crate::libmdb::data::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
use crate::libmdb::table::*;
use crate::mdbtools::*;

/// int LLVMFuzzerTestOneInput(const uint8_t *Data, size_t Size)
/// # Safety
/// Data must point to a readable allocation of Size bytes for the call.
pub unsafe fn LLVMFuzzerTestOneInput(Data: *const u8, Size: usize) -> i32 {
    if Data.is_null() || Size > isize::MAX as usize {
        return 0;
    }
    if let Some(mut mdb) = mdb_open_buffer(
        std::slice::from_raw_parts(Data, Size),
        MdbFileFlags::MDB_NOFLAGS,
    ) {
        mdb_read_catalog(&mut mdb, MDB_TABLE);
        let mut j = 0;
        while j < mdb.num_catalog {
            let mut entry = mdb.catalog[j as usize].clone();
            if let Some(mut table) = mdb_read_table(&mut mdb, &mut entry) {
                mdb_read_columns(&mut mdb, &mut table);
                mdb_rewind_table(&mut table);
                while mdb_fetch_row(&mut mdb, &mut table) != 0 {}
                mdb_free_tabledef(table);
            }
            j += 1;
        }
        mdb_close(mdb);
    }
    0
}
