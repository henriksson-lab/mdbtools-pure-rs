//! `ver` subcommand — port of mdb-ver.c
//!
//! Prints the Jet/Access version of an MDB file.

use std::os::raw::{c_char, c_int};

use crate::libmdb::file::*;
use crate::mdbtools::*;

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
    unsafe {
        // The C `print_mdbver` block checks `argc > 1` (i.e. a positional arg
        // present alongside `--version`). With clap that maps to whether a
        // `file` positional was supplied.
        if args.version {
            println!("{}", MDB_FULL_VERSION);
            std::process::exit(args.file.is_some() as i32);
        }

        let Some(file) = args.file else {
            eprint!("Wrong number of arguments.\n\n");
            std::process::exit(1);
        };
        let file_c = std::ffi::CString::new(file.clone()).unwrap();

        let mdb = mdb_open(file_c.as_ptr() as *mut c_char, MdbFileFlags::MDB_NOFLAGS);
        if mdb.is_null() {
            eprintln!("Error: unable to open file {}", file);
            std::process::exit(1);
        }
        let f_ref = &*(*mdb).f;
        match f_ref.jet_version as c_int {
            MDB_VER_JET3 => println!("JET3"),
            MDB_VER_JET4 => println!("JET4"),
            MDB_VER_ACCDB_2007 => println!("ACE12"),
            MDB_VER_ACCDB_2010 => println!("ACE14"),
            MDB_VER_ACCDB_2013 => println!("ACE15"),
            MDB_VER_ACCDB_2016 => println!("ACE16"),
            MDB_VER_ACCDB_2019 => println!("ACE17"),
            _ => println!("unknown database version"),
        }

        mdb_close(mdb);
        0
    }
}
