//! `prop` subcommand (original `mdb-prop`).
//!
//! Displays the properties of an object in an Access database.
//!
//! Ported from `mdbtools/src/util/mdb-prop.c` (orphaned reference:
//! `src/util/mdb-prop.rs`).
//! Positionals: `<database> <object name> [<prop col>]` (propcol default "LvProp").

use std::ffi::CStr;
use std::os::raw::{c_char, c_int, c_void};

use crate::libmdb::data::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
use crate::libmdb::props::*;
use crate::libmdb::table::*;
use crate::mdbtools::*;

/// `#define MDB_FULL_VERSION "@PACKAGE@ v@VERSION@"` -> "mdbtools v1.0.1"
const MDB_FULL_VERSION: &str = "mdbtools v1.0.1";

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

/// The original GOption help text, written to stderr on usage errors.
const HELP_TEXT: &str = "Usage:\n  mdbtools prop [OPTION\u{2026}] <file> <object name> [<prop col>] - display properties of an object in an Access database\n\nHelp Options:\n  -h, --help        Show help options\n\nApplication Options:\n  --version         Show mdbtools version and exit\n\n";

/// Helper: byte length of a NUL-terminated C string at `ptr`.
unsafe fn cstr_len(ptr: *const c_char) -> usize {
    let mut n = 0usize;
    while *ptr.add(n) != 0 {
        n += 1;
    }
    n
}

/// Byte compare two NUL-terminated C strings (libc::strcmp == 0 equivalent).
unsafe fn cstr_eq(a: *const c_char, b: *const c_char) -> bool {
    let mut i = 0usize;
    loop {
        let ca = *a.add(i) as u8;
        let cb = *b.add(i) as u8;
        if ca != cb {
            return false;
        }
        if ca == 0 {
            return true;
        }
        i += 1;
    }
}

pub fn run(args: Args) -> i32 {
    unsafe {
        let print_mdbver = args.version;
        // The original counts argc (program name + remaining args). With clap,
        // the program name is dropped, so argc == positional count + 1.
        let argc: c_int = args.args.len() as c_int + 1;

        if print_mdbver {
            if argc > 1 {
                eprint!("{}", HELP_TEXT);
            }
            println!("{}", MDB_FULL_VERSION);
            return (argc > 1) as i32;
        }
        if argc != 3 && argc != 4 {
            eprint!("Wrong number of arguments.\n\n");
            eprint!("{}", HELP_TEXT);
            return 1;
        }

        // CStrings for argv[1..]. argv[1]=file, argv[2]=object name, argv[3]=propcol.
        let argv1 = std::ffi::CString::new(args.args[0].as_str()).unwrap();
        let argv2 = std::ffi::CString::new(args.args[1].as_str()).unwrap();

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
            let argv3 = std::ffi::CString::new(args.args[2].as_str()).unwrap();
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
            g_free(table_name as *mut c_void);
            g_free(prop_col_name as *mut c_void);
            mdb_close(mdb);
            return 1;
        }
        mdb_read_columns(table);
        mdb_rewind_table(table);

        let bind_size = (*mdb).bind_size;
        let name: *mut c_char = g_malloc(bind_size) as *mut c_char;
        let buf: *mut c_void = g_malloc(bind_size);
        mdb_bind_column_by_name(
            table,
            b"Name\0".as_ptr() as *mut gchar,
            name as *mut c_void,
            std::ptr::null_mut(),
        );
        let col_num: c_int = mdb_bind_column_by_name(table, prop_col_name, buf, std::ptr::null_mut());
        if col_num < 1 {
            g_free(name as *mut c_void);
            g_free(buf);
            mdb_free_tabledef(table);
            g_free(table_name as *mut c_void);
            mdb_close(mdb);
            // "Column %s not found in MSysObjects!\n"
            let s = CStr::from_ptr(prop_col_name).to_string_lossy();
            println!("Column {} not found in MSysObjects!", s);
            g_free(prop_col_name as *mut c_void);
            return 1;
        }

        let mut found = 0;
        while mdb_fetch_row(table) != 0 {
            if cstr_eq(name, table_name) {
                found = 1;
                break;
            }
        }
        // Silence unused-warning for cstr_len if not used elsewhere.
        let _ = cstr_len;

        if found != 0 {
            let columns = (*table).columns;
            let col = g_ptr_array_index(columns, (col_num - 1) as usize) as *mut MdbColumn;
            let mut size: usize = 0;
            let kkd = mdb_ole_read_full(mdb, col, &mut size);
            if size != 0 {
                dump_kkd(mdb, kkd, size);
            } else {
                println!("No properties.");
            }
            g_free(kkd);
        }

        g_free(name as *mut c_void);
        g_free(buf);
        mdb_free_tabledef(table);
        mdb_close(mdb);
        g_free(table_name as *mut c_void);

        if found == 0 {
            let s = CStr::from_ptr(prop_col_name).to_string_lossy();
            println!("Object {} not found in database file!", s);
        }

        g_free(prop_col_name as *mut c_void);

        (found == 0) as i32
    }
}

/// void dump_kkd(MdbHandle *mdb, void *kkd, size_t len)
unsafe fn dump_kkd(mdb: *mut MdbHandle, kkd: *mut c_void, len: usize) {
    let aprops: *mut GPtrArray = mdb_kkd_to_props(mdb, kkd, len);
    if aprops.is_null() {
        return;
    }
    let stdout = std::io::stdout();
    let mut lock = stdout.lock();
    let aprops_len = (*aprops).len;
    for i in 0..aprops_len {
        let props = g_ptr_array_index(aprops, i as usize) as *mut MdbProperties;
        mdb_dump_props(props, &mut lock, 1);
    }
}
