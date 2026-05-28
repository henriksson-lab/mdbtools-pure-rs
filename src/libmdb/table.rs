//! Translation of `src/libmdb/table.c`

use std::ffi::CStr;
use std::io::Write;
use std::os::raw::{c_char, c_int, c_void};
use std::ptr;
use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::{mdb_read_pg, mdb_get_byte, mdb_get_int16, mdb_get_int32};
use crate::libmdb::data::mdb_find_pg_row;
use crate::libmdb::index::{mdb_read_indices, mdb_free_indices, mdb_index_dump};
use crate::libmdb::iconv::mdb_unicode2ascii;
use crate::libmdb::options::{mdb_get_option, mdb_debug};
use crate::libmdb::dump::mdb_buffer_dump;
use crate::libmdb::backend::mdb_get_colbacktype_string;
use crate::libmdb::props::mdb_dump_props;
use crate::libmdb::catalog::mdb_read_catalog;

/* ------------------------------------------------------------------ */
/* local helpers (built on top of fakeglib / std)                     */
/* ------------------------------------------------------------------ */
unsafe fn g_memdup2(src: *const c_void, len: usize) -> *mut c_void {
    g_memdup(src, len)
}

/// `strcasecmp(s1, s2)` — case-insensitive ASCII compare.
unsafe fn ascii_strcasecmp(s1: *const c_char, s2: *const c_char) -> c_int {
    let mut a = s1 as *const u8;
    let mut b = s2 as *const u8;
    loop {
        let ca = (*a).to_ascii_lowercase();
        let cb = (*b).to_ascii_lowercase();
        if ca != cb {
            return ca as c_int - cb as c_int;
        }
        if ca == 0 {
            return 0;
        }
        a = a.add(1);
        b = b.add(1);
    }
}

/// `strcmp` for NUL-terminated C strings.
unsafe fn cstr_eq(a: *const c_char, b: *const c_char) -> bool {
    let mut p = a as *const u8;
    let mut q = b as *const u8;
    loop {
        if *p != *q {
            return false;
        }
        if *p == 0 {
            return true;
        }
        p = p.add(1);
        q = q.add(1);
    }
}

/// `snprintf(dst, dst_len, "%s", src)` — copy C-string `src` into the
/// fixed-size buffer with NUL termination.
unsafe fn copy_cstr_into(dst: *mut c_char, dst_len: usize, src: *const c_char) {
    if dst_len == 0 || dst.is_null() {
        return;
    }
    let n = if src.is_null() {
        0
    } else {
        let mut k = 0usize;
        while k + 1 < dst_len && *src.add(k) != 0 {
            *dst.add(k) = *src.add(k);
            k += 1;
        }
        k
    };
    *dst.add(n) = 0;
}

/// IS_JET3(mdb) macro
#[inline]
unsafe fn is_jet3(mdb: *mut MdbHandle) -> bool {
    (*(*mdb).f).jet_version == MDB_VER_JET3 as guint32
}

/// static gint mdb_col_comparer(MdbColumn **a, MdbColumn **b)
///
/// Signature adjusted to the C `GCompareFunc` ABI (`qsort` passes pointers to
/// the array elements, i.e. `MdbColumn**`).
unsafe extern "C" fn mdb_col_comparer(a: gconstpointer, b: gconstpointer) -> c_int {
    let a = a as *const *const MdbColumn;
    let b = b as *const *const MdbColumn;
    if (**a).col_num > (**b).col_num {
        1
    } else if (**a).col_num < (**b).col_num {
        -1
    } else {
        0
    }
}

/// MdbTableDef *mdb_alloc_tabledef(MdbCatalogEntry *entry)
pub unsafe fn mdb_alloc_tabledef(entry: *mut MdbCatalogEntry) -> *mut MdbTableDef {
    let table = g_malloc0(std::mem::size_of::<MdbTableDef>()) as *mut MdbTableDef;
    let t = &mut *table;
    t.entry = entry;
    let entry_ref = &*entry;
    copy_cstr_into(
        t.name.as_mut_ptr(),
        std::mem::size_of_val(&t.name),
        entry_ref.object_name.as_ptr(),
    );

    table
}

/// void mdb_free_tabledef(MdbTableDef *table)
pub unsafe fn mdb_free_tabledef(table: *mut MdbTableDef) {
    if table.is_null() {
        return;
    }
    {
        let t = &mut *table;
        if t.is_temp_table != 0 {
            /* Temp table pages are being stored in memory */
            for i in 0..(*t.temp_table_pages).len {
                g_free(g_ptr_array_index(t.temp_table_pages, i as usize));
            }
            g_ptr_array_free(t.temp_table_pages, TRUE);
            /* Temp tables use dummy entries */
            g_free(t.entry as *mut c_void);
        }
        mdb_free_columns(t.columns);
        mdb_free_indices(t.indices);
        g_free(t.usage_map as *mut c_void);
        g_free(t.free_usage_map as *mut c_void);
    }
    g_free(table as *mut c_void);
}

/// MdbTableDef *mdb_read_table(MdbCatalogEntry *entry)
pub unsafe fn mdb_read_table(entry: *mut MdbCatalogEntry) -> *mut MdbTableDef {
    let table: *mut MdbTableDef;
    let entry_ref = &*entry;
    let mdb: *mut MdbHandle = entry_ref.mdb;
    let fmt: *const MdbFormatConstants = (*mdb).fmt;
    let mut row_start: c_int = 0;
    let mut pg_row: c_int;
    let mut buf: *mut c_void = ptr::null_mut();
    let pg_buf: *mut c_void = (*mdb).pg_buf.as_mut_ptr() as *mut c_void;

    if mdb_read_pg(mdb, entry_ref.table_pg) == 0 {
        eprintln!("mdb_read_table: Unable to read page {}", entry_ref.table_pg);
        return ptr::null_mut();
    }
    if mdb_get_byte(pg_buf, 0) != 0x02u8 {
        eprintln!(
            "mdb_read_table: Page {} [size={}] is not a valid table definition page (First byte = 0x{:02X}, expected 0x02)",
            entry_ref.table_pg,
            (*fmt).pg_size as c_int,
            mdb_get_byte(pg_buf, 0) as c_int,
        );
        return ptr::null_mut();
    }
    table = mdb_alloc_tabledef(entry);

    mdb_get_int16(pg_buf, 8); /* len */

    /* Note that num_rows may be zero if the database was improperly closed.
     * See https://github.com/mdbtools/mdbtools/issues/120 for discussion. */
    {
        let t = &mut *table;
        t.num_rows =
            mdb_get_int32(pg_buf, (*fmt).tab_num_rows_offset as c_int) as std::os::raw::c_uint;
        t.num_var_cols =
            mdb_get_int16(pg_buf, (*fmt).tab_num_cols_offset as c_int - 2) as std::os::raw::c_uint;
        t.num_cols =
            mdb_get_int16(pg_buf, (*fmt).tab_num_cols_offset as c_int) as std::os::raw::c_uint;
        t.num_idxs =
            mdb_get_int32(pg_buf, (*fmt).tab_num_idxs_offset as c_int) as std::os::raw::c_uint;
        t.num_real_idxs =
            mdb_get_int32(pg_buf, (*fmt).tab_num_ridxs_offset as c_int) as std::os::raw::c_uint;
    }

    /* grab a copy of the usage map */
    pg_row = mdb_get_int32(pg_buf, (*fmt).tab_usage_map_offset as c_int) as c_int;
    if mdb_find_pg_row(
        mdb,
        pg_row,
        ptr::addr_of_mut!(buf),
        ptr::addr_of_mut!(row_start),
        ptr::addr_of_mut!((*table).map_sz),
    ) != 0
    {
        eprintln!("mdb_read_table: Unable to find page row {}", pg_row);
        mdb_free_tabledef(table);
        return ptr::null_mut();
    }
    /* First byte of usage_map is the map-type and must always be present */
    if (*table).map_sz < 1 {
        eprintln!("mdb_read_table: invalid map-size: {}", (*table).map_sz);
        mdb_free_tabledef(table);
        return ptr::null_mut();
    }
    {
        let t = &mut *table;
        t.usage_map = g_memdup2(
            (buf as *mut c_char).add(row_start as usize) as *const c_void,
            t.map_sz,
        ) as *mut std::os::raw::c_uchar;
        if mdb_get_option(MDB_DEBUG_USAGE as std::os::raw::c_ulong) != 0 {
            let stdout = std::io::stdout();
            let mut lock = stdout.lock();
            mdb_buffer_dump(&mut lock, buf, row_start as std::os::raw::c_long, t.map_sz);
        }
        mdb_debug(
            MDB_DEBUG_USAGE,
            c"usage map found on page %ld row %d start %d len %d".as_ptr() as *mut c_char,
            &[
                (pg_row >> 8) as *const c_void,
                (pg_row & 0xff) as *const c_void,
                row_start as *const c_void,
                t.map_sz as *const c_void,
            ],
        );
    }

    /* grab a copy of the free space page map */
    pg_row = mdb_get_int32(pg_buf, (*fmt).tab_free_map_offset as c_int) as c_int;
    if mdb_find_pg_row(
        mdb,
        pg_row,
        ptr::addr_of_mut!(buf),
        ptr::addr_of_mut!(row_start),
        ptr::addr_of_mut!((*table).freemap_sz),
    ) != 0
    {
        eprintln!("mdb_read_table: Unable to find page row {}", pg_row);
        mdb_free_tabledef(table);
        return ptr::null_mut();
    }
    {
        let t = &mut *table;
        t.free_usage_map = g_memdup2(
            (buf as *mut c_char).add(row_start as usize) as *const c_void,
            t.freemap_sz,
        ) as *mut std::os::raw::c_uchar;
        mdb_debug(
            MDB_DEBUG_USAGE,
            c"free map found on page %ld row %d start %d len %d\n".as_ptr() as *mut c_char,
            &[
                (pg_row >> 8) as *const c_void,
                (pg_row & 0xff) as *const c_void,
                row_start as *const c_void,
                t.freemap_sz as *const c_void,
            ],
        );

        t.first_data_pg =
            mdb_get_int16(pg_buf, (*fmt).tab_first_dpg_offset as c_int) as guint32;

        if !entry_ref.props.is_null() {
            for i in 0..(*entry_ref.props).len {
                let props = g_ptr_array_index(entry_ref.props, i as usize) as *mut MdbProperties;
                if (*props).name.is_null() {
                    t.props = props;
                }
            }
        }
    }

    table
}

/// MdbTableDef *mdb_read_table_by_name(MdbHandle *mdb, gchar *table_name, int obj_type)
pub unsafe fn mdb_read_table_by_name(mdb: *mut MdbHandle, table_name: *mut gchar, obj_type: c_int) -> *mut MdbTableDef {
    mdb_read_catalog(mdb, obj_type);

    let mdb_ref = &*mdb;
    for i in 0..mdb_ref.num_catalog {
        let entry = g_ptr_array_index(mdb_ref.catalog, i as usize) as *mut MdbCatalogEntry;
        if ascii_strcasecmp((*entry).object_name.as_ptr(), table_name) == 0 {
            return mdb_read_table(entry);
        }
    }

    ptr::null_mut()
}

/// guint32 read_pg_if_32(MdbHandle *mdb, int *cur_pos)
pub unsafe fn read_pg_if_32(mdb: *mut MdbHandle, cur_pos: *mut c_int) -> guint32 {
    let mut c: [c_char; 4] = [0; 4];

    read_pg_if_n(mdb, c.as_mut_ptr() as *mut c_void, cur_pos, 4);
    mdb_get_int32(c.as_mut_ptr() as *mut c_void, 0) as guint32
}

/// guint16 read_pg_if_16(MdbHandle *mdb, int *cur_pos)
pub unsafe fn read_pg_if_16(mdb: *mut MdbHandle, cur_pos: *mut c_int) -> guint16 {
    let mut c: [c_char; 2] = [0; 2];

    read_pg_if_n(mdb, c.as_mut_ptr() as *mut c_void, cur_pos, 2);
    mdb_get_int16(c.as_mut_ptr() as *mut c_void, 0) as guint16
}

/// guint8 read_pg_if_8(MdbHandle *mdb, int *cur_pos)
pub unsafe fn read_pg_if_8(mdb: *mut MdbHandle, cur_pos: *mut c_int) -> guint8 {
    let mut c: guint8 = 0;

    read_pg_if_n(mdb, ptr::addr_of_mut!(c) as *mut c_void, cur_pos, 1);
    c
}

/*
 * Read data into a buffer, advancing pages and setting the
 * page cursor as needed.  In the case that buf in NULL, pages
 * are still advanced and the page cursor is still updated.
 */
/// void *read_pg_if_n(MdbHandle *mdb, void *buf, int *cur_pos, size_t len)
pub unsafe fn read_pg_if_n(mdb: *mut MdbHandle, buf: *mut c_void, cur_pos: *mut c_int, mut len: usize) -> *mut c_void {
    let mut _buf = buf as *mut c_char;
    let _end = if !buf.is_null() {
        (buf as *mut c_char).add(len)
    } else {
        ptr::null_mut()
    };

    if *cur_pos < 0 {
        return ptr::null_mut();
    }

    /* Advance to page which contains the first byte */
    while *cur_pos as isize >= (*(*mdb).fmt).pg_size {
        if mdb_read_pg(mdb, mdb_get_int32((*mdb).pg_buf.as_mut_ptr() as *mut c_void, 4) as std::os::raw::c_ulong) == 0 {
            return ptr::null_mut();
        }
        *cur_pos -= ((*(*mdb).fmt).pg_size - 8) as c_int;
    }
    /* Copy pages into buffer */
    while *cur_pos as usize + len >= (*(*mdb).fmt).pg_size as usize {
        let piece_len = (*(*mdb).fmt).pg_size as usize - *cur_pos as usize;
        if !_buf.is_null() {
            if _buf.add(piece_len) > _end {
                return ptr::null_mut();
            }
            std::ptr::copy_nonoverlapping(
                (*mdb).pg_buf.as_ptr().add(*cur_pos as usize),
                _buf as *mut u8,
                piece_len,
            );
            _buf = _buf.add(piece_len);
        }
        len -= piece_len;
        if mdb_read_pg(mdb, mdb_get_int32((*mdb).pg_buf.as_mut_ptr() as *mut c_void, 4) as std::os::raw::c_ulong) == 0 {
            return ptr::null_mut();
        }
        *cur_pos = 8;
    }
    /* Copy into buffer from final page */
    if len != 0 && !_buf.is_null() {
        if _buf.add(len) > _end {
            return ptr::null_mut();
        }
        std::ptr::copy_nonoverlapping(
            (*mdb).pg_buf.as_ptr().add(*cur_pos as usize),
            _buf as *mut u8,
            len,
        );
    }
    *cur_pos += len as c_int;
    _buf as *mut c_void
}

/// void mdb_append_column(GPtrArray *columns, MdbColumn *in_col)
pub unsafe fn mdb_append_column(columns: *mut GPtrArray, in_col: *mut MdbColumn) {
    g_ptr_array_add(columns, g_memdup2(in_col as *const c_void, std::mem::size_of::<MdbColumn>()));
}

/// void mdb_free_columns(GPtrArray *columns)
pub unsafe fn mdb_free_columns(columns: *mut GPtrArray) {
    if columns.is_null() {
        return;
    }
    let n = (*columns).len;
    for i in 0..n {
        let col = g_ptr_array_index(columns, i as usize) as *mut MdbColumn;
        let c = &mut *col;
        if !c.sargs.is_null() {
            for j in 0..(*c.sargs).len {
                g_free(g_ptr_array_index(c.sargs, j as usize));
            }
            g_ptr_array_free(c.sargs, TRUE);
        }
        g_free(col as *mut c_void);
    }
    g_ptr_array_free(columns, TRUE);
}

/// GPtrArray *mdb_read_columns(MdbTableDef *table)
pub unsafe fn mdb_read_columns(table: *mut MdbTableDef) -> *mut GPtrArray {
    let mdb: *mut MdbHandle = (*(*table).entry).mdb;
    let fmt: &MdbFormatConstants = &*(*mdb).fmt;
    let mut pcol: *mut MdbColumn;
    let col: *mut std::os::raw::c_uchar;
    let mut cur_pos: c_int;
    let mut name_sz: usize;

    (*table).columns = g_ptr_array_new();

    col = g_malloc(fmt.tab_col_entry_size as usize) as *mut std::os::raw::c_uchar;

    cur_pos = fmt.tab_cols_start_offset as c_int
        + ((*table).num_real_idxs as c_int * fmt.tab_ridx_entry_size as c_int);

    /* new code based on patch submitted by Tim Nelson 2000.09.27 */

    /*
    ** column attributes
    */
    for _i in 0..(*table).num_cols {
        if read_pg_if_n(mdb, col as *mut c_void, ptr::addr_of_mut!(cur_pos), fmt.tab_col_entry_size as usize).is_null() {
            g_free(col as *mut c_void);
            mdb_free_columns((*table).columns);
            (*table).columns = ptr::null_mut();
            return (*table).columns;
        }
        pcol = g_malloc0(std::mem::size_of::<MdbColumn>()) as *mut MdbColumn;
        {
            let pc = &mut *pcol;
            pc.table = table;

            pc.col_type = *col.add(0) as c_int;

            // col_num_offset == 1 or 5
            pc.col_num = *col.add(fmt.col_num_offset as usize) as c_int;

            //fprintf(stdout,"----- column %d -----\n",pcol->col_num);
            // col_var == 3 or 7
            pc.var_col_num =
                mdb_get_int16(col as *mut c_void, fmt.tab_col_offset_var as c_int) as std::os::raw::c_uint;
            //fprintf(stdout,"var column pos %d\n",pcol->var_col_num);

            // col_var == 5 or 9
            pc.row_col_num =
                mdb_get_int16(col as *mut c_void, fmt.tab_row_col_num_offset as c_int);
            //fprintf(stdout,"row column num %d\n",pcol->row_col_num);

            if pc.col_type == MDB_NUMERIC
                || pc.col_type == MDB_MONEY
                || pc.col_type == MDB_FLOAT
                || pc.col_type == MDB_DOUBLE
            {
                pc.col_scale = *col.add(fmt.col_scale_offset as usize) as c_int;
                pc.col_prec = *col.add(fmt.col_prec_offset as usize) as c_int;
            }

            // col_flags_offset == 13 or 15
            let flags = *col.add(fmt.col_flags_offset as usize);
            pc.is_fixed = if flags & 0x01 != 0 { 1 } else { 0 };
            pc.is_long_auto = if flags & 0x04 != 0 { 1 } else { 0 };
            pc.is_uuid_auto = if flags & 0x40 != 0 { 1 } else { 0 };

            // tab_col_offset_fixed == 14 or 21
            pc.fixed_offset =
                mdb_get_int16(col as *mut c_void, fmt.tab_col_offset_fixed as c_int);
            //fprintf(stdout,"fixed column offset %d\n",pcol->fixed_offset);
            //fprintf(stdout,"col type %s\n",pcol->is_fixed ? "fixed" : "variable");

            if pc.col_type != MDB_BOOL {
                // col_size_offset == 16 or 23
                pc.col_size = mdb_get_int16(col as *mut c_void, fmt.col_size_offset as c_int);
            } else {
                pc.col_size = 0;
            }
        }

        g_ptr_array_add((*table).columns, pcol as *mut c_void);
    }

    g_free(col as *mut c_void);

    /*
    ** column names - ordered the same as the column attributes table
    */
    for i in 0..(*table).num_cols {
        pcol = g_ptr_array_index((*table).columns, i as usize) as *mut MdbColumn;

        if is_jet3(mdb) {
            name_sz = read_pg_if_8(mdb, ptr::addr_of_mut!(cur_pos)) as usize;
        } else {
            name_sz = read_pg_if_16(mdb, ptr::addr_of_mut!(cur_pos)) as usize;
        }
        let tmp_buf = g_malloc(name_sz) as *mut c_char;
        if !read_pg_if_n(mdb, tmp_buf as *mut c_void, ptr::addr_of_mut!(cur_pos), name_sz).is_null() {
            let pc = &mut *pcol;
            mdb_unicode2ascii(
                mdb,
                tmp_buf,
                name_sz,
                pc.name.as_mut_ptr(),
                std::mem::size_of_val(&pc.name),
            );
        }
        g_free(tmp_buf as *mut c_void);
    }

    /* Sort the columns by col_num */
    g_ptr_array_sort((*table).columns, Some(mdb_col_comparer));

    let allprops = (*(*table).entry).props;
    if !allprops.is_null() {
        for i in 0..(*table).num_cols {
            pcol = g_ptr_array_index((*table).columns, i as usize) as *mut MdbColumn;
            let pc = &mut *pcol;
            for j in 0..(*allprops).len {
                let props = g_ptr_array_index(allprops, j as usize) as *mut MdbProperties;
                if !(*props).name.is_null() && cstr_eq((*props).name, pc.name.as_ptr()) {
                    pc.props = props;
                    break;
                }
            }
        }
    }
    (*table).index_start = cur_pos;
    (*table).columns
}

/// void mdb_table_dump(MdbCatalogEntry *entry, FILE *outfile)
///
/// (The original C wrote unconditionally to `stdout`; the Rust port takes any
///  `std::io::Write` for testability.)
pub unsafe fn mdb_table_dump(entry: *mut MdbCatalogEntry, outfile: &mut dyn Write) {
    let table: *mut MdbTableDef;
    let mut col: *mut MdbColumn;
    let mut coln: c_int;
    let mut idx: *mut MdbIndex;
    let mut pgnum: guint32;

    table = mdb_read_table(entry);
    if table.is_null() {
        return;
    }

    let entry_ref = &*entry;
    let _ = writeln!(outfile, "definition page     = {}", entry_ref.table_pg);
    {
        let t = &*table;
        let _ = writeln!(outfile, "number of datarows  = {}", t.num_rows);
        let _ = writeln!(outfile, "number of columns   = {}", t.num_cols);
        let _ = writeln!(outfile, "number of indices   = {}", t.num_real_idxs);

        if !t.props.is_null() {
            mdb_dump_props(t.props, outfile, 0);
        }
    }
    mdb_read_columns(table);
    mdb_read_indices(table);

    let t = &*table;
    for i in 0..t.num_cols {
        col = g_ptr_array_index(t.columns, i as usize) as *mut MdbColumn;
        let c = &*col;

        let name_s = CStr::from_ptr(c.name.as_ptr()).to_string_lossy();
        let type_p = mdb_get_colbacktype_string(col);
        let type_s = if type_p.is_null() {
            std::borrow::Cow::Borrowed("")
        } else {
            CStr::from_ptr(type_p).to_string_lossy()
        };
        let _ = writeln!(
            outfile,
            "column {} Name: {:<20} Type: {}({})",
            i, name_s, type_s, c.col_size,
        );
        if !c.props.is_null() {
            mdb_dump_props(c.props, outfile, 0);
        }
    }

    for i in 0..t.num_idxs {
        idx = g_ptr_array_index(t.indices, i as usize) as *mut MdbIndex;
        mdb_index_dump(table, idx);
    }
    if !t.usage_map.is_null() {
        let _ = writeln!(outfile, "pages reserved by this object");
        let _ = writeln!(outfile, "usage map pg {}", t.map_base_pg);
        let _ = writeln!(outfile, "free map pg {}", t.freemap_base_pg);
        pgnum = mdb_get_int32(t.usage_map as *mut c_void, 1) as guint32;
        /* the first 5 bytes of the usage map mean something */
        coln = 0;
        let mut i = 5usize;
        while i < t.map_sz {
            for bitn in 0..8u32 {
                if *t.usage_map.add(i) & (1 << bitn) != 0 {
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
pub unsafe fn mdb_is_user_table(entry: *mut MdbCatalogEntry) -> c_int {
    let e = &*entry;
    (e.object_type == MDB_TABLE && (e.flags & 0x80000002u32 as c_int) == 0) as c_int
}

/// int mdb_is_system_table(MdbCatalogEntry *entry)
pub unsafe fn mdb_is_system_table(entry: *mut MdbCatalogEntry) -> c_int {
    let e = &*entry;
    (e.object_type == MDB_TABLE && (e.flags & 0x80000002u32 as c_int) != 0) as c_int
}

/// const char *mdb_table_get_prop(const MdbTableDef *table, const gchar *key)
pub unsafe fn mdb_table_get_prop(table: *const MdbTableDef, key: *const gchar) -> *const c_char {
    let t = &*table;
    if t.props.is_null() {
        return ptr::null();
    }
    g_hash_table_lookup((*t.props).hash, key as *const c_void) as *const c_char
}

/// const char *mdb_col_get_prop(const MdbColumn *col, const gchar *key)
pub unsafe fn mdb_col_get_prop(col: *const MdbColumn, key: *const gchar) -> *const c_char {
    let c = &*col;
    if c.props.is_null() {
        return ptr::null();
    }
    g_hash_table_lookup((*c.props).hash, key as *const c_void) as *const c_char
}

/// int mdb_col_is_shortdate(const MdbColumn *col)
pub unsafe fn mdb_col_is_shortdate(col: *const MdbColumn) -> c_int {
    let format = mdb_col_get_prop(col, c"Format".as_ptr());
    (!format.is_null() && cstr_eq(format, c"Short Date".as_ptr())) as c_int
}
