//! Translation of `src/libmdb/file.c`

use crate::libmdb::backend::{mdb_remove_backends, mdb_set_default_backend};
use crate::libmdb::catalog::mdb_free_catalog;
use crate::libmdb::data::{
    mdb_set_bind_size, mdb_set_boolean_fmt_numbers, mdb_set_date_fmt, mdb_set_repid_fmt,
    mdb_set_shortdate_fmt,
};
use crate::libmdb::fakeglib::*;
use crate::libmdb::iconv::{mdb_iconv_close, mdb_iconv_init};
use crate::libmdb::rc4::mdbi_rc4;
use crate::mdbtools::*;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::raw::{c_char, c_void};
use std::ptr;

/* ------------------------------------------------------------------ */
/* local glib-ish helpers not present in fakeglib                      */
/* ------------------------------------------------------------------ */
unsafe fn g_malloc0(size: usize) -> *mut c_void {
    crate::libmdb::fakeglib::g_malloc0(size)
}
unsafe fn g_free(ptr: *mut c_void) {
    crate::libmdb::fakeglib::g_free(ptr)
}
unsafe fn g_memdup2(src: *const c_void, len: usize) -> *mut c_void {
    g_memdup(src, len)
}

/// MdbFormatConstants MdbJet4Constants = { ... };
pub static MdbJet4Constants: MdbFormatConstants = MdbFormatConstants {
    pg_size: 4096,
    row_count_offset: 0x0c,
    tab_num_rows_offset: 16,
    tab_num_cols_offset: 45,
    tab_num_idxs_offset: 47,
    tab_num_ridxs_offset: 51,
    tab_usage_map_offset: 55,
    tab_first_dpg_offset: 56,
    tab_cols_start_offset: 63,
    tab_ridx_entry_size: 12,
    col_scale_offset: 11,
    col_prec_offset: 12,
    col_flags_offset: 15,
    col_size_offset: 23,
    col_num_offset: 5,
    tab_col_entry_size: 25,
    tab_free_map_offset: 59,
    tab_col_offset_var: 7,
    tab_col_offset_fixed: 21,
    tab_row_col_num_offset: 9,
};

/// MdbFormatConstants MdbJet3Constants = { ... };
pub static MdbJet3Constants: MdbFormatConstants = MdbFormatConstants {
    pg_size: 2048,
    row_count_offset: 0x08,
    tab_num_rows_offset: 12,
    tab_num_cols_offset: 25,
    tab_num_idxs_offset: 27,
    tab_num_ridxs_offset: 31,
    tab_usage_map_offset: 35,
    tab_first_dpg_offset: 36,
    tab_cols_start_offset: 43,
    tab_ridx_entry_size: 8,
    col_scale_offset: 9,
    col_prec_offset: 10,
    col_flags_offset: 13,
    col_size_offset: 16,
    col_num_offset: 1,
    tab_col_entry_size: 18,
    tab_free_map_offset: 39,
    tab_col_offset_var: 3,
    tab_col_offset_fixed: 14,
    tab_row_col_num_offset: 5,
};

/// static char *mdb_find_file(const char *file_name)
unsafe fn mdb_find_file(file_name: *const c_char) -> *mut c_char {
    /* Convert the incoming C string to a Path. On unix, paths can be
     * arbitrary bytes (not necessarily UTF-8), so route through OsStr.
     * On non-unix we accept whatever to_str() gives us. */
    fn cstr_to_pathbuf(bytes: &[u8]) -> std::path::PathBuf {
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let os = std::ffi::OsStr::from_bytes(bytes);
            std::path::PathBuf::from(os)
        }
        #[cfg(not(unix))]
        {
            std::path::PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
        }
    }

    if file_name.is_null() {
        return ptr::null_mut();
    }
    let candidate = cstr_to_pathbuf(c_str_bytes(file_name));

    /* try the provided file name first */
    if std::fs::metadata(&candidate).is_ok() {
        let result = g_strdup(file_name);
        if result.is_null() {
            eprintln!("Can't alloc filename");
        }
        return result;
    }

    /* Now pull apart $MDBPATH and try those */
    let mdbpath = match std::env::var("MDBPATH") {
        Ok(s) if !s.is_empty() => s,
        _ => return ptr::null_mut(),
    };

    let file_bytes = c_str_bytes(file_name);
    for dir in mdbpath.split(':') {
        if dir.is_empty() {
            continue;
        }
        // Build dir + "/" + file_name (bytewise so non-UTF-8 file names
        // survive intact on unix).
        let mut combined: Vec<u8> = Vec::with_capacity(dir.len() + 1 + file_bytes.len());
        combined.extend_from_slice(dir.as_bytes());
        combined.push(b'/');
        combined.extend_from_slice(file_bytes);

        #[cfg(unix)]
        let exists = {
            use std::os::unix::ffi::OsStrExt;
            std::fs::metadata(std::ffi::OsStr::from_bytes(&combined)).is_ok()
        };
        #[cfg(not(unix))]
        let exists = std::str::from_utf8(&combined)
            .map(|s| std::fs::metadata(s).is_ok())
            .unwrap_or(false);

        if exists {
            // Return as a malloc-allocated C string so the caller's
            // g_free path stays unchanged.
            let n = combined.len();
            let out = g_malloc0(n + 1) as *mut c_char;
            std::ptr::copy_nonoverlapping(combined.as_ptr(), out as *mut u8, n);
            return out;
        }
    }
    ptr::null_mut()
}

/// static MdbHandle *mdb_handle_from_stream(FILE *stream, MdbFileFlags flags)
unsafe fn mdb_handle_from_stream(stream: *mut MdbStream, flags: MdbFileFlags) -> *mut MdbHandle {
    let mdb = Box::into_raw(Box::new(MdbHandle::default()));
    mdb_set_default_backend(mdb, c"access".as_ptr());
    mdb_set_date_fmt(mdb, c"%x %X".as_ptr());
    mdb_set_shortdate_fmt(mdb, c"%x".as_ptr());
    mdb_set_bind_size(mdb, MDB_BIND_SIZE);
    mdb_set_boolean_fmt_numbers(mdb);
    mdb_set_repid_fmt(mdb, MdbUuidFormat::MDB_BRACES_4_2_2_8);

    /* HAVE_ICONV */
    (*mdb).iconv_in = (-1isize) as *mut c_void;
    (*mdb).iconv_out = (-1isize) as *mut c_void;

    /* need something to bootstrap with, reassign after page 0 is read */
    (*mdb).fmt = &MdbJet3Constants;
    (*mdb).f = g_new0::<MdbFile>();
    (*(*mdb).f).refs = 1;
    (*(*mdb).f).stream = stream;
    if (flags as i32) & (MdbFileFlags::MDB_WRITABLE as i32) != 0 {
        (*(*mdb).f).writable = TRUE;
    }

    if mdb_read_pg(mdb, 0) == 0 {
        // fprintf(stderr,"Couldn't read first page.\n");
        mdb_close(mdb);
        return ptr::null_mut();
    }
    if (*mdb).pg_buf[0] != 0 {
        mdb_close(mdb);
        return ptr::null_mut();
    }
    (*(*mdb).f).jet_version =
        mdb_get_byte((*mdb).pg_buf.as_mut_ptr() as *mut c_void, 0x14) as u32;
    match (*(*mdb).f).jet_version as i32 {
        MDB_VER_JET3 => {
            (*mdb).fmt = &MdbJet3Constants;
        }
        MDB_VER_JET4 | MDB_VER_ACCDB_2007 | MDB_VER_ACCDB_2010 | MDB_VER_ACCDB_2013
        | MDB_VER_ACCDB_2016 | MDB_VER_ACCDB_2019 => {
            (*mdb).fmt = &MdbJet4Constants;
        }
        _ => {
            eprintln!("Unknown Jet version: {:x}", (*(*mdb).f).jet_version);
            mdb_close(mdb);
            return ptr::null_mut();
        }
    }

    let mut tmp_key: [u8; 4] = [0xC7, 0xDA, 0x39, 0x6B];
    mdbi_rc4(
        tmp_key.as_mut_ptr(),
        tmp_key.len() as u32,
        (*mdb).pg_buf.as_mut_ptr().add(0x18),
        if (*(*mdb).f).jet_version == MDB_VER_JET3 as u32 {
            126
        } else {
            128
        },
    );

    if (*(*mdb).f).jet_version == MDB_VER_JET3 as u32 {
        (*(*mdb).f).lang_id =
            mdb_get_int16((*mdb).pg_buf.as_mut_ptr() as *mut c_void, 0x3a) as u16;
    } else {
        (*(*mdb).f).lang_id =
            mdb_get_int16((*mdb).pg_buf.as_mut_ptr() as *mut c_void, 0x6e) as u16;
    }
    (*(*mdb).f).code_page =
        mdb_get_int16((*mdb).pg_buf.as_mut_ptr() as *mut c_void, 0x3c) as u16;
    (*(*mdb).f).db_key = mdb_get_int32((*mdb).pg_buf.as_mut_ptr() as *mut c_void, 0x3e) as u32;
    if (*(*mdb).f).jet_version == MDB_VER_JET3 as u32 {
        /* JET4 needs additional masking with the DB creation date, currently unsupported */
        /* Bug - JET3 supports 20 byte passwords, this is currently just 14 bytes */
        std::ptr::copy_nonoverlapping(
            (*mdb).pg_buf.as_ptr().add(0x42),
            (*(*mdb).f).db_passwd.as_mut_ptr(),
            std::mem::size_of_val(&(*(*mdb).f).db_passwd),
        );
    }

    mdb_iconv_init(mdb);

    mdb
}

/// MdbHandle *mdb_open_buffer(void *buffer, size_t len, MdbFileFlags flags)
///
/// In C, this used `fmemopen` to alias the caller's buffer. In the Rust port
/// we copy `len` bytes from `buffer` into a `Box<[u8]>` and wrap it in a
/// `Cursor`. Callers are expected to treat the buffer as read-only after this
/// call (matches the existing `mdb_open_buffer` test usage).
pub unsafe fn mdb_open_buffer(
    buffer: *mut c_void,
    len: usize,
    flags: MdbFileFlags,
) -> *mut MdbHandle {
    if buffer.is_null() {
        eprintln!("Couldn't open memory buffer");
        return ptr::null_mut();
    }
    let slice = std::slice::from_raw_parts(buffer as *const u8, len);
    let owned: Box<[u8]> = slice.to_vec().into_boxed_slice();
    let stream = Box::new(MdbStream::Mem(std::io::Cursor::new(owned)));
    mdb_handle_from_stream(Box::into_raw(stream), flags)
}

/// MdbHandle *mdb_open(const char *filename, MdbFileFlags flags)
pub unsafe fn mdb_open(filename: *const c_char, flags: MdbFileFlags) -> *mut MdbHandle {
    let filepath = mdb_find_file(filename);
    if filepath.is_null() {
        eprintln!("File not found");
        return ptr::null_mut();
    }

    let path_str = match std::str::from_utf8(c_str_bytes(filepath)) {
        Ok(s) => s.to_owned(),
        Err(_) => {
            // Non-UTF-8 path: fall back to bytes via OsStr (no allocation
            // failure path here; just bail if the string is empty).
            eprintln!(
                "Couldn't open file {}",
                String::from_utf8_lossy(c_str_bytes(filepath))
            );
            g_free(filepath as *mut c_void);
            return ptr::null_mut();
        }
    };

    let writable = (flags as i32) & (MdbFileFlags::MDB_WRITABLE as i32) != 0;
    let open_res = if writable {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path_str)
    } else {
        std::fs::File::open(&path_str)
    };

    let file = match open_res {
        Ok(f) => f,
        Err(_) => {
            eprintln!("Couldn't open file {}", path_str);
            g_free(filepath as *mut c_void);
            return ptr::null_mut();
        }
    };

    g_free(filepath as *mut c_void);

    let stream = Box::new(MdbStream::File(file));
    mdb_handle_from_stream(Box::into_raw(stream), flags)
}

/// void mdb_close(MdbHandle *mdb)
pub unsafe fn mdb_close(mdb: *mut MdbHandle) {
    if mdb.is_null() {
        return;
    }
    mdb_free_catalog(mdb);
    g_free((*mdb).stats as *mut c_void);
    g_free((*mdb).backend_name as *mut c_void);

    if !(*mdb).f.is_null() {
        if (*(*mdb).f).refs > 1 {
            (*(*mdb).f).refs -= 1;
        } else {
            if !(*(*mdb).f).stream.is_null() {
                // Reconstitute the Box we created in `mdb_open` /
                // `mdb_open_buffer` and drop it. This closes the underlying
                // `std::fs::File` or releases the in-memory cursor buffer.
                drop(Box::from_raw((*(*mdb).f).stream));
                (*(*mdb).f).stream = ptr::null_mut();
            }
            g_free((*mdb).f as *mut c_void);
        }
    }

    mdb_iconv_close(mdb);
    mdb_remove_backends(mdb);

    drop(Box::from_raw(mdb));
}

/// MdbHandle *mdb_clone_handle(MdbHandle *mdb)
pub unsafe fn mdb_clone_handle(mdb: *mut MdbHandle) -> *mut MdbHandle {
    // Box-allocate a fresh handle and copy only the "cloneable" prefix fields
    // (everything before `catalog`); the rest start at their `Default` and are
    // re-initialised below. (Replaces the old whole-struct `g_memdup2` +
    // `write_bytes`, which is UB now that `catalog` owns a `Vec`.)
    let newmdb = Box::into_raw(Box::new(MdbHandle::default()));
    (*newmdb).f = (*mdb).f;
    (*newmdb).cur_pg = (*mdb).cur_pg;
    (*newmdb).row_num = (*mdb).row_num;
    (*newmdb).cur_pos = (*mdb).cur_pos;
    (*newmdb).pg_buf = (*mdb).pg_buf;
    (*newmdb).alt_pg_buf = (*mdb).alt_pg_buf;
    (*newmdb).fmt = (*mdb).fmt;
    (*newmdb).bind_size = (*mdb).bind_size;
    (*newmdb).repid_fmt = (*mdb).repid_fmt;
    (*newmdb).boolean_false_value = (*mdb).boolean_false_value;
    (*newmdb).boolean_true_value = (*mdb).boolean_true_value;
    (*newmdb).num_catalog = (*mdb).num_catalog;

    for &entry in &(*mdb).catalog {
        // `MdbCatalogEntry` is Box-allocated and its `Clone` resets `props` to
        // an empty `Vec` (the C code memdup'd then nulled `props`).
        let data = Box::into_raw(Box::new((*entry).clone()));
        (*data).mdb = newmdb;
        (*newmdb).catalog.push(data);
    }

    mdb_iconv_init(newmdb);
    mdb_set_default_backend(newmdb, (*mdb).backend_name);

    // formats for the source handle may have been changed from
    // the backend's default formats, so we need to explicitly copy them here
    mdb_set_date_fmt(newmdb, (*mdb).date_fmt().as_ptr());
    mdb_set_shortdate_fmt(newmdb, (*mdb).shortdate_fmt().as_ptr());
    mdb_set_repid_fmt(newmdb, (*mdb).repid_fmt);

    if !(*mdb).f.is_null() {
        (*(*mdb).f).refs += 1;
    }

    newmdb
}

/*
** mdb_read a wrapper for read that bails if anything is wrong
*/
/// ssize_t mdb_read_pg(MdbHandle *mdb, unsigned long pg)
pub unsafe fn mdb_read_pg(mdb: *mut MdbHandle, pg: u64) -> isize {
    // Fast-path early-out reads. Can't hold a &mut across the
    // `_mdb_read_pg(mdb, ...)` call because it also takes the raw pointer.
    if pg != 0 && (*mdb).cur_pg as u64 == pg {
        return (*(*mdb).fmt).pg_size;
    }

    let pg_buf_ptr = (*mdb).pg_buf.as_mut_ptr() as *mut c_void;
    let len = _mdb_read_pg(mdb, pg_buf_ptr, pg);
    //fprintf(stderr, "read page %ld type %02x\n", pg, mdb->pg_buf[0]);
    let mdb: &mut MdbHandle = &mut *mdb;
    mdb.cur_pg = pg as u32;
    /* kan - reset the cur_pos on a new page read */
    mdb.cur_pos = 0; /* kan */
    len
}

/// ssize_t mdb_read_alt_pg(MdbHandle *mdb, unsigned long pg)
pub unsafe fn mdb_read_alt_pg(mdb: *mut MdbHandle, pg: u64) -> isize {
    let alt_ptr = (*mdb).alt_pg_buf.as_mut_ptr() as *mut c_void;
    _mdb_read_pg(mdb, alt_ptr, pg)
}

/// static ssize_t _mdb_read_pg(MdbHandle *mdb, void *pg_buf, unsigned long pg)
unsafe fn _mdb_read_pg(mdb: *mut MdbHandle, pg_buf: *mut c_void, pg: u64) -> isize {
    // Bind-once: turn the incoming raw pointers into references so the body
    // can use field access (`.fmt`, `.f`, `.stats`) rather than `(*(*mdb).…)`.
    let mdb: &mut MdbHandle = &mut *mdb;
    let fmt: &MdbFormatConstants = &*mdb.fmt;
    let f: &MdbFile = &*mdb.f;
    let pg_size = fmt.pg_size as u64;
    let offset: u64 = (pg as u64) * pg_size;
    let stream: &mut MdbStream = &mut *f.stream;

    let end_pos = match stream.seek(SeekFrom::End(0)) {
        Ok(p) => p,
        Err(_) => {
            eprintln!("Unable to seek to end of file");
            return 0;
        }
    };
    if end_pos < offset {
        eprintln!("offset {} is beyond EOF", offset);
        return 0;
    }
    if !mdb.stats.is_null() && (*mdb.stats).collect != 0 {
        (*mdb.stats).pg_reads += 1;
    }

    if stream.seek(SeekFrom::Start(offset)).is_err() {
        eprintln!("Unable to seek to page {}", pg);
        return 0;
    }
    let buf_slice = std::slice::from_raw_parts_mut(pg_buf as *mut u8, pg_size as usize);
    // `fread` returns the number of bytes actually read (short read at EOF is
    // NOT an error in C; same here). Loop to fill as much as possible.
    let mut total: usize = 0;
    while total < buf_slice.len() {
        match stream.read(&mut buf_slice[total..]) {
            Ok(0) => break, // EOF
            Ok(n) => total += n,
            Err(e) => {
                eprintln!("read: {}", e);
                return 0;
            }
        }
    }
    let len = total;
    // Zero-pad any tail beyond the short read, matching the C version.
    for b in &mut buf_slice[len..] {
        *b = 0;
    }
    /*
     * unencrypt the page if necessary.
     * it might make sense to cache the unencrypted data blocks?
     */
    if pg != 0 && f.db_key != 0 {
        let tmp_key_i: u32 = f.db_key ^ (pg as u32);
        let mut tmp_key: [u8; 4] = [
            (tmp_key_i & 0xFF) as u8,
            ((tmp_key_i >> 8) & 0xFF) as u8,
            ((tmp_key_i >> 16) & 0xFF) as u8,
            ((tmp_key_i >> 24) & 0xFF) as u8,
        ];
        mdbi_rc4(
            tmp_key.as_mut_ptr(),
            tmp_key.len() as u32,
            pg_buf as *mut u8,
            fmt.pg_size as u32,
        );
    }

    fmt.pg_size
}

/// void mdb_swap_pgbuf(MdbHandle *mdb)
pub unsafe fn mdb_swap_pgbuf(mdb: *mut MdbHandle) {
    // Bind-once: `mdb` becomes a safe `&mut MdbHandle`. The two pg_buf arrays
    // are `#[repr(C)]` fixed-size fields, so we can use `std::mem::swap` on
    // them directly through the reference.
    let mdb: &mut MdbHandle = &mut *mdb;
    std::mem::swap(&mut mdb.pg_buf, &mut mdb.alt_pg_buf);
}

/// unsigned char mdb_get_byte(void *buf, int offset)
pub unsafe fn mdb_get_byte(buf: *mut c_void, offset: i32) -> u8 {
    *((buf as *mut u8).offset(offset as isize))
}

/// unsigned char mdb_pg_get_byte(MdbHandle *mdb, int offset)
pub unsafe fn mdb_pg_get_byte(mdb: *mut MdbHandle, offset: i32) -> u8 {
    let mdb: &mut MdbHandle = &mut *mdb;
    if offset < 0 || (offset + 1) as isize > (*mdb.fmt).pg_size {
        return u8::MAX;
    }
    mdb.cur_pos += 1;
    mdb.pg_buf[offset as usize]
}

/// int mdb_get_int16(void *buf, int offset)
pub unsafe fn mdb_get_int16(buf: *mut c_void, offset: i32) -> i32 {
    let u8_buf = (buf as *mut u8).offset(offset as isize);
    (((*u8_buf.add(0) as u32) << 0) + ((*u8_buf.add(1) as u32) << 8)) as i32
}

/// int mdb_pg_get_int16(MdbHandle *mdb, int offset)
pub unsafe fn mdb_pg_get_int16(mdb: *mut MdbHandle, offset: i32) -> i32 {
    let mdb: &mut MdbHandle = &mut *mdb;
    if offset < 0 || (offset + 2) as isize > (*mdb.fmt).pg_size {
        return -1;
    }
    mdb.cur_pos += 2;
    mdb_get_int16(mdb.pg_buf.as_mut_ptr() as *mut c_void, offset)
}

/// long mdb_get_int32_msb(void *buf, int offset)
pub unsafe fn mdb_get_int32_msb(buf: *mut c_void, offset: i32) -> i64 {
    let u8_buf = (buf as *mut u8).offset(offset as isize);
    (((*u8_buf.add(0) as u32) << 24)
        + ((*u8_buf.add(1) as u32) << 16)
        + ((*u8_buf.add(2) as u32) << 8)
        + ((*u8_buf.add(3) as u32) << 0)) as i64
}

/// long mdb_get_int32(void *buf, int offset)
pub unsafe fn mdb_get_int32(buf: *mut c_void, offset: i32) -> i64 {
    let u8_buf = (buf as *mut u8).offset(offset as isize);
    (((*u8_buf.add(0) as u32) << 0)
        + ((*u8_buf.add(1) as u32) << 8)
        + ((*u8_buf.add(2) as u32) << 16)
        + ((*u8_buf.add(3) as u32) << 24)) as i64
}

/// long mdb_pg_get_int32(MdbHandle *mdb, int offset)
pub unsafe fn mdb_pg_get_int32(mdb: *mut MdbHandle, offset: i32) -> i64 {
    let mdb: &mut MdbHandle = &mut *mdb;
    if offset < 0 || (offset + 4) as isize > (*mdb.fmt).pg_size {
        return -1;
    }
    mdb.cur_pos += 4;
    mdb_get_int32(mdb.pg_buf.as_mut_ptr() as *mut c_void, offset)
}

/// float mdb_get_single(void *buf, int offset)
pub unsafe fn mdb_get_single(buf: *mut c_void, offset: i32) -> f32 {
    let u8_buf = (buf as *mut u8).offset(offset as isize);
    let g: u32 = ((*u8_buf.add(0) as u32) << 0)
        + ((*u8_buf.add(1) as u32) << 8)
        + ((*u8_buf.add(2) as u32) << 16)
        + ((*u8_buf.add(3) as u32) << 24);
    f32::from_bits(g)
}

/// float mdb_pg_get_single(MdbHandle *mdb, int offset)
pub unsafe fn mdb_pg_get_single(mdb: *mut MdbHandle, offset: i32) -> f32 {
    let mdb: &mut MdbHandle = &mut *mdb;
    if offset < 0 || (offset + 4) as isize > (*mdb.fmt).pg_size {
        return -1.0;
    }
    mdb.cur_pos += 4;
    mdb_get_single(mdb.pg_buf.as_mut_ptr() as *mut c_void, offset)
}

/// double mdb_get_double(void *buf, int offset)
pub unsafe fn mdb_get_double(buf: *mut c_void, offset: i32) -> f64 {
    let u8_buf = (buf as *mut u8).offset(offset as isize);
    let g: u64 = ((*u8_buf.add(0) as u64) << 0)
        + ((*u8_buf.add(1) as u64) << 8)
        + ((*u8_buf.add(2) as u64) << 16)
        + ((*u8_buf.add(3) as u64) << 24)
        + ((*u8_buf.add(4) as u64) << 32)
        + ((*u8_buf.add(5) as u64) << 40)
        + ((*u8_buf.add(6) as u64) << 48)
        + ((*u8_buf.add(7) as u64) << 56);
    f64::from_bits(g)
}

/// double mdb_pg_get_double(MdbHandle *mdb, int offset)
pub unsafe fn mdb_pg_get_double(mdb: *mut MdbHandle, offset: i32) -> f64 {
    let mdb: &mut MdbHandle = &mut *mdb;
    if offset < 0 || (offset + 8) as isize > (*mdb.fmt).pg_size {
        return -1.0;
    }
    mdb.cur_pos += 8;
    mdb_get_double(mdb.pg_buf.as_mut_ptr() as *mut c_void, offset)
}

/// int mdb_set_pos(MdbHandle *mdb, int pos)
pub unsafe fn mdb_set_pos(mdb: *mut MdbHandle, pos: i32) -> i32 {
    let mdb: &mut MdbHandle = &mut *mdb;
    if pos < 0 || pos as isize >= (*mdb.fmt).pg_size {
        return 0;
    }

    mdb.cur_pos = pos as u32;
    pos
}

/// int mdb_get_pos(MdbHandle *mdb)
pub unsafe fn mdb_get_pos(mdb: *mut MdbHandle) -> i32 {
    (&*mdb).cur_pos as i32
}
