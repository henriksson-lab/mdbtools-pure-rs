//! Translation of `src/libmdb/worktable.c`

use crate::libmdb::data::mdb_col_fixed_size;
use crate::libmdb::fakeglib::*;
use crate::libmdb::table::mdb_alloc_tabledef;
use crate::mdbtools::*;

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
pub fn mdb_fill_temp_col(
    tcol: &mut MdbColumn,
    col_name: &[u8],
    col_size: i32,
    col_type: i32,
    is_fixed: bool,
) {
    *tcol = MdbColumn::default();
    copy_cstr_bounded(&mut tcol.name, col_name);
    tcol.col_type = col_type;
    if (col_type == MDB_TEXT) || (col_type == MDB_MEMO) {
        tcol.col_size = col_size;
    } else {
        tcol.col_size = mdb_col_fixed_size(tcol);
    }
    tcol.is_fixed = is_fixed as u8;
}

/// void mdb_fill_temp_field(MdbField *field, void *value, int siz, int is_fixed, int is_null, int start, int colnum)
pub fn mdb_fill_temp_field(
    field: &mut MdbField,
    value: &[u8],
    siz: i32,
    is_fixed: bool,
    is_null: bool,
    start: i32,
    colnum: i32,
) {
    // Callers pass already-encoded bytes; wrap the first `siz` bytes as raw
    // bytes so the packer's Binary passthrough writes them verbatim. `is_null`
    // selects a true NULL value (the old API used a null `value` pointer for
    // this); otherwise `siz <= 0` yields an empty buffer.
    field.value = if is_null {
        MdbValue::Null
    } else if siz <= 0 {
        MdbValue::Binary(Vec::new())
    } else {
        MdbValue::Binary(value[..siz as usize].to_vec())
    };
    field.siz = siz;
    field.is_fixed = is_fixed as u8;
    field.is_null = is_null as u8;
    field.start = start;
    field.colnum = colnum;
}

/// MdbTableDef *mdb_create_temp_table(MdbHandle *mdb, char *name)
pub fn mdb_create_temp_table(_mdb: &mut MdbHandle, name: &[u8]) -> *mut MdbTableDef {
    /* dummy up a catalog entry (local; mdb_alloc_tabledef clones it) */
    let mut entry = MdbCatalogEntry::default();
    entry.object_type = MDB_TABLE;
    entry.table_pg = 0;
    copy_cstr_bounded(&mut entry.object_name, name);

    // SAFETY: `mdb_alloc_tabledef` returns a fresh `Box::into_raw` allocation;
    // re-own it to set the field via a safe reference, then hand the raw ptr back.
    let mut table = unsafe { Box::from_raw(mdb_alloc_tabledef(&mut entry)) };
    // `columns` defaults to an empty `Vec` (see `MdbTableDef::default`).
    table.is_temp_table = 1;
    // `temp_table_pages` defaults to an empty `Vec` (see `MdbTableDef::default`).

    Box::into_raw(table)
}

/// void mdb_temp_table_add_col(MdbTableDef *table, MdbColumn *col)
pub fn mdb_temp_table_add_col(table: &mut MdbTableDef, col: &mut MdbColumn) {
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
pub fn mdb_temp_columns_end(table: &mut MdbTableDef) {
    let mut start: u32 = 0;

    for i in 0..table.num_cols as usize {
        let col = &mut table.columns[i];
        if col.is_fixed != 0 {
            col.fixed_offset = start as i32;
            start += col.col_size as u32;
        }
    }
}
