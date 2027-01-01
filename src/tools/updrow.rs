//! `updrow` subcommand — update-row test harness.
//!
//! Ported from `mdbtools/src/util/updrow.c`.
//! C usage: `updrow <file> <table> <sargs> <updstr>`.

use std::io::Write;

use crate::libmdb::data::*;
use crate::libmdb::index::*;
use crate::libmdb::write::*;
use crate::mdbtools::*;
use crate::safe::Db;
use crate::tools::util::RawBuffer;

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Database file (opened writable)
    pub database: String,
    /// Table name
    pub table: String,
    /// Search argument: `column op value`
    pub sargs: String,
    /// Update string: `column=value`
    pub updstr: String,
}

struct UpdateColumn {
    name: String,
}

impl UpdateColumn {
    fn matches_ascii_case(&self, name: &[u8]) -> bool {
        self.name.as_bytes().eq_ignore_ascii_case(name)
    }
}

/// int main(int argc, char **argv)
pub fn run(args: Args) -> i32 {
    let mut data = RawBuffer::new(MDB_BIND_SIZE);

    let mut db = match Db::open_writable(&args.database) {
        Ok(db) => db,
        Err(e) => return super::util::report_error(e),
    };
    if let Some(mut table_owner) = db.read_table(&args.table) {
        let columns: Vec<UpdateColumn> = (&table_owner)
            .into_iter()
            .map(|col| UpdateColumn {
                name: col.name().to_owned(),
            })
            .collect();
        let (mdb, table) = table_owner.handle_and_def();
        if !mdb_read_indices(mdb, table) {
            return 1;
        }
        // C: printf("updstr %s\n", updstr);
        {
            let stdout = std::io::stdout();
            let mut stdout = stdout.lock();
            let _ = stdout.write_all(b"updstr ");
            let _ = stdout.write_all(args.updstr.as_bytes());
            let _ = stdout.write_all(b"\n");
        }

        let updstr = args.updstr.as_bytes();
        let (colname, colval) = match updstr.iter().position(|&b| b == b'=') {
            Some(pos) => (&updstr[..pos], &updstr[pos + 1..]),
            None => return 1,
        };
        let colnum = data.bind_by_bytes(table, colname, None);
        // C: printf("column %d\n", colnum);
        outputln!("column {colnum}");
        if colnum < 1
            || colval.len() >= MDB_BIND_SIZE
            || !read_to_row(mdb, table, args.sargs.as_bytes(), &columns)
        {
            eprintln!("Invalid update or no matching row");
            return 1;
        }
        // C: printf("current value of %s is %s, changing to %s\n", colname, data, colval);
        {
            let stdout = std::io::stdout();
            let mut stdout = stdout.lock();
            let _ = stdout.write_all(b"current value of ");
            let _ = stdout.write_all(colname);
            let _ = stdout.write_all(b" is ");
            let _ = stdout.write_all(data.cstr_slice(table));
            let _ = stdout.write_all(b", changing to ");
            let _ = stdout.write_all(colval);
            let _ = stdout.write_all(b"\n");
        }

        let col = &table.columns[colnum as usize - 1];
        let value = std::str::from_utf8(colval).ok();
        let encoded = match col.col_type {
            MDB_TEXT => super::import::encode_text(mdb, colval, col.col_size),
            MDB_BYTE => value.and_then(|s| s.parse::<u8>().ok()).map(|v| vec![v]),
            MDB_INT => value
                .and_then(|s| s.parse::<i16>().ok())
                .map(|v| v.to_le_bytes().to_vec()),
            MDB_LONGINT => value
                .and_then(|s| s.parse::<i32>().ok())
                .map(|v| v.to_le_bytes().to_vec()),
            _ => None,
        };
        let Some(bytes) = encoded.filter(|b| b.len() < MDB_BIND_SIZE) else {
            eprintln!("Unsupported or invalid update value");
            return 1;
        };
        data.set_value(table, &bytes);
        return i32::from(mdb_update_row(mdb, table) == 0);
    }

    1
}

/// void read_to_row(MdbTableDef *table, char *sargname)
fn read_to_row(
    mdb: &mut MdbHandle,
    table: &mut MdbTableDef,
    sargname: &[u8],
    columns: &[UpdateColumn],
) -> bool {
    let mut sarg = MdbSargNode::default();

    if !sargname.is_empty() {
        let mut parts = sargname.split(|&b| b == b' ').filter(|p| !p.is_empty());
        let sargcol = parts.next().unwrap_or_default();
        // `columns` is built in table-column order, so the slice position is
        // the column's index within `table.columns`.
        if let Some(ci) = columns
            .iter()
            .position(|col| col.matches_ascii_case(sargcol))
        {
            sarg.col = Some(ci);
        }

        let sargop = parts.next().unwrap_or_default();
        let sargval = parts.next().unwrap_or_default();
        // C: printf("col %s op %s val %s\n", sargcol, sargop, sargval);
        {
            let stdout = std::io::stdout();
            let mut stdout = stdout.lock();
            let _ = stdout.write_all(b"col ");
            let _ = stdout.write_all(sargcol);
            let _ = stdout.write_all(b" op ");
            let _ = stdout.write_all(sargop);
            let _ = stdout.write_all(b" val ");
            let _ = stdout.write_all(sargval);
            let _ = stdout.write_all(b"\n");
        }

        sarg.op = MDB_EQUAL; /* only support = for now, sorry */
        if !sarg
            .col
            .is_some_and(|i| matches!(table.columns[i].col_type, MDB_BYTE | MDB_INT | MDB_LONGINT))
            || sargop != b"="
            || parts.next().is_some()
        {
            return false;
        }
        let Some(value) = std::str::from_utf8(sargval)
            .ok()
            .and_then(|s| s.parse().ok())
        else {
            return false;
        };
        sarg.value = MdbValue::Int(value);
        table.sarg_tree = Some(Box::new(sarg));

        // mdb_add_sarg_by_name(table, sargcol, &sarg);
    }

    mdb_rewind_table(table);
    // SAFETY: `mdb`/`table` are live handles for the scan.
    let found = mdb_fetch_row(mdb, table) != 0;
    if found {
        // C: printf("row found at page %d row %d\n", cur_phys_pg, cur_row);
        let _ = writeln!(
            std::io::stdout(),
            "row found at page {} row {}",
            table.cur_phys_pg,
            table.cur_row
        );
    }
    table.sarg_tree = None;
    found
}
