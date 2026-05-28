//! `prtable` subcommand — dump a table definition.
//!
//! Ported from `mdbtools/src/util/prtable.c`.
//! C usage: `prtable <file> <table>`.

use crate::libmdb::table::*;
use crate::mdbtools::*;
use crate::safe::Db;

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Database file
    pub database: String,
    /// Table name to dump
    pub table: Option<String>,
}

/// int main(int argc, char **argv)
pub fn run(args: Args) -> i32 {
    // C requires argc>=3, i.e. both <file> and <table>; otherwise it prints
    // the usage and exits 1.
    let table = match args.table {
        Some(t) => t,
        None => {
            eprintln!("Usage: prtable <file> <table>");
            std::process::exit(1);
        }
    };

    let mut db = match Db::open(&args.database) {
        Ok(db) => db,
        Err(_) => return 1,
    };

    let Some(catalog) = db.read_catalog(MDB_TABLE) else {
        return 1;
    };

    let mut found = 0;
    let mut out = std::io::stdout().lock();
    for entry in catalog.iter() {
        if entry.object_type() == MDB_TABLE && entry.name() == table {
            unsafe { mdb_table_dump(entry.as_raw(), &mut out) };
            found += 1;
        }
    }
    drop(out);

    if found == 0 {
        // C: fprintf(stderr, "No table named %s found.\n", c_table);
        eprintln!("No table named {} found.", table);
    }
    0
}
