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
    let idxname = CString::new(args.index).unwrap();

    let mut db = match Db::open(&args.database) {
        Ok(db) => db,
        Err(_) => {
            eprintln!("Unable to open database.");
            std::process::exit(1);
        }
    };
    let mdb_raw = db.as_raw();

    if let Some(table_owner) = db.read_table(&args.table) {
        let table_raw = table_owner.as_raw();
        // SAFETY: `mdb_raw`/`table_raw` are the live handle/table owned by `db`
        // and `table_owner` respectively; no other live alias exists here.
        let mdb: &mut MdbHandle = unsafe { &mut *mdb_raw };
        let table: &mut MdbTableDef = unsafe { &mut *table_raw };
        mdb_read_indices(mdb, table);
        for idx in table_indices(table) {
            // SAFETY: `idx` aliases an entry in `table.indices`; the upstream
            // tool deliberately walks the index while reading the same table.
            // `mdb_raw`/`idx`/`table_raw` are all live for the duration.
            let idx_ref = unsafe { &mut *idx };
            if idx_ref.name() == idxname.as_c_str() {
                let mdb_ref = unsafe { &mut *mdb_raw };
                let table_ref = unsafe { &mut *table_raw };
                walk_index(mdb_ref, idx_ref, table_ref);
            }
        }
    } else {
        // C: fprintf(stderr, "No table named %s found.\n", argv[2]);
        eprintln!("No table named {} found.", args.table);
    }

    0
}

fn table_indices(table: &MdbTableDef) -> std::vec::IntoIter<*mut MdbIndex> {
    (*table)
        .indices
        .iter()
        .map(|idx| idx as *const MdbIndex as *mut MdbIndex)
        .collect::<Vec<_>>()
        .into_iter()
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
    let mut fields: [MdbField; 256] = std::array::from_fn(|_| MdbField::default());
    let mut row_start: i32 = 0;
    let mut row_size: usize = 0;
    let mut buf: [u8; 256] = [0; 256];
    let mut key: [u8; 256] = [0; 256];

    mdb_read_pg(mdb, pg as u64);
    mdb_find_row(mdb, row, &mut row_start, &mut row_size);

    // NOTE: upstream prindex.c passes `row_start + row_size - 1` here, but
    // mdb_crack_row's third argument is the row *size* (as documented and as
    // every other caller, e.g. data.c's mdb_read_row, uses it). The upstream
    // form double-counts row_start and yields a bogus row_end, reading past the
    // row (UB in C; a crash here). Pass the actual row size. (Fix preserved.)
    let num_fields = mdb_crack_row(mdb, table, row_start, row_size, &mut fields) as u32;
    let num_keys = idx.num_keys;
    for i in 0..num_keys {
        let key_col = idx.key_col_num[i as usize];
        let Some(col_ref) = table_column(table, key_col as usize) else {
            eprintln!("ERROR Lost column {}", key_col as i32);
            continue;
        };
        if col_ref.col_type == MDB_TEXT {
            mdb_index_hash_text(mdb, &buf, &mut key);
        }
        let elem = (0..num_fields).find(|&j| fields[j as usize].colnum + 1 == key_col as i32);
        let elem = match elem {
            Some(j) => j as usize,
            None => {
                // C: fprintf(stderr, "ERROR Lost field #%d\n", key_col);
                eprintln!("ERROR Lost field #{}", key_col as i32);
                continue;
            }
        };
        //j = idx->key_col_num[i];
        // C: strncpy(buf, fields[elem].value, fields[elem].siz);
        //    buf[fields[elem].siz] = 0;
        // Note: C strncpy stops at first NUL in the source and pads the rest
        // with NUL up to n. The original code then forcibly NUL-terminates at
        // position `siz`. Mirror that byte-for-byte.
        let siz = fields[elem].siz as usize;
        let src = fields[elem].value.to_disk_bytes(col_ref.col_type);
        let mut k = 0usize;
        let mut hit_nul = false;
        while k < siz {
            if hit_nul {
                buf[k] = 0;
            } else {
                let b = src.get(k).copied().unwrap_or(0);
                buf[k] = b;
                if b == 0 {
                    hit_nul = true;
                }
            }
            k += 1;
        }
        buf[siz] = 0;
        //fprintf(stdout, "elem %d %d column %d %s %s\n",elem, fields[elem].colnum, idx->key_col_num[i], col->name, buf);
        if col_ref.col_type == MDB_TEXT {
            // fprintf(stdout, "%s = %s \n", buf, key);
        }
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
    println!("root page {}", first_pg as u64);
    /* clone the handle to search the index, and use the original to read
     * the data */
    // SAFETY: `mdb` is a live handle; `mdb_clone_handle` returns a fresh
    // Box::into_raw'ed clone, which `Db::from_raw` takes ownership of.
    let idx_db = Db::from_raw(mdb_clone_handle(mdb));
    let mdbidx = idx_db.as_raw();
    // SAFETY: `mdbidx` is the live handle owned by `idx_db`; no other alias
    // exists, so reborrowing it mutably is sound.
    let mdbidx: &mut MdbHandle = unsafe { &mut *mdbidx };
    mdb_read_pg(mdbidx, first_pg as u64);
    //printf("page type %02x %s\n", mdbidx->pg_buf[0], page_name(mdbidx->pg_buf[0]));
    // SAFETY: all arguments are live; `mdb_index_find_next` only reads via the
    // supplied references.
    while {
        mdb_index_find_next(mdbidx, idx, &table.columns, &mut chain, &mut pg, &mut row)
    } != 0
    {
        // C: printf("row = %d pg = %lu\n", row, (unsigned long)pg);
        println!("row = {} pg = {}", row as i32, pg as u64);
        check_row(mdb, idx, table, pg, row as i32);
    }
}
