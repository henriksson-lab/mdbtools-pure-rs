use crate::libmdb::data::mdb_find_row;
use crate::libmdb::dump::mdb_buffer_dump_stdout as mdb_buffer_dump;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::{
    mdb_clone_handle, mdb_get_byte, mdb_get_int16, mdb_get_int32_msb, mdb_read_pg,
};
use crate::libmdb::index::{
    mdb_index_find_next_on_page, mdb_index_find_row, mdb_index_pack_bitmap, mdb_index_page_reset,
    mdb_index_swap_n,
};
use crate::libmdb::map::mdb_map_find_next_freepage;
use crate::libmdb::options::mdb_get_option;
use crate::libmdb::rc4::mdbi_rc4;
use crate::mdb_debug;
use crate::mdbtools::*;
use std::os::raw::{c_char, c_int, c_uchar, c_uint, c_void};

/// IS_JET3(mdb) macro
///
/// Takes a safe `&MdbHandle`. The inner `(*mdb).f` is still a raw `*mut MdbFile`
/// (a `#[repr(C)]` field), so we deref it inside `unsafe`. Caller passes
/// `is_jet3(&*mdb)` from an `unsafe` context where `mdb` is known valid.
#[inline]
unsafe fn is_jet3(mdb: &MdbHandle) -> bool {
    (*mdb.f).jet_version == MDB_VER_JET3 as guint32
}

/// void mdb_put_int16(void *buf, guint32 offset, guint32 value)
pub unsafe fn mdb_put_int16(buf: *mut c_void, offset: guint32, value: guint32) {
    let u8_buf = (buf as *mut c_uchar).add(offset as usize);
    *u8_buf.add(0) = (value & 0xFF) as c_uchar;
    *u8_buf.add(1) = ((value >> 8) & 0xFF) as c_uchar;
}

/// void _mdb_put_int16(void *buf, guint32 offset, guint32 value)
pub unsafe fn _mdb_put_int16(buf: *mut c_void, offset: guint32, value: guint32) {
    mdb_put_int16(buf, offset, value);
}

/// void mdb_put_int32(void *buf, guint32 offset, guint32 value)
pub unsafe fn mdb_put_int32(buf: *mut c_void, offset: guint32, value: guint32) {
    let u8_buf = (buf as *mut c_uchar).add(offset as usize);
    *u8_buf.add(0) = (value & 0xFF) as c_uchar;
    *u8_buf.add(1) = ((value >> 8) & 0xFF) as c_uchar;
    *u8_buf.add(2) = ((value >> 16) & 0xFF) as c_uchar;
    *u8_buf.add(3) = ((value >> 24) & 0xFF) as c_uchar;
}

/// void _mdb_put_int32(void *buf, guint32 offset, guint32 value)
pub unsafe fn _mdb_put_int32(buf: *mut c_void, offset: guint32, value: guint32) {
    mdb_put_int32(buf, offset, value);
}

/// void mdb_put_int32_msb(void *buf, guint32 offset, guint32 value)
pub unsafe fn mdb_put_int32_msb(buf: *mut c_void, offset: guint32, value: guint32) {
    let u8_buf = (buf as *mut c_uchar).add(offset as usize);
    *u8_buf.add(3) = (value & 0xFF) as c_uchar;
    *u8_buf.add(2) = ((value >> 8) & 0xFF) as c_uchar;
    *u8_buf.add(1) = ((value >> 16) & 0xFF) as c_uchar;
    *u8_buf.add(0) = ((value >> 24) & 0xFF) as c_uchar;
}

/// void _mdb_put_int32_mdb(void *buf, guint32 offset, guint32 value)
pub unsafe fn _mdb_put_int32_mdb(buf: *mut c_void, offset: guint32, value: guint32) {
    mdb_put_int32_msb(buf, offset, value);
}

/// ssize_t mdb_write_pg(MdbHandle *mdb, unsigned long pg)
pub unsafe fn mdb_write_pg(mdb: *mut MdbHandle, pg: std::os::raw::c_ulong) -> isize {
    use std::io::{Seek, SeekFrom, Write};

    // Bind-once: pull commonly-used fields out of `mdb`. We don't keep a `&mut
    // MdbHandle` around the whole body because we also need a `&mut MdbStream`
    // borrow from `mdb.f.stream`, which would alias.
    let pg_size = (*(*mdb).fmt).pg_size;
    let offset: u64 = (pg as u64) * (pg_size as u64);
    let mut buf: *mut c_uchar = (*mdb).pg_buf.as_mut_ptr();
    let db_key: guint32 = (*(*mdb).f).db_key;
    let pg_buf_const: *const c_void = (*mdb).pg_buf.as_ptr() as *const c_void;
    let pg_buf_ptr: *mut c_uchar = (*mdb).pg_buf.as_mut_ptr();
    let stream: &mut MdbStream = &mut *(*(*mdb).f).stream;

    /* is page beyond current size + 1 ? */
    let end_pos = match stream.seek(SeekFrom::End(0)) {
        Ok(p) => p,
        Err(_) => return 0,
    };
    if end_pos < offset + pg_size as u64 {
        eprintln!("offset {} is beyond EOF", offset);
        return 0;
    }
    if stream.seek(SeekFrom::Start(offset)).is_err() {
        return 0;
    }

    if pg != 0 && db_key != 0 {
        buf = g_memdup(pg_buf_const, pg_size as usize) as *mut c_uchar;
        let mut tmp_key: c_uint = db_key ^ (pg as guint32);
        mdbi_rc4(
            &mut tmp_key as *mut c_uint as *mut c_uchar,
            4,
            buf,
            pg_size as guint32,
        );
    }

    let write_slice = std::slice::from_raw_parts(buf as *const u8, pg_size as usize);
    let write_res = stream.write_all(write_slice);

    if buf != pg_buf_ptr {
        g_free(buf as *mut c_void);
    }

    if let Err(e) = write_res {
        eprintln!("write: {}", e);
        return 0;
    }
    (*mdb).cur_pos = 0;
    pg_size as isize
}

/// static int mdb_is_col_indexed(MdbTableDef *table, int colnum)
unsafe fn mdb_is_col_indexed(table: &MdbTableDef, colnum: c_int) -> c_int {
    let mut idx: *mut MdbIndex;

    for i in 0..table.num_idxs {
        idx = g_ptr_array_index(table.indices, i as usize) as *mut MdbIndex;
        for j in 0..(*idx).num_keys {
            if (*idx).key_col_num[j as usize] as c_int == colnum {
                return 1;
            }
        }
    }
    0
}

/// static int mdb_crack_row4(MdbHandle *mdb, unsigned int row_start, unsigned int row_end, unsigned int bitmask_sz, unsigned int row_var_cols, unsigned int *var_col_offsets)
unsafe fn mdb_crack_row4(
    mdb: *mut MdbHandle,
    _row_start: c_uint,
    row_end: c_uint,
    bitmask_sz: c_uint,
    row_var_cols: c_uint,
    var_col_offsets: *mut c_uint,
) -> c_int {
    if bitmask_sz + 3 + row_var_cols * 2 + 2 > row_end {
        return 0;
    }

    for i in 0..row_var_cols + 1 {
        *var_col_offsets.add(i as usize) = mdb_get_int16(
            (*mdb).pg_buf.as_mut_ptr() as *mut c_void,
            (row_end - bitmask_sz - 3 - (i * 2)) as c_int,
        ) as c_uint;
    }

    1
}

/// static int mdb_crack_row3(MdbHandle *mdb, unsigned int row_start, unsigned int row_end, unsigned int bitmask_sz, unsigned int row_var_cols, unsigned int *var_col_offsets)
unsafe fn mdb_crack_row3(
    mdb: *mut MdbHandle,
    row_start: c_uint,
    row_end: c_uint,
    bitmask_sz: c_uint,
    row_var_cols: c_uint,
    var_col_offsets: *mut c_uint,
) -> c_int {
    let mut num_jumps: c_uint;
    let mut jumps_used: c_uint;
    let col_ptr: c_uint;
    let row_len: c_uint;

    row_len = row_end - row_start + 1;
    num_jumps = (row_len - 1) / 256;
    col_ptr = row_end - bitmask_sz - num_jumps - 1;
    /* If last jump is a dummy value, ignore it */
    if (col_ptr - row_start - row_var_cols) / 256 < num_jumps {
        num_jumps -= 1;
    }

    if bitmask_sz + num_jumps + 1 > row_end {
        return 0;
    }

    if col_ptr >= (*(*mdb).fmt).pg_size as c_uint || col_ptr < row_var_cols {
        return 0;
    }

    jumps_used = 0;
    for i in 0..row_var_cols + 1 {
        while (jumps_used < num_jumps)
            && (i == (*mdb).pg_buf[(row_end - bitmask_sz - jumps_used - 1) as usize] as c_uint)
        {
            jumps_used += 1;
        }
        *var_col_offsets.add(i as usize) =
            (*mdb).pg_buf[(col_ptr - i) as usize] as c_uint + (jumps_used * 256);
    }

    1
}

/// int mdb_crack_row(MdbTableDef *table, int row_start, size_t row_size, MdbField *fields)
pub unsafe fn mdb_crack_row(
    table: *mut MdbTableDef,
    row_start: c_int,
    row_size: usize,
    fields: *mut MdbField,
) -> c_int {
    let mut col: *mut MdbColumn;
    let entry: *mut MdbCatalogEntry = (*table).entry;
    let mdb: *mut MdbHandle = (*entry).mdb;
    let pg_buf: *mut c_void = (*mdb).pg_buf.as_mut_ptr() as *mut c_void;
    let mut row_var_cols: c_uint = 0;
    let row_cols: c_uint;
    let nullmask: *mut c_uchar;
    let bitmask_sz: c_uint;
    // Local scratch buffer for variable column offsets. Owned by this Vec so it
    // is freed automatically on every exit path (was libc::malloc/free in C).
    let mut var_col_offsets_buf: Vec<c_uint> = Vec::new();
    let mut var_col_offsets: *mut c_uint = std::ptr::null_mut();
    let mut fixed_cols_found: c_uint;
    let row_fixed_cols: c_uint;
    let col_count_size: c_uint;
    let row_end: c_uint = (row_start as c_uint) + (row_size as c_uint) - 1;

    if mdb_get_option(MDB_DEBUG_ROW as std::os::raw::c_ulong) != 0 {
        mdb_buffer_dump(pg_buf, row_start as std::os::raw::c_long, row_size);
    }

    if is_jet3(&*mdb) {
        row_cols = mdb_get_byte(pg_buf, row_start) as c_uint;
        col_count_size = 1;
    } else {
        row_cols = mdb_get_int16(pg_buf, row_start) as c_uint;
        col_count_size = 2;
    }

    bitmask_sz = (row_cols + 7) / 8;
    if bitmask_sz + (!is_jet3(&*mdb)) as c_uint >= row_end {
        eprintln!("warning: Invalid page buffer detected in mdb_crack_row.");
        return -1;
    }

    nullmask = (pg_buf as *mut c_uchar).add((row_end - bitmask_sz + 1) as usize);

    /* read table of variable column locations */
    if (*table).num_var_cols > 0 {
        row_var_cols = if is_jet3(&*mdb) {
            mdb_get_byte(pg_buf, (row_end - bitmask_sz) as c_int) as c_uint
        } else {
            mdb_get_int16(pg_buf, (row_end - bitmask_sz - 1) as c_int) as c_uint
        };
        var_col_offsets_buf = vec![0; (row_var_cols + 1) as usize];
        var_col_offsets = var_col_offsets_buf.as_mut_ptr();
        let success = if is_jet3(&*mdb) {
            mdb_crack_row3(
                mdb,
                row_start as c_uint,
                row_end,
                bitmask_sz,
                row_var_cols,
                var_col_offsets,
            )
        } else {
            mdb_crack_row4(
                mdb,
                row_start as c_uint,
                row_end,
                bitmask_sz,
                row_var_cols,
                var_col_offsets,
            )
        };
        if success == 0 {
            eprintln!("warning: Invalid page buffer detected in mdb_crack_row.");
            return -1;
        }
    }

    fixed_cols_found = 0;
    // C uses unsigned `int` arithmetic here, which wraps silently when a
    // malformed / over-counted row makes row_var_cols > row_cols (e.g.
    // prindex.c passes row_end as the row_size argument). Match that wrapping
    // behaviour rather than panicking under Rust's debug overflow checks.
    row_fixed_cols = row_cols.wrapping_sub(row_var_cols);

    if mdb_get_option(MDB_DEBUG_ROW as std::os::raw::c_ulong) != 0 {
        println!("bitmask_sz {}", bitmask_sz);
        println!("row_var_cols {}", row_var_cols);
        println!("row_fixed_cols {}", row_fixed_cols);
    }

    for i in 0..(*table).num_cols {
        let byte_num: c_uint;
        let bit_num: c_uint;
        let col_start: c_uint;
        col = g_ptr_array_index((*table).columns, i as usize) as *mut MdbColumn;
        (*fields.add(i as usize)).colnum = i as c_int;
        (*fields.add(i as usize)).is_fixed = (*col).is_fixed;
        byte_num = ((*col).col_num / 8) as c_uint;
        bit_num = ((*col).col_num % 8) as c_uint;
        /* logic on nulls is reverse, 1 is not null, 0 is null */
        (*fields.add(i as usize)).is_null =
            if *nullmask.add(byte_num as usize) & (1 << bit_num) != 0 {
                0
            } else {
                1
            };

        if (*fields.add(i as usize)).is_fixed != 0 && (fixed_cols_found < row_fixed_cols) {
            col_start = ((*col).fixed_offset as c_uint) + col_count_size;
            (*fields.add(i as usize)).start = (row_start as c_uint + col_start) as c_int;
            (*fields.add(i as usize)).value = (pg_buf as *mut c_char)
                .add((row_start as c_uint + col_start) as usize)
                as *mut c_void;
            (*fields.add(i as usize)).siz = (*col).col_size;
            fixed_cols_found += 1;
        /* Use col->var_col_num because a deleted column is still
         * present in the variable column offsets table for the row */
        } else if (*fields.add(i as usize)).is_fixed == 0 && ((*col).var_col_num < row_var_cols) {
            col_start = *var_col_offsets.add((*col).var_col_num as usize);
            (*fields.add(i as usize)).start = (row_start as c_uint + col_start) as c_int;
            (*fields.add(i as usize)).value = (pg_buf as *mut c_char)
                .add((row_start as c_uint + col_start) as usize)
                as *mut c_void;
            (*fields.add(i as usize)).siz = (*var_col_offsets
                .add(((*col).var_col_num + 1) as usize))
            .wrapping_sub(col_start) as c_int;
        } else {
            (*fields.add(i as usize)).start = 0;
            (*fields.add(i as usize)).value = std::ptr::null_mut();
            (*fields.add(i as usize)).siz = 0;
            (*fields.add(i as usize)).is_null = 1;
        }
        if (*fields.add(i as usize))
            .start
            .wrapping_add((*fields.add(i as usize)).siz) as usize
            > row_start as usize + row_size
        {
            eprintln!(
                "warning: Invalid data location detected in mdb_crack_row. Table:{} Column:{}",
                (*table).name_str(),
                i
            );
            return -1;
        }
    }

    drop(var_col_offsets_buf);
    row_cols as c_int
}

/// static int mdb_pack_null_mask(unsigned char *buffer, int num_fields, MdbField *fields)
unsafe fn mdb_pack_null_mask(
    buffer: *mut c_uchar,
    num_fields: c_int,
    fields: *mut MdbField,
) -> c_int {
    let mut pos: c_int = 0;
    let mut bit: c_int = 0;
    let mut byte: c_int = 0;

    /* 'Not null' bitmap */
    for i in 0..num_fields {
        /* column is null if bit is clear (0) */
        if (*fields.add(i as usize)).is_null == 0 {
            byte |= 1 << bit;
            //printf("%d %d %d %d\n", i, bit, 1 << bit, byte);
        }
        bit += 1;
        if bit == 8 {
            *buffer.add(pos as usize) = byte as c_uchar;
            pos += 1;
            bit = 0;
            byte = 0;
        }
    }
    /* if we've written any bits to the current byte, flush it */
    if bit != 0 {
        *buffer.add(pos as usize) = byte as c_uchar;
        pos += 1;
    }

    pos
}

/// static int mdb_pack_row4(MdbTableDef *table, unsigned char *row_buffer, unsigned int num_fields, MdbField *fields)
unsafe fn mdb_pack_row4(
    table: *mut MdbTableDef,
    row_buffer: *mut c_uchar,
    num_fields: c_uint,
    fields: *mut MdbField,
) -> c_int {
    let mut pos: c_uint = 0;
    let mut var_cols: c_uint = 0;

    *row_buffer.add(pos as usize) = (num_fields & 0xff) as c_uchar;
    pos += 1;
    *row_buffer.add(pos as usize) = ((num_fields >> 8) & 0xff) as c_uchar;
    pos += 1;

    /* Fixed length columns */
    for i in 0..num_fields {
        if (*fields.add(i as usize)).is_fixed != 0 {
            (*fields.add(i as usize)).offset = pos as c_int;
            if (*fields.add(i as usize)).is_null == 0 {
                std::ptr::copy_nonoverlapping(
                    (*fields.add(i as usize)).value as *const u8,
                    row_buffer.add(pos as usize),
                    (*fields.add(i as usize)).siz as usize,
                );
            }
            pos += (*fields.add(i as usize)).siz as c_uint;
        }
    }
    /* For tables without variable-length columns */
    if (*table).num_var_cols == 0 {
        pos +=
            mdb_pack_null_mask(row_buffer.add(pos as usize), num_fields as c_int, fields) as c_uint;
        return pos as c_int;
    }
    /* Variable length columns */
    for i in 0..num_fields {
        if (*fields.add(i as usize)).is_fixed == 0 {
            var_cols += 1;
            (*fields.add(i as usize)).offset = pos as c_int;
            if (*fields.add(i as usize)).is_null == 0 {
                std::ptr::copy_nonoverlapping(
                    (*fields.add(i as usize)).value as *const u8,
                    row_buffer.add(pos as usize),
                    (*fields.add(i as usize)).siz as usize,
                );
                pos += (*fields.add(i as usize)).siz as c_uint;
            }
        }
    }
    /* EOD */
    *row_buffer.add(pos as usize) = (pos & 0xff) as c_uchar;
    *row_buffer.add((pos + 1) as usize) = ((pos >> 8) & 0xff) as c_uchar;
    pos += 2;

    /* Offsets of the variable-length columns */
    let mut i = num_fields;
    while i > 0 {
        if (*fields.add((i - 1) as usize)).is_fixed == 0 {
            *row_buffer.add(pos as usize) =
                ((*fields.add((i - 1) as usize)).offset & 0xff) as c_uchar;
            pos += 1;
            *row_buffer.add(pos as usize) =
                (((*fields.add((i - 1) as usize)).offset >> 8) & 0xff) as c_uchar;
            pos += 1;
        }
        i -= 1;
    }
    /* Number of variable-length columns */
    *row_buffer.add(pos as usize) = (var_cols & 0xff) as c_uchar;
    pos += 1;
    *row_buffer.add(pos as usize) = ((var_cols >> 8) & 0xff) as c_uchar;
    pos += 1;

    pos += mdb_pack_null_mask(row_buffer.add(pos as usize), num_fields as c_int, fields) as c_uint;
    pos as c_int
}

/// static int mdb_pack_row3(MdbTableDef *table, unsigned char *row_buffer, unsigned int num_fields, MdbField *fields)
unsafe fn mdb_pack_row3(
    table: *mut MdbTableDef,
    row_buffer: *mut c_uchar,
    num_fields: c_uint,
    fields: *mut MdbField,
) -> c_int {
    let mut pos: c_uint = 0;
    let mut var_cols: c_uint = 0;

    *row_buffer.add(pos as usize) = num_fields as c_uchar;
    pos += 1;

    /* Fixed length columns */
    for i in 0..num_fields {
        if (*fields.add(i as usize)).is_fixed != 0 {
            (*fields.add(i as usize)).offset = pos as c_int;
            if (*fields.add(i as usize)).is_null == 0 {
                std::ptr::copy_nonoverlapping(
                    (*fields.add(i as usize)).value as *const u8,
                    row_buffer.add(pos as usize),
                    (*fields.add(i as usize)).siz as usize,
                );
            }
            pos += (*fields.add(i as usize)).siz as c_uint;
        }
    }
    /* For tables without variable-length columns */
    if (*table).num_var_cols == 0 {
        pos +=
            mdb_pack_null_mask(row_buffer.add(pos as usize), num_fields as c_int, fields) as c_uint;
        return pos as c_int;
    }
    /* Variable length columns */
    for i in 0..num_fields {
        if (*fields.add(i as usize)).is_fixed == 0 {
            var_cols += 1;
            (*fields.add(i as usize)).offset = pos as c_int;
            if (*fields.add(i as usize)).is_null == 0 {
                std::ptr::copy_nonoverlapping(
                    (*fields.add(i as usize)).value as *const u8,
                    row_buffer.add(pos as usize),
                    (*fields.add(i as usize)).siz as usize,
                );
                pos += (*fields.add(i as usize)).siz as c_uint;
            }
        }
    }

    // Local scratch buffer for the high bytes of variable-column offsets,
    // owned by this Vec (was libc::malloc/free in C).
    let mut offset_high_buf: Vec<c_uchar> = vec![0; (var_cols + 1) as usize];
    let offset_high: *mut c_uchar = offset_high_buf.as_mut_ptr();
    *offset_high.add(0) = ((pos >> 8) & 0xff) as c_uchar;
    let mut j: c_uint = 1;

    /* EOD */
    *row_buffer.add(pos as usize) = (pos & 0xff) as c_uchar;
    pos += 1;

    /* Variable length column offsets */
    let mut i = num_fields;
    while i > 0 {
        if (*fields.add((i - 1) as usize)).is_fixed == 0 {
            *row_buffer.add(pos as usize) =
                ((*fields.add((i - 1) as usize)).offset & 0xff) as c_uchar;
            pos += 1;
            *offset_high.add(j as usize) =
                (((*fields.add((i - 1) as usize)).offset >> 8) & 0xff) as c_uchar;
            j += 1;
        }
        i -= 1;
    }

    /* Dummy jump table entry */
    if (*offset_high.add(0) as c_uint) < (pos + (num_fields + 7) / 8 - 1) / 255 {
        *row_buffer.add(pos as usize) = 0xff;
        pos += 1;
    }
    /* Jump table */
    for i in 0..var_cols {
        if *offset_high.add(i as usize) > *offset_high.add((i + 1) as usize) {
            *row_buffer.add(pos as usize) = (var_cols - i) as c_uchar;
            pos += 1;
        }
    }
    drop(offset_high_buf);

    *row_buffer.add(pos as usize) = var_cols as c_uchar;
    pos += 1;

    pos += mdb_pack_null_mask(row_buffer.add(pos as usize), num_fields as c_int, fields) as c_uint;
    pos as c_int
}

/// int mdb_pack_row(MdbTableDef *table, unsigned char *row_buffer, int unsigned num_fields, MdbField *fields)
pub unsafe fn mdb_pack_row(
    table: *mut MdbTableDef,
    row_buffer: *mut c_uchar,
    num_fields: c_uint,
    fields: *mut MdbField,
) -> c_int {
    if (*table).is_temp_table != 0 {
        for i in 0..num_fields {
            let c: *mut MdbColumn =
                g_ptr_array_index((*table).columns, i as usize) as *mut MdbColumn;
            (*fields.add(i as usize)).is_null = if !(*fields.add(i as usize)).value.is_null() {
                0
            } else {
                1
            };
            (*fields.add(i as usize)).colnum = i as c_int;
            (*fields.add(i as usize)).is_fixed = (*c).is_fixed;
            if ((*c).col_type != MDB_TEXT) && ((*c).col_type != MDB_MEMO) {
                (*fields.add(i as usize)).siz = (*c).col_size;
            }
        }
    }
    if is_jet3(&*(*(*table).entry).mdb) {
        mdb_pack_row3(table, row_buffer, num_fields, fields)
    } else {
        mdb_pack_row4(table, row_buffer, num_fields, fields)
    }
}

/// int mdb_pg_get_freespace(MdbHandle *mdb)
pub unsafe fn mdb_pg_get_freespace(mdb: *mut MdbHandle) -> c_int {
    // Bind-once: `mdb` becomes `&mut MdbHandle`; only the inner `pg_buf` array
    // is reborrowed as a raw pointer for the byte-offset readers.
    let mdb: &mut MdbHandle = &mut *mdb;
    let row_count_offset: c_int = (*mdb.fmt).row_count_offset as c_int;
    let pg_buf: *mut c_void = mdb.pg_buf.as_mut_ptr() as *mut c_void;

    let rows: c_int = mdb_get_int16(pg_buf, row_count_offset);
    let free_start: c_int = row_count_offset + 2 + (rows * 2);
    let free_end: c_int = mdb_get_int16(pg_buf, row_count_offset + (rows * 2));
    mdb_debug!(
        MDB_DEBUG_WRITE,
        "free space left on page = {}",
        free_end - free_start
    );
    free_end - free_start
}

/// void *mdb_new_leaf_pg(MdbCatalogEntry *entry)
pub unsafe fn mdb_new_leaf_pg(entry: *mut MdbCatalogEntry) -> *mut c_void {
    // Bind-once: `entry` is only read here.
    let entry: &MdbCatalogEntry = &*entry;
    let mdb: &MdbHandle = &*entry.mdb;
    let new_pg: *mut c_void = g_malloc0((*mdb.fmt).pg_size as usize);

    mdb_put_int16(new_pg, 0, 0x0104);
    mdb_put_int32(new_pg, 4, entry.table_pg as guint32);

    new_pg
}

/// void *mdb_new_data_pg(MdbCatalogEntry *entry)
pub unsafe fn mdb_new_data_pg(entry: *mut MdbCatalogEntry) -> *mut c_void {
    // Bind-once: `entry` is only read here.
    let entry: &MdbCatalogEntry = &*entry;
    let fmt: &MdbFormatConstants = &*(*entry.mdb).fmt;
    let new_pg: *mut c_void = g_malloc0(fmt.pg_size as usize);

    mdb_put_int16(new_pg, 0, 0x0101);
    mdb_put_int16(
        new_pg,
        2,
        (fmt.pg_size - fmt.row_count_offset as isize - 2) as guint32,
    );
    mdb_put_int32(new_pg, 4, entry.table_pg as guint32);

    new_pg
}

/// int mdb_update_indexes(MdbTableDef *table, int num_fields, MdbField *fields, guint32 pgnum, guint16 rownum)
pub unsafe fn mdb_update_indexes(
    table: *mut MdbTableDef,
    num_fields: c_int,
    fields: *mut MdbField,
    pgnum: guint32,
    rownum: guint16,
) -> c_int {
    // Snapshot the loop-invariant fields up front.
    let num_idxs: guint32 = (*table).num_idxs;
    let indices: *mut GPtrArray = (*table).indices;

    for i in 0..num_idxs {
        let idx: *mut MdbIndex = g_ptr_array_index(indices, i as usize) as *mut MdbIndex;
        let idx_ref: &MdbIndex = &*idx;
        mdb_debug!(
            MDB_DEBUG_WRITE,
            "Updating {} ({}).",
            idx_ref.name_str(),
            idx_ref.index_type
        );
        if idx_ref.index_type == 1 {
            mdb_update_index(table, idx, num_fields as c_uint, fields, pgnum, rownum);
        }
    }
    1
}

/// int mdb_init_index_chain(MdbTableDef *table, MdbIndex *idx)
pub unsafe fn mdb_init_index_chain(table: *mut MdbTableDef, idx: *mut MdbIndex) -> c_int {
    // Bind-once: `table` is the only one that's mutated through this path; the
    // catalog entry and underlying handle are only read.
    let table: &mut MdbTableDef = &mut *table;
    let mdb: *mut MdbHandle = (*table.entry).mdb;

    table.scan_idx = idx;
    table.chain = g_malloc0(std::mem::size_of::<MdbIndexChain>()) as *mut MdbIndexChain;
    table.mdbidx = mdb_clone_handle(mdb);
    mdb_read_pg(
        table.mdbidx,
        (*table.scan_idx).first_pg as std::os::raw::c_ulong,
    );

    1
}

/// int mdb_update_index(MdbTableDef *table, MdbIndex *idx, unsigned int num_fields, MdbField *fields, guint32 pgnum, guint16 rownum)
pub unsafe fn mdb_update_index(
    table: *mut MdbTableDef,
    idx: *mut MdbIndex,
    num_fields: c_uint,
    fields: *mut MdbField,
    pgnum: guint32,
    rownum: guint16,
) -> c_int {
    // Bind-once: `idx` is read-only here; the underlying `mdb` is needed as a
    // raw pointer for the downstream `mdb_index_find_row` / `mdb_add_row_to_leaf_pg`.
    let idx_ref: &MdbIndex = &*idx;
    let mdb: *mut MdbHandle = (*(*table).entry).mdb;
    /*int idx_xref[16];*/
    let chain: *mut MdbIndexChain;
    let mut idx_fields: [MdbField; 10] = std::mem::zeroed();

    for i in 0..idx_ref.num_keys {
        for j in 0..num_fields {
            // key_col_num is 1 based, can't remember why though
            if (*fields.add(j as usize)).colnum == idx_ref.key_col_num[i as usize] as c_int - 1 {
                /* idx_xref[i] = j; */
                idx_fields[i as usize] = std::ptr::read(fields.add(j as usize));
            }
        }
    }

    chain = g_malloc0(std::mem::size_of::<MdbIndexChain>()) as *mut MdbIndexChain;

    mdb_index_find_row(mdb, idx, chain, pgnum, rownum);
    //printf("chain depth = %d\n", chain->cur_depth);
    //printf("pg = %" G_GUINT32_FORMAT "\n",
    //chain->pages[chain->cur_depth-1].pg);
    //mdb_copy_index_pg(table, idx, &chain->pages[chain->cur_depth-1]);
    mdb_add_row_to_leaf_pg(
        table,
        idx,
        &mut (*chain).pages[((*chain).cur_depth - 1) as usize] as *mut MdbIndexPage,
        idx_fields.as_mut_ptr(),
        pgnum,
        rownum,
    );

    1
}

/// int mdb_insert_row(MdbTableDef *table, int num_fields, MdbField *fields)
pub unsafe fn mdb_insert_row(
    table: *mut MdbTableDef,
    num_fields: c_int,
    fields: *mut MdbField,
) -> c_int {
    let new_row_size: c_int;
    let mut row_buffer: [c_uchar; 4096] = [0; 4096];
    let entry: *mut MdbCatalogEntry = (*table).entry;
    let mdb: *mut MdbHandle = (*entry).mdb;
    let fmt: *const MdbFormatConstants = (*mdb).fmt;
    let pgnum: gint32;
    let rownum: guint16;

    if (*(*mdb).f).writable == 0 {
        eprintln!("File is not open for writing");
        return 0;
    }
    new_row_size = mdb_pack_row(table, row_buffer.as_mut_ptr(), num_fields as c_uint, fields);
    if mdb_get_option(MDB_DEBUG_WRITE as std::os::raw::c_ulong) != 0 {
        mdb_buffer_dump(
            row_buffer.as_ptr() as *const c_void,
            0,
            new_row_size as usize,
        );
    }
    pgnum = mdb_map_find_next_freepage(table, new_row_size);
    if pgnum == 0 || pgnum == -1 {
        eprintln!("Unable to allocate new page.");
        return 0;
    }

    rownum = mdb_add_row_to_pg(table, row_buffer.as_mut_ptr(), new_row_size);

    if mdb_get_option(MDB_DEBUG_WRITE as std::os::raw::c_ulong) != 0 {
        mdb_buffer_dump((*mdb).pg_buf.as_ptr() as *const c_void, 0, 40);
        mdb_buffer_dump(
            (*mdb).pg_buf.as_ptr() as *const c_void,
            ((*fmt).pg_size - 160) as std::os::raw::c_long,
            160,
        );
    }
    mdb_debug!(MDB_DEBUG_WRITE, "writing page {}", pgnum);
    if mdb_write_pg(mdb, pgnum as std::os::raw::c_ulong) == 0 {
        eprintln!("write failed!");
        return 0;
    }

    mdb_update_indexes(table, num_fields, fields, pgnum as guint32, rownum);

    1
}

/// guint16 mdb_add_row_to_pg(MdbTableDef *table, unsigned char *row_buffer, int new_row_size)
pub unsafe fn mdb_add_row_to_pg(
    table: *mut MdbTableDef,
    row_buffer: *mut c_uchar,
    new_row_size: c_int,
) -> guint16 {
    let mut new_pg: *mut c_void;
    let mut num_rows: c_int;
    let mut pos: c_int;
    let mut row_start: c_int = 0;
    let mut row_size: usize = 0;
    let entry: *mut MdbCatalogEntry = (*table).entry;
    let mdb: *mut MdbHandle = (*entry).mdb;
    let fmt: *const MdbFormatConstants = (*mdb).fmt;

    if (*table).is_temp_table != 0 {
        let pages: *mut GPtrArray = (*table).temp_table_pages;
        if (*pages).len == 0 {
            new_pg = mdb_new_data_pg(entry);
            g_ptr_array_add(pages, new_pg);
        } else {
            new_pg = g_ptr_array_index(pages, ((*pages).len - 1) as usize) as *mut c_void;
            if mdb_get_int16(new_pg, 2) < new_row_size + 2 {
                new_pg = mdb_new_data_pg(entry);
                g_ptr_array_add(pages, new_pg);
            }
        }

        num_rows = mdb_get_int16(new_pg, (*fmt).row_count_offset as c_int);
        pos = if num_rows == 0 {
            (*fmt).pg_size as c_int
        } else {
            mdb_get_int16(new_pg, (*fmt).row_count_offset as c_int + (num_rows * 2))
        };
    } else {
        /* is not a temp table */
        new_pg = mdb_new_data_pg(entry);

        num_rows = mdb_get_int16(
            (*mdb).pg_buf.as_mut_ptr() as *mut c_void,
            (*fmt).row_count_offset as c_int,
        );
        pos = (*fmt).pg_size as c_int;

        /* copy existing rows */
        for i in 0..num_rows {
            mdb_find_row(mdb, i, &mut row_start, &mut row_size);
            pos -= row_size as c_int;
            std::ptr::copy_nonoverlapping(
                (*mdb).pg_buf.as_ptr().add(row_start as usize),
                (new_pg as *mut u8).add(pos as usize),
                row_size,
            );
            mdb_put_int16(
                new_pg,
                ((*fmt).row_count_offset as c_int + 2 + (i * 2)) as guint32,
                pos as guint32,
            );
        }
    }

    /* add our new row */
    pos -= new_row_size;
    std::ptr::copy_nonoverlapping(
        row_buffer,
        (new_pg as *mut u8).add(pos as usize),
        new_row_size as usize,
    );
    /* add row to the row offset table */
    mdb_put_int16(
        new_pg,
        ((*fmt).row_count_offset as c_int + 2 + (num_rows * 2)) as guint32,
        pos as guint32,
    );

    /* update number rows on this page */
    num_rows += 1;
    mdb_put_int16(
        new_pg,
        (*fmt).row_count_offset as guint32,
        num_rows as guint32,
    );

    /* update the freespace */
    mdb_put_int16(
        new_pg,
        2,
        (pos - (*fmt).row_count_offset as c_int - 2 - (num_rows * 2)) as guint32,
    );

    /* copy new page over old */
    if (*table).is_temp_table == 0 {
        std::ptr::copy_nonoverlapping(
            new_pg as *const u8,
            (*mdb).pg_buf.as_mut_ptr(),
            (*fmt).pg_size as usize,
        );
        g_free(new_pg);
    }

    num_rows as guint16
}

/// int mdb_update_row(MdbTableDef *table)
pub unsafe fn mdb_update_row(table: *mut MdbTableDef) -> c_int {
    let mut row_start: c_int = 0;
    let row_end: c_int;
    let mut col: *mut MdbColumn;
    let entry: *mut MdbCatalogEntry = (*table).entry;
    let mdb: *mut MdbHandle = (*entry).mdb;
    let mut fields: [MdbField; 256] = std::mem::zeroed();
    let mut row_buffer: [c_uchar; 4096] = [0; 4096];
    let mut old_row_size: usize = 0;
    let new_row_size: usize;
    let num_fields: c_int;

    if (*(*mdb).f).writable == 0 {
        eprintln!("File is not open for writing");
        return 0;
    }
    mdb_find_row(
        mdb,
        (*table).cur_row as c_int - 1,
        &mut row_start,
        &mut old_row_size,
    );
    row_end = row_start + old_row_size as c_int - 1;

    row_start &= 0x0FFF; /* remove flags */

    mdb_debug!(
        MDB_DEBUG_WRITE,
        "page {} row {} start {} end {}",
        (*table).cur_phys_pg,
        (*table).cur_row as c_int - 1,
        row_start,
        row_end
    );
    if mdb_get_option(MDB_DEBUG_LIKE as std::os::raw::c_ulong) != 0 {
        mdb_buffer_dump(
            (*mdb).pg_buf.as_ptr() as *const c_void,
            row_start as std::os::raw::c_long,
            old_row_size,
        );
    }

    for i in 0..(*table).num_cols {
        col = g_ptr_array_index((*table).columns, i as usize) as *mut MdbColumn;
        if !(*col).bind_ptr.is_null() && mdb_is_col_indexed(&*table, i as c_int) != 0 {
            eprintln!("Attempting to update column that is part of an index");
            return 0;
        }
    }
    num_fields = mdb_crack_row(table, row_start, old_row_size, fields.as_mut_ptr());
    if num_fields == -1 {
        eprintln!("Invalid row buffer, update will not occur");
        return 0;
    }

    if mdb_get_option(MDB_DEBUG_WRITE as std::os::raw::c_ulong) != 0 {
        /*
        for (i=0;i<num_fields;i++) {
            printf("col %d %d start %d siz %d fixed 5d\n", i, fields[i].colnum, fields[i].start, fields[i].siz, fields[i].is_fixed);
        } */
    }
    for i in 0..(*table).num_cols {
        col = g_ptr_array_index((*table).columns, i as usize) as *mut MdbColumn;
        if !(*col).bind_ptr.is_null() {
            fields[i as usize].value = (*col).bind_ptr;
            fields[i as usize].siz = *(*col).len_ptr;
        }
    }

    new_row_size = mdb_pack_row(
        table,
        row_buffer.as_mut_ptr(),
        num_fields as c_uint,
        fields.as_mut_ptr(),
    ) as usize;
    if mdb_get_option(MDB_DEBUG_WRITE as std::os::raw::c_ulong) != 0 {
        mdb_buffer_dump(row_buffer.as_ptr() as *const c_void, 0, new_row_size);
    }
    if new_row_size > (old_row_size as isize + mdb_pg_get_freespace(mdb) as isize) as usize {
        eprintln!("No space left on this page, update will not occur");
        return 0;
    }
    /* do it! */
    mdb_replace_row(
        table,
        (*table).cur_row as c_int - 1,
        row_buffer.as_mut_ptr() as *mut c_void,
        new_row_size as c_int,
    );
    0 /* FIXME */
}

/// int mdb_replace_row(MdbTableDef *table, int row, void *new_row, int new_row_size)
pub unsafe fn mdb_replace_row(
    table: *mut MdbTableDef,
    row: c_int,
    new_row: *mut c_void,
    new_row_size: c_int,
) -> c_int {
    let entry: *mut MdbCatalogEntry = (*table).entry;
    let mdb: *mut MdbHandle = (*entry).mdb;
    let pg_size: c_int = (*(*mdb).fmt).pg_size as c_int;
    let rco: c_int = (*(*mdb).fmt).row_count_offset as c_int;
    let new_pg: *mut c_void;
    let num_rows: guint16;
    let mut row_start: c_int = 0;
    let mut row_size: usize = 0;
    let mut pos: c_int;

    if mdb_get_option(MDB_DEBUG_WRITE as std::os::raw::c_ulong) != 0 {
        mdb_buffer_dump((*mdb).pg_buf.as_ptr() as *const c_void, 0, 40);
        mdb_buffer_dump(
            (*mdb).pg_buf.as_ptr() as *const c_void,
            (pg_size - 160) as std::os::raw::c_long,
            160,
        );
    }
    mdb_debug!(
        MDB_DEBUG_WRITE,
        "updating row {} on page {}",
        row,
        (*table).cur_phys_pg
    );
    new_pg = mdb_new_data_pg(entry);

    num_rows = mdb_get_int16((*mdb).pg_buf.as_mut_ptr() as *mut c_void, rco) as guint16;
    mdb_put_int16(new_pg, rco as guint32, num_rows as guint32);

    pos = pg_size;

    /* rows before */
    for i in 0..row {
        mdb_find_row(mdb, i, &mut row_start, &mut row_size);
        pos -= row_size as c_int;
        std::ptr::copy_nonoverlapping(
            (*mdb).pg_buf.as_ptr().add(row_start as usize),
            (new_pg as *mut u8).add(pos as usize),
            row_size,
        );
        mdb_put_int16(new_pg, (rco + 2 + i * 2) as guint32, pos as guint32);
    }

    /* our row */
    pos -= new_row_size;
    std::ptr::copy_nonoverlapping(
        new_row as *const u8,
        (new_pg as *mut u8).add(pos as usize),
        new_row_size as usize,
    );
    mdb_put_int16(new_pg, (rco + 2 + row * 2) as guint32, pos as guint32);

    /* rows after */
    for i in row + 1..num_rows as c_int {
        mdb_find_row(mdb, i, &mut row_start, &mut row_size);
        pos -= row_size as c_int;
        std::ptr::copy_nonoverlapping(
            (*mdb).pg_buf.as_ptr().add(row_start as usize),
            (new_pg as *mut u8).add(pos as usize),
            row_size,
        );
        mdb_put_int16(new_pg, (rco + 2 + i * 2) as guint32, pos as guint32);
    }

    /* almost done, copy page over current */
    std::ptr::copy_nonoverlapping(
        new_pg as *const u8,
        (*mdb).pg_buf.as_mut_ptr(),
        pg_size as usize,
    );

    g_free(new_pg);

    mdb_put_int16(
        (*mdb).pg_buf.as_mut_ptr() as *mut c_void,
        2,
        mdb_pg_get_freespace(mdb) as guint32,
    );
    if mdb_get_option(MDB_DEBUG_WRITE as std::os::raw::c_ulong) != 0 {
        mdb_buffer_dump((*mdb).pg_buf.as_ptr() as *const c_void, 0, 40);
        mdb_buffer_dump(
            (*mdb).pg_buf.as_ptr() as *const c_void,
            (pg_size - 160) as std::os::raw::c_long,
            160,
        );
    }
    /* drum roll, please */
    if mdb_write_pg(mdb, (*table).cur_phys_pg as std::os::raw::c_ulong) == 0 {
        eprintln!("write failed!");
        return 1;
    }
    0
}

/// static int mdb_add_row_to_leaf_pg(MdbTableDef *table, MdbIndex *idx, MdbIndexPage *ipg, MdbField *idx_fields, guint32 pgnum, guint16 rownum)
unsafe fn mdb_add_row_to_leaf_pg(
    table: *mut MdbTableDef,
    idx: *mut MdbIndex,
    ipg: *mut MdbIndexPage,
    idx_fields: *mut MdbField,
    pgnum: guint32,
    rownum: guint16,
) -> c_int {
    let entry: *mut MdbCatalogEntry = (*table).entry;
    let mdb: *mut MdbHandle = (*entry).mdb;
    let col: *mut MdbColumn;
    let mut pg_row: guint32;
    let mut row: guint16 = 0;
    let new_pg: *mut c_void;
    let mut key_hash: [c_uchar; 256] = [0; 256];
    let keycol: c_int;

    new_pg = mdb_new_leaf_pg(entry);

    /* reinitial ipg pointers to start of page */
    mdb_index_page_reset(mdb, ipg);
    mdb_read_pg(mdb, (*ipg).pg as std::os::raw::c_ulong);

    /* do we support this index type yet? */
    if (*idx).num_keys > 1 {
        eprintln!("multikey indexes not yet supported, aborting");
        return 0;
    }
    keycol = (*idx).key_col_num[0] as c_int;
    col = g_ptr_array_index((*table).columns, (keycol - 1) as usize) as *mut MdbColumn;
    if (*col).is_fixed == 0 {
        eprintln!("variable length key columns not yet supported, aborting");
        return 0;
    }

    while mdb_index_find_next_on_page(mdb, ipg) != 0 {
        /* check for compressed indexes.  */
        if (*ipg).len < (*col).col_size + 1 {
            eprintln!("compressed indexes not yet supported, aborting");
            return 0;
        }

        pg_row = mdb_get_int32_msb(
            (*mdb).pg_buf.as_mut_ptr() as *mut c_void,
            (*ipg).offset + (*ipg).len - 4,
        ) as guint32;
        /* guint32 pg = pg_row >> 8; */
        row = (pg_row & 0xff) as guint16;
        /* unsigned char iflag = mdb->pg_buf[ipg->offset]; */

        /* turn the key hash back into a value */
        mdb_index_swap_n(
            (*mdb).pg_buf.as_mut_ptr().add(((*ipg).offset + 1) as usize),
            (*col).col_size,
            key_hash.as_mut_ptr(),
        );
        key_hash[((*col).col_size - 1) as usize] &= 0x7f;

        if mdb_get_option(MDB_DEBUG_WRITE as std::os::raw::c_ulong) != 0 {
            mdb_buffer_dump(
                (*mdb).pg_buf.as_ptr() as *const c_void,
                (*ipg).offset as std::os::raw::c_long,
                (*ipg).len as usize,
            );
            mdb_buffer_dump(
                (*mdb).pg_buf.as_ptr() as *const c_void,
                ((*ipg).offset + 1) as std::os::raw::c_long,
                (*col).col_size as usize,
            );
            mdb_buffer_dump(
                key_hash.as_ptr() as *const c_void,
                0,
                (*col).col_size as usize,
            );
        }

        std::ptr::copy_nonoverlapping(
            (*mdb).pg_buf.as_ptr().add((*ipg).offset as usize),
            (new_pg as *mut u8).add((*ipg).offset as usize),
            (*ipg).len as usize,
        );
        (*ipg).offset += (*ipg).len;
        (*ipg).len = 0;

        row += 1;
    }

    if row == 0 {
        eprintln!("missing indexes not yet supported, aborting");
        return 0;
    }
    //mdb_put_int16(new_pg, mdb->fmt->row_count_offset, row);
    /* free space left */
    mdb_put_int16(
        new_pg,
        2,
        ((*(*mdb).fmt).pg_size as c_int - (*ipg).offset) as guint32,
    );
    //printf("offset = %d\n", ipg->offset);

    mdb_index_swap_n(
        (*idx_fields.add(0)).value as *mut c_uchar,
        (*col).col_size,
        key_hash.as_mut_ptr(),
    );
    key_hash[0] |= 0x080;
    if mdb_get_option(MDB_DEBUG_WRITE as std::os::raw::c_ulong) != 0 {
        println!("key_hash");
        mdb_buffer_dump(
            (*idx_fields.add(0)).value as *const c_void,
            0,
            (*col).col_size as usize,
        );
        mdb_buffer_dump(
            key_hash.as_ptr() as *const c_void,
            0,
            (*col).col_size as usize,
        );
        println!("--------");
    }
    *(new_pg as *mut c_char).add((*ipg).offset as usize) = 0x7f;
    std::ptr::copy_nonoverlapping(
        key_hash.as_ptr(),
        (new_pg as *mut u8).add(((*ipg).offset + 1) as usize),
        (*col).col_size as usize,
    );
    pg_row = (pgnum << 8) | (((rownum as c_int - 1) & 0xff) as guint32);
    mdb_put_int32_msb(new_pg, ((*ipg).offset + 5) as guint32, pg_row);
    (*ipg).idx_starts[row as usize] = ((*ipg).offset + (*ipg).len) as guint16;
    row += 1;
    //ipg->idx_starts[row] = ipg->offset + ipg->len;
    if mdb_get_option(MDB_DEBUG_WRITE as std::os::raw::c_ulong) != 0 {
        mdb_buffer_dump(
            (*mdb).pg_buf.as_ptr() as *const c_void,
            0,
            (*(*mdb).fmt).pg_size as usize,
        );
    }
    std::ptr::copy_nonoverlapping(
        new_pg as *const u8,
        (*mdb).pg_buf.as_mut_ptr(),
        (*(*mdb).fmt).pg_size as usize,
    );
    mdb_index_pack_bitmap(mdb, ipg);
    if mdb_get_option(MDB_DEBUG_WRITE as std::os::raw::c_ulong) != 0 {
        mdb_buffer_dump(
            (*mdb).pg_buf.as_ptr() as *const c_void,
            0,
            (*(*mdb).fmt).pg_size as usize,
        );
    }
    g_free(new_pg);

    (*ipg).len
}
