//! Translation of `src/libmdb/data.c`

use crate::libmdb::dump::mdb_buffer_dump_stdout as mdb_buffer_dump;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
use crate::libmdb::iconv::*;
use crate::libmdb::index::*;
use crate::libmdb::map::*;
use crate::libmdb::money::*;
use crate::libmdb::options::*;
use crate::libmdb::sargs::*;
use crate::libmdb::table::*;
use crate::libmdb::write::*;
use crate::mdb_debug;
use crate::mdbtools::*;
use std::os::raw::c_char;

// #define OFFSET_MASK 0x1fff
const OFFSET_MASK: i32 = 0x1fff;
// #define OLE_BUFFER_SIZE (MDB_BIND_SIZE*64)
const OLE_BUFFER_SIZE: usize = MDB_BIND_SIZE * 64;

/// static const int noleap_cal[] = {0,31,59,90,120,151,181,212,243,273,304,334,365};
static noleap_cal: [i32; 13] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334, 365];
/// static const int leap_cal[] = {0,31,60,91,121,152,182,213,244,274,305,335,366};
static leap_cal: [i32; 13] = [0, 31, 60, 91, 121, 152, 182, 213, 244, 274, 305, 335, 366];

/// static const char boolean_false_number[] = "0";
static boolean_false_number: &[u8] = b"0";
/// static const char boolean_true_number[] = "1";
static boolean_true_number: &[u8] = b"1";
/// static const char boolean_false_word[] = "FALSE";
static boolean_false_word: &[u8] = b"FALSE";
/// static const char boolean_true_word[] = "TRUE";
static boolean_true_word: &[u8] = b"TRUE";

/// `strcasecmp(s1, s2)` — case-insensitive ASCII equality.
fn ascii_str_eq_ignore_case(s1: &[u8], s2: &[u8]) -> bool {
    s1.eq_ignore_ascii_case(s2)
}

/// `strcpy(dst, src)` over a `&mut [u8]` writer. Caller must ensure dst has
/// at least `src.len() + 1` bytes.
fn cstrcpy_into(dst: &mut [u8], src: &[u8]) {
    let bytes = src;
    dst[..bytes.len()].copy_from_slice(bytes);
    dst[bytes.len()] = 0;
}

/// `snprintf(dst, dst_len, "%s", src)` — copy `src` into `dst` with NUL
/// termination, never overflowing the destination slice.
fn copy_cstr_into(dst: &mut [u8], src: Option<&[u8]>) {
    if dst.is_empty() {
        return;
    }
    let n = if let Some(src) = src {
        let bytes = src;
        let cap = dst.len() - 1; // leave room for NUL
        let n = bytes.len().min(cap);
        dst[..n].copy_from_slice(&bytes[..n]);
        n
    } else {
        0
    };
    dst[n] = 0;
}

fn nul_terminated_bytes(buf: &[u8]) -> &[u8] {
    let end = buf.iter().position(|&byte| byte == 0).unwrap_or(buf.len());
    &buf[..end]
}

/// void mdb_set_bind_size(MdbHandle *mdb, size_t bind_size)
pub fn mdb_set_bind_size(mdb: &mut MdbHandle, bind_size: usize) {
    mdb.bind_size = bind_size;
}

/// Set the date format (a byte string, copied into the handle's fixed buffer).
pub fn mdb_set_date_fmt(mdb: &mut MdbHandle, fmt: &[u8]) {
    copy_cstr_into(&mut mdb.date_fmt[..], Some(fmt));
}

/// Set the short-date format (a byte string, copied into the fixed buffer).
pub fn mdb_set_shortdate_fmt(mdb: &mut MdbHandle, fmt: &[u8]) {
    copy_cstr_into(&mut mdb.shortdate_fmt[..], Some(fmt));
}

/// void mdb_set_repid_fmt(MdbHandle *mdb, MdbUuidFormat format)
pub fn mdb_set_repid_fmt(mdb: &mut MdbHandle, format: MdbUuidFormat) {
    mdb.repid_fmt = format;
}

/// void mdb_set_boolean_fmt_numbers(MdbHandle *mdb)
pub fn mdb_set_boolean_fmt_numbers(mdb: &mut MdbHandle) {
    mdb.boolean_false_value = Some(boolean_false_number);
    mdb.boolean_true_value = Some(boolean_true_number);
}

/// void mdb_set_boolean_fmt_words(MdbHandle *mdb)
pub fn mdb_set_boolean_fmt_words(mdb: &mut MdbHandle) {
    mdb.boolean_false_value = Some(boolean_false_word);
    mdb.boolean_true_value = Some(boolean_true_word);
}

/// Bind column `col_num` (1-based) for output: the column allocates an owned
/// `bind_size`-byte buffer that each fetched row's formatted value is written
/// into (read back via [`mdb_col_bound_value`] / [`mdb_col_bound_len`]). This
/// replaces the C API's `void *bind_ptr, int *len_ptr` raw user pointers.
///
/// int mdb_bind_column(MdbTableDef *table, int col_num, void *bind_ptr, int *len_ptr)
pub fn mdb_bind_column(table: &mut MdbTableDef, mut col_num: i32, bind_size: usize) -> i32 {
    if table.columns.is_empty() || table.num_cols as usize > table.columns.len() {
        return -1;
    }
    /*
     ** the column arrary is 0 based, so decrement to get 1 based parameter
     */
    if col_num <= 0 {
        return -1;
    }
    col_num -= 1;

    if col_num >= 0 && col_num < table.num_cols as i32 {
        if !mdb_col_bind(&mut table.columns[col_num as usize], bind_size) {
            return -1;
        }
        return col_num + 1;
    }

    -1
}

/// int mdb_bind_column_by_name(MdbTableDef *table, c_char *col_name, void *bind_ptr, int *len_ptr)
pub fn mdb_bind_column_by_name(table: &mut MdbTableDef, col_name: &[u8], bind_size: usize) -> i32 {
    let mut col_num: i32 = -1;

    if table.columns.is_empty() || table.num_cols as usize > table.columns.len() {
        return -1;
    }

    for i in 0..table.num_cols {
        let c = &mut table.columns[i as usize];
        if ascii_str_eq_ignore_case(c.name().to_bytes(), col_name) {
            col_num = i as i32 + 1;
            if !mdb_col_bind(c, bind_size) {
                return -1;
            }
            break;
        }
    }

    col_num
}

/// Enable output binding on a column with an owned `bind_size`-byte buffer.
/// Returns false if the buffer cannot be allocated. Existing bindings survive failure.
pub fn mdb_col_bind(col: &mut MdbColumn, bind_size: usize) -> bool {
    let Some(buffer) = zeroed_buffer(bind_size.max(1)) else {
        return false;
    };
    col.bound = true;
    col.bound_value = buffer;
    col.bound_len = 0;
    true
}

fn zeroed_buffer(size: usize) -> Option<Vec<u8>> {
    if size <= MDB_BIND_SIZE {
        return Some(vec![0; size]);
    }
    let mut buffer = Vec::new();
    buffer.try_reserve_exact(size).ok()?;
    buffer.resize(size, 0);
    Some(buffer)
}

/// The current row's formatted value for a bound column, as the full owned
/// buffer (NUL-terminated; use [`mdb_col_bound_len`] for the byte count, or
/// treat it as a C string). Empty slice if the column is not bound.
pub fn mdb_col_bound_value(col: &MdbColumn) -> &[u8] {
    if col.bound {
        &col.bound_value
    } else {
        &[]
    }
}

/// Mutable view of a bound column's buffer (for in-place edits before an
/// `mdb_update_row`). Empty slice if not bound.
pub fn mdb_col_bound_value_mut(col: &mut MdbColumn) -> &mut [u8] {
    if col.bound {
        &mut col.bound_value
    } else {
        &mut []
    }
}

/// Length (in bytes) written into a bound column's buffer for the current row.
pub fn mdb_col_bound_len(col: &MdbColumn) -> i32 {
    col.bound_len
}

/// Raw `*const c_char` view of a bound column's buffer (NUL-terminated),
/// for callers that still format via C-string helpers. Null if not bound.
pub fn mdb_col_bound_ptr(col: &MdbColumn) -> *const c_char {
    if col.bound {
        col.bound_value.as_ptr().cast::<c_char>()
    } else {
        std::ptr::null()
    }
}

/**
 * mdb_find_pg_row
 * @mdb: Database file handle
 * @pg_row: Lower byte contains the row number, the upper three contain page
 * @buf: Pointer for returning a pointer to the page
 * @off: Pointer for returning an offset to the row
 * @len: Pointer for returning the length of the row
 *
 * Returns: 0 on success. -1 on failure.
 */
/// int mdb_find_pg_row(MdbHandle *mdb, int pg_row, int *off, size_t *len)
pub fn mdb_find_pg_row(mdb: &mut MdbHandle, pg_row: i32, off: &mut i32, len: &mut usize) -> i32 {
    let pg = (pg_row as u32) >> 8;
    let row: u32 = (pg_row & 0xff) as u32;

    if mdb_read_alt_pg(mdb, pg as u64) != mdb.fmt.pg_size {
        return -1;
    }
    let saved = mdb.cur_pg;
    mdb_swap_pgbuf(mdb);
    let result = mdb_find_row(&mut *mdb, row as i32, off, len);
    mdb_swap_pgbuf(mdb);
    mdb.cur_pg = saved;
    if result != 0 {
        mdb.read_error = Some(format!("invalid row {row} on page {pg}"));
    }
    *off &= OFFSET_MASK;
    result
}

/// int mdb_find_row(MdbHandle *mdb, int row, int *start, size_t *len)
pub fn mdb_find_row(mdb: &mut MdbHandle, row: i32, start: &mut i32, len: &mut usize) -> i32 {
    let fmt = mdb.fmt;
    let rco: i32 = fmt.row_count_offset as i32;

    if !(0..=1000).contains(&row)
        || rco + 4 + 2 * row > fmt.pg_size as i32
        || row >= mdb_get_int16(&mdb.pg_buf, rco)
    {
        return -1;
    }

    *start = mdb_get_int16(&mdb.pg_buf, rco + 2 + row * 2);
    let next_start: i32 = if row == 0 {
        fmt.pg_size as i32
    } else {
        mdb_get_int16(&mdb.pg_buf, rco + row * 2) & OFFSET_MASK
    };

    if (*start & OFFSET_MASK) >= fmt.pg_size as i32
        || (*start & OFFSET_MASK) > next_start
        || next_start > fmt.pg_size as i32
    {
        return -1;
    }
    *len = (next_start - (*start & OFFSET_MASK)) as usize;

    0
}

/// int mdb_find_end_of_row(MdbHandle *mdb, int row)
pub fn mdb_find_end_of_row(mdb: &mut MdbHandle, row: i32) -> i32 {
    let fmt = mdb.fmt;
    let rco: i32 = fmt.row_count_offset as i32;

    if !(0..=1000).contains(&row)
        || rco + 4 + 2 * row > fmt.pg_size as i32
        || row >= mdb_get_int16(&mdb.pg_buf, rco)
    {
        return -1;
    }

    let row_end: i32 = if row == 0 {
        fmt.pg_size as i32
    } else {
        mdb_get_int16(&mdb.pg_buf, rco + row * 2) & OFFSET_MASK
    };
    row_end - 1
}

/// int mdb_is_null(unsigned char *null_mask, int col_num)
pub fn mdb_is_null(null_mask: &[u8], col_num: i32) -> i32 {
    if col_num <= 0 || (col_num as usize - 1) / 8 >= null_mask.len() {
        return 1;
    }
    let byte_num: i32 = (col_num - 1) / 8;
    let bit_num: i32 = (col_num - 1) % 8;

    (((1 << bit_num) & (null_mask[byte_num as usize] as i32)) == 0) as i32
}

/* bool has to be handled specially because it uses the null bit to store its
** value*/
/// static size_t mdb_xfer_bound_bool(MdbHandle *mdb, MdbColumn *col, int value)
fn mdb_xfer_bound_bool(mdb: &MdbHandle, col: &mut MdbColumn, value: i32) -> usize {
    col.cur_value_len = value;
    if col.bound {
        let src: &[u8] = if value != 0 {
            mdb.boolean_false_value
        } else {
            mdb.boolean_true_value
        }
        .unwrap_or(b"");
        copy_cstr_into(&mut col.bound_value, Some(src));
        col.bound_len = nul_terminated_bytes(&col.bound_value).len() as i32;
    }

    1
}

/// static size_t mdb_xfer_bound_ole(MdbHandle *mdb, int start, MdbColumn *col, int len)
fn mdb_xfer_bound_ole(mdb: &MdbHandle, start: i32, col: &mut MdbColumn, len: i32) -> usize {
    if len != 0 {
        col.cur_value_start = start;
        col.cur_value_len = len;
    } else {
        col.cur_value_start = 0;
        col.cur_value_len = 0;
    }
    // #ifndef MDB_COPY_OLE
    let n = MDB_MEMO_OVERHEAD as usize;
    if col.bound {
        let n = n.min(col.bound_value.len());
        let count = n.min(len.max(0) as usize);
        col.bound_value[..n].fill(0);
        if let Some(src) = mdb
            .pg_buf
            .get(start as usize..)
            .and_then(|b| b.get(..count))
        {
            col.bound_value[..count].copy_from_slice(src);
        }
        col.bound_len = n as i32;
    }
    let ret: usize = n;
    ret
}

/// static size_t mdb_xfer_bound_data(MdbHandle *mdb, int start, MdbColumn *col, int len)
fn mdb_xfer_bound_data(mdb: &mut MdbHandle, start: i32, col: &mut MdbColumn, len: i32) -> usize {
    let ret: i32;
    if len != 0 {
        col.cur_value_start = start;
        col.cur_value_len = len;
    } else {
        col.cur_value_start = 0;
        col.cur_value_len = 0;
    }
    if col.bound {
        if len == 0 {
            if let Some(first) = col.bound_value.first_mut() {
                *first = 0;
            }
        } else {
            let col_type = col.col_type;
            let str_ = if col_type == MDB_NUMERIC {
                mdb_numeric_to_string(mdb, start, col.col_scale, col.col_prec)
            } else if col_type == MDB_DATETIME {
                mdb_date_to_string(mdb, &mdb.pg_buf, start, mdb_col_is_shortdate(col) != 0)
            } else {
                let page = mdb.pg_buf;
                mdb_col_to_string(mdb, &page, start, col_type, len)
            };
            copy_cstr_into(&mut col.bound_value, Some(&str_));
        }
        ret = nul_terminated_bytes(&col.bound_value).len() as i32;
        col.bound_len = ret;
        return ret as usize;
    }
    0
}

/// int mdb_read_row(MdbTableDef *table, unsigned int row)
pub fn mdb_read_row(mdb: &mut MdbHandle, table: &mut MdbTableDef, row: u32) -> i32 {
    let mut row_start: i32 = 0;
    let mut row_size: usize = 0;

    let num_cols;
    let noskip_del;
    {
        if table.num_cols == 0 || table.columns.is_empty() {
            return 0;
        }
        num_cols = table.num_cols;
        noskip_del = table.noskip_del;
    }

    if mdb_find_row(&mut *mdb, row as i32, &mut row_start, &mut row_size) == -1 {
        mdb.read_error = Some(format!("invalid row {row} on page {}", mdb.cur_pg));
        return 0;
    }
    if row_size == 0 {
        return 0;
    }

    let deleted = row_start & 0x8000 != 0;
    let lookup = row_start & 0x4000 != 0;
    row_start &= OFFSET_MASK;
    if noskip_del != 0 {
        if lookup {
            return 0;
        }
    } else if deleted {
        return 0;
    } else if lookup {
        if row_size < 4 {
            mdb.read_error = Some("short overflow pointer".into());
            return 0;
        }
        let target = mdb_get_int32(&mdb.pg_buf, row_start) as u32;
        if mdb_find_pg_row(mdb, target as i32, &mut row_start, &mut row_size) != 0 || row_size == 0
        {
            mdb.read_error = Some("invalid overflow row".into());
            return 0;
        }
        mdb_swap_pgbuf(mdb);
        mdb.cur_pg = target >> 8;
    }
    if num_cols as usize != table.columns.len() {
        mdb.read_error = Some("invalid column count".into());
        return 0;
    }

    // Owned, default-initialized array: `MdbField` now holds heap data
    // (`MdbValue`), so it must not be raw-malloc'd uninitialized (assigning a
    // value over garbage would drop garbage) nor raw-freed (the values must be
    // dropped). The Vec handles both; `fields` is just a view into it.
    let mut fields_owned: Vec<MdbField> = (0..num_cols as usize)
        .map(|_| MdbField::default())
        .collect();

    let num_fields: i32 = mdb_crack_row(
        &mut *mdb,
        &mut *table,
        row_start,
        row_size,
        &mut fields_owned,
    );
    if num_fields < 0 {
        mdb.read_error = Some("invalid row layout".into());
        return 0;
    }
    if mdb_test_sargs(&mut *mdb, &mut *table, &mut fields_owned) == 0 {
        return 0;
    }

    /* take advantage of mdb_crack_row() to clean up binding */
    /* use num_cols instead of num_fields -- bsb 03/04/02 */
    for i in 0..num_cols {
        let (colnum, is_null, start, siz) = {
            let f = &fields_owned[i as usize];
            (f.colnum, f.is_null, f.start, f.siz)
        };
        _mdb_attempt_bind(
            &mut *mdb,
            &mut table.columns[colnum as usize],
            is_null,
            start,
            siz,
        );
    }

    drop(fields_owned);
    1
}

/// static int _mdb_attempt_bind(MdbHandle *mdb, MdbColumn *col, unsigned char isnull, int offset, int len)
fn _mdb_attempt_bind(
    mdb: &mut MdbHandle,
    col: &mut MdbColumn,
    isnull: u8,
    offset: i32,
    len: i32,
) -> i32 {
    let col_type = col.col_type;
    col.cur_value_is_null =
        u8::from(col_type != MDB_BOOL && (isnull != 0 || !mdbi_fixed_value_ok(mdb, col_type, len)));
    if col_type == MDB_BOOL {
        mdb_xfer_bound_bool(mdb, col, isnull as i32);
    } else if col.cur_value_is_null != 0 {
        mdb_xfer_bound_data(mdb, 0, col, 0);
    } else if col_type == MDB_OLE {
        mdb_xfer_bound_ole(mdb, offset, col, len);
    } else {
        mdb_xfer_bound_data(mdb, offset, col, len);
    }
    1
}

/// Read next data page into mdb->pg_buf
/// int mdb_read_next_dpg(MdbTableDef *table)
pub fn mdb_read_next_dpg(mdb: &mut MdbHandle, table: &mut MdbTableDef) -> i32 {
    // `table_pg` is a plain value that never changes here; copy it once so we
    // don't need a raw alias into `table.entry`.
    let entry_table_pg = table.entry.table_pg as i64;
    let mut next_pg: i32;

    // #ifndef SLOW_READ
    loop {
        next_pg = mdb_map_find_next(
            &mut *mdb,
            &table.usage_map,
            table.map_sz as u32,
            table.cur_phys_pg,
        );
        if next_pg < 0 {
            if mdb.read_error.is_some() {
                return 0;
            }
            break; /* unknow map type: goto fallback */
        }
        if next_pg == 0 {
            return 0;
        }
        if next_pg as u32 == table.cur_phys_pg {
            return 0; /* Infinite loop */
        }

        if mdb_read_pg(&mut *mdb, next_pg as u64) == 0 {
            eprintln!("error: reading page {} failed.", next_pg);
            return 0;
        }

        table.cur_phys_pg = next_pg as u32;
        if mdb.pg_buf[0] as i32 == MDB_PAGE_DATA && mdb_get_int32(&mdb.pg_buf, 4) == entry_table_pg
        {
            return table.cur_phys_pg as i32;
        }

        /* On rare occasion, mdb_map_find_next will return a wrong page */
        /* Found in a big file, over 4,000,000 records */
        eprintln!(
            "warning: page {} from map doesn't match: Type={}, buf[4..7]={} Expected table_pg={}",
            next_pg,
            mdb.pg_buf[0] as i32,
            mdb_get_int32(&mdb.pg_buf, 4),
            entry_table_pg,
        );
    }
    eprintln!("Warning: defaulting to brute force read");
    // #endif
    /* can't do a fast read, go back to the old way */
    loop {
        let Some(cur) = table.cur_phys_pg.checked_add(1) else {
            return 0;
        };
        table.cur_phys_pg = cur;
        match crate::libmdb::file::page_exists(mdb, cur) {
            Ok(true) => {}
            Ok(false) => return 0,
            Err(e) => {
                mdb.read_error = Some(e.to_string());
                return 0;
            }
        }
        if mdb_read_pg(&mut *mdb, cur as u64) == 0 {
            return 0;
        }
        if mdb.pg_buf[0] as i32 == MDB_PAGE_DATA && mdb_get_int32(&mdb.pg_buf, 4) == entry_table_pg
        {
            break;
        }
    }
    table.cur_phys_pg as i32
}

/// int mdb_rewind_table(MdbTableDef *table)
pub fn mdb_rewind_table(table: &mut MdbTableDef) -> i32 {
    table.cur_pg_num = 0;
    table.cur_phys_pg = 0;
    table.cur_row = 0;

    0
}

/// int mdb_fetch_row(MdbTableDef *table)
pub fn mdb_fetch_row(mdb: &mut MdbHandle, table: &mut MdbTableDef) -> i32 {
    let fmt: &'static MdbFormatConstants = mdb.fmt;
    let mut rows: u32;
    let mut rc: i32;
    let mut pg: u32 = 0;

    /* initialize */
    if table.cur_pg_num == 0 {
        table.cur_pg_num = 1;
        table.cur_row = 0;
        if table.is_temp_table == 0
            && !matches!(
                table.strategy,
                MdbStrategy::MDB_INDEX_SCAN | MdbStrategy::MDB_ROWLIST_SCAN
            )
            && mdb_read_next_dpg(&mut *mdb, table) == 0
        {
            return 0;
        }
    }

    loop {
        if table.is_temp_table != 0 {
            mdb.cur_pg = 0;
            if table.cur_pg_num as usize > table.temp_table_pages.len() {
                return 0;
            }

            rows = mdb_get_int16(
                &table.temp_table_pages[(table.cur_pg_num - 1) as usize],
                fmt.row_count_offset as i32,
            ) as u32;
            if table.cur_row >= rows {
                table.cur_row = 0;
                table.cur_pg_num += 1;
                continue;
            }
            let n = fmt.pg_size as usize;
            let src = &table.temp_table_pages[(table.cur_pg_num - 1) as usize];
            if n > src.len().min(mdb.pg_buf.len()) {
                return 0;
            }
            mdb.pg_buf[..n].copy_from_slice(&src[..n]);
        } else if table.strategy == MdbStrategy::MDB_INDEX_SCAN {
            let Some(si) = table.scan_idx.filter(|&si| si < table.indices.len()) else {
                return 0;
            };
            if table.mdbidx.is_none() || table.chain.is_none() {
                return 0;
            }
            // Disjoint field borrows of `table` (mdbidx / indices / columns /
            // chain) — no raw handle alias needed. The row is written into the
            // low 16 bits of `cur_row` (the old `(u16*)&cur_row` type-pun),
            // preserving the upper 16 bits exactly.
            let mut row16: u16 = table.cur_row as u16;
            let MdbTableDef {
                mdbidx,
                indices,
                columns,
                chain,
                ..
            } = &mut *table;
            let found = mdb_index_find_next(
                mdbidx.as_deref_mut().unwrap(),
                &mut indices[si],
                columns,
                chain.as_deref_mut().unwrap(),
                &mut pg,
                &mut row16,
            );
            table.cur_row = (table.cur_row & 0xffff_0000) | (row16 as u32);
            if found == 0 {
                if let Some(err) = table.mdbidx.as_mut().and_then(|db| db.read_error.take()) {
                    mdb.read_error = Some(err);
                }
                mdb_index_scan_free(table);
                return 0;
            }
            if mdb_read_pg(mdb, pg as u64) == 0 {
                return 0;
            }
            table.cur_phys_pg = pg;
        } else if table.strategy == MdbStrategy::MDB_ROWLIST_SCAN {
            let Some(&loc) = table.row_list.get((table.cur_pg_num - 1) as usize) else {
                return 0;
            };
            table.cur_pg_num += 1;
            table.cur_phys_pg = loc >> 8;
            table.cur_row = loc & 255;
            if mdb_read_pg(mdb, table.cur_phys_pg as u64) == 0 {
                return 0;
            }
        } else {
            // The previous lookup may have loaded a relocated row.
            if table.cur_phys_pg != 0 && mdb_read_pg(mdb, table.cur_phys_pg as u64) == 0 {
                return 0;
            }
            rows = mdb_get_int16(&mdb.pg_buf, fmt.row_count_offset as i32) as u32;

            /* if at end of page, find a new data page */
            if table.cur_row >= rows {
                table.cur_row = 0;

                if mdb_read_next_dpg(&mut *mdb, table) == 0 {
                    return 0;
                }
                continue;
            }
        }

        let cur_row = table.cur_row;
        rc = mdb_read_row(&mut *mdb, table, cur_row);
        if mdb.read_error.is_some() {
            return 0;
        }
        table.cur_row = table.cur_row.saturating_add(1);
        if rc != 0 {
            break;
        }
    }

    1
}

pub fn mdb_fetched_pg_row(table: &MdbTableDef) -> u32 {
    table.cur_phys_pg << 8 | (table.cur_row.wrapping_sub(1) & 255)
}

pub fn mdb_rowlist_scan_init(table: &mut MdbTableDef, rows: Vec<u32>) {
    mdb_index_scan_free(table);
    table.row_list = rows;
    table.strategy = MdbStrategy::MDB_ROWLIST_SCAN;
    mdb_rewind_table(table);
}

/// void mdb_data_dump(MdbTableDef *table)
pub fn mdb_data_dump(mdb: &mut MdbHandle, table: &mut MdbTableDef) {
    let num_cols = table.num_cols;
    let mut bound = vec![false; num_cols as usize];

    for i in 0..num_cols {
        let ret = mdb_bind_column(table, (i + 1) as i32, MDB_BIND_SIZE);
        if ret == -1 {
            eprintln!("error binding column {}", (i + 1) as i32);
        } else {
            bound[i as usize] = true;
        }
    }
    mdb_rewind_table(table);
    while mdb_fetch_row(&mut *mdb, table) != 0 {
        for i in 0..num_cols {
            if bound[i as usize] {
                let col = &table.columns[i as usize];
                let s = String::from_utf8_lossy(nul_terminated_bytes(mdb_col_bound_value(col)));
                println!("column {} is {}", (i + 1) as i32, s);
            }
        }
    }
}

/// int mdb_is_fixed_col(MdbColumn *col)
pub fn mdb_is_fixed_col(col: &MdbColumn) -> i32 {
    col.is_fixed as i32
}

/*
 * ole_ptr should point to the original blob value of the field.
 * If omited, there will be no multi-page check to that the caller is
 * responsible for not calling this function. Then, it doesn't have to
 * preserve the original value.
 */
/// size_t mdb_ole_read_next(MdbHandle *mdb, MdbColumn *col, void *ole_ptr)
///
/// `ole` is the 12-byte OLE descriptor (was a `void *ole_ptr`); an empty slice
/// stands in for the original NULL pointer.
pub fn mdb_ole_read_next(mdb: &mut MdbHandle, col: &mut MdbColumn, ole: &[u8]) -> usize {
    let ole_len: u32;
    let mut row_start: i32 = 0;
    let mut len: usize = 0;

    if !ole.is_empty() {
        if ole.len() < MDB_MEMO_OVERHEAD as usize {
            return 0;
        }
        ole_len = mdb_get_int32(&ole[..MDB_MEMO_OVERHEAD as usize], 0) as u32;
        mdb_debug!(
            MDB_DEBUG_OLE,
            "ole len = {} ole flags = {:02x}",
            ole_len & 0x00ffffff,
            ole_len >> 24
        );

        if (ole_len & 0x80000000) != 0 || (ole_len & 0x40000000) != 0 {
            /* inline or single-page fields don't have a next */
            return 0;
        }
    }
    let cur_blob_pg_row = col.cur_blob_pg_row;
    mdb_debug!(MDB_DEBUG_OLE, "pg_row {}", cur_blob_pg_row);
    if cur_blob_pg_row == 0 {
        return 0; /* we are done */
    }
    if mdb_find_pg_row(&mut *mdb, cur_blob_pg_row as i32, &mut row_start, &mut len) != 0 {
        return 0;
    }
    if len < 4 {
        return 0;
    }
    mdb_debug!(MDB_DEBUG_OLE, "start {} len {}", row_start, len);

    let c = &mut *col;
    if c.bound {
        if len - 4 > c.bound_value.len() || len - 4 > c.chunk_size.max(0) as usize {
            mdb.read_error = Some("OLE chunk exceeds binding".into());
            return 0;
        }
        c.bound_value[..len - 4].copy_from_slice(
            &mdb.alt_pg_buf[row_start as usize + 4..row_start as usize + 4 + (len - 4)],
        );
    }
    c.cur_blob_pg_row = mdb_get_int32(&mdb.alt_pg_buf, row_start) as u32;

    len - 4
}

/// size_t mdb_ole_read(MdbHandle *mdb, MdbColumn *col, void *ole_ptr, size_t chunk_size)
///
/// `ole` is the 12-byte OLE descriptor (was a `void *ole_ptr`).
pub fn mdb_ole_read(
    mdb: &mut MdbHandle,
    col: &mut MdbColumn,
    ole: &[u8],
    chunk_size: usize,
) -> usize {
    if ole.len() < MDB_MEMO_OVERHEAD as usize || col.cur_value_len < MDB_MEMO_OVERHEAD {
        return 0;
    }
    let chunk_size = if col.bound {
        chunk_size.min(col.bound_value.len())
    } else {
        chunk_size
    };
    col.cur_blob_pg_row = 0;

    let mut row_start: i32 = 0;
    let mut len: usize = 0;

    let ole_len: u32 = mdb_get_int32(&ole[..MDB_MEMO_OVERHEAD as usize], 0) as u32;
    mdb_debug!(
        MDB_DEBUG_OLE,
        "ole len = {} ole flags = {:02x}",
        ole_len & 0x00ffffff,
        ole_len >> 24
    );

    col.chunk_size = chunk_size as i32;

    if (ole_len & 0x80000000) != 0 {
        /* inline ole field, if we can satisfy it, then do it */
        let c = &mut *col;
        len = (c.cur_value_len - MDB_MEMO_OVERHEAD) as usize;
        if chunk_size < len {
            mdb.read_error = Some("inline OLE value exceeds binding".into());
            return 0;
        }
        if c.bound {
            if c.cur_value_start < 0
                || c.cur_value_start as usize + c.cur_value_len as usize > mdb.pg_buf.len()
            {
                return 0;
            }
            let off = (c.cur_value_start + MDB_MEMO_OVERHEAD) as usize;
            c.bound_value[..len].copy_from_slice(&mdb.pg_buf[off..off + len]);
        }
        len
    } else if (ole_len & 0x40000000) != 0 {
        let cur_blob_pg_row = mdb_get_int32(&ole[..MDB_MEMO_OVERHEAD as usize], 4) as u32;
        col.cur_blob_pg_row = cur_blob_pg_row;
        mdb_debug!(
            MDB_DEBUG_OLE,
            "ole row = {} ole pg = {}",
            cur_blob_pg_row & 0xff,
            cur_blob_pg_row >> 8
        );

        if mdb_find_pg_row(&mut *mdb, cur_blob_pg_row as i32, &mut row_start, &mut len) != 0 {
            return 0;
        }
        mdb_debug!(MDB_DEBUG_OLE, "start {} len {}", row_start, len);

        let c = &mut *col;
        if c.bound {
            if len > chunk_size {
                mdb.read_error = Some("OLE value exceeds binding".into());
                return 0;
            }
            c.bound_value[..len]
                .copy_from_slice(&mdb.alt_pg_buf[row_start as usize..row_start as usize + len]);
            if mdb_get_option(MDB_DEBUG_OLE as u64) != 0 {
                mdb_buffer_dump(&c.bound_value, 0, 16.min(c.bound_value.len()));
            }
        }
        len
    } else {
        let mut cur_blob_pg_row = mdb_get_int32(&ole[..MDB_MEMO_OVERHEAD as usize], 4) as u32;
        col.cur_blob_pg_row = cur_blob_pg_row;
        mdb_debug!(
            MDB_DEBUG_OLE,
            "ole row = {} ole pg = {}",
            cur_blob_pg_row & 0xff,
            cur_blob_pg_row >> 8
        );

        if mdb_find_pg_row(&mut *mdb, cur_blob_pg_row as i32, &mut row_start, &mut len) != 0
            || len < 4
        {
            return 0;
        }
        mdb_debug!(MDB_DEBUG_OLE, "start {} len {}", row_start, len);

        let c = &mut *col;
        if c.bound {
            if len - 4 > c.bound_value.len() || len - 4 > c.chunk_size.max(0) as usize {
                mdb.read_error = Some("OLE chunk exceeds binding".into());
                return 0;
            }
            c.bound_value[..len - 4].copy_from_slice(
                &mdb.alt_pg_buf[row_start as usize + 4..row_start as usize + 4 + (len - 4)],
            );
        }
        cur_blob_pg_row = mdb_get_int32(&mdb.alt_pg_buf, row_start) as u32;
        c.cur_blob_pg_row = cur_blob_pg_row;
        mdb_debug!(MDB_DEBUG_OLE, "next pg_row {}", cur_blob_pg_row);

        len - 4
    }
}

/*
 * mdb_ole_read_full calls mdb_ole_read then loop over mdb_ole_read_next as much as necessary.
 * returns the result in a big buffer.
 * The call must free it.
 * Note that this function is not idempotent: It may be called only once per column after each bind.
 */
/// void *mdb_ole_read_full(MdbHandle *mdb, MdbColumn *col, size_t *size)
pub fn mdb_ole_read_full(mdb: &mut MdbHandle, col: &mut MdbColumn) -> Vec<u8> {
    if !col.bound || col.cur_value_is_null != 0 || col.col_type != MDB_OLE || col.cur_value_len == 0
    {
        return Vec::new();
    }
    if col.cur_value_len < MDB_MEMO_OVERHEAD {
        mdb.read_error = Some("short OLE descriptor".into());
        return Vec::new();
    }
    let Some(&header) = col
        .bound_value
        .first_chunk::<{ MDB_MEMO_OVERHEAD as usize }>()
    else {
        mdb.read_error = Some("short OLE binding".into());
        return Vec::new();
    };
    let size = mdb_get_int32(&header, 0) as usize & 0x3fff_ffff;
    if size == 0 {
        return Vec::new();
    }
    let len = mdb_ole_read(mdb, col, &header, mdb.bind_size);
    let mut result = col.bound_value[..len].to_vec();
    let mut visited = std::collections::HashSet::new();
    while result.len() < size && col.cur_blob_pg_row != 0 {
        if !visited.insert(col.cur_blob_pg_row) {
            mdb.read_error = Some("circular OLE chain".into());
            break;
        }
        let len = mdb_ole_read_next(mdb, col, &header);
        if len == 0 {
            break;
        }
        result.extend_from_slice(&col.bound_value[..len]);
    }
    if result.len() < size {
        mdb.read_error
            .get_or_insert_with(|| "incomplete OLE value".into());
        return Vec::new();
    }
    result.truncate(size);
    result
}

/// Decode the descriptor from the caller's field. Only external memo
/// pages are read from the database handle.
fn mdb_memo_to_string(mdb: &mut MdbHandle, field: &[u8]) -> Vec<u8> {
    let mut row_start: i32 = 0;
    let mut pg_row: i32;
    let mut len: usize = 0;
    let bind_size = mdb.bind_size;
    if bind_size == 0 || field.is_empty() {
        return Vec::new();
    }
    let Some(mut text_buf) = zeroed_buffer(bind_size) else {
        return Vec::new();
    };

    let Some(inline) = field.get(MDB_MEMO_OVERHEAD as usize..) else {
        mdb.read_error = Some("short memo descriptor".into());
        return Vec::new();
    };
    let memo_len = mdb_get_int32(field, 0) as u32;
    let size = (memo_len & 0x3fff_ffff) as usize;
    if size == 0 {
        return Vec::new();
    }
    if (memo_len & 0x80000000) != 0 {
        let Some(src) = inline.get(..size) else {
            mdb.read_error = Some("short inline memo".into());
            return Vec::new();
        };
        mdb_unicode2ascii(mdb, src, &mut text_buf);
        nul_terminated_bytes(&text_buf).to_vec()
    } else if (memo_len & 0x40000000) != 0 {
        /* single-page memo field */
        pg_row = mdb_get_int32(field, 4) as i32;
        if mdb_find_pg_row(&mut *mdb, pg_row, &mut row_start, &mut len) != 0 {
            text_buf[0] = 0;
            return nul_terminated_bytes(&text_buf).to_vec();
        }
        if len < size {
            mdb.read_error = Some("short memo value".into());
            return Vec::new();
        }
        let src = mdb.alt_pg_buf[row_start as usize..row_start as usize + size].to_vec();
        mdb_unicode2ascii(mdb, &src, &mut text_buf);
        nul_terminated_bytes(&text_buf).to_vec()
    } else {
        /* multi-page memo field */
        let mut tmpoff: u32 = 0;
        let mut tmp_buf = Vec::new();
        let mut visited = std::collections::HashSet::new();
        pg_row = mdb_get_int32(field, 4) as i32;
        loop {
            if mdb_find_pg_row(&mut *mdb, pg_row, &mut row_start, &mut len) != 0 {
                text_buf[0] = 0;
                return nul_terminated_bytes(&text_buf).to_vec();
            }
            if len <= 4 || tmpoff as usize + len - 4 > memo_len as usize || !visited.insert(pg_row)
            {
                mdb.read_error = Some("invalid memo chain".into());
                break;
            }
            tmp_buf.extend_from_slice(
                &mdb.alt_pg_buf[row_start as usize + 4..row_start as usize + len],
            );
            tmpoff += (len - 4) as u32;

            pg_row = mdb_get_int32(&mdb.alt_pg_buf, row_start) as i32;
            if pg_row == 0 {
                break;
            }
        }
        if (tmpoff as usize) < memo_len as usize {
            mdb.read_error
                .get_or_insert_with(|| "incomplete memo value".into());
            return Vec::new();
        }
        mdb_unicode2ascii(mdb, &tmp_buf[..tmpoff as usize], &mut text_buf);
        nul_terminated_bytes(&text_buf).to_vec()
    }
}

/* Date/Time is stored as a double, where the whole
part is the days from 12/30/1899 and the fractional
part is the fractional part of one day. */

/// void mdb_tm_to_date(struct tm *t, double *td)
pub fn mdb_tm_to_date(t: &Tm, td: &mut f64) {
    let yr = i64::from(t.tm_year) + 1900;
    if !(1..=9999).contains(&yr) || !(0..12).contains(&t.tm_mon) {
        *td = f64::NAN;
        return;
    }
    let leap = yr % 4 == 0 && (yr % 100 != 0 || yr % 400 == 0);
    let cal = if leap { leap_cal } else { noleap_cal };
    let y = yr - 1;
    let time = y * 365 + y / 4 - y / 100
        + y / 400
        + i64::from(cal[t.tm_mon as usize])
        + i64::from(t.tm_mday)
        - 693594;

    *td = ((t.tm_hour as i64 * 3600) + (t.tm_min as i64 * 60) + (t.tm_sec as i64)) as f64 / 86400.0;
    if time >= 0 {
        *td += time as f64;
    } else {
        *td = time as f64 - *td;
    }
}

/// void mdb_date_to_tm(double td, struct tm *t)
pub fn mdb_date_to_tm(td: f64, t: &mut Tm) {
    let mut day: i64;
    let mut time: i64;
    let mut yr: i64;
    let mut q: i64;

    if !(-693593.0..2958466.0).contains(&td) {
        return;
    }

    yr = 1;
    day = td as i64;
    time = (td.fract().abs() * 86400.0 + 0.5) as i64;
    if time >= 86400 {
        time -= 86400;
        // DATE keeps signed days and an unsigned time of day. Midnight
        // advances the calendar even before the 1899 epoch.
        day += 1;
    }
    t.tm_hour = (time / 3600) as i32;
    t.tm_min = ((time / 60) % 60) as i32;
    t.tm_sec = (time % 60) as i32;

    day += 693593; /* Days from 1/1/1 to 12/31/1899 */
    t.tm_wday = ((day + 1) % 7) as i32;

    q = day / 146097; /* 146097 days in 400 years */
    yr += 400 * q;
    day -= q * 146097;

    q = day / 36524; /* 36524 days in 100 years */
    if q > 3 {
        q = 3;
    }
    yr += 100 * q;
    day -= q * 36524;

    q = day / 1461; /* 1461 days in 4 years */
    yr += 4 * q;
    day -= q * 1461;

    q = day / 365; /* 365 days in 1 year */
    if q > 3 {
        q = 3;
    }
    yr += q;
    day -= q * 365;

    let cal: &[i32; 13] = if yr % 4 == 0 && (yr % 100 != 0 || yr % 400 == 0) {
        &leap_cal
    } else {
        &noleap_cal
    };
    t.tm_mon = 0;
    while t.tm_mon < 12 {
        if (day as i32) < cal[(t.tm_mon + 1) as usize] {
            break;
        }
        t.tm_mon += 1;
    }
    t.tm_year = (yr - 1900) as i32;
    t.tm_mday = (day - cal[t.tm_mon as usize] as i64 + 1) as i32;
    t.tm_yday = day as i32;
    t.tm_isdst = -1;
}

/// static char *mdb_date_to_string(MdbHandle *mdb, const char *fmt, void *buf, int start)
///
fn mdb_date_to_string(mdb: &MdbHandle, buf: &[u8], start: i32, short: bool) -> Vec<u8> {
    let mut t: Tm = Tm::default();
    let mdb_ref = mdb;
    let bind_size = mdb_ref.bind_size;
    if bind_size == 0 || start < 0 || start as usize + 8 > buf.len() {
        return Vec::new();
    }
    let Some(mut text_buf) = zeroed_buffer(bind_size) else {
        return Vec::new();
    };
    let td: f64 = mdb_get_double(buf, start);

    mdb_date_to_tm(td, &mut t);

    let fmt = if short {
        mdb_ref.shortdate_fmt()
    } else {
        mdb_ref.date_fmt()
    }
    .to_bytes();
    rust_strftime(&mut text_buf, fmt, &t);

    nul_terminated_bytes(&text_buf).to_vec()
}

/// Pure-Rust replacement for the small `strftime` subset the crate uses.
///
/// Supports the specifiers actually consumed by mdbtools' date formats:
///   %Y - 4-digit year (incl. century)
///   %y - 2-digit year (00-99)
///   %m - zero-padded month (01-12)
///   %d - zero-padded day-of-month (01-31)
///   %H - zero-padded hour (00-23)
///   %M - zero-padded minute (00-59)
///   %S - zero-padded second (00-59)
///   %j - day-of-year (001-366)
///   %x - locale date; we render as `%m/%d/%y` (C locale default)
///   %X - locale time; we render as `%H:%M:%S` (C locale default)
///   %% - literal percent
/// Any other byte is copied verbatim. Any other `%`-directive is left as-is
/// (i.e. `%Z` -> the two literal bytes `%Z`).
///
/// Writes the formatted result into `text` as a NUL-terminated C string,
/// using at most `max - 1` bytes plus the NUL. Returns the number of bytes
/// written (not counting the NUL), matching `strftime`'s contract.
fn rust_strftime(dest: &mut [u8], fmt: &[u8], t: &Tm) -> usize {
    let max = dest.len();
    if max == 0 {
        return 0;
    }
    // Build into a Vec<u8> first, then copy out so we don't have to think
    // about partial writes / NUL placement mid-formatting.
    let mut out: Vec<u8> = Vec::with_capacity(64);

    // Render the C-locale defaults for %x / %X by recursing through this
    // same routine; safer than embedding the format strings inline.
    let render = |buf: &mut Vec<u8>, spec: u8, t: &Tm| {
        match spec {
            b'Y' => {
                let y = t.tm_year + 1900;
                let s = format!("{:04}", y);
                buf.extend_from_slice(s.as_bytes());
            }
            b'y' => {
                let y = ((t.tm_year + 1900).rem_euclid(100)) as u32;
                let s = format!("{:02}", y);
                buf.extend_from_slice(s.as_bytes());
            }
            b'm' => buf.extend_from_slice(format!("{:02}", t.tm_mon + 1).as_bytes()),
            b'd' => buf.extend_from_slice(format!("{:02}", t.tm_mday).as_bytes()),
            b'H' => buf.extend_from_slice(format!("{:02}", t.tm_hour).as_bytes()),
            b'M' => buf.extend_from_slice(format!("{:02}", t.tm_min).as_bytes()),
            b'S' => buf.extend_from_slice(format!("{:02}", t.tm_sec).as_bytes()),
            b'j' => buf.extend_from_slice(format!("{:03}", t.tm_yday + 1).as_bytes()),
            b'%' => buf.push(b'%'),
            // %x -> "%m/%d/%y" in the C locale.
            b'x' => {
                buf.extend_from_slice(format!("{:02}", t.tm_mon + 1).as_bytes());
                buf.push(b'/');
                buf.extend_from_slice(format!("{:02}", t.tm_mday).as_bytes());
                buf.push(b'/');
                let y = ((t.tm_year + 1900).rem_euclid(100)) as u32;
                buf.extend_from_slice(format!("{:02}", y).as_bytes());
            }
            // %X -> "%H:%M:%S" in the C locale.
            b'X' => {
                buf.extend_from_slice(format!("{:02}", t.tm_hour).as_bytes());
                buf.push(b':');
                buf.extend_from_slice(format!("{:02}", t.tm_min).as_bytes());
                buf.push(b':');
                buf.extend_from_slice(format!("{:02}", t.tm_sec).as_bytes());
            }
            other => {
                // Unknown directive: pass through verbatim, like a no-op.
                buf.push(b'%');
                buf.push(other);
            }
        }
    };

    let mut i = 0usize;
    while i < fmt.len() {
        let c = fmt[i];
        if c == b'%' {
            match fmt.get(i + 1) {
                None => {
                    out.push(b'%');
                    break;
                }
                Some(&s) => {
                    render(&mut out, s, t);
                    i += 2;
                }
            }
        } else {
            out.push(c);
            i += 1;
        }
    }

    // Copy as many bytes as fit (leaving room for NUL).
    let n = std::cmp::min(out.len(), max - 1);
    dest[..n].copy_from_slice(&out[..n]);
    dest[n] = 0;
    n
}

/// char *mdb_uuid_to_string(const void *buf, int pos)
pub fn mdb_uuid_to_string(buf: &[u8], pos: i32) -> Vec<u8> {
    mdb_uuid_to_string_fmt(buf, pos, MdbUuidFormat::MDB_BRACES_4_2_2_8)
}

/// char *mdb_uuid_to_string_fmt(const void *buf, int pos, MdbUuidFormat format)
pub fn mdb_uuid_to_string_fmt(buf: &[u8], pos: i32, format: MdbUuidFormat) -> Vec<u8> {
    if pos < 0 || (pos as usize).saturating_add(16) > buf.len() {
        return Vec::new();
    }
    let p = pos as usize;
    // The byte order matches the original C source: the first three groups
    // are byte-swapped (little-endian), the rest taken in order (big-endian).
    let b0 = buf[p + 3];
    let b1 = buf[p + 2];
    let b2 = buf[p + 1];
    let b3 = buf[p];
    let b4 = buf[p + 5];
    let b5 = buf[p + 4];
    let b6 = buf[p + 7];
    let b7 = buf[p + 6];
    let b8 = buf[p + 8];
    let b9 = buf[p + 9];
    let b10 = buf[p + 10];
    let b11 = buf[p + 11];
    let b12 = buf[p + 12];
    let b13 = buf[p + 13];
    let b14 = buf[p + 14];
    let b15 = buf[p + 15];

    let s = match format {
        MdbUuidFormat::MDB_BRACES_4_2_2_8 => format!(
            "{{{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
            b0, b1, b2, b3, b4, b5, b6, b7, b8, b9, b10, b11, b12, b13, b14, b15
        ),
        _ => format!(
            "{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
            b0, b1, b2, b3, b4, b5, b6, b7, b8, b9, b10, b11, b12, b13, b14, b15
        ),
    };
    s.into_bytes()
}

pub fn mdb_fixed_value_size(col_type: i32) -> i32 {
    match col_type {
        MDB_BYTE => 1,
        MDB_INT => 2,
        MDB_LONGINT | MDB_COMPLEX | MDB_FLOAT => 4,
        MDB_MONEY | MDB_DOUBLE | MDB_DATETIME => 8,
        MDB_REPID => 16,
        MDB_NUMERIC => 17,
        _ => 0,
    }
}

pub fn mdbi_fixed_value_ok(mdb: &mut MdbHandle, col_type: i32, len: i32) -> bool {
    let width = mdb_fixed_value_size(col_type);
    if width == 0 || len >= width {
        return true;
    }
    let byte = &mut mdb.warned_short_types[col_type as usize / 8];
    let bit = 1 << (col_type % 8);
    if *byte & bit == 0 {
        *byte |= bit;
        eprintln!("Warning: short value for type {col_type}, treating as NULL");
    }
    false
}

// Match the significant digits and exponent thresholds of C %g.
fn general_number(value: f64, digits: usize) -> Vec<u8> {
    if !value.is_finite() {
        return value.to_string().to_ascii_lowercase().into_bytes();
    }
    let sci = format!("{:.*e}", digits - 1, value);
    let Some((mantissa, exponent)) = sci.split_once('e') else {
        return sci.into_bytes();
    };
    let exp = exponent.parse::<i32>().unwrap_or_default();
    if exp < -4 || exp >= digits as i32 {
        let mantissa = mantissa.trim_end_matches('0').trim_end_matches('.');
        return format!("{mantissa}e{exp:+03}").into_bytes();
    }
    let places = (digits as i32 - 1 - exp) as usize;
    let fixed = format!("{value:.places$}");
    if places == 0 {
        fixed.into_bytes()
    } else {
        fixed
            .trim_end_matches('0')
            .trim_end_matches('.')
            .as_bytes()
            .to_vec()
    }
}

/// char *mdb_col_to_string(MdbHandle *mdb, void *buf, int start, int datatype, int size)
pub fn mdb_col_to_string(
    mdb: &mut MdbHandle,
    buf: &[u8],
    start: i32,
    datatype: i32,
    size: i32,
) -> Vec<u8> {
    if size < 0
        || start < 0
        || start as usize + size as usize > buf.len()
        || !mdbi_fixed_value_ok(mdb, datatype, size)
    {
        return Vec::new();
    }
    match datatype {
        // C's "%hhu" formatting: decimal print the byte value.
        x if x == MDB_BYTE => format!("{}", mdb_get_byte(buf, start)).into_bytes(),
        // C's "%hd" of a signed short — sign-extend the 16-bit read.
        x if x == MDB_INT => {
            format!("{}", mdb_get_int16(buf, start) as std::os::raw::c_short).into_bytes()
        }
        // C's "%d" of a signed int.
        x if x == MDB_LONGINT || x == MDB_COMPLEX => {
            format!("{}", mdb_get_int32(buf, start) as i32).into_bytes()
        }
        MDB_FLOAT => general_number(f64::from(mdb_get_single(buf, start)), 8),
        MDB_DOUBLE => general_number(mdb_get_double(buf, start), 16),
        x if x == MDB_BINARY => {
            if size < 0 {
                Vec::new()
            } else {
                buf[start as usize..start as usize + size as usize].to_vec()
            }
        }
        x if x == MDB_TEXT => {
            if size < 0 {
                Vec::new()
            } else {
                let bind_size = mdb
                    .bind_size
                    .min((size as usize).saturating_mul(4).saturating_add(1));
                let Some(mut tb) = zeroed_buffer(bind_size) else {
                    return Vec::new();
                };
                let src = &buf[start as usize..start as usize + size as usize];
                mdb_unicode2ascii(mdb, src, &mut tb);
                nul_terminated_bytes(&tb).to_vec()
            }
        }
        x if x == MDB_DATETIME => mdb_date_to_string(mdb, buf, start, false),
        x if x == MDB_MEMO => {
            mdb_memo_to_string(mdb, &buf[start as usize..start as usize + size as usize])
        }
        x if x == MDB_MONEY => crate::libmdb::money::money_from_bytes(buf, start),
        x if x == MDB_REPID => mdb_uuid_to_string_fmt(buf, start, mdb.repid_fmt),
        _ => {
            if let Ok(index) = u8::try_from(datatype) {
                let byte = &mut mdb.warned_types[index as usize / 8];
                let bit = 1 << (index % 8);
                if *byte & bit != 0 {
                    return Vec::new();
                }
                *byte |= bit;
            }
            /* shouldn't happen.  bools are handled specially
             ** by mdb_xfer_bound_bool() */
            eprintln!(
                "Warning: mdb_col_to_string called on unsupported data type {}.",
                datatype
            );
            Vec::new()
        }
    }
}

/// Like `mdb_col_to_string`, but returns the formatted text as an owned Rust
/// `String`. No `g_free` needed.
pub fn mdb_col_string(
    mdb: &mut MdbHandle,
    buf: &[u8],
    start: i32,
    datatype: i32,
    size: i32,
) -> String {
    String::from_utf8_lossy(&mdb_col_to_string(mdb, buf, start, datatype, size)).into_owned()
}

/// Like `mdb_uuid_to_string`, but returns the formatted text as an owned Rust
/// `String`. No `g_free` needed.
pub fn mdb_uuid_string(buf: &[u8], pos: i32) -> String {
    String::from_utf8_lossy(&mdb_uuid_to_string(buf, pos)).into_owned()
}

/// Like `mdb_uuid_to_string_fmt`, but returns the formatted text as an owned
/// Rust `String`. No `g_free` needed.
pub fn mdb_uuid_string_fmt(buf: &[u8], pos: i32, format: MdbUuidFormat) -> String {
    String::from_utf8_lossy(&mdb_uuid_to_string_fmt(buf, pos, format)).into_owned()
}

/// int mdb_col_disp_size(MdbColumn *col)
pub fn mdb_col_disp_size(col: &MdbColumn) -> i32 {
    match col.col_type {
        x if x == MDB_BOOL => 1,
        x if x == MDB_BYTE => 4,
        x if x == MDB_INT => 6,
        x if x == MDB_LONGINT || x == MDB_COMPLEX => 11,
        x if x == MDB_FLOAT || x == MDB_DOUBLE => 10,
        x if x == MDB_TEXT => col.col_size,
        x if x == MDB_DATETIME => 20,
        x if x == MDB_MEMO => 64000,
        x if x == MDB_MONEY => 21,
        _ => 0,
    }
}

/// int mdb_col_fixed_size(MdbColumn *col)
pub fn mdb_col_fixed_size(col: &MdbColumn) -> i32 {
    match col.col_type {
        x if x == MDB_BOOL => 1,
        x if x == MDB_BYTE => -1,
        x if x == MDB_INT => 2,
        x if x == MDB_LONGINT || x == MDB_COMPLEX => 4,
        x if x == MDB_FLOAT => 4,
        x if x == MDB_DOUBLE => 8,
        x if x == MDB_TEXT => -1,
        x if x == MDB_DATETIME => 4,
        x if x == MDB_BINARY => -1,
        x if x == MDB_MEMO => -1,
        x if x == MDB_MONEY => 8,
        _ => 0,
    }
}
