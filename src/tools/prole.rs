//! `prole` subcommand — dump an OLE column.
//!
//! Ported from `mdbtools/src/util/prole.c`.
//! C usage: `prole <file> <table.column> [sargs]`.

use std::ffi::CString;
use std::os::raw::{c_char, c_int, c_void};

use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
use crate::libmdb::table::*;
use crate::libmdb::data::*;
use crate::libmdb::sargs::*;
use crate::libmdb::dump::*;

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
    /// Column to dump, given as `table.column`
    pub table_column: String,
    /// Optional search argument: `column op value`
    pub sargs: Option<String>,
}

/// int main(int argc, char **argv)
pub fn run(args: Args) -> i32 {
    unsafe {
        // argv[0] for usage messages.
        let argv0 = CString::new("prole").unwrap();
        let c_database = CString::new(args.database.as_str()).unwrap();
        // table.column is modified in place by the C code (the dot is replaced
        // with NUL), so keep it in an owned mutable buffer.
        let mut c_tabcol: Vec<u8> = args.table_column.as_bytes().to_vec();
        c_tabcol.push(0);
        let c_sargs: Option<CString> =
            args.sargs.as_ref().map(|s| CString::new(s.as_str()).unwrap());

        let mdb: *mut MdbHandle;
        let table: *mut MdbTableDef;
        let dot: *mut c_char;
        let colname: *mut c_char;
        let tabname: *mut c_char;
        let mut sargname: *mut c_char = std::ptr::null_mut();

        mdb = mdb_open(c_database.as_ptr() as *mut c_char, MdbFileFlags::MDB_NOFLAGS);
        dot = libc::strchr(c_tabcol.as_mut_ptr() as *mut c_char, '.' as c_int);
        if let Some(ref s) = c_sargs {
            sargname = s.as_ptr() as *mut c_char;
        }

        if dot.is_null() {
            libc::fprintf(
                stderr_file(),
                b"Usage: %s <file> <table.column> [sarg]\n\0".as_ptr() as *const c_char,
                argv0.as_ptr(),
            );
            std::process::exit(1);
        }
        tabname = c_tabcol.as_mut_ptr() as *mut c_char;
        *dot = b'\0' as c_char;
        colname = dot.add(1);

        table = mdb_read_table_by_name(mdb, tabname, MDB_TABLE);

        if !table.is_null() {
            mdb_read_columns(table);
            dump_ole(table, colname, sargname);
            mdb_free_tabledef(table);
        }

        mdb_close(mdb);
        0
    }
}

/// void dump_ole(MdbTableDef *table, char *colname, char *sargname)
unsafe fn dump_ole(table: *mut MdbTableDef, colname: *mut c_char, sargname: *mut c_char) {
    let mut ole_data: [c_char; 200000] = [0; 200000];
    let mut len: c_int = 0;
    let mut sarg: MdbSarg = std::mem::zeroed();
    let sargcol: *mut c_char;
    let sargop: *mut c_char;
    let sargval: *mut c_char;

    mdb_bind_column_by_name(table, colname, ole_data.as_mut_ptr() as *mut c_void, &mut len);

    if !sargname.is_null() {
        sargcol = libc::strtok(sargname, b" \0".as_ptr() as *const c_char);
        sargop = libc::strtok(std::ptr::null_mut(), b" \0".as_ptr() as *const c_char);
        sargval = libc::strtok(std::ptr::null_mut(), b" \0".as_ptr() as *const c_char);
        libc::printf(
            b"col %s op %s val %s\n\0".as_ptr() as *const c_char,
            sargcol,
            sargop,
            sargval,
        );
        sarg.op = MDB_EQUAL; /* only support = for now, sorry */
        libc::strcpy(sarg.value.s.as_mut_ptr(), sargval);
        mdb_add_sarg_by_name(table, sargcol, &mut sarg);
    }

    mdb_rewind_table(table);
    while mdb_fetch_row(table) != 0 {
        mdb_buffer_dump(ole_data.as_ptr() as *const c_void, 0, len as usize);
        libc::printf(b"---\n\0".as_ptr() as *const c_char);
    }
}
