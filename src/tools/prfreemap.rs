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

use std::os::raw::{c_int, c_long, c_uchar, c_uint};

use crate::libmdb::data::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::map::*;
use crate::safe::Db;

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Database file
    pub database: String,
}

pub fn run(args: Args) -> i32 {
    unsafe {
        let mut pgnum: c_long = 0;
        let mut row_start: c_int = 0;
        let mut map_sz: usize = 0;
        let mut coln = 1;
        let map_buf: *mut c_uchar;

        let db = match Db::open(&args.database) {
            Ok(db) => db,
            Err(_) => return 1,
        };
        let mut db = db;
        if db.read_page(1).is_err() {
            return 1;
        }
        let mdb = db.as_raw();

        mdb_find_row(mdb, 0, &mut row_start, &mut map_sz);
        map_buf = db.page_buffer().as_ptr().add(row_start as usize) as *mut c_uchar;
        map_sz -= 1;
        /*
         * trim the end of a type 0 map
         */
        if *map_buf == 0 {
            while *map_buf.add(map_sz) == 0xff {
                map_sz -= 1;
            }
        }

        loop {
            pgnum = mdb_map_find_next(mdb, map_buf, map_sz as c_uint, pgnum as guint32) as c_long;
            if pgnum <= 0 {
                break;
            }
            // C: printf("%6lu ", pgnum) -> right-justified decimal, min width 6.
            print!("{:>6} ", pgnum);
            if coln == 10 {
                println!();
                coln = 0;
            }
            coln += 1;
        }
        if coln != 1 {
            println!();
        }

        0
    }
}
