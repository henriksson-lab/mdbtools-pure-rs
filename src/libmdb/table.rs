//! Translation of `src/libmdb/table.c`

use crate::libmdb::backend::mdb_get_colbacktype_string;
use crate::libmdb::catalog::{mdb_catalog_entry, mdb_read_catalog};
use crate::libmdb::data::mdb_find_pg_row;
use crate::libmdb::dump::mdb_buffer_dump;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::{mdb_get_byte, mdb_get_int16, mdb_get_int32, mdb_read_pg};
use crate::libmdb::iconv::mdb_unicode2ascii;
use crate::libmdb::index::{mdb_free_indices, mdb_index, mdb_index_dump, mdb_read_indices};
use crate::libmdb::options::mdb_get_option;
use crate::libmdb::props::mdb_dump_props;
use crate::mdb_debug;
use crate::mdbtools::*;
use std::io::Write;
use std::os::raw::{c_char, c_void};
use std::ptr;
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
unsafe fn is_jet3(mdb: &mut MdbHandle) -> bool {
    (*mdb).f.as_ref().unwrap().borrow().jet_version == MDB_VER_JET3 as u32
}

// (removed dead `mdb_col_comparer` qsort comparator — column sorting now uses
// an idiomatic Rust closure, so the `extern "C"` / `*const c_void` shim is gone.)

/// MdbTableDef *mdb_alloc_tabledef(MdbCatalogEntry *entry)
pub unsafe fn mdb_alloc_tabledef(entry: &mut MdbCatalogEntry) -> *mut MdbTableDef {
    // Box-allocated (not `g_new0`-zeroed) because `MdbTableDef` now owns a
    // `Vec` field (`temp_table_pages`); a zeroed `Vec` would be UB.
    let table = Box::into_raw(Box::new(MdbTableDef::default()));
    let t = &mut *table;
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

    table
}

/// void mdb_free_tabledef(MdbTableDef *table)
pub unsafe fn mdb_free_tabledef(table: *mut MdbTableDef) {
    if table.is_null() {
        return;
    }
    {
        let t = &mut *table;
        // `entry` is now an owned `Box<MdbCatalogEntry>` (a clone) — it drops
        // with the table for both real and temp tables; no manual free.
        mdb_free_columns(&mut t.columns);
        mdb_free_indices(&mut t.indices);
        // usage_map / free_usage_map are owned `Vec<u8>` — dropped with the Box.
    }
    drop(Box::from_raw(table));
}

/// Read a table definition from a catalog entry.
pub unsafe fn mdb_read_table(
    mdb: &mut MdbHandle,
    entry: &mut MdbCatalogEntry,
) -> Option<NonNull<MdbTableDef>> {
    let table: *mut MdbTableDef;
    // Read-only view via raw pointer so it doesn't hold a borrow of `entry`
    // across the `mdb_alloc_tabledef(entry)` (&mut) call below.
    let entry_ref = &*(entry as *const MdbCatalogEntry);
    let mdb: *mut MdbHandle = mdb;
    let fmt: *const MdbFormatConstants = (*mdb).fmt;
    let mut row_start: i32 = 0;
    let mut pg_row: i32;
    let pg_buf: *mut c_void = (*mdb).pg_buf.as_mut_ptr() as *mut c_void;

    if mdb_read_pg(&mut *mdb, entry_ref.table_pg) == 0 {
        eprintln!("mdb_read_table: Unable to read page {}", entry_ref.table_pg);
        return None;
    }
    if mdb_get_byte(&(*mdb).pg_buf, 0) != 0x02u8 {
        eprintln!(
            "mdb_read_table: Page {} [size={}] is not a valid table definition page (First byte = 0x{:02X}, expected 0x02)",
            entry_ref.table_pg,
            (*fmt).pg_size as i32,
            mdb_get_byte(&(*mdb).pg_buf, 0) as i32,
        );
        return None;
    }
    table = mdb_alloc_tabledef(entry);

    mdb_get_int16(&(*mdb).pg_buf, 8); /* len */

    /* Note that num_rows may be zero if the database was improperly closed.
     * See https://github.com/mdbtools/mdbtools/issues/120 for discussion. */
    {
        let t = &mut *table;
        t.num_rows = mdb_get_int32(&(*mdb).pg_buf, (*fmt).tab_num_rows_offset as i32) as u32;
        t.num_var_cols = mdb_get_int16(&(*mdb).pg_buf, (*fmt).tab_num_cols_offset as i32 - 2) as u32;
        t.num_cols = mdb_get_int16(&(*mdb).pg_buf, (*fmt).tab_num_cols_offset as i32) as u32;
        t.num_idxs = mdb_get_int32(&(*mdb).pg_buf, (*fmt).tab_num_idxs_offset as i32) as u32;
        t.num_real_idxs = mdb_get_int32(&(*mdb).pg_buf, (*fmt).tab_num_ridxs_offset as i32) as u32;
    }

    /* grab a copy of the usage map */
    pg_row = mdb_get_int32(&(*mdb).pg_buf, (*fmt).tab_usage_map_offset as i32) as i32;
    if mdb_find_pg_row(
        &mut *mdb,
        pg_row,
        ptr::addr_of_mut!(row_start),
        ptr::addr_of_mut!((*table).map_sz),
    ) != 0
    {
        eprintln!("mdb_read_table: Unable to find page row {}", pg_row);
        mdb_free_tabledef(table);
        return None;
    }
    /* First byte of usage_map is the map-type and must always be present */
    if (*table).map_sz < 1 {
        eprintln!("mdb_read_table: invalid map-size: {}", (*table).map_sz);
        mdb_free_tabledef(table);
        return None;
    }
    {
        let t = &mut *table;
        let alt = &(*mdb).alt_pg_buf;
        t.usage_map = alt[row_start as usize..row_start as usize + t.map_sz].to_vec();
        if mdb_get_option(MDB_DEBUG_USAGE as u64) != 0 {
            let stdout = std::io::stdout();
            let mut lock = stdout.lock();
            mdb_buffer_dump(&mut lock, &(*mdb).alt_pg_buf, row_start as usize, t.map_sz);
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
    pg_row = mdb_get_int32(&(*mdb).pg_buf, (*fmt).tab_free_map_offset as i32) as i32;
    if mdb_find_pg_row(
        &mut *mdb,
        pg_row,
        ptr::addr_of_mut!(row_start),
        ptr::addr_of_mut!((*table).freemap_sz),
    ) != 0
    {
        eprintln!("mdb_read_table: Unable to find page row {}", pg_row);
        mdb_free_tabledef(table);
        return None;
    }
    {
        let t = &mut *table;
        let alt = &(*mdb).alt_pg_buf;
        t.free_usage_map = alt[row_start as usize..row_start as usize + t.freemap_sz].to_vec();
        mdb_debug!(
            MDB_DEBUG_USAGE,
            "free map found on page {} row {} start {} len {}",
            pg_row >> 8,
            pg_row & 0xff,
            row_start,
            t.freemap_sz
        );

        t.first_data_pg = mdb_get_int16(&(*mdb).pg_buf, (*fmt).tab_first_dpg_offset as i32) as u32;

        if !entry_ref.props.is_empty() {
            for (i, props) in entry_ref.props.iter().enumerate() {
                if props.name.is_none() {
                    t.props = Some(i);
                }
            }
        }
    }

    Some(NonNull::new_unchecked(table))
}

/// Read a table definition by table name.
pub unsafe fn mdb_read_table_by_name(
    mdb: &mut MdbHandle,
    table_name: &[u8],
    obj_type: i32,
) -> Option<NonNull<MdbTableDef>> {
    mdb_read_catalog(mdb, obj_type);

    // Don't hold a shared `&*mdb` across the loop: `mdb_read_table` now needs
    // `&mut *mdb`. The entry pointer is raw (into mdb.catalog), so it doesn't
    // borrow `mdb`.
    let num_catalog = (*mdb).num_catalog;
    for i in 0..num_catalog {
        let entry = mdb_catalog_entry(&(*mdb).catalog, i as usize);
        if ascii_str_eq_ignore_case((*entry).name().to_bytes(), table_name) {
            return mdb_read_table(&mut *mdb, &mut *entry);
        }
    }

    None
}

/// u32 read_pg_if_32(MdbHandle *mdb, int *cur_pos)
pub unsafe fn read_pg_if_32(mdb: &mut MdbHandle, cur_pos: &mut i32) -> u32 {
    let mut c: [u8; 4] = [0; 4];

    read_pg_if_n(mdb, Some(&mut c), cur_pos, 4);
    mdb_get_int32(&c, 0) as u32
}

/// u16 read_pg_if_16(MdbHandle *mdb, int *cur_pos)
pub unsafe fn read_pg_if_16(mdb: &mut MdbHandle, cur_pos: &mut i32) -> u16 {
    let mut c: [u8; 2] = [0; 2];

    read_pg_if_n(mdb, Some(&mut c), cur_pos, 2);
    mdb_get_int16(&c, 0) as u16
}

/// u8 read_pg_if_8(MdbHandle *mdb, int *cur_pos)
pub unsafe fn read_pg_if_8(mdb: &mut MdbHandle, cur_pos: &mut i32) -> u8 {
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
pub unsafe fn read_pg_if_n(
    mdb: &mut MdbHandle,
    mut buf: Option<&mut [u8]>,
    cur_pos: &mut i32,
    mut len: usize,
) -> bool {
    let mut written = 0usize;

    if *cur_pos < 0 {
        return false;
    }

    /* Advance to page which contains the first byte */
    while *cur_pos as isize >= (*mdb.fmt).pg_size {
        let next_pg = mdb_get_int32(&mdb.pg_buf, 4) as u64;
        if mdb_read_pg(mdb, next_pg) == 0 {
            return false;
        }
        *cur_pos -= ((*mdb.fmt).pg_size - 8) as i32;
    }
    /* Copy pages into buffer */
    while *cur_pos as usize + len >= (*mdb.fmt).pg_size as usize {
        let piece_len = (*mdb.fmt).pg_size as usize - *cur_pos as usize;
        if let Some(b) = buf.as_deref_mut() {
            if written + piece_len > b.len() {
                return false;
            }
            b[written..written + piece_len].copy_from_slice(
                &mdb.pg_buf[*cur_pos as usize..*cur_pos as usize + piece_len],
            );
            written += piece_len;
        }
        len -= piece_len;
        let next_pg = mdb_get_int32(&mdb.pg_buf, 4) as u64;
        if mdb_read_pg(mdb, next_pg) == 0 {
            return false;
        }
        *cur_pos = 8;
    }
    /* Copy into buffer from final page */
    if len != 0 {
        if let Some(b) = buf.as_deref_mut() {
            if written + len > b.len() {
                return false;
            }
            b[written..written + len]
                .copy_from_slice(&mdb.pg_buf[*cur_pos as usize..*cur_pos as usize + len]);
        }
    }
    *cur_pos += len as i32;
    true
}

/// Index a column list, returning the raw `*mut MdbColumn` element.
#[inline]
pub unsafe fn mdb_column(cols: &[Box<MdbColumn>], i: usize) -> *mut MdbColumn {
    cols[i].as_ref() as *const MdbColumn as *mut MdbColumn
}

/// Append a cloned column definition to `columns`.
pub unsafe fn mdb_append_column(columns: &mut Vec<Box<MdbColumn>>, in_col: &mut MdbColumn) {
    columns.push(Box::new((*in_col).clone()));
}

/// Free all column definitions in `columns`.
pub unsafe fn mdb_free_columns(columns: &mut Vec<Box<MdbColumn>>) {
    // Each owned box drops here, recursively freeing the column's
    // `sargs`/`idx_sarg_cache` (`Vec<Box<MdbSarg>>`).
    columns.clear();
}

/// Returns `true` on success, `false` on read failure (the old C API returned
/// the column array pointer, `NULL` on failure).
pub unsafe fn mdb_read_columns(mdb: &mut MdbHandle, table: &mut MdbTableDef) -> bool {
    let table_ptr: *mut MdbTableDef = table;
    let mdb: *mut MdbHandle = mdb;
    let fmt: &MdbFormatConstants = &*(*mdb).fmt;
    let mut pcol: *mut MdbColumn;
    let mut cur_pos: i32;
    let mut name_sz: usize;

    table.columns.clear();

    let mut col: Vec<u8> = vec![0u8; fmt.tab_col_entry_size as usize];

    cur_pos = fmt.tab_cols_start_offset as i32
        + (table.num_real_idxs as i32 * fmt.tab_ridx_entry_size as i32);

    /* new code based on patch submitted by Tim Nelson 2000.09.27 */

    /*
     ** column attributes
     */
    for _i in 0..table.num_cols {
        if !read_pg_if_n(&mut *mdb, Some(&mut col), &mut cur_pos, fmt.tab_col_entry_size as usize) {
            mdb_free_columns(&mut table.columns);
            return false;
        }
        pcol = Box::into_raw(Box::new(MdbColumn::default()));
        {
            let pc = &mut *pcol;
            pc.col_type = col[0] as i32;

            // col_num_offset == 1 or 5
            pc.col_num = col[fmt.col_num_offset as usize] as i32;

            //fprintf(stdout,"----- column %d -----\n",pcol->col_num);
            // col_var == 3 or 7
            pc.var_col_num = mdb_get_int16(
                &col,
                fmt.tab_col_offset_var as i32,
            ) as u32;
            //fprintf(stdout,"var column pos %d\n",pcol->var_col_num);

            // col_var == 5 or 9
            pc.row_col_num = mdb_get_int16(
                &col,
                fmt.tab_row_col_num_offset as i32,
            );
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
            pc.fixed_offset = mdb_get_int16(
                &col,
                fmt.tab_col_offset_fixed as i32,
            );
            //fprintf(stdout,"fixed column offset %d\n",pcol->fixed_offset);
            //fprintf(stdout,"col type %s\n",pcol->is_fixed ? "fixed" : "variable");

            if pc.col_type != MDB_BOOL {
                // col_size_offset == 16 or 23
                pc.col_size = mdb_get_int16(
                    &col,
                    fmt.col_size_offset as i32,
                );
            } else {
                pc.col_size = 0;
            }
        }

        // `pcol` came from `g_new0` (a `Box::into_raw`); re-take ownership. The
        // raw `pcol` stays valid afterward (the box keeps a stable address).
        table.columns.push(Box::from_raw(pcol));
    }
    // `col` is an owned `Vec<u8>` — dropped at end of scope, no manual free.

    /*
     ** column names - ordered the same as the column attributes table
     */
    for i in 0..table.num_cols {
        pcol = mdb_column(&table.columns, i as usize);

        if is_jet3(&mut *mdb) {
            name_sz = read_pg_if_8(&mut *mdb, &mut cur_pos) as usize;
        } else {
            name_sz = read_pg_if_16(&mut *mdb, &mut cur_pos) as usize;
        }
        let mut tmp_buf: Vec<u8> = vec![0u8; name_sz];
        if read_pg_if_n(&mut *mdb, Some(&mut tmp_buf), &mut cur_pos, name_sz) {
            let pc = &mut *pcol;
            mdb_unicode2ascii(
                &mut *mdb,
                tmp_buf.as_ptr() as *const c_char,
                name_sz,
                pc.name.as_mut_ptr() as *mut c_char,
                std::mem::size_of_val(&pc.name),
            );
        }
    }

    /* Sort the columns by col_num */
    table
        .columns
        .sort_by(|a, b| (**a).col_num.cmp(&(**b).col_num));

    let allprops = &(*table.entry).props;
    if !allprops.is_empty() {
        for i in 0..table.num_cols {
            pcol = mdb_column(&table.columns, i as usize);
            let pc = &mut *pcol;
            for j in 0..allprops.len() {
                let props = &allprops[j];
                if props.name.as_deref() == Some(pc.name().to_bytes()) {
                    pc.props = Some(props.clone());
                    break;
                }
            }
        }
    }
    table.index_start = cur_pos;
    true
}

/// void mdb_table_dump(MdbCatalogEntry *entry, FILE *outfile)
///
/// (The original C wrote unconditionally to `stdout`; the Rust port takes any
///  `std::io::Write` for testability.)
pub unsafe fn mdb_table_dump(
    mdb: &mut MdbHandle,
    entry: &mut MdbCatalogEntry,
    outfile: &mut dyn Write,
) {
    let mut col: *mut MdbColumn;
    let mut coln: i32;
    let mut idx: *mut MdbIndex;
    let mut pgnum: u32;

    let Some(table) = mdb_read_table(&mut *mdb, entry) else {
        return;
    };
    let table = table.as_ptr();

    let entry_ref = &*entry;
    let _ = writeln!(outfile, "definition page     = {}", entry_ref.table_pg);
    {
        let t = &*table;
        let _ = writeln!(outfile, "number of datarows  = {}", t.num_rows);
        let _ = writeln!(outfile, "number of columns   = {}", t.num_cols);
        let _ = writeln!(outfile, "number of indices   = {}", t.num_real_idxs);

        if let Some(pi) = t.props {
            mdb_dump_props(&(&(*t.entry).props)[pi], outfile, false);
        }
    }
    mdb_read_columns(&mut *mdb, &mut *table);
    mdb_read_indices(&mut *mdb, &mut *table);

    let t = &*table;
    for i in 0..t.num_cols {
        col = mdb_column(&t.columns, i as usize);
        let c = &*col;

        let name_s = c.name_str();
        let type_p = mdb_get_colbacktype_string(&*mdb, &*col);
        let type_s = String::from_utf8_lossy(&type_p);
        let _ = writeln!(
            outfile,
            "column {} Name: {:<20} Type: {}({})",
            i, name_s, type_s, c.col_size,
        );
        if let Some(p) = &c.props {
            mdb_dump_props(p, outfile, false);
        }
    }

    for i in 0..t.num_idxs {
        idx = mdb_index(&t.indices, i as usize);
        mdb_index_dump(&mut *table, &mut *idx);
    }
    if !t.usage_map.is_empty() {
        let _ = writeln!(outfile, "pages reserved by this object");
        let _ = writeln!(outfile, "usage map pg {}", t.map_base_pg);
        let _ = writeln!(outfile, "free map pg {}", t.freemap_base_pg);
        pgnum = mdb_get_int32(&t.usage_map, 1) as u32;
        /* the first 5 bytes of the usage map mean something */
        coln = 0;
        let mut i = 5usize;
        while i < t.map_sz {
            for bitn in 0..8u32 {
                if t.usage_map[i] & (1 << bitn) != 0 {
                    coln += 1;
                    let _ = write!(outfile, "{:>6}", pgnum);
                    if coln == 10 {
                        let _ = writeln!(outfile);
                        coln = 0;
                    } else {
                        let _ = write!(outfile, " ");
                    }
                }
                pgnum += 1;
            }
            i += 1;
        }
        let _ = writeln!(outfile);
    }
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
    let end = if v.last() == Some(&0) { v.len() - 1 } else { v.len() };
    v[..end].to_vec()
}

/// Look up a table property by `key`, returning its value bytes if present.
pub unsafe fn mdb_table_get_prop(table: &MdbTableDef, key: &[u8]) -> Option<Vec<u8>> {
    let pi = table.props?;
    let props = &(&(*table.entry).props)[pi];
    props.hash.get(key).map(|v| prop_value_bytes(v))
}

/// Look up a column property by `key`, returning its value bytes if present.
pub unsafe fn mdb_col_get_prop(col: &MdbColumn, key: &[u8]) -> Option<Vec<u8>> {
    let props = col.props.as_ref()?;
    props.hash.get(key).map(|v| prop_value_bytes(v))
}

/// int mdb_col_is_shortdate(const MdbColumn *col)
pub unsafe fn mdb_col_is_shortdate(col: &MdbColumn) -> i32 {
    (mdb_col_get_prop(col, b"Format").as_deref() == Some(&b"Short Date"[..])) as i32
}
