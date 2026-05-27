//! `prop` subcommand (original `mdb-prop`).
//!
//! Displays the properties of an object in an Access database.
//!
//! Ported from `mdbtools/src/util/mdb-prop.c` (orphaned reference:
//! `src/util/mdb-prop.rs`).
//! Positionals: `<database> <object name> [<prop col>]` (propcol default "LvProp").

use std::os::raw::{c_char, c_int, c_void};

use crate::libmdb::data::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
use crate::libmdb::props::*;
use crate::libmdb::table::*;
use crate::mdbtools::*;

/// `#define MDB_FULL_VERSION "@PACKAGE@ v@VERSION@"` -> "mdbtools v1.0.1"
const MDB_FULL_VERSION: &[u8] = b"mdbtools v1.0.1\0";

#[derive(clap::Args, Debug)]
// clap's `propagate_version` would inject a `--version` here that prints the
// crate version; the original tool's `--version` prints MDB_FULL_VERSION with
// custom argc logic, so we disable clap's flag and define our own below.
#[command(disable_version_flag = true)]
pub struct Args {
    /// Show mdbtools version and exit
    #[arg(long = "version")]
    version: bool,

    /// `<file> <object name> [<prop col>]`
    #[arg(value_name = "args", num_args = 0..)]
    args: Vec<String>,
}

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

/// The original GOption help text, written to stderr on usage errors.
const HELP_TEXT: &[u8] = b"Usage:\n  mdbtools prop [OPTION\xe2\x80\xa6] <file> <object name> [<prop col>] - display properties of an object in an Access database\n\nHelp Options:\n  -h, --help        Show help options\n\nApplication Options:\n  --version         Show mdbtools version and exit\n\n\0";

pub fn run(args: Args) -> i32 {
    unsafe {
        let print_mdbver = args.version;
        // The original counts argc (program name + remaining args). With clap,
        // the program name is dropped, so argc == positional count + 1.
        let argc: c_int = args.args.len() as c_int + 1;

        if print_mdbver {
            if argc > 1 {
                libc::fputs(HELP_TEXT.as_ptr() as *const c_char, stderr_file());
            }
            libc::fprintf(
                stdout_file(),
                b"%s\n\0".as_ptr() as *const c_char,
                MDB_FULL_VERSION.as_ptr() as *const c_char,
            );
            return (argc > 1) as i32;
        }
        if argc != 3 && argc != 4 {
            libc::fputs(
                b"Wrong number of arguments.\n\n\0".as_ptr() as *const c_char,
                stderr_file(),
            );
            libc::fputs(HELP_TEXT.as_ptr() as *const c_char, stderr_file());
            return 1;
        }

        // CStrings for argv[1..]. argv[1]=file, argv[2]=object name, argv[3]=propcol.
        let argv1 = std::ffi::CString::new(args.args[0].clone()).unwrap();
        let argv2 = std::ffi::CString::new(args.args[1].clone()).unwrap();

        let table_name: *mut c_char = g_locale_to_utf8(
            argv2.as_ptr(),
            usize::MAX,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        let prop_col_name: *mut gchar;
        if argc < 4 {
            prop_col_name = g_strdup(b"LvProp\0".as_ptr() as *const c_char);
        } else {
            let argv3 = std::ffi::CString::new(args.args[2].clone()).unwrap();
            prop_col_name = g_locale_to_utf8(
                argv3.as_ptr(),
                usize::MAX,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
        }
        if table_name.is_null() || prop_col_name.is_null() {
            return 1;
        }

        let mdb: *mut MdbHandle = mdb_open(argv1.as_ptr(), MdbFileFlags::MDB_NOFLAGS);
        if mdb.is_null() {
            return 1;
        }

        let table: *mut MdbTableDef = mdb_read_table_by_name(
            mdb,
            b"MSysObjects\0".as_ptr() as *mut gchar,
            MDB_ANY,
        );
        if table.is_null() {
            libc::free(table_name as *mut c_void);
            libc::free(prop_col_name as *mut c_void);
            mdb_close(mdb);
            return 1;
        }
        mdb_read_columns(table);
        mdb_rewind_table(table);

        let name: *mut c_char = libc::malloc((*mdb).bind_size) as *mut c_char;
        let buf: *mut c_void = libc::malloc((*mdb).bind_size);
        mdb_bind_column_by_name(
            table,
            b"Name\0".as_ptr() as *mut gchar,
            name as *mut c_void,
            std::ptr::null_mut(),
        );
        let col_num: c_int = mdb_bind_column_by_name(table, prop_col_name, buf, std::ptr::null_mut());
        if col_num < 1 {
            libc::free(name as *mut c_void);
            libc::free(buf);
            mdb_free_tabledef(table);
            libc::free(table_name as *mut c_void);
            mdb_close(mdb);
            libc::printf(
                b"Column %s not found in MSysObjects!\n\0".as_ptr() as *const c_char,
                prop_col_name,
            );
            libc::free(prop_col_name as *mut c_void);
            return 1;
        }

        let mut found = 0;
        while mdb_fetch_row(table) != 0 {
            if libc::strcmp(name, table_name) == 0 {
                found = 1;
                break;
            }
        }

        if found != 0 {
            let col = g_ptr_array_index((*table).columns, (col_num - 1) as usize) as *mut MdbColumn;
            let mut size: usize = 0;
            let kkd = mdb_ole_read_full(mdb, col, &mut size);
            if size != 0 {
                dump_kkd(mdb, kkd, size);
            } else {
                libc::printf(b"No properties.\n\0".as_ptr() as *const c_char);
            }
            libc::free(kkd);
        }

        libc::free(name as *mut c_void);
        libc::free(buf);
        mdb_free_tabledef(table);
        mdb_close(mdb);
        libc::free(table_name as *mut c_void);

        if found == 0 {
            libc::printf(
                b"Object %s not found in database file!\n\0".as_ptr() as *const c_char,
                prop_col_name,
            );
        }

        libc::free(prop_col_name as *mut c_void);

        (found == 0) as i32
    }
}

/// void dump_kkd(MdbHandle *mdb, void *kkd, size_t len)
unsafe fn dump_kkd(mdb: *mut MdbHandle, kkd: *mut c_void, len: usize) {
    let aprops: *mut GPtrArray = mdb_kkd_to_props(mdb, kkd, len);
    if aprops.is_null() {
        return;
    }
    let mut i: guint = 0;
    while i < (*aprops).len {
        let props = g_ptr_array_index(aprops, i as usize) as *mut MdbProperties;
        mdb_dump_props(props, stdout_file(), 1);
        i += 1;
    }
}
