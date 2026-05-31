use crate::libmdb::data::mdb_find_row;
use crate::libmdb::dump::mdb_buffer_dump_stdout as mdb_buffer_dump;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::{
    mdb_clone_handle, mdb_get_byte, mdb_get_int16, mdb_get_int32_msb, mdb_read_pg,
};
use crate::libmdb::index::{
    mdb_index, mdb_index_find_next_on_page, mdb_index_find_row, mdb_index_pack_bitmap,
    mdb_index_page_reset, mdb_index_swap_n,
};
use crate::libmdb::map::mdb_map_find_next_freepage;
use crate::libmdb::options::mdb_get_option;
use crate::libmdb::rc4::mdbi_rc4;
use crate::libmdb::table::mdb_column;
use crate::mdb_debug;
use crate::mdbtools::*;
use std::os::raw::{c_char, c_void};

/// IS_JET3(mdb) macro
///
/// Takes a safe `&MdbHandle`. The inner `(*mdb).f` is still a raw `*mut MdbFile`
/// (a `#[repr(C)]` field), so we deref it inside `unsafe`. Caller passes
/// `is_jet3(&*mdb)` from an `unsafe` context where `mdb` is known valid.
#[inline]
unsafe fn is_jet3(mdb: &MdbHandle) -> bool {
    mdb.f.as_ref().unwrap().borrow().jet_version == MDB_VER_JET3 as u32
}

/// void mdb_put_int16(void *buf, guint32 offset, guint32 value)
pub fn mdb_put_int16(buf: &mut [u8], offset: u32, value: u32) {
    let o = offset as usize;
    buf[o] = (value & 0xFF) as u8;
    buf[o + 1] = ((value >> 8) & 0xFF) as u8;
}

/// void _mdb_put_int16(void *buf, guint32 offset, guint32 value)
pub fn _mdb_put_int16(buf: &mut [u8], offset: u32, value: u32) {
    mdb_put_int16(buf, offset, value);
}

/// void mdb_put_int32(void *buf, guint32 offset, guint32 value)
pub fn mdb_put_int32(buf: &mut [u8], offset: u32, value: u32) {
    let o = offset as usize;
    buf[o] = (value & 0xFF) as u8;
    buf[o + 1] = ((value >> 8) & 0xFF) as u8;
    buf[o + 2] = ((value >> 16) & 0xFF) as u8;
    buf[o + 3] = ((value >> 24) & 0xFF) as u8;
}

/// void _mdb_put_int32(void *buf, guint32 offset, guint32 value)
pub fn _mdb_put_int32(buf: &mut [u8], offset: u32, value: u32) {
    mdb_put_int32(buf, offset, value);
}

/// void mdb_put_int32_msb(void *buf, guint32 offset, guint32 value)
pub fn mdb_put_int32_msb(buf: &mut [u8], offset: u32, value: u32) {
    let o = offset as usize;
    buf[o + 3] = (value & 0xFF) as u8;
    buf[o + 2] = ((value >> 8) & 0xFF) as u8;
    buf[o + 1] = ((value >> 16) & 0xFF) as u8;
    buf[o] = ((value >> 24) & 0xFF) as u8;
}

/// void _mdb_put_int32_mdb(void *buf, guint32 offset, guint32 value)
pub fn _mdb_put_int32_mdb(buf: &mut [u8], offset: u32, value: u32) {
    mdb_put_int32_msb(buf, offset, value);
}

/// ssize_t mdb_write_pg(MdbHandle *mdb, unsigned long pg)
pub unsafe fn mdb_write_pg(mdb: &mut MdbHandle, pg: u64) -> isize {
    use std::io::{Seek, SeekFrom, Write};

    // Bind-once: pull commonly-used fields out of `mdb`. We don't keep a `&mut
    // MdbHandle` around the whole body because we also need a `&mut MdbStream`
    // borrow from `mdb.f.stream`, which would alias.
    let pg_size = (*(*mdb).fmt).pg_size;
    let offset: u64 = (pg as u64) * (pg_size as u64);
    let pg_buf_const: *const c_void = (*mdb).pg_buf.as_ptr() as *const c_void;
    let pg_buf_ptr: *mut u8 = (*mdb).pg_buf.as_mut_ptr();
    // Clone the Rc so the stream borrow is independent of `mdb`'s field borrows.
    let f_rc = (*mdb).f.clone().unwrap();
    let db_key: u32 = f_rc.borrow().db_key;
    let mut fb = f_rc.borrow_mut();
    let stream: &mut MdbStream = &mut fb.stream;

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

    // For an encrypted page, work on an owned copy (was `g_memdup`); otherwise
    // write the page buffer in place.
    let mut enc_buf: Vec<u8> = Vec::new();
    let buf: *const u8 = if pg != 0 && db_key != 0 {
        enc_buf = std::slice::from_raw_parts(pg_buf_const as *const u8, pg_size as usize).to_vec();
        let mut tmp_key: u32 = db_key ^ (pg as u32);
        mdbi_rc4(
            &mut tmp_key as *mut u32 as *mut u8,
            4,
            enc_buf.as_mut_ptr(),
            pg_size as u32,
        );
        enc_buf.as_ptr()
    } else {
        pg_buf_ptr as *const u8
    };

    let write_slice = std::slice::from_raw_parts(buf, pg_size as usize);
    let write_res = stream.write_all(write_slice);
    drop(enc_buf);

    if let Err(e) = write_res {
        eprintln!("write: {}", e);
        return 0;
    }
    (*mdb).cur_pos = 0;
    pg_size as isize
}

/// static int mdb_is_col_indexed(MdbTableDef *table, int colnum)
unsafe fn mdb_is_col_indexed(table: &MdbTableDef, colnum: i32) -> i32 {
    let mut idx: *mut MdbIndex;

    for i in 0..table.num_idxs {
        idx = mdb_index(&table.indices, i as usize);
        for j in 0..(*idx).num_keys {
            if (*idx).key_col_num[j as usize] as i32 == colnum {
                return 1;
            }
        }
    }
    0
}

/// static int mdb_crack_row4(MdbHandle *mdb, unsigned int row_start, unsigned int row_end, unsigned int bitmask_sz, unsigned int row_var_cols, unsigned int *var_col_offsets)
unsafe fn mdb_crack_row4(
    mdb: &mut MdbHandle,
    _row_start: u32,
    row_end: u32,
    bitmask_sz: u32,
    row_var_cols: u32,
    var_col_offsets: *mut u32,
) -> i32 {
    if bitmask_sz + 3 + row_var_cols * 2 + 2 > row_end {
        return 0;
    }

    for i in 0..row_var_cols + 1 {
        *var_col_offsets.add(i as usize) = mdb_get_int16(
            &(*mdb).pg_buf,
            (row_end - bitmask_sz - 3 - (i * 2)) as i32,
        ) as u32;
    }

    1
}

/// static int mdb_crack_row3(MdbHandle *mdb, unsigned int row_start, unsigned int row_end, unsigned int bitmask_sz, unsigned int row_var_cols, unsigned int *var_col_offsets)
unsafe fn mdb_crack_row3(
    mdb: &mut MdbHandle,
    row_start: u32,
    row_end: u32,
    bitmask_sz: u32,
    row_var_cols: u32,
    var_col_offsets: *mut u32,
) -> i32 {
    let mut num_jumps: u32;
    let mut jumps_used: u32;
    let col_ptr: u32;
    let row_len: u32;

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

    if col_ptr >= (*(*mdb).fmt).pg_size as u32 || col_ptr < row_var_cols {
        return 0;
    }

    jumps_used = 0;
    for i in 0..row_var_cols + 1 {
        while (jumps_used < num_jumps)
            && (i == (*mdb).pg_buf[(row_end - bitmask_sz - jumps_used - 1) as usize] as u32)
        {
            jumps_used += 1;
        }
        *var_col_offsets.add(i as usize) =
            (*mdb).pg_buf[(col_ptr - i) as usize] as u32 + (jumps_used * 256);
    }

    1
}

/// Borrow `siz` bytes of the page buffer starting at `off`, clamped to the
/// buffer bounds. The C code stored a bare pointer and only validated the
/// range afterwards; decoding eagerly means we must not index out of bounds on
/// a malformed row (callers such as `prindex` deliberately over-state the row
/// size), so clamp here and let the post-decode guard reject the row.
unsafe fn pg_field_slice(mdb: &MdbHandle, off: usize, siz: i32) -> &[u8] {
    let len = mdb.pg_buf.len();
    let start = off.min(len);
    let end = (off + siz.max(0) as usize).min(len);
    &mdb.pg_buf[start..end.max(start)]
}

/// int mdb_crack_row(MdbTableDef *table, int row_start, size_t row_size, MdbField *fields)
pub unsafe fn mdb_crack_row(
    mdb: &mut MdbHandle,
    table: &mut MdbTableDef,
    row_start: i32,
    row_size: usize,
    fields: *mut MdbField,
) -> i32 {
    let mut col: *mut MdbColumn;
    let entry: *mut MdbCatalogEntry = &*(*table).entry as *const MdbCatalogEntry as *mut MdbCatalogEntry;
    let mdb: *mut MdbHandle = mdb;
    let pg_buf: *mut c_void = (*mdb).pg_buf.as_mut_ptr() as *mut c_void;
    let mut row_var_cols: u32 = 0;
    let row_cols: u32;
    let nullmask: *mut u8;
    let bitmask_sz: u32;
    // Local scratch buffer for variable column offsets. Owned by this Vec so it
    // is freed automatically on every exit path (was libc::malloc/free in C).
    let mut var_col_offsets_buf: Vec<u32> = Vec::new();
    let mut var_col_offsets: *mut u32 = std::ptr::null_mut();
    let mut fixed_cols_found: u32;
    let row_fixed_cols: u32;
    let col_count_size: u32;
    let row_end: u32 = (row_start as u32) + (row_size as u32) - 1;

    if mdb_get_option(MDB_DEBUG_ROW as u64) != 0 {
        mdb_buffer_dump(&(*mdb).pg_buf, row_start as usize, row_size);
    }

    if is_jet3(&*mdb) {
        row_cols = mdb_get_byte(&(*mdb).pg_buf, row_start) as u32;
        col_count_size = 1;
    } else {
        row_cols = mdb_get_int16(&(*mdb).pg_buf, row_start) as u32;
        col_count_size = 2;
    }

    bitmask_sz = (row_cols + 7) / 8;
    if bitmask_sz + (!is_jet3(&*mdb)) as u32 >= row_end {
        eprintln!("warning: Invalid page buffer detected in mdb_crack_row.");
        return -1;
    }

    nullmask = (pg_buf as *mut u8).add((row_end - bitmask_sz + 1) as usize);

    /* read table of variable column locations */
    if (*table).num_var_cols > 0 {
        row_var_cols = if is_jet3(&*mdb) {
            mdb_get_byte(&(*mdb).pg_buf, (row_end - bitmask_sz) as i32) as u32
        } else {
            mdb_get_int16(&(*mdb).pg_buf, (row_end - bitmask_sz - 1) as i32) as u32
        };
        var_col_offsets_buf = vec![0; (row_var_cols + 1) as usize];
        var_col_offsets = var_col_offsets_buf.as_mut_ptr();
        let success = if is_jet3(&*mdb) {
            mdb_crack_row3(
                &mut *mdb,
                row_start as u32,
                row_end,
                bitmask_sz,
                row_var_cols,
                var_col_offsets,
            )
        } else {
            mdb_crack_row4(
                &mut *mdb,
                row_start as u32,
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

    if mdb_get_option(MDB_DEBUG_ROW as u64) != 0 {
        println!("bitmask_sz {}", bitmask_sz);
        println!("row_var_cols {}", row_var_cols);
        println!("row_fixed_cols {}", row_fixed_cols);
    }

    for i in 0..(*table).num_cols {
        let byte_num: u32;
        let bit_num: u32;
        let col_start: u32;
        col = mdb_column(&(*table).columns, i as usize);
        (*fields.add(i as usize)).colnum = i as i32;
        (*fields.add(i as usize)).is_fixed = (*col).is_fixed;
        byte_num = ((*col).col_num / 8) as u32;
        bit_num = ((*col).col_num % 8) as u32;
        /* logic on nulls is reverse, 1 is not null, 0 is null */
        (*fields.add(i as usize)).is_null =
            if *nullmask.add(byte_num as usize) & (1 << bit_num) != 0 {
                0
            } else {
                1
            };

        if (*fields.add(i as usize)).is_fixed != 0 && (fixed_cols_found < row_fixed_cols) {
            col_start = ((*col).fixed_offset as u32) + col_count_size;
            let off = (row_start as u32 + col_start) as usize;
            let siz = (*col).col_size;
            (*fields.add(i as usize)).start = off as i32;
            (*fields.add(i as usize)).value =
                MdbValue::decode((*col).col_type, pg_field_slice(&*mdb, off, siz));
            (*fields.add(i as usize)).siz = siz;
            fixed_cols_found += 1;
        /* Use col->var_col_num because a deleted column is still
         * present in the variable column offsets table for the row */
        } else if (*fields.add(i as usize)).is_fixed == 0 && ((*col).var_col_num < row_var_cols) {
            col_start = *var_col_offsets.add((*col).var_col_num as usize);
            let off = (row_start as u32 + col_start) as usize;
            let siz = (*var_col_offsets.add(((*col).var_col_num + 1) as usize))
                .wrapping_sub(col_start) as i32;
            (*fields.add(i as usize)).start = off as i32;
            (*fields.add(i as usize)).value =
                MdbValue::decode((*col).col_type, pg_field_slice(&*mdb, off, siz));
            (*fields.add(i as usize)).siz = siz;
        } else {
            (*fields.add(i as usize)).start = 0;
            (*fields.add(i as usize)).value = MdbValue::Null;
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
    row_cols as i32
}

/// static int mdb_pack_null_mask(unsigned char *buffer, int num_fields, MdbField *fields)
unsafe fn mdb_pack_null_mask(buffer: *mut u8, num_fields: i32, fields: *mut MdbField) -> i32 {
    let mut pos: i32 = 0;
    let mut bit: i32 = 0;
    let mut byte: i32 = 0;

    /* 'Not null' bitmap */
    for i in 0..num_fields {
        /* column is null if bit is clear (0) */
        if (*fields.add(i as usize)).is_null == 0 {
            byte |= 1 << bit;
            //printf("%d %d %d %d\n", i, bit, 1 << bit, byte);
        }
        bit += 1;
        if bit == 8 {
            *buffer.add(pos as usize) = byte as u8;
            pos += 1;
            bit = 0;
            byte = 0;
        }
    }
    /* if we've written any bits to the current byte, flush it */
    if bit != 0 {
        *buffer.add(pos as usize) = byte as u8;
        pos += 1;
    }

    pos
}

/// Re-encode field `i`'s typed value to the on-disk bytes the packer writes
/// into the row buffer (inverse of the decode in `mdb_crack_row`).
unsafe fn field_disk_bytes(table: &MdbTableDef, fields: *mut MdbField, i: u32) -> Vec<u8> {
    let col = mdb_column(&table.columns, i as usize);
    (*fields.add(i as usize)).value.to_disk_bytes((*col).col_type)
}

/// static int mdb_pack_row4(MdbTableDef *table, unsigned char *row_buffer, unsigned int num_fields, MdbField *fields)
unsafe fn mdb_pack_row4(
    table: &mut MdbTableDef,
    row_buffer: *mut u8,
    num_fields: u32,
    fields: *mut MdbField,
) -> i32 {
    let mut pos: u32 = 0;
    let mut var_cols: u32 = 0;

    *row_buffer.add(pos as usize) = (num_fields & 0xff) as u8;
    pos += 1;
    *row_buffer.add(pos as usize) = ((num_fields >> 8) & 0xff) as u8;
    pos += 1;

    /* Fixed length columns */
    for i in 0..num_fields {
        if (*fields.add(i as usize)).is_fixed != 0 {
            (*fields.add(i as usize)).offset = pos as i32;
            if (*fields.add(i as usize)).is_null == 0 {
                let disk = field_disk_bytes(table, fields, i);
                let n = ((*fields.add(i as usize)).siz as usize).min(disk.len());
                std::ptr::copy_nonoverlapping(disk.as_ptr(), row_buffer.add(pos as usize), n);
            }
            pos += (*fields.add(i as usize)).siz as u32;
        }
    }
    /* For tables without variable-length columns */
    if (*table).num_var_cols == 0 {
        pos += mdb_pack_null_mask(row_buffer.add(pos as usize), num_fields as i32, fields) as u32;
        return pos as i32;
    }
    /* Variable length columns */
    for i in 0..num_fields {
        if (*fields.add(i as usize)).is_fixed == 0 {
            var_cols += 1;
            (*fields.add(i as usize)).offset = pos as i32;
            if (*fields.add(i as usize)).is_null == 0 {
                let disk = field_disk_bytes(table, fields, i);
                let n = ((*fields.add(i as usize)).siz as usize).min(disk.len());
                std::ptr::copy_nonoverlapping(disk.as_ptr(), row_buffer.add(pos as usize), n);
                pos += (*fields.add(i as usize)).siz as u32;
            }
        }
    }
    /* EOD */
    *row_buffer.add(pos as usize) = (pos & 0xff) as u8;
    *row_buffer.add((pos + 1) as usize) = ((pos >> 8) & 0xff) as u8;
    pos += 2;

    /* Offsets of the variable-length columns */
    let mut i = num_fields;
    while i > 0 {
        if (*fields.add((i - 1) as usize)).is_fixed == 0 {
            *row_buffer.add(pos as usize) = ((*fields.add((i - 1) as usize)).offset & 0xff) as u8;
            pos += 1;
            *row_buffer.add(pos as usize) =
                (((*fields.add((i - 1) as usize)).offset >> 8) & 0xff) as u8;
            pos += 1;
        }
        i -= 1;
    }
    /* Number of variable-length columns */
    *row_buffer.add(pos as usize) = (var_cols & 0xff) as u8;
    pos += 1;
    *row_buffer.add(pos as usize) = ((var_cols >> 8) & 0xff) as u8;
    pos += 1;

    pos += mdb_pack_null_mask(row_buffer.add(pos as usize), num_fields as i32, fields) as u32;
    pos as i32
}

/// static int mdb_pack_row3(MdbTableDef *table, unsigned char *row_buffer, unsigned int num_fields, MdbField *fields)
unsafe fn mdb_pack_row3(
    table: &mut MdbTableDef,
    row_buffer: *mut u8,
    num_fields: u32,
    fields: *mut MdbField,
) -> i32 {
    let mut pos: u32 = 0;
    let mut var_cols: u32 = 0;

    *row_buffer.add(pos as usize) = num_fields as u8;
    pos += 1;

    /* Fixed length columns */
    for i in 0..num_fields {
        if (*fields.add(i as usize)).is_fixed != 0 {
            (*fields.add(i as usize)).offset = pos as i32;
            if (*fields.add(i as usize)).is_null == 0 {
                let disk = field_disk_bytes(table, fields, i);
                let n = ((*fields.add(i as usize)).siz as usize).min(disk.len());
                std::ptr::copy_nonoverlapping(disk.as_ptr(), row_buffer.add(pos as usize), n);
            }
            pos += (*fields.add(i as usize)).siz as u32;
        }
    }
    /* For tables without variable-length columns */
    if (*table).num_var_cols == 0 {
        pos += mdb_pack_null_mask(row_buffer.add(pos as usize), num_fields as i32, fields) as u32;
        return pos as i32;
    }
    /* Variable length columns */
    for i in 0..num_fields {
        if (*fields.add(i as usize)).is_fixed == 0 {
            var_cols += 1;
            (*fields.add(i as usize)).offset = pos as i32;
            if (*fields.add(i as usize)).is_null == 0 {
                let disk = field_disk_bytes(table, fields, i);
                let n = ((*fields.add(i as usize)).siz as usize).min(disk.len());
                std::ptr::copy_nonoverlapping(disk.as_ptr(), row_buffer.add(pos as usize), n);
                pos += (*fields.add(i as usize)).siz as u32;
            }
        }
    }

    // Local scratch buffer for the high bytes of variable-column offsets,
    // owned by this Vec (was libc::malloc/free in C).
    let mut offset_high_buf: Vec<u8> = vec![0; (var_cols + 1) as usize];
    let offset_high: *mut u8 = offset_high_buf.as_mut_ptr();
    *offset_high.add(0) = ((pos >> 8) & 0xff) as u8;
    let mut j: u32 = 1;

    /* EOD */
    *row_buffer.add(pos as usize) = (pos & 0xff) as u8;
    pos += 1;

    /* Variable length column offsets */
    let mut i = num_fields;
    while i > 0 {
        if (*fields.add((i - 1) as usize)).is_fixed == 0 {
            *row_buffer.add(pos as usize) = ((*fields.add((i - 1) as usize)).offset & 0xff) as u8;
            pos += 1;
            *offset_high.add(j as usize) =
                (((*fields.add((i - 1) as usize)).offset >> 8) & 0xff) as u8;
            j += 1;
        }
        i -= 1;
    }

    /* Dummy jump table entry */
    if (*offset_high.add(0) as u32) < (pos + (num_fields + 7) / 8 - 1) / 255 {
        *row_buffer.add(pos as usize) = 0xff;
        pos += 1;
    }
    /* Jump table */
    for i in 0..var_cols {
        if *offset_high.add(i as usize) > *offset_high.add((i + 1) as usize) {
            *row_buffer.add(pos as usize) = (var_cols - i) as u8;
            pos += 1;
        }
    }
    drop(offset_high_buf);

    *row_buffer.add(pos as usize) = var_cols as u8;
    pos += 1;

    pos += mdb_pack_null_mask(row_buffer.add(pos as usize), num_fields as i32, fields) as u32;
    pos as i32
}

/// int mdb_pack_row(MdbTableDef *table, unsigned char *row_buffer, int unsigned num_fields, MdbField *fields)
pub unsafe fn mdb_pack_row(
    mdb: &mut MdbHandle,
    table: &mut MdbTableDef,
    row_buffer: *mut u8,
    num_fields: u32,
    fields: *mut MdbField,
) -> i32 {
    if (*table).is_temp_table != 0 {
        for i in 0..num_fields {
            let c: *mut MdbColumn = mdb_column(&(*table).columns, i as usize);
            (*fields.add(i as usize)).is_null = if (*fields.add(i as usize)).value.is_set() {
                0
            } else {
                1
            };
            (*fields.add(i as usize)).colnum = i as i32;
            (*fields.add(i as usize)).is_fixed = (*c).is_fixed;
            if ((*c).col_type != MDB_TEXT) && ((*c).col_type != MDB_MEMO) {
                (*fields.add(i as usize)).siz = (*c).col_size;
            }
        }
    }
    if is_jet3(&*mdb) {
        mdb_pack_row3(table, row_buffer, num_fields, fields)
    } else {
        mdb_pack_row4(table, row_buffer, num_fields, fields)
    }
}

/// int mdb_pg_get_freespace(MdbHandle *mdb)
pub unsafe fn mdb_pg_get_freespace(mdb: &mut MdbHandle) -> i32 {
    let row_count_offset: i32 = (*mdb.fmt).row_count_offset as i32;
    let pg_buf: *mut c_void = mdb.pg_buf.as_mut_ptr() as *mut c_void;

    let rows: i32 = mdb_get_int16(&mdb.pg_buf, row_count_offset);
    let free_start: i32 = row_count_offset + 2 + (rows * 2);
    let free_end: i32 = mdb_get_int16(&mdb.pg_buf, row_count_offset + (rows * 2));
    mdb_debug!(
        MDB_DEBUG_WRITE,
        "free space left on page = {}",
        free_end - free_start
    );
    free_end - free_start
}

/// void *mdb_new_leaf_pg(MdbCatalogEntry *entry)
pub unsafe fn mdb_new_leaf_pg(mdb: &MdbHandle, entry: &MdbCatalogEntry) -> Vec<u8> {
    let pg_size = (*mdb.fmt).pg_size as usize;
    let mut new_pg: Vec<u8> = vec![0u8; pg_size];

    mdb_put_int16(&mut new_pg, 0, 0x0104);
    mdb_put_int32(&mut new_pg, 4, entry.table_pg as u32);

    new_pg
}

/// void *mdb_new_data_pg(MdbCatalogEntry *entry)
pub unsafe fn mdb_new_data_pg(mdb: &MdbHandle, entry: &MdbCatalogEntry) -> Vec<u8> {
    let fmt: &MdbFormatConstants = &*(*mdb).fmt;
    let pg_size = fmt.pg_size as usize;
    let mut new_pg: Vec<u8> = vec![0u8; pg_size];

    mdb_put_int16(&mut new_pg, 0, 0x0101);
    mdb_put_int16(
        &mut new_pg,
        2,
        (fmt.pg_size - fmt.row_count_offset as isize - 2) as u32,
    );
    mdb_put_int32(&mut new_pg, 4, entry.table_pg as u32);

    new_pg
}

/// int mdb_update_indexes(MdbTableDef *table, int num_fields, MdbField *fields, guint32 pgnum, guint16 rownum)
pub unsafe fn mdb_update_indexes(
    mdb: &mut MdbHandle,
    table: &mut MdbTableDef,
    num_fields: i32,
    fields: *mut MdbField,
    pgnum: u32,
    rownum: u16,
) -> i32 {
    // Snapshot the loop-invariant fields up front.
    let num_idxs: u32 = (*table).num_idxs;
    let indices = &(*(table as *const MdbTableDef)).indices;

    for i in 0..num_idxs {
        let idx: *mut MdbIndex = mdb_index(indices, i as usize);
        let idx_ref: &MdbIndex = &*idx;
        mdb_debug!(
            MDB_DEBUG_WRITE,
            "Updating {} ({}).",
            idx_ref.name_str(),
            idx_ref.index_type
        );
        if idx_ref.index_type == 1 {
            mdb_update_index(&mut *mdb, table, &mut *idx, num_fields as u32, fields, pgnum, rownum);
        }
    }
    1
}

/// int mdb_init_index_chain(MdbTableDef *table, MdbIndex *idx)
pub unsafe fn mdb_init_index_chain(mdb: &mut MdbHandle, table: &mut MdbTableDef, idx: &mut MdbIndex) -> i32 {
    let mdb: *mut MdbHandle = mdb;

    let idx_ptr = idx as *const MdbIndex;
    table.scan_idx = table
        .indices
        .iter()
        .position(|e| e as *const MdbIndex == idx_ptr);
    table.chain = Some(Box::new(MdbIndexChain::default()));
    table.mdbidx = Some(Box::from_raw(mdb_clone_handle(&*mdb)));
    let first_pg = idx.first_pg;
    mdb_read_pg(table.mdbidx.as_deref_mut().unwrap(), first_pg as u64);

    1
}

/// int mdb_update_index(MdbTableDef *table, MdbIndex *idx, unsigned int num_fields, MdbField *fields, guint32 pgnum, guint16 rownum)
pub unsafe fn mdb_update_index(
    mdb: &mut MdbHandle,
    table: &mut MdbTableDef,
    idx: &mut MdbIndex,
    num_fields: u32,
    fields: *mut MdbField,
    pgnum: u32,
    rownum: u16,
) -> i32 {
    // Bind-once: `idx` is read-only here; the underlying `mdb` is needed as a
    // raw pointer for the downstream `mdb_index_find_row` / `mdb_add_row_to_leaf_pg`.
    let idx_ref: &MdbIndex = &*idx;
    let mdb: *mut MdbHandle = mdb;
    /*int idx_xref[16];*/
    // Owned local (was a leaked `g_new0`); `chain` aliases it for the raw-ptr API.
    let mut chain_owned = MdbIndexChain::default();
    let chain: *mut MdbIndexChain = &mut chain_owned;
    let mut idx_fields: [MdbField; 10] = std::array::from_fn(|_| MdbField::default());

    for i in 0..idx_ref.num_keys {
        for j in 0..num_fields {
            // key_col_num is 1 based, can't remember why though
            if (*fields.add(j as usize)).colnum == idx_ref.key_col_num[i as usize] as i32 - 1 {
                /* idx_xref[i] = j; */
                // Clone, not ptr::read: MdbField now owns heap (MdbValue), so a
                // bitwise read would double-own the buffer.
                idx_fields[i as usize] = (*fields.add(j as usize)).clone();
            }
        }
    }

    mdb_index_find_row(&mut *mdb, &mut *idx, &mut *chain, pgnum, rownum);
    //printf("chain depth = %d\n", chain->cur_depth);
    //printf("pg = %" G_GUINT32_FORMAT "\n",
    //chain->pages[chain->cur_depth-1].pg);
    //mdb_copy_index_pg(table, idx, &chain->pages[chain->cur_depth-1]);
    mdb_add_row_to_leaf_pg(
        &mut *mdb,
        table,
        idx,
        &mut (*chain).pages[((*chain).cur_depth - 1) as usize],
        idx_fields.as_mut_ptr(),
        pgnum,
        rownum,
    );

    1
}

/// int mdb_insert_row(MdbTableDef *table, int num_fields, MdbField *fields)
pub unsafe fn mdb_insert_row(
    mdb: &mut MdbHandle,
    table: &mut MdbTableDef,
    num_fields: i32,
    fields: *mut MdbField,
) -> i32 {
    let new_row_size: i32;
    let mut row_buffer: [u8; 4096] = [0; 4096];
    let entry: *mut MdbCatalogEntry = &*(*table).entry as *const MdbCatalogEntry as *mut MdbCatalogEntry;
    let mdb: *mut MdbHandle = mdb;
    let fmt: *const MdbFormatConstants = (*mdb).fmt;
    let pgnum: i32;
    let rownum: u16;

    if (*mdb).f.as_ref().unwrap().borrow().writable == 0 {
        eprintln!("File is not open for writing");
        return 0;
    }
    new_row_size = mdb_pack_row(&mut *mdb, table, row_buffer.as_mut_ptr(), num_fields as u32, fields);
    if mdb_get_option(MDB_DEBUG_WRITE as u64) != 0 {
        mdb_buffer_dump(&row_buffer, 0, new_row_size as usize);
    }
    pgnum = mdb_map_find_next_freepage(&mut *mdb, &mut *table, new_row_size);
    if pgnum == 0 || pgnum == -1 {
        eprintln!("Unable to allocate new page.");
        return 0;
    }

    rownum = mdb_add_row_to_pg(&mut *mdb, table, row_buffer.as_mut_ptr(), new_row_size);

    if mdb_get_option(MDB_DEBUG_WRITE as u64) != 0 {
        mdb_buffer_dump(&(*mdb).pg_buf, 0, 40);
        mdb_buffer_dump(
            &(*mdb).pg_buf,
            ((*fmt).pg_size - 160) as usize,
            160,
        );
    }
    mdb_debug!(MDB_DEBUG_WRITE, "writing page {}", pgnum);
    if mdb_write_pg(&mut *mdb, pgnum as u64) == 0 {
        eprintln!("write failed!");
        return 0;
    }

    mdb_update_indexes(&mut *mdb, table, num_fields, fields, pgnum as u32, rownum);

    1
}

/// guint16 mdb_add_row_to_pg(MdbTableDef *table, unsigned char *row_buffer, int new_row_size)
pub unsafe fn mdb_add_row_to_pg(
    mdb: &mut MdbHandle,
    table: &mut MdbTableDef,
    row_buffer: *mut u8,
    new_row_size: i32,
) -> u16 {
    let new_pg: *mut u8;
    // Owned backing buffer for the non-temp path (temp pages live in
    // `temp_table_pages`). `new_pg` points into whichever buffer is active.
    let mut owned_pg: Vec<u8> = Vec::new();
    let mut num_rows: i32;
    let mut pos: i32;
    let mut row_start: i32 = 0;
    let mut row_size: usize = 0;
    let entry: *mut MdbCatalogEntry = &*(*table).entry as *const MdbCatalogEntry as *mut MdbCatalogEntry;
    let mdb: *mut MdbHandle = mdb;
    let fmt: *const MdbFormatConstants = (*mdb).fmt;

    if (*table).is_temp_table != 0 {
        // Ensure there is a last page with room; push BEFORE taking a pointer.
        let need_new = if (*table).temp_table_pages.is_empty() {
            true
        } else {
            let last = (*table).temp_table_pages.last().unwrap();
            mdb_get_int16(last, 2) < new_row_size + 2
        };
        if need_new {
            (*table).temp_table_pages.push(mdb_new_data_pg(&*mdb, &*entry));
        }
        new_pg = (*table).temp_table_pages.last_mut().unwrap().as_mut_ptr();

        num_rows = mdb_get_int16(std::slice::from_raw_parts(new_pg as *const u8, (*fmt).pg_size as usize), (*fmt).row_count_offset as i32);
        pos = if num_rows == 0 {
            (*fmt).pg_size as i32
        } else {
            mdb_get_int16(std::slice::from_raw_parts(new_pg as *const u8, (*fmt).pg_size as usize), (*fmt).row_count_offset as i32 + (num_rows * 2))
        };
    } else {
        /* is not a temp table */
        owned_pg = mdb_new_data_pg(&*mdb, &*entry);
        new_pg = owned_pg.as_mut_ptr();

        num_rows = mdb_get_int16(
            &(*mdb).pg_buf,
            (*fmt).row_count_offset as i32,
        );
        pos = (*fmt).pg_size as i32;

        /* copy existing rows */
        for i in 0..num_rows {
            mdb_find_row(&mut *mdb, i, &mut row_start, &mut row_size);
            pos -= row_size as i32;
            std::ptr::copy_nonoverlapping(
                (*mdb).pg_buf.as_ptr().add(row_start as usize),
                (new_pg as *mut u8).add(pos as usize),
                row_size,
            );
            mdb_put_int16(
                std::slice::from_raw_parts_mut(new_pg as *mut u8, (*fmt).pg_size as usize),
                ((*fmt).row_count_offset as i32 + 2 + (i * 2)) as u32,
                pos as u32,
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
        std::slice::from_raw_parts_mut(new_pg as *mut u8, (*fmt).pg_size as usize),
        ((*fmt).row_count_offset as i32 + 2 + (num_rows * 2)) as u32,
        pos as u32,
    );

    /* update number rows on this page */
    num_rows += 1;
    mdb_put_int16(
        std::slice::from_raw_parts_mut(new_pg as *mut u8, (*fmt).pg_size as usize),
        (*fmt).row_count_offset as u32,
        num_rows as u32,
    );

    /* update the freespace */
    mdb_put_int16(
        std::slice::from_raw_parts_mut(new_pg as *mut u8, (*fmt).pg_size as usize),
        2,
        (pos - (*fmt).row_count_offset as i32 - 2 - (num_rows * 2)) as u32,
    );

    /* copy new page over old */
    if (*table).is_temp_table == 0 {
        std::ptr::copy_nonoverlapping(
            new_pg as *const u8,
            (*mdb).pg_buf.as_mut_ptr(),
            (*fmt).pg_size as usize,
        );
        // `owned_pg` (the non-temp page) drops at function end — no manual free.
    }

    num_rows as u16
}

/// int mdb_update_row(MdbTableDef *table)
pub unsafe fn mdb_update_row(mdb: &mut MdbHandle, table: &mut MdbTableDef) -> i32 {
    let mut row_start: i32 = 0;
    let row_end: i32;
    let mut col: *mut MdbColumn;
    let entry: *mut MdbCatalogEntry = &*(*table).entry as *const MdbCatalogEntry as *mut MdbCatalogEntry;
    let mdb: *mut MdbHandle = mdb;
    let mut fields: [MdbField; 256] = std::array::from_fn(|_| MdbField::default());
    let mut row_buffer: [u8; 4096] = [0; 4096];
    let mut old_row_size: usize = 0;
    let new_row_size: usize;
    let num_fields: i32;

    if (*mdb).f.as_ref().unwrap().borrow().writable == 0 {
        eprintln!("File is not open for writing");
        return 0;
    }
    mdb_find_row(
        &mut *mdb,
        (*table).cur_row as i32 - 1,
        &mut row_start,
        &mut old_row_size,
    );
    row_end = row_start + old_row_size as i32 - 1;

    row_start &= 0x0FFF; /* remove flags */

    mdb_debug!(
        MDB_DEBUG_WRITE,
        "page {} row {} start {} end {}",
        (*table).cur_phys_pg,
        (*table).cur_row as i32 - 1,
        row_start,
        row_end
    );
    if mdb_get_option(MDB_DEBUG_LIKE as u64) != 0 {
        mdb_buffer_dump(&(*mdb).pg_buf, row_start as usize, old_row_size);
    }

    for i in 0..(*table).num_cols {
        col = mdb_column(&(*table).columns, i as usize);
        if (*col).bound && mdb_is_col_indexed(&*table, i as i32) != 0 {
            eprintln!("Attempting to update column that is part of an index");
            return 0;
        }
    }
    num_fields = mdb_crack_row(&mut *mdb, table, row_start, old_row_size, fields.as_mut_ptr());
    if num_fields == -1 {
        eprintln!("Invalid row buffer, update will not occur");
        return 0;
    }

    if mdb_get_option(MDB_DEBUG_WRITE as u64) != 0 {
        /*
        for (i=0;i<num_fields;i++) {
            printf("col %d %d start %d siz %d fixed 5d\n", i, fields[i].colnum, fields[i].start, fields[i].siz, fields[i].is_fixed);
        } */
    }
    for i in 0..(*table).num_cols {
        col = mdb_column(&(*table).columns, i as usize);
        if (*col).bound {
            // The caller supplies the new value as already-encoded on-disk bytes
            // in the column's owned buffer; carry them through verbatim (the
            // packer's Binary passthrough writes them unchanged).
            let len = (*col).bound_len;
            let bound = &(*col).bound_value;
            fields[i as usize].value = MdbValue::Binary(bound[..len as usize].to_vec());
            fields[i as usize].siz = len;
        }
    }

    new_row_size = mdb_pack_row(
        &mut *mdb,
        table,
        row_buffer.as_mut_ptr(),
        num_fields as u32,
        fields.as_mut_ptr(),
    ) as usize;
    if mdb_get_option(MDB_DEBUG_WRITE as u64) != 0 {
        mdb_buffer_dump(&row_buffer, 0, new_row_size);
    }
    if new_row_size > (old_row_size as isize + mdb_pg_get_freespace(&mut *mdb) as isize) as usize {
        eprintln!("No space left on this page, update will not occur");
        return 0;
    }
    /* do it! */
    mdb_replace_row(
        &mut *mdb,
        table,
        (*table).cur_row as i32 - 1,
        row_buffer.as_mut_ptr() as *mut c_void,
        new_row_size as i32,
    );
    0 /* FIXME */
}

/// int mdb_replace_row(MdbTableDef *table, int row, void *new_row, int new_row_size)
pub unsafe fn mdb_replace_row(
    mdb: &mut MdbHandle,
    table: &mut MdbTableDef,
    row: i32,
    new_row: *mut c_void,
    new_row_size: i32,
) -> i32 {
    let entry: *mut MdbCatalogEntry = &*(*table).entry as *const MdbCatalogEntry as *mut MdbCatalogEntry;
    let mdb: *mut MdbHandle = mdb;
    let pg_size: i32 = (*(*mdb).fmt).pg_size as i32;
    let rco: i32 = (*(*mdb).fmt).row_count_offset as i32;
    let new_pg: *mut u8;
    let num_rows: u16;
    let mut row_start: i32 = 0;
    let mut row_size: usize = 0;
    let mut pos: i32;

    if mdb_get_option(MDB_DEBUG_WRITE as u64) != 0 {
        mdb_buffer_dump(&(*mdb).pg_buf, 0, 40);
        mdb_buffer_dump(&(*mdb).pg_buf, (pg_size - 160) as usize, 160);
    }
    mdb_debug!(
        MDB_DEBUG_WRITE,
        "updating row {} on page {}",
        row,
        (*table).cur_phys_pg
    );
    let mut new_pg_buf: Vec<u8> = mdb_new_data_pg(&*mdb, &*entry);
    new_pg = new_pg_buf.as_mut_ptr();

    num_rows = mdb_get_int16(&(*mdb).pg_buf, rco) as u16;
    mdb_put_int16(
        std::slice::from_raw_parts_mut(new_pg as *mut u8, pg_size as usize),
        rco as u32,
        num_rows as u32,
    );

    pos = pg_size;

    /* rows before */
    for i in 0..row {
        mdb_find_row(&mut *mdb, i, &mut row_start, &mut row_size);
        pos -= row_size as i32;
        std::ptr::copy_nonoverlapping(
            (*mdb).pg_buf.as_ptr().add(row_start as usize),
            (new_pg as *mut u8).add(pos as usize),
            row_size,
        );
        mdb_put_int16(
            std::slice::from_raw_parts_mut(new_pg as *mut u8, pg_size as usize),
            (rco + 2 + i * 2) as u32,
            pos as u32,
        );
    }

    /* our row */
    pos -= new_row_size;
    std::ptr::copy_nonoverlapping(
        new_row as *const u8,
        (new_pg as *mut u8).add(pos as usize),
        new_row_size as usize,
    );
    mdb_put_int16(
        std::slice::from_raw_parts_mut(new_pg as *mut u8, pg_size as usize),
        (rco + 2 + row * 2) as u32,
        pos as u32,
    );

    /* rows after */
    for i in row + 1..num_rows as i32 {
        mdb_find_row(&mut *mdb, i, &mut row_start, &mut row_size);
        pos -= row_size as i32;
        std::ptr::copy_nonoverlapping(
            (*mdb).pg_buf.as_ptr().add(row_start as usize),
            (new_pg as *mut u8).add(pos as usize),
            row_size,
        );
        mdb_put_int16(
            std::slice::from_raw_parts_mut(new_pg as *mut u8, pg_size as usize),
            (rco + 2 + i * 2) as u32,
            pos as u32,
        );
    }

    /* almost done, copy page over current */
    std::ptr::copy_nonoverlapping(
        new_pg as *const u8,
        (*mdb).pg_buf.as_mut_ptr(),
        pg_size as usize,
    );

    // `new_pg_buf` drops at function end — no manual free.

    let freespace = mdb_pg_get_freespace(&mut *mdb) as u32;
    mdb_put_int16(&mut (*mdb).pg_buf, 2, freespace);
    if mdb_get_option(MDB_DEBUG_WRITE as u64) != 0 {
        mdb_buffer_dump(&(*mdb).pg_buf, 0, 40);
        mdb_buffer_dump(&(*mdb).pg_buf, (pg_size - 160) as usize, 160);
    }
    /* drum roll, please */
    if mdb_write_pg(&mut *mdb, (*table).cur_phys_pg as u64) == 0 {
        eprintln!("write failed!");
        return 1;
    }
    0
}

/// static int mdb_add_row_to_leaf_pg(MdbTableDef *table, MdbIndex *idx, MdbIndexPage *ipg, MdbField *idx_fields, guint32 pgnum, guint16 rownum)
unsafe fn mdb_add_row_to_leaf_pg(
    mdb: &mut MdbHandle,
    table: &mut MdbTableDef,
    idx: &mut MdbIndex,
    ipg: &mut MdbIndexPage,
    idx_fields: *mut MdbField,
    pgnum: u32,
    rownum: u16,
) -> i32 {
    let entry: *mut MdbCatalogEntry = &*(*table).entry as *const MdbCatalogEntry as *mut MdbCatalogEntry;
    let mdb: *mut MdbHandle = mdb;
    let col: *mut MdbColumn;
    let mut pg_row: u32;
    let mut row: u16 = 0;
    let new_pg: *mut u8;
    let mut key_hash: [u8; 256] = [0; 256];
    let keycol: i32;

    let mut new_pg_buf: Vec<u8> = mdb_new_leaf_pg(&*mdb, &*entry);
    new_pg = new_pg_buf.as_mut_ptr();

    /* reinitial ipg pointers to start of page */
    mdb_index_page_reset(&*mdb, &mut *ipg);
    mdb_read_pg(&mut *mdb, (*ipg).pg as u64);

    /* do we support this index type yet? */
    if (*idx).num_keys > 1 {
        eprintln!("multikey indexes not yet supported, aborting");
        return 0;
    }
    keycol = (*idx).key_col_num[0] as i32;
    col = mdb_column(&(*table).columns, (keycol - 1) as usize);
    if (*col).is_fixed == 0 {
        eprintln!("variable length key columns not yet supported, aborting");
        return 0;
    }

    while mdb_index_find_next_on_page(&*mdb, &mut *ipg) != 0 {
        /* check for compressed indexes.  */
        if (*ipg).len < (*col).col_size + 1 {
            eprintln!("compressed indexes not yet supported, aborting");
            return 0;
        }

        pg_row = mdb_get_int32_msb(
            &(*mdb).pg_buf,
            (*ipg).offset + (*ipg).len - 4,
        ) as u32;
        /* guint32 pg = pg_row >> 8; */
        row = (pg_row & 0xff) as u16;
        /* unsigned char iflag = mdb->pg_buf[ipg->offset]; */

        /* turn the key hash back into a value */
        mdb_index_swap_n(
            (*mdb).pg_buf.as_mut_ptr().add(((*ipg).offset + 1) as usize),
            (*col).col_size,
            key_hash.as_mut_ptr(),
        );
        key_hash[((*col).col_size - 1) as usize] &= 0x7f;

        if mdb_get_option(MDB_DEBUG_WRITE as u64) != 0 {
            mdb_buffer_dump(
                &(*mdb).pg_buf,
                (*ipg).offset as usize,
                (*ipg).len as usize,
            );
            mdb_buffer_dump(
                &(*mdb).pg_buf,
                ((*ipg).offset + 1) as usize,
                (*col).col_size as usize,
            );
            mdb_buffer_dump(&key_hash, 0, (*col).col_size as usize);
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
        std::slice::from_raw_parts_mut(new_pg as *mut u8, (*(*mdb).fmt).pg_size as usize),
        2,
        ((*(*mdb).fmt).pg_size as i32 - (*ipg).offset) as u32,
    );
    //printf("offset = %d\n", ipg->offset);

    // Materialize the key column's on-disk bytes from its typed value
    // (mdb_index_swap_n reads col_size bytes from the source).
    let mut key_bytes = (*idx_fields.add(0)).value.to_disk_bytes((*col).col_type);
    key_bytes.resize((*col).col_size as usize, 0);
    mdb_index_swap_n(key_bytes.as_mut_ptr(), (*col).col_size, key_hash.as_mut_ptr());
    key_hash[0] |= 0x080;
    if mdb_get_option(MDB_DEBUG_WRITE as u64) != 0 {
        println!("key_hash");
        mdb_buffer_dump(&key_bytes, 0, (*col).col_size as usize);
        mdb_buffer_dump(&key_hash, 0, (*col).col_size as usize);
        println!("--------");
    }
    *(new_pg as *mut c_char).add((*ipg).offset as usize) = 0x7f;
    std::ptr::copy_nonoverlapping(
        key_hash.as_ptr(),
        (new_pg as *mut u8).add(((*ipg).offset + 1) as usize),
        (*col).col_size as usize,
    );
    pg_row = (pgnum << 8) | (((rownum as i32 - 1) & 0xff) as u32);
    mdb_put_int32_msb(
        std::slice::from_raw_parts_mut(new_pg as *mut u8, (*(*mdb).fmt).pg_size as usize),
        ((*ipg).offset + 5) as u32,
        pg_row,
    );
    (*ipg).idx_starts[row as usize] = ((*ipg).offset + (*ipg).len) as u16;
    row += 1;
    //ipg->idx_starts[row] = ipg->offset + ipg->len;
    if mdb_get_option(MDB_DEBUG_WRITE as u64) != 0 {
        mdb_buffer_dump(&(*mdb).pg_buf, 0, (*(*mdb).fmt).pg_size as usize);
    }
    std::ptr::copy_nonoverlapping(
        new_pg as *const u8,
        (*mdb).pg_buf.as_mut_ptr(),
        (*(*mdb).fmt).pg_size as usize,
    );
    mdb_index_pack_bitmap(&mut *mdb, &mut *ipg);
    if mdb_get_option(MDB_DEBUG_WRITE as u64) != 0 {
        mdb_buffer_dump(&(*mdb).pg_buf, 0, (*(*mdb).fmt).pg_size as usize);
    }
    // `new_pg_buf` drops at function end — no manual free.

    (*ipg).len
}
