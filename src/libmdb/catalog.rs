//! Translation of `src/libmdb/catalog.c`

use crate::libmdb::data::{
    mdb_bind_column_by_name, mdb_col_bound_len, mdb_col_bound_value, mdb_fetch_row,
    mdb_ole_read_full, mdb_rewind_table,
};
use crate::libmdb::fakeglib::*;
use crate::libmdb::props::{mdb_free_props, mdb_kkd_to_props};
use crate::libmdb::table::{mdb_column, mdb_free_tabledef, mdb_read_columns, mdb_read_table};
use crate::mdbtools::*;
use std::io::Write;
use std::os::raw::{c_char, c_void};
use std::ptr;
use std::ptr::NonNull;

/* ------------------------------------------------------------------ */
/* local glib-ish helpers (now built on top of fakeglib / std)         */
/* ------------------------------------------------------------------ */

/// `strcasecmp(s1, s2)` — case-insensitive ASCII equality.
fn ascii_str_eq_ignore_case(s1: &[u8], s2: &[u8]) -> bool {
    s1.eq_ignore_ascii_case(s2)
}

fn c_atol_bytes(bytes: &[u8]) -> i64 {
    let mut i = 0;
    while i < bytes.len() && (bytes[i] as char).is_ascii_whitespace() {
        i += 1;
    }
    let mut neg = false;
    if i < bytes.len() && bytes[i] == b'+' {
        i += 1;
    } else if i < bytes.len() && bytes[i] == b'-' {
        neg = true;
        i += 1;
    }
    let mut acc: i64 = 0;
    while i < bytes.len() {
        let d = bytes[i];
        if !d.is_ascii_digit() {
            break;
        }
        acc = acc.wrapping_mul(10).wrapping_add((d - b'0') as i64);
        i += 1;
    }
    if neg {
        -acc
    } else {
        acc
    }
}

#[inline]
fn c_atoi_bytes(bytes: &[u8]) -> i32 {
    c_atol_bytes(bytes) as i32
}

fn nul_terminated_bytes(buf: &[u8]) -> &[u8] {
    let end = buf.iter().position(|&byte| byte == 0).unwrap_or(buf.len());
    &buf[..end]
}

/// Copy bytes into a fixed-size byte buffer with NUL termination,
/// equivalent to `snprintf(dst, dst_len, "%s", src)`.
fn copy_bytes_into(dst: &mut [u8], src: &[u8]) {
    if dst.is_empty() {
        return;
    }
    let cap = dst.len() - 1;
    let n = src.len().min(cap);
    dst[..n].copy_from_slice(&src[..n]);
    dst[n] = 0;
}

fn copy_cstr_into(dst: &mut [u8], src: &[u8]) {
    copy_bytes_into(dst, src);
}

/// const char *mdb_get_objtype_string(int obj_type)
///
/// Returns the static object-type name (without a trailing NUL), or `None`
/// when `obj_type` is out of range (the C original returned NULL here).
pub fn mdb_get_objtype_string(obj_type: i32) -> Option<&'static [u8]> {
    const type_name: [&[u8]; 12] = [
        b"Form",
        b"Table",
        b"Macro",
        b"System Table",
        b"Report",
        b"Query",
        b"Linked Table",
        b"Module",
        b"Relationship",
        b"Unknown 0x09",
        b"User Info",
        b"Database",
    ];

    if obj_type < 0 || obj_type >= type_name.len() as i32 {
        None
    } else {
        Some(type_name[obj_type as usize])
    }
}

/// void mdb_free_catalog(MdbHandle *mdb)
pub unsafe fn mdb_free_catalog(mdb: &mut MdbHandle) {
    if mdb.catalog.is_empty() {
        return;
    }
    for mut entry in mdb.catalog.drain(..) {
        for prop in entry.props.drain(..) {
            mdb_free_props(prop);
        }
        // `entry: MdbCatalogEntry` drops here, freeing the entry value.
    }
}

/// Index a catalog entry list.
#[inline]
pub unsafe fn mdb_catalog_entry(cat: &[MdbCatalogEntry], i: usize) -> *mut MdbCatalogEntry {
    &cat[i] as *const MdbCatalogEntry as *mut MdbCatalogEntry
}

/// Read catalog entries for `objtype` into `mdb.catalog`.
pub unsafe fn mdb_read_catalog(mdb: &mut MdbHandle, objtype: i32) -> bool {
    let mut table: Option<NonNull<MdbTableDef>> = None;
    let mut msysobj = MdbCatalogEntry::default();

    if !mdb.catalog.is_empty() {
        mdb_free_catalog(mdb);
    }
    let bind_size;
    {
        let m = &mut *mdb;
        m.catalog.clear();
        m.num_catalog = 0;
        bind_size = m.bind_size;
    }

    /* dummy up a catalog entry so we may read the table def. `msysobj` is
     * already a clean `MdbCatalogEntry::default()` (proper empty `props` Vec);
     * do NOT `write_bytes(0)` it — that would null the Vec, which is UB once the
     * entry is cloned into `MdbTableDef.entry`. */
    {
        let m = &mut msysobj;
        m.mdb = mdb;
        m.object_type = MDB_TABLE;
        m.table_pg = 2;
        let dst = &mut m.object_name[..];
        copy_cstr_into(dst, b"MSysObjects");
    }

    /* mdb_table_dump(&msysobj); */

    'cleanup: loop {
        table = mdb_read_table(&mut *(ptr::addr_of_mut!(msysobj)));
        let Some(table_ptr) = table else {
            let n = msysobj.name_str();
            eprintln!("Unable to read table {}", n);
            mdb_free_catalog(mdb);
            break 'cleanup;
        };
        let table_raw = table_ptr.as_ptr();

        if !mdb_read_columns(&mut *table_raw) {
            let n = msysobj.name_str();
            eprintln!("Unable to read columns of table {}", n);
            mdb_free_catalog(mdb);
            break 'cleanup;
        }

        let col_id = mdb_bind_column_by_name(&mut *table_raw, b"Id", bind_size);
        let col_name = mdb_bind_column_by_name(&mut *table_raw, b"Name", bind_size);
        let col_type = mdb_bind_column_by_name(&mut *table_raw, b"Type", bind_size);
        let col_flags = mdb_bind_column_by_name(&mut *table_raw, b"Flags", bind_size);
        if col_id == -1 || col_name == -1 || col_type == -1 || col_flags == -1 {
            let n = msysobj.name_str();
            eprintln!(
                "Unable to bind columns from table {} ({} columns found)",
                n,
                (*table_raw).num_cols
            );
            mdb_free_catalog(mdb);
            break 'cleanup;
        }
        let i = mdb_bind_column_by_name(&mut *table_raw, b"LvProp", bind_size);
        if i == -1 {
            let n = msysobj.name_str();
            eprintln!("Unable to bind column LvProp from table {}", n);
            mdb_free_catalog(mdb);
            break 'cleanup;
        }
        // Column pointers to read each bound value from after every fetch.
        let cols = &(*table_raw).columns;
        let col_id_p = mdb_column(cols, (col_id - 1) as usize);
        let col_name_p = mdb_column(cols, (col_name - 1) as usize);
        let col_type_p = mdb_column(cols, (col_type - 1) as usize);
        let col_flags_p = mdb_column(cols, (col_flags - 1) as usize);
        let col_props = mdb_column(cols, (i - 1) as usize);

        mdb_rewind_table(&mut *table_raw);

        while mdb_fetch_row(&mut *table_raw) != 0 {
            let type_ = c_atoi_bytes(nul_terminated_bytes(mdb_col_bound_value(&*col_type_p)));
            if objtype == MDB_ANY || type_ == objtype {
                //fprintf(stderr, "obj_id: %10ld objtype: %-3d (0x%04x) obj_name: %s\n",
                //	(atol(obj_id) & 0x00FFFFFF), type, type, obj_name);
                let mut entry_val = MdbCatalogEntry::default();
                {
                    let e = &mut entry_val;
                    e.mdb = mdb;
                    let dst = &mut e.object_name[..];
                    copy_bytes_into(dst, nul_terminated_bytes(mdb_col_bound_value(&*col_name_p)));
                    e.object_type = type_ & 0x7F;
                    e.table_pg = (c_atol_bytes(nul_terminated_bytes(mdb_col_bound_value(&*col_id_p)))
                        & 0x00FFFFFF) as u64;
                    e.flags =
                        c_atol_bytes(nul_terminated_bytes(mdb_col_bound_value(&*col_flags_p))) as i32;
                }
                // Push the value, then re-derive a raw pointer to it from the
                // Vec for the `(*entry).props = …` write below (no further
                // catalog push happens this iteration, so the address is stable).
                let entry: *mut MdbCatalogEntry = {
                    let m = &mut *mdb;
                    m.num_catalog += 1;
                    m.catalog.push(entry_val);
                    m.catalog.last_mut().unwrap() as *mut MdbCatalogEntry
                };
                if mdb_col_bound_len(&*col_props) != 0 {
                    let mut kkd_len: usize = 0;
                    let kkd = mdb_ole_read_full(&mut *mdb, &mut *col_props, ptr::addr_of_mut!(kkd_len));
                    //mdb_buffer_dump(kkd, 0, kkd_len);
                    if !kkd.is_null() {
                        (*entry).props = mdb_kkd_to_props(&mut *mdb, kkd, kkd_len);
                        g_free(kkd);
                    }
                }
            }
        }
        //mdb_dump_catalog(mdb, MDB_TABLE);

        break 'cleanup;
    }

    // cleanup:
    if let Some(table) = table {
        mdb_free_tabledef(table.as_ptr());
    }

    true
}

/// Find a catalog entry by name.
pub unsafe fn mdb_get_catalogentry_by_name(
    mdb: &mut MdbHandle,
    name: *const c_char,
) -> Option<NonNull<MdbCatalogEntry>> {
    let mdb_ref = &*mdb;
    for i in 0..mdb_ref.num_catalog {
        let entry = mdb_catalog_entry(&mdb_ref.catalog, i as usize);
        if ascii_str_eq_ignore_case((*entry).name().to_bytes(), c_str_bytes(name)) {
            return NonNull::new(entry);
        }
    }
    None
}

/// void mdb_dump_catalog(MdbHandle *mdb, FILE *outfile, int obj_type)
///
/// (The original C wrote unconditionally to `stdout`; the Rust port takes any
///  `std::io::Write` for testability.)
pub unsafe fn mdb_dump_catalog(mdb: &mut MdbHandle, outfile: &mut dyn Write, obj_type: i32) {
    mdb_read_catalog(mdb, obj_type);
    let mdb_ref = &*mdb;
    for i in 0..mdb_ref.num_catalog {
        let entry = mdb_catalog_entry(&mdb_ref.catalog, i as usize);
        let entry = &*entry;
        if obj_type == MDB_ANY || entry.object_type == obj_type {
            // %-12s / %-48s / %06lx
            let type_s = String::from_utf8_lossy(
                mdb_get_objtype_string(entry.object_type).unwrap_or(b"Unknown"),
            );
            let name_s = entry.name_str();
            let _ = writeln!(
                outfile,
                "Type: {:<12} Name: {:<48} Page: {:06x}",
                type_s, name_s, entry.table_pg,
            );
        }
    }
}
