//! `prfreemap` subcommand — dump the global free-space map.
//!
//! Ported from the original `prfreemap.c`:
//!
//! ```c
//! main(argc, argv):
//!   if (argc<2) usage; exit(1)
//!   mdb = mdb_open(argv[1], MDB_NOFLAGS);
//!   mdb_read_pg(mdb, 1);
//!   mdb_find_row(&mut *mdb, 0, &row_start, &map_sz);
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
    let mut pgnum: i64 = 0;
    let mut row_start: i32 = 0;
    let mut map_sz: usize = 0;
    let mut coln = 1;

    let db = match Db::open(&args.database) {
        Ok(db) => db,
        Err(e) => return super::util::report_error(e),
    };
    let mut db = db;
    if db.read_page(1).is_err() {
        return 1;
    }
    let mdb = db.handle_mut();

    if mdb_find_row(mdb, 0, &mut row_start, &mut map_sz) != 0 || map_sz == 0 {
        return 1;
    }
    // Copy the usage map out of the page buffer: `mdb_map_find_next` reads into
    // `alt_pg_buf` (never the live `pg_buf` the map points into), but copying
    // lets us hold the handle mutably without aliasing the page buffer.
    let map_buf: Vec<u8> = mdb.pg_buf[row_start as usize..].to_vec();
    map_sz -= 1;
    /*
     * trim the end of a type 0 map
     */
    if map_buf[0] == 0 {
        while map_sz > 0 && map_buf[map_sz] == 0xff {
            map_sz -= 1;
        }
    }

    loop {
        pgnum = mdb_map_find_next(mdb, &map_buf, map_sz as u32, pgnum as u32) as i64;
        if pgnum <= 0 {
            break;
        }
        // C: printf("%6lu ", pgnum) -> right-justified decimal, min width 6.
        output!("{:>6} ", pgnum);
        if coln == 10 {
            outputln!();
            coln = 0;
        }
        coln += 1;
    }
    if coln != 1 {
        outputln!();
    }

    0
}
