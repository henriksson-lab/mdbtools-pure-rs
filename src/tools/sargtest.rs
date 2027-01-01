//! `sargtest` subcommand — search-argument test harness.
//!
//! Ported from `mdbtools/src/util/sargtest.c`. The C `main()` ignores argv
//! entirely and hardcodes `Northwind.mdb` / `Orders` with a fixed sarg on the
//! `ShipName` column. We accept optional positionals to preserve the CLI shape,
//! but (faithfully) ignore them.

use std::io::Write;

use crate::libmdb::data::{mdb_fetch_row, mdb_rewind_table};
use crate::libmdb::sargs::*;
use crate::mdbtools::*;
use crate::safe::Db;
use crate::tools::util::{write_cstr_bytes, BindBuffers};

const TABLE_NAME: &std::ffi::CStr = c"Orders";
const MDB_FILE: &std::ffi::CStr = c"Northwind.mdb";
const DELIMETER: &[u8] = b"\t";

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Ignored: the C harness hardcodes `Northwind.mdb` / `Orders`.
    #[arg(trailing_var_arg = true)]
    pub ignored: Vec<String>,
}

/// main(int argc, char **argv)
pub fn run(_args: Args) -> i32 {
    // (argc/argv are unused in the original main.)
    let mut db = match Db::open(MDB_FILE.to_str().unwrap_or("Northwind.mdb")) {
        Ok(db) => db,
        Err(_) => {
            return 1;
        }
    };

    let Some(mut table) = db.read_table(TABLE_NAME.to_str().unwrap_or("Orders")) else {
        return 1;
    };

    let column_names: Vec<String> = (&table)
        .into_iter()
        .map(|col| col.name().to_owned())
        .collect();
    let (mdb, table_def) = table.handle_and_def();
    print_table(mdb, table_def, &column_names)
}

/// void print_table(MdbTableDef *table)
fn print_table(mdb: &mut MdbHandle, table: &mut MdbTableDef, column_names: &[String]) -> i32 {
    if column_names.is_empty() {
        return 1;
    }
    let mut sarg = MdbSarg {
        op: MDB_EQUAL,
        value: MdbValue::Text(b"Reggiani Caseifici".to_vec()),
    };
    mdb_add_sarg_by_name_bytes(table, b"ShipName", &mut sarg);

    mdb_rewind_table(table);

    // Bind one Rust-owned buffer per column. The raw layer borrows these
    // pointers across the fetch loop, so the buffers stay alive until scanning
    // is complete.
    let num_cols = table.num_cols;
    let mut bound_values = BindBuffers::new(num_cols as usize, MDB_BIND_SIZE);
    if let Err(column) = bound_values.bind_all_values_only(table) {
        // C: fprintf(stderr, "Failed to bind column {}", j+1);
        eprintln!("Failed to bind column {column}");
        return 1;
    }

    /* print header */
    let stdout = std::io::stdout();
    let mut stdout = stdout.lock();
    let _ = stdout.write_all(column_names[0].as_bytes());
    for name in column_names.iter().skip(1) {
        let _ = stdout.write_all(DELIMETER);
        let _ = stdout.write_all(name.as_bytes());
    }
    let _ = stdout.write_all(b"\n");
    drop(stdout);

    /* print each row */
    // SAFETY: `mdb`/`table` are live; bound buffers remain valid for the scan.
    while { mdb_fetch_row(mdb, table) } != 0 {
        let stdout = std::io::stdout();
        let mut stdout = stdout.lock();
        write_cstr_bytes(&mut stdout, bound_values.value_bytes(table, 0));
        for j in 1..num_cols {
            let _ = stdout.write_all(DELIMETER);
            write_cstr_bytes(&mut stdout, bound_values.value_bytes(table, j as usize));
        }
        let _ = stdout.write_all(b"\n");
    }
    i32::from(mdb.read_error.is_some())
}
