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

/// Copy NUL-terminated `src` into the fixed-size buffer at `dst`,
/// matching `snprintf(dst, dst_size, "%s", src)` semantics (truncates
/// and always NUL-terminates as long as `dst_size > 0`).
unsafe fn copy_cstr_bounded(dst: *mut c_char, dst_size: usize, src: *const c_char) {
    if dst_size == 0 {
        return;
    }
    let max = dst_size - 1;
    let mut i = 0usize;
    while i < max && *src.add(i) != 0 {
        *dst.add(i) = *src.add(i);
        i += 1;
    }
    *dst.add(i) = 0;
}

/// void mdb_fill_temp_col(MdbColumn *tcol, char *col_name, int col_size, int col_type, int is_fixed)
pub unsafe fn mdb_fill_temp_col(tcol: *mut MdbColumn, col_name: *mut c_char, col_size: c_int, col_type: c_int, is_fixed: c_int) {
    std::ptr::write_bytes(tcol as *mut u8, 0, std::mem::size_of::<MdbColumn>());
    let tcol_ref = &mut *tcol;
    copy_cstr_bounded(
        tcol_ref.name.as_mut_ptr(),
        std::mem::size_of_val(&tcol_ref.name),
        col_name,
    );
    tcol_ref.col_type = col_type;
    if (col_type == MDB_TEXT) || (col_type == MDB_MEMO) {
        tcol_ref.col_size = col_size;
    } else {
        tcol_ref.col_size = mdb_col_fixed_size(tcol);
    }
    tcol_ref.is_fixed = is_fixed as std::os::raw::c_uchar;
}

/// void mdb_fill_temp_field(MdbField *field, void *value, int siz, int is_fixed, int is_null, int start, int colnum)
pub unsafe fn mdb_fill_temp_field(field: *mut MdbField, value: *mut c_void, siz: c_int, is_fixed: c_int, is_null: c_int, start: c_int, colnum: c_int) {
    let field = &mut *field;
    field.value = value;
    field.siz = siz;
    field.is_fixed = is_fixed as std::os::raw::c_uchar;
    field.is_null = is_null as std::os::raw::c_uchar;
    field.start = start;
    field.colnum = colnum;
}

/// MdbTableDef *mdb_create_temp_table(MdbHandle *mdb, char *name)
pub unsafe fn mdb_create_temp_table(mdb: *mut MdbHandle, name: *mut c_char) -> *mut MdbTableDef {
    /* dummy up a catalog entry */
    let entry = g_malloc0(std::mem::size_of::<MdbCatalogEntry>()) as *mut MdbCatalogEntry;
    {
        let entry_ref = &mut *entry;
        entry_ref.mdb = mdb;
        entry_ref.object_type = MDB_TABLE;
        entry_ref.table_pg = 0;
        copy_cstr_bounded(
            entry_ref.object_name.as_mut_ptr(),
            std::mem::size_of_val(&entry_ref.object_name),
            name,
        );
    }

    let table = mdb_alloc_tabledef(entry);
    let table_ref = &mut *table;
    table_ref.columns = g_ptr_array_new();
    table_ref.is_temp_table = 1;
    table_ref.temp_table_pages = g_ptr_array_new();

    table
}

/// void mdb_temp_table_add_col(MdbTableDef *table, MdbColumn *col)
pub unsafe fn mdb_temp_table_add_col(table: *mut MdbTableDef, col: *mut MdbColumn) {
    let table_ref = &mut *table;
    let col_ref = &mut *col;
    col_ref.table = table;
    col_ref.col_num = table_ref.num_cols as c_int;
    if col_ref.is_fixed == 0 {
        col_ref.var_col_num = table_ref.num_var_cols;
        table_ref.num_var_cols += 1;
    }
    g_ptr_array_add(
        table_ref.columns,
        g_memdup(col as *const c_void, std::mem::size_of::<MdbColumn>()),
    );
    table_ref.num_cols += 1;
}

/// void mdb_temp_columns_end(MdbTableDef *table)
///
/// Should be called after setting up all temp table columns
pub unsafe fn mdb_temp_columns_end(table: *mut MdbTableDef) {
    let table = &mut *table;
    let mut start: c_uint = 0;

    for i in 0..table.num_cols {
        let col = &mut *(g_ptr_array_index(table.columns, i as usize) as *mut MdbColumn);
        if col.is_fixed != 0 {
            col.fixed_offset = start as c_int;
            start += col.col_size as c_uint;
        }
    }
}
