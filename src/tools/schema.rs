//! `schema` subcommand — port of mdb-schema.c
//!
//! Dumps a CREATE TABLE schema for an existing database.

use std::os::raw::{c_char, c_int};

use crate::libmdb::backend::*;
use crate::libmdb::catalog::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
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

// Each `--foo` / `--no-foo` pair maps to a single boolean option whose default
// comes from `MDB_SHEXP_DEFAULT`. glib's GOption applies options left-to-right
// (last one wins), so the positive/negative members of each pair
// `overrides_with` each other; the one appearing last on the command line is
// the one clap reports as present.
//
// `mdb-schema` also has a long-only `--version` flag; clap reserves
// `-V`/`--version`, so we disable clap's built-in version flag and model it.
#[derive(clap::Args, Debug)]
#[command(disable_version_flag = true)]
pub struct Args {
    /// Only create schema for named table
    #[arg(short = 'T', long = "table", value_name = "table")]
    table: Option<String>,

    /// Prefix identifiers with namespace
    #[arg(short = 'N', long = "namespace", value_name = "namespace")]
    namespace: Option<String>,

    /// Include DROP TABLE statements
    #[arg(long = "drop-table", overrides_with = "no_drop_table")]
    drop_table: bool,
    /// Don't include DROP TABLE statements
    #[arg(long = "no-drop-table", overrides_with = "drop_table")]
    no_drop_table: bool,

    /// Include NOT NULL constraints
    #[arg(long = "not-null", overrides_with = "no_not_null")]
    not_null: bool,
    /// Don't include NOT NULL constraints
    #[arg(long = "no-not-null", overrides_with = "not_null")]
    no_not_null: bool,

    /// Include default values
    #[arg(long = "default-values", overrides_with = "no_default_values")]
    default_values: bool,
    /// Don't include default values
    #[arg(long = "no-default-values", overrides_with = "default_values")]
    no_default_values: bool,

    /// Include not empty constraints
    #[arg(long = "not-empty", overrides_with = "no_not_empty")]
    not_empty: bool,
    // NOTE: the C uses the long name "no-not_empty" (with an underscore) here,
    // not "no-not-empty". Preserved verbatim for parity.
    /// Don't include not empty constraints
    #[arg(long = "no-not_empty", overrides_with = "not_empty")]
    no_not_empty: bool,

    /// Include COMMENT ON statements
    #[arg(long = "comments", overrides_with = "no_comments")]
    comments: bool,
    /// Don't include COMMENT statements.
    #[arg(long = "no-comments", overrides_with = "comments")]
    no_comments: bool,

    /// Include indexes
    #[arg(long = "indexes", overrides_with = "no_indexes")]
    indexes: bool,
    /// Don't include indexes
    #[arg(long = "no-indexes", overrides_with = "indexes")]
    no_indexes: bool,

    /// Include foreign key constraints
    #[arg(long = "relations", overrides_with = "no_relations")]
    relations: bool,
    /// Don't include foreign key constraints
    #[arg(long = "no-relations", overrides_with = "relations")]
    no_relations: bool,

    /// Show mdbtools version and exit
    #[arg(long = "version")]
    version: bool,

    /// MDB database file
    #[arg(value_name = "file")]
    file: Option<String>,

    /// Output backend (access/sybase/oracle/postgres/mysql/sqlite)
    #[arg(value_name = "backend")]
    backend: Option<String>,
}

pub fn run(args: Args) -> i32 {
    unsafe {
        if args.version {
            libc::fprintf(
                stdout_file(),
                b"%s\n\0".as_ptr() as *const c_char,
                MDB_FULL_VERSION.as_ptr() as *const c_char,
            );
            let extra = args.file.is_some() || args.backend.is_some();
            std::process::exit(extra as i32);
        }

        // C requires 2 <= argc <= 3 (program + file [+ backend]).
        let file = match args.file {
            Some(ref f) => f.clone(),
            None => {
                libc::fputs(
                    b"Wrong number of arguments.\n\n\0".as_ptr() as *const c_char,
                    stderr_file(),
                );
                std::process::exit(1);
            }
        };

        // Resolve each boolean option: default from MDB_SHEXP_DEFAULT, then a
        // positive flag forces 1, a negative flag forces 0 (last one wins via
        // clap `overrides_with`, so only one of each pair can be present).
        let resolve = |pos: bool, neg: bool, default_bit: c_int| -> bool {
            if pos {
                true
            } else if neg {
                false
            } else {
                (MDB_SHEXP_DEFAULT & default_bit) != 0
            }
        };

        let opt_drop_table = resolve(args.drop_table, args.no_drop_table, MDB_SHEXP_DROPTABLE);
        let opt_not_null = resolve(args.not_null, args.no_not_null, MDB_SHEXP_CST_NOTNULL);
        let opt_def_values =
            resolve(args.default_values, args.no_default_values, MDB_SHEXP_DEFVALUES);
        let opt_not_empty = resolve(args.not_empty, args.no_not_empty, MDB_SHEXP_CST_NOTEMPTY);
        let opt_comments = resolve(args.comments, args.no_comments, MDB_SHEXP_COMMENTS);
        let opt_indexes = resolve(args.indexes, args.no_indexes, MDB_SHEXP_INDEXES);
        let opt_relations = resolve(args.relations, args.no_relations, MDB_SHEXP_RELATIONS);

        let file_c = std::ffi::CString::new(file).unwrap();

        /* open the database */
        let mdb = mdb_open(file_c.as_ptr() as *mut c_char, MdbFileFlags::MDB_NOFLAGS);
        if mdb.is_null() {
            libc::fprintf(stderr_file(), b"Could not open file\n\0".as_ptr() as *const c_char);
            std::process::exit(1);
        }

        if let Some(ref backend) = args.backend {
            let backend_c = std::ffi::CString::new(backend.clone()).unwrap();
            if mdb_set_default_backend(mdb, backend_c.as_ptr()) == 0 {
                libc::fprintf(stderr_file(), b"Invalid backend type\n\0".as_ptr() as *const c_char);
                std::process::exit(1);
            }
        }

        /* read the catalog */
        if mdb_read_catalog(mdb, MDB_TABLE).is_null() {
            libc::fputs(
                b"File does not appear to be an Access database\n\0".as_ptr() as *const c_char,
                stderr_file(),
            );
            std::process::exit(1);
        }

        let mut export_options: guint32 = 0;
        if opt_drop_table {
            export_options |= MDB_SHEXP_DROPTABLE as guint32;
        }
        if opt_not_null {
            export_options |= MDB_SHEXP_CST_NOTNULL as guint32;
        }
        if opt_def_values {
            export_options |= MDB_SHEXP_DEFVALUES as guint32;
        }
        if opt_not_empty {
            export_options |= MDB_SHEXP_CST_NOTEMPTY as guint32;
        }
        if opt_comments {
            export_options |= MDB_SHEXP_COMMENTS as guint32;
        }
        if opt_indexes {
            export_options |= MDB_SHEXP_INDEXES as guint32;
        }
        if opt_relations {
            export_options |= MDB_SHEXP_RELATIONS as guint32;
        }

        // tabname / namespace as nul-terminated C strings (or NULL).
        let tabname_c = args.table.map(|t| std::ffi::CString::new(t).unwrap());
        let tabname_ptr = tabname_c
            .as_ref()
            .map(|c| c.as_ptr() as *mut c_char)
            .unwrap_or(std::ptr::null_mut());
        let namespace_c = args.namespace.map(|n| std::ffi::CString::new(n).unwrap());
        let namespace_ptr = namespace_c
            .as_ref()
            .map(|c| c.as_ptr() as *mut c_char)
            .unwrap_or(std::ptr::null_mut());

        let success = mdb_print_schema(
            mdb,
            stdout_file(),
            tabname_ptr,
            namespace_ptr,
            export_options,
        );
        if !tabname_ptr.is_null() && success == 0 {
            libc::fprintf(
                stderr_file(),
                b"Error: No table named \"%s\" found in the database\n\0".as_ptr() as *const c_char,
                tabname_ptr,
            );
        }

        mdb_close(mdb);

        (success == 0) as c_int
    }
}
