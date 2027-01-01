//! `ver` subcommand — port of mdb-ver.c
//!
//! Prints the Jet/Access version of an MDB file.

use crate::mdbtools::*;
use crate::safe::Db;

/// `#define MDB_FULL_VERSION "@PACKAGE@ v@VERSION@"` -> "mdbtools v1.0.1"
const MDB_FULL_VERSION: &str = "mdbtools v1.0.1";

// The original `mdb-ver` exposes a `-M`/`--version` flag that prints the
// mdbtools version (NOT clap's own `-V`/`--version`). We therefore disable
// clap's built-in version flag and model the real flag explicitly.
#[derive(clap::Args, Debug)]
#[command(disable_version_flag = true)]
pub struct Args {
    /// Show mdbtools version and exit
    #[arg(short = 'M', long = "version")]
    version: bool,

    /// MDB database file
    #[arg(value_name = "file")]
    file: Option<String>,
}

pub fn run(args: Args) -> i32 {
    // The C `print_mdbver` block checks `argc > 1` (i.e. a positional arg
    // present alongside `--version`). With clap that maps to whether a
    // `file` positional was supplied.
    if args.version {
        outputln!("{}", MDB_FULL_VERSION);
        return args.file.is_some() as i32;
    }

    let Some(file) = args.file else {
        eprint!("Wrong number of arguments.\n\n");
        return 1;
    };

    let db = match Db::open(&file) {
        Ok(db) => db,
        Err(_) => {
            eprintln!("Error: unable to open file {}", file);
            return 1;
        }
    };

    match db.jet_version() as i32 {
        MDB_VER_JET3 => outputln!("JET3"),
        MDB_VER_JET4 => outputln!("JET4"),
        MDB_VER_ACCDB_2007 => outputln!("ACE12"),
        MDB_VER_ACCDB_2010 => outputln!("ACE14"),
        MDB_VER_ACCDB_2013 => outputln!("ACE15"),
        MDB_VER_ACCDB_2016 => outputln!("ACE16"),
        MDB_VER_ACCDB_2019 => outputln!("ACE17"),
        _ => outputln!("unknown database version"),
    }

    0
}
