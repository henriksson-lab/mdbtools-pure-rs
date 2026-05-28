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

        let mdb = mdb_open(c_database.as_ptr() as *mut c_char, MdbFileFlags::MDB_NOFLAGS);
        let dot = libc::strchr(c_tabcol.as_mut_ptr() as *mut c_char, '.' as c_int);
        let sargname = match &c_sargs {
            Some(s) => s.as_ptr() as *mut c_char,
            None => std::ptr::null_mut(),
        };

        if dot.is_null() {
            libc::fprintf(
                stderr_file(),
                c"Usage: %s <file> <table.column> [sarg]\n".as_ptr(),
                argv0.as_ptr(),
            );
            std::process::exit(1);
        }
        let tabname = c_tabcol.as_mut_ptr() as *mut c_char;
        *dot = b'\0' as c_char;
        let colname = dot.add(1);

        let table = mdb_read_table_by_name(mdb, tabname, MDB_TABLE);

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

    mdb_bind_column_by_name(table, colname, ole_data.as_mut_ptr() as *mut c_void, &mut len);

    if !sargname.is_null() {
        let sargcol = libc::strtok(sargname, c" ".as_ptr());
        let sargop = libc::strtok(std::ptr::null_mut(), c" ".as_ptr());
        let sargval = libc::strtok(std::ptr::null_mut(), c" ".as_ptr());
        libc::printf(c"col %s op %s val %s\n".as_ptr(), sargcol, sargop, sargval);
        sarg.op = MDB_EQUAL; /* only support = for now, sorry */
        libc::strcpy(sarg.value.s.as_mut_ptr(), sargval);
        mdb_add_sarg_by_name(table, sargcol, &mut sarg);
    }

    mdb_rewind_table(table);
    while mdb_fetch_row(table) != 0 {
        mdb_buffer_dump(ole_data.as_ptr() as *const c_void, 0, len as usize);
        libc::printf(c"---\n".as_ptr());
    }
}
