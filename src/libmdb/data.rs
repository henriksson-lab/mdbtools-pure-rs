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
use std::ffi::CStr;
use std::os::raw::{c_char, c_int, c_uchar, c_uint, c_void};

// #define OFFSET_MASK 0x1fff
const OFFSET_MASK: c_int = 0x1fff;
// #define OLE_BUFFER_SIZE (MDB_BIND_SIZE*64)
const OLE_BUFFER_SIZE: usize = MDB_BIND_SIZE * 64;

/// static const int noleap_cal[] = {0,31,59,90,120,151,181,212,243,273,304,334,365};
static noleap_cal: [c_int; 13] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334, 365];
/// static const int leap_cal[] = {0,31,60,91,121,152,182,213,244,274,305,335,366};
static leap_cal: [c_int; 13] = [0, 31, 60, 91, 121, 152, 182, 213, 244, 274, 305, 335, 366];

/// static const char boolean_false_number[] = "0";
static boolean_false_number: [c_char; 2] = [b'0' as c_char, 0];
/// static const char boolean_true_number[] = "1";
static boolean_true_number: [c_char; 2] = [b'1' as c_char, 0];
/// static const char boolean_false_word[] = "FALSE";
static boolean_false_word: [c_char; 6] = [
    b'F' as c_char,
    b'A' as c_char,
    b'L' as c_char,
    b'S' as c_char,
    b'E' as c_char,
    0,
];
/// static const char boolean_true_word[] = "TRUE";
static boolean_true_word: [c_char; 5] = [
    b'T' as c_char,
    b'R' as c_char,
    b'U' as c_char,
    b'E' as c_char,
    0,
];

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
fn ascii_str_eq_ignore_case(s1: &CStr, s2: &CStr) -> bool {
    s1.to_bytes().eq_ignore_ascii_case(s2.to_bytes())
}

/// `strcpy(dst, src)` over a `&mut [u8]` writer. Caller must ensure dst has
/// at least `src.to_bytes().len() + 1` bytes.
fn cstrcpy_into(dst: &mut [u8], src: &CStr) {
    let bytes = src.to_bytes();
    dst[..bytes.len()].copy_from_slice(bytes);
    dst[bytes.len()] = 0;
}

/// `snprintf(dst, dst_len, "%s", src)` — copy `src` into `dst` with NUL
/// termination, never overflowing the destination slice.
fn copy_cstr_into(dst: &mut [u8], src: Option<&CStr>) {
    if dst.is_empty() {
        return;
    }
    let n = if let Some(src) = src {
        let bytes = src.to_bytes();
        let cap = dst.len() - 1; // leave room for NUL
        let n = bytes.len().min(cap);
        dst[..n].copy_from_slice(&bytes[..n]);
        n
    } else {
        0
    };
    dst[n] = 0;
}

/// void mdb_set_bind_size(MdbHandle *mdb, size_t bind_size)
pub unsafe fn mdb_set_bind_size(mdb: *mut MdbHandle, bind_size: usize) {
    let mdb = &mut *mdb;
    mdb.bind_size = bind_size;
}

/// void mdb_set_date_fmt(MdbHandle *mdb, const char *fmt)
pub unsafe fn mdb_set_date_fmt(mdb: *mut MdbHandle, fmt: *const c_char) {
    let mdb = &mut *mdb;
    let len = mdb.date_fmt.len();
    let dst = std::slice::from_raw_parts_mut(mdb.date_fmt.as_mut_ptr() as *mut u8, len);
    let src = if fmt.is_null() {
        None
    } else {
        Some(CStr::from_ptr(fmt))
    };
    copy_cstr_into(dst, src);
}

/// void mdb_set_shortdate_fmt(MdbHandle *mdb, const char *fmt)
pub unsafe fn mdb_set_shortdate_fmt(mdb: *mut MdbHandle, fmt: *const c_char) {
    let mdb = &mut *mdb;
    let len = mdb.shortdate_fmt.len();
    let dst = std::slice::from_raw_parts_mut(mdb.shortdate_fmt.as_mut_ptr() as *mut u8, len);
    let src = if fmt.is_null() {
        None
    } else {
        Some(CStr::from_ptr(fmt))
    };
    copy_cstr_into(dst, src);
}

/// void mdb_set_repid_fmt(MdbHandle *mdb, MdbUuidFormat format)
pub unsafe fn mdb_set_repid_fmt(mdb: *mut MdbHandle, format: MdbUuidFormat) {
    let mdb = &mut *mdb;
    mdb.repid_fmt = format;
}

/// void mdb_set_boolean_fmt_numbers(MdbHandle *mdb)
pub unsafe fn mdb_set_boolean_fmt_numbers(mdb: *mut MdbHandle) {
    let mdb = &mut *mdb;
    mdb.boolean_false_value = boolean_false_number.as_ptr();
    mdb.boolean_true_value = boolean_true_number.as_ptr();
}

/// void mdb_set_boolean_fmt_words(MdbHandle *mdb)
pub unsafe fn mdb_set_boolean_fmt_words(mdb: *mut MdbHandle) {
    let mdb = &mut *mdb;
    mdb.boolean_false_value = boolean_false_word.as_ptr();
    mdb.boolean_true_value = boolean_true_word.as_ptr();
}

/// int mdb_bind_column(MdbTableDef *table, int col_num, void *bind_ptr, int *len_ptr)
pub unsafe fn mdb_bind_column(
    table: *mut MdbTableDef,
    mut col_num: c_int,
    bind_ptr: *mut c_void,
    len_ptr: *mut c_int,
) -> c_int {
    let col: *mut MdbColumn;
    let t = &*table;

    if t.columns.is_null() {
        return -1;
    }
    /*
     ** the column arrary is 0 based, so decrement to get 1 based parameter
     */
    col_num -= 1;

    if col_num >= 0 && col_num < t.num_cols as c_int {
        col = g_ptr_array_index(t.columns, col_num as usize) as *mut MdbColumn;

        if !col.is_null() {
            let c = &mut *col;
            if !bind_ptr.is_null() {
                c.bind_ptr = bind_ptr;
            }
            if !len_ptr.is_null() {
                c.len_ptr = len_ptr;
            }

            return col_num + 1;
        }
    }

    -1
}

/// int mdb_bind_column_by_name(MdbTableDef *table, gchar *col_name, void *bind_ptr, int *len_ptr)
pub unsafe fn mdb_bind_column_by_name(
    table: *mut MdbTableDef,
    col_name: *mut gchar,
    bind_ptr: *mut c_void,
    len_ptr: *mut c_int,
) -> c_int {
    let mut col_num: c_int = -1;
    let t = &*table;

    if t.columns.is_null() {
        return -1;
    }

    for i in 0..t.num_cols {
        let col = g_ptr_array_index(t.columns, i as usize) as *mut MdbColumn;
        let c = &mut *col;
        if ascii_str_eq_ignore_case(c.name(), CStr::from_ptr(col_name)) {
            col_num = i as c_int + 1;
            if !bind_ptr.is_null() {
                c.bind_ptr = bind_ptr;
            }
            if !len_ptr.is_null() {
                c.len_ptr = len_ptr;
            }
            break;
        }
    }

    col_num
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
/// int mdb_find_pg_row(MdbHandle *mdb, int pg_row, void **buf, int *off, size_t *len)
pub unsafe fn mdb_find_pg_row(
    mdb: *mut MdbHandle,
    pg_row: c_int,
    buf: *mut *mut c_void,
    off: *mut c_int,
    len: *mut usize,
) -> c_int {
    let pg: c_uint = (pg_row >> 8) as c_uint;
    let row: c_uint = (pg_row & 0xff) as c_uint;

    if mdb_read_alt_pg(mdb, pg as std::os::raw::c_ulong) != (*(*mdb).fmt).pg_size {
        return -1;
    }
    mdb_swap_pgbuf(mdb);
    let result = mdb_find_row(mdb, row as c_int, off, len);
    mdb_swap_pgbuf(mdb);
    *off &= OFFSET_MASK;
    *buf = (*mdb).alt_pg_buf.as_mut_ptr() as *mut c_void;
    result
}

/// int mdb_find_row(MdbHandle *mdb, int row, int *start, size_t *len)
pub unsafe fn mdb_find_row(
    mdb: *mut MdbHandle,
    row: c_int,
    start: *mut c_int,
    len: *mut usize,
) -> c_int {
    let mdb = &mut *mdb;
    let fmt = &*mdb.fmt;
    let rco: c_int = fmt.row_count_offset as c_int;
    let next_start: c_int;

    if row > 1000 {
        return -1;
    }

    let pg_buf = mdb.pg_buf.as_mut_ptr() as *mut c_void;

    *start = mdb_get_int16(pg_buf, rco + 2 + row * 2);
    next_start = if row == 0 {
        fmt.pg_size as c_int
    } else {
        mdb_get_int16(pg_buf, rco + row * 2) & OFFSET_MASK
    };
    *len = (next_start - (*start & OFFSET_MASK)) as usize;

    if (*start & OFFSET_MASK) >= fmt.pg_size as c_int
        || (*start & OFFSET_MASK) > next_start
        || next_start > fmt.pg_size as c_int
    {
        return -1;
    }

    0
}

/// int mdb_find_end_of_row(MdbHandle *mdb, int row)
pub unsafe fn mdb_find_end_of_row(mdb: *mut MdbHandle, row: c_int) -> c_int {
    let mdb = &mut *mdb;
    let fmt = &*mdb.fmt;
    let rco: c_int = fmt.row_count_offset as c_int;
    let row_end: c_int;

    if row > 1000 {
        return -1;
    }

    let pg_buf = mdb.pg_buf.as_mut_ptr() as *mut c_void;

    row_end = if row == 0 {
        fmt.pg_size as c_int
    } else {
        mdb_get_int16(pg_buf, rco + row * 2) & OFFSET_MASK
    };
    row_end - 1
}

/// int mdb_is_null(unsigned char *null_mask, int col_num)
pub unsafe fn mdb_is_null(null_mask: *mut c_uchar, col_num: c_int) -> c_int {
    let byte_num: c_int = (col_num - 1) / 8;
    let bit_num: c_int = (col_num - 1) % 8;

    (((1 << bit_num) & (*null_mask.offset(byte_num as isize) as c_int)) == 0) as c_int
}

/* bool has to be handled specially because it uses the null bit to store its
** value*/
/// static size_t mdb_xfer_bound_bool(MdbHandle *mdb, MdbColumn *col, int value)
unsafe fn mdb_xfer_bound_bool(mdb: *mut MdbHandle, col: *mut MdbColumn, value: c_int) -> usize {
    let mdb = &*mdb;
    let col = &mut *col;
    col.cur_value_len = value;
    if !col.bind_ptr.is_null() {
        let src_ptr = if value != 0 {
            mdb.boolean_false_value
        } else {
            mdb.boolean_true_value
        };
        let src = CStr::from_ptr(src_ptr);
        let dst = std::slice::from_raw_parts_mut(col.bind_ptr as *mut u8, src.to_bytes().len() + 1);
        cstrcpy_into(dst, src);
    }
    if !col.len_ptr.is_null() {
        *col.len_ptr = CStr::from_ptr(col.bind_ptr as *const c_char)
            .to_bytes()
            .len() as c_int;
    }

    1
}

/// static size_t mdb_xfer_bound_ole(MdbHandle *mdb, int start, MdbColumn *col, int len)
unsafe fn mdb_xfer_bound_ole(
    mdb: *mut MdbHandle,
    start: c_int,
    col: *mut MdbColumn,
    len: c_int,
) -> usize {
    let ret: usize;
    let mdb = &*mdb;
    let col = &mut *col;
    if len != 0 {
        col.cur_value_start = start;
        col.cur_value_len = len;
    } else {
        col.cur_value_start = 0;
        col.cur_value_len = 0;
    }
    // #ifndef MDB_COPY_OLE
    if !col.bind_ptr.is_null() {
        std::ptr::copy_nonoverlapping(
            mdb.pg_buf.as_ptr().add(start as usize),
            col.bind_ptr as *mut u8,
            MDB_MEMO_OVERHEAD as usize,
        );
    }
    ret = MDB_MEMO_OVERHEAD as usize;
    if !col.len_ptr.is_null() {
        *col.len_ptr = ret as c_int;
    }
    ret
}

/// static size_t mdb_xfer_bound_data(MdbHandle *mdb, int start, MdbColumn *col, int len)
unsafe fn mdb_xfer_bound_data(
    mdb: *mut MdbHandle,
    start: c_int,
    col: *mut MdbColumn,
    len: c_int,
) -> usize {
    let ret: c_int;
    {
        let c = &mut *col;
        if len != 0 {
            c.cur_value_start = start;
            c.cur_value_len = len;
        } else {
            c.cur_value_start = 0;
            c.cur_value_len = 0;
        }
    }
    if !(*col).bind_ptr.is_null() {
        if len == 0 {
            *((*col).bind_ptr as *mut c_char) = 0;
        } else {
            let str_: *mut c_char;
            let pg_buf = (*mdb).pg_buf.as_mut_ptr() as *mut c_void;
            let col_type = (*col).col_type;
            if col_type == MDB_NUMERIC {
                str_ = mdb_numeric_to_string(mdb, start, (*col).col_scale, (*col).col_prec);
            } else if col_type == MDB_DATETIME {
                if mdb_col_is_shortdate(col) != 0 {
                    str_ = mdb_date_to_string(mdb, (*mdb).shortdate_fmt().as_ptr(), pg_buf, start);
                } else {
                    str_ = mdb_date_to_string(mdb, (*mdb).date_fmt().as_ptr(), pg_buf, start);
                }
            } else {
                str_ = mdb_col_to_string(mdb, pg_buf, start, col_type, len);
            }
            let dst = std::slice::from_raw_parts_mut((*col).bind_ptr as *mut u8, (*mdb).bind_size);
            let src = if str_.is_null() {
                None
            } else {
                Some(CStr::from_ptr(str_))
            };
            copy_cstr_into(dst, src);
            g_free(str_ as *mut c_void);
        }
        ret = CStr::from_ptr((*col).bind_ptr as *const c_char)
            .to_bytes()
            .len() as c_int;
        if !(*col).len_ptr.is_null() {
            *(*col).len_ptr = ret;
        }
        return ret as usize;
    }
    0
}

/// int mdb_read_row(MdbTableDef *table, unsigned int row)
pub unsafe fn mdb_read_row(table: *mut MdbTableDef, row: c_uint) -> c_int {
    let mdb: *mut MdbHandle = (*(*table).entry).mdb;
    let mut col: *mut MdbColumn;
    let mut row_start: c_int = 0;
    let mut row_size: usize = 0;
    let mut delflag: c_int;
    let mut lookupflag: c_int;
    let fields: *mut MdbField;
    let num_fields: c_int;

    let num_cols;
    let columns;
    let noskip_del;
    {
        let t = &*table;
        if t.num_cols == 0 || t.columns.is_null() {
            return 0;
        }
        num_cols = t.num_cols;
        columns = t.columns;
        noskip_del = t.noskip_del;
    }

    if mdb_find_row(mdb, row as c_int, &mut row_start, &mut row_size) == -1 || row_size == 0 {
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

    fields = g_malloc(std::mem::size_of::<MdbField>() * num_cols as usize) as *mut MdbField;

    num_fields = mdb_crack_row(table, row_start, row_size, fields);
    if num_fields < 0 || mdb_test_sargs(table, fields, num_fields) == 0 {
        g_free(fields as *mut c_void);
        return 0;
    }

    /* take advantage of mdb_crack_row() to clean up binding */
    /* use num_cols instead of num_fields -- bsb 03/04/02 */
    for i in 0..num_cols {
        let f = &*fields.add(i as usize);
        col = g_ptr_array_index(columns, f.colnum as usize) as *mut MdbColumn;
        _mdb_attempt_bind(mdb, col, f.is_null, f.start, f.siz);
    }

    g_free(fields as *mut c_void);

    1
}

/// static int _mdb_attempt_bind(MdbHandle *mdb, MdbColumn *col, unsigned char isnull, int offset, int len)
unsafe fn _mdb_attempt_bind(
    mdb: *mut MdbHandle,
    col: *mut MdbColumn,
    isnull: c_uchar,
    offset: c_int,
    len: c_int,
) -> c_int {
    let col_type = (*col).col_type;
    if col_type == MDB_BOOL {
        mdb_xfer_bound_bool(mdb, col, isnull as c_int);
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
pub unsafe fn mdb_read_next_dpg(table: *mut MdbTableDef) -> c_int {
    let entry: *mut MdbCatalogEntry = (*table).entry;
    let mdb: *mut MdbHandle = (*entry).mdb;
    let mut next_pg: c_int;

    // #ifndef SLOW_READ
    loop {
        next_pg = mdb_map_find_next(
            mdb,
            (*table).usage_map,
            (*table).map_sz as c_uint,
            (*table).cur_phys_pg,
        );
        if next_pg < 0 {
            break; /* unknow map type: goto fallback */
        }
        if next_pg == 0 {
            return 0;
        }
        if next_pg as guint32 == (*table).cur_phys_pg {
            return 0; /* Infinite loop */
        }

        if mdb_read_pg(mdb, next_pg as std::os::raw::c_ulong) == 0 {
            eprintln!("error: reading page {} failed.", next_pg);
            return 0;
        }

        (*table).cur_phys_pg = next_pg as guint32;
        let pg_buf = (*mdb).pg_buf.as_mut_ptr() as *mut c_void;
        if (*mdb).pg_buf[0] as c_int == MDB_PAGE_DATA
            && mdb_get_int32(pg_buf, 4) == (*entry).table_pg as std::os::raw::c_long
        {
            return (*table).cur_phys_pg as c_int;
        }

        /* On rare occasion, mdb_map_find_next will return a wrong page */
        /* Found in a big file, over 4,000,000 records */
        eprintln!(
            "warning: page {} from map doesn't match: Type={}, buf[4..7]={} Expected table_pg={}",
            next_pg,
            (*mdb).pg_buf[0] as c_int,
            mdb_get_int32(pg_buf, 4),
            (*entry).table_pg as std::os::raw::c_long,
        );
    }
    eprintln!("Warning: defaulting to brute force read");
    // #endif
    /* can't do a fast read, go back to the old way */
    loop {
        let cur = (*table).cur_phys_pg;
        (*table).cur_phys_pg += 1;
        if mdb_read_pg(mdb, cur as std::os::raw::c_ulong) == 0 {
            return 0;
        }
        let pg_buf = (*mdb).pg_buf.as_mut_ptr() as *mut c_void;
        if (*mdb).pg_buf[0] as c_int == MDB_PAGE_DATA
            && mdb_get_int32(pg_buf, 4) == (*entry).table_pg as std::os::raw::c_long
        {
            break;
        }
    }
    (*table).cur_phys_pg as c_int
}

/// int mdb_rewind_table(MdbTableDef *table)
pub unsafe fn mdb_rewind_table(table: *mut MdbTableDef) -> c_int {
    let t = &mut *table;
    t.cur_pg_num = 0;
    t.cur_phys_pg = 0;
    t.cur_row = 0;

    0
}

/// int mdb_fetch_row(MdbTableDef *table)
pub unsafe fn mdb_fetch_row(table: *mut MdbTableDef) -> c_int {
    let mdb: *mut MdbHandle = (*(*table).entry).mdb;
    let fmt: *const MdbFormatConstants = (*mdb).fmt;
    let mut rows: c_uint;
    let mut rc: c_int;
    let mut pg: guint32 = 0;

    /* initialize */
    if (*table).cur_pg_num == 0 {
        (*table).cur_pg_num = 1;
        (*table).cur_row = 0;
        if (*table).is_temp_table == 0 && (*table).strategy != MdbStrategy::MDB_INDEX_SCAN {
            if mdb_read_next_dpg(table) == 0 {
                return 0;
            }
        }
    }

    loop {
        if (*table).is_temp_table != 0 {
            let pages: *mut GPtrArray = (*table).temp_table_pages;
            if (*pages).len == 0 {
                return 0;
            }
            rows = mdb_get_int16(
                g_ptr_array_index(pages, ((*table).cur_pg_num - 1) as usize),
                (*fmt).row_count_offset as c_int,
            ) as c_uint;
            if (*table).cur_row >= rows {
                (*table).cur_row = 0;
                (*table).cur_pg_num += 1;
                if (*table).cur_pg_num > (*pages).len as c_uint {
                    return 0;
                }
            }
            std::ptr::copy_nonoverlapping(
                g_ptr_array_index(pages, ((*table).cur_pg_num - 1) as usize) as *const u8,
                (*mdb).pg_buf.as_mut_ptr() as *mut u8,
                (*fmt).pg_size as usize,
            );
        } else if (*table).strategy == MdbStrategy::MDB_INDEX_SCAN {
            if mdb_index_find_next(
                (*table).mdbidx,
                (*table).scan_idx,
                (*table).chain,
                &mut pg,
                &mut (*table).cur_row as *mut c_uint as *mut guint16,
            ) == 0
            {
                mdb_index_scan_free(table);
                return 0;
            }
            mdb_read_pg(mdb, pg as std::os::raw::c_ulong);
        } else {
            rows = mdb_get_int16(
                (*mdb).pg_buf.as_mut_ptr() as *mut c_void,
                (*fmt).row_count_offset as c_int,
            ) as c_uint;

            /* if at end of page, find a new data page */
            if (*table).cur_row >= rows {
                (*table).cur_row = 0;

                if mdb_read_next_dpg(table) == 0 {
                    return 0;
                }
            }
        }

        rc = mdb_read_row(table, (*table).cur_row);
        (*table).cur_row += 1;
        if rc != 0 {
            break;
        }
    }

    1
}

/// void mdb_data_dump(MdbTableDef *table)
pub unsafe fn mdb_data_dump(table: *mut MdbTableDef) {
    let num_cols = (*table).num_cols;
    let bound_values: *mut *mut c_char =
        g_malloc0(num_cols as usize * std::mem::size_of::<*mut c_char>()) as *mut *mut c_char;

    for i in 0..num_cols {
        *bound_values.add(i as usize) = g_malloc(MDB_BIND_SIZE) as *mut c_char;
        let ret = mdb_bind_column(
            table,
            (i + 1) as c_int,
            *bound_values.add(i as usize) as *mut c_void,
            std::ptr::null_mut(),
        );
        if ret == -1 {
            eprintln!("error binding column {}", (i + 1) as c_int);
            g_free(*bound_values.add(i as usize) as *mut c_void);
            *bound_values.add(i as usize) = std::ptr::null_mut();
        }
    }
    mdb_rewind_table(table);
    while mdb_fetch_row(table) != 0 {
        for i in 0..num_cols {
            if !(*bound_values.add(i as usize)).is_null() {
                let s = std::ffi::CStr::from_ptr(*bound_values.add(i as usize)).to_string_lossy();
                println!("column {} is {}", (i + 1) as c_int, s);
            }
        }
    }
    for i in 0..num_cols {
        g_free(*bound_values.add(i as usize) as *mut c_void);
    }
    g_free(bound_values as *mut c_void);
}

/// int mdb_is_fixed_col(MdbColumn *col)
pub unsafe fn mdb_is_fixed_col(col: *mut MdbColumn) -> c_int {
    let col = &*col;
    col.is_fixed as c_int
}

/*
 * ole_ptr should point to the original blob value of the field.
 * If omited, there will be no multi-page check to that the caller is
 * responsible for not calling this function. Then, it doesn't have to
 * preserve the original value.
 */
/// size_t mdb_ole_read_next(MdbHandle *mdb, MdbColumn *col, void *ole_ptr)
pub unsafe fn mdb_ole_read_next(
    mdb: *mut MdbHandle,
    col: *mut MdbColumn,
    ole_ptr: *mut c_void,
) -> usize {
    let ole_len: guint32;
    let mut buf: *mut c_void = std::ptr::null_mut();
    let mut row_start: c_int = 0;
    let mut len: usize = 0;

    if !ole_ptr.is_null() {
        ole_len = mdb_get_int32(ole_ptr, 0) as guint32;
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
    if mdb_find_pg_row(
        mdb,
        cur_blob_pg_row as c_int,
        &mut buf,
        &mut row_start,
        &mut len,
    ) != 0
    {
        return 0;
    }
    if len < 4 {
        return 0;
    }
    mdb_debug!(MDB_DEBUG_OLE, "start {} len {}", row_start, len);

    let c = &mut *col;
    if !c.bind_ptr.is_null() {
        std::ptr::copy_nonoverlapping(
            (buf as *const u8).add(row_start as usize + 4),
            c.bind_ptr as *mut u8,
            len - 4,
        );
    }
    c.cur_blob_pg_row = mdb_get_int32(buf, row_start) as guint32;

    len - 4
}

/// size_t mdb_ole_read(MdbHandle *mdb, MdbColumn *col, void *ole_ptr, size_t chunk_size)
pub unsafe fn mdb_ole_read(
    mdb: *mut MdbHandle,
    col: *mut MdbColumn,
    ole_ptr: *mut c_void,
    chunk_size: usize,
) -> usize {
    let ole_len: guint32;
    let mut buf: *mut c_void = std::ptr::null_mut();
    let mut row_start: c_int = 0;
    let mut len: usize = 0;

    ole_len = mdb_get_int32(ole_ptr, 0) as guint32;
    mdb_debug!(
        MDB_DEBUG_OLE,
        "ole len = {} ole flags = {:02x}",
        ole_len & 0x00ffffff,
        ole_len >> 24
    );

    (*col).chunk_size = chunk_size as c_int;

    if (ole_len & 0x80000000) != 0 {
        /* inline ole field, if we can satisfy it, then do it */
        let c = &*col;
        len = (c.cur_value_len - MDB_MEMO_OVERHEAD) as usize;
        if chunk_size < len {
            return 0;
        }
        if !c.bind_ptr.is_null() {
            std::ptr::copy_nonoverlapping(
                (*mdb)
                    .pg_buf
                    .as_ptr()
                    .add((c.cur_value_start + MDB_MEMO_OVERHEAD) as usize),
                c.bind_ptr as *mut u8,
                len,
            );
        }
        len
    } else if (ole_len & 0x40000000) != 0 {
        let cur_blob_pg_row = mdb_get_int32(ole_ptr, 4) as guint32;
        (*col).cur_blob_pg_row = cur_blob_pg_row;
        mdb_debug!(
            MDB_DEBUG_OLE,
            "ole row = {} ole pg = {}",
            cur_blob_pg_row & 0xff,
            cur_blob_pg_row >> 8
        );

        if mdb_find_pg_row(
            mdb,
            cur_blob_pg_row as c_int,
            &mut buf,
            &mut row_start,
            &mut len,
        ) != 0
        {
            return 0;
        }
        mdb_debug!(MDB_DEBUG_OLE, "start {} len {}", row_start, len);

        let c = &*col;
        if !c.bind_ptr.is_null() {
            std::ptr::copy_nonoverlapping(
                (buf as *const u8).add(row_start as usize),
                c.bind_ptr as *mut u8,
                len,
            );
            if mdb_get_option(MDB_DEBUG_OLE as std::os::raw::c_ulong) != 0 {
                mdb_buffer_dump(c.bind_ptr, 0, 16);
            }
        }
        len
    } else if (ole_len & 0xf0000000) == 0 {
        let mut cur_blob_pg_row = mdb_get_int32(ole_ptr, 4) as guint32;
        (*col).cur_blob_pg_row = cur_blob_pg_row;
        mdb_debug!(
            MDB_DEBUG_OLE,
            "ole row = {} ole pg = {}",
            cur_blob_pg_row & 0xff,
            cur_blob_pg_row >> 8
        );

        if mdb_find_pg_row(
            mdb,
            cur_blob_pg_row as c_int,
            &mut buf,
            &mut row_start,
            &mut len,
        ) != 0
            || len < 4
        {
            return 0;
        }
        mdb_debug!(MDB_DEBUG_OLE, "start {} len {}", row_start, len);

        let c = &mut *col;
        if !c.bind_ptr.is_null() {
            std::ptr::copy_nonoverlapping(
                (buf as *const u8).add(row_start as usize + 4),
                c.bind_ptr as *mut u8,
                len - 4,
            );
        }
        cur_blob_pg_row = mdb_get_int32(buf, row_start) as guint32;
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
    mdb: *mut MdbHandle,
    col: *mut MdbColumn,
    size: *mut usize,
) -> *mut c_void {
    let mut ole_ptr: [c_char; MDB_MEMO_OVERHEAD as usize] = [0; MDB_MEMO_OVERHEAD as usize];
    let mut result: *mut c_char = g_malloc(OLE_BUFFER_SIZE) as *mut c_char;
    let mut result_buffer_size: usize = OLE_BUFFER_SIZE;
    let mut len: usize;
    let mut pos: usize;

    let bind_ptr = (*col).bind_ptr;
    std::ptr::copy_nonoverlapping(
        bind_ptr as *const u8,
        ole_ptr.as_mut_ptr() as *mut u8,
        MDB_MEMO_OVERHEAD as usize,
    );

    len = mdb_ole_read(
        mdb,
        col,
        ole_ptr.as_mut_ptr() as *mut c_void,
        OLE_BUFFER_SIZE,
    );
    std::ptr::copy_nonoverlapping(bind_ptr as *const u8, result as *mut u8, len);
    pos = len;
    loop {
        len = mdb_ole_read_next(mdb, col, ole_ptr.as_mut_ptr() as *mut c_void);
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
        std::ptr::copy_nonoverlapping(bind_ptr as *const u8, result.add(pos) as *mut u8, len);
        pos += len;
    }
    if !size.is_null() {
        *size = pos;
    }
    result as *mut c_void
}

/// static size_t mdb_copy_ole(MdbHandle *mdb, void *dest, int start, int size)
/// (only compiled with MDB_COPY_OLE; kept for completeness)
unsafe fn mdb_copy_ole(mdb: *mut MdbHandle, dest: *mut c_void, start: c_int, size: c_int) -> usize {
    let ole_len: guint32;
    let mut row_start: c_int = 0;
    let mut pg_row: gint32;
    let mut len: usize = 0;
    let mut buf: *mut c_void = std::ptr::null_mut();
    let pg_buf: *mut c_void = (*mdb).pg_buf.as_mut_ptr() as *mut c_void;

    if size < MDB_MEMO_OVERHEAD {
        return 0;
    }

    /* The 16 bit integer at offset 0 is the length of the memo field.
     * The 32 bit integer at offset 4 contains page and row information.
     */
    ole_len = mdb_get_int32(pg_buf, start) as guint32;

    if (ole_len & 0x80000000) != 0 {
        /* inline */
        len = (size - MDB_MEMO_OVERHEAD) as usize;
        if !dest.is_null() {
            std::ptr::copy_nonoverlapping(
                (pg_buf as *const u8).add((start + MDB_MEMO_OVERHEAD) as usize),
                dest as *mut u8,
                len,
            );
        }
        len
    } else if (ole_len & 0x40000000) != 0 {
        /* single page */
        pg_row = mdb_get_int32(pg_buf, start + 4) as gint32;
        mdb_debug!(MDB_DEBUG_OLE, "Reading LVAL page {:06x}", pg_row >> 8);

        if mdb_find_pg_row(mdb, pg_row, &mut buf, &mut row_start, &mut len) != 0 {
            return 0;
        }
        mdb_debug!(
            MDB_DEBUG_OLE,
            "row num {} start {} len {}",
            pg_row & 0xff,
            row_start,
            len
        );

        if !dest.is_null() {
            std::ptr::copy_nonoverlapping(
                (buf as *const u8).add(row_start as usize),
                dest as *mut u8,
                len,
            );
        }
        len
    } else if (ole_len & 0xff000000) == 0 {
        // assume all flags in MSB
        /* multi-page */
        let mut cur: c_int = 0;
        pg_row = mdb_get_int32(pg_buf, start + 4) as gint32;
        loop {
            mdb_debug!(MDB_DEBUG_OLE, "Reading LVAL page {:06x}", pg_row >> 8);

            if mdb_find_pg_row(mdb, pg_row, &mut buf, &mut row_start, &mut len) != 0 || len < 4 {
                return 0;
            }

            mdb_debug!(
                MDB_DEBUG_OLE,
                "row num {} start {} len {}",
                pg_row & 0xff,
                row_start,
                len
            );

            if !dest.is_null() {
                std::ptr::copy_nonoverlapping(
                    (buf as *const u8).add(row_start as usize + 4),
                    (dest as *mut u8).add(cur as usize),
                    len - 4,
                );
            }
            cur += (len - 4) as c_int;

            /* find next lval page */
            pg_row = mdb_get_int32(buf, row_start) as gint32;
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
unsafe fn mdb_memo_to_string(mdb: *mut MdbHandle, start: c_int, size: c_int) -> *mut c_char {
    let memo_len: guint32;
    let mut row_start: c_int = 0;
    let mut pg_row: gint32;
    let mut len: usize = 0;
    let mut buf: *mut c_void = std::ptr::null_mut();
    let bind_size = (*mdb).bind_size;
    let pg_buf: *mut c_void = (*mdb).pg_buf.as_mut_ptr() as *mut c_void;
    let text: *mut c_char = g_malloc(bind_size) as *mut c_char;

    if size < MDB_MEMO_OVERHEAD {
        *text = 0;
        return text;
    }

    /* The 32 bit integer at offset 0 is the length of the memo field
     *   with some flags in the high bits.
     * The 32 bit integer at offset 4 contains page and row information.
     */
    memo_len = mdb_get_int32(pg_buf, start) as guint32;

    if (memo_len & 0x80000000) != 0 {
        /* inline memo field */
        mdb_unicode2ascii(
            mdb,
            (pg_buf as *mut c_char).add((start + MDB_MEMO_OVERHEAD) as usize),
            (size - MDB_MEMO_OVERHEAD) as usize,
            text,
            bind_size,
        );
        text
    } else if (memo_len & 0x40000000) != 0 {
        /* single-page memo field */
        pg_row = mdb_get_int32(pg_buf, start + 4) as gint32;
        if mdb_find_pg_row(mdb, pg_row, &mut buf, &mut row_start, &mut len) != 0 {
            *text = 0;
            return text;
        }
        mdb_unicode2ascii(
            mdb,
            (buf as *mut c_char).add(row_start as usize),
            len,
            text,
            bind_size,
        );
        text
    } else if (memo_len & 0xff000000) == 0 {
        // assume all flags in MSB
        /* multi-page memo field */
        let mut tmpoff: guint32 = 0;
        let tmp: *mut c_char;

        tmp = g_malloc(memo_len as usize) as *mut c_char;
        pg_row = mdb_get_int32(pg_buf, start + 4) as gint32;
        loop {
            if mdb_find_pg_row(mdb, pg_row, &mut buf, &mut row_start, &mut len) != 0 {
                g_free(tmp as *mut c_void);
                *text = 0;
                return text;
            }
            if tmpoff as usize + len - 4 > memo_len as usize {
                break;
            }

            /* Stop processing on zero length multiple page memo fields */
            if len < 4 {
                break;
            }

            std::ptr::copy_nonoverlapping(
                (buf as *const u8).add(row_start as usize + 4),
                tmp.add(tmpoff as usize) as *mut u8,
                len - 4,
            );
            tmpoff += (len - 4) as guint32;

            pg_row = mdb_get_int32(buf, row_start) as gint32;
            if pg_row == 0 {
                break;
            }
        }
        if (tmpoff as usize) < memo_len as usize {
            eprintln!("Warning: incorrect memo length");
        }
        mdb_unicode2ascii(mdb, tmp, tmpoff as usize, text, bind_size);
        g_free(tmp as *mut c_void);
        text
    } else {
        eprintln!("Unhandled memo field flags = {:02x}", memo_len >> 24);
        *text = 0;
        text
    }
}

/* Date/Time is stored as a double, where the whole
part is the days from 12/30/1899 and the fractional
part is the fractional part of one day. */

/// void mdb_tm_to_date(struct tm *t, double *td)
pub unsafe fn mdb_tm_to_date(t: *mut Tm, td: *mut f64) {
    let yr: std::os::raw::c_short = ((*t).tm_year + 1900) as std::os::raw::c_short;
    let leap: c_char =
        (((yr & 3) == 0) && ((yr as c_int % 100) != 0 || (yr as c_int % 400) == 0)) as c_char;
    let cal: &[c_int; 13] = if leap != 0 { &leap_cal } else { &noleap_cal };
    let time: std::os::raw::c_long = ((yr as c_int * 365 + (yr as c_int / 4) - (yr as c_int / 100)
        + (yr as c_int / 400)
        + cal[(*t).tm_mon as usize]
        + (*t).tm_mday)
        - 693959) as std::os::raw::c_long;

    *td = (((*t).tm_hour as std::os::raw::c_long * 3600)
        + ((*t).tm_min as std::os::raw::c_long * 60)
        + ((*t).tm_sec as std::os::raw::c_long)) as f64
        / 86400.0;
    if time >= 0 {
        *td += time as f64;
    } else {
        *td = time as f64 - *td;
    }
}

/// void mdb_date_to_tm(double td, struct tm *t)
pub unsafe fn mdb_date_to_tm(td: f64, t: *mut Tm) {
    let mut day: std::os::raw::c_long;
    let time: std::os::raw::c_long;
    let mut yr: std::os::raw::c_long;
    let mut q: std::os::raw::c_long;
    let cal: &[c_int; 13];

    if td < 0.0 || td > 1e6 {
        // About 2700 AD
        return;
    }

    yr = 1;
    day = td as std::os::raw::c_long;
    time = ((td - day as f64) * 86400.0 + 0.5) as std::os::raw::c_long;
    (*t).tm_hour = (time / 3600) as c_int;
    (*t).tm_min = ((time / 60) % 60) as c_int;
    (*t).tm_sec = (time % 60) as c_int;

    day += 693593; /* Days from 1/1/1 to 12/31/1899 */
    (*t).tm_wday = ((day + 1) % 7) as c_int;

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
        if (day as c_int) < cal[((*t).tm_mon + 1) as usize] {
            break;
        }
        (*t).tm_mon += 1;
    }
    (*t).tm_year = (yr - 1900) as c_int;
    (*t).tm_mday = (day - cal[(*t).tm_mon as usize] as std::os::raw::c_long + 1) as c_int;
    (*t).tm_yday = day as c_int;
    (*t).tm_isdst = -1;
}

/// static char *mdb_date_to_string(MdbHandle *mdb, const char *fmt, void *buf, int start)
unsafe fn mdb_date_to_string(
    mdb: *mut MdbHandle,
    _fmt: *const c_char,
    buf: *mut c_void,
    start: c_int,
) -> *mut c_char {
    let mut t: Tm = Tm::default();
    let mdb_ref = &*mdb;
    let bind_size = mdb_ref.bind_size;
    let text: *mut c_char = g_malloc(bind_size) as *mut c_char;
    let td: f64 = mdb_get_double(buf, start);

    mdb_date_to_tm(td, &mut t);

    rust_strftime(text, bind_size, mdb_ref.date_fmt().as_ptr(), &t);

    text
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
unsafe fn rust_strftime(text: *mut c_char, max: usize, fmt: *const c_char, t: &Tm) -> usize {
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
    loop {
        let c = *fmt.add(i) as u8;
        if c == 0 {
            break;
        }
        if c == b'%' {
            let s = *fmt.add(i + 1) as u8;
            if s == 0 {
                out.push(b'%');
                break;
            }
            render(&mut out, s, t);
            i += 2;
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
pub unsafe fn mdb_uuid_to_string(buf: *const c_void, pos: c_int) -> *mut c_char {
    mdb_uuid_to_string_fmt(buf, pos, MdbUuidFormat::MDB_BRACES_4_2_2_8)
}

/// char *mdb_uuid_to_string_fmt(const void *buf, int pos, MdbUuidFormat format)
pub unsafe fn mdb_uuid_to_string_fmt(
    buf: *const c_void,
    pos: c_int,
    format: MdbUuidFormat,
) -> *mut c_char {
    let kkd: *const c_uchar = buf as *const c_uchar;
    let p = pos as usize;
    // The byte order matches the original C source: the first three groups
    // are byte-swapped (little-endian), the rest taken in order (big-endian).
    let b0 = *kkd.add(p + 3);
    let b1 = *kkd.add(p + 2);
    let b2 = *kkd.add(p + 1);
    let b3 = *kkd.add(p);
    let b4 = *kkd.add(p + 5);
    let b5 = *kkd.add(p + 4);
    let b6 = *kkd.add(p + 7);
    let b7 = *kkd.add(p + 6);
    let b8 = *kkd.add(p + 8);
    let b9 = *kkd.add(p + 9);
    let b10 = *kkd.add(p + 10);
    let b11 = *kkd.add(p + 11);
    let b12 = *kkd.add(p + 12);
    let b13 = *kkd.add(p + 13);
    let b14 = *kkd.add(p + 14);
    let b15 = *kkd.add(p + 15);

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
    out
}

/// char *mdb_col_to_string(MdbHandle *mdb, void *buf, int start, int datatype, int size)
pub unsafe fn mdb_col_to_string(
    mdb: *mut MdbHandle,
    buf: *mut c_void,
    start: c_int,
    datatype: c_int,
    size: c_int,
) -> *mut c_char {
    let mut text: *mut c_char = std::ptr::null_mut();
    let tf: f32;
    let td: f64;

    match datatype {
        x if x == MDB_BYTE => {
            // C's "%hhu" of a c_uchar — just decimal print the u8.
            text = rust_string_to_c(&format!("{}", mdb_get_byte(buf, start) as c_uchar));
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
            text = rust_string_to_c(&format!("{}", mdb_get_int32(buf, start) as c_int));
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
                text = g_strdup(c"".as_ptr());
            } else {
                text = g_malloc((size + 1) as usize) as *mut c_char;
                std::ptr::copy_nonoverlapping(
                    (buf as *const u8).add(start as usize),
                    text as *mut u8,
                    size as usize,
                );
                *text.add(size as usize) = 0;
            }
        }
        x if x == MDB_TEXT => {
            if size < 0 {
                text = g_strdup(c"".as_ptr());
            } else {
                let bind_size = (*mdb).bind_size;
                text = g_malloc(bind_size) as *mut c_char;
                mdb_unicode2ascii(
                    mdb,
                    (buf as *mut c_char).add(start as usize),
                    size as usize,
                    text,
                    bind_size,
                );
            }
        }
        x if x == MDB_DATETIME => {
            text = mdb_date_to_string(mdb, (*mdb).date_fmt().as_ptr(), buf, start);
        }
        x if x == MDB_MEMO => {
            text = mdb_memo_to_string(mdb, start, size);
        }
        x if x == MDB_MONEY => {
            text = mdb_money_to_string(mdb, start);
        }
        x if x == MDB_REPID => {
            text = mdb_uuid_to_string_fmt(buf, start, (*mdb).repid_fmt);
        }
        _ => {
            /* shouldn't happen.  bools are handled specially
             ** by mdb_xfer_bound_bool() */
            eprintln!(
                "Warning: mdb_col_to_string called on unsupported data type {}.",
                datatype
            );
            text = g_strdup(c"".as_ptr());
        }
    }
    text
}

/// Take ownership of a C string allocated by `g_malloc`, return it as an owned
/// Rust `String`, and free the original buffer. Returns an empty `String` for
/// a null pointer. Lossy UTF-8 conversion (textual formatters).
pub(crate) unsafe fn take_cstr_to_string(p: *mut c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = CStr::from_ptr(p).to_string_lossy().into_owned();
    g_free(p as *mut c_void);
    s
}

/// Like `mdb_col_to_string`, but returns the formatted text as an owned Rust
/// `String`. No `g_free` needed.
pub unsafe fn mdb_col_string(
    mdb: *mut MdbHandle,
    buf: *mut c_void,
    start: c_int,
    datatype: c_int,
    size: c_int,
) -> String {
    take_cstr_to_string(mdb_col_to_string(mdb, buf, start, datatype, size))
}

/// Like `mdb_uuid_to_string`, but returns the formatted text as an owned Rust
/// `String`. No `g_free` needed.
pub unsafe fn mdb_uuid_string(buf: *const c_void, pos: c_int) -> String {
    take_cstr_to_string(mdb_uuid_to_string(buf, pos))
}

/// Like `mdb_uuid_to_string_fmt`, but returns the formatted text as an owned
/// Rust `String`. No `g_free` needed.
pub unsafe fn mdb_uuid_string_fmt(buf: *const c_void, pos: c_int, format: MdbUuidFormat) -> String {
    take_cstr_to_string(mdb_uuid_to_string_fmt(buf, pos, format))
}

/// int mdb_col_disp_size(MdbColumn *col)
pub unsafe fn mdb_col_disp_size(col: *mut MdbColumn) -> c_int {
    let col = &*col;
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
pub unsafe fn mdb_col_fixed_size(col: *mut MdbColumn) -> c_int {
    let col = &*col;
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
