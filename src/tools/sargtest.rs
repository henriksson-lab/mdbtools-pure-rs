//! `sargtest` subcommand — search-argument test harness.
//!
//! Ported from `mdbtools/src/util/sargtest.c`. The C `main()` ignores argv
//! entirely and hardcodes `Northwind.mdb` / `Orders` with a fixed sarg on the
//! `ShipName` column. We accept optional positionals to preserve the CLI shape,
//! but (faithfully) ignore them.

use std::ffi::CStr;
use std::io::Write;
use std::os::raw::{c_char, c_int, c_void};

use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
use crate::libmdb::table::*;
use crate::libmdb::data::*;
use crate::libmdb::sargs::*;

const TABLE_NAME: &std::ffi::CStr = c"Orders";
const MDB_FILE: &std::ffi::CStr = c"Northwind.mdb";
const DELIMETER: &[u8] = b"\t";

/// strcpy(dst, src): copy src bytes including the NUL terminator into dst.
/// `dst` must have at least `src.len() + 1` bytes of capacity.
fn cstr_cpy(dst: &mut [c_char], src: &[u8]) {
    let n = src.len();
    // SAFETY of caller: dst capacity. Inside body we just do slice-ops on
    // i8/u8 of the same width via byte cast.
    for (i, &b) in src.iter().enumerate() {
        dst[i] = b as c_char;
    }
    dst[n] = 0;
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
    let mut sarg: MdbSarg = std::mem::zeroed();

    mdb_read_columns(table);

    sarg.op = MDB_EQUAL;
    // sarg.value.i = 11070;
    cstr_cpy(&mut sarg.value.s, b"Reggiani Caseifici");
    mdb_add_sarg_by_name(table, c"ShipName".as_ptr() as *mut c_char, &mut sarg);

    mdb_rewind_table(table);

    // Bind a g_malloc'd buffer per column. The pointer is handed to and
    // retained by mdb_bind_column across the fetch loop (FFI-owned during
    // fetch), so it stays a malloc/free pair via the same allocator the rest
    // of the library uses.
    let num_cols = (*table).num_cols;
    for j in 0..num_cols {
        let buf = g_malloc(MDB_BIND_SIZE) as *mut c_char;
        bound_values[j as usize] = buf;
        *buf = b'\0' as c_char;
        let ret = mdb_bind_column(
            table,
            (j + 1) as c_int,
            buf as *mut c_void,
            std::ptr::null_mut(),
        );
        if ret == -1 {
            // C: fprintf(stderr, "Failed to bind column {}", j+1);
            eprintln!("Failed to bind column {}", (j + 1) as c_int);
            std::process::exit(1);
        }
    }

    /* print header */
    let stdout = std::io::stdout();
    let mut stdout = stdout.lock();
    let columns = (*table).columns;
    let col0 = g_ptr_array_index(columns, 0) as *mut MdbColumn;
    let _ = stdout.write_all((*col0).name_bytes());
    for j in 1..num_cols {
        let col = g_ptr_array_index(columns, j as usize) as *mut MdbColumn;
        let _ = stdout.write_all(DELIMETER);
        let _ = stdout.write_all((*col).name_bytes());
    }
    let _ = stdout.write_all(b"\n");
    drop(stdout);

    /* print each row */
    while mdb_fetch_row(table) != 0 {
        let stdout = std::io::stdout();
        let mut stdout = stdout.lock();
        let _ = stdout.write_all(CStr::from_ptr(bound_values[0]).to_bytes());
        for j in 1..num_cols {
            let _ = stdout.write_all(DELIMETER);
            let _ = stdout.write_all(CStr::from_ptr(bound_values[j as usize]).to_bytes());
        }
        let _ = stdout.write_all(b"\n");
    }

    /* clean up */
    for j in 0..num_cols {
        g_free(bound_values[j as usize] as *mut c_void);
    }
}
