//! Translation of `src/libmdb/worktable.c`

use std::os::raw::{c_char, c_int, c_uint, c_void};
use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::data::mdb_col_fixed_size;
use crate::libmdb::table::mdb_alloc_tabledef;

/*
 * Temp table routines.  These are currently used to generate mock results for
 * commands like "list tables" and "describe table"
 */

/// void mdb_fill_temp_col(MdbColumn *tcol, char *col_name, int col_size, int col_type, int is_fixed)
pub unsafe fn mdb_fill_temp_col(tcol: *mut MdbColumn, col_name: *mut c_char, col_size: c_int, col_type: c_int, is_fixed: c_int) {
    libc::memset(tcol as *mut c_void, 0, std::mem::size_of::<MdbColumn>());
    libc::snprintf(
        (*tcol).name.as_mut_ptr(),
        std::mem::size_of_val(&(*tcol).name),
        b"%s\0".as_ptr() as *const c_char,
        col_name,
    );
    (*tcol).col_type = col_type;
    if (col_type == MDB_TEXT) || (col_type == MDB_MEMO) {
        (*tcol).col_size = col_size;
    } else {
        (*tcol).col_size = mdb_col_fixed_size(tcol);
    }
    (*tcol).is_fixed = is_fixed as std::os::raw::c_uchar;
}

/// void mdb_fill_temp_field(MdbField *field, void *value, int siz, int is_fixed, int is_null, int start, int colnum)
pub unsafe fn mdb_fill_temp_field(field: *mut MdbField, value: *mut c_void, siz: c_int, is_fixed: c_int, is_null: c_int, start: c_int, colnum: c_int) {
    (*field).value = value;
    (*field).siz = siz;
    (*field).is_fixed = is_fixed as std::os::raw::c_uchar;
    (*field).is_null = is_null as std::os::raw::c_uchar;
    (*field).start = start;
    (*field).colnum = colnum;
}

/// MdbTableDef *mdb_create_temp_table(MdbHandle *mdb, char *name)
pub unsafe fn mdb_create_temp_table(mdb: *mut MdbHandle, name: *mut c_char) -> *mut MdbTableDef {
    let entry: *mut MdbCatalogEntry;
    let table: *mut MdbTableDef;

    /* dummy up a catalog entry */
    entry = libc::calloc(1, std::mem::size_of::<MdbCatalogEntry>()) as *mut MdbCatalogEntry;
    (*entry).mdb = mdb;
    (*entry).object_type = MDB_TABLE;
    (*entry).table_pg = 0;
    libc::snprintf(
        (*entry).object_name.as_mut_ptr(),
        std::mem::size_of_val(&(*entry).object_name),
        b"%s\0".as_ptr() as *const c_char,
        name,
    );

    table = mdb_alloc_tabledef(entry);
    (*table).columns = g_ptr_array_new();
    (*table).is_temp_table = 1;
    (*table).temp_table_pages = g_ptr_array_new();

    table
}

/// void mdb_temp_table_add_col(MdbTableDef *table, MdbColumn *col)
pub unsafe fn mdb_temp_table_add_col(table: *mut MdbTableDef, col: *mut MdbColumn) {
    (*col).table = table;
    (*col).col_num = (*table).num_cols as c_int;
    if (*col).is_fixed == 0 {
        (*col).var_col_num = (*table).num_var_cols;
        (*table).num_var_cols += 1;
    }
    g_ptr_array_add(
        (*table).columns,
        g_memdup(col as *const c_void, std::mem::size_of::<MdbColumn>()),
    );
    (*table).num_cols += 1;
}

/// void mdb_temp_columns_end(MdbTableDef *table)
///
/// Should be called after setting up all temp table columns
pub unsafe fn mdb_temp_columns_end(table: *mut MdbTableDef) {
    let mut col: *mut MdbColumn;
    let mut i: c_uint;
    let mut start: c_uint = 0;

    i = 0;
    while i < (*table).num_cols {
        col = g_ptr_array_index((*table).columns, i as usize) as *mut MdbColumn;
        if (*col).is_fixed != 0 {
            (*col).fixed_offset = start as c_int;
            start += (*col).col_size as c_uint;
        }
        i += 1;
    }
}
