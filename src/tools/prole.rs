//! `prole` subcommand — dump an OLE column.
//!
//! Ported from `mdbtools/src/util/prole.c`.
//! C usage: `prole <file> <table.column> [sargs]`.

use std::ffi::{CStr, CString};
use std::io::Write;
use std::os::raw::{c_char, c_int, c_void};

use crate::libmdb::data::*;
use crate::libmdb::dump::*;
use crate::libmdb::sargs::*;
use crate::mdbtools::*;
use crate::safe::Db;
use crate::tools::util::{cstr_bytes, cstr_bytes_or_null, cstr_copy, strtok_byte};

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

    let colname = CString::new(column_name).unwrap();
    // sargs is destructively tokenized; own a mutable buffer.
    let mut sargs_owned: Option<Vec<u8>> = args.sargs.as_ref().map(|s| {
        let mut v = s.as_bytes().to_vec();
        v.push(0);
        v
    });
    let sargname: *mut c_char = match sargs_owned.as_mut() {
        Some(v) => v.as_mut_ptr() as *mut c_char,
        None => std::ptr::null_mut(),
    };

    unsafe {
        dump_ole(table.as_raw(), colname.as_ptr() as *mut c_char, sargname);
    }
    0
}

/// void dump_ole(MdbTableDef *table, char *colname, char *sargname)
unsafe fn dump_ole(table: *mut MdbTableDef, colname: *mut c_char, sargname: *mut c_char) {
    let mut ole_data = vec![0 as c_char; 200000].into_boxed_slice();
    let mut len: c_int = 0;
    let mut sarg = MdbSarg::default();

    mdb_bind_column_by_name(
        table,
        colname,
        ole_data.as_mut_ptr() as *mut c_void,
        &mut len,
    );

    if !sargname.is_null() {
        let mut state: *mut c_char = sargname;
        let sargcol = strtok_byte(&mut state, b' ');
        let sargop = strtok_byte(&mut state, b' ');
        let sargval = strtok_byte(&mut state, b' ');
        // C: printf("col %s op %s val %s\n", sargcol, sargop, sargval);
        {
            let stdout = std::io::stdout();
            let mut stdout = stdout.lock();
            let _ = stdout.write_all(b"col ");
            let _ = stdout.write_all(cstr_bytes_or_null(sargcol));
            let _ = stdout.write_all(b" op ");
            let _ = stdout.write_all(cstr_bytes_or_null(sargop));
            let _ = stdout.write_all(b" val ");
            let _ = stdout.write_all(cstr_bytes_or_null(sargval));
            let _ = stdout.write_all(b"\n");
        }

        sarg.op = MDB_EQUAL; /* only support = for now, sorry */
        if !sargval.is_null() {
            cstr_copy(&mut sarg.value.s, cstr_bytes(sargval));
        }
        mdb_add_sarg_by_name(table, sargcol, &mut sarg);
    }

    mdb_rewind_table(table);
    let mut out = std::io::stdout().lock();
    while mdb_fetch_row(table) != 0 {
        mdb_buffer_dump(
            &mut out,
            ole_data.as_ptr() as *const c_void,
            0,
            len as usize,
        );
        let _ = out.write_all(b"---\n");
    }
}
