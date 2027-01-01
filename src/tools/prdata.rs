//! `prdata` subcommand — dump a table's row data.
//!
//! Ported from the original `prdata.c`:
//!
//! ```c
//! main(argc, argv):
//!   if (argc<2) usage; exit(1)
//!   mdb = mdb_open(argv[1], MDB_NOFLAGS);
//!   table = mdb_read_table_by_name(mdb, argv[2], MDB_TABLE);
//!   if (table) { mdb_read_columns(&mut *table); mdb_data_dump(&mut *table);
//!                mdb_free_tabledef(table); }
//!   mdb_close(mdb); return 0;
//! ```
//!
//! Positionals: `<database> <table>`. The C usage check (`argc<2`) is laxer
//! than the actual usage (it dereferences `argv[2]`), so we require both.

use crate::safe::Db;

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Database file
    pub database: String,
    /// Table name
    pub table: String,
}

pub fn run(args: Args) -> i32 {
    let mut db = match Db::open(&args.database) {
        Ok(db) => db,
        Err(e) => return super::util::report_error(e),
    };

    if let Some(mut table) = db.read_table(&args.table) {
        for values in table.rows() {
            for (idx, value) in values.into_iter().enumerate() {
                outputln!("column {} is {}", idx + 1, value);
            }
        }
    } else {
        return 1;
    }

    i32::from(db.handle_mut().read_error.is_some())
}
