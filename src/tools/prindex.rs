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
//!       mdb_read_columns(table); mdb_read_indices(table);
//!       for (j=0;j<table->num_idxs;j++) {
//!           idx = g_ptr_array_index(table->indices, j);
//!           if (!strcmp(idx->name, argv[3])) walk_index(mdb, idx);
//!       }
//!       mdb_free_tabledef(table);
//!   } else fprintf(stderr,"No table named %s found.\n", argv[2]);
//!   mdb_close(mdb); return 0;
//! ```
//!
//! Positionals: `<database> <table> <index>`.

use std::ffi::CString;
use std::os::raw::{c_char, c_int, c_uint, c_void};

use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
use crate::libmdb::table::*;
use crate::libmdb::data::*;
use crate::libmdb::index::*;
use crate::libmdb::write::*;

// `extern char idx_to_text[];` in the C source references the table defined in
// the library's index module. Unused by the body but kept for fidelity.
#[allow(unused_imports)]
use crate::libmdb::index::idx_to_text;

unsafe fn stderr_file() -> *mut libc::FILE {
    extern "C" {
        static mut stderr: *mut libc::FILE;
    }
    stderr
}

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
    unsafe {
        let db = CString::new(args.database).unwrap();
        let tbl = CString::new(args.table).unwrap();
        let idxname = CString::new(args.index).unwrap();

        let mut idx: *mut MdbIndex;

        let mdb = mdb_open(db.as_ptr() as *mut c_char, MdbFileFlags::MDB_NOFLAGS);
        if mdb.is_null() {
            libc::fprintf(stderr_file(), c"Unable to open database.\n".as_ptr());
            std::process::exit(1);
        }

        let table = mdb_read_table_by_name(mdb, tbl.as_ptr() as *mut c_char, MDB_TABLE);

        if !table.is_null() {
            mdb_read_columns(table);
            mdb_read_indices(table);
            for j in 0..(*table).num_idxs {
                idx = g_ptr_array_index((*table).indices, j as usize) as *mut MdbIndex;
                if libc::strcmp((*idx).name.as_ptr(), idxname.as_ptr()) == 0 {
                    walk_index(mdb, idx);
                }
            }
            mdb_free_tabledef(table);
        } else {
            libc::fprintf(stderr_file(), c"No table named %s found.\n".as_ptr(), tbl.as_ptr());
        }

        mdb_close(mdb);
        0
    }
}

/// char *page_name(int page_type)
pub unsafe fn page_name(page_type: c_int) -> *mut c_char {
    match page_type {
        0x00 => b"Database Properties\0".as_ptr() as *mut c_char,
        0x01 => b"Data\0".as_ptr() as *mut c_char,
        0x02 => b"Table Definition\0".as_ptr() as *mut c_char,
        0x03 => b"Index\0".as_ptr() as *mut c_char,
        0x04 => b"Index Leaf\0".as_ptr() as *mut c_char,
        0x05 => b"Page Usage\0".as_ptr() as *mut c_char,
        _ => b"Unknown\0".as_ptr() as *mut c_char,
    }
}

/// void check_row(MdbHandle *mdb, MdbIndex *idx, guint32 pg, int row)
pub unsafe fn check_row(mdb: *mut MdbHandle, idx: *mut MdbIndex, pg: guint32, row: c_int) {
    let mut fields: [MdbField; 256] = std::mem::zeroed();
    let mut row_start: c_int = 0;
    let mut row_size: usize = 0;
    let mut col: *mut MdbColumn;
    let mut buf: [gchar; 256] = [0; 256];
    let mut key: [gchar; 256] = [0; 256];
    let table: *mut MdbTableDef = (*idx).table;

    mdb_read_pg(mdb, pg as std::os::raw::c_ulong);
    mdb_find_row(mdb, row, &mut row_start, &mut row_size);

    // NOTE: upstream prindex.c passes `row_start + row_size - 1` here, but
    // mdb_crack_row's third argument is the row *size* (as documented and as
    // every other caller, e.g. data.c's mdb_read_row, uses it). The upstream
    // form double-counts row_start and yields a bogus row_end, reading past the
    // row (UB in C; a crash here). Pass the actual row size. (Fix preserved.)
    let num_fields = mdb_crack_row(table, row_start, row_size, fields.as_mut_ptr()) as c_uint;
    for i in 0..(*idx).num_keys {
        let key_col = (*idx).key_col_num[i as usize];
        col = g_ptr_array_index((*table).columns, (key_col - 1) as usize) as *mut MdbColumn;
        if (*col).col_type == MDB_TEXT {
            mdb_index_hash_text(mdb, buf.as_mut_ptr(), key.as_mut_ptr());
        }
        let elem = (0..num_fields)
            .find(|&j| fields[j as usize].colnum + 1 == key_col as c_int);
        let elem = match elem {
            Some(j) => j as usize,
            None => {
                libc::fprintf(stderr_file(), c"ERROR Lost field #%d\n".as_ptr(), key_col as c_int);
                continue;
            }
        };
        //j = idx->key_col_num[i];
        libc::strncpy(
            buf.as_mut_ptr(),
            fields[elem].value as *const c_char,
            fields[elem].siz as usize,
        );
        buf[fields[elem].siz as usize] = 0;
        //fprintf(stdout, "elem %d %d column %d %s %s\n",elem, fields[elem].colnum, idx->key_col_num[i], col->name, buf);
        if (*col).col_type == MDB_TEXT {
            // fprintf(stdout, "%s = %s \n", buf, key);
        }
    }
}

/// void walk_index(MdbHandle *mdb, MdbIndex *idx)
pub unsafe fn walk_index(mdb: *mut MdbHandle, idx: *mut MdbIndex) {
    let mut pg: guint32 = 0;
    let mut row: guint16 = 0;
    let mdbidx: *mut MdbHandle;
    let mut chain: MdbIndexChain = std::mem::zeroed();

    // #if 0 ... (disabled sarg setup in the original) ... #endif

    libc::memset(
        &mut chain as *mut MdbIndexChain as *mut c_void,
        0,
        std::mem::size_of::<MdbIndexChain>(),
    );
    libc::printf(c"name %s\n".as_ptr(), (*idx).name.as_ptr());
    libc::printf(
        c"root page %lu\n".as_ptr(),
        (*idx).first_pg as std::os::raw::c_ulong,
    );
    /* clone the handle to search the index, and use the original to read
     * the data */
    mdbidx = mdb_clone_handle(mdb);
    mdb_read_pg(mdbidx, (*idx).first_pg as std::os::raw::c_ulong);
    //printf("page type %02x %s\n", mdbidx->pg_buf[0], page_name(mdbidx->pg_buf[0]));
    while mdb_index_find_next(mdbidx, idx, &mut chain, &mut pg, &mut row) != 0 {
        libc::printf(
            c"row = %d pg = %lu\n".as_ptr(),
            row as c_int,
            pg as std::os::raw::c_ulong,
        );
        check_row(mdb, idx, pg, row as c_int);
    }
    mdb_close(mdbidx);
}
