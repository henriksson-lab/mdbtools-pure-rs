//! `prcat` subcommand — dump the object catalog.
//!
//! Ported from the original `prcat.c`:
//!
//! ```c
//! main(argc, argv):
//!   if (argc<2 || argc>3) usage; exit(1)
//!   mdb = mdb_open(argv[1], MDB_NOFLAGS);
//!   mdb_dump_catalog(mdb, (argc>2) ? atoi(argv[2]) : MDB_TABLE);
//!   mdb_close(mdb); return 0;
//! ```
//!
//! Positionals: `<database> [objtype]` (objtype is an integer; `-1` for all).
//! clap enforces the original `argc` bounds (1 or 2 positionals).

use std::ffi::CString;
use std::os::raw::c_char;

use crate::mdbtools::*;
use crate::libmdb::file::*;
use crate::libmdb::catalog::*;

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Database file
    pub database: String,
    /// Object type (use -1 for all); defaults to MDB_TABLE
    #[arg(allow_hyphen_values = true)]
    pub objtype: Option<String>,
}

pub fn run(args: Args) -> i32 {
    let db = CString::new(args.database).unwrap();
    // atoi() (not a strict parse): garbage and missing args both yield 0, so
    // keep libc::atoi to stay byte-identical to the C tool.
    let obj_type = match &args.objtype {
        Some(s) => {
            let cs = CString::new(s.as_str()).unwrap();
            unsafe { libc::atoi(cs.as_ptr()) }
        }
        None => MDB_TABLE,
    };

    unsafe {
        let mdb = mdb_open(db.as_ptr() as *mut c_char, MdbFileFlags::MDB_NOFLAGS);
        mdb_dump_catalog(mdb, obj_type);
        mdb_close(mdb);
    }

    0
}
