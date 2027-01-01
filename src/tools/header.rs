//! `header` subcommand (original `mdb-header`).
//!
//! Dumps C headers for an existing database, creating three files in the
//! current directory: `types.h`, `dumptypes.h`, `dumptypes.c`.
//!
//! Ported from `mdbtools/src/util/mdb-header.c` (orphaned reference:
//! `src/util/mdb-header.rs`).

use std::fs::File;
use std::io::{BufWriter, Write};

use crate::mdbtools::*;
use crate::safe::Db;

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
    let mut unsupported = 0;

    eprintln!("mdb-header is deprecated and will disappear in a future version of mdbtools.");
    eprintln!("Please drop us a line if you have any use of it.");
    eprintln!("See https://github.com/mdbtools/mdbtools/issues/197");
    eprintln!();

    let mut db = match Db::open(&args.file) {
        Ok(db) => db,
        Err(e) => return super::util::report_error(e),
    };

    let table_names: Vec<String> = match db.read_catalog(MDB_TABLE) {
        Some(catalog) => (&catalog)
            .into_iter()
            .filter(|entry| entry.is_user_table())
            .map(|entry| entry.name().to_owned())
            .collect(),
        None => return 1,
    };

    let names = [args.file.as_str(), "types.h", "dumptypes.h", "dumptypes.c"];
    for (i, name) in names.iter().enumerate() {
        if names[..i]
            .iter()
            .any(|other| super::util::same_file(other, name))
        {
            eprintln!("Conflicting output path: {name}");
            return 1;
        }
    }
    let mut typesfile = match File::create("types.h") {
        Ok(f) => super::util::CheckedWriter::new(BufWriter::new(f)),
        Err(e) => return super::util::report_error(e),
    };
    let mut headerfile = match File::create("dumptypes.h") {
        Ok(f) => super::util::CheckedWriter::new(BufWriter::new(f)),
        Err(e) => return super::util::report_error(e),
    };
    let mut cfile = match File::create("dumptypes.c") {
        Ok(f) => super::util::CheckedWriter::new(BufWriter::new(f)),
        Err(e) => return super::util::report_error(e),
    };

    copy_header(&mut typesfile);
    copy_header(&mut headerfile);
    let _ = headerfile.write_all(b"#include \"types.h\"\n");
    copy_header(&mut cfile);
    let _ = cfile.write_all(b"#include <stdio.h>\n");
    let _ = cfile.write_all(b"#include \"dumptypes.h\"\n");

    for table_name in table_names {
        let object_name_bytes = table_name.as_bytes();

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

        let table = match db.try_read_table(&table_name) {
            Ok(table) => table,
            Err(e) => return super::util::report_error(e),
        };

        for col in &table {
            let col_name_bytes = col.name().as_bytes();
            let _ = cfile.write_all(b"\tfprintf (stdout, \"x.");
            for &ch in col_name_bytes {
                let lc = ch.to_ascii_lowercase();
                let _ = cfile.write_all(&[lc]);
            }
            let _ = cfile.write_all(b" = \");\n");
            match col.col_type() {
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
                    eprintln!("ERROR: unsupported type: 0x{:02x}", col.col_type());
                    unsupported = 1;
                }
            }
            for &ch in col_name_bytes {
                let lc = ch.to_ascii_lowercase();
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
    }

    if headerfile.status() | typesfile.status() | cfile.status() != 0 {
        return 1;
    }

    // Original `main` does `exit(unsupported)`; preserve this exit code.
    unsupported
}
