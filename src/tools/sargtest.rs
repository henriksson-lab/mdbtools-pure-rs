//! `sargtest` subcommand — search-argument test harness.
//!
//! Ported from `mdbtools/src/util/sargtest.c`. The C `main()` ignores argv
//! entirely and hardcodes `Northwind.mdb` / `Orders` with a fixed sarg on the
//! `ShipName` column. We accept optional positionals to preserve the CLI shape,
//! but (faithfully) ignore them.

use std::os::raw::{c_char, c_int, c_uint, c_void};

use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
use crate::libmdb::table::*;
use crate::libmdb::data::*;
use crate::libmdb::sargs::*;

const TABLE_NAME: &[u8] = b"Orders\0";
const MDB_FILE: &[u8] = b"Northwind.mdb\0";
const DELIMETER: &[u8] = b"\t\0";

unsafe fn stderr_file() -> *mut libc::FILE {
    extern "C" {
        static mut stderr: *mut libc::FILE;
    }
    stderr
}
unsafe fn stdout_file() -> *mut libc::FILE {
    extern "C" {
        static mut stdout: *mut libc::FILE;
    }
    stdout
}

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Ignored: the C harness hardcodes `Northwind.mdb` / `Orders`.
    #[arg(trailing_var_arg = true)]
    pub ignored: Vec<String>,
}

/// main(int argc, char **argv)
pub fn run(_args: Args) -> i32 {
    unsafe {
        // (argc/argv are unused in the original main.)
        let mdb: *mut MdbHandle;
        let table: *mut MdbTableDef;

        mdb = mdb_open(MDB_FILE.as_ptr() as *const c_char as *mut c_char, MdbFileFlags::MDB_NOFLAGS);
        if mdb.is_null() {
            std::process::exit(1);
        }

        table = mdb_read_table_by_name(mdb, TABLE_NAME.as_ptr() as *mut gchar, MDB_TABLE);

        if !table.is_null() {
            print_table(table);
            mdb_free_tabledef(table);
        }

        mdb_close(mdb);
        0
    }
}

/// void print_table(MdbTableDef *table)
unsafe fn print_table(table: *mut MdbTableDef) {
    let mut j: c_uint;
    /* doesn't handle tables > 256 columns.  Can that happen? */
    let mut bound_values: [*mut c_char; 256] = [std::ptr::null_mut(); 256];
    let mut col: *mut MdbColumn;
    let mut sarg: MdbSarg = std::mem::zeroed();
    let mut ret: c_int;

    mdb_read_columns(table);

    sarg.op = MDB_EQUAL;
    // sarg.value.i = 11070;
    libc::strcpy(
        sarg.value.s.as_mut_ptr(),
        b"Reggiani Caseifici\0".as_ptr() as *const c_char,
    );
    mdb_add_sarg_by_name(table, b"ShipName\0".as_ptr() as *mut c_char, &mut sarg);

    mdb_rewind_table(table);

    j = 0;
    while j < (*table).num_cols {
        bound_values[j as usize] = libc::malloc(MDB_BIND_SIZE) as *mut c_char;
        *bound_values[j as usize].add(0) = b'\0' as c_char;
        ret = mdb_bind_column(
            table,
            (j + 1) as c_int,
            bound_values[j as usize] as *mut c_void,
            std::ptr::null_mut(),
        );
        if ret == -1 {
            libc::fprintf(
                stderr_file(),
                b"Failed to bind column %d\n\0".as_ptr() as *const c_char,
                (j + 1) as c_int,
            );
            std::process::exit(1);
        }
        j += 1;
    }

    /* print header */
    col = g_ptr_array_index((*table).columns, 0) as *mut MdbColumn;
    libc::fprintf(
        stdout_file(),
        b"%s\0".as_ptr() as *const c_char,
        (*col).name.as_ptr(),
    );
    j = 1;
    while j < (*table).num_cols {
        col = g_ptr_array_index((*table).columns, j as usize) as *mut MdbColumn;
        libc::fprintf(
            stdout_file(),
            b"%s%s\0".as_ptr() as *const c_char,
            DELIMETER.as_ptr() as *const c_char,
            (*col).name.as_ptr(),
        );
        j += 1;
    }
    libc::fprintf(stdout_file(), b"\n\0".as_ptr() as *const c_char);

    /* print each row */
    while mdb_fetch_row(table) != 0 {
        libc::fprintf(
            stdout_file(),
            b"%s\0".as_ptr() as *const c_char,
            bound_values[0],
        );
        j = 1;
        while j < (*table).num_cols {
            libc::fprintf(
                stdout_file(),
                b"%s%s\0".as_ptr() as *const c_char,
                DELIMETER.as_ptr() as *const c_char,
                bound_values[j as usize],
            );
            j += 1;
        }
        libc::fprintf(stdout_file(), b"\n\0".as_ptr() as *const c_char);
    }

    /* clean up */
    j = 0;
    while j < (*table).num_cols {
        libc::free(bound_values[j as usize] as *mut c_void);
        j += 1;
    }
}
