use crate::libmdb::data::mdb_col_fixed_size;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::{
    mdb_clone_handle, mdb_close, mdb_get_int16, mdb_get_int32, mdb_get_int32_msb, mdb_read_alt_pg,
    mdb_read_pg,
};
use crate::libmdb::iconv::mdb_unicode2ascii;
use crate::libmdb::options::mdb_get_option;
use crate::libmdb::sargs::{mdb_test_sarg, mdb_test_string_bytes};
use crate::libmdb::table::{
    mdb_column, mdb_column_ref, read_pg_if_16, read_pg_if_32, read_pg_if_8, read_pg_if_n,
};
use crate::mdbtools::*;
use std::ptr::NonNull;

/// `IS_JET3(mdb)` macro: `mdb->f->jet_version==MDB_VER_JET3`
///
/// Takes a safe `&MdbHandle`. The inner file field is still a raw pointer
/// because the handle mirrors the C layout, but a live handle is expected to
/// own a valid `MdbFile`.
#[inline]
#[allow(non_snake_case)]
fn IS_JET3(mdb: &MdbHandle) -> bool {
    mdb.f.as_ref().unwrap().borrow().jet_version == MDB_VER_JET3 as u32
}

/// Index text translation table.
pub static idx_to_text: [u8; 256] = [
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, /* 0-7     0x00-0x07 */
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, /* 8-15    0x09-0x0f */
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, /* 16-23   0x10-0x17 */
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, /* 24-31   0x19-0x1f */
    b' ', 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, /* 32-39   0x20-0x27 */
    0x00, 0x00, 0x00, 0x00, 0x00, b' ', b' ', 0x00, /* 40-47   0x29-0x2f */
    b'V', b'W', b'X', b'Y', b'Z', b'[', b'\\', b']', /* 48-55   0x30-0x37 */
    b'^', b'_', 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, /* 56-63   0x39-0x3f */
    0x00, b'`', b'a', b'b', b'd', b'f', b'g', b'h', /* 64-71   0x40-0x47 */
    b'i', b'j', b'k', b'l', b'm', b'o', b'p', b'r', /* 72-79   0x49-0x4f  H */
    b's', b't', b'u', b'v', b'w', b'x', b'z', b'{', /* 80-87   0x50-0x57  P */
    b'|', b'}', b'~', b'5', b'6', b'7', b'8', b'9', /* 88-95   0x59-0x5f */
    0x00, b'`', b'a', b'b', b'd', b'f', b'g', b'h', /* 96-103  0x60-0x67 */
    b'i', b'j', b'k', b'l', b'm', b'o', b'p', b'r', /* 014-111 0x69-0x6f  h */
    b's', b't', b'u', b'v', b'w', b'x', b'z', b'{', /* 112-119 0x70-0x77  p */
    b'|', b'}', b'~', 0x00, 0x00, 0x00, 0x00, 0x00, /* 120-127 0x78-0x7f */
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, /* 128-135 0x80-0x87 */
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, /* 0x88-0x8f */
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, /* 0x90-0x97 */
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, /* 0x98-0x9f */
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, /* 0xa0-0xa7 */
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, /* 0xa8-0xaf */
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, /* 0xb0-0xb7 */
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, /* 0xb8-0xbf */
    0x00, 0x00, 0x00, 0x00, 0x00, b'`', 0x00, 0x00, /* 0xc0-0xc7 */
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, /* 0xc8-0xcf */
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, /* 0xd0-0xd7 */
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, /* 0xd8-0xdf */
    0x00, b'`', 0x00, b'`', b'`', b'`', 0x00, 0x00, /* 0xe0-0xe7 */
    b'f', b'f', 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, /* 0xe8-0xef */
    0x00, 0x00, 0x00, b'r', 0x00, 0x00, b'r', 0x00, /* 0xf0-0xf7 */
    0x81, 0x00, 0x00, 0x00, b'x', 0x00, 0x00, 0x00, /* 0xf8-0xff */
];

/* This table doesn't really work accurately, as it is missing
 * a lot of special processing, therefore do not use!
 * This is just some kind of fallback if MSWSTR cannot be used
 * for whatever reason and may not work for most indexes, i.e.
 * those containing hyphens etc.
 */
/// Linguistic index text translation table.
pub static idx_to_text_ling: [u8; 256] = [
    0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, /* 0-7      0x00-0x07 */
    0x01, 0x08, 0x08, 0x08, 0x08, 0x08, 0x01, 0x01, /* 8-15     0x08-0x0F */
    0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, /* 16-23    0x10-0x17 */
    0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, /* 24-31    0x18-0x1F */
    0x07, 0x09, 0x0A, 0x0C, 0x0E, 0x10, 0x12, 0x01, /* 32-39    0x20-0x27 */
    0x14, 0x16, 0x18, b',', 0x1A, 0x01, 0x1C, 0x1E, /* 40-47    0x28-0x2F */
    b'6', b'8', b':', b'<', b'>', b'@', b'B', b'D', /* 48-55    0x30-0x37 */
    b'F', b'H', b' ', b'"', b'.', b'0', b'2', b'$', /* 56-63    0x38-0x3F */
    b'&', b'J', b'L', b'M', b'O', b'Q', b'S', b'U', /* 64-71    0x40-0x47 */
    b'W', b'Y', b'[', b'\\', b'^', b'`', b'b', b'd', /* 72-79    0x48-0x4F */
    b'f', b'h', b'i', b'k', b'm', b'o', b'q', b's', /* 80-87    0x50-0x57 */
    b'u', b'v', b'x', b'\'', b')', b'*', b'+', b'+', /* 88-95    0x58-0x5F */
    b'+', b'J', b'L', b'M', b'O', b'Q', b'S', b'U', /* 96-103   0x60-0x67 */
    b'W', b'Y', b'[', b'\\', b'^', b'`', b'b', b'd', /* 104-111  0x68-0x6F */
    b'f', b'h', b'i', b'k', b'm', b'o', b'q', b's', /* 112-119  0x70-0x77 */
    b'u', b'v', b'x', b'+', b'+', b'+', b'+', 0x01, /* 120-127  0x78-0x7F */
    0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, /* 128-135  0x80-0x87 */
    0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, /* 136-143  0x88-0x8F */
    0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, /* 144-151  0x90-0x97 */
    0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, /* 152-159  0x98-0x9F */
    0x08, b'+', b'4', b'4', b'4', b'4', b'+', b'4', /* 160-167  0xA0-0xA7 */
    b'+', b'4', b'J', b'3', b'4', 0x01, b'4', b'+', /* 168-175  0xA8-0xAF */
    b'4', b'3', b':', b'<', b'+', b'4', b'4', b'4', /* 176-183  0xB0-0xB7 */
    b'+', b'8', b'd', b'3', b'7', b'7', b'7', b'+', /* 184-191  0xB8-0xBF */
    b'J', b'J', b'J', b'J', b'J', b'J', b'J', b'M', /* 192-199  0xC0-0xC7 */
    b'Q', b'Q', b'Q', b'Q', b'Y', b'Y', b'Y', b'Y', /* 200-207  0xC8-0xCF */
    b'O', b'b', b'd', b'd', b'd', b'd', b'd', b'3', /* 208-215  0xD0-0xD7 */
    b'd', b'o', b'o', b'o', b'o', b'v', b'm', b'k', /* 216-223  0xD8-0xDF */
    b'J', b'J', b'J', b'J', b'J', b'J', b'J', b'M', /* 224-231  0xE0-0xE7 */
    b'Q', b'Q', b'Q', b'Q', b'Y', b'Y', b'Y', b'Y', /* 232-239  0xE8-0xEF */
    b'O', b'b', b'd', b'd', b'd', b'd', b'd', b'3', /* 240-247  0xF0-0xF7 */
    b'd', b'o', b'o', b'o', b'o', b'v', b'm', b'v', /* 248-255  0xF8-0xFF */
];

/// Index a table's index list, returning the raw `*mut MdbIndex` element.
#[inline]
pub fn mdb_index(idxs: &[MdbIndex], i: usize) -> *mut MdbIndex {
    &idxs[i] as *const MdbIndex as *mut MdbIndex
}

/// Safe shared-reference accessor for a table's index list element.
#[inline]
pub fn mdb_index_ref(idxs: &[MdbIndex], i: usize) -> &MdbIndex {
    &idxs[i]
}

/// Returns `true` on success, `false` on read failure (no caller inspects the
/// result; the old C API returned the index array pointer / NULL).
pub fn mdb_read_indices(mdb: &mut MdbHandle, table: &mut MdbTableDef) -> bool {
    let fmt: &'static MdbFormatConstants = (*mdb).fmt;
    let mut j: u32;
    let mut key_num;
    let mut col_num: i32;
    let mut cleaned_col_num: i32;
    let mut cur_pos: i32;
    let mut name_sz: i32;
    let idx2_sz: i32;
    let type_offset: i32;
    let index_start_pg: i32 = (*mdb).cur_pg as i32;

    table.indices.clear();

    if IS_JET3(&*mdb) {
        cur_pos = table.index_start + 39 * table.num_real_idxs as i32;
        idx2_sz = 20;
        type_offset = 19;
    } else {
        cur_pos = table.index_start + 52 * table.num_real_idxs as i32;
        idx2_sz = 28;
        type_offset = 23;
    }

    /* Read in the definitions of table indexes, into table->indices */

    /* num_real_idxs should be the number of indexes other than type 2.
     * It's not always the case. Happens on Northwind Orders table.
     */

    let mut num_idxs_type_other_than_2: u32 = 0;
    let mut tmpbuf: Vec<u8> = vec![0u8; idx2_sz as usize];
    let mut i: u32 = 0;
    while i < table.num_idxs {
        if !read_pg_if_n(&mut *mdb, Some(&mut tmpbuf), &mut cur_pos, idx2_sz as usize) {
            mdb_free_indices(&mut table.indices);
            return false;
        }
        // `g_new0` allocated zeroed memory; `zeroed()` is the value-equivalent.
        let mut idx_val: MdbIndex = unsafe { std::mem::zeroed() };
        idx_val.index_num = mdb_get_int16(&tmpbuf, 4);
        idx_val.index_type = tmpbuf[type_offset as usize] as u8;
        let index_type = idx_val.index_type;
        table.indices.push(idx_val);
        if index_type != 2 {
            num_idxs_type_other_than_2 += 1;
        }
        i += 1;
    }
    if num_idxs_type_other_than_2 < table.num_real_idxs {
        table.num_real_idxs = num_idxs_type_other_than_2;
    }

    /* Pick up the names of each index */
    i = 0;
    while i < table.num_idxs {
        if IS_JET3(&*mdb) {
            name_sz = read_pg_if_8(&mut *mdb, &mut cur_pos) as i32;
        } else {
            name_sz = read_pg_if_16(&mut *mdb, &mut cur_pos) as i32;
        }
        let mut namebuf: Vec<u8> = vec![0u8; name_sz as usize];
        if read_pg_if_n(&mut *mdb, Some(&mut namebuf), &mut cur_pos, name_sz as usize) {
            let name = &mut table.indices[i as usize].name;
            mdb_unicode2ascii(&mut *mdb, &namebuf, name);
        }
        i += 1;
    }

    /* Pick up the column definitions for normal/primary key indexes */
    /* NOTE: Match should possibly be by index_col_def_num, rather
     * than index_num; but in files encountered both seem to be the
     * same (so left with index_num until a counter example is found).
     */
    mdb_read_alt_pg(&mut *mdb, table.entry.table_pg);
    mdb_read_pg(&mut *mdb, index_start_pg as u64);
    cur_pos = table.index_start;
    i = 0;
    while i < table.num_real_idxs {
        if !IS_JET3(&*mdb) {
            cur_pos += 4;
        }
        /* look for index number i */
        j = 0;
        while j < table.num_idxs {
            let idx_ref = mdb_index_ref(&table.indices, j as usize);
            if idx_ref.index_type != 2 && idx_ref.index_num as u32 == i {
                break;
            }
            j += 1;
        }
        if j == table.num_idxs {
            eprintln!("ERROR: can't find index #{}.", i);
            i += 1;
            continue;
        }
        let pidx_i = j as usize;

        table.indices[pidx_i].num_rows = mdb_get_int32(
            &(*mdb).alt_pg_buf,
            fmt.tab_cols_start_offset as i32
                + (table.indices[pidx_i].index_num * fmt.tab_ridx_entry_size as i32),
        ) as i32;

        /* Read columns in each index */
        key_num = {
            let mut kn = 0usize;
            for _j in 0..MDB_MAX_IDX_COLS {
                col_num = read_pg_if_16(&mut *mdb, &mut cur_pos) as i32;
                if col_num == 0xFFFF {
                    cur_pos += 1;
                    continue;
                }
                /* here we have the internal column number that does not
                 * always match the table columns because of deletions */
                cleaned_col_num = -1;
                let mut k: u32 = 0;
                while k < table.num_cols {
                    let col = mdb_column_ref(&table.columns, k as usize);
                    if col.col_num == col_num {
                        cleaned_col_num = k as i32;
                        break;
                    }
                    k += 1;
                }
                if cleaned_col_num == -1 {
                    eprintln!(
                        "CRITICAL: can't find column with internal id {} in index {}",
                        col_num,
                        table.indices[pidx_i].name_str()
                    );
                    cur_pos += 1;
                    continue;
                }
                /* set column number to a 1 based column number and store */
                table.indices[pidx_i].key_col_num[kn] =
                    (cleaned_col_num + 1) as std::os::raw::c_short;
                table.indices[pidx_i].key_col_order[kn] =
                    if read_pg_if_8(&mut *mdb, &mut cur_pos) != 0 {
                        MDB_ASC as u8
                    } else {
                        MDB_DESC as u8
                    };
                kn += 1;
            }
            kn
        };
        table.indices[pidx_i].num_keys = key_num as u32;

        cur_pos += 4; // Skip Usage map information
        table.indices[pidx_i].first_pg = read_pg_if_32(&mut *mdb, &mut cur_pos);

        if !IS_JET3(&*mdb) {
            cur_pos += 4;
        }

        table.indices[pidx_i].flags = read_pg_if_8(&mut *mdb, &mut cur_pos);
        if !IS_JET3(&*mdb) {
            cur_pos += 5;
        }
        i += 1;
    }
    true
}

/// Hash NUL-terminated text bytes for index comparisons.
///
/// `text` is the NUL-terminated source buffer (the hash covers the bytes up to
/// the first NUL, matching the original `strlen`-based length); `hash` receives
/// the translated bytes followed by a NUL terminator.
pub fn mdb_index_hash_text(mdb: &mut MdbHandle, text: &[u8], hash: &mut [u8]) {
    let len = text.iter().position(|&b| b == 0).unwrap_or(text.len());

    // MSWSTR path is not available; fall back to the linguistic table for
    // Jet4/ACCDB, the plain table for Jet3.
    let transtbl: &[u8] = if !IS_JET3(mdb) {
        &idx_to_text_ling
    } else {
        &idx_to_text
    };
    for k in 0..len {
        let c = text[k];
        hash[k] = transtbl[c as usize];
        if hash[k] == 0 {
            eprintln!("No translation available for {:02x} {}", c, c);
        }
    }
    hash[len] = b'\0';
}

/*
 * reverse the order of the column for hashing
 */
/// void mdb_index_swap_n(unsigned char *src, int sz, unsigned char *dest)
///
/// Reverses the first `sz` bytes of `src` into `dest`.
pub fn mdb_index_swap_n(src: &[u8], sz: i32, dest: &mut [u8]) {
    let mut j: usize = 0;
    let mut i: i32 = sz - 1;
    while i >= 0 {
        dest[j] = src[i as usize];
        j += 1;
        i -= 1;
    }
}

/// void mdb_index_cache_sarg(MdbColumn *col, MdbSarg *sarg, MdbSarg *idx_sarg)
pub fn mdb_index_cache_sarg(
    mdb: &mut MdbHandle,
    col: &mut MdbColumn,
    sarg: &MdbSarg,
    idx_sarg: &mut MdbSarg,
) {
    // Bind-once: `col` is read-only; `idx_sarg` is the write target. `mdb` is
    // the index-scan handle (was reached via the removed `col.table.mdbidx`).
    let col: &MdbColumn = &*col;
    let idx_sarg: &mut MdbSarg = &mut *idx_sarg;

    match col.col_type {
        x if x == MDB_TEXT => {
            // Translate the search text into its index-hash bytes.
            let src = sarg.value.as_bytes();
            let mut src_nul = src.to_vec();
            src_nul.push(0);
            let mut hashbuf = vec![0u8; src.len() + 1];
            mdb_index_hash_text(mdb, &src_nul, &mut hashbuf);
            hashbuf.truncate(src.len()); // drop the trailing NUL the hash wrote
            idx_sarg.value = MdbValue::Text(hashbuf);
        }

        x if x == MDB_LONGINT => {
            // Byte-swap the key and set the high bit of the low byte (the C
            // code did `*(u8*)&value.i |= 0x80` on a little-endian int).
            let swapped = (sarg.value.as_i32() as u32).swap_bytes();
            idx_sarg.value = MdbValue::Int((swapped | 0x80) as i32);
        }

        x if x == MDB_INT => {}

        _ => {}
    }
}

/// int mdb_index_test_sargs(MdbHandle *mdb, MdbIndex *idx, char *buf, int len)
///
/// `buf` is the (NUL-terminated, for TEXT keys) index-key buffer; the original
/// `len` argument was unused.
pub fn mdb_index_test_sargs(
    mdb: &mut MdbHandle,
    idx: &mut MdbIndex,
    columns: &[Box<MdbColumn>],
    buf: &[u8],
) -> i32 {
    // strlen() over the NUL-terminated key buffer (TEXT comparison length).
    let buf_cstr = |b: &[u8]| -> usize { b.iter().position(|&x| x == 0).unwrap_or(b.len()) };
    let mut col: *mut MdbColumn;
    let mut field = MdbField::default();
    let mut node = MdbSargNode::default();
    let mut c_len: i32;

    let mut i: u32 = 0;
    while i < (*idx).num_keys {
        // LEFT RAW: `*col` is mutated below (`idx_sarg_cache.push`,
        // `mdb_index_cache_sarg`) through the *immutable* `columns` slice —
        // genuine aliasing (read a col while the same table's columns are
        // mutated), so the raw `*mut MdbColumn` is load-bearing here.
        col = mdb_column(columns, ((*idx).key_col_num[i as usize] - 1) as usize);
        /*
         * This will go away eventually
         */
        if unsafe { (*col).col_type } == MDB_TEXT {
            c_len = buf_cstr(buf) as i32;
        } else {
            c_len = unsafe { (*col).col_size };
        }
        /*
         * If we have no cached index values for this column,
         * create them.
         */
        if unsafe { (*col).num_sargs != 0 && (*col).idx_sarg_cache.is_empty() } {
            let mut j: u32 = 0;
            while j < unsafe { (*col).num_sargs } {
                // Raw view (untracked) so no `&` borrow of `*col` spans the
                // `&mut *col` cache call / push below.
                let sarg: *const MdbSarg = unsafe {
                    let sargs = &(*col).sargs;
                    &sargs[j as usize] as *const MdbSarg
                };
                // Clone the source sarg (MdbValue is not POD), then let
                // cache_sarg populate it; push the owned value.
                let mut idx_sarg_val: MdbSarg = unsafe { (*sarg).clone() };
                mdb_index_cache_sarg(&mut *mdb, unsafe { &mut *col }, unsafe { &*sarg }, &mut idx_sarg_val);
                unsafe { (*col).idx_sarg_cache.push(idx_sarg_val); }
                j += 1;
            }
        }

        let mut j: u32 = 0;
        while j < unsafe { (*col).num_sargs } {
            let sarg: &MdbSarg = unsafe {
                let cache = &(*col).idx_sarg_cache;
                &cache[j as usize]
            };
            /* XXX - kludge */
            node.op = sarg.op;
            node.value = sarg.value.clone();
            // Decode the index-key bytes into the field's typed value using the
            // same logic as mdb_crack_row, so mdb_test_sarg reads it uniformly.
            field.value = MdbValue::decode(unsafe { (*col).col_type }, &buf[..c_len.max(0) as usize]);
            field.siz = c_len;
            field.is_null = 0;
            /* In Jet 4 Index text hashes don't need to be converted from Unicode */
            if !IS_JET3(&*mdb) && unsafe { (*col).col_type } == MDB_TEXT {
                if mdb_test_string_bytes(&mut node, &buf[..buf_cstr(buf)]) == 0 {
                    return 0;
                }
            } else if mdb_test_sarg(mdb, unsafe { &*col }, &mut node, &mut field) == 0 {
                /* sarg didn't match, no sense going on */
                return 0;
            }
            j += 1;
        }
        i += 1;
    }
    1
}

/*
 * pack the pages bitmap
 */
/// int mdb_index_pack_bitmap(MdbHandle *mdb, MdbIndexPage *ipg)
pub fn mdb_index_pack_bitmap(mdb: &mut MdbHandle, ipg: &mut MdbIndexPage) -> i32 {
    let mut mask_bit: i32 = 0;
    let mut mask_pos: i32 = if IS_JET3(mdb) { 0x16 } else { 0x1b };
    let mut mask_byte: i32 = 0;
    let mut elem: i32 = 0;
    let mut len: i32;
    let mut start: i32;
    let mut i: i32;

    start = ipg.idx_starts[elem as usize] as i32;
    elem += 1;

    while start != 0 {
        len = ipg.idx_starts[elem as usize] as i32 - start;
        i = 0;
        while i < len {
            mask_bit += 1;
            if mask_bit == 8 {
                mask_bit = 0;
                mdb.pg_buf[mask_pos as usize] = mask_byte as u8;
                mask_pos += 1;
                mask_byte = 0;
            }
            /* upon reaching the len, set the bit */
            i += 1;
        }
        mask_byte = (1 << mask_bit) | mask_byte;
        start = ipg.idx_starts[elem as usize] as i32;
        elem += 1;
    }
    /* flush the last byte if any */
    mdb.pg_buf[mask_pos as usize] = mask_byte as u8;
    mask_pos += 1;
    /* remember to zero the rest of the bitmap */
    i = mask_pos;
    while i < 0xf8 {
        mdb.pg_buf[mask_pos as usize] = 0;
        mask_pos += 1;
        i += 1;
    }
    0
}

/*
 * unpack the pages bitmap
 */
/// int mdb_index_unpack_bitmap(MdbHandle *mdb, MdbIndexPage *ipg)
pub fn mdb_index_unpack_bitmap(mdb: &MdbHandle, ipg: &mut MdbIndexPage) -> i32 {
    let mut mask_bit: i32 = 0;
    let mut mask_pos: i32 = if IS_JET3(mdb) { 0x16 } else { 0x1b };
    let mut mask_byte: i32;
    let jet_start: i32 = if IS_JET3(mdb) { 0xf8 } else { 0x1e0 };
    let mut start: i32 = jet_start;
    let mut elem: i32 = 0;
    let mut len: i32;

    ipg.idx_starts[elem as usize] = start as u16;
    elem += 1;

    loop {
        len = 0;
        loop {
            mask_bit += 1;
            if mask_bit == 8 {
                mask_bit = 0;
                mask_pos += 1;
            }
            mask_byte = mdb.pg_buf[mask_pos as usize] as i32;
            len += 1;
            if !(mask_pos <= jet_start && ((1 << mask_bit) & mask_byte) == 0) {
                break;
            }
        }

        start += len;
        if mask_pos < jet_start {
            ipg.idx_starts[elem as usize] = start as u16;
            elem += 1;
        }

        if !(mask_pos < jet_start) {
            break;
        }
    }

    /* if we zero the next element, so we don't pick up the last pages starts*/
    ipg.idx_starts[elem as usize] = 0;

    elem
}

/*
 * find the next entry on a page (either index or leaf). Uses state information
 * stored in the MdbIndexPage across calls.
 */
/// int mdb_index_find_next_on_page(MdbHandle *mdb, MdbIndexPage *ipg)
pub fn mdb_index_find_next_on_page(mdb: &MdbHandle, ipg: &mut MdbIndexPage) -> i32 {
    if ipg.pg == 0 {
        return 0;
    }

    /* if this page has not been unpacked to it */
    if ipg.idx_starts[0] == 0 {
        mdb_index_unpack_bitmap(mdb, ipg);
    }

    if ipg.idx_starts[(ipg.start_pos + 1) as usize] == 0 {
        return 0;
    }
    ipg.len = ipg.idx_starts[(ipg.start_pos + 1) as usize] as i32
        - ipg.idx_starts[ipg.start_pos as usize] as i32;
    ipg.start_pos += 1;

    ipg.len
}

/// void mdb_index_page_reset(MdbHandle *mdb, MdbIndexPage *ipg)
pub fn mdb_index_page_reset(mdb: &MdbHandle, ipg: &mut MdbIndexPage) {
    ipg.offset = if IS_JET3(mdb) { 0xf8 } else { 0x1e0 }; /* start byte of the index entries */
    ipg.start_pos = 0;
    ipg.len = 0;
    ipg.idx_starts[0] = 0;
}

/// void mdb_index_page_init(MdbHandle *mdb, MdbIndexPage *ipg)
pub fn mdb_index_page_init(mdb: &MdbHandle, ipg: &mut MdbIndexPage) {
    *ipg = MdbIndexPage::default();
    mdb_index_page_reset(&*mdb, &mut *ipg);
}

/*
 * find the next leaf page if any given a chain. Assumes any exhausted leaf
 * pages at the end of the chain have been peeled off before the call.
 */
/// MdbIndexPage *mdb_find_next_leaf(MdbHandle *mdb, MdbIndex *idx, MdbIndexChain *chain)
// KEEP: returns an alias into `chain.pages`, but callers mutate `*ipg` through
// this alias while concurrently passing `&mut chain` to the recursive
// traversal helpers (mutate-through-alias while the chain is borrowed). An
// index-into-pages conversion would require restructuring every borrow in the
// find/unwind loops, so the raw alias is kept.
pub fn mdb_find_next_leaf(
    mdb: &mut MdbHandle,
    idx: &mut MdbIndex,
    chain: &mut MdbIndexChain,
) -> Option<NonNull<MdbIndexPage>> {
    let pg: u32;
    let passed: u32 = 0;

    let ipg = mdb_index_read_bottom_pg(mdb, idx, chain)?;
    let ipg = ipg.as_ptr();

    /*
     * If we are at the first page deep and it's not an index page then
     * we are simply done. (there is no page to find
     */

    if (*mdb).pg_buf[0] as i32 == MDB_PAGE_LEAF {
        /* Indexes can have leaves at the end that don't appear
         * in the upper tree, stash the last index found so
         * we can follow it at the end.  */
        (*chain).last_leaf_found = unsafe { (*ipg).pg };
        return NonNull::new(ipg);
    }

    /*
     * apply sargs here, currently we don't
     */
    while passed == 0 {
        unsafe { (*ipg).len = 0; }
        if mdb_index_find_next_on_page(&*mdb, unsafe { &mut *ipg }) == 0 {
            return None;
        }
        pg = (mdb_get_int32_msb(
            &(*mdb).pg_buf,
            unsafe { (*ipg).offset + (*ipg).len - 3 },
        ) >> 8) as u32;
        unsafe { (*ipg).offset += (*ipg).len; }

        /*
         * add to the chain and call this function
         * recursively.
         */
        if mdb_chain_add_page(mdb, chain, pg).is_none() {
            break;
        }
        return mdb_find_next_leaf(mdb, idx, chain);
    }
    /* no more pages */
    None
}

/// static MdbIndexPage *mdb_chain_add_page(MdbHandle *mdb, MdbIndexChain *chain, u32 pg)
// KEEP: alias into `chain.pages[cur_depth-1]`; the returned page is mutated
// through this alias by callers while the chain stays borrowed in the
// traversal loop (see mdb_find_next_leaf rationale).
fn mdb_chain_add_page(
    mdb: &mut MdbHandle,
    chain: &mut MdbIndexChain,
    pg: u32,
) -> Option<NonNull<MdbIndexPage>> {
    chain.cur_depth += 1;
    if chain.cur_depth as usize > MDB_MAX_INDEX_DEPTH {
        eprintln!("Error! maximum index depth of {} exceeded.  This is probably due to a programming bug, If you are confident that your indexes really are this deep, adjust MDB_MAX_INDEX_DEPTH in mdbtools.h and recompile.", MDB_MAX_INDEX_DEPTH);
        return None;
    }
    let ipg = &mut chain.pages[(chain.cur_depth - 1) as usize];
    mdb_index_page_init(&*mdb, ipg);
    ipg.pg = pg;

    Some(NonNull::from(ipg))
}

/*
 * returns the bottom page of the IndexChain, if IndexChain is empty it
 * initializes it by reading idx->first_pg (the root page)
 */
/// static MdbIndexPage *mdb_index_read_bottom_pg(MdbHandle *mdb, MdbIndex *idx, MdbIndexChain *chain)
// KEEP: alias into `chain.pages[cur_depth-1]`; callers (mdb_index_find_next /
// mdb_index_find_row) hold this `*mut` live across subsequent `&mut chain`
// calls (mdb_index_find_next_on_page, mdb_index_unwind), so it can't become a
// re-resolved index without restructuring those loops.
fn mdb_index_read_bottom_pg(
    mdb: &mut MdbHandle,
    idx: &mut MdbIndex,
    chain: &mut MdbIndexChain,
) -> Option<NonNull<MdbIndexPage>> {
    // Bind-once: idx is read-only here, chain is read+written.
    let idx_ref: &MdbIndex = &*idx;
    // `ipg` is reassigned across the `mdb_find_next_leaf` call (which itself
    // borrows `chain`), so it must outlive a single `&mut chain` borrow.
    let mut ipg: *mut MdbIndexPage;

    /*
     * if it's new use the root index page (idx->first_pg)
     */
    if (*chain).cur_depth == 0 {
        ipg = &mut (*chain).pages[0];
        mdb_index_page_init(&*mdb, unsafe { &mut *ipg });
        (*chain).cur_depth = 1;
        unsafe { (*ipg).pg = idx_ref.first_pg; }
        ipg = mdb_find_next_leaf(mdb, idx, chain)?.as_ptr();
    } else {
        ipg = &mut (*chain).pages[((*chain).cur_depth - 1) as usize];
        unsafe { (*ipg).len = 0; }
    }

    mdb_read_pg(mdb, unsafe { (*ipg).pg } as u64);

    NonNull::new(ipg)
}

/*
 * unwind the stack and search for new leaf node
 */
/// MdbIndexPage *mdb_index_unwind(MdbHandle *mdb, MdbIndex *idx, MdbIndexChain *chain)
// KEEP: forwards the alias returned by mdb_find_next_leaf into `chain.pages`;
// callers reassign their live `ipg` from it while the chain is still borrowed
// (see mdb_find_next_leaf rationale).
pub fn mdb_index_unwind(
    mdb: &mut MdbHandle,
    idx: &mut MdbIndex,
    chain: &mut MdbIndexChain,
) -> Option<NonNull<MdbIndexPage>> {
    if (*chain).cur_depth == 1 {
        return None;
    }
    /*
     * unwind the stack until we find something or reach
     * the top.
     */
    let mut ipg = None;
    while (*chain).cur_depth > 1 && ipg.is_none() {
        (*chain).cur_depth -= 1;
        ipg = mdb_find_next_leaf(mdb, idx, chain);
        if let Some(mut ipg) = ipg {
            mdb_index_find_next_on_page(&*mdb, unsafe { ipg.as_mut() });
        }
    }
    if (*chain).cur_depth == 1 {
        return None;
    }
    ipg
}

/*
 * the main index function.
 * caller provides an index chain which is the current traversal of index
 * pages from the root page to the leaf.  Initially passed as blank,
 * mdb_index_find_next will store it's state information here. Each invocation
 * then picks up where the last one left off, allowing us to scroll through
 * the index one by one.
 *
 * Sargs are applied here but also need to be applied on the whole row b/c
 * text columns may return false positives due to hashing and non-index
 * columns with sarg values can't be tested here.
 */
/// int mdb_index_find_next(MdbHandle *mdb, MdbIndex *idx, MdbIndexChain *chain, u32 *pg, u16 *row)
pub fn mdb_index_find_next(
    mdb: &mut MdbHandle,
    idx: &mut MdbIndex,
    columns: &[Box<MdbColumn>],
    chain: &mut MdbIndexChain,
    pg: &mut u32,
    row: &mut u16,
) -> i32 {
    let mut ipg: *mut MdbIndexPage;
    let mut passed: i32 = 0;
    let mut idx_sz: i32;
    let mut idx_start: i32;
    let mut compress_bytes: std::os::raw::c_ushort;
    let mut pg_row: u32;

    let Some(start) = mdb_index_read_bottom_pg(mdb, idx, chain) else {
        return 0;
    };
    ipg = start.as_ptr();

    /*
     * loop while the sargs don't match
     */
    loop {
        unsafe { (*ipg).len = 0; }
        /*
         * if no more rows on this leaf, try to find a new leaf
         */
        if mdb_index_find_next_on_page(&*mdb, unsafe { &mut *ipg }) == 0 {
            if (*chain).clean_up_mode == 0 {
                if unsafe { (*ipg).rc } == 1 || {
                    match mdb_index_unwind(mdb, idx, chain) {
                        Some(next) => {
                            ipg = next.as_ptr();
                            false
                        }
                        None => true,
                    }
                } {
                    (*chain).clean_up_mode = 1;
                }
            }
            if (*chain).clean_up_mode != 0 {
                if (*chain).last_leaf_found == 0 {
                    return 0;
                }
                mdb_read_pg(mdb, (*chain).last_leaf_found as u64);
                (*chain).last_leaf_found = mdb_get_int32(
                    &(*mdb).pg_buf,
                    0x0c,
                ) as u32;
                mdb_read_pg(mdb, (*chain).last_leaf_found as u64);
                /* reuse the chain for cleanup mode */
                (*chain).cur_depth = 1;
                ipg = &mut (*chain).pages[0];
                mdb_index_page_init(&*mdb, unsafe { &mut *ipg });
                unsafe { (*ipg).pg = (*chain).last_leaf_found; }
                if mdb_index_find_next_on_page(&*mdb, unsafe { &mut *ipg }) == 0 {
                    return 0;
                }
            }
        }
        pg_row = mdb_get_int32_msb(
            &(*mdb).pg_buf,
            unsafe { (*ipg).offset + (*ipg).len - 4 },
        ) as u32;
        *row = (pg_row & 0xff) as u16;
        *pg = pg_row >> 8;
        let col = mdb_column_ref(columns, (idx.key_col_num[0] - 1) as usize);
        idx_sz = mdb_col_fixed_size(col);
        /* handle compressed indexes, single key indexes only? */
        if idx_sz < 0 {
            idx_sz = unsafe { (*ipg).len - (if (*ipg).start_pos == 1 { 5 } else { 4 }) };
            // Length from Index - the 4 trailing bytes (data page/row), Skip flags on first page
        }
        compress_bytes = mdb_get_int16(
            &(*mdb).pg_buf,
            if IS_JET3(&*mdb) { 0x14 } else { 0x18 },
        ) as std::os::raw::c_ushort;
        if (*idx).num_keys == 1 && idx_sz > 0 && compress_bytes > 1 && unsafe { (*ipg).start_pos } > 1 {
            unsafe {
                let off = (*ipg).offset as usize;
                let n = (*ipg).len as usize;
                let dst = (compress_bytes - 1) as usize;
                let cache = &mut (*ipg).cache_value;
                let pg = &(*mdb).pg_buf;
                cache[dst..dst + n].copy_from_slice(&pg[off..off + n]);
            }
        } else {
            unsafe {
                idx_start = (*ipg).offset + ((*ipg).len - 4 - idx_sz);
                let off = idx_start as usize;
                let n = idx_sz as usize;
                let cache = &mut (*ipg).cache_value;
                let pg = &(*mdb).pg_buf;
                cache[..n].copy_from_slice(&pg[off..off + n]);
            }
        }

        passed = mdb_index_test_sargs(mdb, idx, columns, unsafe { &(*ipg).cache_value });
        if passed != 0 {
            unsafe { (*ipg).rc = 1; }
        } else if unsafe { (*ipg).rc } != 0 {
            return 0;
        }

        unsafe { (*ipg).offset += (*ipg).len; }
        if passed != 0 {
            break;
        }
    }

    unsafe { (*ipg).len }
}

/*
 * XXX - FIX ME
 * This function is grossly inefficient.  It scans the entire index building
 * an IndexChain to a specific row.  We should be checking the index pages
 * for matches against the indexed fields to find the proper leaf page, but
 * getting it working first and then make it fast!
 */
/// int mdb_index_find_row(MdbHandle *mdb, MdbIndex *idx, MdbIndexChain *chain, u32 pg, u16 row)
pub fn mdb_index_find_row(
    mdb: &mut MdbHandle,
    idx: &mut MdbIndex,
    chain: &mut MdbIndexChain,
    pg: u32,
    row: u16,
) -> i32 {
    let mut ipg: *mut MdbIndexPage;
    let mut passed: i32 = 0;
    let pg_row: u32 = (pg << 8) | (row as u32 & 0xff);
    let mut datapg_row: u32;

    let Some(start) = mdb_index_read_bottom_pg(mdb, idx, chain) else {
        return 0;
    };
    ipg = start.as_ptr();

    loop {
        unsafe { (*ipg).len = 0; }
        /*
         * if no more rows on this leaf, try to find a new leaf
         */
        if mdb_index_find_next_on_page(&*mdb, unsafe { &mut *ipg }) == 0 {
            /* back to top? We're done */
            if (*chain).cur_depth == 1 {
                return 0;
            }

            /*
             * unwind the stack until we find something or reach
             * the top.
             */
            while (*chain).cur_depth > 1 {
                (*chain).cur_depth -= 1;
                let Some(next) = mdb_find_next_leaf(mdb, idx, chain) else {
                    return 0;
                };
                ipg = next.as_ptr();
                mdb_index_find_next_on_page(&*mdb, unsafe { &mut *ipg });
            }
            if (*chain).cur_depth == 1 {
                return 0;
            }
        }
        /* test row and pg */
        datapg_row = mdb_get_int32_msb(
            &(*mdb).pg_buf,
            unsafe { (*ipg).offset + (*ipg).len - 4 },
        ) as u32;
        if pg_row == datapg_row {
            passed = 1;
        }
        unsafe { (*ipg).offset += (*ipg).len; }
        if passed != 0 {
            break;
        }
    }

    /* index chain from root to leaf should now be in "chain" */
    1
}

/// void mdb_index_walk(MdbTableDef *table, MdbIndex *idx)
pub fn mdb_index_walk(_table: &MdbTableDef, _idx: &MdbIndex) {
    /*
        MdbHandle *mdb = table->entry->mdb;
        int cur_pos = 0;
        unsigned char marker;
        MdbColumn *col;
        unsigned int i;

        if (idx->num_keys!=1) return;

        mdb_read_pg(mdb, idx->first_pg);
        cur_pos = 0xf8;

        for (i=0;i<idx->num_keys;i++) {
            marker = mdb->pg_buf[cur_pos++];
            col=table->columns[idx->key_col_num[i]-1];
        }
    */
}

/// void mdb_index_dump(MdbTableDef *table, MdbIndex *idx)
pub fn mdb_index_dump(table: &MdbTableDef, idx: &MdbIndex) {
    let idx_ref: &MdbIndex = idx;
    let table_ref: &MdbTableDef = table;
    println!("index number     {}", idx_ref.index_num);
    println!("index name       {}", idx_ref.name_str());
    println!("index first page {}", idx_ref.first_pg);
    println!("index rows       {}", idx_ref.num_rows);
    if idx_ref.index_type == 1 {
        println!("index is a primary key");
    }
    let mut i: u32 = 0;
    while i < idx_ref.num_keys {
        let col = mdb_column_ref(
            &table_ref.columns,
            (idx_ref.key_col_num[i as usize] - 1) as usize,
        );
        println!(
            "Column {}({}) Sorted {} Unique: {}",
            col.name_str(),
            idx_ref.key_col_num[i as usize],
            if idx_ref.key_col_order[i as usize] as i32 == MDB_ASC {
                "ascending"
            } else {
                "descending"
            },
            if idx_ref.flags as i32 & MDB_IDX_UNIQUE != 0 {
                "Yes"
            } else {
                "No"
            }
        );
        i += 1;
    }
    mdb_index_walk(table, idx);
}

/*
 * compute_cost tries to assign a cost to a given index using the sargs
 * available in this query.
 *
 * Indexes with no matching sargs are assigned 0
 * Unique indexes are preferred over non-uniques
 * Operator preference is equal, like, isnull, others
 */
/// int mdb_index_compute_cost(MdbTableDef *table, MdbIndex *idx)
pub fn mdb_index_compute_cost(table: &MdbTableDef, idx: &MdbIndex) -> i32 {
    // `None` when no sarg has been seen yet for the current key column.
    let mut sarg: Option<&MdbSarg> = None;
    let mut not_all_equal: i32 = 0;

    if idx.num_keys == 0 {
        return 0;
    }
    if idx.num_keys > 1 {
        let mut i: u32 = 0;
        while i < idx.num_keys {
            let col = mdb_column_ref(&table.columns, (idx.key_col_num[i as usize] - 1) as usize);
            if !col.sargs.is_empty() {
                sarg = Some(&col.sargs[0]);
            }
            if sarg.map_or(true, |s| s.op != MDB_EQUAL) {
                not_all_equal += 1;
            }
            i += 1;
        }
    }

    let col = mdb_column_ref(&table.columns, (idx.key_col_num[0] - 1) as usize);
    /*
     * if this is the first key column and there are no sargs,
     * then this index is useless.
     */
    if col.num_sargs == 0 {
        return 0;
    }

    // From here on the first sarg of the first key column is always present.
    let sargs = &col.sargs;
    let sarg: &MdbSarg = &sargs[0];

    /*
     * a like with a wild card first is useless as a sarg */
    if (sarg.op == MDB_LIKE || sarg.op == MDB_ILIKE) && sarg.value.as_bytes().first() == Some(&b'%') {
        return 0;
    }

    /*
     * this needs a lot of tweaking.
     */
    if idx.flags as i32 & MDB_IDX_UNIQUE != 0 {
        if idx.num_keys == 1 {
            match sarg.op {
                x if x == MDB_EQUAL => return 1,
                x if x == MDB_LIKE || x == MDB_ILIKE => return 4,
                x if x == MDB_ISNULL => return 12,
                _ => return 8,
            }
        } else {
            match sarg.op {
                x if x == MDB_EQUAL => {
                    if not_all_equal != 0 {
                        return 2;
                    } else {
                        return 1;
                    }
                }
                x if x == MDB_LIKE || x == MDB_ILIKE => return 6,
                x if x == MDB_ISNULL => return 12,
                _ => return 9,
            }
        }
    } else if idx.num_keys == 1 {
        match sarg.op {
            x if x == MDB_EQUAL => return 2,
            x if x == MDB_LIKE || x == MDB_ILIKE => return 5,
            x if x == MDB_ISNULL => return 12,
            _ => return 10,
        }
    } else {
        match sarg.op {
            x if x == MDB_EQUAL => {
                if not_all_equal != 0 {
                    return 3;
                } else {
                    return 2;
                }
            }
            x if x == MDB_LIKE || x == MDB_ILIKE => return 7,
            x if x == MDB_ISNULL => return 12,
            _ => return 11,
        }
    }
    #[allow(unreachable_code)]
    0
}

/*
 * choose_index runs mdb_index_compute_cost for each available index and picks
 * the best.
 *
 * Returns strategy to use (table scan, or index scan)
 */
/// MdbStrategy mdb_choose_index(MdbTableDef *table, int *choice)
pub fn mdb_choose_index(table: &MdbTableDef, choice: &mut i32) -> MdbStrategy {
    let num_idxs = table.num_idxs;
    let indices = &table.indices;
    let mut cost: i32;
    let mut least: i32 = 99;

    *choice = -1;
    let mut i: u32 = 0;
    while i < num_idxs {
        let idx = mdb_index_ref(indices, i as usize);
        cost = mdb_index_compute_cost(table, idx);
        if cost != 0 && cost < least {
            least = cost;
            *choice = i as i32;
        }
        i += 1;
    }
    /* and the winner is: *choice */
    if least == 99 {
        return MdbStrategy::MDB_TABLE_SCAN;
    }
    MdbStrategy::MDB_INDEX_SCAN
}

/// void mdb_index_scan_init(MdbHandle *mdb, MdbTableDef *table)
pub fn mdb_index_scan_init(mdb: &mut MdbHandle, table: &mut MdbTableDef) {
    let mut i: i32 = 0;

    if mdb_get_option(MDB_USE_INDEX as u64) != 0
        && mdb_choose_index(table, &mut i) == MdbStrategy::MDB_INDEX_SCAN
    {
        table.strategy = MdbStrategy::MDB_INDEX_SCAN;
        table.scan_idx = Some(i as usize);
        table.chain = Some(Box::new(MdbIndexChain::default()));
        table.mdbidx = Some(unsafe { Box::from_raw(mdb_clone_handle(mdb)) });
        let first_pg = table.indices[i as usize].first_pg;
        mdb_read_pg(table.mdbidx.as_deref_mut().unwrap(), first_pg as u64);
    }
}

/// void mdb_index_scan_free(MdbTableDef *table)
pub fn mdb_index_scan_free(table: &mut MdbTableDef) {
    table.chain = None;
    if let Some(idxh) = table.mdbidx.take() {
        // Free via mdb_close (not a plain drop): it also frees the handle's
        // catalog/iconv/backends, matching the original raw-pointer teardown.
        unsafe { mdb_close(Box::into_raw(idxh)); }
    }
}

/// Free all index definitions in `indices`.
pub fn mdb_free_indices(indices: &mut Vec<MdbIndex>) {
    // `MdbIndex` is a flat struct (no inner heap fields); clearing drops the
    // owned values, same as the old per-element `g_free`.
    indices.clear();
}
