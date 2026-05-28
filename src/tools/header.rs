//! `header` subcommand (original `mdb-header`).
//!
//! Dumps C headers for an existing database, creating three files in the
//! current directory: `types.h`, `dumptypes.h`, `dumptypes.c`.
//!
//! Ported from `mdbtools/src/util/mdb-header.c` (orphaned reference:
//! `src/util/mdb-header.rs`).

use std::ffi::CStr;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::os::raw::c_uint;

use crate::libmdb::catalog::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
use crate::libmdb::table::*;
use crate::mdbtools::*;

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Database file
    #[arg(value_name = "file")]
    file: String,
}

/// void copy_header (FILE *f)
fn copy_header<W: Write>(f: &mut W) {
    let _ = f.write_all(b"/******************************************************************/\n");
    let _ = f.write_all(b"/* THIS IS AN AUTOMATICALLY GENERATED FILE.  DO NOT EDIT IT!!!!!! */\n");
    let _ = f.write_all(b"/******************************************************************/\n");
}

pub fn run(args: Args) -> i32 {
    unsafe {
        let file = std::ffi::CString::new(args.file).unwrap();

        let mut unsupported: c_uint = 0;
        let mdb: *mut MdbHandle;
        let mut entry: *mut MdbCatalogEntry;
        let mut table: *mut MdbTableDef;

        eprintln!("mdb-header is deprecated and will disappear in a future version of mdbtools.");
        eprintln!("Please drop us a line if you have any use of it.");
        eprintln!("See https://github.com/mdbtools/mdbtools/issues/197");
        eprintln!();

        /* open the database */

        mdb = mdb_open(file.as_ptr(), MdbFileFlags::MDB_NOFLAGS);
        if mdb.is_null() {
            return 1;
        }

        let mut typesfile = match File::create("types.h") {
            Ok(f) => BufWriter::new(f),
            Err(_) => return 1,
        };
        let mut headerfile = match File::create("dumptypes.h") {
            Ok(f) => BufWriter::new(f),
            Err(_) => return 1,
        };
        let mut cfile = match File::create("dumptypes.c") {
            Ok(f) => BufWriter::new(f),
            Err(_) => return 1,
        };

        copy_header(&mut typesfile);
        copy_header(&mut headerfile);
        let _ = headerfile.write_all(b"#include \"types.h\"\n");
        copy_header(&mut cfile);
        let _ = cfile.write_all(b"#include <stdio.h>\n");
        let _ = cfile.write_all(b"#include \"dumptypes.h\"\n");

        /* read the catalog */

        mdb_read_catalog(mdb, MDB_TABLE);

        /* loop over each entry in the catalog */

        let num_catalog = (*mdb).num_catalog;
        let catalog = (*mdb).catalog;
        for ii in 0..num_catalog {
            entry = g_ptr_array_index(catalog, ii as usize) as *mut MdbCatalogEntry;

            if mdb_is_user_table(entry) == 0 {
                continue;
            }

            let object_name_bytes = CStr::from_ptr((*entry).object_name.as_ptr()).to_bytes();

            let _ = typesfile.write_all(b"typedef struct _");
            let _ = typesfile.write_all(object_name_bytes);
            let _ = typesfile.write_all(b"\n");
            let _ = typesfile.write_all(b"{\n");

            let _ = headerfile.write_all(b"void dump_");
            let _ = headerfile.write_all(object_name_bytes);
            let _ = headerfile.write_all(b" (");
            let _ = headerfile.write_all(object_name_bytes);
            let _ = headerfile.write_all(b" x);\n");

            let _ = cfile.write_all(b"void dump_");
            let _ = cfile.write_all(object_name_bytes);
            let _ = cfile.write_all(b" (");
            let _ = cfile.write_all(object_name_bytes);
            let _ = cfile.write_all(b" x)\n{\n");

            let _ = cfile.write_all(b"\tfprintf (stdout, \"**************** ");
            let _ = cfile.write_all(object_name_bytes);
            let _ = cfile.write_all(b" ****************\\n\");\n");
            table = mdb_read_table(entry);
            if table.is_null() {
                eprint!("Error: Table ");
                std::io::stderr().write_all(object_name_bytes).ok();
                eprintln!(" does not exist in this database.");
                /* Don't bother clean up memory before exit */
                std::process::exit(1);
            }

            /* get the columns */
            mdb_read_columns(table);

            /* loop over the columns, dumping the names and types */

            let num_cols = (*table).num_cols;
            let columns = (*table).columns;
            for k in 0..num_cols {
                let col = g_ptr_array_index(columns, k as usize) as *mut MdbColumn;
                let col_ref: &MdbColumn = &*col;
                let _ = cfile.write_all(b"\tfprintf (stdout, \"x.");
                for &ch in col_ref.name.iter().take_while(|&&c| c != 0) {
                    let lc = (ch as u8).to_ascii_lowercase();
                    let _ = cfile.write_all(&[lc]);
                }
                let _ = cfile.write_all(b" = \");\n");
                match col_ref.col_type {
                    MDB_INT => {
                        let _ = typesfile.write_all(b"\tint\t");
                        let _ = cfile.write_all(b"\tdump_int (x.");
                    }
                    MDB_LONGINT => {
                        let _ = typesfile.write_all(b"\tlong\t");
                        let _ = cfile.write_all(b"\tdump_long (x.");
                    }
                    MDB_TEXT | MDB_MEMO => {
                        let _ = typesfile.write_all(b"\tchar *\t");
                        let _ = cfile.write_all(b"\tdump_string (x.");
                    }
                    _ => {
                        eprintln!("ERROR: unsupported type: 0x{:02x}", col_ref.col_type);
                        unsupported = 1;
                    }
                }
                for &ch in col_ref.name.iter().take_while(|&&c| c != 0) {
                    let lc = (ch as u8).to_ascii_lowercase();
                    let _ = typesfile.write_all(&[lc]);
                    let _ = cfile.write_all(&[lc]);
                }
                let _ = typesfile.write_all(b";\n");
                let _ = cfile.write_all(b");\n");
            }

            let _ = typesfile.write_all(b"\n} ");
            let _ = typesfile.write_all(object_name_bytes);
            let _ = typesfile.write_all(b" ;\n");
            let _ = typesfile.write_all(b"\n");
            let _ = cfile.write_all(b"}\n\n");

            mdb_free_tabledef(table);
        }

        drop(headerfile);
        drop(typesfile);
        drop(cfile);

        mdb_close(mdb);

        // Original `main` does `exit(unsupported)`; preserve this exit code.
        unsupported as i32
    }
}
