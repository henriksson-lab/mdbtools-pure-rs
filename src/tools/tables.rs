//! `tables` subcommand — port of mdb-tables.c
//!
//! Lists tables (and other catalog entries) in an MDB database.

use std::os::raw::{c_char, c_int};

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

/// struct type_struct { char *name; int value; }
struct TypeStruct {
    name: &'static str,
    value: c_int,
}

static TYPES: &[TypeStruct] = &[
    TypeStruct { name: "form", value: MDB_FORM },
    TypeStruct { name: "table", value: MDB_TABLE },
    TypeStruct { name: "macro", value: MDB_MACRO },
    TypeStruct { name: "systable", value: MDB_SYSTEM_TABLE },
    TypeStruct { name: "report", value: MDB_REPORT },
    TypeStruct { name: "query", value: MDB_QUERY },
    TypeStruct { name: "linkedtable", value: MDB_LINKED_TABLE },
    TypeStruct { name: "module", value: MDB_MODULE },
    TypeStruct { name: "relationship", value: MDB_RELATIONSHIP },
    TypeStruct { name: "dbprop", value: MDB_DATABASE_PROPERTY },
    TypeStruct { name: "any", value: MDB_ANY },
    TypeStruct { name: "all", value: MDB_ANY },
];

/// char *valid_types(void) -> "form table macro ... all "
fn valid_types() -> String {
    let mut ret = String::new();
    for t in TYPES {
        ret.push_str(t.name);
        ret.push(' ');
    }
    ret
}

/// int get_obj_type(char *typename, int *ret) -> Some(value) if found.
fn get_obj_type(typename: &str) -> Option<c_int> {
    let lower = typename.to_lowercase();
    let mut found = None;
    for t in TYPES {
        if t.name == lower {
            found = Some(t.value);
        }
    }
    found
}

// `mdb-tables` uses `-S`, `-1`, `-d`, `-t`, `-T` (showtype) and a long-only
// `--version`. `-T` is a *real* tool flag (show type), not clap's version,
// and clap reserves `-V`/`--version`, so we disable clap's built-in version
// flag and model `--version` ourselves.
#[derive(clap::Args, Debug)]
#[command(disable_version_flag = true)]
pub struct Args {
    /// Include system tables
    #[arg(short = 'S', long = "system")]
    system: bool,

    /// One table name per line
    #[arg(short = '1', long = "single-column")]
    single_column: bool,

    /// Table name delimiter
    #[arg(short = 'd', long = "delimiter", value_name = "char")]
    delimiter: Option<String>,

    /// Type of entry
    #[arg(short = 't', long = "type", value_name = "type")]
    objtype: Option<String>,

    /// Show type
    #[arg(short = 'T', long = "showtype")]
    showtype: bool,

    /// Show mdbtools version and exit
    #[arg(long = "version")]
    version: bool,

    /// MDB database file
    #[arg(value_name = "file")]
    file: Option<String>,
}

pub fn run(args: Args) -> i32 {
    unsafe {
        if args.version {
            libc::fprintf(
                stdout_file(),
                b"%s\n\0".as_ptr() as *const c_char,
                MDB_FULL_VERSION.as_ptr() as *const c_char,
            );
            std::process::exit(args.file.is_some() as i32);
        }

        // C requires argc == 2 (program + file).
        let file = match args.file {
            Some(f) => f,
            None => {
                libc::fputs(
                    b"Wrong number of arguments.\n\n\0".as_ptr() as *const c_char,
                    stderr_file(),
                );
                let vt = valid_types();
                let vt_c = std::ffi::CString::new(format!("Valid types are: {}\n", vt)).unwrap();
                libc::fputs(vt_c.as_ptr(), stderr_file());
                std::process::exit(1);
            }
        };

        // skip_sys defaults to 1; `-S` (REVERSE) clears it.
        let skip_sys = !args.system;
        let line_break = args.single_column;
        let show_type = args.showtype;

        // Resolve object type. `str_objtype` default => MDB_TABLE.
        let mut objtype = MDB_TABLE;
        if let Some(ref s) = args.objtype {
            match get_obj_type(s) {
                Some(v) => objtype = v,
                None => {
                    libc::fprintf(stderr_file(), b"Invalid type name.\n\0".as_ptr() as *const c_char);
                    let vt_c = std::ffi::CString::new(format!("Valid types are: {}\n", valid_types())).unwrap();
                    libc::fputs(vt_c.as_ptr(), stderr_file());
                    std::process::exit(1);
                }
            }
        }

        // delimiter defaults to " " (a non-NULL string).
        let delimiter_c = match args.delimiter {
            Some(d) => std::ffi::CString::new(d).unwrap(),
            None => std::ffi::CString::new(" ").unwrap(),
        };
        let delimiter = delimiter_c.as_ptr();

        let file_c = std::ffi::CString::new(file).unwrap();

        /* open the database */
        let mdb = mdb_open(file_c.as_ptr() as *mut c_char, MdbFileFlags::MDB_NOFLAGS);
        if mdb.is_null() {
            libc::fprintf(stderr_file(), b"Couldn't open database.\n\0".as_ptr() as *const c_char);
            std::process::exit(1);
        }

        /* read the catalog */
        if mdb_read_catalog(mdb, MDB_ANY).is_null() {
            libc::fprintf(
                stderr_file(),
                b"File does not appear to be an Access database\n\0".as_ptr() as *const c_char,
            );
            std::process::exit(1);
        }

        /* loop over each entry in the catalog */
        let mut i: u32 = 0;
        while i < (*mdb).num_catalog {
            let entry = g_ptr_array_index((*mdb).catalog, i as usize) as *mut MdbCatalogEntry;

            if (*entry).object_type != objtype && objtype != MDB_ANY {
                i += 1;
                continue;
            }
            if skip_sys && mdb_is_system_table(entry) != 0 {
                i += 1;
                continue;
            }

            if show_type {
                // delimiter is always non-NULL here.
                libc::puts(delimiter);
                libc::printf(b"%d \0".as_ptr() as *const c_char, (*entry).object_type);
            }
            if line_break {
                libc::printf(b"%s\n\0".as_ptr() as *const c_char, (*entry).object_name.as_ptr());
            } else {
                // delimiter non-NULL branch.
                libc::printf(
                    b"%s%s\0".as_ptr() as *const c_char,
                    (*entry).object_name.as_ptr(),
                    delimiter,
                );
            }
            i += 1;
        }
        if !line_break {
            libc::fprintf(stdout_file(), b"\n\0".as_ptr() as *const c_char);
        }

        mdb_close(mdb);
        0
    }
}
