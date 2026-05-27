//! `prtable` subcommand — dump a table definition.
//!
//! Ported from `mdbtools/src/util/prtable.c`.
//! C usage: `prtable <file> <table>`.

use std::ffi::CString;
use std::os::raw::{c_char, c_int, c_uint};

use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
use crate::libmdb::table::*;
use crate::libmdb::catalog::*;

unsafe fn stderr_file() -> *mut libc::FILE {
    extern "C" {
        static mut stderr: *mut libc::FILE;
    }
    stderr
}

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Database file
    pub database: String,
    /// Table name to dump
    pub table: Option<String>,
}

/// int main(int argc, char **argv)
pub fn run(args: Args) -> i32 {
    unsafe {
        let argv0 = CString::new("prtable").unwrap();

        // C requires argc>=3, i.e. both <file> and <table>; otherwise it prints
        // the usage and exits 1.
        let table = match args.table {
            Some(t) => t,
            None => {
                libc::fprintf(
                    stderr_file(),
                    b"Usage: %s <file> <table>\n\0".as_ptr() as *const c_char,
                    argv0.as_ptr(),
                );
                std::process::exit(1);
            }
        };

        let c_database = CString::new(args.database.as_str()).unwrap();
        let c_table = CString::new(table.as_str()).unwrap();

        let mut i: c_uint;
        let mdb: *mut MdbHandle;
        let mut entry: *mut MdbCatalogEntry;
        let mut found = 0;

        mdb = mdb_open(c_database.as_ptr() as *mut c_char, MdbFileFlags::MDB_NOFLAGS);

        mdb_read_catalog(mdb, MDB_TABLE);

        let mut ii: c_uint = 0;
        while ii < (*mdb).num_catalog {
            i = ii;
            entry = g_ptr_array_index((*mdb).catalog, i as usize) as *mut MdbCatalogEntry;
            if (*entry).object_type == MDB_TABLE
                && libc::strcmp((*entry).object_name.as_ptr(), c_table.as_ptr()) == 0
            {
                mdb_table_dump(entry);
                found += 1;
            }
            ii += 1;
        }

        if found == 0 {
            libc::fprintf(
                stderr_file(),
                b"No table named %s found.\n\0".as_ptr() as *const c_char,
                c_table.as_ptr(),
            );
        }
        mdb_close(mdb);
        0
    }
}
