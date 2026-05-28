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

const TABLE_NAME: &std::ffi::CStr = c"Orders";
const MDB_FILE: &std::ffi::CStr = c"Northwind.mdb";
const DELIMETER: &std::ffi::CStr = c"\t";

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

        mdb = mdb_open(MDB_FILE.as_ptr() as *mut c_char, MdbFileFlags::MDB_NOFLAGS);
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
    /* doesn't handle tables > 256 columns.  Can that happen? */
    let mut bound_values: [*mut c_char; 256] = [std::ptr::null_mut(); 256];
    let mut col: *mut MdbColumn;
    let mut sarg: MdbSarg = std::mem::zeroed();

    mdb_read_columns(table);

    sarg.op = MDB_EQUAL;
    // sarg.value.i = 11070;
    libc::strcpy(sarg.value.s.as_mut_ptr(), c"Reggiani Caseifici".as_ptr());
    mdb_add_sarg_by_name(table, c"ShipName".as_ptr() as *mut c_char, &mut sarg);

    mdb_rewind_table(table);

    // Bind a malloc'd buffer per column. The pointer is handed to and retained
    // by mdb_bind_column across the fetch loop (FFI-owned during fetch), so it
    // stays a libc malloc/free pair rather than a Vec.
    for j in 0..(*table).num_cols {
        let buf = libc::malloc(MDB_BIND_SIZE) as *mut c_char;
        bound_values[j as usize] = buf;
        *buf = b'\0' as c_char;
        let ret = mdb_bind_column(
            table,
            (j + 1) as c_int,
            buf as *mut c_void,
            std::ptr::null_mut(),
        );
        if ret == -1 {
            libc::fprintf(
                stderr_file(),
                c"Failed to bind column %d\n".as_ptr(),
                (j + 1) as c_int,
            );
            std::process::exit(1);
        }
    }

    /* print header */
    col = g_ptr_array_index((*table).columns, 0) as *mut MdbColumn;
    libc::fprintf(stdout_file(), c"%s".as_ptr(), (*col).name.as_ptr());
    for j in 1..(*table).num_cols {
        col = g_ptr_array_index((*table).columns, j as usize) as *mut MdbColumn;
        libc::fprintf(
            stdout_file(),
            c"%s%s".as_ptr(),
            DELIMETER.as_ptr(),
            (*col).name.as_ptr(),
        );
    }
    libc::fprintf(stdout_file(), c"\n".as_ptr());

    /* print each row */
    while mdb_fetch_row(table) != 0 {
        libc::fprintf(stdout_file(), c"%s".as_ptr(), bound_values[0]);
        for j in 1..(*table).num_cols {
            libc::fprintf(
                stdout_file(),
                c"%s%s".as_ptr(),
                DELIMETER.as_ptr(),
                bound_values[j as usize],
            );
        }
        libc::fprintf(stdout_file(), c"\n".as_ptr());
    }

    /* clean up */
    for j in 0..(*table).num_cols {
        libc::free(bound_values[j as usize] as *mut c_void);
    }
}
