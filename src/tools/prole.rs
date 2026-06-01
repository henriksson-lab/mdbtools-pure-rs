//! `prole` subcommand — dump an OLE column.
//!
//! Ported from `mdbtools/src/util/prole.c`.
//! C usage: `prole <file> <table.column> [sargs]`.

use std::io::Write;

use crate::libmdb::data::*;
use crate::libmdb::dump::*;
use crate::libmdb::sargs::*;
use crate::mdbtools::*;
use crate::safe::Db;
use crate::tools::util::{cstr_copy, RawBuffer};

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Database file
    pub database: String,
    /// Column to dump, given as `table.column`
    pub table_column: String,
    /// Optional search argument: `column op value`
    pub sargs: Option<String>,
}

/// int main(int argc, char **argv)
pub fn run(args: Args) -> i32 {
    let Some((table_name, column_name)) = args.table_column.split_once('.') else {
        // C: fprintf(stderr, "Usage: %s <file> <table.column> [sarg]\n", argv[0]);
        eprintln!("Usage: prole <file> <table.column> [sarg]");
        std::process::exit(1);
    };

    let mut db = match Db::open(&args.database) {
        Ok(db) => db,
        Err(_) => return 1,
    };
    let Some(table) = db.read_table(table_name) else {
        return 0;
    };

    let mdb_raw = table.as_raw_handle();
    let table_raw = table.as_raw();
    // SAFETY: `mdb_raw`/`table_raw` are the live, disjoint handle and table-def
    // owned by `table`.
    dump_ole(
        unsafe { &mut *mdb_raw },
        unsafe { &mut *table_raw },
        column_name.as_bytes(),
        args.sargs.as_deref().map(str::as_bytes),
    );
    0
}

/// void dump_ole(MdbTableDef *table, char *colname, char *sargname)
fn dump_ole(
    mdb: &mut MdbHandle,
    table: &mut MdbTableDef,
    colname: &[u8],
    sargname: Option<&[u8]>,
) {
    let mut ole_data = RawBuffer::new(200000);
    let mut sarg = MdbSarg::default();

    // SAFETY: `ole_data` outlives the fetch loop, keeping the bound buffer alive
    // while the raw layer aliases it.
    unsafe {
        ole_data.bind_by_bytes(table, colname, None);
    }

    if let Some(sargname) = sargname {
        let mut parts = sargname.split(|&b| b == b' ').filter(|p| !p.is_empty());
        let sargcol = parts.next().unwrap_or_default();
        let sargop = parts.next().unwrap_or_default();
        let sargval = parts.next().unwrap_or_default();
        // C: printf("col %s op %s val %s\n", sargcol, sargop, sargval);
        {
            let stdout = std::io::stdout();
            let mut stdout = stdout.lock();
            let _ = stdout.write_all(b"col ");
            let _ = stdout.write_all(sargcol);
            let _ = stdout.write_all(b" op ");
            let _ = stdout.write_all(sargop);
            let _ = stdout.write_all(b" val ");
            let _ = stdout.write_all(sargval);
            let _ = stdout.write_all(b"\n");
        }

        sarg.op = MDB_EQUAL; /* only support = for now, sorry */
        sarg.value = MdbValue::Text(sargval.to_vec());
        mdb_add_sarg_by_name_bytes(table, sargcol, &mut sarg);
    }

    mdb_rewind_table(table);
    let mut out = std::io::stdout().lock();
    // SAFETY: `mdb`/`table` are live; the bound `ole_data` buffer stays valid.
    while { mdb_fetch_row(mdb, table) } != 0 {
        let len = ole_data.bound_len() as usize;
        mdb_buffer_dump(&mut out, &ole_data.as_bytes()[..len], 0, len);
        let _ = out.write_all(b"---\n");
    }
}
