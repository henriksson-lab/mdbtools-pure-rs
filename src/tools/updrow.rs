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

/// Lenient C-style atoi: skip leading whitespace, accept optional sign, then
/// read decimal digits until non-digit.
fn cstr_atoi(s: &[u8]) -> i32 {
    let mut i = 0usize;
    while i < s.len() && s[i].is_ascii_whitespace() {
        i += 1;
    }
    let mut neg = false;
    if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
        neg = s[i] == b'-';
        i += 1;
    }
    let mut n: i32 = 0;
    while i < s.len() && s[i].is_ascii_digit() {
        n = n.wrapping_mul(10).wrapping_add((s[i] - b'0') as i32);
        i += 1;
    }
    if neg {
        n.wrapping_neg()
    } else {
        n
    }
}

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
    raw: *mut MdbColumn,
    name: String,
}

impl UpdateColumn {
    fn matches_ascii_case(&self, name: &[u8]) -> bool {
        self.name.as_bytes().eq_ignore_ascii_case(name)
    }
}

/// int main(int argc, char **argv)
pub fn run(args: Args) -> i32 {
    let mut data = RawBuffer::new(255);

    let mut db = match Db::open_writable(&args.database) {
        Ok(db) => db,
        Err(_) => return 1,
    };
    if let Some(table_owner) = db.read_table(&args.table) {
        let table_raw = table_owner.as_raw();
        let mdb_raw = table_owner.as_raw_handle();
        let columns: Vec<UpdateColumn> = (&table_owner)
            .into_iter()
            .map(|col| UpdateColumn {
                raw: col.as_raw(),
                name: col.name().to_owned(),
            })
            .collect();
        // SAFETY: `mdb_raw`/`table_raw` are the live, disjoint handle and
        // table-def owned by `table_owner`.
        mdb_read_indices(unsafe { &mut *mdb_raw }, unsafe { &mut *table_raw });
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
            None => (updstr, b"".as_slice()),
        };
        // SAFETY: `data` outlives the use of the bound column below; `table_raw`
        // is live.
        let colnum = unsafe { data.bind_by_bytes(&mut *table_raw, colname, None) };
        // C: printf("column %d\n", colnum);
        println!("column {colnum}");
        read_to_row(
            unsafe { &mut *mdb_raw },
            unsafe { &mut *table_raw },
            args.sargs.as_bytes(),
            &columns,
        );
        // C: printf("current value of %s is %s, changing to %s\n", colname, data, colval);
        {
            let stdout = std::io::stdout();
            let mut stdout = stdout.lock();
            let _ = stdout.write_all(b"current value of ");
            let _ = stdout.write_all(colname);
            let _ = stdout.write_all(b" is ");
            let _ = stdout.write_all(data.cstr_slice());
            let _ = stdout.write_all(b", changing to ");
            let _ = stdout.write_all(colval);
            let _ = stdout.write_all(b"\n");
        }

        data.set_value(colval);
        // SAFETY: `mdb_raw`/`table_raw` are live and disjoint.
        unsafe {
            mdb_update_row(&mut *mdb_raw, &mut *table_raw);
        }
    }

    0
}

/// void read_to_row(MdbTableDef *table, char *sargname)
fn read_to_row(mdb: &mut MdbHandle, table: &mut MdbTableDef, sargname: &[u8], columns: &[UpdateColumn]) {
    let mut sarg = MdbSargNode::default();

    if !sargname.is_empty() {
        let mut parts = sargname.split(|&b| b == b' ').filter(|p| !p.is_empty());
        let sargcol = parts.next().unwrap_or_default();
        // `columns` is built in table-column order, so the slice position is
        // the column's index within `table.columns`.
        if let Some(ci) = columns.iter().position(|col| col.matches_ascii_case(sargcol)) {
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
        sarg.value = MdbValue::Int(cstr_atoi(sargval));
        table.sarg_tree = Some(std::ptr::NonNull::from(&mut sarg));

        // mdb_add_sarg_by_name(table, sargcol, &sarg);
    }

    mdb_rewind_table(table);
    // SAFETY: `mdb`/`table` are live handles for the scan.
    if { mdb_fetch_row(mdb, table) } != 0 {
        // C: printf("row found at page %d row %d\n", cur_phys_pg, cur_row);
        println!(
            "row found at page {} row {}",
            table.cur_phys_pg, table.cur_row
        );
    }
    table.sarg_tree = None;
}
