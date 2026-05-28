//! `count` subcommand — port of mdb-count.c
//!
//! Prints the number of records in a table.

use crate::mdbtools::MDB_TABLE;
use crate::safe::Db;

/// `#define MDB_FULL_VERSION "@PACKAGE@ v@VERSION@"` -> "mdbtools v1.0.1"
const MDB_FULL_VERSION: &str = "mdbtools v1.0.1";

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

    let mut db = match Db::open(&file) {
        Ok(db) => db,
        Err(_) => return 1,
    };

    let num_catalog = db.read_catalog(MDB_TABLE).map(|c| c.len()).unwrap_or(0);
    let Some(table) = db.read_table(&table_arg) else {
        eprintln!(
            "No table named {} found (among {} tables in file).",
            table_arg, num_catalog
        );
        return 1;
    };

    println!("{}", table.num_rows());
    0
}
