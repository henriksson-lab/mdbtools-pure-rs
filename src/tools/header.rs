//! `header` subcommand (original `mdb-header`).
//!
//! Dumps C headers for an existing database, creating three files in the
//! current directory: `types.h`, `dumptypes.h`, `dumptypes.c`.
//!
//! Ported from `mdbtools/src/util/mdb-header.c` (orphaned reference:
//! `src/util/mdb-header.rs`).

use std::os::raw::{c_char, c_uint};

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

unsafe fn stderr_file() -> *mut libc::FILE {
    extern "C" {
        static mut stderr: *mut libc::FILE;
    }
    stderr
}

/// void copy_header (FILE *f)
unsafe fn copy_header(f: *mut libc_FILE) {
    libc::fprintf(f, b"/******************************************************************/\n\0".as_ptr() as *const c_char);
    libc::fprintf(f, b"/* THIS IS AN AUTOMATICALLY GENERATED FILE.  DO NOT EDIT IT!!!!!! */\n\0".as_ptr() as *const c_char);
    libc::fprintf(f, b"/******************************************************************/\n\0".as_ptr() as *const c_char);
}

pub fn run(args: Args) -> i32 {
    unsafe {
        let file = std::ffi::CString::new(args.file).unwrap();

        let mut j: c_uint;
        let mut k: c_uint;
        let mut unsupported: c_uint = 0;
        let mdb: *mut MdbHandle;
        let mut entry: *mut MdbCatalogEntry;
        let mut table: *mut MdbTableDef;
        let mut col: *mut MdbColumn;
        let typesfile: *mut libc_FILE;
        let headerfile: *mut libc_FILE;
        let cfile: *mut libc_FILE;

        libc::fputs(
            b"mdb-header is deprecated and will disappear in a future version of mdbtools.\n\0"
                .as_ptr() as *const c_char,
            stderr_file(),
        );
        libc::fputs(
            b"Please drop us a line if you have any use of it.\n\0".as_ptr() as *const c_char,
            stderr_file(),
        );
        libc::fputs(
            b"See https://github.com/mdbtools/mdbtools/issues/197\n\0".as_ptr() as *const c_char,
            stderr_file(),
        );
        libc::fputs(b"\n\0".as_ptr() as *const c_char, stderr_file());

        /* open the database */

        mdb = mdb_open(file.as_ptr(), MdbFileFlags::MDB_NOFLAGS);
        if mdb.is_null() {
            return 1;
        }

        typesfile = libc::fopen(
            b"types.h\0".as_ptr() as *const c_char,
            b"w\0".as_ptr() as *const c_char,
        );
        headerfile = libc::fopen(
            b"dumptypes.h\0".as_ptr() as *const c_char,
            b"w\0".as_ptr() as *const c_char,
        );
        cfile = libc::fopen(
            b"dumptypes.c\0".as_ptr() as *const c_char,
            b"w\0".as_ptr() as *const c_char,
        );

        copy_header(typesfile);
        copy_header(headerfile);
        libc::fprintf(headerfile, b"#include \"types.h\"\n\0".as_ptr() as *const c_char);
        copy_header(cfile);
        libc::fprintf(cfile, b"#include <stdio.h>\n\0".as_ptr() as *const c_char);
        libc::fprintf(cfile, b"#include \"dumptypes.h\"\n\0".as_ptr() as *const c_char);

        /* read the catalog */

        mdb_read_catalog(mdb, MDB_TABLE);

        /* loop over each entry in the catalog */

        let mut ii: c_uint = 0;
        while ii < (*mdb).num_catalog {
            entry = g_ptr_array_index((*mdb).catalog, ii as usize) as *mut MdbCatalogEntry;

            if mdb_is_user_table(entry) == 0 {
                ii += 1;
                continue;
            }

            let object_name = (*entry).object_name.as_ptr();

            libc::fprintf(
                typesfile,
                b"typedef struct _%s\n\0".as_ptr() as *const c_char,
                object_name,
            );
            libc::fprintf(typesfile, b"{\n\0".as_ptr() as *const c_char);

            libc::fprintf(
                headerfile,
                b"void dump_%s (%s x);\n\0".as_ptr() as *const c_char,
                object_name,
                object_name,
            );
            libc::fprintf(
                cfile,
                b"void dump_%s (%s x)\n{\n\0".as_ptr() as *const c_char,
                object_name,
                object_name,
            );
            libc::fprintf(
                cfile,
                b"\tfprintf (stdout, \"**************** %s ****************\\n\");\n\0".as_ptr()
                    as *const c_char,
                object_name,
            );
            table = mdb_read_table(entry);
            if table.is_null() {
                libc::fprintf(
                    stderr_file(),
                    b"Error: Table %s does not exist in this database.\n\0".as_ptr()
                        as *const c_char,
                    object_name,
                );
                /* Don't bother clean up memory before exit */
                std::process::exit(1);
            }

            /* get the columns */
            mdb_read_columns(table);

            /* loop over the columns, dumping the names and types */

            let mut kk: c_uint = 0;
            while kk < (*table).num_cols {
                k = kk;
                col = g_ptr_array_index((*table).columns, k as usize) as *mut MdbColumn;
                libc::fprintf(cfile, b"\tfprintf (stdout, \"x.\0".as_ptr() as *const c_char);
                let mut jj: c_uint = 0;
                while (jj as usize) < libc::strlen((*col).name.as_ptr()) {
                    j = jj;
                    libc::fprintf(
                        cfile,
                        b"%c\0".as_ptr() as *const c_char,
                        libc::tolower((*col).name[j as usize] as std::os::raw::c_int),
                    );
                    jj += 1;
                }
                libc::fprintf(cfile, b" = \");\n\0".as_ptr() as *const c_char);
                match (*col).col_type {
                    x if x == MDB_INT => {
                        libc::fprintf(typesfile, b"\tint\t\0".as_ptr() as *const c_char);
                        libc::fprintf(cfile, b"\tdump_int (x.\0".as_ptr() as *const c_char);
                    }
                    x if x == MDB_LONGINT => {
                        libc::fprintf(typesfile, b"\tlong\t\0".as_ptr() as *const c_char);
                        libc::fprintf(cfile, b"\tdump_long (x.\0".as_ptr() as *const c_char);
                    }
                    x if x == MDB_TEXT || x == MDB_MEMO => {
                        libc::fprintf(typesfile, b"\tchar *\t\0".as_ptr() as *const c_char);
                        libc::fprintf(cfile, b"\tdump_string (x.\0".as_ptr() as *const c_char);
                    }
                    _ => {
                        libc::fprintf(
                            stderr_file(),
                            b"ERROR: unsupported type: 0x%02x\n\0".as_ptr() as *const c_char,
                            (*col).col_type,
                        );
                        unsupported = 1;
                    }
                }
                let mut jj2: c_uint = 0;
                while (jj2 as usize) < libc::strlen((*col).name.as_ptr()) {
                    let jc = jj2;
                    libc::fprintf(
                        typesfile,
                        b"%c\0".as_ptr() as *const c_char,
                        libc::tolower((*col).name[jc as usize] as std::os::raw::c_int),
                    );
                    libc::fprintf(
                        cfile,
                        b"%c\0".as_ptr() as *const c_char,
                        libc::tolower((*col).name[jc as usize] as std::os::raw::c_int),
                    );
                    jj2 += 1;
                }
                libc::fprintf(typesfile, b";\n\0".as_ptr() as *const c_char);
                libc::fprintf(cfile, b");\n\0".as_ptr() as *const c_char);
                kk += 1;
            }

            libc::fprintf(
                typesfile,
                b"\n} %s ;\n\0".as_ptr() as *const c_char,
                object_name,
            );
            libc::fprintf(typesfile, b"\n\0".as_ptr() as *const c_char);
            libc::fprintf(cfile, b"}\n\n\0".as_ptr() as *const c_char);

            mdb_free_tabledef(table);
            ii += 1;
        }

        libc::fclose(headerfile);
        libc::fclose(typesfile);
        libc::fclose(cfile);

        mdb_close(mdb);

        // Original `main` does `exit(unsupported)`; preserve this exit code.
        unsupported as i32
    }
}
