//! Translation of `src/libmdb/catalog.c`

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
/* local glib-ish helpers not present in fakeglib                      */
/* ------------------------------------------------------------------ */
unsafe fn g_malloc0(size: usize) -> *mut c_void {
    libc::calloc(1, size)
}
unsafe fn g_free(ptr: *mut c_void) {
    libc::free(ptr)
}
unsafe fn g_ascii_strcasecmp(s1: *const c_char, s2: *const c_char) -> c_int {
    libc::strcasecmp(s1, s2)
}

#[inline]
unsafe fn stderr_file() -> *mut libc_FILE {
    extern "C" {
        static mut stderr: *mut libc_FILE;
    }
    stderr
}
#[inline]
unsafe fn stdout_file() -> *mut libc_FILE {
    extern "C" {
        static mut stdout: *mut libc_FILE;
    }
    stdout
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
    for i in 0..(*(*mdb).catalog).len {
        let entry = g_ptr_array_index((*mdb).catalog, i as usize) as *mut MdbCatalogEntry;
        if !entry.is_null() {
            if !(*entry).props.is_null() {
                for j in 0..(*(*entry).props).len {
                    mdb_free_props(
                        g_ptr_array_index((*entry).props, j as usize) as *mut MdbProperties,
                    );
                }
                g_ptr_array_free((*entry).props, TRUE);
            }
            g_free(entry as *mut c_void);
        }
    }
    g_ptr_array_free((*mdb).catalog, TRUE);
    (*mdb).catalog = ptr::null_mut();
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
    (*mdb).catalog = g_ptr_array_new();
    (*mdb).num_catalog = 0;

    obj_id = libc::malloc((*mdb).bind_size) as *mut c_char;
    obj_name = libc::malloc((*mdb).bind_size) as *mut c_char;
    obj_type = libc::malloc((*mdb).bind_size) as *mut c_char;
    obj_flags = libc::malloc((*mdb).bind_size) as *mut c_char;
    obj_props = libc::malloc((*mdb).bind_size) as *mut c_char;

    /* dummy up a catalog entry so we may read the table def */
    libc::memset(
        ptr::addr_of_mut!(msysobj) as *mut c_void,
        0,
        std::mem::size_of::<MdbCatalogEntry>(),
    );
    msysobj.mdb = mdb;
    msysobj.object_type = MDB_TABLE;
    msysobj.table_pg = 2;
    libc::snprintf(
        msysobj.object_name.as_mut_ptr(),
        std::mem::size_of_val(&msysobj.object_name),
        c"%s".as_ptr(),
        c"MSysObjects".as_ptr(),
    );

    /* mdb_table_dump(&msysobj); */

    'cleanup: loop {
        table = mdb_read_table(ptr::addr_of_mut!(msysobj));
        if table.is_null() {
            libc::fprintf(
                stderr_file(),
                c"Unable to read table %s\n".as_ptr(),
                msysobj.object_name.as_ptr(),
            );
            mdb_free_catalog(mdb);
            break 'cleanup;
        }

        if mdb_read_columns(table).is_null() {
            libc::fprintf(
                stderr_file(),
                c"Unable to read columns of table %s\n".as_ptr(),
                msysobj.object_name.as_ptr(),
            );
            mdb_free_catalog(mdb);
            break 'cleanup;
        }

        if mdb_bind_column_by_name(table, c"Id".as_ptr() as *mut gchar, obj_id as *mut c_void, ptr::null_mut()) == -1
            || mdb_bind_column_by_name(table, c"Name".as_ptr() as *mut gchar, obj_name as *mut c_void, ptr::null_mut()) == -1
            || mdb_bind_column_by_name(table, c"Type".as_ptr() as *mut gchar, obj_type as *mut c_void, ptr::null_mut()) == -1
            || mdb_bind_column_by_name(table, c"Flags".as_ptr() as *mut gchar, obj_flags as *mut c_void, ptr::null_mut()) == -1
        {
            libc::fprintf(
                stderr_file(),
                c"Unable to bind columns from table %s (%d columns found)\n".as_ptr(),
                msysobj.object_name.as_ptr(),
                (*table).num_cols,
            );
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
            libc::fprintf(
                stderr_file(),
                c"Unable to bind column %s from table %s\n".as_ptr(),
                c"LvProp".as_ptr(),
                msysobj.object_name.as_ptr(),
            );
            mdb_free_catalog(mdb);
            break 'cleanup;
        }
        let col_props = g_ptr_array_index((*table).columns, (i - 1) as usize) as *mut MdbColumn;

        mdb_rewind_table(table);

        while mdb_fetch_row(table) != 0 {
            let type_ = libc::atoi(obj_type);
            if objtype == MDB_ANY || type_ == objtype {
                //fprintf(stderr, "obj_id: %10ld objtype: %-3d (0x%04x) obj_name: %s\n",
                //	(atol(obj_id) & 0x00FFFFFF), type, type, obj_name);
                let entry = g_malloc0(std::mem::size_of::<MdbCatalogEntry>()) as *mut MdbCatalogEntry;
                (*entry).mdb = mdb;
                libc::snprintf(
                    (*entry).object_name.as_mut_ptr(),
                    std::mem::size_of_val(&(*entry).object_name),
                    c"%s".as_ptr(),
                    obj_name,
                );
                (*entry).object_type = type_ & 0x7F;
                (*entry).table_pg = (libc::atol(obj_id) & 0x00FFFFFF) as std::os::raw::c_ulong;
                (*entry).flags = libc::atol(obj_flags) as c_int;
                (*mdb).num_catalog += 1;
                g_ptr_array_add((*mdb).catalog, entry as *mut c_void);
                if kkd_size_ole != 0 {
                    let mut kkd_len: usize = 0;
                    let kkd = mdb_ole_read_full(mdb, col_props, ptr::addr_of_mut!(kkd_len));
                    //mdb_buffer_dump(kkd, 0, kkd_len);
                    if !kkd.is_null() {
                        (*entry).props = mdb_kkd_to_props(mdb, kkd, kkd_len);
                        libc::free(kkd);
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

    libc::free(obj_id as *mut c_void);
    libc::free(obj_name as *mut c_void);
    libc::free(obj_type as *mut c_void);
    libc::free(obj_flags as *mut c_void);
    libc::free(obj_props as *mut c_void);

    (*mdb).catalog
}

/// MdbCatalogEntry *mdb_get_catalogentry_by_name(MdbHandle *mdb, const gchar* name)
pub unsafe fn mdb_get_catalogentry_by_name(mdb: *mut MdbHandle, name: *const gchar) -> *mut MdbCatalogEntry {
    for i in 0..(*mdb).num_catalog {
        let entry = g_ptr_array_index((*mdb).catalog, i as usize) as *mut MdbCatalogEntry;
        if g_ascii_strcasecmp((*entry).object_name.as_ptr(), name) == 0 {
            return entry;
        }
    }
    ptr::null_mut()
}

/// void mdb_dump_catalog(MdbHandle *mdb, int obj_type)
pub unsafe fn mdb_dump_catalog(mdb: *mut MdbHandle, obj_type: c_int) {
    mdb_read_catalog(mdb, obj_type);
    for i in 0..(*mdb).num_catalog {
        let entry = g_ptr_array_index((*mdb).catalog, i as usize) as *mut MdbCatalogEntry;
        if obj_type == MDB_ANY || (*entry).object_type == obj_type {
            let mut type_str = mdb_get_objtype_string((*entry).object_type);
            if type_str.is_null() {
                type_str = c"Unknown".as_ptr();
            }
            libc::fprintf(
                stdout_file(),
                c"Type: %-12s Name: %-48s Page: %06lx\n".as_ptr(),
                type_str,
                (*entry).object_name.as_ptr(),
                (*entry).table_pg,
            );
        }
    }
}
