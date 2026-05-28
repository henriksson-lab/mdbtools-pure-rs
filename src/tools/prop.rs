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
use crate::libmdb::fakeglib::{gchar, GPtrArray};
use crate::libmdb::props::*;
use crate::mdbtools::*;
use crate::safe::Db;
use crate::tools::util::{g_ptr_array_items, GPtr};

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

        let object_name = std::ffi::CString::new(args.args[1].as_str()).unwrap();
        let prop_col_name = if argc < 4 {
            std::ffi::CString::new("LvProp").unwrap()
        } else {
            std::ffi::CString::new(args.args[2].as_str()).unwrap()
        };

        let mut db = match Db::open(&args.args[0]) {
            Ok(db) => db,
            Err(_) => return 1,
        };
        let mdb = db.as_raw();

        let Some(table_owner) = db.read_table("MSysObjects") else {
            return 1;
        };
        let table = table_owner.as_raw();
        let columns: Vec<*mut MdbColumn> = table_owner.columns().map(|col| col.as_raw()).collect();
        mdb_rewind_table(table);

        let bind_size = (*mdb).bind_size;
        let mut name_buf = vec![0 as c_char; bind_size];
        let mut prop_buf = vec![0u8; bind_size];
        let name = name_buf.as_mut_ptr();
        let buf = prop_buf.as_mut_ptr() as *mut c_void;
        mdb_bind_column_by_name(
            table,
            b"Name\0".as_ptr() as *mut gchar,
            name as *mut c_void,
            std::ptr::null_mut(),
        );
        let col_num: c_int = mdb_bind_column_by_name(
            table,
            prop_col_name.as_ptr() as *mut gchar,
            buf,
            std::ptr::null_mut(),
        );
        if col_num < 1 {
            // "Column %s not found in MSysObjects!\n"
            let s = prop_col_name.to_string_lossy();
            println!("Column {} not found in MSysObjects!", s);
            return 1;
        }

        let mut found = 0;
        while mdb_fetch_row(table) != 0 {
            if CStr::from_ptr(name) == object_name.as_c_str() {
                found = 1;
                break;
            }
        }

        if found != 0 {
            let col = columns[(col_num - 1) as usize];
            let mut size: usize = 0;
            let kkd = GPtr::from_raw(mdb_ole_read_full(mdb, col, &mut size));
            if size != 0 {
                dump_kkd(mdb, kkd.as_ptr(), size);
            } else {
                println!("No properties.");
            }
        }

        if found == 0 {
            let s = prop_col_name.to_string_lossy();
            println!("Object {} not found in database file!", s);
        }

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
    for props in props_array(aprops) {
        mdb_dump_props(props, &mut lock, 1);
    }
}

unsafe fn props_array(aprops: *mut GPtrArray) -> impl Iterator<Item = *mut MdbProperties> {
    g_ptr_array_items(aprops, (*aprops).len as usize).into_iter()
}
