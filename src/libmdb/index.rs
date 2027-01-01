use crate::libmdb::data::mdb_col_fixed_size;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::{
    mdb_clone_handle, mdb_close, mdb_get_int16, mdb_get_int32, mdb_get_int32_msb, mdb_read_alt_pg,
    mdb_read_pg,
};
use crate::libmdb::iconv::mdb_unicode2ascii;
use crate::libmdb::options::mdb_get_option;
use crate::libmdb::sargs::{mdb_test_sarg, mdb_test_string_bytes};
use crate::libmdb::table::{read_pg_if_16, read_pg_if_32, read_pg_if_8, read_pg_if_n};
use crate::mdbtools::*;

/// `IS_JET3(mdb)` macro: `mdb->f->jet_version==MDB_VER_JET3`
///
/// Takes a safe `&MdbHandle`. The inner file field is still a raw pointer
/// because the handle mirrors the C layout, but a live handle is expected to
/// own a valid `MdbFile`.
#[inline]
#[allow(non_snake_case)]
fn IS_JET3(mdb: &MdbHandle) -> bool {
    mdb.fmt.pg_size == 2048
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
    idxs.get(i).map_or(std::ptr::null_mut(), |idx| {
        std::ptr::from_ref(idx).cast_mut()
    })
}

/// Safe shared-reference accessor for a table's index list element.
#[inline]
pub fn mdb_index_ref(idxs: &[MdbIndex], i: usize) -> Option<&MdbIndex> {
    idxs.get(i)
}

/// Read all index definitions, returning false on a read failure.
pub fn mdb_read_indices(mdb: &mut MdbHandle, table: &mut MdbTableDef) -> bool {
    if !table.indices.is_empty() {
        return table.indices.len() == table.num_idxs as usize;
    }
    if table.index_start < 0 {
        return false;
    }
    if table.num_idxs == 0 {
        return crate::libmdb::table::mdb_read_columns(mdb, table);
    }
    if !read_indices_inner(mdb, table) {
        table.indices.clear();
        table.num_idxs = 0;
        table.index_start = -1;
        mdb.read_error = Some("invalid index definition".into());
        return false;
    }
    true
}

fn read_indices_inner(mdb: &mut MdbHandle, table: &mut MdbTableDef) -> bool {
    if !crate::libmdb::table::mdb_read_columns(mdb, table)
        || table.index_start < 0
        || table.index_start > mdb.fmt.pg_size as i32
        || table.num_real_idxs > MDB_PGSIZE as u32
    {
        return false;
    }
    let mut size = 8u64;
    let mut pg = table.entry.table_pg;
    let mut visited = std::collections::HashSet::new();
    while pg != 0 {
        if !visited.insert(pg)
            || mdb_read_alt_pg(mdb, pg) == 0
            || mdb.alt_pg_buf[0] as i32 != MDB_PAGE_TABLE
        {
            return false;
        }
        size += mdb.fmt.pg_size as u64 - 8;
        pg = mdb_get_int32(&mdb.alt_pg_buf, 4) as u64;
    }
    if u64::from(table.num_idxs) > size / if IS_JET3(mdb) { 21 } else { 30 }
        || mdb_read_pg(mdb, table.index_start_pg as u64) == 0
    {
        return false;
    }
    let mut definitions = Vec::new();
    let fmt: &'static MdbFormatConstants = mdb.fmt;
    let mut j: u32;
    let mut key_num;
    let mut col_num: i32;
    let mut cleaned_col_num: i32;
    let mut cur_pos: i32;
    let mut name_sz: i32;
    let idx2_sz: i32;
    let type_offset: i32;
    let index_start_pg: i32 = mdb.cur_pg as i32;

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

    let mut tmpbuf: Vec<u8> = vec![0u8; idx2_sz as usize];
    let mut i: u32 = 0;
    while i < table.num_idxs {
        if !read_pg_if_n(&mut *mdb, Some(&mut tmpbuf), &mut cur_pos, idx2_sz as usize) {
            mdb_free_indices(&mut table.indices);
            return false;
        }
        let idx_val = MdbIndex {
            index_num: mdb_get_int16(&tmpbuf, 4),
            index_type: tmpbuf[type_offset as usize],
            ..Default::default()
        };
        definitions.push(mdb_get_int32(&tmpbuf, if IS_JET3(mdb) { 4 } else { 8 }) as u32);

        table.indices.push(idx_val);
        i += 1;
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
        if read_pg_if_n(
            &mut *mdb,
            Some(&mut namebuf),
            &mut cur_pos,
            name_sz as usize,
        ) {
            let name = &mut table.indices[i as usize].name;
            mdb_unicode2ascii(&mut *mdb, &namebuf, name);
        } else {
            return false;
        }
        i += 1;
    }

    // A logical index number may have gaps. Use the actual definition number.
    if mdb_read_alt_pg(mdb, table.entry.table_pg) == 0 {
        return false;
    }
    for (pidx_i, def) in definitions.into_iter().enumerate() {
        if table.indices[pidx_i].index_type == 2 {
            continue;
        }
        if def >= table.num_real_idxs || mdb_read_pg(mdb, index_start_pg as u64) == 0 {
            return false;
        }
        let jet3 = IS_JET3(mdb);
        cur_pos = table.index_start + (if jet3 { 39 } else { 52 }) * def as i32;
        if !jet3 && !read_pg_if_n(mdb, None, &mut cur_pos, 4) {
            return false;
        }
        table.indices[pidx_i].num_rows = mdb_get_int32(
            &mdb.alt_pg_buf,
            fmt.tab_cols_start_offset as i32 + def as i32 * fmt.tab_ridx_entry_size as i32,
        ) as i32;
        key_num = {
            let mut kn = 0usize;
            for _j in 0..MDB_MAX_IDX_COLS {
                col_num = read_pg_if_16(&mut *mdb, &mut cur_pos) as i32;
                if col_num == 0xFFFF {
                    if !read_pg_if_n(mdb, None, &mut cur_pos, 1) {
                        return false;
                    }
                    continue;
                }
                /* here we have the internal column number that does not
                 * always match the table columns because of deletions */
                cleaned_col_num = -1;
                let mut k: u32 = 0;
                while k < table.num_cols {
                    let Some(col) = table.columns.get(k as usize) else {
                        return false;
                    };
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
                    if !read_pg_if_n(mdb, None, &mut cur_pos, 1) {
                        return false;
                    }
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

        if !read_pg_if_n(mdb, None, &mut cur_pos, 4) {
            return false;
        } // Skip Usage map information
        table.indices[pidx_i].first_pg = read_pg_if_32(&mut *mdb, &mut cur_pos);

        if !IS_JET3(&*mdb) && !read_pg_if_n(mdb, None, &mut cur_pos, 4) {
            return false;
        }

        table.indices[pidx_i].flags = read_pg_if_8(&mut *mdb, &mut cur_pos);
        if !IS_JET3(&*mdb) && !read_pg_if_n(mdb, None, &mut cur_pos, 5) {
            return false;
        }
        if cur_pos < 0 {
            return false;
        }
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
    if hash.is_empty() {
        return;
    }
    let len = len.min(hash.len() - 1);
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
    let (Some(input), Some(output)) = (src.get(..sz as usize), dest.get_mut(..sz as usize)) else {
        return;
    };
    for (out, &b) in output.iter_mut().zip(input.iter().rev()) {
        *out = b;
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
            idx_sarg.value = MdbValue::Int((swapped ^ 0x80) as i32);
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
    columns: &mut [Box<MdbColumn>],
    buf: &[u8],
) -> i32 {
    if !valid_keys(idx, columns) {
        return 0;
    }
    // A key comparison is only a prefilter. Do not lose rows when the
    // collation, multiple-column layout or descending encoding is unknown.
    // mdb_read_row evaluates the complete predicate on the original data.
    if idx.num_keys != 1 || idx.key_col_order[0] != MDB_ASC as u8 {
        return 1;
    }
    let col = &columns[idx.key_col_num[0] as usize - 1];
    let actual = match col.col_type {
        MDB_LONGINT if buf.len() == 4 => {
            i32::from_be_bytes([buf[0] ^ 0x80, buf[1], buf[2], buf[3]])
        }
        MDB_INT if buf.len() == 2 => i32::from(i16::from_be_bytes([buf[0] ^ 0x80, buf[1]])),
        _ => return 1,
    };
    i32::from(col.sargs.iter().all(|s| {
        !matches!(s.value, MdbValue::Int(_) | MdbValue::Double(_))
            || crate::libmdb::sargs::mdb_test_double(s.op, s.value.as_f64(), f64::from(actual)) != 0
    }))
}

fn valid_keys(idx: &MdbIndex, columns: &[Box<MdbColumn>]) -> bool {
    idx.num_keys > 0
        && idx
            .key_col_num
            .get(..idx.num_keys as usize)
            .is_some_and(|keys| {
                keys.iter()
                    .all(|&key| key > 0 && key as usize <= columns.len())
            })
}

/*
 * pack the pages bitmap
 */
/// int mdb_index_pack_bitmap(MdbHandle *mdb, MdbIndexPage *ipg)
pub fn mdb_index_pack_bitmap(mdb: &mut MdbHandle, ipg: &mut MdbIndexPage) -> i32 {
    let (base, end) = if IS_JET3(mdb) {
        (0x16, 0xf8)
    } else {
        (0x1b, 0x1e0)
    };
    let mut staged = [0u8; 0x1e0];
    let bitmap = &mut staged[base..end];
    for pair in ipg.idx_starts.windows(2) {
        let start = pair[0] as usize;
        let next = pair[1] as usize;
        if next == 0 {
            break;
        }
        if start < end || next <= start || next > mdb.fmt.pg_size as usize {
            return -1;
        }
        let bit = next - end;
        let Some(byte) = bitmap.get_mut(bit / 8) else {
            return -1;
        };
        *byte |= 1 << (bit % 8);
    }
    mdb.pg_buf[base..end].copy_from_slice(bitmap);
    0
}

/*
 * unpack the pages bitmap
 */
/// int mdb_index_unpack_bitmap(MdbHandle *mdb, MdbIndexPage *ipg)
pub fn mdb_index_unpack_bitmap(mdb: &MdbHandle, ipg: &mut MdbIndexPage) -> i32 {
    let (base, end) = if IS_JET3(mdb) {
        (0x16, 0xf8)
    } else {
        (0x1b, 0x1e0)
    };
    let bitmap = &mdb.pg_buf[base..end];
    let mut elem = 1usize;
    ipg.idx_starts[0] = end as u16;
    for (byte, &mask) in bitmap.iter().enumerate() {
        let mut bits = if byte == 0 { mask & !1 } else { mask };
        while bits != 0 {
            let next = end + 8 * byte + bits.trailing_zeros() as usize;
            if elem + 1 >= ipg.idx_starts.len() || next > mdb.fmt.pg_size as usize {
                ipg.idx_starts.fill(0);
                return 0;
            }
            ipg.idx_starts[elem] = next as u16;
            elem += 1;
            bits &= bits - 1;
        }
    }
    ipg.idx_starts[elem] = 0;
    elem as i32
}

/*
 * find the next entry on a page (either index or leaf). Uses state information
 * stored in the MdbIndexPage across calls.
 */
/// int mdb_index_find_next_on_page(MdbHandle *mdb, MdbIndexPage *ipg)
pub fn mdb_index_find_next_on_page(mdb: &MdbHandle, ipg: &mut MdbIndexPage) -> i32 {
    if ipg.pg == 0 || ipg.start_pos as usize >= ipg.idx_starts.len() - 1 {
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
    if ipg.len <= 0 || ipg.offset < 0 || ipg.offset.saturating_add(ipg.len) > mdb.fmt.pg_size as i32
    {
        return 0;
    }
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
    mdb_index_page_reset(mdb, &mut *ipg);
}

/*
 * find the next leaf page if any given a chain. Assumes any exhausted leaf
 * pages at the end of the chain have been peeled off before the call.
 */
/// MdbIndexPage *mdb_find_next_leaf(MdbHandle *mdb, MdbIndex *idx, MdbIndexChain *chain)
//
// Returns the index of the "current" page within `chain.pages` (i.e.
// `(chain.cur_depth - 1) as usize`) instead of a raw alias. The index is stable
// because `chain.pages` is a fixed-size array, and it is re-resolved after any
// call that mutates `cur_depth`, so it never goes stale.
pub fn mdb_find_next_leaf(
    mdb: &mut MdbHandle,
    idx: &mut MdbIndex,
    chain: &mut MdbIndexChain,
) -> Option<usize> {
    let idx_pg = mdb_index_read_bottom_pg(mdb, idx, chain)?;

    /*
     * If we are at the first page deep and it's not an index page then
     * we are simply done. (there is no page to find
     */

    if mdb.pg_buf[0] as i32 == MDB_PAGE_LEAF {
        /* Indexes can have leaves at the end that don't appear
         * in the upper tree, stash the last index found so
         * we can follow it at the end.  */
        chain.last_leaf_found = chain.pages[idx_pg].pg;
        return Some(idx_pg);
    }

    /*
     * apply sargs here, currently we don't
     */
    if mdb.pg_buf[0] as i32 != MDB_PAGE_INDEX {
        return None;
    }
    let page = &mut chain.pages[idx_pg];
    if mdb_index_find_next_on_page(mdb, page) < 4 {
        return None;
    }
    let end = (page.offset + page.len) as usize;
    let child = &mdb.pg_buf[end - 3..end];
    let pg: u32 = u32::from_be_bytes([0, child[0], child[1], child[2]]);
    page.offset += page.len;
    if pg == 0
        || chain.pages[..chain.cur_depth as usize]
            .iter()
            .any(|entry| entry.pg == pg)
    {
        mdb.read_error = Some("invalid index child page".into());
        return None;
    }
    mdb_chain_add_page(mdb, chain, pg)?;
    mdb_find_next_leaf(mdb, idx, chain)
}

/// static MdbIndexPage *mdb_chain_add_page(MdbHandle *mdb, MdbIndexChain *chain, u32 pg)
//
// Returns the index of the newly-added page within `chain.pages` (the new
// `(chain.cur_depth - 1) as usize`), or `None` when the depth limit is hit.
fn mdb_chain_add_page(mdb: &mut MdbHandle, chain: &mut MdbIndexChain, pg: u32) -> Option<usize> {
    if chain.cur_depth as usize >= MDB_MAX_INDEX_DEPTH {
        mdb.read_error = Some("index depth limit exceeded".into());
        eprintln!("Error! maximum index depth of {} exceeded.  This is probably due to a programming bug, If you are confident that your indexes really are this deep, adjust MDB_MAX_INDEX_DEPTH in mdbtools.h and recompile.", MDB_MAX_INDEX_DEPTH);
        return None;
    }
    chain.cur_depth += 1;
    let idx_pg = (chain.cur_depth - 1) as usize;
    mdb_index_page_init(&*mdb, &mut chain.pages[idx_pg]);
    chain.pages[idx_pg].pg = pg;

    Some(idx_pg)
}

/*
 * returns the bottom page of the IndexChain, if IndexChain is empty it
 * initializes it by reading idx->first_pg (the root page)
 */
/// static MdbIndexPage *mdb_index_read_bottom_pg(MdbHandle *mdb, MdbIndex *idx, MdbIndexChain *chain)
//
// Returns the index of the bottom page within `chain.pages`. The index is
// re-resolved (`(chain.cur_depth - 1) as usize`) after `mdb_find_next_leaf`
// mutates `cur_depth`, so it is always current.
fn mdb_index_read_bottom_pg(
    mdb: &mut MdbHandle,
    idx: &mut MdbIndex,
    chain: &mut MdbIndexChain,
) -> Option<usize> {
    let idx_pg: usize;

    /*
     * if it's new use the root index page (idx->first_pg)
     */
    if chain.cur_depth as usize > chain.pages.len() {
        return None;
    }
    if chain.cur_depth == 0 {
        mdb_index_page_init(&*mdb, &mut chain.pages[0]);
        chain.cur_depth = 1;
        chain.pages[0].pg = idx.first_pg;
        idx_pg = mdb_find_next_leaf(mdb, idx, chain)?;
    } else {
        idx_pg = (chain.cur_depth - 1) as usize;
        chain.pages[idx_pg].len = 0;
    }

    if mdb_read_pg(mdb, chain.pages[idx_pg].pg as u64) == 0 {
        return None;
    }

    Some(idx_pg)
}

/*
 * unwind the stack and search for new leaf node
 */
/// MdbIndexPage *mdb_index_unwind(MdbHandle *mdb, MdbIndex *idx, MdbIndexChain *chain)
//
// Returns the index of the found page within `chain.pages`, re-resolved by
// `mdb_find_next_leaf` after each `cur_depth` change.
pub fn mdb_index_unwind(
    mdb: &mut MdbHandle,
    idx: &mut MdbIndex,
    chain: &mut MdbIndexChain,
) -> Option<usize> {
    if chain.cur_depth <= 1 || chain.cur_depth as usize > chain.pages.len() {
        return None;
    }
    /*
     * unwind the stack until we find something or reach
     * the top.
     */
    let mut idx_pg = None;
    while chain.cur_depth > 1 && idx_pg.is_none() {
        chain.cur_depth -= 1;
        idx_pg = mdb_find_next_leaf(mdb, idx, chain);
        if let Some(i) = idx_pg {
            mdb_index_find_next_on_page(&*mdb, &mut chain.pages[i]);
        }
    }
    if chain.cur_depth == 1 {
        return None;
    }
    idx_pg
}

// A leaf linked from its predecessor can be absent from the parent
// index. Both traversal and exact row lookup must follow that final chain.
fn next_entry(
    mdb: &mut MdbHandle,
    idx: &mut MdbIndex,
    chain: &mut MdbIndexChain,
    mut i: usize,
) -> Option<usize> {
    loop {
        if mdb_index_find_next_on_page(mdb, &mut chain.pages[i]) != 0 {
            break;
        }
        if chain.clean_up_mode == 0 {
            if let Some(next) = mdb_index_unwind(mdb, idx, chain) {
                i = next;
                if chain.pages[i].len > 0 {
                    break;
                }
                continue;
            }
            chain.clean_up_mode = 1;
        }
        let last = chain.last_leaf_found;
        if last == 0 || !chain.visited_leaves.insert(last) || mdb_read_pg(mdb, last.into()) == 0 {
            return None;
        }
        let next = mdb_get_int32(&mdb.pg_buf, 0x0c) as u32;
        if next == 0 {
            return None;
        }
        if chain.visited_leaves.contains(&next)
            || mdb_read_pg(mdb, next.into()) == 0
            || mdb.pg_buf[0] as i32 != MDB_PAGE_LEAF
        {
            mdb.read_error = Some("invalid index leaf link".into());
            return None;
        }
        chain.last_leaf_found = next;
        chain.cur_depth = 1;
        i = 0;
        mdb_index_page_init(mdb, &mut chain.pages[i]);
        chain.pages[i].pg = next;
    }
    if chain.pages[i].len < 4 {
        mdb.read_error = Some("short index entry".into());
        return None;
    }
    Some(i)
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
    columns: &mut [Box<MdbColumn>],
    chain: &mut MdbIndexChain,
    pg: &mut u32,
    row: &mut u16,
) -> i32 {
    let mut ipg: usize;
    if !valid_keys(idx, columns) {
        return 0;
    }
    let mut pg_row: u32;

    let Some(start) = mdb_index_read_bottom_pg(mdb, idx, chain) else {
        return 0;
    };
    ipg = start;

    /*
     * loop while the sargs don't match
     */
    loop {
        let Some(next) = next_entry(mdb, idx, chain, ipg) else {
            return 0;
        };
        ipg = next;
        pg_row = mdb_get_int32_msb(
            &mdb.pg_buf,
            chain.pages[ipg].offset + chain.pages[ipg].len - 4,
        ) as u32;
        *row = (pg_row & 0xff) as u16;
        *pg = pg_row >> 8;
        let col = &columns[(idx.key_col_num[0] - 1) as usize];
        let page = &mut chain.pages[ipg];
        let data = &mdb.pg_buf[page.offset as usize..(page.offset + page.len - 4) as usize];
        let compressed =
            mdb_get_int16(&mdb.pg_buf, if IS_JET3(mdb) { 0x14 } else { 0x18 }) as usize;
        let prefix = if page.start_pos > 1 {
            compressed.saturating_sub(1)
        } else {
            0
        };
        let suffix = if prefix > 0 {
            data
        } else {
            data.get(1..).unwrap_or_default()
        };
        let width = mdb_col_fixed_size(col);
        // Keep only key data (never page/slot bytes) across compressed entries.
        // Partial and variable keys cannot safely reject candidates.
        let key = if idx.num_keys == 1
            && width > 0
            && prefix + suffix.len() == width as usize
            && width as usize <= page.cache_value.len()
            && compressed != 1
        {
            page.cache_value[prefix..width as usize].copy_from_slice(suffix);
            &page.cache_value[..width as usize]
        } else {
            &[]
        };
        let passed = mdb_index_test_sargs(mdb, idx, columns, key);
        page.offset += page.len;
        // A nonmatching key does not end a scan, for example with <>.
        if passed != 0 {
            break;
        }
    }

    chain.pages[ipg].len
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
    if pg > 0xffffff || row > 255 {
        return 0;
    }
    let target = (pg << 8) | u32::from(row);
    let Some(mut i) = mdb_index_read_bottom_pg(mdb, idx, chain) else {
        return 0;
    };
    loop {
        let Some(next) = next_entry(mdb, idx, chain, i) else {
            return 0;
        };
        i = next;
        let page = &mut chain.pages[i];
        page.offset += page.len;
        if mdb_get_int32_msb(&mdb.pg_buf, page.offset - 4) as u32 == target {
            return 1;
        }
    }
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
pub fn mdb_index_dump(table: &MdbTableDef, idx: &MdbIndex) -> std::io::Result<()> {
    write_index_dump(table, idx, &mut std::io::stdout().lock())
}

pub(crate) fn write_index_dump(
    table: &MdbTableDef,
    idx: &MdbIndex,
    out: &mut dyn std::io::Write,
) -> std::io::Result<()> {
    let idx_ref: &MdbIndex = idx;
    let table_ref: &MdbTableDef = table;
    writeln!(out, "index number     {}", idx_ref.index_num)?;
    writeln!(out, "index name       {}", idx_ref.name_str())?;
    writeln!(out, "index first page {}", idx_ref.first_pg)?;
    writeln!(out, "index rows       {}", idx_ref.num_rows)?;
    if idx_ref.index_type == 1 {
        writeln!(out, "index is a primary key")?;
    }
    let mut i: u32 = 0;
    if !valid_keys(idx_ref, &table_ref.columns) {
        return Ok(());
    }
    while i < idx_ref.num_keys {
        let col = &table_ref.columns[(idx_ref.key_col_num[i as usize] - 1) as usize];
        writeln!(
            out,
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
        )?;
        i += 1;
    }
    mdb_index_walk(table, idx);
    Ok(())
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
    let mut not_all_equal: i32 = 0;

    if !valid_keys(idx, &table.columns) {
        return 0;
    }
    if idx.num_keys > 1 {
        let mut i: u32 = 0;
        while i < idx.num_keys {
            let col = &table.columns[(idx.key_col_num[i as usize] - 1) as usize];
            if col.sargs.first().is_none_or(|s| s.op != MDB_EQUAL) {
                not_all_equal += 1;
            }
            i += 1;
        }
    }

    let col = &table.columns[(idx.key_col_num[0] - 1) as usize];
    /*
     * if this is the first key column and there are no sargs,
     * then this index is useless.
     */
    if col.sargs.is_empty() {
        return 0;
    }

    // From here on the first sarg of the first key column is always present.
    let sargs = &col.sargs;
    let sarg: &MdbSarg = &sargs[0];

    /*
     * a like with a wild card first is useless as a sarg */
    if (sarg.op == MDB_LIKE || sarg.op == MDB_ILIKE) && sarg.value.as_bytes().first() == Some(&b'%')
    {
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
    let num_idxs = table.num_idxs.min(table.indices.len() as u32);
    let indices = &table.indices;
    let mut cost: i32;
    let mut least: i32 = 99;

    *choice = -1;
    let mut i: u32 = 0;
    while i < num_idxs {
        let idx = &indices[i as usize];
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
        table.mdbidx = Some(mdb_clone_handle(mdb));
        let first_pg = table.indices[i as usize].first_pg;
        if mdb_read_pg(table.mdbidx.as_deref_mut().unwrap(), first_pg as u64) == 0 {
            mdb_index_scan_free(table);
            table.strategy = MdbStrategy::MDB_TABLE_SCAN;
            table.scan_idx = None;
            mdb.read_error = Some("cannot read root index page".into());
        }
    }
}

/// void mdb_index_scan_free(MdbTableDef *table)
pub fn mdb_index_scan_free(table: &mut MdbTableDef) {
    table.chain = None;
    if let Some(idxh) = table.mdbidx.take() {
        // Free via mdb_close (not a plain drop): it also frees the handle's
        // catalog/iconv/backends, matching the original raw-pointer teardown.
        mdb_close(idxh);
    }
}

/// Free all index definitions in `indices`.
pub fn mdb_free_indices(indices: &mut Vec<MdbIndex>) {
    // `MdbIndex` is a flat struct (no inner heap fields); clearing drops the
    // owned values, same as the old per-element `g_free`.
    indices.clear();
}
