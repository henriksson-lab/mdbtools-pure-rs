use crate::libmdb::data::mdb_find_row;
use crate::libmdb::dump::mdb_buffer_dump_stdout as mdb_buffer_dump;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::{
    mdb_clone_handle, mdb_get_byte, mdb_get_int16, mdb_get_int32, mdb_read_pg,
};
use crate::libmdb::index::{mdb_index_pack_bitmap, mdb_index_unpack_bitmap, mdb_read_indices};
use crate::libmdb::map::mdb_map_find_next_freepage;
use crate::libmdb::options::mdb_get_option;
use crate::libmdb::rc4::mdbi_rc4;

use crate::mdb_debug;
use crate::mdbtools::*;

fn is_jet3(mdb: &MdbHandle) -> bool {
    mdb.fmt.pg_size == 2048
}

/// void mdb_put_int16(void *buf, u32 offset, u32 value)
pub fn mdb_put_int16(buf: &mut [u8], offset: u32, value: u32) {
    if (offset as usize).saturating_add(2) > buf.len() {
        return;
    }
    let o = offset as usize;
    buf[o] = (value & 0xFF) as u8;
    buf[o + 1] = ((value >> 8) & 0xFF) as u8;
}

/// void _mdb_put_int16(void *buf, u32 offset, u32 value)
pub fn _mdb_put_int16(buf: &mut [u8], offset: u32, value: u32) {
    mdb_put_int16(buf, offset, value);
}

/// void mdb_put_int32(void *buf, u32 offset, u32 value)
pub fn mdb_put_int32(buf: &mut [u8], offset: u32, value: u32) {
    if (offset as usize).saturating_add(4) > buf.len() {
        return;
    }
    let o = offset as usize;
    buf[o] = (value & 0xFF) as u8;
    buf[o + 1] = ((value >> 8) & 0xFF) as u8;
    buf[o + 2] = ((value >> 16) & 0xFF) as u8;
    buf[o + 3] = ((value >> 24) & 0xFF) as u8;
}

/// void _mdb_put_int32(void *buf, u32 offset, u32 value)
pub fn _mdb_put_int32(buf: &mut [u8], offset: u32, value: u32) {
    mdb_put_int32(buf, offset, value);
}

/// void mdb_put_int32_msb(void *buf, u32 offset, u32 value)
pub fn mdb_put_int32_msb(buf: &mut [u8], offset: u32, value: u32) {
    if (offset as usize).saturating_add(4) > buf.len() {
        return;
    }
    let o = offset as usize;
    buf[o + 3] = (value & 0xFF) as u8;
    buf[o + 2] = ((value >> 8) & 0xFF) as u8;
    buf[o + 1] = ((value >> 16) & 0xFF) as u8;
    buf[o] = ((value >> 24) & 0xFF) as u8;
}

/// void _mdb_put_int32_mdb(void *buf, u32 offset, u32 value)
pub fn _mdb_put_int32_mdb(buf: &mut [u8], offset: u32, value: u32) {
    mdb_put_int32_msb(buf, offset, value);
}

/// ssize_t mdb_write_pg(MdbHandle *mdb, unsigned long pg)
pub fn mdb_write_pg(mdb: &mut MdbHandle, pg: u64) -> isize {
    use std::io::{Seek, SeekFrom, Write};

    // Bind-once: pull commonly-used fields out of `mdb`. We don't keep a `&mut
    // MdbHandle` around the whole body because we also need a `&mut MdbStream`
    // borrow from `mdb.f.stream`, which would alias.
    let pg_size = mdb.fmt.pg_size;
    if pg > u32::MAX as u64 || !(1..=MDB_PGSIZE as isize).contains(&pg_size) {
        return 0;
    }
    let offset = pg * pg_size as u64;
    // For an encrypted page, work on an owned copy (was `g_memdup`); otherwise
    // write the page buffer in place. Decide and (if encrypted) build the copy
    // up front, while we still hold `mdb`, so the later stream borrow can be
    // independent of `mdb`'s field borrows.
    // Clone the Rc so the stream borrow is independent of `mdb`'s field borrows.
    let Some(f_rc) = mdb.f.clone() else {
        return 0;
    };
    let Ok(mut fb) = f_rc.try_borrow_mut() else {
        return 0;
    };
    if fb.writable == 0 {
        return 0;
    }
    let db_key = fb.db_key;
    let enc_buf: Option<Vec<u8>> = if pg != 0 && db_key != 0 {
        let mut copy = mdb.pg_buf[..pg_size as usize].to_vec();
        // The C code passes the 4 raw bytes of the u32 key in native byte order.
        let tmp_key: [u8; 4] = (db_key ^ (pg as u32)).to_ne_bytes();
        mdbi_rc4(&tmp_key, &mut copy[..pg_size as usize]);
        Some(copy)
    } else {
        None
    };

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

    let write_slice: &[u8] = match &enc_buf {
        Some(b) => &b[..pg_size as usize],
        None => &mdb.pg_buf[..pg_size as usize],
    };
    let write_res = stream.write_all(write_slice);

    if let Err(e) = write_res {
        eprintln!("write: {}", e);
        return 0;
    }
    mdb.cur_pos = 0;
    pg_size
}

/// static int mdb_is_col_indexed(MdbTableDef *table, int colnum)
fn mdb_is_col_indexed(table: &MdbTableDef, colnum: i32) -> i32 {
    for idx in &table.indices {
        for j in 0..idx.num_keys.min(MDB_MAX_IDX_COLS as u32) {
            if idx.key_col_num[j as usize] as i32 == colnum + 1 {
                return 1;
            }
        }
    }
    0
}

/// static int mdb_crack_row4(MdbHandle *mdb, unsigned int row_start, unsigned int row_end, unsigned int bitmask_sz, unsigned int row_var_cols, unsigned int *var_col_offsets)
fn mdb_crack_row4(
    mdb: &mut MdbHandle,
    row_start: u32,
    row_end: u32,
    bitmask_sz: u32,
    row_var_cols: u32,
    var_col_offsets: &mut [u32],
) -> i32 {
    if bitmask_sz + 4 + row_var_cols * 2 + 2 > row_end - row_start + 1 {
        return 0;
    }

    for i in 0..row_var_cols + 1 {
        var_col_offsets[i as usize] =
            mdb_get_int16(&mdb.pg_buf, (row_end - bitmask_sz - 3 - (i * 2)) as i32) as u32;
    }

    1
}

/// static int mdb_crack_row3(MdbHandle *mdb, unsigned int row_start, unsigned int row_end, unsigned int bitmask_sz, unsigned int row_var_cols, unsigned int *var_col_offsets)
fn mdb_crack_row3(
    mdb: &mut MdbHandle,
    row_start: u32,
    row_end: u32,
    bitmask_sz: u32,
    row_var_cols: u32,
    var_col_offsets: &mut [u32],
) -> i32 {
    let mut num_jumps: u32;
    let mut jumps_used: u32;

    let row_len: u32 = row_end - row_start + 1;
    num_jumps = (row_len - 1) / 256;
    if bitmask_sz + num_jumps + row_var_cols + 3 > row_len {
        return 0;
    }
    let col_ptr: u32 = row_end - bitmask_sz - num_jumps - 1;
    /* If last jump is a dummy value, ignore it */
    if (col_ptr - row_start - row_var_cols) / 256 < num_jumps {
        num_jumps -= 1;
    }

    if bitmask_sz + num_jumps + 1 > row_end {
        return 0;
    }

    if col_ptr >= mdb.fmt.pg_size as u32 || col_ptr < row_var_cols {
        return 0;
    }

    jumps_used = 0;
    for i in 0..row_var_cols + 1 {
        while (jumps_used < num_jumps)
            && (i == mdb.pg_buf[(row_end - bitmask_sz - jumps_used - 1) as usize] as u32)
        {
            jumps_used += 1;
        }
        var_col_offsets[i as usize] =
            mdb.pg_buf[(col_ptr - i) as usize] as u32 + (jumps_used * 256);
    }

    1
}

/// Borrow `siz` bytes of the page buffer starting at `off`, clamped to the
/// buffer bounds. The C code stored a bare pointer and only validated the
/// range afterwards; decoding eagerly means we must not index out of bounds on
/// a malformed row (callers such as `prindex` deliberately over-state the row
/// size), so clamp here and let the post-decode guard reject the row.
fn pg_field_slice(mdb: &MdbHandle, off: usize, siz: i32) -> &[u8] {
    let len = mdb.pg_buf.len();
    let start = off.min(len);
    let end = (off + siz.max(0) as usize).min(len);
    &mdb.pg_buf[start..end.max(start)]
}

/// int mdb_crack_row(MdbTableDef *table, int row_start, size_t row_size, MdbField *fields)
pub fn mdb_crack_row(
    mdb: &mut MdbHandle,
    table: &mut MdbTableDef,
    row_start: i32,
    row_size: usize,
    fields: &mut [MdbField],
) -> i32 {
    let mut row_var_cols: u32 = 0;
    let row_cols: u32;
    // Offset into `(*mdb).pg_buf` where the null bitmask begins (was a raw
    // `*mut u8` aliasing the page buffer).

    // Local scratch buffer for variable column offsets. Owned by this Vec so it
    // is freed automatically on every exit path (was libc::malloc/free in C).
    let mut var_col_offsets: Vec<u32> = Vec::new();
    let mut fixed_cols_found: u32;

    let col_count_size: u32;
    if row_start < 0
        || row_size == 0
        || row_size > mdb.pg_buf.len()
        || row_start as usize + row_size > mdb.fmt.pg_size as usize
        || table.num_cols as usize > fields.len().min(table.columns.len())
        || mdb.f.is_none()
    {
        return -1;
    }
    let row_end: u32 = (row_start as u32) + (row_size as u32) - 1;

    if mdb_get_option(MDB_DEBUG_ROW as u64) != 0 {
        mdb_buffer_dump(&mdb.pg_buf, row_start as usize, row_size);
    }

    if is_jet3(&*mdb) {
        row_cols = mdb_get_byte(&mdb.pg_buf, row_start) as u32;
        col_count_size = 1;
    } else {
        row_cols = mdb_get_int16(&mdb.pg_buf, row_start) as u32;
        col_count_size = 2;
    }

    let bitmask_sz: u32 = row_cols.div_ceil(8);
    if (bitmask_sz + col_count_size) as usize > row_size {
        eprintln!("warning: Invalid page buffer detected in mdb_crack_row.");
        return -1;
    }

    let nullmask_off: usize = (row_end - bitmask_sz + 1) as usize;

    /* read table of variable column locations */
    if (bitmask_sz + 2 * col_count_size) as usize <= row_size
        && table
            .columns
            .iter()
            .any(|c| c.is_fixed == 0 && c.col_num >= 0 && (c.col_num as u32) < row_cols)
    {
        row_var_cols = if is_jet3(&*mdb) {
            mdb_get_byte(&mdb.pg_buf, (row_end - bitmask_sz) as i32) as u32
        } else {
            mdb_get_int16(&mdb.pg_buf, (row_end - bitmask_sz - 1) as i32) as u32
        };
        if row_var_cols > row_cols || row_var_cols as usize > row_size {
            return -1;
        }
        var_col_offsets = vec![0; (row_var_cols + 1) as usize];
        let success = if row_var_cols == 0 {
            1
        } else if is_jet3(&*mdb) {
            mdb_crack_row3(
                &mut *mdb,
                row_start as u32,
                row_end,
                bitmask_sz,
                row_var_cols,
                &mut var_col_offsets,
            )
        } else {
            mdb_crack_row4(
                &mut *mdb,
                row_start as u32,
                row_end,
                bitmask_sz,
                row_var_cols,
                &mut var_col_offsets,
            )
        };
        if success == 0 {
            eprintln!("warning: Invalid page buffer detected in mdb_crack_row.");
            return -1;
        }
    }

    fixed_cols_found = 0;
    let row_fixed_cols: u32 = row_cols - row_var_cols;

    if mdb_get_option(MDB_DEBUG_ROW as u64) != 0 {
        println!("bitmask_sz {}", bitmask_sz);
        println!("row_var_cols {}", row_var_cols);
        println!("row_fixed_cols {}", row_fixed_cols);
    }

    for i in 0..table.num_cols {
        let col_start: u32;
        let col = &table.columns[i as usize];
        let f = &mut fields[i as usize];
        f.colnum = i as i32;
        f.is_fixed = col.is_fixed;
        if col.col_num < 0 || col.col_num as u32 >= row_cols {
            f.start = 0;
            f.siz = 0;
            f.value = MdbValue::Null;
            f.is_null = 1;
            continue;
        }
        let byte_num: u32 = (col.col_num / 8) as u32;
        let bit_num: u32 = (col.col_num % 8) as u32;
        /* logic on nulls is reverse, 1 is not null, 0 is null */
        f.is_null = if mdb.pg_buf[nullmask_off + byte_num as usize] & (1 << bit_num) != 0 {
            0
        } else {
            1
        };

        if f.is_fixed != 0 && (fixed_cols_found < row_fixed_cols) {
            if col.fixed_offset < 0 {
                return -1;
            }
            col_start = (col.fixed_offset as u32) + col_count_size;
            let off = (row_start as u32 + col_start) as usize;
            let siz = col.col_size;
            if siz < 0 || off + siz as usize > row_start as usize + row_size {
                return -1;
            }
            f.start = off as i32;
            f.value = MdbValue::decode(col.col_type, pg_field_slice(&*mdb, off, siz));
            f.siz = siz;
            fixed_cols_found += 1;
        /* Use col->var_col_num because a deleted column is still
         * present in the variable column offsets table for the row */
        } else if f.is_fixed == 0 && (col.var_col_num < row_var_cols) {
            col_start = var_col_offsets[col.var_col_num as usize];
            let off = (row_start as u32 + col_start) as usize;
            let siz =
                var_col_offsets[(col.var_col_num + 1) as usize].wrapping_sub(col_start) as i32;
            if siz < 0 || off + siz as usize > row_start as usize + row_size {
                return -1;
            }
            f.start = off as i32;
            f.value = MdbValue::decode(col.col_type, pg_field_slice(&*mdb, off, siz));
            f.siz = siz;
        } else {
            f.start = 0;
            f.value = MdbValue::Null;
            f.siz = 0;
            f.is_null = 1;
        }
        if f.start.wrapping_add(f.siz) as usize > row_start as usize + row_size {
            eprintln!(
                "warning: Invalid data location detected in mdb_crack_row. Table:{} Column:{}",
                table.name_str(),
                i
            );
            return -1;
        }
    }

    drop(var_col_offsets);
    row_cols as i32
}

/// static int mdb_pack_null_mask(unsigned char *buffer, int num_fields, MdbField *fields)
fn mdb_pack_null_mask(buffer: &mut [u8], num_fields: i32, fields: &[MdbField]) -> i32 {
    let mut pos: i32 = 0;
    let mut bit: i32 = 0;
    let mut byte: i32 = 0;

    /* 'Not null' bitmap */
    for i in 0..num_fields {
        /* column is null if bit is clear (0) */
        if fields[i as usize].is_null == 0 {
            byte |= 1 << bit;
            //printf("%d %d %d %d\n", i, bit, 1 << bit, byte);
        }
        bit += 1;
        if bit == 8 {
            buffer[pos as usize] = byte as u8;
            pos += 1;
            bit = 0;
            byte = 0;
        }
    }
    /* if we've written any bits to the current byte, flush it */
    if bit != 0 {
        buffer[pos as usize] = byte as u8;
        pos += 1;
    }

    pos
}

/// Re-encode field `i`'s typed value to the on-disk bytes the packer writes
/// into the row buffer (inverse of the decode in `mdb_crack_row`).
fn field_disk_bytes(table: &MdbTableDef, fields: &[MdbField], i: u32) -> Vec<u8> {
    let col = &table.columns[i as usize];
    fields[i as usize].value.to_disk_bytes(col.col_type)
}

/// static int mdb_pack_row4(MdbTableDef *table, unsigned char *row_buffer, unsigned int num_fields, MdbField *fields)
fn mdb_pack_row4(
    table: &mut MdbTableDef,
    row_buffer: &mut [u8],
    num_fields: u32,
    fields: &mut [MdbField],
) -> i32 {
    let mut pos: u32 = 0;
    let mut var_cols: u32 = 0;

    row_buffer[pos as usize] = (num_fields & 0xff) as u8;
    pos += 1;
    row_buffer[pos as usize] = ((num_fields >> 8) & 0xff) as u8;
    pos += 1;

    /* Fixed length columns */
    for i in 0..num_fields {
        if fields[i as usize].is_fixed != 0 {
            fields[i as usize].offset = pos as i32;
            if fields[i as usize].is_null == 0 {
                let disk = field_disk_bytes(table, fields, i);
                let n = (fields[i as usize].siz as usize).min(disk.len());
                row_buffer[pos as usize..pos as usize + n].copy_from_slice(&disk[..n]);
            }
            pos += fields[i as usize].siz as u32;
        }
    }
    /* For tables without variable-length columns */
    if table.num_var_cols == 0 {
        pos +=
            mdb_pack_null_mask(&mut row_buffer[pos as usize..], num_fields as i32, fields) as u32;
        return pos as i32;
    }
    /* Variable length columns */
    for i in 0..num_fields {
        if fields[i as usize].is_fixed == 0 {
            var_cols += 1;
            fields[i as usize].offset = pos as i32;
            if fields[i as usize].is_null == 0 {
                let disk = field_disk_bytes(table, fields, i);
                let n = (fields[i as usize].siz as usize).min(disk.len());
                row_buffer[pos as usize..pos as usize + n].copy_from_slice(&disk[..n]);
                pos += fields[i as usize].siz as u32;
            }
        }
    }
    /* EOD */
    row_buffer[pos as usize] = (pos & 0xff) as u8;
    row_buffer[(pos + 1) as usize] = ((pos >> 8) & 0xff) as u8;
    pos += 2;

    /* Offsets of the variable-length columns */
    let mut i = num_fields;
    while i > 0 {
        if fields[(i - 1) as usize].is_fixed == 0 {
            row_buffer[pos as usize] = (fields[(i - 1) as usize].offset & 0xff) as u8;
            pos += 1;
            row_buffer[pos as usize] = ((fields[(i - 1) as usize].offset >> 8) & 0xff) as u8;
            pos += 1;
        }
        i -= 1;
    }
    /* Number of variable-length columns */
    row_buffer[pos as usize] = (var_cols & 0xff) as u8;
    pos += 1;
    row_buffer[pos as usize] = ((var_cols >> 8) & 0xff) as u8;
    pos += 1;

    pos += mdb_pack_null_mask(&mut row_buffer[pos as usize..], num_fields as i32, fields) as u32;
    pos as i32
}

/// static int mdb_pack_row3(MdbTableDef *table, unsigned char *row_buffer, unsigned int num_fields, MdbField *fields)
fn mdb_pack_row3(
    table: &mut MdbTableDef,
    row_buffer: &mut [u8],
    num_fields: u32,
    fields: &mut [MdbField],
) -> i32 {
    let mut pos: u32 = 0;
    let mut var_cols: u32 = 0;

    row_buffer[pos as usize] = num_fields as u8;
    pos += 1;

    /* Fixed length columns */
    for i in 0..num_fields {
        if fields[i as usize].is_fixed != 0 {
            fields[i as usize].offset = pos as i32;
            if fields[i as usize].is_null == 0 {
                let disk = field_disk_bytes(table, fields, i);
                let n = (fields[i as usize].siz as usize).min(disk.len());
                row_buffer[pos as usize..pos as usize + n].copy_from_slice(&disk[..n]);
            }
            pos += fields[i as usize].siz as u32;
        }
    }
    /* For tables without variable-length columns */
    if table.num_var_cols == 0 {
        pos +=
            mdb_pack_null_mask(&mut row_buffer[pos as usize..], num_fields as i32, fields) as u32;
        return pos as i32;
    }
    /* Variable length columns */
    for i in 0..num_fields {
        if fields[i as usize].is_fixed == 0 {
            var_cols += 1;
            fields[i as usize].offset = pos as i32;
            if fields[i as usize].is_null == 0 {
                let disk = field_disk_bytes(table, fields, i);
                let n = (fields[i as usize].siz as usize).min(disk.len());
                row_buffer[pos as usize..pos as usize + n].copy_from_slice(&disk[..n]);
                pos += fields[i as usize].siz as u32;
            }
        }
    }

    // Local scratch buffer for the high bytes of variable-column offsets,
    // owned by this Vec (was libc::malloc/free in C).
    let mut offset_high: Vec<u8> = vec![0; (var_cols + 1) as usize];
    offset_high[0] = ((pos >> 8) & 0xff) as u8;
    let mut j: u32 = 1;

    /* EOD */
    row_buffer[pos as usize] = (pos & 0xff) as u8;
    pos += 1;

    /* Variable length column offsets */
    let mut i = num_fields;
    while i > 0 {
        if fields[(i - 1) as usize].is_fixed == 0 {
            row_buffer[pos as usize] = (fields[(i - 1) as usize].offset & 0xff) as u8;
            pos += 1;
            offset_high[j as usize] = ((fields[(i - 1) as usize].offset >> 8) & 0xff) as u8;
            j += 1;
        }
        i -= 1;
    }

    /* Dummy jump table entry */
    if (offset_high[0] as u32) < (pos + num_fields.div_ceil(8) - 1) / 255 {
        row_buffer[pos as usize] = 0xff;
        pos += 1;
    }
    // Emit one entry for every 256-byte boundary. One field can span
    // several boundaries, including before the first variable field.
    for i in 0..=var_cols {
        let next = offset_high.get(i as usize + 1).copied().unwrap_or_default();
        for _ in next..offset_high[i as usize] {
            row_buffer[pos as usize] = (var_cols - i) as u8;
            pos += 1;
        }
    }

    row_buffer[pos as usize] = var_cols as u8;
    pos += 1;

    pos += mdb_pack_null_mask(&mut row_buffer[pos as usize..], num_fields as i32, fields) as u32;
    pos as i32
}

/// int mdb_pack_row(MdbTableDef *table, unsigned char *row_buffer, int unsigned num_fields, MdbField *fields)
pub fn mdb_pack_row(
    mdb: &mut MdbHandle,
    table: &mut MdbTableDef,
    row_buffer: &mut [u8],
    num_fields: u32,
    fields: &[MdbField],
) -> i32 {
    // The packer mutates per-field scratch (`.offset`, plus temp-table fixups);
    // these are internal to packing and not read back by callers, so work on an
    // owned copy to keep the public input immutable.
    let n = num_fields as usize;
    if n == 0 || n > MDB_MAX_COLS || n > table.columns.len().min(fields.len()) || mdb.f.is_none() {
        return 0;
    }
    let mut fields = fields[..n].to_vec();
    if table.is_temp_table != 0 {
        for i in 0..num_fields {
            let c = &table.columns[i as usize];
            fields[i as usize].is_null = if fields[i as usize].value.is_set() {
                0
            } else {
                1
            };
            fields[i as usize].colnum = i as i32;
            fields[i as usize].is_fixed = c.is_fixed;
            if (c.col_type != MDB_TEXT) && (c.col_type != MDB_MEMO) {
                fields[i as usize].siz = c.col_size;
            }
        }
    }
    // Stage the row so a failed pack never leaves a half-written output.
    // Allow room for all offsets, jumps and null bits beyond a full page.
    let mut total = 0usize;
    for field in &fields {
        if field.siz < 0 || field.siz as usize > MDB_PGSIZE {
            return 0;
        }
        total += field.siz as usize;
    }
    if total > mdb.fmt.pg_size as usize {
        return 0;
    }
    let mut staged = [0u8; MDB_PGSIZE + 3 * MDB_MAX_COLS + 32];
    let len = if is_jet3(mdb) {
        if n > 255 {
            return 0;
        }
        mdb_pack_row3(table, &mut staged, num_fields, &mut fields)
    } else {
        mdb_pack_row4(table, &mut staged, num_fields, &mut fields)
    };
    if len as usize > row_buffer.len().min(mdb.fmt.pg_size as usize) {
        return 0;
    }
    row_buffer[..len as usize].copy_from_slice(&staged[..len as usize]);
    len
}

/// int mdb_pg_get_freespace(MdbHandle *mdb)
pub fn mdb_pg_get_freespace(mdb: &mut MdbHandle) -> i32 {
    let row_count_offset: i32 = mdb.fmt.row_count_offset as i32;

    let rows: i32 = mdb_get_int16(&mdb.pg_buf, row_count_offset);
    let free_start: i32 = row_count_offset + 2 + (rows * 2);
    let free_end = if rows == 0 {
        mdb.fmt.pg_size as i32
    } else {
        mdb_get_int16(&mdb.pg_buf, row_count_offset + rows * 2) & 0xfff
    };
    if free_end > mdb.fmt.pg_size as i32 || free_end < free_start {
        return 0;
    }
    mdb_debug!(
        MDB_DEBUG_WRITE,
        "free space left on page = {}",
        free_end - free_start
    );
    free_end - free_start
}

/// void *mdb_new_leaf_pg(MdbCatalogEntry *entry)
pub fn mdb_new_leaf_pg(mdb: &MdbHandle, entry: &MdbCatalogEntry) -> Vec<u8> {
    let pg_size = mdb.fmt.pg_size as usize;
    let mut new_pg: Vec<u8> = vec![0u8; pg_size];

    mdb_put_int16(&mut new_pg, 0, 0x0104);
    mdb_put_int32(&mut new_pg, 4, entry.table_pg as u32);

    new_pg
}

/// void *mdb_new_data_pg(MdbCatalogEntry *entry)
pub fn mdb_new_data_pg(mdb: &MdbHandle, entry: &MdbCatalogEntry) -> Vec<u8> {
    let fmt: &MdbFormatConstants = mdb.fmt;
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

/// int mdb_update_indexes(MdbTableDef *table, int num_fields, MdbField *fields, u32 pgnum, u16 rownum)
pub fn mdb_update_indexes(
    mdb: &mut MdbHandle,
    table: &mut MdbTableDef,
    num_fields: i32,
    fields: &[MdbField],
    pgnum: u32,
    rownum: u16,
) -> i32 {
    if !mdb_read_indices(mdb, table) || num_fields as usize > fields.len() {
        return 0;
    }
    let Some(writes) = prepare_indexes(mdb, table, &fields[..num_fields as usize], pgnum, rownum)
    else {
        return 0;
    };
    commit_pages(mdb, &writes)
}

/// int mdb_init_index_chain(MdbTableDef *table, MdbIndex *idx)
pub fn mdb_init_index_chain(
    mdb: &mut MdbHandle,
    table: &mut MdbTableDef,
    idx: &mut MdbIndex,
) -> i32 {
    let Some(i) = table.indices.iter().position(|e| {
        e.index_num == idx.index_num && e.first_pg == idx.first_pg && e.index_type == idx.index_type
    }) else {
        return 0;
    };
    let mut handle = mdb_clone_handle(mdb);
    if idx.first_pg == 0 || mdb_read_pg(&mut handle, idx.first_pg.into()) == 0 {
        return 0;
    }
    table.scan_idx = Some(i);
    table.chain = Some(Box::default());
    table.mdbidx = Some(handle);
    1
}

/// int mdb_update_index(MdbTableDef *table, MdbIndex *idx, unsigned int num_fields, MdbField *fields, u32 pgnum, u16 rownum)
pub fn mdb_update_index(
    mdb: &mut MdbHandle,
    table: &mut MdbTableDef,
    idx: &mut MdbIndex,
    num_fields: u32,
    fields: &[MdbField],
    pgnum: u32,
    rownum: u16,
) -> i32 {
    let Some(fields) = fields.get(..num_fields as usize) else {
        return 0;
    };
    let Some(write) = prepare_leaf(mdb, table, idx, fields, pgnum, rownum) else {
        return 0;
    };
    commit_pages(mdb, &[write])
}

// Validate all affected pages before touching the stream. If an I/O failure
// interrupts a write, try to restore the previous pages in reverse order.
struct PageChange {
    page: u32,
    before: [u8; MDB_PGSIZE],
    after: [u8; MDB_PGSIZE],
}
impl PageChange {
    fn new(mdb: &MdbHandle) -> Self {
        Self {
            page: mdb.cur_pg,
            before: mdb.pg_buf,
            after: mdb.pg_buf,
        }
    }
}

fn commit_pages(mdb: &mut MdbHandle, writes: &[PageChange]) -> i32 {
    for (i, w) in writes.iter().enumerate() {
        mdb.pg_buf = w.after;
        mdb.cur_pg = w.page;
        if mdb_write_pg(mdb, w.page.into()) == 0 {
            for restore in writes[..=i].iter().rev() {
                mdb.pg_buf = restore.before;
                mdb.cur_pg = restore.page;
                if mdb_write_pg(mdb, restore.page.into()) == 0 {
                    eprintln!("Could not restore page {}", restore.page);
                    mdb.cur_pg = 0;
                }
            }
            return 0;
        }
    }
    1
}

// Only uncompressed, single-leaf integer primary keys can be maintained
// without implementing page splits, string collation or branch updates.
fn prepare_leaf(
    mdb: &mut MdbHandle,
    table: &MdbTableDef,
    idx: &MdbIndex,
    fields: &[MdbField],
    pgnum: u32,
    rownum: u16,
) -> Option<PageChange> {
    if idx.index_type != 1
        || idx.num_keys != 1
        || idx.flags as i32 & MDB_IDX_UNIQUE == 0
        || idx.key_col_order[0] != MDB_ASC as u8
        || idx.first_pg == 0
        || !(1..=0xffffff).contains(&pgnum)
        || rownum > 255
    {
        return None;
    }
    let ci = usize::try_from(idx.key_col_num[0]).ok()?.checked_sub(1)?;
    let col = table.columns.get(ci)?;
    let field = fields.get(ci)?;
    let width = match col.col_type {
        MDB_LONGINT => 4,
        MDB_INT => 2,
        _ => return None,
    };
    if field.is_null != 0 {
        return None;
    }
    let mut key = field.value.to_disk_bytes(col.col_type);
    if key.len() != width {
        return None;
    }
    key.reverse();
    key[0] ^= 0x80;
    key.insert(0, 0x7f);
    let len = key.len() + 4;
    if mdb_read_pg(mdb, idx.first_pg.into()) == 0
        || mdb.pg_buf[0] != MDB_PAGE_LEAF as u8
        || mdb_get_int32(&mdb.pg_buf, 4) as u64 != table.entry.table_pg
        || mdb.pg_buf[8..16] != [0; 8]
        || mdb.pg_buf[if is_jet3(mdb) { 20 } else { 24 }] != 0
    {
        return None;
    }
    let mut ipg = MdbIndexPage::default();
    let count = mdb_index_unpack_bitmap(mdb, &mut ipg) as usize;
    if count == 0 || count + 1 >= ipg.idx_starts.len() {
        return None;
    }
    let end = ipg.idx_starts[count - 1] as usize;
    if end + len > mdb.fmt.pg_size as usize {
        return None;
    }
    let mut at = end;
    for pair in ipg.idx_starts[..count].windows(2) {
        let start = pair[0] as usize;
        if pair[1] as usize != start + len || mdb.pg_buf[start] != 0x7f {
            return None;
        }
        match mdb.pg_buf[start..start + key.len()].cmp(&key) {
            std::cmp::Ordering::Equal => return None,
            std::cmp::Ordering::Greater => at = at.min(start),
            _ => {}
        }
    }
    let mut change = PageChange::new(mdb);
    ipg.idx_starts[count] = (end + len) as u16;
    ipg.idx_starts[count + 1] = 0;
    if mdb_index_pack_bitmap(mdb, &mut ipg) != 0 {
        return None;
    }
    change.after = mdb.pg_buf;
    mdb.pg_buf = change.before;
    change.after.copy_within(at..end, at + len);
    key.extend_from_slice(&((pgnum << 8) | u32::from(rownum)).to_be_bytes());
    change.after[at..at + len].copy_from_slice(&key);
    mdb_put_int16(
        &mut change.after,
        2,
        (mdb.fmt.pg_size as usize - end - len) as u32,
    );
    Some(change)
}

fn prepare_indexes(
    mdb: &mut MdbHandle,
    table: &MdbTableDef,
    fields: &[MdbField],
    pgnum: u32,
    rownum: u16,
) -> Option<Vec<PageChange>> {
    let mut writes = Vec::new();
    for idx in table.indices.iter().filter(|idx| idx.index_type != 2) {
        if !writes.is_empty() {
            return None;
        }
        writes.push(prepare_leaf(mdb, table, idx, fields, pgnum, rownum)?);
    }
    (writes.len() == table.num_real_idxs as usize).then_some(writes)
}

// The packer lays out fields in column order. A table with deleted or
// rearranged physical slots needs a different layout to preserve those gaps.
fn can_repack(table: &MdbTableDef, fields: &[MdbField]) -> bool {
    let mut fixed = 0i32;
    let mut variable = 0;
    for (i, (col, field)) in table.columns.iter().zip(fields).enumerate() {
        if col.col_num != i as i32
            || field.is_fixed != col.is_fixed
            || !(0..=MDB_PGSIZE as i32).contains(&field.siz)
        {
            return false;
        }
        if col.is_fixed != 0 {
            if field.siz != col.col_size || (field.siz > 0 && col.fixed_offset != fixed) {
                return false;
            }
            fixed += field.siz;
        } else {
            if col.var_col_num != variable {
                return false;
            }
            variable += 1;
        }
        if field.is_null == 0 && field.siz as usize > field.value.to_disk_bytes(col.col_type).len()
        {
            return false;
        }
    }
    variable == table.num_var_cols
}

/// Append a row, maintaining the table and index row counts on disk.
pub fn mdb_insert_row(
    mdb: &mut MdbHandle,
    table: &mut MdbTableDef,
    num_fields: i32,
    fields: &[MdbField],
) -> i32 {
    if !mdb
        .f
        .as_ref()
        .is_some_and(|f| f.try_borrow().is_ok_and(|f| f.writable != 0))
        || !mdb_read_indices(mdb, table)
        || num_fields as usize != table.columns.len()
        || num_fields as usize > fields.len()
        || table.entry.table_pg == 0
    {
        return 0;
    }
    let fields = &fields[..num_fields as usize];
    if !can_repack(table, fields) {
        return 0;
    }
    let mut row_buffer = [0; MDB_PGSIZE];
    let size = mdb_pack_row(mdb, table, &mut row_buffer, num_fields as u32, fields);
    if size <= 0 {
        return 0;
    }
    let pgnum = mdb_map_find_next_freepage(mdb, table, size + 2);
    if pgnum <= 0
        || mdb.pg_buf[0] != MDB_PAGE_DATA as u8
        || mdb_get_int32(&mdb.pg_buf, 4) as u64 != table.entry.table_pg
    {
        return 0;
    }
    let mut data = PageChange::new(mdb);
    let count = mdb_add_row_to_pg(mdb, table, &row_buffer, size);
    data.after = mdb.pg_buf;
    mdb.pg_buf = data.before;
    if !(1..=256).contains(&count) {
        return 0;
    }
    let Some(mut writes) = prepare_indexes(mdb, table, fields, pgnum as u32, count - 1) else {
        eprintln!("Cannot maintain index for this insert (unsupported layout, duplicate key or full page)");
        return 0;
    };
    if mdb_read_pg(mdb, table.entry.table_pg) == 0 || mdb.pg_buf[0] != MDB_PAGE_TABLE as u8 {
        return 0;
    }
    let mut header = PageChange::new(mdb);
    let pos = mdb.fmt.tab_num_rows_offset as i32;
    let Some(rows) = (mdb_get_int32(&header.before, pos) as u32).checked_add(1) else {
        return 0;
    };
    mdb_put_int32(&mut header.after, pos as u32, rows);
    if !writes.is_empty() {
        let offset = mdb.fmt.tab_cols_start_offset as i32;
        let Some(n) = (mdb_get_int32(&header.before, offset) as u32).checked_add(1) else {
            return 0;
        };
        mdb_put_int32(&mut header.after, offset as u32, n);
    }
    for (col, field) in table.columns.iter().zip(fields) {
        if col.is_long_auto != 0 && col.col_type == MDB_LONGINT && field.is_null == 0 {
            let bytes = field.value.to_disk_bytes(col.col_type);
            if bytes.len() != 4 {
                return 0;
            }
            let id = mdb_get_int32(&bytes, 0) as i32;
            if id > mdb_get_int32(&header.before, pos + 4) as i32 {
                mdb_put_int32(&mut header.after, (pos + 4) as u32, id as u32);
            }
        }
    }
    writes.push(header);
    writes.push(data);
    if commit_pages(mdb, &writes) == 0 {
        return 0;
    }
    table.num_rows = rows;
    for idx in &mut table.indices {
        if idx.index_type != 2 {
            idx.num_rows = idx.num_rows.saturating_add(1);
        }
    }
    1
}

/// u16 mdb_add_row_to_pg(MdbTableDef *table, unsigned char *row_buffer, int new_row_size)
pub fn mdb_add_row_to_pg(
    mdb: &mut MdbHandle,
    table: &mut MdbTableDef,
    row_buffer: &[u8],
    new_row_size: i32,
) -> u16 {
    let mut num_rows: i32;
    let mut pos: i32;
    let mut row_start: i32 = 0;
    let mut row_size: usize = 0;
    // `mdb_new_data_pg` only reads `entry.table_pg`; snapshot it so we don't
    // hold a borrow of `table.entry` across the `&mut table.temp_table_pages`
    // mutations below.
    let entry = MdbCatalogEntry {
        table_pg: table.entry.table_pg,
        ..MdbCatalogEntry::default()
    };
    let fmt: &'static MdbFormatConstants = mdb.fmt;
    let pg_size = fmt.pg_size as usize;
    let rco = fmt.row_count_offset as i32;

    if new_row_size <= 0
        || new_row_size as usize > row_buffer.len().min(pg_size)
        || new_row_size + rco + 4 > pg_size as i32
    {
        return 0;
    }
    let is_temp = table.is_temp_table != 0;

    // Build the page in an owned local buffer (`new_pg`), then write it back to
    // either the temp-page Vec or `mdb.pg_buf`. No raw aliasing of either.
    let mut new_pg: Vec<u8>;

    if is_temp {
        // Ensure there is a last page with room; push BEFORE editing.
        let need_new = if table.temp_table_pages.is_empty() {
            true
        } else {
            let last = table.temp_table_pages.last().unwrap();
            mdb_get_int16(last, 2) < new_row_size + 2
        };
        if need_new {
            table.temp_table_pages.push(mdb_new_data_pg(&*mdb, &entry));
        }
        // Take ownership of the last page to edit, put it back at the end.
        let last = table.temp_table_pages.last().unwrap();
        let count = mdb_get_int16(last, rco);
        let end = if count == 0 {
            pg_size as i32
        } else {
            mdb_get_int16(last, rco + count * 2)
        };
        if last.len() < pg_size || end > pg_size as i32 || end < rco + 4 + count * 2 + new_row_size
        {
            return 0;
        }
        new_pg = table.temp_table_pages.pop().unwrap();

        num_rows = mdb_get_int16(&new_pg, rco);
        pos = if num_rows == 0 {
            pg_size as i32
        } else {
            mdb_get_int16(&new_pg, rco + (num_rows * 2))
        };
    } else {
        /* is not a temp table */
        new_pg = mdb.pg_buf[..pg_size].to_vec();

        num_rows = mdb_get_int16(&mdb.pg_buf, rco);
        pos = pg_size as i32;

        /* copy existing rows */
        for i in 0..num_rows {
            if mdb_find_row(mdb, i, &mut row_start, &mut row_size) != 0
                || pos < row_size as i32 + rco + 4 + num_rows * 2 + new_row_size
            {
                return 0;
            }
            pos -= row_size as i32;
            let src = (row_start & 0xfff) as usize;
            let dst = pos as usize;
            new_pg[dst..dst + row_size].copy_from_slice(&mdb.pg_buf[src..src + row_size]);
            mdb_put_int16(
                &mut new_pg,
                (rco + 2 + (i * 2)) as u32,
                (pos | (row_start & 0xf000)) as u32,
            );
        }
    }

    /* add our new row */
    pos -= new_row_size;
    {
        let dst = pos as usize;
        new_pg[dst..dst + new_row_size as usize]
            .copy_from_slice(&row_buffer[..new_row_size as usize]);
    }
    /* add row to the row offset table */
    mdb_put_int16(&mut new_pg, (rco + 2 + (num_rows * 2)) as u32, pos as u32);

    /* update number rows on this page */
    num_rows += 1;
    mdb_put_int16(&mut new_pg, rco as u32, num_rows as u32);

    /* update the freespace */
    mdb_put_int16(&mut new_pg, 2, (pos - rco - 2 - (num_rows * 2)) as u32);

    if is_temp {
        // Put the edited page back where it came from.
        table.temp_table_pages.push(new_pg);
    } else {
        /* copy new page over old */
        mdb.pg_buf[..pg_size].copy_from_slice(&new_pg[..pg_size]);
        // `new_pg` (the non-temp page) drops at function end — no manual free.
    }

    num_rows as u16
}

/// int mdb_update_row(MdbTableDef *table)
pub fn mdb_update_row(mdb: &mut MdbHandle, table: &mut MdbTableDef) -> i32 {
    let mut row_start: i32 = 0;

    let mut fields: [MdbField; 256] = std::array::from_fn(|_| MdbField::default());
    let mut row_buffer: [u8; 4096] = [0; 4096];
    let mut old_row_size: usize = 0;

    if !mdb
        .f
        .as_ref()
        .is_some_and(|f| f.try_borrow().is_ok_and(|f| f.writable != 0))
    {
        eprintln!("File is not open for writing");
        return 0;
    }
    if table.index_start < 0 {
        return 0;
    }
    if table.num_idxs as usize != table.indices.len() {
        let pg = mdb.cur_pg;
        if pg == 0 || !mdb_read_indices(mdb, table) || mdb_read_pg(mdb, pg.into()) == 0 {
            return 0;
        }
    }
    if table.num_cols as usize > fields.len().min(table.columns.len())
        || table.cur_row == 0
        || table.cur_row > 1001
        || mdb_find_row(
            mdb,
            table.cur_row as i32 - 1,
            &mut row_start,
            &mut old_row_size,
        ) != 0
        || row_start & 0xc000 != 0
        || table.cur_phys_pg != mdb.cur_pg
    {
        return 0;
    }
    let row_end: i32 = row_start + old_row_size as i32 - 1;

    row_start &= 0x0FFF; /* remove flags */

    mdb_debug!(
        MDB_DEBUG_WRITE,
        "page {} row {} start {} end {}",
        table.cur_phys_pg,
        table.cur_row as i32 - 1,
        row_start,
        row_end
    );
    if mdb_get_option(MDB_DEBUG_LIKE as u64) != 0 {
        mdb_buffer_dump(&mdb.pg_buf, row_start as usize, old_row_size);
    }

    for i in 0..table.num_cols {
        let col = &table.columns[i as usize];
        if col.bound && mdb_is_col_indexed(table, i as i32) != 0 {
            eprintln!("Attempting to update column that is part of an index");
            return 0;
        }
    }
    let num_fields: i32 = mdb_crack_row(&mut *mdb, table, row_start, old_row_size, &mut fields);
    if num_fields < 0 || num_fields as u32 != table.num_cols {
        eprintln!("Invalid row buffer, update will not occur");
        return 0;
    }

    if mdb_get_option(MDB_DEBUG_WRITE as u64) != 0 {
        /*
        for (i=0;i<num_fields;i++) {
            printf("col %d %d start %d siz %d fixed 5d\n", i, fields[i].colnum, fields[i].start, fields[i].siz, fields[i].is_fixed);
        } */
    }
    for i in 0..table.num_cols {
        let col = &table.columns[i as usize];
        if col.bound {
            // The caller supplies the new value as already-encoded on-disk bytes
            // in the column's owned buffer; carry them through verbatim (the
            // packer's Binary passthrough writes them unchanged).
            let len = col.bound_len;
            let bound = &col.bound_value;
            if len as usize > bound.len()
                || col.col_type == MDB_BOOL
                || (col.is_fixed != 0 && len != col.col_size)
            {
                return 0;
            }
            fields[i as usize].is_null = 0;
            fields[i as usize].value = MdbValue::Binary(bound[..len as usize].to_vec());
            fields[i as usize].siz = len;
        }
    }

    if !can_repack(table, &fields) {
        return 0;
    }
    let new_row_size: usize = mdb_pack_row(
        &mut *mdb,
        table,
        &mut row_buffer,
        num_fields as u32,
        &fields,
    ) as usize;
    if new_row_size == 0 {
        return 0;
    }
    if mdb_get_option(MDB_DEBUG_WRITE as u64) != 0 {
        mdb_buffer_dump(&row_buffer, 0, new_row_size);
    }
    if new_row_size > (old_row_size as isize + mdb_pg_get_freespace(&mut *mdb) as isize) as usize {
        eprintln!("No space left on this page, update will not occur");
        return 0;
    }
    /* do it! */
    let status = mdb_replace_row(
        &mut *mdb,
        table,
        table.cur_row as i32 - 1,
        &row_buffer[..new_row_size],
        new_row_size as i32,
    );
    i32::from(status == 0)
}

/// int mdb_replace_row(MdbTableDef *table, int row, void *new_row, int new_row_size)
pub fn mdb_replace_row(
    mdb: &mut MdbHandle,
    table: &mut MdbTableDef,
    row: i32,
    new_row: &[u8],
    new_row_size: i32,
) -> i32 {
    let pg_size: i32 = mdb.fmt.pg_size as i32;
    let rco: i32 = mdb.fmt.row_count_offset as i32;

    let mut row_start: i32 = 0;
    let mut row_size: usize = 0;
    let mut pos: i32;

    if mdb_get_option(MDB_DEBUG_WRITE as u64) != 0 {
        mdb_buffer_dump(&mdb.pg_buf, 0, 40);
        mdb_buffer_dump(&mdb.pg_buf, (pg_size - 160) as usize, 160);
    }
    mdb_debug!(
        MDB_DEBUG_WRITE,
        "updating row {} on page {}",
        row,
        table.cur_phys_pg
    );
    // Build the page in an owned local buffer, then copy back over `pg_buf`.
    let mut new_pg = mdb.pg_buf[..pg_size as usize].to_vec();

    let num_rows: u16 = mdb_get_int16(&mdb.pg_buf, rco) as u16;
    mdb_put_int16(&mut new_pg, rco as u32, num_rows as u32);

    if !(0..num_rows as i32).contains(&row)
        || new_row_size <= 0
        || new_row_size as usize > new_row.len().min(pg_size as usize)
    {
        return 1;
    }
    pos = pg_size;
    let header = rco + 2 + 2 * num_rows as i32;
    for i in 0..num_rows as i32 {
        if mdb_find_row(mdb, i, &mut row_start, &mut row_size) != 0 {
            return 1;
        }
        let src = (row_start & 0xfff) as usize;
        let bytes = if i == row {
            &new_row[..new_row_size as usize]
        } else {
            &mdb.pg_buf[src..src + row_size]
        };
        if pos - header < bytes.len() as i32 {
            return 1;
        }
        pos -= bytes.len() as i32;
        new_pg[pos as usize..pos as usize + bytes.len()].copy_from_slice(bytes);
        mdb_put_int16(
            &mut new_pg,
            (rco + 2 + i * 2) as u32,
            (pos | (row_start & 0xf000)) as u32,
        );
    }
    mdb.pg_buf[..pg_size as usize].copy_from_slice(&new_pg[..pg_size as usize]);

    // `new_pg` drops at function end — no manual free.

    let freespace = mdb_pg_get_freespace(&mut *mdb) as u32;
    mdb_put_int16(&mut mdb.pg_buf, 2, freespace);
    if mdb_get_option(MDB_DEBUG_WRITE as u64) != 0 {
        mdb_buffer_dump(&mdb.pg_buf, 0, 40);
        mdb_buffer_dump(&mdb.pg_buf, (pg_size - 160) as usize, 160);
    }
    /* drum roll, please */
    if mdb_write_pg(&mut *mdb, table.cur_phys_pg as u64) == 0 {
        eprintln!("write failed!");
        return 1;
    }
    0
}
