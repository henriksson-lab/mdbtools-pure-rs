//! Translation of `src/libmdb/table.c`

use crate::libmdb::backend::mdb_get_colbacktype_string;
use crate::libmdb::catalog::{mdb_catalog_entry, mdb_catalog_entry_ref, mdb_read_catalog};
use crate::libmdb::data::mdb_find_pg_row;
use crate::libmdb::dump::mdb_buffer_dump;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::{mdb_get_byte, mdb_get_int16, mdb_get_int32, mdb_read_pg};
use crate::libmdb::iconv::mdb_unicode2ascii;
use crate::libmdb::index::{mdb_free_indices, mdb_read_indices, write_index_dump};
use crate::libmdb::options::mdb_get_option;
use crate::libmdb::props::mdb_dump_props;
use crate::mdb_debug;
use crate::mdbtools::*;
use std::io::Write;
use std::ptr::NonNull;

/* ------------------------------------------------------------------ */
/* local helpers (built on top of fakeglib / std)                     */
/* ------------------------------------------------------------------ */

/// `strcasecmp(s1, s2)` — case-insensitive ASCII equality.
fn ascii_str_eq_ignore_case(s1: &[u8], s2: &[u8]) -> bool {
    s1.eq_ignore_ascii_case(s2)
}

/// `strcmp` for NUL-terminated C strings.
fn cstr_eq(a: &[u8], b: &[u8]) -> bool {
    a == b
}

/// `snprintf(dst, dst_len, "%s", src)` — copy C-string `src` into the
/// destination buffer with NUL termination, never overflowing.
fn copy_cstr_into(dst: &mut [u8], src: Option<&[u8]>) {
    if dst.is_empty() {
        return;
    }
    let n = if let Some(src) = src {
        let bytes = src;
        let cap = dst.len() - 1;
        let n = bytes.len().min(cap);
        dst[..n].copy_from_slice(&bytes[..n]);
        n
    } else {
        0
    };
    dst[n] = 0;
}

/// IS_JET3(mdb) macro
#[inline]
fn is_jet3(mdb: &mut MdbHandle) -> bool {
    mdb.fmt.pg_size == 2048
}

// (removed dead `mdb_col_comparer` qsort comparator — column sorting now uses
// an idiomatic Rust closure, so the `extern "C"` / `*const c_void` shim is gone.)

/// MdbTableDef *mdb_alloc_tabledef(MdbCatalogEntry *entry)
pub fn mdb_alloc_tabledef(entry: &mut MdbCatalogEntry) -> Box<MdbTableDef> {
    // Box-allocated (not `g_new0`-zeroed) because `MdbTableDef` now owns a
    // `Vec` field (`temp_table_pages`); a zeroed `Vec` would be UB.
    let mut t = Box::new(MdbTableDef::default());
    // Own a deep copy of the (read-only) catalog entry instead of aliasing it.
    // (Can't use `MdbCatalogEntry::clone`, which resets `props` for
    // `mdb_clone_handle`; here the table needs the property blocks preserved.)
    t.entry = Box::new(MdbCatalogEntry {
        object_name: entry.object_name,
        object_type: entry.object_type,
        table_pg: entry.table_pg,
        props: entry.props.clone(),
        flags: entry.flags,
    });
    let entry_ref = &*entry;
    let dst = &mut t.name[..];
    copy_cstr_into(dst, Some(entry_ref.name().to_bytes()));

    t
}

/// void mdb_free_tabledef(MdbTableDef *table)
///
/// Explicit-free entry point mirroring the C API. All fields (`columns`/
/// `indices`/`entry`/`usage_map`/`free_usage_map`) are self-freeing Rust
/// containers, so dropping the `Box` frees everything — this is just an explicit
/// `drop`. (`mdb_free_columns`/`_indices` only `.clear()`ed `Vec`s the `Box`
/// drop already clears.)
pub fn mdb_free_tabledef(table: Box<MdbTableDef>) {
    drop(table);
}

/// Read a table definition from a catalog entry.
pub fn mdb_read_table(
    mdb: &mut MdbHandle,
    entry: &mut MdbCatalogEntry,
) -> Option<Box<MdbTableDef>> {
    let mut table: Box<MdbTableDef>;
    let fmt: &'static MdbFormatConstants = mdb.fmt;
    let mut row_start: i32 = 0;
    let mut pg_row: i32;

    // Snapshot the read-only `table_pg` of `entry` we still need after the
    // `mdb_alloc_tabledef(entry)` (&mut) call below. `entry.props` is read later
    // by borrow (disjoint from `table`), so it needs no clone.
    let entry_table_pg = entry.table_pg;

    if mdb_read_pg(&mut *mdb, entry_table_pg) == 0 {
        eprintln!("mdb_read_table: Unable to read page {}", entry_table_pg);
        return None;
    }
    if mdb_get_byte(&mdb.pg_buf, 0) != 0x02u8 {
        eprintln!(
            "mdb_read_table: Page {} [size={}] is not a valid table definition page (First byte = 0x{:02X}, expected 0x02)",
            entry_table_pg,
            fmt.pg_size as i32,
            mdb_get_byte(&mdb.pg_buf, 0) as i32,
        );
        return None;
    }
    table = mdb_alloc_tabledef(entry);

    mdb_get_int16(&mdb.pg_buf, 8); /* len */

    /* Note that num_rows may be zero if the database was improperly closed.
     * See https://github.com/mdbtools/mdbtools/issues/120 for discussion. */
    {
        let t = &mut *table;
        t.num_rows = mdb_get_int32(&mdb.pg_buf, fmt.tab_num_rows_offset as i32) as u32;
        t.num_var_cols = mdb_get_int16(&mdb.pg_buf, fmt.tab_num_cols_offset as i32 - 2) as u32;
        t.num_cols = mdb_get_int16(&mdb.pg_buf, fmt.tab_num_cols_offset as i32) as u32;
        t.num_idxs = mdb_get_int32(&mdb.pg_buf, fmt.tab_num_idxs_offset as i32) as u32;
        t.num_real_idxs = mdb_get_int32(&mdb.pg_buf, fmt.tab_num_ridxs_offset as i32) as u32;
    }

    /* grab a copy of the usage map */
    pg_row = mdb_get_int32(&mdb.pg_buf, fmt.tab_usage_map_offset as i32) as i32;
    if mdb_find_pg_row(&mut *mdb, pg_row, &mut row_start, &mut table.map_sz) != 0 {
        eprintln!("mdb_read_table: Unable to find page row {}", pg_row);
        drop(table);
        return None;
    }
    /* First byte of usage_map is the map-type and must always be present */
    if table.map_sz < 1 {
        eprintln!("mdb_read_table: invalid map-size: {}", table.map_sz);
        drop(table);
        return None;
    }
    {
        let t = &mut *table;
        let alt = &mdb.alt_pg_buf;
        t.usage_map = alt[row_start as usize..row_start as usize + t.map_sz].to_vec();
        if mdb_get_option(MDB_DEBUG_USAGE as u64) != 0 {
            let stdout = std::io::stdout();
            let mut lock = stdout.lock();
            mdb_buffer_dump(&mut lock, &mdb.alt_pg_buf, row_start as usize, t.map_sz);
        }
        mdb_debug!(
            MDB_DEBUG_USAGE,
            "usage map found on page {} row {} start {} len {}",
            pg_row >> 8,
            pg_row & 0xff,
            row_start,
            t.map_sz
        );
    }

    /* grab a copy of the free space page map */
    pg_row = mdb_get_int32(&mdb.pg_buf, fmt.tab_free_map_offset as i32) as i32;
    if mdb_find_pg_row(&mut *mdb, pg_row, &mut row_start, &mut table.freemap_sz) != 0 {
        eprintln!("mdb_read_table: Unable to find page row {}", pg_row);
        drop(table);
        return None;
    }
    {
        let t = &mut *table;
        let alt = &mdb.alt_pg_buf;
        t.free_usage_map = alt[row_start as usize..row_start as usize + t.freemap_sz].to_vec();
        mdb_debug!(
            MDB_DEBUG_USAGE,
            "free map found on page {} row {} start {} len {}",
            pg_row >> 8,
            pg_row & 0xff,
            row_start,
            t.freemap_sz
        );

        t.first_data_pg = mdb_get_int16(&mdb.pg_buf, fmt.tab_first_dpg_offset as i32) as u32;

        if !entry.props.is_empty() {
            for (i, props) in entry.props.iter().enumerate() {
                if props.name.is_none() {
                    t.props = Some(i);
                }
            }
        }
    }

    Some(table)
}

/// Read a table definition by table name.
pub fn mdb_read_table_by_name(
    mdb: &mut MdbHandle,
    table_name: &[u8],
    obj_type: i32,
) -> Option<Box<MdbTableDef>> {
    if !mdb_read_catalog(mdb, obj_type) {
        mdb.read_error
            .get_or_insert_with(|| "cannot read database catalog".into());
        return None;
    }

    // Don't hold a shared `&*mdb` across the loop: `mdb_read_table` now needs
    // `&mut *mdb`. The entry pointer is raw (into mdb.catalog), so it doesn't
    // borrow `mdb`.
    let num_catalog = mdb.num_catalog;
    for i in 0..num_catalog {
        let idx = i as usize;
        if ascii_str_eq_ignore_case(
            mdb_catalog_entry_ref(&mdb.catalog, idx)?.name().to_bytes(),
            table_name,
        ) {
            // `mdb_read_table` needs `&mut *mdb` and the catalog entry, which
            // lives inside `mdb` — so move it out (leaving a `Default`
            // placeholder) to get two disjoint borrows, then put it back.
            // `mdb_read_table` never reads `mdb.catalog`, so the placeholder is
            // invisible for the duration. (No clone, no raw alias.)
            let mut entry = std::mem::take(&mut mdb.catalog[idx]);
            let result = mdb_read_table(&mut *mdb, &mut entry);
            mdb.catalog[idx] = entry;
            if result.is_none() {
                mdb.read_error
                    .get_or_insert_with(|| "cannot read table definition".into());
            }
            return result;
        }
    }

    None
}

/// u32 read_pg_if_32(MdbHandle *mdb, int *cur_pos)
pub fn read_pg_if_32(mdb: &mut MdbHandle, cur_pos: &mut i32) -> u32 {
    let mut c: [u8; 4] = [0; 4];

    read_pg_if_n(mdb, Some(&mut c), cur_pos, 4);
    mdb_get_int32(&c, 0) as u32
}

/// u16 read_pg_if_16(MdbHandle *mdb, int *cur_pos)
pub fn read_pg_if_16(mdb: &mut MdbHandle, cur_pos: &mut i32) -> u16 {
    let mut c: [u8; 2] = [0; 2];

    read_pg_if_n(mdb, Some(&mut c), cur_pos, 2);
    mdb_get_int16(&c, 0) as u16
}

/// u8 read_pg_if_8(MdbHandle *mdb, int *cur_pos)
pub fn read_pg_if_8(mdb: &mut MdbHandle, cur_pos: &mut i32) -> u8 {
    let mut c: u8 = 0;

    read_pg_if_n(mdb, Some(std::slice::from_mut(&mut c)), cur_pos, 1);
    c
}

/*
 * Read data into a buffer, advancing pages and setting the
 * page cursor as needed.  In the case that buf in NULL, pages
 * are still advanced and the page cursor is still updated.
 */
/// Read data into `buf`, advancing through chained pages as needed.
pub fn read_pg_if_n(
    mdb: &mut MdbHandle,
    mut buf: Option<&mut [u8]>,
    cur_pos: &mut i32,
    mut len: usize,
) -> bool {
    let mut pos = *cur_pos;
    *cur_pos = -1;
    let size = mdb.fmt.pg_size as usize;
    if pos < 0 || !(9..=MDB_PGSIZE).contains(&size) || buf.as_ref().is_some_and(|b| b.len() < len) {
        return false;
    }
    let mut written = 0;
    let mut visited = std::collections::HashSet::new();
    while len > 0 {
        while pos as usize >= size {
            let next = mdb_get_int32(&mdb.pg_buf, 4) as u32;
            if next == 0
                || next == mdb.cur_pg
                || !visited.insert(next)
                || mdb_read_pg(mdb, next as u64) == 0
                || mdb.pg_buf[0] as i32 != MDB_PAGE_TABLE
            {
                mdb.read_error = Some("truncated or circular table definition".into());
                return false;
            }
            pos -= size as i32 - 8;
        }
        let piece = len.min(size - pos as usize);
        if let Some(b) = buf.as_deref_mut() {
            b[written..written + piece]
                .copy_from_slice(&mdb.pg_buf[pos as usize..pos as usize + piece]);
        }
        pos += piece as i32;
        written += piece;
        len -= piece;
    }
    *cur_pos = pos;
    true
}

/// Index a column list, returning the raw `*mut MdbColumn` element.
#[inline]
pub fn mdb_column(cols: &[Box<MdbColumn>], i: usize) -> *mut MdbColumn {
    cols.get(i).map_or(std::ptr::null_mut(), |col| {
        std::ptr::from_ref(col.as_ref()).cast_mut()
    })
}

/// Safe shared-reference accessor for a column list element.
#[inline]
pub fn mdb_column_ref(cols: &[Box<MdbColumn>], i: usize) -> Option<&MdbColumn> {
    cols.get(i).map(Box::as_ref)
}

/// Append a cloned column definition to `columns`.
pub fn mdb_append_column(columns: &mut Vec<Box<MdbColumn>>, in_col: &mut MdbColumn) {
    columns.push(Box::new((*in_col).clone()));
}

/// Free all column definitions in `columns`.
pub fn mdb_free_columns(columns: &mut Vec<Box<MdbColumn>>) {
    // Each owned box drops here, recursively freeing the column's
    // `sargs`/`idx_sarg_cache` (`Vec<Box<MdbSarg>>`).
    columns.clear();
}

/// Returns `true` on success, `false` on read failure (the old C API returned
/// the column array pointer, `NULL` on failure).
pub fn mdb_read_columns(mdb: &mut MdbHandle, table: &mut MdbTableDef) -> bool {
    let fmt: &MdbFormatConstants = mdb.fmt;
    let mut cur_pos: i32;
    let mut name_sz: usize;

    if !table.columns.is_empty() || table.is_temp_table != 0 {
        return table.columns.len() == table.num_cols as usize;
    }
    if table.num_cols as usize > MDB_MAX_COLS
        || table.num_real_idxs
            > ((fmt.pg_size - fmt.tab_cols_start_offset as isize)
                / fmt.tab_ridx_entry_size as isize) as u32
        || mdb_read_pg(mdb, table.entry.table_pg) == 0
    {
        mdb.read_error = Some("invalid table definition".into());
        return false;
    }

    let mut col: Vec<u8> = vec![0u8; fmt.tab_col_entry_size as usize];

    cur_pos = fmt.tab_cols_start_offset as i32
        + (table.num_real_idxs as i32 * fmt.tab_ridx_entry_size as i32);

    /* new code based on patch submitted by Tim Nelson 2000.09.27 */

    /*
     ** column attributes
     */
    for _i in 0..table.num_cols {
        if !read_pg_if_n(
            &mut *mdb,
            Some(&mut col),
            &mut cur_pos,
            fmt.tab_col_entry_size as usize,
        ) {
            mdb_free_columns(&mut table.columns);
            return false;
        }
        let mut pcol = Box::new(MdbColumn::default());
        {
            let pc = &mut *pcol;
            if !matches!(col[0],1..=12|15..=20) {
                table.columns.clear();
                mdb.read_error = Some(format!("invalid column type {}", col[0]));
                return false;
            }
            pc.col_type = col[0] as i32;

            // col_num_offset == 1 or 5
            pc.col_num = col[fmt.col_num_offset as usize] as i32;

            //fprintf(stdout,"----- column %d -----\n",pcol->col_num);
            // col_var == 3 or 7
            pc.var_col_num = mdb_get_int16(&col, fmt.tab_col_offset_var as i32) as u32;
            //fprintf(stdout,"var column pos %d\n",pcol->var_col_num);

            // col_var == 5 or 9
            pc.row_col_num = mdb_get_int16(&col, fmt.tab_row_col_num_offset as i32);
            //fprintf(stdout,"row column num %d\n",pcol->row_col_num);

            if pc.col_type == MDB_NUMERIC
                || pc.col_type == MDB_MONEY
                || pc.col_type == MDB_FLOAT
                || pc.col_type == MDB_DOUBLE
            {
                pc.col_scale = col[fmt.col_scale_offset as usize] as i32;
                pc.col_prec = col[fmt.col_prec_offset as usize] as i32;
            }

            // col_flags_offset == 13 or 15
            let flags = col[fmt.col_flags_offset as usize];
            pc.is_fixed = if flags & 0x01 != 0 { 1 } else { 0 };
            pc.is_long_auto = if flags & 0x04 != 0 { 1 } else { 0 };
            pc.is_uuid_auto = if flags & 0x40 != 0 { 1 } else { 0 };

            // tab_col_offset_fixed == 14 or 21
            pc.fixed_offset = mdb_get_int16(&col, fmt.tab_col_offset_fixed as i32);
            //fprintf(stdout,"fixed column offset %d\n",pcol->fixed_offset);
            //fprintf(stdout,"col type %s\n",pcol->is_fixed ? "fixed" : "variable");

            if pc.col_type != MDB_BOOL {
                // col_size_offset == 16 or 23
                pc.col_size = mdb_get_int16(&col, fmt.col_size_offset as i32);
            } else {
                pc.col_size = 0;
            }
        }

        table.columns.push(pcol);
    }
    // `col` is an owned `Vec<u8>` — dropped at end of scope, no manual free.

    /*
     ** column names - ordered the same as the column attributes table
     */
    for i in 0..table.num_cols {
        if is_jet3(&mut *mdb) {
            name_sz = read_pg_if_8(&mut *mdb, &mut cur_pos) as usize;
        } else {
            name_sz = read_pg_if_16(&mut *mdb, &mut cur_pos) as usize;
        }
        let mut tmp_buf: Vec<u8> = vec![0u8; name_sz];
        if read_pg_if_n(&mut *mdb, Some(&mut tmp_buf), &mut cur_pos, name_sz) {
            let pc = &mut table.columns[i as usize];
            mdb_unicode2ascii(&mut *mdb, &tmp_buf, &mut pc.name);
        } else {
            table.columns.clear();
            return false;
        }
    }

    /* Sort the columns by col_num */
    table.columns.sort_by_key(|a| a.col_num);

    let allprops = &table.entry.props;
    if !allprops.is_empty() {
        for i in 0..table.num_cols {
            let pc = &mut table.columns[i as usize];
            for props in allprops {
                if props.name.as_deref() == Some(pc.name().to_bytes()) {
                    pc.props = Some(props.clone());
                    break;
                }
            }
        }
    }
    table.index_start_pg = mdb.cur_pg;
    table.index_start = cur_pos;
    true
}

/// void mdb_table_dump(MdbCatalogEntry *entry, FILE *outfile)
///
/// (The original C wrote unconditionally to `stdout`; the Rust port takes any
///  `std::io::Write` for testability.)
pub fn mdb_table_dump(
    mdb: &mut MdbHandle,
    entry: &mut MdbCatalogEntry,
    outfile: &mut dyn Write,
) -> std::io::Result<()> {
    let mut coln: i32;
    let mut pgnum: u32;

    let Some(mut table) = mdb_read_table(&mut *mdb, entry) else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid table",
        ));
    };

    let entry_ref = &*entry;
    writeln!(outfile, "definition page     = {}", entry_ref.table_pg)?;
    {
        let t = &*table;
        writeln!(outfile, "number of datarows  = {}", t.num_rows)?;
        writeln!(outfile, "number of columns   = {}", t.num_cols)?;
        writeln!(outfile, "number of indices   = {}", t.num_real_idxs)?;

        if let Some(props) = t.props.and_then(|pi| t.entry.props.get(pi)) {
            mdb_dump_props(props, outfile, false)?;
        }
    }
    if !mdb_read_columns(mdb, &mut table) || !mdb_read_indices(mdb, &mut table) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid columns or indices",
        ));
    }

    let t = &*table;
    for (i, c) in t.columns.iter().enumerate() {
        let name_s = c.name_str();
        let type_p = mdb_get_colbacktype_string(&*mdb, c);
        let type_s = String::from_utf8_lossy(&type_p);
        writeln!(
            outfile,
            "column {} Name: {:<20} Type: {}({})",
            i, name_s, type_s, c.col_size,
        )?;
        if let Some(p) = &c.props {
            mdb_dump_props(p, outfile, false)?;
        }
    }

    for idx in &t.indices {
        write_index_dump(t, idx, outfile)?;
    }
    if !t.usage_map.is_empty() {
        writeln!(outfile, "pages reserved by this object")?;
        writeln!(outfile, "usage map pg {}", t.map_base_pg)?;
        writeln!(outfile, "free map pg {}", t.freemap_base_pg)?;
        pgnum = 0;
        coln = 0;
        loop {
            let next =
                crate::libmdb::map::mdb_map_find_next(mdb, &t.usage_map, t.map_sz as u32, pgnum);
            if next < 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "cannot read usage map",
                ));
            }
            if next == 0 {
                break;
            }
            pgnum = next as u32;
            coln += 1;
            write!(outfile, "{:>6}", pgnum)?;
            if coln == 10 {
                writeln!(outfile)?;
                coln = 0;
            } else {
                write!(outfile, " ")?;
            }
        }
        writeln!(outfile)?;
    }

    // `table` drops here (the C original leaked it; dropping is observably
    // equivalent for this dump path and avoids the leak).
    drop(table);
    Ok(())
}

/// int mdb_is_user_table(MdbCatalogEntry *entry)
pub fn mdb_is_user_table(entry: &MdbCatalogEntry) -> i32 {
    (entry.object_type == MDB_TABLE && (entry.flags & 0x80000002u32 as i32) == 0) as i32
}

/// int mdb_is_system_table(MdbCatalogEntry *entry)
pub fn mdb_is_system_table(entry: &MdbCatalogEntry) -> i32 {
    (entry.object_type == MDB_TABLE && (entry.flags & 0x80000002u32 as i32) != 0) as i32
}

/// Property values are stored NUL-terminated; return the value sans trailing
/// NUL as raw bytes (Access data is codepage-encoded — no UTF-8 assumption).
fn prop_value_bytes(v: &[u8]) -> Vec<u8> {
    let end = if v.last() == Some(&0) {
        v.len() - 1
    } else {
        v.len()
    };
    v[..end].to_vec()
}

/// Look up a table property by `key`, returning its value bytes if present.
pub fn mdb_table_get_prop(table: &MdbTableDef, key: &[u8]) -> Option<Vec<u8>> {
    let pi = table.props?;
    let props = &(&table.entry.props)[pi];
    props.hash.get(key).map(|v| prop_value_bytes(v))
}

/// Look up a column property by `key`, returning its value bytes if present.
pub fn mdb_col_get_prop(col: &MdbColumn, key: &[u8]) -> Option<Vec<u8>> {
    let props = col.props.as_ref()?;
    props.hash.get(key).map(|v| prop_value_bytes(v))
}

/// int mdb_col_is_shortdate(const MdbColumn *col)
pub fn mdb_col_is_shortdate(col: &MdbColumn) -> i32 {
    (mdb_col_get_prop(col, b"Format").as_deref() == Some(&b"Short Date"[..])) as i32
}
