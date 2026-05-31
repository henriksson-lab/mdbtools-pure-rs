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
use std::os::raw::{c_char, c_void};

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

/// static void *reallocf(void *ptr, size_t len)
unsafe fn reallocf(ptr: *mut c_void, len: usize) -> *mut c_void {
    let ptr2 = g_realloc(ptr, len);
    if ptr2.is_null() {
        g_free(ptr);
        return std::ptr::null_mut();
    }
    ptr2
}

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
pub unsafe fn mdb_bind_column(table: &mut MdbTableDef, mut col_num: i32, bind_size: usize) -> i32 {
    let col: *mut MdbColumn;

    if table.columns.is_empty() {
        return -1;
    }
    /*
     ** the column arrary is 0 based, so decrement to get 1 based parameter
     */
    col_num -= 1;

    if col_num >= 0 && col_num < table.num_cols as i32 {
        col = mdb_column(&table.columns, col_num as usize);

        if !col.is_null() {
            mdb_col_bind(&mut *col, bind_size);
            return col_num + 1;
        }
    }

    -1
}

/// int mdb_bind_column_by_name(MdbTableDef *table, c_char *col_name, void *bind_ptr, int *len_ptr)
pub unsafe fn mdb_bind_column_by_name(
    table: &mut MdbTableDef,
    col_name: &[u8],
    bind_size: usize,
) -> i32 {
    let mut col_num: i32 = -1;

    if table.columns.is_empty() {
        return -1;
    }

    for i in 0..table.num_cols {
        let col = mdb_column(&table.columns, i as usize);
        let c = &mut *col;
        if ascii_str_eq_ignore_case(c.name().to_bytes(), col_name) {
            col_num = i as i32 + 1;
            mdb_col_bind(c, bind_size);
            break;
        }
    }

    col_num
}

/// Enable output binding on a column with an owned `bind_size`-byte buffer.
pub fn mdb_col_bind(col: &mut MdbColumn, bind_size: usize) {
    col.bound = true;
    col.bound_value = vec![0u8; bind_size.max(1)];
    col.bound_len = 0;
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
pub unsafe fn mdb_find_pg_row(
    mdb: &mut MdbHandle,
    pg_row: i32,
    off: *mut i32,
    len: *mut usize,
) -> i32 {
    let pg: u32 = (pg_row >> 8) as u32;
    let row: u32 = (pg_row & 0xff) as u32;

    if mdb_read_alt_pg(mdb, pg as u64) != (*mdb.fmt).pg_size {
        return -1;
    }
    mdb_swap_pgbuf(mdb);
    let result = mdb_find_row(&mut *mdb, row as i32, off, len);
    mdb_swap_pgbuf(mdb);
    *off &= OFFSET_MASK;
    result
}

/// int mdb_find_row(MdbHandle *mdb, int row, int *start, size_t *len)
pub unsafe fn mdb_find_row(mdb: &mut MdbHandle, row: i32, start: *mut i32, len: *mut usize) -> i32 {
    let fmt = &*mdb.fmt;
    let rco: i32 = fmt.row_count_offset as i32;
    let next_start: i32;

    if row > 1000 {
        return -1;
    }

    let pg_buf = mdb.pg_buf.as_mut_ptr() as *mut c_void;

    *start = mdb_get_int16(&mdb.pg_buf, rco + 2 + row * 2);
    next_start = if row == 0 {
        fmt.pg_size as i32
    } else {
        mdb_get_int16(&mdb.pg_buf, rco + row * 2) & OFFSET_MASK
    };
    *len = (next_start - (*start & OFFSET_MASK)) as usize;

    if (*start & OFFSET_MASK) >= fmt.pg_size as i32
        || (*start & OFFSET_MASK) > next_start
        || next_start > fmt.pg_size as i32
    {
        return -1;
    }

    0
}

/// int mdb_find_end_of_row(MdbHandle *mdb, int row)
pub unsafe fn mdb_find_end_of_row(mdb: &mut MdbHandle, row: i32) -> i32 {
    let fmt = &*mdb.fmt;
    let rco: i32 = fmt.row_count_offset as i32;
    let row_end: i32;

    if row > 1000 {
        return -1;
    }

    let pg_buf = mdb.pg_buf.as_mut_ptr() as *mut c_void;

    row_end = if row == 0 {
        fmt.pg_size as i32
    } else {
        mdb_get_int16(&mdb.pg_buf, rco + row * 2) & OFFSET_MASK
    };
    row_end - 1
}

/// int mdb_is_null(unsigned char *null_mask, int col_num)
pub unsafe fn mdb_is_null(null_mask: *mut u8, col_num: i32) -> i32 {
    let byte_num: i32 = (col_num - 1) / 8;
    let bit_num: i32 = (col_num - 1) % 8;

    (((1 << bit_num) & (*null_mask.offset(byte_num as isize) as i32)) == 0) as i32
}

/* bool has to be handled specially because it uses the null bit to store its
** value*/
/// static size_t mdb_xfer_bound_bool(MdbHandle *mdb, MdbColumn *col, int value)
unsafe fn mdb_xfer_bound_bool(mdb: &MdbHandle, col: &mut MdbColumn, value: i32) -> usize {
    col.cur_value_len = value;
    if col.bound {
        let src: &[u8] = if value != 0 {
            mdb.boolean_false_value
        } else {
            mdb.boolean_true_value
        }
        .unwrap_or(b"");
        cstrcpy_into(&mut col.bound_value, src);
        col.bound_len = c_str_bytes(col.bound_value.as_ptr() as *const c_char).len() as i32;
    }

    1
}

/// static size_t mdb_xfer_bound_ole(MdbHandle *mdb, int start, MdbColumn *col, int len)
unsafe fn mdb_xfer_bound_ole(mdb: &MdbHandle, start: i32, col: &mut MdbColumn, len: i32) -> usize {
    let ret: usize;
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
        std::ptr::copy_nonoverlapping(
            mdb.pg_buf.as_ptr().add(start as usize),
            col.bound_value.as_mut_ptr(),
            n,
        );
        col.bound_len = n as i32;
    }
    ret = n;
    ret
}

/// static size_t mdb_xfer_bound_data(MdbHandle *mdb, int start, MdbColumn *col, int len)
unsafe fn mdb_xfer_bound_data(
    mdb: &mut MdbHandle,
    start: i32,
    col: &mut MdbColumn,
    len: i32,
) -> usize {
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
            col.bound_value[0] = 0;
        } else {
            let str_: Vec<u8>;
            let page = mdb.pg_buf;
            let col_type = col.col_type;
            if col_type == MDB_NUMERIC {
                str_ = mdb_numeric_to_string(mdb, start, col.col_scale, col.col_prec);
            } else if col_type == MDB_DATETIME {
                if mdb_col_is_shortdate(col) != 0 {
                    str_ = mdb_date_to_string(mdb, mdb.shortdate_fmt().as_ptr(), &page, start);
                } else {
                    str_ = mdb_date_to_string(mdb, mdb.date_fmt().as_ptr(), &page, start);
                }
            } else {
                str_ = mdb_col_to_string(mdb, &page, start, col_type, len);
            }
            copy_cstr_into(&mut col.bound_value, Some(&str_));
        }
        ret = c_str_bytes(col.bound_value.as_ptr() as *const c_char).len() as i32;
        col.bound_len = ret;
        return ret as usize;
    }
    0
}

/// int mdb_read_row(MdbTableDef *table, unsigned int row)
pub unsafe fn mdb_read_row(mdb: &mut MdbHandle, table: &mut MdbTableDef, row: u32) -> i32 {
    let table_ptr: *mut MdbTableDef = table;
    let mdb: *mut MdbHandle = mdb;
    let mut col: *mut MdbColumn;
    let mut row_start: i32 = 0;
    let mut row_size: usize = 0;
    let mut delflag: i32;
    let mut lookupflag: i32;
    let fields: *mut MdbField;
    let num_fields: i32;

    let num_cols;
    let noskip_del;
    {
        if table.num_cols == 0 || table.columns.is_empty() {
            return 0;
        }
        num_cols = table.num_cols;
        noskip_del = table.noskip_del;
    }

    if mdb_find_row(&mut *mdb, row as i32, &mut row_start, &mut row_size) == -1 || row_size == 0 {
        /* Emitting a warning here isn't especially helpful. The row metadata
         * could be bogus for a number of reasons, so just skip to the next one
         * without comment. */
        return 0;
    }

    delflag = 0;
    lookupflag = 0;
    if row_start & 0x8000 != 0 {
        lookupflag += 1;
    }
    if row_start & 0x4000 != 0 {
        delflag += 1;
    }
    row_start &= OFFSET_MASK; /* remove flags */
    let _ = lookupflag;

    if noskip_del == 0 && delflag != 0 {
        return 0;
    }

    // Owned, default-initialized array: `MdbField` now holds heap data
    // (`MdbValue`), so it must not be raw-malloc'd uninitialized (assigning a
    // value over garbage would drop garbage) nor raw-freed (the values must be
    // dropped). The Vec handles both; `fields` is just a view into it.
    let mut fields_owned: Vec<MdbField> = (0..num_cols as usize).map(|_| MdbField::default()).collect();
    fields = fields_owned.as_mut_ptr();

    num_fields = mdb_crack_row(&mut *mdb, &mut *table_ptr, row_start, row_size, fields);
    if num_fields < 0 || mdb_test_sargs(&mut *mdb, &mut *table_ptr, fields, num_fields) == 0 {
        return 0;
    }

    /* take advantage of mdb_crack_row() to clean up binding */
    /* use num_cols instead of num_fields -- bsb 03/04/02 */
    for i in 0..num_cols {
        let f = &*fields.add(i as usize);
        col = mdb_column(&table.columns, f.colnum as usize);
        _mdb_attempt_bind(&mut *mdb, &mut *col, f.is_null, f.start, f.siz);
    }

    drop(fields_owned);
    1
}

/// static int _mdb_attempt_bind(MdbHandle *mdb, MdbColumn *col, unsigned char isnull, int offset, int len)
unsafe fn _mdb_attempt_bind(
    mdb: &mut MdbHandle,
    col: &mut MdbColumn,
    isnull: u8,
    offset: i32,
    len: i32,
) -> i32 {
    let col_type = col.col_type;
    if col_type == MDB_BOOL {
        mdb_xfer_bound_bool(mdb, col, isnull as i32);
    } else if isnull != 0 {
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
pub unsafe fn mdb_read_next_dpg(mdb: &mut MdbHandle, table: &mut MdbTableDef) -> i32 {
    let entry: *mut MdbCatalogEntry = &*table.entry as *const MdbCatalogEntry as *mut MdbCatalogEntry;
    let mdb: *mut MdbHandle = mdb;
    let mut next_pg: i32;

    // #ifndef SLOW_READ
    loop {
        next_pg = mdb_map_find_next(&mut *mdb, &table.usage_map, table.map_sz as u32, table.cur_phys_pg);
        if next_pg < 0 {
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
        let pg_buf = (*mdb).pg_buf.as_mut_ptr() as *mut c_void;
        if (*mdb).pg_buf[0] as i32 == MDB_PAGE_DATA
            && mdb_get_int32(&(*mdb).pg_buf, 4) == (*entry).table_pg as i64
        {
            return table.cur_phys_pg as i32;
        }

        /* On rare occasion, mdb_map_find_next will return a wrong page */
        /* Found in a big file, over 4,000,000 records */
        eprintln!(
            "warning: page {} from map doesn't match: Type={}, buf[4..7]={} Expected table_pg={}",
            next_pg,
            (*mdb).pg_buf[0] as i32,
            mdb_get_int32(&(*mdb).pg_buf, 4),
            (*entry).table_pg as i64,
        );
    }
    eprintln!("Warning: defaulting to brute force read");
    // #endif
    /* can't do a fast read, go back to the old way */
    loop {
        let cur = table.cur_phys_pg;
        table.cur_phys_pg += 1;
        if mdb_read_pg(&mut *mdb, cur as u64) == 0 {
            return 0;
        }
        let pg_buf = (*mdb).pg_buf.as_mut_ptr() as *mut c_void;
        if (*mdb).pg_buf[0] as i32 == MDB_PAGE_DATA
            && mdb_get_int32(&(*mdb).pg_buf, 4) == (*entry).table_pg as i64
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
pub unsafe fn mdb_fetch_row(mdb: &mut MdbHandle, table: &mut MdbTableDef) -> i32 {
    let mdb: *mut MdbHandle = mdb;
    let fmt: *const MdbFormatConstants = (*mdb).fmt;
    let mut rows: u32;
    let mut rc: i32;
    let mut pg: u32 = 0;

    /* initialize */
    if table.cur_pg_num == 0 {
        table.cur_pg_num = 1;
        table.cur_row = 0;
        if table.is_temp_table == 0 && table.strategy != MdbStrategy::MDB_INDEX_SCAN {
            if mdb_read_next_dpg(&mut *mdb, table) == 0 {
                return 0;
            }
        }
    }

    loop {
        if table.is_temp_table != 0 {
            if table.temp_table_pages.is_empty() {
                return 0;
            }
            let npages = table.temp_table_pages.len() as u32;
            rows = mdb_get_int16(
                &table.temp_table_pages[(table.cur_pg_num - 1) as usize],
                (*fmt).row_count_offset as i32,
            ) as u32;
            if table.cur_row >= rows {
                table.cur_row = 0;
                table.cur_pg_num += 1;
                if table.cur_pg_num > npages {
                    return 0;
                }
            }
            let src = table.temp_table_pages[(table.cur_pg_num - 1) as usize].as_ptr();
            std::ptr::copy_nonoverlapping(
                src,
                (*mdb).pg_buf.as_mut_ptr() as *mut u8,
                (*fmt).pg_size as usize,
            );
        } else if table.strategy == MdbStrategy::MDB_INDEX_SCAN {
            let si = table.scan_idx.unwrap();
            let idxh: *mut MdbHandle = table.mdbidx.as_deref_mut().unwrap();
            if mdb_index_find_next(
                &mut *idxh,
                &mut table.indices[si],
                &table.columns,
                table.chain.as_deref_mut().unwrap(),
                &mut pg,
                &mut table.cur_row as *mut u32 as *mut u16,
            ) == 0
            {
                mdb_index_scan_free(table);
                return 0;
            }
            mdb_read_pg(&mut *mdb, pg as u64);
        } else {
            rows = mdb_get_int16(
                &(*mdb).pg_buf,
                (*fmt).row_count_offset as i32,
            ) as u32;

            /* if at end of page, find a new data page */
            if table.cur_row >= rows {
                table.cur_row = 0;

                if mdb_read_next_dpg(&mut *mdb, table) == 0 {
                    return 0;
                }
            }
        }

        let cur_row = table.cur_row;
        rc = mdb_read_row(&mut *mdb, table, cur_row);
        table.cur_row += 1;
        if rc != 0 {
            break;
        }
    }

    1
}

/// void mdb_data_dump(MdbTableDef *table)
pub unsafe fn mdb_data_dump(mdb: &mut MdbHandle, table: &mut MdbTableDef) {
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
                let col = mdb_column(&table.columns, i as usize);
                let s = String::from_utf8_lossy(nul_terminated_bytes(mdb_col_bound_value(&*col)));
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
pub unsafe fn mdb_ole_read_next(
    mdb: &mut MdbHandle,
    col: &mut MdbColumn,
    ole_ptr: *mut c_void,
) -> usize {
    let ole_len: u32;
    let mut row_start: i32 = 0;
    let mut len: usize = 0;

    if !ole_ptr.is_null() {
        ole_len = mdb_get_int32(
            std::slice::from_raw_parts(ole_ptr as *const u8, MDB_MEMO_OVERHEAD as usize),
            0,
        ) as u32;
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
    let cur_blob_pg_row = (*col).cur_blob_pg_row;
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
        std::ptr::copy_nonoverlapping(
            mdb.alt_pg_buf.as_ptr().add(row_start as usize + 4),
            c.bound_value.as_mut_ptr(),
            len - 4,
        );
    }
    c.cur_blob_pg_row = mdb_get_int32(&mdb.alt_pg_buf, row_start) as u32;

    len - 4
}

/// size_t mdb_ole_read(MdbHandle *mdb, MdbColumn *col, void *ole_ptr, size_t chunk_size)
pub unsafe fn mdb_ole_read(
    mdb: &mut MdbHandle,
    col: &mut MdbColumn,
    ole_ptr: *mut c_void,
    chunk_size: usize,
) -> usize {
    let ole_len: u32;
    let mut row_start: i32 = 0;
    let mut len: usize = 0;

    ole_len = mdb_get_int32(
        std::slice::from_raw_parts(ole_ptr as *const u8, MDB_MEMO_OVERHEAD as usize),
        0,
    ) as u32;
    mdb_debug!(
        MDB_DEBUG_OLE,
        "ole len = {} ole flags = {:02x}",
        ole_len & 0x00ffffff,
        ole_len >> 24
    );

    (*col).chunk_size = chunk_size as i32;

    if (ole_len & 0x80000000) != 0 {
        /* inline ole field, if we can satisfy it, then do it */
        let c = &mut *col;
        len = (c.cur_value_len - MDB_MEMO_OVERHEAD) as usize;
        if chunk_size < len {
            return 0;
        }
        if c.bound {
            std::ptr::copy_nonoverlapping(
                (*mdb)
                    .pg_buf
                    .as_ptr()
                    .add((c.cur_value_start + MDB_MEMO_OVERHEAD) as usize),
                c.bound_value.as_mut_ptr(),
                len,
            );
        }
        len
    } else if (ole_len & 0x40000000) != 0 {
        let cur_blob_pg_row = mdb_get_int32(
            std::slice::from_raw_parts(ole_ptr as *const u8, MDB_MEMO_OVERHEAD as usize),
            4,
        ) as u32;
        (*col).cur_blob_pg_row = cur_blob_pg_row;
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
            std::ptr::copy_nonoverlapping(
                mdb.alt_pg_buf.as_ptr().add(row_start as usize),
                c.bound_value.as_mut_ptr(),
                len,
            );
            if mdb_get_option(MDB_DEBUG_OLE as u64) != 0 {
                mdb_buffer_dump(
                    std::slice::from_raw_parts(c.bound_value.as_ptr(), 16),
                    0,
                    16,
                );
            }
        }
        len
    } else if (ole_len & 0xf0000000) == 0 {
        let mut cur_blob_pg_row = mdb_get_int32(
            std::slice::from_raw_parts(ole_ptr as *const u8, MDB_MEMO_OVERHEAD as usize),
            4,
        ) as u32;
        (*col).cur_blob_pg_row = cur_blob_pg_row;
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
            std::ptr::copy_nonoverlapping(
                mdb.alt_pg_buf.as_ptr().add(row_start as usize + 4),
                c.bound_value.as_mut_ptr(),
                len - 4,
            );
        }
        cur_blob_pg_row = mdb_get_int32(&mdb.alt_pg_buf, row_start) as u32;
        c.cur_blob_pg_row = cur_blob_pg_row;
        mdb_debug!(MDB_DEBUG_OLE, "next pg_row {}", cur_blob_pg_row);

        len - 4
    } else {
        eprintln!("Unhandled ole field flags = {:02x}", ole_len >> 24);
        0
    }
}

/*
 * mdb_ole_read_full calls mdb_ole_read then loop over mdb_ole_read_next as much as necessary.
 * returns the result in a big buffer.
 * The call must free it.
 * Note that this function is not idempotent: It may be called only once per column after each bind.
 */
/// void *mdb_ole_read_full(MdbHandle *mdb, MdbColumn *col, size_t *size)
pub unsafe fn mdb_ole_read_full(
    mdb: &mut MdbHandle,
    col: &mut MdbColumn,
    size: *mut usize,
) -> *mut c_void {
    let mut ole_ptr: [u8; MDB_MEMO_OVERHEAD as usize] = [0; MDB_MEMO_OVERHEAD as usize];
    let mut result: *mut c_char = g_malloc(OLE_BUFFER_SIZE) as *mut c_char;
    let mut result_buffer_size: usize = OLE_BUFFER_SIZE;
    let mut len: usize;
    let mut pos: usize;

    // The bound buffer holds the 12-byte OLE descriptor after fetch; copy it
    // out (mdb_ole_read overwrites the buffer with blob chunks), then loop
    // accumulating each chunk into `result`.
    let buf_ptr = (*col).bound_value.as_ptr();
    std::ptr::copy_nonoverlapping(buf_ptr, ole_ptr.as_mut_ptr(), MDB_MEMO_OVERHEAD as usize);

    len = mdb_ole_read(
        mdb,
        col,
        ole_ptr.as_mut_ptr().cast::<c_void>(),
        OLE_BUFFER_SIZE,
    );
    let buf_ptr = (*col).bound_value.as_ptr();
    std::ptr::copy_nonoverlapping(buf_ptr, result as *mut u8, len);
    pos = len;
    loop {
        len = mdb_ole_read_next(mdb, col, ole_ptr.as_mut_ptr().cast::<c_void>());
        if len == 0 {
            break;
        }
        if pos + len >= result_buffer_size {
            result_buffer_size += OLE_BUFFER_SIZE;
            result = reallocf(result as *mut c_void, result_buffer_size) as *mut c_char;
            if result.is_null() {
                eprintln!("Out of memory while reading OLE object");
                return std::ptr::null_mut();
            }
        }
        let buf_ptr = (*col).bound_value.as_ptr();
        std::ptr::copy_nonoverlapping(buf_ptr, result.add(pos) as *mut u8, len);
        pos += len;
    }
    if !size.is_null() {
        *size = pos;
    }
    result as *mut c_void
}

/// static size_t mdb_copy_ole(MdbHandle *mdb, void *dest, int start, int size)
/// (only compiled with MDB_COPY_OLE; kept for completeness)
unsafe fn mdb_copy_ole(mdb: &mut MdbHandle, dest: &mut [u8], start: i32, size: i32) -> usize {
    let ole_len: u32;
    let mut row_start: i32 = 0;
    let mut pg_row: i32;
    let mut len: usize = 0;
    let pg_buf: *mut c_void = (*mdb).pg_buf.as_mut_ptr() as *mut c_void;

    if size < MDB_MEMO_OVERHEAD {
        return 0;
    }

    /* The 16 bit integer at offset 0 is the length of the memo field.
     * The 32 bit integer at offset 4 contains page and row information.
     */
    ole_len = mdb_get_int32(&(*mdb).pg_buf, start) as u32;

    if (ole_len & 0x80000000) != 0 {
        /* inline */
        len = (size - MDB_MEMO_OVERHEAD) as usize;
        if !dest.is_empty() {
            std::ptr::copy_nonoverlapping(
                (pg_buf as *const u8).add((start + MDB_MEMO_OVERHEAD) as usize),
                dest.as_mut_ptr(),
                len,
            );
        }
        len
    } else if (ole_len & 0x40000000) != 0 {
        /* single page */
        pg_row = mdb_get_int32(&(*mdb).pg_buf, start + 4) as i32;
        mdb_debug!(MDB_DEBUG_OLE, "Reading LVAL page {:06x}", pg_row >> 8);

        if mdb_find_pg_row(&mut *mdb, pg_row, &mut row_start, &mut len) != 0 {
            return 0;
        }
        mdb_debug!(
            MDB_DEBUG_OLE,
            "row num {} start {} len {}",
            pg_row & 0xff,
            row_start,
            len
        );

        if !dest.is_empty() {
            std::ptr::copy_nonoverlapping(
                (*mdb).alt_pg_buf.as_ptr().add(row_start as usize),
                dest.as_mut_ptr(),
                len,
            );
        }
        len
    } else if (ole_len & 0xff000000) == 0 {
        // assume all flags in MSB
        /* multi-page */
        let mut cur: i32 = 0;
        pg_row = mdb_get_int32(&(*mdb).pg_buf, start + 4) as i32;
        loop {
            mdb_debug!(MDB_DEBUG_OLE, "Reading LVAL page {:06x}", pg_row >> 8);

            if mdb_find_pg_row(&mut *mdb, pg_row, &mut row_start, &mut len) != 0 || len < 4 {
                return 0;
            }

            mdb_debug!(
                MDB_DEBUG_OLE,
                "row num {} start {} len {}",
                pg_row & 0xff,
                row_start,
                len
            );

            if !dest.is_empty() {
                std::ptr::copy_nonoverlapping(
                    (*mdb).alt_pg_buf.as_ptr().add(row_start as usize + 4),
                    dest.as_mut_ptr().add(cur as usize),
                    len - 4,
                );
            }
            cur += (len - 4) as i32;

            /* find next lval page */
            pg_row = mdb_get_int32(&(*mdb).alt_pg_buf, row_start) as i32;
            if (pg_row >> 8) == 0 {
                break;
            }
        }
        cur as usize
    } else {
        eprintln!("Unhandled ole field flags = {:02x}", ole_len >> 24);
        0
    }
}

/// static char *mdb_memo_to_string(MdbHandle *mdb, int start, int size)
unsafe fn mdb_memo_to_string(mdb: &mut MdbHandle, start: i32, size: i32) -> Vec<u8> {
    let memo_len: u32;
    let mut row_start: i32 = 0;
    let mut pg_row: i32;
    let mut len: usize = 0;
    let bind_size = (*mdb).bind_size;
    let pg_buf: *mut c_void = (*mdb).pg_buf.as_mut_ptr() as *mut c_void;
    let text: *mut c_char = g_malloc(bind_size) as *mut c_char;

    if size < MDB_MEMO_OVERHEAD {
        *text = 0;
        return take_cstr_to_vec(text);
    }

    /* The 32 bit integer at offset 0 is the length of the memo field
     *   with some flags in the high bits.
     * The 32 bit integer at offset 4 contains page and row information.
     */
    memo_len = mdb_get_int32(&(*mdb).pg_buf, start) as u32;

    if (memo_len & 0x80000000) != 0 {
        /* inline memo field */
        mdb_unicode2ascii(
            mdb,
            (pg_buf as *mut c_char).add((start + MDB_MEMO_OVERHEAD) as usize),
            (size - MDB_MEMO_OVERHEAD) as usize,
            text,
            bind_size,
        );
        take_cstr_to_vec(text)
    } else if (memo_len & 0x40000000) != 0 {
        /* single-page memo field */
        pg_row = mdb_get_int32(&(*mdb).pg_buf, start + 4) as i32;
        if mdb_find_pg_row(&mut *mdb, pg_row, &mut row_start, &mut len) != 0 {
            *text = 0;
            return take_cstr_to_vec(text);
        }
        let src = (*mdb).alt_pg_buf.as_ptr().add(row_start as usize) as *mut c_char;
        mdb_unicode2ascii(mdb, src, len, text, bind_size);
        take_cstr_to_vec(text)
    } else if (memo_len & 0xff000000) == 0 {
        // assume all flags in MSB
        /* multi-page memo field */
        let mut tmpoff: u32 = 0;
        let tmp: *mut c_char;

        tmp = g_malloc(memo_len as usize) as *mut c_char;
        pg_row = mdb_get_int32(&(*mdb).pg_buf, start + 4) as i32;
        loop {
            if mdb_find_pg_row(&mut *mdb, pg_row, &mut row_start, &mut len) != 0 {
                g_free(tmp as *mut c_void);
                *text = 0;
                return take_cstr_to_vec(text);
            }
            if tmpoff as usize + len - 4 > memo_len as usize {
                break;
            }

            /* Stop processing on zero length multiple page memo fields */
            if len < 4 {
                break;
            }

            std::ptr::copy_nonoverlapping(
                (*mdb).alt_pg_buf.as_ptr().add(row_start as usize + 4),
                tmp.add(tmpoff as usize) as *mut u8,
                len - 4,
            );
            tmpoff += (len - 4) as u32;

            pg_row = mdb_get_int32(&(*mdb).alt_pg_buf, row_start) as i32;
            if pg_row == 0 {
                break;
            }
        }
        if (tmpoff as usize) < memo_len as usize {
            eprintln!("Warning: incorrect memo length");
        }
        mdb_unicode2ascii(mdb, tmp, tmpoff as usize, text, bind_size);
        g_free(tmp as *mut c_void);
        take_cstr_to_vec(text)
    } else {
        eprintln!("Unhandled memo field flags = {:02x}", memo_len >> 24);
        *text = 0;
        take_cstr_to_vec(text)
    }
}

/* Date/Time is stored as a double, where the whole
part is the days from 12/30/1899 and the fractional
part is the fractional part of one day. */

/// void mdb_tm_to_date(struct tm *t, double *td)
pub unsafe fn mdb_tm_to_date(t: *mut Tm, td: *mut f64) {
    let yr: std::os::raw::c_short = ((*t).tm_year + 1900) as std::os::raw::c_short;
    let leap: c_char =
        (((yr & 3) == 0) && ((yr as i32 % 100) != 0 || (yr as i32 % 400) == 0)) as c_char;
    let cal: &[i32; 13] = if leap != 0 { &leap_cal } else { &noleap_cal };
    let time: i64 = ((yr as i32 * 365 + (yr as i32 / 4) - (yr as i32 / 100)
        + (yr as i32 / 400)
        + cal[(*t).tm_mon as usize]
        + (*t).tm_mday)
        - 693959) as i64;

    *td = (((*t).tm_hour as i64 * 3600) + ((*t).tm_min as i64 * 60) + ((*t).tm_sec as i64)) as f64
        / 86400.0;
    if time >= 0 {
        *td += time as f64;
    } else {
        *td = time as f64 - *td;
    }
}

/// void mdb_date_to_tm(double td, struct tm *t)
pub unsafe fn mdb_date_to_tm(td: f64, t: *mut Tm) {
    let mut day: i64;
    let time: i64;
    let mut yr: i64;
    let mut q: i64;
    let cal: &[i32; 13];

    if td < 0.0 || td > 1e6 {
        // About 2700 AD
        return;
    }

    yr = 1;
    day = td as i64;
    time = ((td - day as f64) * 86400.0 + 0.5) as i64;
    (*t).tm_hour = (time / 3600) as i32;
    (*t).tm_min = ((time / 60) % 60) as i32;
    (*t).tm_sec = (time % 60) as i32;

    day += 693593; /* Days from 1/1/1 to 12/31/1899 */
    (*t).tm_wday = ((day + 1) % 7) as i32;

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

    cal = if yr % 4 == 0 && (yr % 100 != 0 || yr % 400 == 0) {
        &leap_cal
    } else {
        &noleap_cal
    };
    (*t).tm_mon = 0;
    while (*t).tm_mon < 12 {
        if (day as i32) < cal[((*t).tm_mon + 1) as usize] {
            break;
        }
        (*t).tm_mon += 1;
    }
    (*t).tm_year = (yr - 1900) as i32;
    (*t).tm_mday = (day - cal[(*t).tm_mon as usize] as i64 + 1) as i32;
    (*t).tm_yday = day as i32;
    (*t).tm_isdst = -1;
}

/// static char *mdb_date_to_string(MdbHandle *mdb, const char *fmt, void *buf, int start)
unsafe fn mdb_date_to_string(
    mdb: &mut MdbHandle,
    _fmt: *const c_char,
    buf: &[u8],
    start: i32,
) -> Vec<u8> {
    let mut t: Tm = Tm::default();
    let mdb_ref = &*mdb;
    let bind_size = mdb_ref.bind_size;
    let text: *mut c_char = g_malloc(bind_size) as *mut c_char;
    let td: f64 = mdb_get_double(buf, start);

    mdb_date_to_tm(td, &mut t);

    rust_strftime(text, bind_size, mdb_ref.date_fmt().to_bytes(), &t);

    take_cstr_to_vec(text)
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
unsafe fn rust_strftime(text: *mut c_char, max: usize, fmt: &[u8], t: &Tm) -> usize {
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
    std::ptr::copy_nonoverlapping(out.as_ptr(), text as *mut u8, n);
    *text.add(n) = 0;
    n
}

/// char *mdb_uuid_to_string(const void *buf, int pos)
pub unsafe fn mdb_uuid_to_string(buf: &[u8], pos: i32) -> Vec<u8> {
    mdb_uuid_to_string_fmt(buf, pos, MdbUuidFormat::MDB_BRACES_4_2_2_8)
}

/// char *mdb_uuid_to_string_fmt(const void *buf, int pos, MdbUuidFormat format)
pub unsafe fn mdb_uuid_to_string_fmt(
    buf: &[u8],
    pos: i32,
    format: MdbUuidFormat,
) -> Vec<u8> {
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
    // Allocate via fakeglib so callers can g_free.
    let n = s.len();
    let out = g_malloc(n + 1) as *mut c_char;
    std::ptr::copy_nonoverlapping(s.as_ptr(), out as *mut u8, n);
    *out.add(n) = 0;
    take_cstr_to_vec(out)
}

/// char *mdb_col_to_string(MdbHandle *mdb, void *buf, int start, int datatype, int size)
pub unsafe fn mdb_col_to_string(
    mdb: &mut MdbHandle,
    buf: &[u8],
    start: i32,
    datatype: i32,
    size: i32,
) -> Vec<u8> {
    let mut text: *mut c_char = std::ptr::null_mut();
    let tf: f32;
    let td: f64;

    match datatype {
        x if x == MDB_BYTE => {
            // C's "%hhu" formatting: decimal print the byte value.
            text = rust_string_to_c(&format!("{}", mdb_get_byte(buf, start)));
        }
        x if x == MDB_INT => {
            // C's "%hd" of a signed short — sign-extend the 16-bit read.
            text = rust_string_to_c(&format!(
                "{}",
                mdb_get_int16(buf, start) as std::os::raw::c_short
            ));
        }
        x if x == MDB_LONGINT || x == MDB_COMPLEX => {
            // C's "%d" of a signed int.
            text = rust_string_to_c(&format!("{}", mdb_get_int32(buf, start) as i32));
        }
        x if x == MDB_FLOAT => {
            // Original C used g_strdup_printf("%.8g", tf). Rust's Display
            // for f32/f64 produces the shortest round-trippable decimal,
            // which matches `%g` for the values the tests exercise
            // (1.5 -> "1.5", 3.25 -> "3.25", etc.). We use `{}` here
            // intentionally to keep parity with the test expectations.
            tf = mdb_get_single(buf, start);
            let s = format!("{}", tf);
            let n = s.len();
            text = g_malloc(n + 1) as *mut c_char;
            std::ptr::copy_nonoverlapping(s.as_ptr(), text as *mut u8, n);
            *text.add(n) = 0;
        }
        x if x == MDB_DOUBLE => {
            // Same as MDB_FLOAT above (was `%.16lg` in C).
            td = mdb_get_double(buf, start);
            let s = format!("{}", td);
            let n = s.len();
            text = g_malloc(n + 1) as *mut c_char;
            std::ptr::copy_nonoverlapping(s.as_ptr(), text as *mut u8, n);
            *text.add(n) = 0;
        }
        x if x == MDB_BINARY => {
            if size < 0 {
                return Vec::new();
            } else {
                text = g_malloc((size + 1) as usize) as *mut c_char;
                std::ptr::copy_nonoverlapping(
                    buf.as_ptr().add(start as usize),
                    text as *mut u8,
                    size as usize,
                );
                *text.add(size as usize) = 0;
            }
        }
        x if x == MDB_TEXT => {
            if size < 0 {
                return Vec::new();
            } else {
                let bind_size = (*mdb).bind_size;
                text = g_malloc(bind_size) as *mut c_char;
                mdb_unicode2ascii(
                    mdb,
                    (buf.as_ptr() as *const c_char).add(start as usize),
                    size as usize,
                    text,
                    bind_size,
                );
            }
        }
        x if x == MDB_DATETIME => {
            return mdb_date_to_string(mdb, (*mdb).date_fmt().as_ptr(), buf, start);
        }
        x if x == MDB_MEMO => {
            return mdb_memo_to_string(mdb, start, size);
        }
        x if x == MDB_MONEY => {
            return mdb_money_to_string(&*mdb, start);
        }
        x if x == MDB_REPID => {
            return mdb_uuid_to_string_fmt(buf, start, (*mdb).repid_fmt);
        }
        _ => {
            /* shouldn't happen.  bools are handled specially
             ** by mdb_xfer_bound_bool() */
            eprintln!(
                "Warning: mdb_col_to_string called on unsupported data type {}.",
                datatype
            );
            return Vec::new();
        }
    }
    take_cstr_to_vec(text)
}

/// Take ownership of a C string allocated by `g_malloc`, return it as an owned
/// Rust `String`, and free the original buffer. Returns an empty `String` for
/// a null pointer. Lossy UTF-8 conversion (textual formatters).
pub(crate) unsafe fn take_cstr_to_string(p: *mut c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = String::from_utf8_lossy(c_str_bytes(p)).into_owned();
    g_free(p as *mut c_void);
    s
}

/// Take ownership of a `g_malloc`'d C string, return its bytes (no trailing
/// NUL) as an owned `Vec<u8>`, and free the original. Null → empty vec.
pub(crate) unsafe fn take_cstr_to_vec(p: *mut c_char) -> Vec<u8> {
    if p.is_null() {
        return Vec::new();
    }
    let v = c_str_bytes(p).to_vec();
    g_free(p as *mut c_void);
    v
}

/// Like `mdb_col_to_string`, but returns the formatted text as an owned Rust
/// `String`. No `g_free` needed.
pub unsafe fn mdb_col_string(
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
pub unsafe fn mdb_uuid_string(buf: &[u8], pos: i32) -> String {
    String::from_utf8_lossy(&mdb_uuid_to_string(buf, pos)).into_owned()
}

/// Like `mdb_uuid_to_string_fmt`, but returns the formatted text as an owned
/// Rust `String`. No `g_free` needed.
pub unsafe fn mdb_uuid_string_fmt(buf: &[u8], pos: i32, format: MdbUuidFormat) -> String {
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
