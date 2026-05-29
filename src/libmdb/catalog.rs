//! Translation of `src/libmdb/catalog.c`

use crate::libmdb::data::{
    mdb_bind_column_by_name, mdb_fetch_row, mdb_ole_read_full, mdb_rewind_table,
};
use crate::libmdb::fakeglib::*;
use crate::libmdb::props::{mdb_free_props, mdb_kkd_to_props};
use crate::libmdb::table::{mdb_free_tabledef, mdb_read_columns, mdb_read_table};
use crate::mdbtools::*;
use std::ffi::CStr;
use std::io::Write;
use std::os::raw::{c_char, c_int, c_void};
use std::ptr;

/* ------------------------------------------------------------------ */
/* local glib-ish helpers (now built on top of fakeglib / std)         */
/* ------------------------------------------------------------------ */

/// `strcasecmp(s1, s2)` — case-insensitive ASCII equality.
fn ascii_str_eq_ignore_case(s1: &CStr, s2: &CStr) -> bool {
    s1.to_bytes().eq_ignore_ascii_case(s2.to_bytes())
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
fn c_atoi_bytes(bytes: &[u8]) -> c_int {
    c_atol_bytes(bytes) as c_int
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

fn copy_cstr_into(dst: &mut [u8], src: &CStr) {
    copy_bytes_into(dst, src.to_bytes());
}

/// const char *mdb_get_objtype_string(int obj_type)
pub unsafe fn mdb_get_objtype_string(obj_type: c_int) -> *const c_char {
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

    if obj_type >= type_name.len() as c_int {
        ptr::null()
    } else {
        type_name[obj_type as usize]
    }
}

/// void mdb_free_catalog(MdbHandle *mdb)
pub unsafe fn mdb_free_catalog(mdb: *mut MdbHandle) {
    if mdb.is_null() || (*mdb).catalog.is_null() {
        return;
    }
    let mdb = &mut *mdb;
    let catalog = mdb.catalog;
    for i in 0..(*catalog).len {
        let entry = g_ptr_array_item::<MdbCatalogEntry>(catalog, i as usize);
        if !entry.is_null() {
            let entry = &mut *entry;
            if !entry.props.is_null() {
                for j in 0..(*entry.props).len {
                    mdb_free_props(g_ptr_array_item::<MdbProperties>(entry.props, j as usize));
                }
                g_ptr_array_free(entry.props, TRUE);
            }
            g_free(entry as *mut MdbCatalogEntry as *mut c_void);
        }
    }
    // NOTE: continued use of g_free below routes through fakeglib (pure Rust).
    g_ptr_array_free(catalog, TRUE);
    mdb.catalog = ptr::null_mut();
}

/// GPtrArray *mdb_read_catalog(MdbHandle *mdb, int objtype)
pub unsafe fn mdb_read_catalog(mdb: *mut MdbHandle, objtype: c_int) -> *mut GPtrArray {
    let mut table: *mut MdbTableDef = ptr::null_mut();
    let mut msysobj = MdbCatalogEntry::default();
    let mut kkd_size_ole: c_int = 0;

    if mdb.is_null() {
        return ptr::null_mut();
    }
    if !(*mdb).catalog.is_null() {
        mdb_free_catalog(mdb);
    }
    let bind_size;
    {
        let m = &mut *mdb;
        m.catalog = g_ptr_array_new();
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
        let dst = std::slice::from_raw_parts_mut(
            m.object_name.as_mut_ptr() as *mut u8,
            m.object_name.len(),
        );
        copy_cstr_into(dst, c"MSysObjects");
    }

    /* mdb_table_dump(&msysobj); */

    'cleanup: loop {
        table = mdb_read_table(ptr::addr_of_mut!(msysobj));
        if table.is_null() {
            let n = msysobj.name_str();
            eprintln!("Unable to read table {}", n);
            mdb_free_catalog(mdb);
            break 'cleanup;
        }

        if mdb_read_columns(table).is_null() {
            let n = msysobj.name_str();
            eprintln!("Unable to read columns of table {}", n);
            mdb_free_catalog(mdb);
            break 'cleanup;
        }

        if mdb_bind_column_by_name(
            table,
            c"Id".as_ptr() as *mut c_char,
            obj_id.as_mut_ptr().cast::<c_void>(),
            ptr::null_mut(),
        ) == -1
            || mdb_bind_column_by_name(
                table,
                c"Name".as_ptr() as *mut c_char,
                obj_name.as_mut_ptr().cast::<c_void>(),
                ptr::null_mut(),
            ) == -1
            || mdb_bind_column_by_name(
                table,
                c"Type".as_ptr() as *mut c_char,
                obj_type.as_mut_ptr().cast::<c_void>(),
                ptr::null_mut(),
            ) == -1
            || mdb_bind_column_by_name(
                table,
                c"Flags".as_ptr() as *mut c_char,
                obj_flags.as_mut_ptr().cast::<c_void>(),
                ptr::null_mut(),
            ) == -1
        {
            let n = msysobj.name_str();
            eprintln!(
                "Unable to bind columns from table {} ({} columns found)",
                n,
                (*table).num_cols
            );
            mdb_free_catalog(mdb);
            break 'cleanup;
        }
        let i = mdb_bind_column_by_name(
            table,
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
        let col_props = g_ptr_array_item::<MdbColumn>((*table).columns, (i - 1) as usize);

        mdb_rewind_table(table);

        while mdb_fetch_row(table) != 0 {
            let type_ = c_atoi_bytes(nul_terminated_bytes(&obj_type));
            if objtype == MDB_ANY || type_ == objtype {
                //fprintf(stderr, "obj_id: %10ld objtype: %-3d (0x%04x) obj_name: %s\n",
                //	(atol(obj_id) & 0x00FFFFFF), type, type, obj_name);
                let entry = g_new0::<MdbCatalogEntry>();
                {
                    let e = &mut *entry;
                    e.mdb = mdb;
                    let dst = std::slice::from_raw_parts_mut(
                        e.object_name.as_mut_ptr() as *mut u8,
                        e.object_name.len(),
                    );
                    copy_bytes_into(dst, nul_terminated_bytes(&obj_name));
                    e.object_type = type_ & 0x7F;
                    e.table_pg = (c_atol_bytes(nul_terminated_bytes(&obj_id)) & 0x00FFFFFF)
                        as std::os::raw::c_ulong;
                    e.flags = c_atol_bytes(nul_terminated_bytes(&obj_flags)) as c_int;
                }
                {
                    let m = &mut *mdb;
                    m.num_catalog += 1;
                    g_ptr_array_add(m.catalog, entry as *mut c_void);
                }
                if kkd_size_ole != 0 {
                    let mut kkd_len: usize = 0;
                    let kkd = mdb_ole_read_full(mdb, col_props, ptr::addr_of_mut!(kkd_len));
                    //mdb_buffer_dump(kkd, 0, kkd_len);
                    if !kkd.is_null() {
                        (*entry).props = mdb_kkd_to_props(mdb, kkd, kkd_len);
                        g_free(kkd);
                    }
                }
            }
        }
        //mdb_dump_catalog(mdb, MDB_TABLE);

        break 'cleanup;
    }

    // cleanup:
    if !table.is_null() {
        mdb_free_tabledef(table);
    }

    (*mdb).catalog
}

/// MdbCatalogEntry *mdb_get_catalogentry_by_name(MdbHandle *mdb, const c_char* name)
pub unsafe fn mdb_get_catalogentry_by_name(
    mdb: *mut MdbHandle,
    name: *const c_char,
) -> *mut MdbCatalogEntry {
    let mdb_ref = &*mdb;
    for i in 0..mdb_ref.num_catalog {
        let entry = g_ptr_array_item::<MdbCatalogEntry>(mdb_ref.catalog, i as usize);
        if ascii_str_eq_ignore_case((*entry).name(), CStr::from_ptr(name)) {
            return entry;
        }
    }
    ptr::null_mut()
}

/// void mdb_dump_catalog(MdbHandle *mdb, FILE *outfile, int obj_type)
///
/// (The original C wrote unconditionally to `stdout`; the Rust port takes any
///  `std::io::Write` for testability.)
pub unsafe fn mdb_dump_catalog(mdb: *mut MdbHandle, outfile: &mut dyn Write, obj_type: c_int) {
    mdb_read_catalog(mdb, obj_type);
    let mdb_ref = &*mdb;
    for i in 0..mdb_ref.num_catalog {
        let entry = g_ptr_array_item::<MdbCatalogEntry>(mdb_ref.catalog, i as usize);
        let entry = &*entry;
        if obj_type == MDB_ANY || entry.object_type == obj_type {
            let mut type_str = mdb_get_objtype_string(entry.object_type);
            if type_str.is_null() {
                type_str = c"Unknown".as_ptr();
            }
            // %-12s / %-48s / %06lx
            let type_s = CStr::from_ptr(type_str).to_string_lossy();
            let name_s = entry.name_str();
            let _ = writeln!(
                outfile,
                "Type: {:<12} Name: {:<48} Page: {:06x}",
                type_s, name_s, entry.table_pg,
            );
        }
    }
}
