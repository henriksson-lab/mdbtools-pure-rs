//! `ver` subcommand — port of mdb-ver.c
//!
//! Prints the Jet/Access version of an MDB file.

use std::os::raw::{c_char, c_int};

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
            libc::fprintf(
                stdout_file(),
                b"%s\n\0".as_ptr() as *const c_char,
                MDB_FULL_VERSION.as_ptr() as *const c_char,
            );
            std::process::exit(args.file.is_some() as i32);
        }

        let file = match args.file {
            Some(f) => f,
            None => {
                libc::fputs(
                    b"Wrong number of arguments.\n\n\0".as_ptr() as *const c_char,
                    stderr_file(),
                );
                std::process::exit(1);
            }
        };
        let file_c = std::ffi::CString::new(file).unwrap();

        let mdb = mdb_open(file_c.as_ptr() as *mut c_char, MdbFileFlags::MDB_NOFLAGS);
        if mdb.is_null() {
            libc::fprintf(
                stderr_file(),
                b"Error: unable to open file %s\n\0".as_ptr() as *const c_char,
                file_c.as_ptr(),
            );
            std::process::exit(1);
        }
        match (*(*mdb).f).jet_version as c_int {
            x if x == MDB_VER_JET3 => {
                libc::printf(b"JET3\n\0".as_ptr() as *const c_char);
            }
            x if x == MDB_VER_JET4 => {
                libc::printf(b"JET4\n\0".as_ptr() as *const c_char);
            }
            x if x == MDB_VER_ACCDB_2007 => {
                libc::printf(b"ACE12\n\0".as_ptr() as *const c_char);
            }
            x if x == MDB_VER_ACCDB_2010 => {
                libc::printf(b"ACE14\n\0".as_ptr() as *const c_char);
            }
            x if x == MDB_VER_ACCDB_2013 => {
                libc::printf(b"ACE15\n\0".as_ptr() as *const c_char);
            }
            x if x == MDB_VER_ACCDB_2016 => {
                libc::printf(b"ACE16\n\0".as_ptr() as *const c_char);
            }
            x if x == MDB_VER_ACCDB_2019 => {
                libc::printf(b"ACE17\n\0".as_ptr() as *const c_char);
            }
            _ => {
                libc::printf(b"unknown database version\n\0".as_ptr() as *const c_char);
            }
        }

        mdb_close(mdb);
        0
    }
}
