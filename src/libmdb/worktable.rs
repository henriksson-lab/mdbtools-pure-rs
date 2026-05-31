//! Translation of `src/libmdb/worktable.c`

use crate::libmdb::data::mdb_col_fixed_size;
use crate::libmdb::fakeglib::*;
use crate::libmdb::table::{mdb_alloc_tabledef, mdb_column};
use crate::mdbtools::*;
use std::ffi::CStr;
use std::os::raw::{c_char, c_void};

/*
 * Temp table routines.  These are currently used to generate mock results for
 * commands like "list tables" and "describe table"
 */

/// Copy NUL-terminated `src` into the fixed-size buffer `dst`, matching
/// `snprintf(dst, dst.len(), "%s", src)` semantics (truncates and always
/// NUL-terminates as long as `dst.len() > 0`).
fn copy_cstr_bounded(dst: &mut [u8], src: &[u8]) {
    if dst.is_empty() {
        return;
    }
    let max = dst.len() - 1;
    let take = src.len().min(max);
    dst[..take].copy_from_slice(&src[..take]);
    dst[take] = 0;
}

/// void mdb_fill_temp_col(MdbColumn *tcol, char *col_name, int col_size, int col_type, int is_fixed)
pub unsafe fn mdb_fill_temp_col(
    tcol: &mut MdbColumn,
    col_name: *mut c_char,
    col_size: i32,
    col_type: i32,
    is_fixed: bool,
) {
    *tcol = MdbColumn::default();
    let src_bytes = c_str_bytes(col_name);
    copy_cstr_bounded(&mut tcol.name, src_bytes);
    tcol.col_type = col_type;
    if (col_type == MDB_TEXT) || (col_type == MDB_MEMO) {
        tcol.col_size = col_size;
    } else {
        tcol.col_size = mdb_col_fixed_size(tcol);
    }
    tcol.is_fixed = is_fixed as u8;
}

/// void mdb_fill_temp_field(MdbField *field, void *value, int siz, int is_fixed, int is_null, int start, int colnum)
pub unsafe fn mdb_fill_temp_field(
    field: &mut MdbField,
    value: *mut c_void,
    siz: i32,
    is_fixed: bool,
    is_null: bool,
    start: i32,
    colnum: i32,
) {
    // Callers pass already-encoded bytes (or a null pointer for "no value");
    // wrap them as raw bytes so the packer's Binary passthrough writes them
    // verbatim. A non-null pointer with siz 0 stays non-null (empty), which the
    // temp-table pack path reads as "present, not null".
    field.value = if value.is_null() {
        MdbValue::Null
    } else if siz <= 0 {
        MdbValue::Binary(Vec::new())
    } else {
        MdbValue::Binary(std::slice::from_raw_parts(value as *const u8, siz as usize).to_vec())
    };
    field.siz = siz;
    field.is_fixed = is_fixed as u8;
    field.is_null = is_null as u8;
    field.start = start;
    field.colnum = colnum;
}

/// MdbTableDef *mdb_create_temp_table(MdbHandle *mdb, char *name)
pub unsafe fn mdb_create_temp_table(mdb: &mut MdbHandle, name: &[u8]) -> *mut MdbTableDef {
    /* dummy up a catalog entry */
    let entry = Box::into_raw(Box::new(MdbCatalogEntry::default()));
    {
        let entry_ref = &mut *entry;
        entry_ref.mdb = mdb as *mut MdbHandle;
        entry_ref.object_type = MDB_TABLE;
        entry_ref.table_pg = 0;
        copy_cstr_bounded(&mut entry_ref.object_name, name);
    }

    let table = mdb_alloc_tabledef(&mut *entry);
    let table_ref = &mut *table;
    // `columns` defaults to an empty `Vec` (see `MdbTableDef::default`).
    table_ref.is_temp_table = 1;
    // `temp_table_pages` defaults to an empty `Vec` (see `MdbTableDef::default`).

    table
}

/// void mdb_temp_table_add_col(MdbTableDef *table, MdbColumn *col)
pub unsafe fn mdb_temp_table_add_col(table: &mut MdbTableDef, col: &mut MdbColumn) {
    col.table = table;
    col.col_num = table.num_cols as i32;
    if col.is_fixed == 0 {
        col.var_col_num = table.num_var_cols;
        table.num_var_cols += 1;
    }
    table.columns.push(Box::new(col.clone()));
    table.num_cols += 1;
}

/// void mdb_temp_columns_end(MdbTableDef *table)
///
/// Should be called after setting up all temp table columns
pub unsafe fn mdb_temp_columns_end(table: &mut MdbTableDef) {
    let mut start: u32 = 0;

    for i in 0..table.num_cols {
        let col = &mut *mdb_column(&table.columns, i as usize);
        if col.is_fixed != 0 {
            col.fixed_offset = start as i32;
            start += col.col_size as u32;
        }
    }
}
