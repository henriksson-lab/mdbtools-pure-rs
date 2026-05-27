//! `prdump` subcommand — hex-dump a range of bytes from a page (to stderr).
//!
//! Ported from the original `prdump.c`:
//!
//! ```c
//! main(argc, argv):
//!   if (argc<4) usage; exit(1)
//!   mdb = mdb_open(argv[1], MDB_NOFLAGS);
//!   mdb_read_catalog(mdb, MDB_TABLE);
//!   sscanf(argv[2], "%d", &page);
//!   sscanf(argv[3], "%d", &start);
//!   sscanf(argv[4], "%d", &stop);
//!   mdb_read_pg(mdb, page);
//!   for (j=start; j<stop; j++)
//!     fprintf(stderr, "%4x %4x %c\n", j, mdb->pg_buf[j], mdb->pg_buf[j]);
//!   mdb_close(mdb); return 0;
//! ```
//!
//! Positionals: `<database> <page> <start> <stop>`. The page/start/stop fields
//! are parsed with C `sscanf("%d")` to match the original byte-for-byte.

use std::ffi::CString;
use std::os::raw::{c_char, c_int};

use crate::mdbtools::*;
use crate::libmdb::file::*;
use crate::libmdb::catalog::*;

unsafe fn stderr_file() -> *mut libc::FILE {
    extern "C" {
        static mut stderr: *mut libc::FILE;
    }
    stderr
}

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Database file
    pub database: String,
    /// Page number
    #[arg(allow_hyphen_values = true)]
    pub page: String,
    /// Start byte offset
    #[arg(allow_hyphen_values = true)]
    pub start: String,
    /// Stop byte offset (exclusive)
    #[arg(allow_hyphen_values = true)]
    pub stop: String,
}

pub fn run(args: Args) -> i32 {
    unsafe {
        let db = CString::new(args.database).unwrap();
        let page_s = CString::new(args.page).unwrap();
        let start_s = CString::new(args.start).unwrap();
        let stop_s = CString::new(args.stop).unwrap();

        let mut page: c_int = 0;
        let mut start: c_int = 0;
        let mut stop: c_int = 0;

        let mdb = mdb_open(db.as_ptr() as *mut c_char, MdbFileFlags::MDB_NOFLAGS);

        mdb_read_catalog(mdb, MDB_TABLE);

        libc::sscanf(page_s.as_ptr(), b"%d\0".as_ptr() as *const c_char, &mut page as *mut c_int);
        libc::sscanf(start_s.as_ptr(), b"%d\0".as_ptr() as *const c_char, &mut start as *mut c_int);
        libc::sscanf(stop_s.as_ptr(), b"%d\0".as_ptr() as *const c_char, &mut stop as *mut c_int);

        mdb_read_pg(mdb, page as std::os::raw::c_ulong);

        let mut j = start;
        while j < stop {
            libc::fprintf(
                stderr_file(),
                b"%4x %4x %c\n\0".as_ptr() as *const c_char,
                j,
                (*mdb).pg_buf[j as usize] as c_int,
                (*mdb).pg_buf[j as usize] as c_int,
            );
            j += 1;
        }

        mdb_close(mdb);

        0
    }
}
