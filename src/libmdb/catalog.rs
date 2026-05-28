//! Translation of `src/libmdb/catalog.c`

use std::ffi::CStr;
use std::io::Write;
use std::os::raw::{c_char, c_int, c_void};
use std::ptr;
use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::table::{mdb_read_table, mdb_read_columns, mdb_free_tabledef};
use crate::libmdb::data::{
    mdb_bind_column_by_name, mdb_rewind_table, mdb_fetch_row, mdb_ole_read_full,
};
use crate::libmdb::props::{mdb_kkd_to_props, mdb_free_props};

/* ------------------------------------------------------------------ */
/* local glib-ish helpers (now built on top of fakeglib / std)         */
/* ------------------------------------------------------------------ */

/// `strcasecmp(s1, s2)` — case-insensitive ASCII comparison.
unsafe fn ascii_strcasecmp(s1: *const c_char, s2: *const c_char) -> c_int {
    let mut a = s1 as *const u8;
    let mut b = s2 as *const u8;
    loop {
        let ca = (*a).to_ascii_lowercase();
        let cb = (*b).to_ascii_lowercase();
        if ca != cb {
            return ca as c_int - cb as c_int;
        }
        if ca == 0 {
            return 0;
        }
        a = a.add(1);
        b = b.add(1);
    }
}

/// `atol`-style lenient parse: skip whitespace, optional sign, digits.
/// Returns 0 on garbage (matching libc `atol`).
unsafe fn c_atol(p: *const c_char) -> i64 {
    if p.is_null() {
        return 0;
    }
    let mut q = p as *const u8;
    while *q != 0 && (*q as char).is_ascii_whitespace() {
        q = q.add(1);
    }
    let mut neg = false;
    if *q == b'+' {
        q = q.add(1);
    } else if *q == b'-' {
        neg = true;
        q = q.add(1);
    }
    let mut acc: i64 = 0;
    while *q != 0 {
        let d = *q;
        if !d.is_ascii_digit() {
            break;
        }
        acc = acc.wrapping_mul(10).wrapping_add((d - b'0') as i64);
        q = q.add(1);
    }
    if neg { -acc } else { acc }
}

#[inline]
unsafe fn c_atoi(p: *const c_char) -> c_int {
    c_atol(p) as c_int
}

/// Copy bytes from a C string into a fixed-size byte buffer with NUL termination,
/// equivalent to `snprintf(dst, dst_len, "%s", src)`.
unsafe fn copy_cstr_into(dst: *mut c_char, dst_len: usize, src: *const c_char) {
    if dst_len == 0 || dst.is_null() {
        return;
    }
    let n = if src.is_null() {
        0
    } else {
        let mut k = 0usize;
        while k + 1 < dst_len && *src.add(k) != 0 {
            *dst.add(k) = *src.add(k);
            k += 1;
        }
        k
    };
    *dst.add(n) = 0;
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
        let entry = g_ptr_array_index(catalog, i as usize) as *mut MdbCatalogEntry;
        if !entry.is_null() {
            let entry = &mut *entry;
            if !entry.props.is_null() {
                for j in 0..(*entry.props).len {
                    mdb_free_props(
                        g_ptr_array_index(entry.props, j as usize) as *mut MdbProperties,
                    );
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
    let mut msysobj: MdbCatalogEntry = std::mem::zeroed();
    let obj_id: *mut c_char;
    let obj_name: *mut c_char;
    let obj_type: *mut c_char;
    let obj_flags: *mut c_char;
    let obj_props: *mut c_char;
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

    obj_id = g_malloc(bind_size) as *mut c_char;
    obj_name = g_malloc(bind_size) as *mut c_char;
    obj_type = g_malloc(bind_size) as *mut c_char;
    obj_flags = g_malloc(bind_size) as *mut c_char;
    obj_props = g_malloc(bind_size) as *mut c_char;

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
        copy_cstr_into(
            m.object_name.as_mut_ptr(),
            std::mem::size_of_val(&m.object_name),
            c"MSysObjects".as_ptr(),
        );
    }

    /* mdb_table_dump(&msysobj); */

    'cleanup: loop {
        table = mdb_read_table(ptr::addr_of_mut!(msysobj));
        if table.is_null() {
            let n = CStr::from_ptr(msysobj.object_name.as_ptr()).to_string_lossy();
            eprintln!("Unable to read table {}", n);
            mdb_free_catalog(mdb);
            break 'cleanup;
        }

        if mdb_read_columns(table).is_null() {
            let n = CStr::from_ptr(msysobj.object_name.as_ptr()).to_string_lossy();
            eprintln!("Unable to read columns of table {}", n);
            mdb_free_catalog(mdb);
            break 'cleanup;
        }

        if mdb_bind_column_by_name(table, c"Id".as_ptr() as *mut gchar, obj_id as *mut c_void, ptr::null_mut()) == -1
            || mdb_bind_column_by_name(table, c"Name".as_ptr() as *mut gchar, obj_name as *mut c_void, ptr::null_mut()) == -1
            || mdb_bind_column_by_name(table, c"Type".as_ptr() as *mut gchar, obj_type as *mut c_void, ptr::null_mut()) == -1
            || mdb_bind_column_by_name(table, c"Flags".as_ptr() as *mut gchar, obj_flags as *mut c_void, ptr::null_mut()) == -1
        {
            let n = CStr::from_ptr(msysobj.object_name.as_ptr()).to_string_lossy();
            eprintln!("Unable to bind columns from table {} ({} columns found)", n, (*table).num_cols);
            mdb_free_catalog(mdb);
            break 'cleanup;
        }
        let i = mdb_bind_column_by_name(
            table,
            c"LvProp".as_ptr() as *mut gchar,
            obj_props as *mut c_void,
            ptr::addr_of_mut!(kkd_size_ole),
        );
        if i == -1 {
            let n = CStr::from_ptr(msysobj.object_name.as_ptr()).to_string_lossy();
            eprintln!("Unable to bind column LvProp from table {}", n);
            mdb_free_catalog(mdb);
            break 'cleanup;
        }
        let col_props = g_ptr_array_index((*table).columns, (i - 1) as usize) as *mut MdbColumn;

        mdb_rewind_table(table);

        while mdb_fetch_row(table) != 0 {
            let type_ = c_atoi(obj_type);
            if objtype == MDB_ANY || type_ == objtype {
                //fprintf(stderr, "obj_id: %10ld objtype: %-3d (0x%04x) obj_name: %s\n",
                //	(atol(obj_id) & 0x00FFFFFF), type, type, obj_name);
                let entry = g_malloc0(std::mem::size_of::<MdbCatalogEntry>()) as *mut MdbCatalogEntry;
                {
                    let e = &mut *entry;
                    e.mdb = mdb;
                    copy_cstr_into(
                        e.object_name.as_mut_ptr(),
                        std::mem::size_of_val(&e.object_name),
                        obj_name,
                    );
                    e.object_type = type_ & 0x7F;
                    e.table_pg = (c_atol(obj_id) & 0x00FFFFFF) as std::os::raw::c_ulong;
                    e.flags = c_atol(obj_flags) as c_int;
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

    g_free(obj_id as *mut c_void);
    g_free(obj_name as *mut c_void);
    g_free(obj_type as *mut c_void);
    g_free(obj_flags as *mut c_void);
    g_free(obj_props as *mut c_void);

    (*mdb).catalog
}

/// MdbCatalogEntry *mdb_get_catalogentry_by_name(MdbHandle *mdb, const gchar* name)
pub unsafe fn mdb_get_catalogentry_by_name(mdb: *mut MdbHandle, name: *const gchar) -> *mut MdbCatalogEntry {
    let mdb_ref = &*mdb;
    for i in 0..mdb_ref.num_catalog {
        let entry = g_ptr_array_index(mdb_ref.catalog, i as usize) as *mut MdbCatalogEntry;
        if ascii_strcasecmp((*entry).object_name.as_ptr(), name) == 0 {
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
        let entry = g_ptr_array_index(mdb_ref.catalog, i as usize) as *mut MdbCatalogEntry;
        let entry = &*entry;
        if obj_type == MDB_ANY || entry.object_type == obj_type {
            let mut type_str = mdb_get_objtype_string(entry.object_type);
            if type_str.is_null() {
                type_str = c"Unknown".as_ptr();
            }
            // %-12s / %-48s / %06lx
            let type_s = CStr::from_ptr(type_str).to_string_lossy();
            let name_s = CStr::from_ptr(entry.object_name.as_ptr()).to_string_lossy();
            let _ = writeln!(
                outfile,
                "Type: {:<12} Name: {:<48} Page: {:06x}",
                type_s,
                name_s,
                entry.table_pg,
            );
        }
    }
}
