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

use crate::libmdb::catalog::*;
use crate::libmdb::file::*;
use crate::mdbtools::*;

/// Lenient C-style atoi: skip leading whitespace, accept optional sign, then
/// read decimal digits until non-digit. Garbage / missing args yield 0, matching
/// the original byte-identical behavior.
fn c_atoi(bytes: &[u8]) -> i32 {
    let mut i = 0usize;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let mut neg = false;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        neg = bytes[i] == b'-';
        i += 1;
    }
    let mut n: i32 = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        n = n.wrapping_mul(10).wrapping_add((bytes[i] - b'0') as i32);
        i += 1;
    }
    if neg {
        n.wrapping_neg()
    } else {
        n
    }
}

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
    // mirror that with a hand-rolled lenient parse for byte-identical output.
    let obj_type = match &args.objtype {
        Some(s) => c_atoi(s.as_bytes()),
        None => MDB_TABLE,
    };

    unsafe {
        let mdb = mdb_open(db.as_ptr() as *mut c_char, MdbFileFlags::MDB_NOFLAGS);
        let mut out = std::io::stdout().lock();
        mdb_dump_catalog(mdb, &mut out, obj_type);
        mdb_close(mdb);
    }

    0
}
