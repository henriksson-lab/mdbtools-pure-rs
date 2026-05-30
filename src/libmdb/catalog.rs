//! Translation of `src/libmdb/catalog.c`

use crate::libmdb::data::{
    mdb_bind_column_by_name, mdb_fetch_row, mdb_ole_read_full, mdb_rewind_table,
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
pub unsafe fn mdb_get_objtype_string(obj_type: i32) -> *const c_char {
    const type_name: [*const c_char; 12] = [
        c"Form".as_ptr(),
        c"Table".as_ptr(),
        c"Macro".as_ptr(),
        c"System Table".as_ptr(),
        c"Report".as_ptr(),
        c"Query".as_ptr(),
        c"Linked Table".as_ptr(),
        c"Module".as_ptr(),
        c"Relationship".as_ptr(),
        c"Unknown 0x09".as_ptr(),
        c"User Info".as_ptr(),
        c"Database".as_ptr(),
    ];

    if obj_type >= type_name.len() as i32 {
        ptr::null()
    } else {
        type_name[obj_type as usize]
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
    let mut kkd_size_ole: i32 = 0;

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

    let mut obj_id = vec![0u8; bind_size];
    let mut obj_name = vec![0u8; bind_size];
    let mut obj_type = vec![0u8; bind_size];
    let mut obj_flags = vec![0u8; bind_size];
    let mut obj_props = vec![0u8; bind_size];

    /* dummy up a catalog entry so we may read the table def */
    std::ptr::write_bytes(
        ptr::addr_of_mut!(msysobj) as *mut u8,
        0,
        std::mem::size_of::<MdbCatalogEntry>(),
    );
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

        if mdb_bind_column_by_name(
            &mut *table_raw,
            c"Id".as_ptr() as *mut c_char,
            obj_id.as_mut_ptr().cast::<c_void>(),
            ptr::null_mut(),
        ) == -1
            || mdb_bind_column_by_name(
                &mut *table_raw,
                c"Name".as_ptr() as *mut c_char,
                obj_name.as_mut_ptr().cast::<c_void>(),
                ptr::null_mut(),
            ) == -1
            || mdb_bind_column_by_name(
                &mut *table_raw,
                c"Type".as_ptr() as *mut c_char,
                obj_type.as_mut_ptr().cast::<c_void>(),
                ptr::null_mut(),
            ) == -1
            || mdb_bind_column_by_name(
                &mut *table_raw,
                c"Flags".as_ptr() as *mut c_char,
                obj_flags.as_mut_ptr().cast::<c_void>(),
                ptr::null_mut(),
            ) == -1
        {
            let n = msysobj.name_str();
            eprintln!(
                "Unable to bind columns from table {} ({} columns found)",
                n,
                (*table_raw).num_cols
            );
            mdb_free_catalog(mdb);
            break 'cleanup;
        }
        let i = mdb_bind_column_by_name(
            &mut *table_raw,
            c"LvProp".as_ptr() as *mut c_char,
            obj_props.as_mut_ptr().cast::<c_void>(),
            ptr::addr_of_mut!(kkd_size_ole),
        );
        if i == -1 {
            let n = msysobj.name_str();
            eprintln!("Unable to bind column LvProp from table {}", n);
            mdb_free_catalog(mdb);
            break 'cleanup;
        }
        let col_props = mdb_column(&(*table_raw).columns, (i - 1) as usize);

        mdb_rewind_table(&mut *table_raw);

        while mdb_fetch_row(&mut *table_raw) != 0 {
            let type_ = c_atoi_bytes(nul_terminated_bytes(&obj_type));
            if objtype == MDB_ANY || type_ == objtype {
                //fprintf(stderr, "obj_id: %10ld objtype: %-3d (0x%04x) obj_name: %s\n",
                //	(atol(obj_id) & 0x00FFFFFF), type, type, obj_name);
                let mut entry_val = MdbCatalogEntry::default();
                {
                    let e = &mut entry_val;
                    e.mdb = mdb;
                    let dst = &mut e.object_name[..];
                    copy_bytes_into(dst, nul_terminated_bytes(&obj_name));
                    e.object_type = type_ & 0x7F;
                    e.table_pg = (c_atol_bytes(nul_terminated_bytes(&obj_id)) & 0x00FFFFFF) as u64;
                    e.flags = c_atol_bytes(nul_terminated_bytes(&obj_flags)) as i32;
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
                if kkd_size_ole != 0 {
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
            let mut type_str = mdb_get_objtype_string(entry.object_type);
            if type_str.is_null() {
                type_str = c"Unknown".as_ptr();
            }
            // %-12s / %-48s / %06lx
            let type_s = String::from_utf8_lossy(c_str_bytes(type_str));
            let name_s = entry.name_str();
            let _ = writeln!(
                outfile,
                "Type: {:<12} Name: {:<48} Page: {:06x}",
                type_s, name_s, entry.table_pg,
            );
        }
    }
}
