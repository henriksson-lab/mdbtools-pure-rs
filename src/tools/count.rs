//! `count` subcommand — port of mdb-count.c
//!
//! Prints the number of records in a table.

use std::os::raw::{c_char, c_int, c_uint};

use crate::libmdb::catalog::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
use crate::libmdb::table::*;
use crate::mdbtools::*;

/// `#define MDB_FULL_VERSION "@PACKAGE@ v@VERSION@"` -> "mdbtools v1.0.1"
const MDB_FULL_VERSION: &[u8] = b"mdbtools v1.0.1\0";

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
            libc::fprintf(
                stdout_file(),
                b"%s\n\0".as_ptr() as *const c_char,
                MDB_FULL_VERSION.as_ptr() as *const c_char,
            );
            let extra = args.file.is_some() || args.table.is_some();
            std::process::exit(extra as i32);
        }

        // C requires argc == 3 (program + file + table).
        let (file, table_arg) = match (args.file, args.table) {
            (Some(f), Some(t)) => (f, t),
            _ => {
                libc::fputs(
                    b"Wrong number of arguments.\n\n\0".as_ptr() as *const c_char,
                    stderr_file(),
                );
                return 1;
            }
        };

        let file_c = std::ffi::CString::new(file).unwrap();

        // g_locale_to_utf8 of the table argument (bracketed by setlocale).
        let locale = libc::setlocale(libc::LC_CTYPE, b"\0".as_ptr() as *const c_char);
        let table_c = std::ffi::CString::new(table_arg).unwrap();
        let mut error: *mut GError = std::ptr::null_mut();
        let table_name = g_locale_to_utf8(
            table_c.as_ptr() as *mut c_char,
            usize::MAX,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut error,
        );
        libc::setlocale(libc::LC_CTYPE, locale);
        if table_name.is_null() {
            libc::fprintf(
                stderr_file(),
                b"Error converting table argument: %s\n\0".as_ptr() as *const c_char,
                (*error).message,
            );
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
        let mut i: c_uint = 0;
        while i < (*mdb).num_catalog {
            let entry =
                g_ptr_array_index((*mdb).catalog, i as usize) as *mut MdbCatalogEntry;
            if (*entry).object_type == MDB_TABLE
                && libc::strcasecmp((*entry).object_name.as_ptr(), table_name) == 0
            {
                let table = mdb_read_table(entry);
                libc::fprintf(
                    stdout_file(),
                    b"%d\n\0".as_ptr() as *const c_char,
                    (*table).num_rows,
                );
                found = 1;
                break;
            }
            i += 1;
        }

        // check was found:
        if found == 0 {
            libc::fprintf(
                stderr_file(),
                b"No table named %s found (among %d tables in file).\n\0".as_ptr()
                    as *const c_char,
                table_name,
                (*mdb).num_catalog,
            );
            return 1;
        }

        mdb_close(mdb);
        0
    }
}
