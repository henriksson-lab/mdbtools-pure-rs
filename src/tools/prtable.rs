//! `prtable` subcommand — dump a table definition.
//!
//! Ported from `mdbtools/src/util/prtable.c`.
//! C usage: `prtable <file> <table>`.

use std::ffi::CString;
use std::os::raw::c_char;

use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
use crate::libmdb::table::*;
use crate::libmdb::catalog::*;

/// Compare a NUL-terminated C string with another NUL-terminated C string.
unsafe fn cstr_eq(a: *const c_char, b: *const c_char) -> bool {
    let mut i = 0usize;
    loop {
        let ca = *a.add(i) as u8;
        let cb = *b.add(i) as u8;
        if ca != cb {
            return false;
        }
        if ca == 0 {
            return true;
        }
        i += 1;
    }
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
        // C requires argc>=3, i.e. both <file> and <table>; otherwise it prints
        // the usage and exits 1.
        let table = match args.table {
            Some(t) => t,
            None => {
                eprintln!("Usage: prtable <file> <table>");
                std::process::exit(1);
            }
        };

        let c_database = CString::new(args.database.as_str()).unwrap();
        let c_table = CString::new(table.as_str()).unwrap();

        let mut found = 0;

        let mdb = mdb_open(c_database.as_ptr() as *mut c_char, MdbFileFlags::MDB_NOFLAGS);

        mdb_read_catalog(mdb, MDB_TABLE);

        let mut out = std::io::stdout().lock();
        let num_catalog = (*mdb).num_catalog;
        let catalog = (*mdb).catalog;
        for i in 0..num_catalog {
            let entry = g_ptr_array_index(catalog, i as usize) as *mut MdbCatalogEntry;
            let entry_ref: &MdbCatalogEntry = &*entry;
            if entry_ref.object_type == MDB_TABLE
                && cstr_eq(entry_ref.object_name.as_ptr(), c_table.as_ptr())
            {
                mdb_table_dump(entry, &mut out);
                found += 1;
            }
        }
        drop(out);

        if found == 0 {
            // C: fprintf(stderr, "No table named %s found.\n", c_table);
            eprintln!("No table named {} found.", table);
        }
        mdb_close(mdb);
        0
    }
}
