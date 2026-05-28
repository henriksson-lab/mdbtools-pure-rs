//! `tables` subcommand — port of mdb-tables.c
//!
//! Lists tables (and other catalog entries) in an MDB database.

use std::os::raw::c_int;

use crate::mdbtools::*;
use crate::safe::Db;

/// `#define MDB_FULL_VERSION "@PACKAGE@ v@VERSION@"` -> "mdbtools v1.0.1"
const MDB_FULL_VERSION: &str = "mdbtools v1.0.1";

/// struct type_struct { char *name; int value; }
struct TypeStruct {
    name: &'static str,
    value: c_int,
}

static TYPES: &[TypeStruct] = &[
    TypeStruct {
        name: "form",
        value: MDB_FORM,
    },
    TypeStruct {
        name: "table",
        value: MDB_TABLE,
    },
    TypeStruct {
        name: "macro",
        value: MDB_MACRO,
    },
    TypeStruct {
        name: "systable",
        value: MDB_SYSTEM_TABLE,
    },
    TypeStruct {
        name: "report",
        value: MDB_REPORT,
    },
    TypeStruct {
        name: "query",
        value: MDB_QUERY,
    },
    TypeStruct {
        name: "linkedtable",
        value: MDB_LINKED_TABLE,
    },
    TypeStruct {
        name: "module",
        value: MDB_MODULE,
    },
    TypeStruct {
        name: "relationship",
        value: MDB_RELATIONSHIP,
    },
    TypeStruct {
        name: "dbprop",
        value: MDB_DATABASE_PROPERTY,
    },
    TypeStruct {
        name: "any",
        value: MDB_ANY,
    },
    TypeStruct {
        name: "all",
        value: MDB_ANY,
    },
];

/// char *valid_types(void) -> "form table macro ... all "
fn valid_types() -> String {
    TYPES.iter().map(|t| format!("{} ", t.name)).collect()
}

/// int get_obj_type(char *typename, int *ret) -> Some(value) if found.
fn get_obj_type(typename: &str) -> Option<c_int> {
    let lower = typename.to_lowercase();
    // C loops over the whole table, so the *last* match wins; preserve that.
    TYPES
        .iter()
        .filter(|t| t.name == lower)
        .last()
        .map(|t| t.value)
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
    if args.version {
        println!("{}", MDB_FULL_VERSION);
        std::process::exit(args.file.is_some() as i32);
    }

    // C requires argc == 2 (program + file).
    let Some(file) = args.file else {
        eprint!("Wrong number of arguments.\n\n");
        eprintln!("Valid types are: {}", valid_types());
        std::process::exit(1);
    };

    // skip_sys defaults to 1; `-S` (REVERSE) clears it.
    let skip_sys = !args.system;
    let line_break = args.single_column;
    let show_type = args.showtype;

    // Resolve object type. `str_objtype` default => MDB_TABLE.
    let objtype = match args.objtype.as_deref() {
        Some(s) => match get_obj_type(s) {
            Some(v) => v,
            None => {
                eprintln!("Invalid type name.");
                eprintln!("Valid types are: {}", valid_types());
                std::process::exit(1);
            }
        },
        None => MDB_TABLE,
    };

    // delimiter defaults to " " (a non-NULL string).
    let delimiter: String = args.delimiter.unwrap_or_else(|| " ".to_string());

    let mut db = match Db::open(&file) {
        Ok(db) => db,
        Err(_) => {
            eprintln!("Couldn't open database.");
            std::process::exit(1);
        }
    };

    let Some(catalog) = db.read_catalog(MDB_ANY) else {
        eprintln!("File does not appear to be an Access database");
        std::process::exit(1);
    };

    for entry in catalog.iter() {
        if entry.object_type() != objtype && objtype != MDB_ANY {
            continue;
        }
        if skip_sys && entry.is_system() {
            continue;
        }

        if show_type {
            // The old tool prints the delimiter with puts before each typed
            // entry, then the numeric type value and object name.
            println!("{}", delimiter);
            print!("{} ", entry.object_type());
        }
        if line_break {
            println!("{}", entry.name());
        } else {
            print!("{}{}", entry.name(), delimiter);
        }
    }
    if !line_break {
        println!();
    }

    0
}
