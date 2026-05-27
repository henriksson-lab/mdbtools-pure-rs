//! Translation of `src/libmdb/file.c`

use std::os::raw::{c_char, c_int, c_void, c_ulong};
use std::ptr;
use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::backend::{mdb_set_default_backend, mdb_remove_backends};
use crate::libmdb::data::{
    mdb_set_date_fmt, mdb_set_shortdate_fmt, mdb_set_bind_size,
    mdb_set_boolean_fmt_numbers, mdb_set_repid_fmt,
};
use crate::libmdb::iconv::{mdb_iconv_init, mdb_iconv_close};
use crate::libmdb::rc4::mdbi_rc4;
use crate::libmdb::catalog::mdb_free_catalog;

/* ------------------------------------------------------------------ */
/* local glib-ish helpers not present in fakeglib                      */
/* ------------------------------------------------------------------ */
unsafe fn g_malloc0(size: usize) -> *mut c_void {
    libc::calloc(1, size)
}
unsafe fn g_free(ptr: *mut c_void) {
    libc::free(ptr)
}
unsafe fn g_memdup2(src: *const c_void, len: usize) -> *mut c_void {
    g_memdup(src, len)
}

/// MdbFormatConstants MdbJet4Constants = { ... };
pub static mut MdbJet4Constants: MdbFormatConstants = MdbFormatConstants {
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
pub static mut MdbJet3Constants: MdbFormatConstants = MdbFormatConstants {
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
    let mut status: libc::stat = std::mem::zeroed();

    /* try the provided file name first */
    if libc::stat(file_name, &mut status) == 0 {
        let result = g_strdup(file_name);
        if result.is_null() {
            libc::fprintf(stderr_file(), c"Can't alloc filename\n".as_ptr());
        }
        return result;
    }

    /* Now pull apart $MDBPATH and try those */
    let mdbpath = libc::getenv(c"MDBPATH".as_ptr());
    /* no path, can't find file */
    if mdbpath.is_null() || libc::strlen(mdbpath) == 0 {
        return ptr::null_mut();
    }

    let dir = g_strsplit(mdbpath, c":".as_ptr(), 0);
    let mut i: usize = 0;
    while !(*dir.add(i)).is_null() {
        if libc::strlen(*dir.add(i)) == 0 {
            continue;
        }
        let cur = *dir.add(i);
        i += 1;
        let tmpfname = g_strconcat(cur, &[c"/".as_ptr(), file_name as *const c_char, ptr::null()]);
        if libc::stat(tmpfname, &mut status) == 0 {
            g_strfreev(dir);
            return tmpfname;
        }
        g_free(tmpfname as *mut c_void);
    }
    g_strfreev(dir);
    ptr::null_mut()
}

/// static MdbHandle *mdb_handle_from_stream(FILE *stream, MdbFileFlags flags)
unsafe fn mdb_handle_from_stream(stream: *mut libc_FILE, flags: MdbFileFlags) -> *mut MdbHandle {
    let mdb = g_malloc0(std::mem::size_of::<MdbHandle>()) as *mut MdbHandle;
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
    (*mdb).fmt = ptr::addr_of_mut!(MdbJet3Constants);
    (*mdb).f = g_malloc0(std::mem::size_of::<MdbFile>()) as *mut MdbFile;
    (*(*mdb).f).refs = 1;
    (*(*mdb).f).stream = stream;
    if (flags as c_int) & (MdbFileFlags::MDB_WRITABLE as c_int) != 0 {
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
        mdb_get_byte((*mdb).pg_buf.as_mut_ptr() as *mut c_void, 0x14) as guint32;
    match (*(*mdb).f).jet_version as c_int {
        MDB_VER_JET3 => {
            (*mdb).fmt = ptr::addr_of_mut!(MdbJet3Constants);
        }
        MDB_VER_JET4 | MDB_VER_ACCDB_2007 | MDB_VER_ACCDB_2010 | MDB_VER_ACCDB_2013
        | MDB_VER_ACCDB_2016 | MDB_VER_ACCDB_2019 => {
            (*mdb).fmt = ptr::addr_of_mut!(MdbJet4Constants);
        }
        _ => {
            libc::fprintf(
                stderr_file(),
                c"Unknown Jet version: %x\n".as_ptr(),
                (*(*mdb).f).jet_version,
            );
            mdb_close(mdb);
            return ptr::null_mut();
        }
    }

    let mut tmp_key: [u8; 4] = [0xC7, 0xDA, 0x39, 0x6B];
    mdbi_rc4(
        tmp_key.as_mut_ptr(),
        tmp_key.len() as guint32,
        (*mdb).pg_buf.as_mut_ptr().add(0x18),
        if (*(*mdb).f).jet_version == MDB_VER_JET3 as guint32 { 126 } else { 128 },
    );

    if (*(*mdb).f).jet_version == MDB_VER_JET3 as guint32 {
        (*(*mdb).f).lang_id =
            mdb_get_int16((*mdb).pg_buf.as_mut_ptr() as *mut c_void, 0x3a) as guint16;
    } else {
        (*(*mdb).f).lang_id =
            mdb_get_int16((*mdb).pg_buf.as_mut_ptr() as *mut c_void, 0x6e) as guint16;
    }
    (*(*mdb).f).code_page =
        mdb_get_int16((*mdb).pg_buf.as_mut_ptr() as *mut c_void, 0x3c) as guint16;
    (*(*mdb).f).db_key =
        mdb_get_int32((*mdb).pg_buf.as_mut_ptr() as *mut c_void, 0x3e) as guint32;
    if (*(*mdb).f).jet_version == MDB_VER_JET3 as guint32 {
        /* JET4 needs additional masking with the DB creation date, currently unsupported */
        /* Bug - JET3 supports 20 byte passwords, this is currently just 14 bytes */
        libc::memcpy(
            (*(*mdb).f).db_passwd.as_mut_ptr() as *mut c_void,
            (*mdb).pg_buf.as_ptr().add(0x42) as *const c_void,
            std::mem::size_of_val(&(*(*mdb).f).db_passwd),
        );
    }

    mdb_iconv_init(mdb);

    mdb
}

/// MdbHandle *mdb_open_buffer(void *buffer, size_t len, MdbFileFlags flags)
pub unsafe fn mdb_open_buffer(buffer: *mut c_void, len: usize, flags: MdbFileFlags) -> *mut MdbHandle {
    /* HAVE_FMEMOPEN */
    let mode = if (flags as c_int) & (MdbFileFlags::MDB_WRITABLE as c_int) != 0 {
        c"r+".as_ptr()
    } else {
        c"r".as_ptr()
    };
    let file = libc::fmemopen(buffer, len, mode);
    if file.is_null() {
        libc::fprintf(stderr_file(), c"Couldn't open memory buffer\n".as_ptr());
        return ptr::null_mut();
    }
    mdb_handle_from_stream(file, flags)
}

/// MdbHandle *mdb_open(const char *filename, MdbFileFlags flags)
pub unsafe fn mdb_open(filename: *const c_char, flags: MdbFileFlags) -> *mut MdbHandle {
    let filepath = mdb_find_file(filename);
    if filepath.is_null() {
        libc::fprintf(stderr_file(), c"File not found\n".as_ptr());
        return ptr::null_mut();
    }
    let mode = if (flags as c_int) & (MdbFileFlags::MDB_WRITABLE as c_int) != 0 {
        c"r+".as_ptr()
    } else {
        c"r".as_ptr()
    };

    let file = libc::fopen(filepath, mode);
    if file.is_null() {
        libc::fprintf(stderr_file(), c"Couldn't open file %s\n".as_ptr(), filepath);
        g_free(filepath as *mut c_void);
        return ptr::null_mut();
    }

    g_free(filepath as *mut c_void);

    mdb_handle_from_stream(file, flags)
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
                libc::fclose((*(*mdb).f).stream);
            }
            g_free((*mdb).f as *mut c_void);
        }
    }

    mdb_iconv_close(mdb);
    mdb_remove_backends(mdb);

    g_free(mdb as *mut c_void);
}

/// MdbHandle *mdb_clone_handle(MdbHandle *mdb)
pub unsafe fn mdb_clone_handle(mdb: *mut MdbHandle) -> *mut MdbHandle {
    let newmdb = g_memdup2(mdb as *const c_void, std::mem::size_of::<MdbHandle>()) as *mut MdbHandle;

    /* zero out everything from `catalog` onward (non-cloneable fields) */
    let catalog_off = std::mem::offset_of!(MdbHandle, catalog);
    libc::memset(
        ptr::addr_of_mut!((*newmdb).catalog) as *mut c_void,
        0,
        std::mem::size_of::<MdbHandle>() - catalog_off,
    );

    (*newmdb).catalog = g_ptr_array_new();
    for i in 0..(*mdb).num_catalog {
        let entry = g_ptr_array_index((*mdb).catalog, i as usize) as *mut MdbCatalogEntry;
        let data = g_memdup2(entry as *const c_void, std::mem::size_of::<MdbCatalogEntry>())
            as *mut MdbCatalogEntry;
        (*data).mdb = newmdb;
        (*data).props = ptr::null_mut();
        g_ptr_array_add((*newmdb).catalog, data as *mut c_void);
    }

    mdb_iconv_init(newmdb);
    mdb_set_default_backend(newmdb, (*mdb).backend_name);

    // formats for the source handle may have been changed from
    // the backend's default formats, so we need to explicitly copy them here
    mdb_set_date_fmt(newmdb, (*mdb).date_fmt.as_ptr());
    mdb_set_shortdate_fmt(newmdb, (*mdb).shortdate_fmt.as_ptr());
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
pub unsafe fn mdb_read_pg(mdb: *mut MdbHandle, pg: c_ulong) -> isize {
    if pg != 0 && (*mdb).cur_pg as c_ulong == pg {
        return (*(*mdb).fmt).pg_size;
    }

    let len = _mdb_read_pg(mdb, (*mdb).pg_buf.as_mut_ptr() as *mut c_void, pg);
    //fprintf(stderr, "read page %ld type %02x\n", pg, mdb->pg_buf[0]);
    (*mdb).cur_pg = pg as guint32;
    /* kan - reset the cur_pos on a new page read */
    (*mdb).cur_pos = 0; /* kan */
    len
}

/// ssize_t mdb_read_alt_pg(MdbHandle *mdb, unsigned long pg)
pub unsafe fn mdb_read_alt_pg(mdb: *mut MdbHandle, pg: c_ulong) -> isize {
    _mdb_read_pg(mdb, (*mdb).alt_pg_buf.as_mut_ptr() as *mut c_void, pg)
}

/// static ssize_t _mdb_read_pg(MdbHandle *mdb, void *pg_buf, unsigned long pg)
unsafe fn _mdb_read_pg(mdb: *mut MdbHandle, pg_buf: *mut c_void, pg: c_ulong) -> isize {
    let offset: libc::off_t = (pg as libc::off_t) * ((*(*mdb).fmt).pg_size as libc::off_t);

    if libc::fseeko((*(*mdb).f).stream, 0, libc::SEEK_END) == -1 {
        libc::fprintf(stderr_file(), c"Unable to seek to end of file\n".as_ptr());
        return 0;
    }
    if libc::ftello((*(*mdb).f).stream) < offset {
        libc::fprintf(
            stderr_file(),
            c"offset %lu is beyond EOF\n".as_ptr(),
            offset as u64,
        );
        return 0;
    }
    if !(*mdb).stats.is_null() && (*(*mdb).stats).collect != 0 {
        (*(*mdb).stats).pg_reads += 1;
    }

    if libc::fseeko((*(*mdb).f).stream, offset, libc::SEEK_SET) == -1 {
        libc::fprintf(stderr_file(), c"Unable to seek to page %lu\n".as_ptr(), pg);
        return 0;
    }
    let len = libc::fread(
        pg_buf,
        1,
        (*(*mdb).fmt).pg_size as usize,
        (*(*mdb).f).stream,
    );
    if libc::ferror((*(*mdb).f).stream) != 0 {
        libc::perror(c"read".as_ptr());
        return 0;
    }
    libc::memset(
        (pg_buf as *mut u8).add(len) as *mut c_void,
        0,
        (*(*mdb).fmt).pg_size as usize - len,
    );
    /*
     * unencrypt the page if necessary.
     * it might make sense to cache the unencrypted data blocks?
     */
    if pg != 0 && (*(*mdb).f).db_key != 0 {
        let tmp_key_i: u32 = (*(*mdb).f).db_key ^ (pg as u32);
        let mut tmp_key: [u8; 4] = [
            (tmp_key_i & 0xFF) as u8,
            ((tmp_key_i >> 8) & 0xFF) as u8,
            ((tmp_key_i >> 16) & 0xFF) as u8,
            ((tmp_key_i >> 24) & 0xFF) as u8,
        ];
        mdbi_rc4(
            tmp_key.as_mut_ptr(),
            tmp_key.len() as guint32,
            pg_buf as *mut u8,
            (*(*mdb).fmt).pg_size as guint32,
        );
    }

    (*(*mdb).fmt).pg_size
}

/// void mdb_swap_pgbuf(MdbHandle *mdb)
pub unsafe fn mdb_swap_pgbuf(mdb: *mut MdbHandle) {
    let mut tmpbuf: [u8; MDB_PGSIZE] = [0; MDB_PGSIZE];

    libc::memcpy(
        tmpbuf.as_mut_ptr() as *mut c_void,
        (*mdb).pg_buf.as_ptr() as *const c_void,
        MDB_PGSIZE,
    );
    libc::memcpy(
        (*mdb).pg_buf.as_mut_ptr() as *mut c_void,
        (*mdb).alt_pg_buf.as_ptr() as *const c_void,
        MDB_PGSIZE,
    );
    libc::memcpy(
        (*mdb).alt_pg_buf.as_mut_ptr() as *mut c_void,
        tmpbuf.as_ptr() as *const c_void,
        MDB_PGSIZE,
    );
}

/// unsigned char mdb_get_byte(void *buf, int offset)
pub unsafe fn mdb_get_byte(buf: *mut c_void, offset: c_int) -> std::os::raw::c_uchar {
    *((buf as *mut std::os::raw::c_uchar).offset(offset as isize))
}

/// unsigned char mdb_pg_get_byte(MdbHandle *mdb, int offset)
pub unsafe fn mdb_pg_get_byte(mdb: *mut MdbHandle, offset: c_int) -> std::os::raw::c_uchar {
    if offset < 0 || (offset + 1) as isize > (*(*mdb).fmt).pg_size {
        return -1i32 as std::os::raw::c_uchar;
    }
    (*mdb).cur_pos += 1;
    (*mdb).pg_buf[offset as usize]
}

/// int mdb_get_int16(void *buf, int offset)
pub unsafe fn mdb_get_int16(buf: *mut c_void, offset: c_int) -> c_int {
    let u8_buf = (buf as *mut std::os::raw::c_uchar).offset(offset as isize);
    (((*u8_buf.add(0) as u32) << 0) + ((*u8_buf.add(1) as u32) << 8)) as c_int
}

/// int mdb_pg_get_int16(MdbHandle *mdb, int offset)
pub unsafe fn mdb_pg_get_int16(mdb: *mut MdbHandle, offset: c_int) -> c_int {
    if offset < 0 || (offset + 2) as isize > (*(*mdb).fmt).pg_size {
        return -1;
    }
    (*mdb).cur_pos += 2;
    mdb_get_int16((*mdb).pg_buf.as_mut_ptr() as *mut c_void, offset)
}

/// long mdb_get_int32_msb(void *buf, int offset)
pub unsafe fn mdb_get_int32_msb(buf: *mut c_void, offset: c_int) -> std::os::raw::c_long {
    let u8_buf = (buf as *mut std::os::raw::c_uchar).offset(offset as isize);
    (((*u8_buf.add(0) as u32) << 24)
        + ((*u8_buf.add(1) as u32) << 16)
        + ((*u8_buf.add(2) as u32) << 8)
        + ((*u8_buf.add(3) as u32) << 0)) as std::os::raw::c_long
}

/// long mdb_get_int32(void *buf, int offset)
pub unsafe fn mdb_get_int32(buf: *mut c_void, offset: c_int) -> std::os::raw::c_long {
    let u8_buf = (buf as *mut std::os::raw::c_uchar).offset(offset as isize);
    (((*u8_buf.add(0) as u32) << 0)
        + ((*u8_buf.add(1) as u32) << 8)
        + ((*u8_buf.add(2) as u32) << 16)
        + ((*u8_buf.add(3) as u32) << 24)) as std::os::raw::c_long
}

/// long mdb_pg_get_int32(MdbHandle *mdb, int offset)
pub unsafe fn mdb_pg_get_int32(mdb: *mut MdbHandle, offset: c_int) -> std::os::raw::c_long {
    if offset < 0 || (offset + 4) as isize > (*(*mdb).fmt).pg_size {
        return -1;
    }
    (*mdb).cur_pos += 4;
    mdb_get_int32((*mdb).pg_buf.as_mut_ptr() as *mut c_void, offset)
}

/// float mdb_get_single(void *buf, int offset)
pub unsafe fn mdb_get_single(buf: *mut c_void, offset: c_int) -> f32 {
    let u8_buf = (buf as *mut std::os::raw::c_uchar).offset(offset as isize);
    let g: u32 = ((*u8_buf.add(0) as u32) << 0)
        + ((*u8_buf.add(1) as u32) << 8)
        + ((*u8_buf.add(2) as u32) << 16)
        + ((*u8_buf.add(3) as u32) << 24);
    f32::from_bits(g)
}

/// float mdb_pg_get_single(MdbHandle *mdb, int offset)
pub unsafe fn mdb_pg_get_single(mdb: *mut MdbHandle, offset: c_int) -> f32 {
    if offset < 0 || (offset + 4) as isize > (*(*mdb).fmt).pg_size {
        return -1.0;
    }
    (*mdb).cur_pos += 4;
    mdb_get_single((*mdb).pg_buf.as_mut_ptr() as *mut c_void, offset)
}

/// double mdb_get_double(void *buf, int offset)
pub unsafe fn mdb_get_double(buf: *mut c_void, offset: c_int) -> f64 {
    let u8_buf = (buf as *mut std::os::raw::c_uchar).offset(offset as isize);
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
pub unsafe fn mdb_pg_get_double(mdb: *mut MdbHandle, offset: c_int) -> f64 {
    if offset < 0 || (offset + 8) as isize > (*(*mdb).fmt).pg_size {
        return -1.0;
    }
    (*mdb).cur_pos += 8;
    mdb_get_double((*mdb).pg_buf.as_mut_ptr() as *mut c_void, offset)
}

/// int mdb_set_pos(MdbHandle *mdb, int pos)
pub unsafe fn mdb_set_pos(mdb: *mut MdbHandle, pos: c_int) -> c_int {
    if pos < 0 || pos as isize >= (*(*mdb).fmt).pg_size {
        return 0;
    }

    (*mdb).cur_pos = pos as std::os::raw::c_uint;
    pos
}

/// int mdb_get_pos(MdbHandle *mdb)
pub unsafe fn mdb_get_pos(mdb: *mut MdbHandle) -> c_int {
    (*mdb).cur_pos as c_int
}

/* ------------------------------------------------------------------ */
/* small libc helpers                                                  */
/* ------------------------------------------------------------------ */

#[inline]
unsafe fn stderr_file() -> *mut libc_FILE {
    extern "C" {
        static mut stderr: *mut libc_FILE;
    }
    stderr
}
