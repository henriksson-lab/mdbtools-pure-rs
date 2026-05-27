//! `prdata` subcommand — dump a table's row data.
//!
//! Ported from the original `prdata.c`:
//!
//! ```c
//! main(argc, argv):
//!   if (argc<2) usage; exit(1)
//!   mdb = mdb_open(argv[1], MDB_NOFLAGS);
//!   table = mdb_read_table_by_name(mdb, argv[2], MDB_TABLE);
//!   if (table) { mdb_read_columns(table); mdb_data_dump(table);
//!                mdb_free_tabledef(table); }
//!   mdb_close(mdb); return 0;
//! ```
//!
//! Positionals: `<database> <table>`. The C usage check (`argc<2`) is laxer
//! than the actual usage (it dereferences `argv[2]`), so we require both.

use std::ffi::CString;
use std::os::raw::c_char;

use crate::mdbtools::*;
use crate::libmdb::file::*;
use crate::libmdb::table::*;
use crate::libmdb::data::*;

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Database file
    pub database: String,
    /// Table name
    pub table: String,
}

pub fn run(args: Args) -> i32 {
    unsafe {
        let db = CString::new(args.database).unwrap();
        let tbl = CString::new(args.table).unwrap();

        let mdb = mdb_open(db.as_ptr() as *mut c_char, MdbFileFlags::MDB_NOFLAGS);

        let table = mdb_read_table_by_name(mdb, tbl.as_ptr() as *mut c_char, MDB_TABLE);
        if !table.is_null() {
            mdb_read_columns(table);
            mdb_data_dump(table);
            mdb_free_tabledef(table);
        }

        mdb_close(mdb);

        0
    }
}
