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
use std::os::raw::{c_char, c_int, c_uint};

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

/// strcmp of two NUL-terminated C strings.
unsafe fn cstr_eq(a: *const c_char, b: *const c_char) -> bool {
    let mut i = 0usize;
    loop {
        let ca = *a.add(i) as u8;
        let cb = *b.add(i) as u8;
        if ca != cb {
            return false;
        }
        if ca == 0 {
            return true;
        }
        i += 1;
    }
}

/// strlen of a NUL-terminated C string.
unsafe fn cstr_len(p: *const c_char) -> usize {
    let mut n = 0usize;
    while *p.add(n) != 0 {
        n += 1;
    }
    n
}

/// Print a NUL-terminated C string to stderr as raw bytes (matches C %s behavior).
unsafe fn eprint_cstr(p: *const c_char) {
    use std::io::Write;
    let len = cstr_len(p);
    let slice = std::slice::from_raw_parts(p as *const u8, len);
    let stderr = std::io::stderr();
    let _ = stderr.lock().write_all(slice);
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
            eprintln!("Unable to open database.");
            std::process::exit(1);
        }

        let table = mdb_read_table_by_name(mdb, tbl.as_ptr() as *mut c_char, MDB_TABLE);

        if !table.is_null() {
            mdb_read_columns(table);
            mdb_read_indices(table);
            let num_idxs = (*table).num_idxs;
            let indices = (*table).indices;
            for j in 0..num_idxs {
                idx = g_ptr_array_index(indices, j as usize) as *mut MdbIndex;
                if cstr_eq((*idx).name.as_ptr(), idxname.as_ptr()) {
                    walk_index(mdb, idx);
                }
            }
            mdb_free_tabledef(table);
        } else {
            // C: fprintf(stderr, "No table named %s found.\n", argv[2]);
            eprint!("No table named ");
            eprint_cstr(tbl.as_ptr());
            eprintln!(" found.");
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
    let num_keys = (*idx).num_keys;
    let columns = (*table).columns;
    for i in 0..num_keys {
        let key_col = (*idx).key_col_num[i as usize];
        let col = g_ptr_array_index(columns, (key_col - 1) as usize) as *mut MdbColumn;
        let col_ref: &MdbColumn = &*col;
        if col_ref.col_type == MDB_TEXT {
            mdb_index_hash_text(mdb, buf.as_mut_ptr(), key.as_mut_ptr());
        }
        let elem = (0..num_fields)
            .find(|&j| fields[j as usize].colnum + 1 == key_col as c_int);
        let elem = match elem {
            Some(j) => j as usize,
            None => {
                // C: fprintf(stderr, "ERROR Lost field #%d\n", key_col);
                eprintln!("ERROR Lost field #{}", key_col as c_int);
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
        let src = fields[elem].value as *const u8;
        let mut k = 0usize;
        let mut hit_nul = false;
        while k < siz {
            if hit_nul {
                buf[k] = 0;
            } else {
                let b = *src.add(k);
                buf[k] = b as gchar;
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
pub unsafe fn walk_index(mdb: *mut MdbHandle, idx: *mut MdbIndex) {
    let mut pg: guint32 = 0;
    let mut row: guint16 = 0;
    let mdbidx: *mut MdbHandle;
    let mut chain: MdbIndexChain = std::mem::zeroed();

    // #if 0 ... (disabled sarg setup in the original) ... #endif

    // memset(chain, 0, sizeof chain) — already zero from std::mem::zeroed above,
    // but mirror the explicit C clear via write_bytes for parity.
    std::ptr::write_bytes(
        &mut chain as *mut MdbIndexChain as *mut u8,
        0,
        std::mem::size_of::<MdbIndexChain>(),
    );
    // C: printf("name %s\n", idx->name);
    //    printf("root page %lu\n", (unsigned long)idx->first_pg);
    let idx_ref: &MdbIndex = &*idx;
    let name_len = {
        let mut n = 0usize;
        while idx_ref.name[n] != 0 {
            n += 1;
        }
        n
    };
    let name_slice = std::slice::from_raw_parts(idx_ref.name.as_ptr() as *const u8, name_len);
    {
        use std::io::Write;
        let stdout = std::io::stdout();
        let mut stdout = stdout.lock();
        let _ = stdout.write_all(b"name ");
        let _ = stdout.write_all(name_slice);
        let _ = stdout.write_all(b"\n");
    }
    let first_pg = idx_ref.first_pg;
    println!("root page {}", first_pg as std::os::raw::c_ulong);
    /* clone the handle to search the index, and use the original to read
     * the data */
    mdbidx = mdb_clone_handle(mdb);
    mdb_read_pg(mdbidx, first_pg as std::os::raw::c_ulong);
    //printf("page type %02x %s\n", mdbidx->pg_buf[0], page_name(mdbidx->pg_buf[0]));
    while mdb_index_find_next(mdbidx, idx, &mut chain, &mut pg, &mut row) != 0 {
        // C: printf("row = %d pg = %lu\n", row, (unsigned long)pg);
        println!("row = {} pg = {}", row as c_int, pg as std::os::raw::c_ulong);
        check_row(mdb, idx, pg, row as c_int);
    }
    mdb_close(mdbidx);
}
