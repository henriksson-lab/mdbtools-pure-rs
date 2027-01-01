//! `prindex` subcommand — walk an index.
//!
//! Ported from the original `prindex.c`:
//!
//! ```c
//! main(argc, argv):
//!   if (argc<4) usage; exit(1)
//!   if (!(mdb = mdb_open(argv[1], MDB_NOFLAGS))) {
//!       fprintf(stderr,"Unable to open database.\n"); exit(1); }
//!   table = mdb_read_table_by_name(mdb, argv[2], MDB_TABLE);
//!   if (table) {
//!       mdb_read_columns(&mut *table); mdb_read_indices(&mut *mdb, &mut *table);
//!       for (j=0;j<table->num_idxs;j++) {
//!           idx = table->indices[j];
//!           if (!strcmp(idx->name, argv[3])) walk_index(mdb, idx);
//!       }
//!       mdb_free_tabledef(table);
//!   } else fprintf(stderr,"No table named %s found.\n", argv[2]);
//!   mdb_close(mdb); return 0;
//! ```
//!
//! Positionals: `<database> <table> <index>`.

use std::ffi::CString;

use crate::libmdb::data::*;
use crate::libmdb::file::{mdb_clone_handle, mdb_read_pg};
use crate::libmdb::index::*;
use crate::libmdb::write::*;
use crate::mdbtools::*;
use crate::safe::Db;
// `extern char idx_to_text[];` in the C source references the table defined in
// the library's index module. Unused by the body but kept for fidelity.
#[allow(unused_imports)]
use crate::libmdb::index::idx_to_text;

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Database file
    pub database: String,
    /// Table name
    pub table: String,
    /// Index name
    pub index: String,
}

pub fn run(args: Args) -> i32 {
    let idxname = args.index.as_bytes();

    let mut db = match Db::open(&args.database) {
        Ok(db) => db,
        Err(_) => {
            eprintln!("Unable to open database.");
            return 1;
        }
    };
    if let Some(mut table_owner) = db.read_table(&args.table) {
        let (mdb, table) = table_owner.handle_and_def();
        if !mdb_read_indices(mdb, table) {
            return 1;
        }
        if let Some(j) = table
            .indices
            .iter()
            .position(|idx| idx.name_bytes() == idxname)
        {
            let mut idx = table.indices.remove(j);
            walk_index(mdb, &mut idx, table);
            table.indices.insert(j, idx);
            return i32::from(mdb.read_error.is_some());
        }
        eprintln!("No index named {} found.", args.index);
        return 1;
    } else {
        // C: fprintf(stderr, "No table named %s found.\n", argv[2]);
        eprintln!("No table named {} found.", args.table);
    }

    1
}

fn table_column(table: &MdbTableDef, one_based_idx: usize) -> Option<&MdbColumn> {
    table
        .columns
        .iter()
        .map(|b| b.as_ref())
        .nth(one_based_idx.checked_sub(1)?)
}

/// char *page_name(int page_type)
pub fn page_name(page_type: i32) -> &'static str {
    match page_type {
        0x00 => "Database Properties",
        0x01 => "Data",
        0x02 => "Table Definition",
        0x03 => "Index",
        0x04 => "Index Leaf",
        0x05 => "Page Usage",
        _ => "Unknown",
    }
}

/// void check_row(MdbHandle *mdb, MdbIndex *idx, u32 pg, int row)
pub fn check_row(
    mdb: &mut MdbHandle,
    idx: &mut MdbIndex,
    table: &mut MdbTableDef,
    pg: u32,
    row: i32,
) {
    let mut fields: Vec<_> = (0..table.columns.len())
        .map(|_| MdbField::default())
        .collect();
    let (mut row_start, mut row_size) = (0, 0);
    if mdb_read_pg(mdb, pg as u64) == 0
        || mdb_find_row(mdb, row, &mut row_start, &mut row_size) != 0
    {
        return;
    }
    let n = mdb_crack_row(mdb, table, row_start, row_size, &mut fields);
    if n < 0 {
        return;
    }
    fields.truncate(n as usize);
    for &key_col in idx.key_col_num.iter().take(idx.num_keys as usize) {
        let Some(col) = table_column(table, key_col as usize) else {
            continue;
        };
        let Some(field) = fields.iter().find(|f| f.colnum + 1 == key_col as i32) else {
            eprintln!("ERROR Lost field #{key_col}");
            continue;
        };
        if field.siz < 0 || field.is_null != 0 || col.col_type != MDB_TEXT {
            continue;
        }
        let data = field.value.to_disk_bytes(col.col_type);
        let mut buf = [0; 256];
        let count = data.len().min(field.siz as usize).min(buf.len() - 1);
        buf[..count].copy_from_slice(&data[..count]);
        mdb_index_hash_text(mdb, &buf, &mut [0; 256]);
    }
}

/// void walk_index(MdbHandle *mdb, MdbIndex *idx)
pub fn walk_index(mdb: &mut MdbHandle, idx: &mut MdbIndex, table: &mut MdbTableDef) {
    let mut pg: u32 = 0;
    let mut row: u16 = 0;
    let mut chain = MdbIndexChain::default();

    // #if 0 ... (disabled sarg setup in the original) ... #endif

    // C: printf("name %s\n", idx->name);
    //    printf("root page %lu\n", (unsigned long)idx->first_pg);
    let idx_ref: &MdbIndex = idx;
    let name_slice = idx_ref.name_bytes();
    {
        use std::io::Write;
        let stdout = std::io::stdout();
        let mut stdout = stdout.lock();
        let _ = stdout.write_all(b"name ");
        let _ = stdout.write_all(name_slice);
        let _ = stdout.write_all(b"\n");
    }
    let first_pg = idx_ref.first_pg;
    use std::io::Write;
    if writeln!(std::io::stdout(), "root page {}", first_pg as u64).is_err() {
        mdb.read_error = Some("Failed to print page".into());
        return;
    }
    /* clone the handle to search the index, and use the original to read
     * the data */
    // `mdb_clone_handle` returns a fresh Box::into_raw'ed clone, which
    // `Db::from_raw` takes ownership of (closed on drop).
    let Ok(mut idx_db) = Db::from_box(mdb_clone_handle(mdb)) else {
        mdb.read_error = Some("Failed to clone index reader".into());
        return;
    };
    let mdbidx = idx_db.handle_mut();
    mdb_read_pg(mdbidx, first_pg as u64);
    //printf("page type %02x %s\n", mdbidx->pg_buf[0], page_name(mdbidx->pg_buf[0]));
    while {
        mdb_index_find_next(
            mdbidx,
            idx,
            &mut table.columns,
            &mut chain,
            &mut pg,
            &mut row,
        )
    } != 0
    {
        // C: printf("row = %d pg = %lu\n", row, (unsigned long)pg);
        if writeln!(std::io::stdout(), "row = {} pg = {}", row as i32, pg as u64).is_err() {
            mdb.read_error = Some("Failed to print index".into());
            return;
        }
        check_row(mdb, idx, table, pg, row as i32);
    }
}
