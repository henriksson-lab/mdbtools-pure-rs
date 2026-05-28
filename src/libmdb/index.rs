use crate::libmdb::data::mdb_col_fixed_size;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::{
    mdb_clone_handle, mdb_close, mdb_get_int16, mdb_get_int32, mdb_get_int32_msb, mdb_read_alt_pg,
    mdb_read_pg,
};
use crate::libmdb::iconv::mdb_unicode2ascii;
use crate::libmdb::options::mdb_get_option;
use crate::libmdb::sargs::{mdb_test_sarg, mdb_test_string};
use crate::libmdb::table::{read_pg_if_16, read_pg_if_32, read_pg_if_8, read_pg_if_n};
use crate::mdbtools::*;
use std::ffi::CStr;
use std::os::raw::{c_char, c_int, c_uchar};

/// `IS_JET3(mdb)` macro: `mdb->f->jet_version==MDB_VER_JET3`
///
/// Takes a safe `&MdbHandle`. The inner `(*mdb).f` is still a raw `*mut MdbFile`
/// (a `#[repr(C)]` field), so we deref it inside `unsafe`. Callers pass
/// `IS_JET3(&*mdb)` from `unsafe` contexts where `mdb` is known valid.
#[inline]
#[allow(non_snake_case)]
unsafe fn IS_JET3(mdb: &MdbHandle) -> bool {
    (*mdb.f).jet_version == MDB_VER_JET3 as guint32
}

/// char idx_to_text[]
pub static idx_to_text: [c_char; 256] = [
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00, /* 0-7     0x00-0x07 */
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00, /* 8-15    0x09-0x0f */
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00, /* 16-23   0x10-0x17 */
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00, /* 24-31   0x19-0x1f */
    b' ' as c_char,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00, /* 32-39   0x20-0x27 */
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    b' ' as c_char,
    b' ' as c_char,
    0x00, /* 40-47   0x29-0x2f */
    b'V' as c_char,
    b'W' as c_char,
    b'X' as c_char,
    b'Y' as c_char,
    b'Z' as c_char,
    b'[' as c_char,
    b'\\' as c_char,
    b']' as c_char, /* 48-55   0x30-0x37 */
    b'^' as c_char,
    b'_' as c_char,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00, /* 56-63   0x39-0x3f */
    0x00,
    b'`' as c_char,
    b'a' as c_char,
    b'b' as c_char,
    b'd' as c_char,
    b'f' as c_char,
    b'g' as c_char,
    b'h' as c_char, /* 64-71   0x40-0x47 */
    b'i' as c_char,
    b'j' as c_char,
    b'k' as c_char,
    b'l' as c_char,
    b'm' as c_char,
    b'o' as c_char,
    b'p' as c_char,
    b'r' as c_char, /* 72-79   0x49-0x4f  H */
    b's' as c_char,
    b't' as c_char,
    b'u' as c_char,
    b'v' as c_char,
    b'w' as c_char,
    b'x' as c_char,
    b'z' as c_char,
    b'{' as c_char, /* 80-87   0x50-0x57  P */
    b'|' as c_char,
    b'}' as c_char,
    b'~' as c_char,
    b'5' as c_char,
    b'6' as c_char,
    b'7' as c_char,
    b'8' as c_char,
    b'9' as c_char, /* 88-95   0x59-0x5f */
    0x00,
    b'`' as c_char,
    b'a' as c_char,
    b'b' as c_char,
    b'd' as c_char,
    b'f' as c_char,
    b'g' as c_char,
    b'h' as c_char, /* 96-103  0x60-0x67 */
    b'i' as c_char,
    b'j' as c_char,
    b'k' as c_char,
    b'l' as c_char,
    b'm' as c_char,
    b'o' as c_char,
    b'p' as c_char,
    b'r' as c_char, /* 014-111 0x69-0x6f  h */
    b's' as c_char,
    b't' as c_char,
    b'u' as c_char,
    b'v' as c_char,
    b'w' as c_char,
    b'x' as c_char,
    b'z' as c_char,
    b'{' as c_char, /* 112-119 0x70-0x77  p */
    b'|' as c_char,
    b'}' as c_char,
    b'~' as c_char,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00, /* 120-127 0x78-0x7f */
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00, /* 128-135 0x80-0x87 */
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00, /* 0x88-0x8f */
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00, /* 0x90-0x97 */
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00, /* 0x98-0x9f */
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00, /* 0xa0-0xa7 */
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00, /* 0xa8-0xaf */
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00, /* 0xb0-0xb7 */
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00, /* 0xb8-0xbf */
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    b'`' as c_char,
    0x00,
    0x00, /* 0xc0-0xc7 */
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00, /* 0xc8-0xcf */
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00, /* 0xd0-0xd7 */
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00, /* 0xd8-0xdf */
    0x00,
    b'`' as c_char,
    0x00,
    b'`' as c_char,
    b'`' as c_char,
    b'`' as c_char,
    0x00,
    0x00, /* 0xe0-0xe7 */
    b'f' as c_char,
    b'f' as c_char,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00, /* 0xe8-0xef */
    0x00,
    0x00,
    0x00,
    b'r' as c_char,
    0x00,
    0x00,
    b'r' as c_char,
    0x00, /* 0xf0-0xf7 */
    0x81u8 as c_char,
    0x00,
    0x00,
    0x00,
    b'x' as c_char,
    0x00,
    0x00,
    0x00, /* 0xf8-0xff */
];

/* This table doesn't really work accurately, as it is missing
 * a lot of special processing, therefore do not use!
 * This is just some kind of fallback if MSWSTR cannot be used
 * for whatever reason and may not work for most indexes, i.e.
 * those containing hyphens etc.
 */
/// char idx_to_text_ling[]
pub static idx_to_text_ling: [c_char; 256] = [
    0x01,
    0x01,
    0x01,
    0x01,
    0x01,
    0x01,
    0x01,
    0x01, /* 0-7      0x00-0x07 */
    0x01,
    0x08,
    0x08,
    0x08,
    0x08,
    0x08,
    0x01,
    0x01, /* 8-15     0x08-0x0F */
    0x01,
    0x01,
    0x01,
    0x01,
    0x01,
    0x01,
    0x01,
    0x01, /* 16-23    0x10-0x17 */
    0x01,
    0x01,
    0x01,
    0x01,
    0x01,
    0x01,
    0x01,
    0x01, /* 24-31    0x18-0x1F */
    0x07,
    0x09,
    0x0A,
    0x0C,
    0x0E,
    0x10,
    0x12,
    0x01, /* 32-39    0x20-0x27 */
    0x14,
    0x16,
    0x18,
    b',' as c_char,
    0x1A,
    0x01,
    0x1C,
    0x1E, /* 40-47    0x28-0x2F */
    b'6' as c_char,
    b'8' as c_char,
    b':' as c_char,
    b'<' as c_char,
    b'>' as c_char,
    b'@' as c_char,
    b'B' as c_char,
    b'D' as c_char, /* 48-55    0x30-0x37 */
    b'F' as c_char,
    b'H' as c_char,
    b' ' as c_char,
    b'"' as c_char,
    b'.' as c_char,
    b'0' as c_char,
    b'2' as c_char,
    b'$' as c_char, /* 56-63    0x38-0x3F */
    b'&' as c_char,
    b'J' as c_char,
    b'L' as c_char,
    b'M' as c_char,
    b'O' as c_char,
    b'Q' as c_char,
    b'S' as c_char,
    b'U' as c_char, /* 64-71    0x40-0x47 */
    b'W' as c_char,
    b'Y' as c_char,
    b'[' as c_char,
    b'\\' as c_char,
    b'^' as c_char,
    b'`' as c_char,
    b'b' as c_char,
    b'd' as c_char, /* 72-79    0x48-0x4F */
    b'f' as c_char,
    b'h' as c_char,
    b'i' as c_char,
    b'k' as c_char,
    b'm' as c_char,
    b'o' as c_char,
    b'q' as c_char,
    b's' as c_char, /* 80-87    0x50-0x57 */
    b'u' as c_char,
    b'v' as c_char,
    b'x' as c_char,
    b'\'' as c_char,
    b')' as c_char,
    b'*' as c_char,
    b'+' as c_char,
    b'+' as c_char, /* 88-95    0x58-0x5F */
    b'+' as c_char,
    b'J' as c_char,
    b'L' as c_char,
    b'M' as c_char,
    b'O' as c_char,
    b'Q' as c_char,
    b'S' as c_char,
    b'U' as c_char, /* 96-103   0x60-0x67 */
    b'W' as c_char,
    b'Y' as c_char,
    b'[' as c_char,
    b'\\' as c_char,
    b'^' as c_char,
    b'`' as c_char,
    b'b' as c_char,
    b'd' as c_char, /* 104-111  0x68-0x6F */
    b'f' as c_char,
    b'h' as c_char,
    b'i' as c_char,
    b'k' as c_char,
    b'm' as c_char,
    b'o' as c_char,
    b'q' as c_char,
    b's' as c_char, /* 112-119  0x70-0x77 */
    b'u' as c_char,
    b'v' as c_char,
    b'x' as c_char,
    b'+' as c_char,
    b'+' as c_char,
    b'+' as c_char,
    b'+' as c_char,
    0x01, /* 120-127  0x78-0x7F */
    0x01,
    0x01,
    0x01,
    0x01,
    0x01,
    0x01,
    0x01,
    0x01, /* 128-135  0x80-0x87 */
    0x01,
    0x01,
    0x01,
    0x01,
    0x01,
    0x01,
    0x01,
    0x01, /* 136-143  0x88-0x8F */
    0x01,
    0x01,
    0x01,
    0x01,
    0x01,
    0x01,
    0x01,
    0x01, /* 144-151  0x90-0x97 */
    0x01,
    0x01,
    0x01,
    0x01,
    0x01,
    0x01,
    0x01,
    0x01, /* 152-159  0x98-0x9F */
    0x08,
    b'+' as c_char,
    b'4' as c_char,
    b'4' as c_char,
    b'4' as c_char,
    b'4' as c_char,
    b'+' as c_char,
    b'4' as c_char, /* 160-167  0xA0-0xA7 */
    b'+' as c_char,
    b'4' as c_char,
    b'J' as c_char,
    b'3' as c_char,
    b'4' as c_char,
    0x01,
    b'4' as c_char,
    b'+' as c_char, /* 168-175  0xA8-0xAF */
    b'4' as c_char,
    b'3' as c_char,
    b':' as c_char,
    b'<' as c_char,
    b'+' as c_char,
    b'4' as c_char,
    b'4' as c_char,
    b'4' as c_char, /* 176-183  0xB0-0xB7 */
    b'+' as c_char,
    b'8' as c_char,
    b'd' as c_char,
    b'3' as c_char,
    b'7' as c_char,
    b'7' as c_char,
    b'7' as c_char,
    b'+' as c_char, /* 184-191  0xB8-0xBF */
    b'J' as c_char,
    b'J' as c_char,
    b'J' as c_char,
    b'J' as c_char,
    b'J' as c_char,
    b'J' as c_char,
    b'J' as c_char,
    b'M' as c_char, /* 192-199  0xC0-0xC7 */
    b'Q' as c_char,
    b'Q' as c_char,
    b'Q' as c_char,
    b'Q' as c_char,
    b'Y' as c_char,
    b'Y' as c_char,
    b'Y' as c_char,
    b'Y' as c_char, /* 200-207  0xC8-0xCF */
    b'O' as c_char,
    b'b' as c_char,
    b'd' as c_char,
    b'd' as c_char,
    b'd' as c_char,
    b'd' as c_char,
    b'd' as c_char,
    b'3' as c_char, /* 208-215  0xD0-0xD7 */
    b'd' as c_char,
    b'o' as c_char,
    b'o' as c_char,
    b'o' as c_char,
    b'o' as c_char,
    b'v' as c_char,
    b'm' as c_char,
    b'k' as c_char, /* 216-223  0xD8-0xDF */
    b'J' as c_char,
    b'J' as c_char,
    b'J' as c_char,
    b'J' as c_char,
    b'J' as c_char,
    b'J' as c_char,
    b'J' as c_char,
    b'M' as c_char, /* 224-231  0xE0-0xE7 */
    b'Q' as c_char,
    b'Q' as c_char,
    b'Q' as c_char,
    b'Q' as c_char,
    b'Y' as c_char,
    b'Y' as c_char,
    b'Y' as c_char,
    b'Y' as c_char, /* 232-239  0xE8-0xEF */
    b'O' as c_char,
    b'b' as c_char,
    b'd' as c_char,
    b'd' as c_char,
    b'd' as c_char,
    b'd' as c_char,
    b'd' as c_char,
    b'3' as c_char, /* 240-247  0xF0-0xF7 */
    b'd' as c_char,
    b'o' as c_char,
    b'o' as c_char,
    b'o' as c_char,
    b'o' as c_char,
    b'v' as c_char,
    b'm' as c_char,
    b'v' as c_char, /* 248-255  0xF8-0xFF */
];

/// GPtrArray *mdb_read_indices(MdbTableDef *table)
pub unsafe fn mdb_read_indices(table: *mut MdbTableDef) -> *mut GPtrArray {
    let entry: *mut MdbCatalogEntry = (*table).entry;
    let mdb: *mut MdbHandle = (*entry).mdb;
    let fmt: *const MdbFormatConstants = (*mdb).fmt;
    let mut pidx: *mut MdbIndex = std::ptr::null_mut();
    let mut j: std::os::raw::c_uint;
    let mut key_num;
    let mut col_num: c_int;
    let mut cleaned_col_num: c_int;
    let mut cur_pos: c_int;
    let mut name_sz: c_int;
    let idx2_sz: c_int;
    let type_offset: c_int;
    let index_start_pg: c_int = (*mdb).cur_pg as c_int;

    (*table).indices = g_ptr_array_new();

    if IS_JET3(&*mdb) {
        cur_pos = (*table).index_start + 39 * (*table).num_real_idxs as c_int;
        idx2_sz = 20;
        type_offset = 19;
    } else {
        cur_pos = (*table).index_start + 52 * (*table).num_real_idxs as c_int;
        idx2_sz = 28;
        type_offset = 23;
    }

    /* Read in the definitions of table indexes, into table->indices */

    /* num_real_idxs should be the number of indexes other than type 2.
     * It's not always the case. Happens on Northwind Orders table.
     */

    let mut num_idxs_type_other_than_2: std::os::raw::c_uint = 0;
    let mut tmpbuf = g_malloc(idx2_sz as usize) as *mut gchar;
    let mut i: std::os::raw::c_uint = 0;
    while i < (*table).num_idxs {
        if read_pg_if_n(
            mdb,
            tmpbuf as *mut std::os::raw::c_void,
            &mut cur_pos,
            idx2_sz as usize,
        )
        .is_null()
        {
            g_free(tmpbuf as *mut std::os::raw::c_void);
            mdb_free_indices((*table).indices);
            (*table).indices = std::ptr::null_mut();
            return (*table).indices;
        }
        pidx = g_malloc0(std::mem::size_of::<MdbIndex>()) as *mut MdbIndex;
        (*pidx).table = table;
        (*pidx).index_num = mdb_get_int16(tmpbuf as *mut std::os::raw::c_void, 4);
        (*pidx).index_type = *tmpbuf.add(type_offset as usize) as c_uchar;
        g_ptr_array_add((*table).indices, pidx as *mut std::os::raw::c_void);
        if (*pidx).index_type != 2 {
            num_idxs_type_other_than_2 += 1;
        }
        i += 1;
    }
    if num_idxs_type_other_than_2 < (*table).num_real_idxs {
        (*table).num_real_idxs = num_idxs_type_other_than_2;
    }

    g_free(tmpbuf as *mut std::os::raw::c_void);

    /* Pick up the names of each index */
    i = 0;
    while i < (*table).num_idxs {
        pidx = g_ptr_array_index((*table).indices, i as usize) as *mut MdbIndex;
        if IS_JET3(&*mdb) {
            name_sz = read_pg_if_8(mdb, &mut cur_pos) as c_int;
        } else {
            name_sz = read_pg_if_16(mdb, &mut cur_pos) as c_int;
        }
        tmpbuf = g_malloc(name_sz as usize) as *mut gchar;
        if !read_pg_if_n(
            mdb,
            tmpbuf as *mut std::os::raw::c_void,
            &mut cur_pos,
            name_sz as usize,
        )
        .is_null()
        {
            mdb_unicode2ascii(
                mdb,
                tmpbuf,
                name_sz as usize,
                (*pidx).name.as_mut_ptr(),
                std::mem::size_of_val(&(*pidx).name),
            );
        }
        g_free(tmpbuf as *mut std::os::raw::c_void);
        i += 1;
    }

    /* Pick up the column definitions for normal/primary key indexes */
    /* NOTE: Match should possibly be by index_col_def_num, rather
     * than index_num; but in files encountered both seem to be the
     * same (so left with index_num until a counter example is found).
     */
    mdb_read_alt_pg(mdb, (*entry).table_pg);
    mdb_read_pg(mdb, index_start_pg as std::os::raw::c_ulong);
    cur_pos = (*table).index_start;
    i = 0;
    while i < (*table).num_real_idxs {
        if !IS_JET3(&*mdb) {
            cur_pos += 4;
        }
        /* look for index number i */
        j = 0;
        while j < (*table).num_idxs {
            pidx = g_ptr_array_index((*table).indices, j as usize) as *mut MdbIndex;
            if (*pidx).index_type != 2 && (*pidx).index_num as std::os::raw::c_uint == i {
                break;
            }
            j += 1;
        }
        if j == (*table).num_idxs {
            eprintln!("ERROR: can't find index #{}.", i);
            i += 1;
            continue;
        }

        (*pidx).num_rows = mdb_get_int32(
            (*mdb).alt_pg_buf.as_mut_ptr() as *mut std::os::raw::c_void,
            (*fmt).tab_cols_start_offset as c_int
                + ((*pidx).index_num * (*fmt).tab_ridx_entry_size as c_int),
        ) as c_int;

        /* Read columns in each index */
        key_num = {
            let mut kn = 0usize;
            for _j in 0..MDB_MAX_IDX_COLS {
                col_num = read_pg_if_16(mdb, &mut cur_pos) as c_int;
                if col_num == 0xFFFF {
                    cur_pos += 1;
                    continue;
                }
                /* here we have the internal column number that does not
                 * always match the table columns because of deletions */
                cleaned_col_num = -1;
                let mut k: std::os::raw::c_uint = 0;
                while k < (*table).num_cols {
                    let col = g_ptr_array_index((*table).columns, k as usize) as *mut MdbColumn;
                    if (*col).col_num == col_num {
                        cleaned_col_num = k as c_int;
                        break;
                    }
                    k += 1;
                }
                if cleaned_col_num == -1 {
                    eprintln!(
                        "CRITICAL: can't find column with internal id {} in index {}",
                        col_num,
                        (*pidx).name_str()
                    );
                    cur_pos += 1;
                    continue;
                }
                /* set column number to a 1 based column number and store */
                (*pidx).key_col_num[kn] = (cleaned_col_num + 1) as std::os::raw::c_short;
                (*pidx).key_col_order[kn] = if read_pg_if_8(mdb, &mut cur_pos) != 0 {
                    MDB_ASC as c_uchar
                } else {
                    MDB_DESC as c_uchar
                };
                kn += 1;
            }
            kn
        };
        (*pidx).num_keys = key_num as std::os::raw::c_uint;

        cur_pos += 4; // Skip Usage map information
        (*pidx).first_pg = read_pg_if_32(mdb, &mut cur_pos);

        if !IS_JET3(&*mdb) {
            cur_pos += 4;
        }

        (*pidx).flags = read_pg_if_8(mdb, &mut cur_pos);
        if !IS_JET3(&*mdb) {
            cur_pos += 5;
        }
        i += 1;
    }
    std::ptr::null_mut()
}

/// void mdb_index_hash_text(MdbHandle *mdb, char *text, char *hash)
pub unsafe fn mdb_index_hash_text(mdb: *mut MdbHandle, text: *mut c_char, hash: *mut c_char) {
    let len: std::os::raw::c_uint = CStr::from_ptr(text).to_bytes().len() as std::os::raw::c_uint;
    let transtbl: *const c_char;

    if !IS_JET3(&*mdb) {
        /* MSWSTR path is not available; fall back to the linguistic table */
        transtbl = idx_to_text_ling.as_ptr();
    } else {
        transtbl = idx_to_text.as_ptr();
    }
    if !transtbl.is_null() {
        let mut k: std::os::raw::c_uint = 0;
        while k < len {
            let c = *(text as *mut c_uchar).add(k as usize);
            *hash.add(k as usize) = *transtbl.add(c as usize);
            if *hash.add(k as usize) == 0 {
                eprintln!("No translation available for {:02x} {}", c, c);
            }
            k += 1;
        }
        *hash.add(len as usize) = b'\0' as c_char;
    }
}

/*
 * reverse the order of the column for hashing
 */
/// void mdb_index_swap_n(unsigned char *src, int sz, unsigned char *dest)
pub unsafe fn mdb_index_swap_n(src: *mut c_uchar, sz: c_int, dest: *mut c_uchar) {
    let mut j: c_int = 0;
    let mut i: c_int = sz - 1;
    while i >= 0 {
        *dest.add(j as usize) = *src.add(i as usize);
        j += 1;
        i -= 1;
    }
}

/// void mdb_index_cache_sarg(MdbColumn *col, MdbSarg *sarg, MdbSarg *idx_sarg)
pub unsafe fn mdb_index_cache_sarg(
    col: *mut MdbColumn,
    sarg: *mut MdbSarg,
    idx_sarg: *mut MdbSarg,
) {
    // Bind-once: `col` is read-only; `idx_sarg` is the write target. `sarg`
    // stays as a raw `*mut` because `mdb_index_hash_text` wants `*mut c_char`.
    let col: &MdbColumn = &*col;
    let idx_sarg: &mut MdbSarg = &mut *idx_sarg;
    let c: *mut c_uchar;

    match col.col_type {
        x if x == MDB_TEXT => {
            mdb_index_hash_text(
                (*col.table).mdbidx,
                (*sarg).value.s.as_mut_ptr(),
                idx_sarg.value.s.as_mut_ptr(),
            );
        }

        x if x == MDB_LONGINT => {
            idx_sarg.value.i = ((*sarg).value.i as u32).swap_bytes() as c_int;
            c = std::ptr::addr_of_mut!(idx_sarg.value.i) as *mut c_uchar;
            *c.add(0) |= 0x80;
        }

        x if x == MDB_INT => {}

        _ => {}
    }
}

/// int mdb_index_test_sargs(MdbHandle *mdb, MdbIndex *idx, char *buf, int len)
pub unsafe fn mdb_index_test_sargs(
    mdb: *mut MdbHandle,
    idx: *mut MdbIndex,
    buf: *mut c_char,
    _len: c_int,
) -> c_int {
    let mut col: *mut MdbColumn;
    let table: *mut MdbTableDef = (*idx).table;
    let mut idx_sarg: *mut MdbSarg;
    let mut sarg: *mut MdbSarg;
    let mut field: MdbField = std::mem::zeroed();
    let mut node: MdbSargNode = std::mem::zeroed();
    let mut c_len: c_int;

    let mut i: std::os::raw::c_uint = 0;
    while i < (*idx).num_keys {
        col = g_ptr_array_index(
            (*table).columns,
            ((*idx).key_col_num[i as usize] - 1) as usize,
        ) as *mut MdbColumn;
        /*
         * This will go away eventually
         */
        if (*col).col_type == MDB_TEXT {
            c_len = CStr::from_ptr(buf).to_bytes().len() as c_int;
        } else {
            c_len = (*col).col_size;
        }
        /*
         * If we have no cached index values for this column,
         * create them.
         */
        if (*col).num_sargs != 0 && (*col).idx_sarg_cache.is_null() {
            (*col).idx_sarg_cache = g_ptr_array_new();
            let mut j: std::os::raw::c_uint = 0;
            while j < (*col).num_sargs {
                sarg = g_ptr_array_index((*col).sargs, j as usize) as *mut MdbSarg;
                idx_sarg = g_memdup(
                    sarg as *const std::os::raw::c_void,
                    std::mem::size_of::<MdbSarg>(),
                ) as *mut MdbSarg;
                mdb_index_cache_sarg(col, sarg, idx_sarg);
                g_ptr_array_add((*col).idx_sarg_cache, idx_sarg as *mut std::os::raw::c_void);
                j += 1;
            }
        }

        let mut j: std::os::raw::c_uint = 0;
        while j < (*col).num_sargs {
            sarg = g_ptr_array_index((*col).idx_sarg_cache, j as usize) as *mut MdbSarg;
            /* XXX - kludge */
            node.op = (*sarg).op;
            node.value = (*sarg).value;
            field.value = buf as *mut std::os::raw::c_void;
            field.siz = c_len;
            field.is_null = FALSE as c_uchar;
            /* In Jet 4 Index text hashes don't need to be converted from Unicode */
            if !IS_JET3(&*mdb) && (*col).col_type == MDB_TEXT {
                if mdb_test_string(&mut node, buf) == 0 {
                    return 0;
                }
            } else if mdb_test_sarg(mdb, col, &mut node, &mut field) == 0 {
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
pub unsafe fn mdb_index_pack_bitmap(mdb: *mut MdbHandle, ipg: *mut MdbIndexPage) -> c_int {
    // Bind-once at the top: `mdb` and `ipg` become safe references. The byte
    // arithmetic on `mask_pos` / bitmap math below is intentionally preserved
    // verbatim from the C version.
    let mdb: &mut MdbHandle = &mut *mdb;
    let ipg: &mut MdbIndexPage = &mut *ipg;
    let mut mask_bit: c_int = 0;
    let mut mask_pos: c_int = if IS_JET3(mdb) { 0x16 } else { 0x1b };
    let mut mask_byte: c_int = 0;
    let mut elem: c_int = 0;
    let mut len: c_int;
    let mut start: c_int;
    let mut i: c_int;

    start = ipg.idx_starts[elem as usize] as c_int;
    elem += 1;

    while start != 0 {
        len = ipg.idx_starts[elem as usize] as c_int - start;
        i = 0;
        while i < len {
            mask_bit += 1;
            if mask_bit == 8 {
                mask_bit = 0;
                mdb.pg_buf[mask_pos as usize] = mask_byte as c_uchar;
                mask_pos += 1;
                mask_byte = 0;
            }
            /* upon reaching the len, set the bit */
            i += 1;
        }
        mask_byte = (1 << mask_bit) | mask_byte;
        start = ipg.idx_starts[elem as usize] as c_int;
        elem += 1;
    }
    /* flush the last byte if any */
    mdb.pg_buf[mask_pos as usize] = mask_byte as c_uchar;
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
pub unsafe fn mdb_index_unpack_bitmap(mdb: *mut MdbHandle, ipg: *mut MdbIndexPage) -> c_int {
    // Bind-once: byte/bitmap arithmetic below is preserved verbatim from C.
    let mdb: &MdbHandle = &*mdb;
    let ipg: &mut MdbIndexPage = &mut *ipg;
    let mut mask_bit: c_int = 0;
    let mut mask_pos: c_int = if IS_JET3(mdb) { 0x16 } else { 0x1b };
    let mut mask_byte: c_int;
    let jet_start: c_int = if IS_JET3(mdb) { 0xf8 } else { 0x1e0 };
    let mut start: c_int = jet_start;
    let mut elem: c_int = 0;
    let mut len: c_int;

    ipg.idx_starts[elem as usize] = start as guint16;
    elem += 1;

    loop {
        len = 0;
        loop {
            mask_bit += 1;
            if mask_bit == 8 {
                mask_bit = 0;
                mask_pos += 1;
            }
            mask_byte = mdb.pg_buf[mask_pos as usize] as c_int;
            len += 1;
            if !(mask_pos <= jet_start && ((1 << mask_bit) & mask_byte) == 0) {
                break;
            }
        }

        start += len;
        if mask_pos < jet_start {
            ipg.idx_starts[elem as usize] = start as guint16;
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
pub unsafe fn mdb_index_find_next_on_page(mdb: *mut MdbHandle, ipg: *mut MdbIndexPage) -> c_int {
    if (*ipg).pg == 0 {
        return 0;
    }

    /* if this page has not been unpacked to it */
    if (*ipg).idx_starts[0] == 0 {
        mdb_index_unpack_bitmap(mdb, ipg);
    }

    // Bind-once after the (potentially mutating) `mdb_index_unpack_bitmap`
    // call. Safe because no aliasing call follows.
    let ipg: &mut MdbIndexPage = &mut *ipg;
    if ipg.idx_starts[(ipg.start_pos + 1) as usize] == 0 {
        return 0;
    }
    ipg.len = ipg.idx_starts[(ipg.start_pos + 1) as usize] as c_int
        - ipg.idx_starts[ipg.start_pos as usize] as c_int;
    ipg.start_pos += 1;

    ipg.len
}

/// void mdb_index_page_reset(MdbHandle *mdb, MdbIndexPage *ipg)
pub unsafe fn mdb_index_page_reset(mdb: *mut MdbHandle, ipg: *mut MdbIndexPage) {
    let ipg: &mut MdbIndexPage = &mut *ipg;
    ipg.offset = if IS_JET3(&*mdb) { 0xf8 } else { 0x1e0 }; /* start byte of the index entries */
    ipg.start_pos = 0;
    ipg.len = 0;
    ipg.idx_starts[0] = 0;
}

/// void mdb_index_page_init(MdbHandle *mdb, MdbIndexPage *ipg)
pub unsafe fn mdb_index_page_init(mdb: *mut MdbHandle, ipg: *mut MdbIndexPage) {
    std::ptr::write_bytes(ipg as *mut u8, 0, std::mem::size_of::<MdbIndexPage>());
    mdb_index_page_reset(mdb, ipg);
}

/*
 * find the next leaf page if any given a chain. Assumes any exhausted leaf
 * pages at the end of the chain have been peeled off before the call.
 */
/// MdbIndexPage *mdb_find_next_leaf(MdbHandle *mdb, MdbIndex *idx, MdbIndexChain *chain)
pub unsafe fn mdb_find_next_leaf(
    mdb: *mut MdbHandle,
    idx: *mut MdbIndex,
    chain: *mut MdbIndexChain,
) -> *mut MdbIndexPage {
    let ipg: *mut MdbIndexPage;
    let newipg: *mut MdbIndexPage;
    let pg: guint32;
    let passed: guint = 0;

    ipg = mdb_index_read_bottom_pg(mdb, idx, chain);

    /*
     * If we are at the first page deep and it's not an index page then
     * we are simply done. (there is no page to find
     */

    if (*mdb).pg_buf[0] as c_int == MDB_PAGE_LEAF {
        /* Indexes can have leaves at the end that don't appear
         * in the upper tree, stash the last index found so
         * we can follow it at the end.  */
        (*chain).last_leaf_found = (*ipg).pg;
        return ipg;
    }

    /*
     * apply sargs here, currently we don't
     */
    while passed == 0 {
        (*ipg).len = 0;
        if mdb_index_find_next_on_page(mdb, ipg) == 0 {
            return std::ptr::null_mut();
        }
        pg = (mdb_get_int32_msb(
            (*mdb).pg_buf.as_mut_ptr() as *mut std::os::raw::c_void,
            (*ipg).offset + (*ipg).len - 3,
        ) >> 8) as guint32;
        (*ipg).offset += (*ipg).len;

        /*
         * add to the chain and call this function
         * recursively.
         */
        if mdb_chain_add_page(mdb, chain, pg).is_null() {
            break;
        }
        newipg = mdb_find_next_leaf(mdb, idx, chain);
        return newipg;
    }
    /* no more pages */
    std::ptr::null_mut()
}

/// static MdbIndexPage *mdb_chain_add_page(MdbHandle *mdb, MdbIndexChain *chain, guint32 pg)
unsafe fn mdb_chain_add_page(
    mdb: *mut MdbHandle,
    chain: *mut MdbIndexChain,
    pg: guint32,
) -> *mut MdbIndexPage {
    // Bind-once: `chain` becomes a safe `&mut MdbIndexChain`.
    let chain: &mut MdbIndexChain = &mut *chain;
    let ipg: *mut MdbIndexPage;

    chain.cur_depth += 1;
    if chain.cur_depth as usize > MDB_MAX_INDEX_DEPTH {
        eprintln!("Error! maximum index depth of {} exceeded.  This is probably due to a programming bug, If you are confident that your indexes really are this deep, adjust MDB_MAX_INDEX_DEPTH in mdbtools.h and recompile.", MDB_MAX_INDEX_DEPTH);
        return std::ptr::null_mut();
    }
    ipg = &mut chain.pages[(chain.cur_depth - 1) as usize];
    mdb_index_page_init(mdb, ipg);
    (*ipg).pg = pg;

    ipg
}

/*
 * returns the bottom page of the IndexChain, if IndexChain is empty it
 * initializes it by reading idx->first_pg (the root page)
 */
/// static MdbIndexPage *mdb_index_read_bottom_pg(MdbHandle *mdb, MdbIndex *idx, MdbIndexChain *chain)
unsafe fn mdb_index_read_bottom_pg(
    mdb: *mut MdbHandle,
    idx: *mut MdbIndex,
    chain: *mut MdbIndexChain,
) -> *mut MdbIndexPage {
    // Bind-once: idx is read-only here, chain is read+written.
    let idx_ref: &MdbIndex = &*idx;
    let mut ipg: *mut MdbIndexPage;

    /*
     * if it's new use the root index page (idx->first_pg)
     */
    if (*chain).cur_depth == 0 {
        ipg = &mut (*chain).pages[0];
        mdb_index_page_init(mdb, ipg);
        (*chain).cur_depth = 1;
        (*ipg).pg = idx_ref.first_pg;
        ipg = mdb_find_next_leaf(mdb, idx, chain);
        if ipg.is_null() {
            return std::ptr::null_mut();
        }
    } else {
        ipg = &mut (*chain).pages[((*chain).cur_depth - 1) as usize];
        (*ipg).len = 0;
    }

    mdb_read_pg(mdb, (*ipg).pg as std::os::raw::c_ulong);

    ipg
}

/*
 * unwind the stack and search for new leaf node
 */
/// MdbIndexPage *mdb_index_unwind(MdbHandle *mdb, MdbIndex *idx, MdbIndexChain *chain)
pub unsafe fn mdb_index_unwind(
    mdb: *mut MdbHandle,
    idx: *mut MdbIndex,
    chain: *mut MdbIndexChain,
) -> *mut MdbIndexPage {
    let mut ipg: *mut MdbIndexPage;

    if (*chain).cur_depth == 1 {
        return std::ptr::null_mut();
    }
    /*
     * unwind the stack until we find something or reach
     * the top.
     */
    ipg = std::ptr::null_mut();
    while (*chain).cur_depth > 1 && ipg.is_null() {
        (*chain).cur_depth -= 1;
        ipg = mdb_find_next_leaf(mdb, idx, chain);
        if !ipg.is_null() {
            mdb_index_find_next_on_page(mdb, ipg);
        }
    }
    if (*chain).cur_depth == 1 {
        return std::ptr::null_mut();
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
/// int mdb_index_find_next(MdbHandle *mdb, MdbIndex *idx, MdbIndexChain *chain, guint32 *pg, guint16 *row)
pub unsafe fn mdb_index_find_next(
    mdb: *mut MdbHandle,
    idx: *mut MdbIndex,
    chain: *mut MdbIndexChain,
    pg: *mut guint32,
    row: *mut guint16,
) -> c_int {
    let mut ipg: *mut MdbIndexPage;
    let mut passed: c_int = 0;
    let mut idx_sz: c_int;
    let mut idx_start: c_int;
    let mut compress_bytes: std::os::raw::c_ushort;
    let mut col: *mut MdbColumn;
    let mut pg_row: guint32;

    ipg = mdb_index_read_bottom_pg(mdb, idx, chain);

    /*
     * loop while the sargs don't match
     */
    loop {
        (*ipg).len = 0;
        /*
         * if no more rows on this leaf, try to find a new leaf
         */
        if mdb_index_find_next_on_page(mdb, ipg) == 0 {
            if (*chain).clean_up_mode == 0 {
                if (*ipg).rc == 1 || {
                    ipg = mdb_index_unwind(mdb, idx, chain);
                    ipg.is_null()
                } {
                    (*chain).clean_up_mode = 1;
                }
            }
            if (*chain).clean_up_mode != 0 {
                if (*chain).last_leaf_found == 0 {
                    return 0;
                }
                mdb_read_pg(mdb, (*chain).last_leaf_found as std::os::raw::c_ulong);
                (*chain).last_leaf_found = mdb_get_int32(
                    (*mdb).pg_buf.as_mut_ptr() as *mut std::os::raw::c_void,
                    0x0c,
                ) as guint32;
                mdb_read_pg(mdb, (*chain).last_leaf_found as std::os::raw::c_ulong);
                /* reuse the chain for cleanup mode */
                (*chain).cur_depth = 1;
                ipg = &mut (*chain).pages[0];
                mdb_index_page_init(mdb, ipg);
                (*ipg).pg = (*chain).last_leaf_found;
                if mdb_index_find_next_on_page(mdb, ipg) == 0 {
                    return 0;
                }
            }
        }
        pg_row = mdb_get_int32_msb(
            (*mdb).pg_buf.as_mut_ptr() as *mut std::os::raw::c_void,
            (*ipg).offset + (*ipg).len - 4,
        ) as guint32;
        *row = (pg_row & 0xff) as guint16;
        *pg = pg_row >> 8;
        col = g_ptr_array_index(
            (*(*idx).table).columns,
            ((*idx).key_col_num[0] - 1) as usize,
        ) as *mut MdbColumn;
        idx_sz = mdb_col_fixed_size(col);
        /* handle compressed indexes, single key indexes only? */
        if idx_sz < 0 {
            idx_sz = (*ipg).len - (if (*ipg).start_pos == 1 { 5 } else { 4 });
            // Length from Index - the 4 trailing bytes (data page/row), Skip flags on first page
        }
        compress_bytes = mdb_get_int16(
            (*mdb).pg_buf.as_mut_ptr() as *mut std::os::raw::c_void,
            if IS_JET3(&*mdb) { 0x14 } else { 0x18 },
        ) as std::os::raw::c_ushort;
        if (*idx).num_keys == 1 && idx_sz > 0 && compress_bytes > 1 && (*ipg).start_pos > 1 {
            std::ptr::copy_nonoverlapping(
                std::ptr::addr_of!((*mdb).pg_buf[(*ipg).offset as usize]) as *const u8,
                std::ptr::addr_of_mut!((*ipg).cache_value[(compress_bytes - 1) as usize])
                    as *mut u8,
                (*ipg).len as usize,
            );
        } else {
            idx_start = (*ipg).offset + ((*ipg).len - 4 - idx_sz);
            std::ptr::copy_nonoverlapping(
                std::ptr::addr_of!((*mdb).pg_buf[idx_start as usize]) as *const u8,
                (*ipg).cache_value.as_mut_ptr() as *mut u8,
                idx_sz as usize,
            );
        }

        passed = mdb_index_test_sargs(
            mdb,
            idx,
            (*ipg).cache_value.as_mut_ptr() as *mut c_char,
            idx_sz,
        );
        if passed != 0 {
            (*ipg).rc = 1;
        } else if (*ipg).rc != 0 {
            return 0;
        }

        (*ipg).offset += (*ipg).len;
        if passed != 0 {
            break;
        }
    }

    (*ipg).len
}

/*
 * XXX - FIX ME
 * This function is grossly inefficient.  It scans the entire index building
 * an IndexChain to a specific row.  We should be checking the index pages
 * for matches against the indexed fields to find the proper leaf page, but
 * getting it working first and then make it fast!
 */
/// int mdb_index_find_row(MdbHandle *mdb, MdbIndex *idx, MdbIndexChain *chain, guint32 pg, guint16 row)
pub unsafe fn mdb_index_find_row(
    mdb: *mut MdbHandle,
    idx: *mut MdbIndex,
    chain: *mut MdbIndexChain,
    pg: guint32,
    row: guint16,
) -> c_int {
    let mut ipg: *mut MdbIndexPage;
    let mut passed: c_int = 0;
    let pg_row: guint32 = (pg << 8) | (row as guint32 & 0xff);
    let mut datapg_row: guint32;

    ipg = mdb_index_read_bottom_pg(mdb, idx, chain);

    loop {
        (*ipg).len = 0;
        /*
         * if no more rows on this leaf, try to find a new leaf
         */
        if mdb_index_find_next_on_page(mdb, ipg) == 0 {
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
                ipg = mdb_find_next_leaf(mdb, idx, chain);
                if ipg.is_null() {
                    return 0;
                }
                mdb_index_find_next_on_page(mdb, ipg);
            }
            if (*chain).cur_depth == 1 {
                return 0;
            }
        }
        /* test row and pg */
        datapg_row = mdb_get_int32_msb(
            (*mdb).pg_buf.as_mut_ptr() as *mut std::os::raw::c_void,
            (*ipg).offset + (*ipg).len - 4,
        ) as guint32;
        if pg_row == datapg_row {
            passed = 1;
        }
        (*ipg).offset += (*ipg).len;
        if passed != 0 {
            break;
        }
    }

    /* index chain from root to leaf should now be in "chain" */
    1
}

/// void mdb_index_walk(MdbTableDef *table, MdbIndex *idx)
pub unsafe fn mdb_index_walk(_table: *mut MdbTableDef, _idx: *mut MdbIndex) {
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
            col=g_ptr_array_index(table->columns,idx->key_col_num[i]-1);
        }
    */
}

/// void mdb_index_dump(MdbTableDef *table, MdbIndex *idx)
pub unsafe fn mdb_index_dump(table: *mut MdbTableDef, idx: *mut MdbIndex) {
    let idx_ref: &MdbIndex = &*idx;
    let table_ref: &MdbTableDef = &*table;
    println!("index number     {}", idx_ref.index_num);
    println!("index name       {}", idx_ref.name_str());
    println!("index first page {}", idx_ref.first_pg);
    println!("index rows       {}", idx_ref.num_rows);
    if idx_ref.index_type == 1 {
        println!("index is a primary key");
    }
    let mut i: std::os::raw::c_uint = 0;
    while i < idx_ref.num_keys {
        let col = g_ptr_array_index(
            table_ref.columns,
            (idx_ref.key_col_num[i as usize] - 1) as usize,
        ) as *mut MdbColumn;
        println!(
            "Column {}({}) Sorted {} Unique: {}",
            (*col).name_str(),
            idx_ref.key_col_num[i as usize],
            if idx_ref.key_col_order[i as usize] as c_int == MDB_ASC {
                "ascending"
            } else {
                "descending"
            },
            if idx_ref.flags as c_int & MDB_IDX_UNIQUE != 0 {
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
pub unsafe fn mdb_index_compute_cost(table: *mut MdbTableDef, idx: *mut MdbIndex) -> c_int {
    // Bind-once: both are read-only here.
    let table: &MdbTableDef = &*table;
    let idx: &MdbIndex = &*idx;
    let mut col: *mut MdbColumn;
    let mut sarg: *mut MdbSarg = std::ptr::null_mut();
    let mut not_all_equal: c_int = 0;

    if idx.num_keys == 0 {
        return 0;
    }
    if idx.num_keys > 1 {
        let mut i: std::os::raw::c_uint = 0;
        while i < idx.num_keys {
            col = g_ptr_array_index(table.columns, (idx.key_col_num[i as usize] - 1) as usize)
                as *mut MdbColumn;
            if !(*col).sargs.is_null() {
                sarg = g_ptr_array_index((*col).sargs, 0) as *mut MdbSarg;
            }
            if sarg.is_null() || (*sarg).op != MDB_EQUAL {
                not_all_equal += 1;
            }
            i += 1;
        }
    }

    col = g_ptr_array_index(table.columns, (idx.key_col_num[0] - 1) as usize) as *mut MdbColumn;
    /*
     * if this is the first key column and there are no sargs,
     * then this index is useless.
     */
    if (*col).num_sargs == 0 {
        return 0;
    }

    sarg = g_ptr_array_index((*col).sargs, 0) as *mut MdbSarg;

    /*
     * a like with a wild card first is useless as a sarg */
    if ((*sarg).op == MDB_LIKE || (*sarg).op == MDB_ILIKE) && (*sarg).value.s[0] == b'%' as c_char {
        return 0;
    }

    /*
     * this needs a lot of tweaking.
     */
    if idx.flags as c_int & MDB_IDX_UNIQUE != 0 {
        if idx.num_keys == 1 {
            match (*sarg).op {
                x if x == MDB_EQUAL => return 1,
                x if x == MDB_LIKE || x == MDB_ILIKE => return 4,
                x if x == MDB_ISNULL => return 12,
                _ => return 8,
            }
        } else {
            match (*sarg).op {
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
        match (*sarg).op {
            x if x == MDB_EQUAL => return 2,
            x if x == MDB_LIKE || x == MDB_ILIKE => return 5,
            x if x == MDB_ISNULL => return 12,
            _ => return 10,
        }
    } else {
        match (*sarg).op {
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
pub unsafe fn mdb_choose_index(table: *mut MdbTableDef, choice: *mut c_int) -> MdbStrategy {
    // Bind once. `choice` is a single c_int writer, not aliased with `table`.
    let choice: &mut c_int = &mut *choice;
    let num_idxs = (*table).num_idxs;
    let indices = (*table).indices;
    let mut idx: *mut MdbIndex;
    let mut cost: c_int;
    let mut least: c_int = 99;

    *choice = -1;
    let mut i: std::os::raw::c_uint = 0;
    while i < num_idxs {
        idx = g_ptr_array_index(indices, i as usize) as *mut MdbIndex;
        cost = mdb_index_compute_cost(table, idx);
        if cost != 0 && cost < least {
            least = cost;
            *choice = i as c_int;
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
pub unsafe fn mdb_index_scan_init(mdb: *mut MdbHandle, table: *mut MdbTableDef) {
    let mut i: c_int = 0;

    if mdb_get_option(MDB_USE_INDEX as std::os::raw::c_ulong) != 0
        && mdb_choose_index(table, &mut i) == MdbStrategy::MDB_INDEX_SCAN
    {
        let table: &mut MdbTableDef = &mut *table;
        table.strategy = MdbStrategy::MDB_INDEX_SCAN;
        table.scan_idx = g_ptr_array_index(table.indices, i as usize) as *mut MdbIndex;
        table.chain = g_malloc0(std::mem::size_of::<MdbIndexChain>()) as *mut MdbIndexChain;
        table.mdbidx = mdb_clone_handle(mdb);
        mdb_read_pg(
            table.mdbidx,
            (*table.scan_idx).first_pg as std::os::raw::c_ulong,
        );
    }
}

/// void mdb_index_scan_free(MdbTableDef *table)
pub unsafe fn mdb_index_scan_free(table: *mut MdbTableDef) {
    let table: &mut MdbTableDef = &mut *table;
    if !table.chain.is_null() {
        g_free(table.chain as *mut std::os::raw::c_void);
        table.chain = std::ptr::null_mut();
    }
    if !table.mdbidx.is_null() {
        mdb_close(table.mdbidx);
        table.mdbidx = std::ptr::null_mut();
    }
}

/// void mdb_free_indices(GPtrArray *indices)
pub unsafe fn mdb_free_indices(indices: *mut GPtrArray) {
    if indices.is_null() {
        return;
    }
    let len: guint = (*indices).len;
    let mut i: guint = 0;
    while i < len {
        g_free(g_ptr_array_index(indices, i as usize) as *mut std::os::raw::c_void);
        i += 1;
    }
    g_ptr_array_free(indices, TRUE);
}
