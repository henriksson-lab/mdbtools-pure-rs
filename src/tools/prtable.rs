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
            return 1;
        }
    };

    let mut db = match Db::open(&args.database) {
        Ok(db) => db,
        Err(e) => return super::util::report_error(e),
    };

    if db.read_catalog(MDB_TABLE).is_none() {
        return 1;
    }
    let mdb = db.handle_mut();
    let Some(i) = mdb
        .catalog
        .iter()
        .position(|e| e.object_type == MDB_TABLE && e.name_bytes() == table.as_bytes())
    else {
        eprintln!("No table named {table} found.");
        return 1;
    };
    let mut entry = std::mem::take(&mut mdb.catalog[i]);
    let mut out = super::util::CheckedWriter::new(std::io::stdout().lock());
    let result = mdb_table_dump(mdb, &mut entry, &mut out);
    mdb.catalog[i] = entry;
    if let Err(err) = result {
        eprintln!("Cannot dump table: {err}");
        return 1;
    }
    if let Err(e) = result {
        eprintln!("{e}");
        return 1;
    }
    out.status().max(i32::from(mdb.read_error.is_some()))
}
