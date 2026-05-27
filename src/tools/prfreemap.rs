//! `prfreemap` subcommand — dump the global free-space map.
//!
//! Ported from the original `prfreemap.c`:
//!
//! ```c
//! main(argc, argv):
//!   if (argc<2) usage; exit(1)
//!   mdb = mdb_open(argv[1], MDB_NOFLAGS);
//!   mdb_read_pg(mdb, 1);
//!   mdb_find_row(mdb, 0, &row_start, &map_sz);
//!   map_buf = &mdb->pg_buf[row_start];
//!   map_sz--;
//!   if (map_buf[0]==0) while (map_buf[map_sz]==0xff) map_sz--;
//!   while ((pgnum = mdb_map_find_next(mdb, map_buf, map_sz, pgnum))>0) {
//!     printf("%6lu ", pgnum);
//!     if (coln==10) { printf("\n"); coln=0; }
//!     coln++;
//!   }
//!   if (coln!=1) printf("\n");
//!   mdb_close(mdb); return 0;
//! ```
//!
//! Positional: `<database>` only (the original C `main` takes just `<file>`).

use std::ffi::CString;
use std::os::raw::{c_char, c_int, c_uchar, c_long, c_uint};

use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
use crate::libmdb::data::*;
use crate::libmdb::map::*;

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Database file
    pub database: String,
}

pub fn run(args: Args) -> i32 {
    unsafe {
        let db = CString::new(args.database).unwrap();

        let mut pgnum: c_long = 0;
        let mut row_start: c_int = 0;
        let mut map_sz: usize = 0;
        let mut coln = 1;
        let map_buf: *mut c_uchar;

        let mdb = mdb_open(db.as_ptr() as *mut c_char, MdbFileFlags::MDB_NOFLAGS);

        mdb_read_pg(mdb, 1);
        mdb_find_row(mdb, 0, &mut row_start, &mut map_sz);
        map_buf = (*mdb).pg_buf.as_mut_ptr().add(row_start as usize);
        map_sz -= 1;
        /*
         * trim the end of a type 0 map
         */
        if *map_buf.add(0) == 0 {
            while *map_buf.add(map_sz) == 0xff {
                map_sz -= 1;
            }
        }

        loop {
            pgnum = mdb_map_find_next(mdb, map_buf, map_sz as c_uint, pgnum as guint32) as c_long;
            if pgnum <= 0 {
                break;
            }
            libc::printf(b"%6lu \0".as_ptr() as *const c_char, pgnum as std::os::raw::c_ulong);
            if coln == 10 {
                libc::printf(b"\n\0".as_ptr() as *const c_char);
                coln = 0;
            }
            coln += 1;
        }
        if coln != 1 {
            libc::printf(b"\n\0".as_ptr() as *const c_char);
        }

        mdb_close(mdb);

        0
    }
}
