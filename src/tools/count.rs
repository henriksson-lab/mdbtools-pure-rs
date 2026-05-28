//! `count` subcommand — port of mdb-count.c
//!
//! Prints the number of records in a table.

use std::os::raw::{c_char, c_void};

use crate::libmdb::catalog::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
use crate::libmdb::table::*;
use crate::mdbtools::*;

/// `#define MDB_FULL_VERSION "@PACKAGE@ v@VERSION@"` -> "mdbtools v1.0.1"
const MDB_FULL_VERSION: &str = "mdbtools v1.0.1";

/// Pure-Rust replacement for `libc::strcasecmp(a, b) == 0`.
unsafe fn cstr_eq_ignore_ascii_case(a: *const c_char, b: *const c_char) -> bool {
    let mut i = 0usize;
    loop {
        let ca = *a.add(i) as u8;
        let cb = *b.add(i) as u8;
        if ca.to_ascii_lowercase() != cb.to_ascii_lowercase() {
            return false;
        }
        if ca == 0 {
            return true;
        }
        i += 1;
    }
}

/// Copy a NUL-terminated C string into a Rust String (lossy).
unsafe fn cstr_to_string(p: *const c_char) -> String {
    std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
}

// `mdb-count` has a long-only `--version` flag (no short). clap reserves
// `-V`/`--version`, so disable clap's built-in version flag and define the
// real (long-only) one.
#[derive(clap::Args, Debug)]
#[command(disable_version_flag = true)]
pub struct Args {
    /// Show mdbtools version and exit
    #[arg(long = "version")]
    version: bool,

    /// MDB database file
    #[arg(value_name = "file")]
    file: Option<String>,

    /// Table name
    #[arg(value_name = "table")]
    table: Option<String>,
}

pub fn run(args: Args) -> i32 {
    unsafe {
        // C `print_mdbver`: argc > 1 means any positional was given.
        if args.version {
            println!("{}", MDB_FULL_VERSION);
            let extra = args.file.is_some() || args.table.is_some();
            std::process::exit(extra as i32);
        }

        // C requires argc == 3 (program + file + table).
        let (Some(file), Some(table_arg)) = (args.file, args.table) else {
            eprint!("Wrong number of arguments.\n\n");
            return 1;
        };

        let file_c = std::ffi::CString::new(file).unwrap();

        // g_locale_to_utf8 of the table argument. We standardize on UTF-8
        // (no setlocale calls needed).
        let table_c = std::ffi::CString::new(table_arg).unwrap();
        let mut error: *mut GError = std::ptr::null_mut();
        let table_name = g_locale_to_utf8(
            table_c.as_ptr() as *mut c_char,
            usize::MAX,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut error,
        );
        if table_name.is_null() {
            let msg = cstr_to_string((*error).message);
            eprintln!("Error converting table argument: {}", msg);
            return 1;
        }

        // open db and try to read table:
        let mdb = mdb_open(file_c.as_ptr() as *mut c_char, MdbFileFlags::MDB_NOFLAGS);
        if mdb.is_null() {
            return 1;
        }
        if mdb_read_catalog(mdb, MDB_TABLE).is_null() {
            return 1;
        }

        let mut found = 0;
        let num_catalog = (*mdb).num_catalog;
        let catalog = (*mdb).catalog;
        for i in 0..num_catalog {
            let entry =
                g_ptr_array_index(catalog, i as usize) as *mut MdbCatalogEntry;
            let entry_ref: &MdbCatalogEntry = &*entry;
            if entry_ref.object_type == MDB_TABLE
                && cstr_eq_ignore_ascii_case(entry_ref.object_name.as_ptr(), table_name)
            {
                let table = mdb_read_table(entry);
                let table_ref: &MdbTableDef = &*table;
                println!("{}", table_ref.num_rows);
                found = 1;
                break;
            }
        }

        // check was found:
        if found == 0 {
            let name = cstr_to_string(table_name);
            eprintln!(
                "No table named {} found (among {} tables in file).",
                name,
                num_catalog
            );
            // Free allocated table_name before returning.
            g_free(table_name as *mut c_void);
            return 1;
        }

        g_free(table_name as *mut c_void);
        mdb_close(mdb);
        0
    }
}
