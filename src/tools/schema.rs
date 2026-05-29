//! `schema` subcommand — port of mdb-schema.c
//!
//! Dumps a CREATE TABLE schema for an existing database.

use std::os::raw::{c_char, c_int};

use crate::libmdb::backend::*;
use crate::libmdb::fakeglib::*;
use crate::mdbtools::*;
use crate::safe::Db;
use crate::tools::util::cstring_ptr_or_null;

/// `#define MDB_FULL_VERSION "@PACKAGE@ v@VERSION@"` -> "mdbtools v1.0.1"
const MDB_FULL_VERSION: &str = "mdbtools v1.0.1";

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

#[derive(Clone, Copy, Debug)]
struct SchemaExportOptions {
    drop_table: bool,
    not_null: bool,
    default_values: bool,
    not_empty: bool,
    comments: bool,
    indexes: bool,
    relations: bool,
}

impl SchemaExportOptions {
    fn from_args(args: &Args) -> Self {
        Self {
            drop_table: Self::resolve(args.drop_table, args.no_drop_table, MDB_SHEXP_DROPTABLE),
            not_null: Self::resolve(args.not_null, args.no_not_null, MDB_SHEXP_CST_NOTNULL),
            default_values: Self::resolve(
                args.default_values,
                args.no_default_values,
                MDB_SHEXP_DEFVALUES,
            ),
            not_empty: Self::resolve(args.not_empty, args.no_not_empty, MDB_SHEXP_CST_NOTEMPTY),
            comments: Self::resolve(args.comments, args.no_comments, MDB_SHEXP_COMMENTS),
            indexes: Self::resolve(args.indexes, args.no_indexes, MDB_SHEXP_INDEXES),
            relations: Self::resolve(args.relations, args.no_relations, MDB_SHEXP_RELATIONS),
        }
    }

    fn bits(self) -> guint32 {
        [
            (self.drop_table, MDB_SHEXP_DROPTABLE),
            (self.not_null, MDB_SHEXP_CST_NOTNULL),
            (self.default_values, MDB_SHEXP_DEFVALUES),
            (self.not_empty, MDB_SHEXP_CST_NOTEMPTY),
            (self.comments, MDB_SHEXP_COMMENTS),
            (self.indexes, MDB_SHEXP_INDEXES),
            (self.relations, MDB_SHEXP_RELATIONS),
        ]
        .into_iter()
        .filter_map(|(enabled, bit)| enabled.then_some(bit as guint32))
        .fold(0, |bits, bit| bits | bit)
    }

    fn resolve(pos: bool, neg: bool, default_bit: c_int) -> bool {
        if pos {
            true
        } else if neg {
            false
        } else {
            (MDB_SHEXP_DEFAULT & default_bit) != 0
        }
    }
}

pub fn run(args: Args) -> i32 {
    unsafe {
        if args.version {
            println!("{}", MDB_FULL_VERSION);
            let extra = args.file.is_some() || args.backend.is_some();
            std::process::exit(extra as i32);
        }

        // C requires 2 <= argc <= 3 (program + file [+ backend]).
        let Some(file) = args.file.as_deref() else {
            eprint!("Wrong number of arguments.\n\n");
            std::process::exit(1);
        };

        let export_options = SchemaExportOptions::from_args(&args);

        let mut db = match Db::open(&file) {
            Ok(db) => db,
            Err(_) => {
                eprintln!("Could not open file");
                std::process::exit(1);
            }
        };
        let mdb = db.as_raw();

        if let Some(backend) = args.backend.as_deref() {
            let backend_c = std::ffi::CString::new(backend).unwrap();
            if mdb_set_default_backend(mdb, backend_c.as_ptr()) == 0 {
                eprintln!("Invalid backend type");
                std::process::exit(1);
            }
        }

        /* read the catalog */
        if db.read_catalog(MDB_TABLE).is_none() {
            eprintln!("File does not appear to be an Access database");
            std::process::exit(1);
        }

        // tabname / namespace as nul-terminated C strings (or NULL).
        let tabname_c = args
            .table
            .as_ref()
            .map(|t| std::ffi::CString::new(t.as_str()).unwrap());
        let tabname_ptr = cstring_ptr_or_null(&tabname_c);
        let namespace_c = args.namespace.map(|n| std::ffi::CString::new(n).unwrap());
        let namespace_ptr = cstring_ptr_or_null(&namespace_c);

        let success = {
            let mut out = std::io::stdout().lock();
            mdb_print_schema(
                mdb,
                &mut out,
                tabname_ptr,
                namespace_ptr,
                export_options.bits(),
            )
        };
        if !tabname_ptr.is_null() && success == 0 {
            let name = args.table.as_deref().unwrap_or("");
            eprintln!("Error: No table named \"{}\" found in the database", name);
        }

        (success == 0) as c_int
    }
}
