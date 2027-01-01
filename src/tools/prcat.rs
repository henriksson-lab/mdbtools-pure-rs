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

use crate::mdbtools::*;
use crate::safe::Db;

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

fn objtype_name(obj_type: i32) -> &'static str {
    match obj_type {
        MDB_FORM => "Form",
        MDB_TABLE => "Table",
        MDB_MACRO => "Macro",
        MDB_SYSTEM_TABLE => "System Table",
        MDB_REPORT => "Report",
        MDB_QUERY => "Query",
        MDB_LINKED_TABLE => "Linked Table",
        MDB_MODULE => "Module",
        MDB_RELATIONSHIP => "Relationship",
        MDB_UNKNOWN_09 => "Unknown 0x09",
        MDB_UNKNOWN_0A => "User Info",
        MDB_DATABASE_PROPERTY => "Database",
        _ => "Unknown",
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
    // atoi() (not a strict parse): garbage and missing args both yield 0, so
    // mirror that with a hand-rolled lenient parse for byte-identical output.
    let obj_type = match &args.objtype {
        Some(s) => c_atoi(s.as_bytes()),
        None => MDB_TABLE,
    };

    let mut db = match Db::open(&args.database) {
        Ok(db) => db,
        Err(e) => return super::util::report_error(e),
    };

    let Some(catalog) = db.read_catalog(obj_type) else {
        return 1;
    };

    for entry in &catalog {
        if obj_type == MDB_ANY || entry.object_type() == obj_type {
            outputln!(
                "Type: {:<12} Name: {:<48} Page: {:06x}",
                objtype_name(entry.object_type()),
                entry.name(),
                entry.page(),
            );
        }
    }

    0
}
