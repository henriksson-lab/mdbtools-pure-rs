//! `updrow` subcommand — update-row test harness.
//!
//! Ported from `mdbtools/src/util/updrow.c`.
//! C usage: `updrow <file> <table> <sargs> <updstr>`.

use std::ffi::CString;
use std::os::raw::{c_char, c_int, c_uint, c_void};

use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
use crate::libmdb::table::*;
use crate::libmdb::data::*;
use crate::libmdb::index::*;
use crate::libmdb::write::*;

unsafe fn stderr_file() -> *mut libc::FILE {
    extern "C" {
        static mut stderr: *mut libc::FILE;
    }
    stderr
}

/// `static MdbSargNode sarg;` inside read_to_row() in the C source.
/// Promoted to a module-level mutable static to match the "static" lifetime
/// (its address is stored into `table->sarg_tree`).
static mut SARG: MdbSargNode = MdbSargNode {
    op: 0,
    col: std::ptr::null_mut(),
    val_type: 0,
    value: MdbAny { i: 0 },
    parent: std::ptr::null_mut(),
    left: std::ptr::null_mut(),
    right: std::ptr::null_mut(),
};

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Database file (opened writable)
    pub database: String,
    /// Table name
    pub table: String,
    /// Search argument: `column op value`
    pub sargs: String,
    /// Update string: `column=value`
    pub updstr: String,
}

/// int main(int argc, char **argv)
pub fn run(args: Args) -> i32 {
    unsafe {
        let c_database = CString::new(args.database.as_str()).unwrap();
        let c_table = CString::new(args.table.as_str()).unwrap();
        // sargs is modified in place by strtok, so use an owned mutable buffer.
        let mut c_sargs: Vec<u8> = args.sargs.as_bytes().to_vec();
        c_sargs.push(0);
        let c_updstr_src = CString::new(args.updstr.as_str()).unwrap();

        let mdb: *mut MdbHandle;
        let table: *mut MdbTableDef;
        let colname: *mut c_char;
        let tabname: *mut c_char;
        let colval: *mut c_char;
        let colnum: c_int;
        let sargname: *mut c_char;
        let updstr: *mut c_char;
        let mut data: [c_char; 255] = [0; 255];
        let mut len: c_int = 0;

        mdb = mdb_open(c_database.as_ptr() as *mut c_char, MdbFileFlags::MDB_WRITABLE);
        tabname = c_table.as_ptr() as *mut c_char;
        sargname = c_sargs.as_mut_ptr() as *mut c_char;
        updstr = g_strdup(c_updstr_src.as_ptr());

        table = mdb_read_table_by_name(mdb, tabname, MDB_TABLE);

        if !table.is_null() {
            mdb_read_columns(table);
            mdb_read_indices(table);
            libc::printf(b"updstr %s\n\0".as_ptr() as *const c_char, updstr);
            colname = libc::strtok(updstr, b"=\0".as_ptr() as *const c_char);
            colval = libc::strtok(std::ptr::null_mut(), b"=\0".as_ptr() as *const c_char);
            colnum = mdb_bind_column_by_name(table, colname, data.as_mut_ptr() as *mut c_void, &mut len);
            libc::printf(b"column %d\n\0".as_ptr() as *const c_char, colnum);
            read_to_row(table, sargname);
            libc::printf(
                b"current value of %s is %s, changing to %s\n\0".as_ptr() as *const c_char,
                colname,
                data.as_ptr(),
                colval,
            );
            len = libc::strlen(colval) as c_int;
            libc::strcpy(data.as_mut_ptr(), colval);
            mdb_update_row(table);
            mdb_free_tabledef(table);
        }

        mdb_close(mdb);
        0
    }
}

/// void read_to_row(MdbTableDef *table, char *sargname)
unsafe fn read_to_row(table: *mut MdbTableDef, sargname: *mut c_char) {
    let sargcol: *mut c_char;
    let sargop: *mut c_char;
    let sargval: *mut c_char;
    let mut i: c_uint;
    let mut col: *mut MdbColumn;

    if !sargname.is_null() {
        sargcol = libc::strtok(sargname, b" \0".as_ptr() as *const c_char);
        i = 0;
        while i < (*table).num_cols {
            col = g_ptr_array_index((*table).columns, i as usize) as *mut MdbColumn;
            if libc::strcasecmp((*col).name.as_ptr(), sargcol) == 0 {
                SARG.col = col;
                break;
            }
            i += 1;
        }

        sargop = libc::strtok(std::ptr::null_mut(), b" \0".as_ptr() as *const c_char);
        sargval = libc::strtok(std::ptr::null_mut(), b" \0".as_ptr() as *const c_char);
        libc::printf(
            b"col %s op %s val %s\n\0".as_ptr() as *const c_char,
            sargcol,
            sargop,
            sargval,
        );
        SARG.op = MDB_EQUAL; /* only support = for now, sorry */
        SARG.value.i = libc::atoi(sargval);
        (*table).sarg_tree = std::ptr::addr_of_mut!(SARG);

        // mdb_add_sarg_by_name(table, sargcol, &sarg);
    }

    mdb_rewind_table(table);
    while mdb_fetch_row(table) != 0 {
        libc::printf(
            b"row found at page %d row %d\n\0".as_ptr() as *const c_char,
            (*table).cur_phys_pg,
            (*table).cur_row,
        );
        return;
    }
}
