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
use std::cell::RefCell;
use std::io::{Read, Seek, SeekFrom, Write};
use std::ptr::NonNull;
use std::rc::Rc;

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

/// Convert path bytes to a `PathBuf`. On unix paths can be arbitrary bytes
/// (not necessarily UTF-8), so route through `OsStr`; on non-unix we accept
/// whatever the lossy conversion gives.
fn bytes_to_pathbuf(bytes: &[u8]) -> std::path::PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        std::path::PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
    }
    #[cfg(not(unix))]
    {
        std::path::PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
    }
}

/// Find a database file and return its path as owned bytes.
pub(crate) fn mdb_find_file(file_name: &[u8]) -> Option<Vec<u8>> {
    if file_name.is_empty() {
        return None;
    }

    /* try the provided file name first */
    if std::fs::metadata(bytes_to_pathbuf(file_name)).is_ok() {
        return Some(file_name.to_vec());
    }

    /* Now pull apart $MDBPATH and try those */
    let mdbpath = match std::env::var("MDBPATH") {
        Ok(s) if !s.is_empty() => s,
        _ => return None,
    };

    for dir in mdbpath.split(':') {
        if dir.is_empty() {
            continue;
        }
        // Build dir + "/" + file_name (bytewise so non-UTF-8 file names
        // survive intact on unix).
        let mut combined: Vec<u8> = Vec::with_capacity(dir.len() + 1 + file_name.len());
        combined.extend_from_slice(dir.as_bytes());
        combined.push(b'/');
        combined.extend_from_slice(file_name);

        if std::fs::metadata(bytes_to_pathbuf(&combined)).is_ok() {
            return Some(combined);
        }
    }
    None
}

/// Build an MDB handle from an already-open stream.
fn mdb_handle_from_stream(
    stream: MdbStream,
    flags: MdbFileFlags,
) -> std::io::Result<Box<MdbHandle>> {
    // The handle is owned as a `Box` end-to-end: the body uses safe references,
    // the error paths hand it to `mdb_close` (which now consumes the `Box`), and
    // success returns it directly.
    let mut mdb = Box::new(MdbHandle::default());
    mdb_set_default_backend(&mut mdb, b"access");
    mdb_set_date_fmt(&mut mdb, b"%x %X");
    mdb_set_shortdate_fmt(&mut mdb, b"%x");
    mdb_set_bind_size(&mut mdb, MDB_BIND_SIZE);
    mdb_set_boolean_fmt_numbers(&mut mdb);
    mdb_set_repid_fmt(&mut mdb, MdbUuidFormat::MDB_BRACES_4_2_2_8);

    /* HAVE_ICONV */
    mdb.iconv_in = None;
    mdb.iconv_out = None;

    /* need something to bootstrap with, reassign after page 0 is read */
    mdb.fmt = &MdbJet3Constants;
    mdb.f = Some(Rc::new(RefCell::new(MdbFile {
        stream,
        writable: if (flags as i32) & (MdbFileFlags::MDB_WRITABLE as i32) != 0 {
            1
        } else {
            0
        },
        jet_version: 0,
        db_key: 0,
        db_passwd: [0; 14],
        code_page: 0,
        lang_id: 0,
    })));

    use std::io::{Error, ErrorKind};
    if mdb_read_pg(&mut mdb, 0) == 0 {
        return Err(Error::new(
            ErrorKind::UnexpectedEof,
            "incomplete database header",
        ));
    }
    if mdb.pg_buf[..4] == [1, 0, 0, 0] {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "Access 1.x/2.0 databases are unsupported. Convert with Access 97 or later.",
        ));
    }
    if mdb.pg_buf[0] != 0 {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "invalid database header",
        ));
    }
    let jet_version = mdb_get_byte(&mdb.pg_buf, 0x14) as u32;
    match jet_version as i32 {
        MDB_VER_JET3 => {
            mdb.fmt = &MdbJet3Constants;
        }
        MDB_VER_JET4 | MDB_VER_ACCDB_2007 | MDB_VER_ACCDB_2010 | MDB_VER_ACCDB_2013
        | MDB_VER_ACCDB_2016 | MDB_VER_ACCDB_2019 => {
            mdb.fmt = &MdbJet4Constants;
        }
        _ => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                format!("Unknown Jet version: {jet_version:x}"),
            ));
        }
    }
    if mdb.fmt.pg_size > 2048 && mdb_read_pg(&mut mdb, 0) == 0 {
        return Err(Error::new(
            ErrorKind::UnexpectedEof,
            "incomplete database header",
        ));
    }
    let tmp_key: [u8; 4] = [0xC7, 0xDA, 0x39, 0x6B];
    let n = if jet_version == MDB_VER_JET3 as u32 {
        126
    } else {
        128
    };
    let pg_buf = &mut mdb.pg_buf;
    mdbi_rc4(&tmp_key, &mut pg_buf[0x18..0x18 + n]);

    let lang_id = if jet_version == MDB_VER_JET3 as u32 {
        mdb_get_int16(&mdb.pg_buf, 0x3a) as u16
    } else {
        mdb_get_int16(&mdb.pg_buf, 0x6e) as u16
    };
    let code_page = mdb_get_int16(&mdb.pg_buf, 0x3c) as u16;
    let db_key = mdb_get_int32(&mdb.pg_buf, 0x3e) as u32;
    if db_key != 0 && !matches!(jet_version as i32, MDB_VER_JET3 | MDB_VER_JET4) {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "Encrypted Access 2007 and later databases are unsupported.",
        ));
    }
    let mut db_passwd = [0u8; 14];
    if jet_version == MDB_VER_JET3 as u32 {
        /* JET4 needs additional masking with the DB creation date, currently unsupported */
        /* Bug - JET3 supports 20 byte passwords, this is currently just 14 bytes */
        let pg = &mdb.pg_buf;
        db_passwd.copy_from_slice(&pg[0x42..0x42 + 14]);
    }
    {
        let mut fb = mdb.f.as_ref().unwrap().borrow_mut();
        fb.jet_version = jet_version;
        fb.lang_id = lang_id;
        fb.code_page = code_page;
        fb.db_key = db_key;
        fb.db_passwd = db_passwd;
    }

    mdb_iconv_init(&mut mdb);

    Ok(mdb)
}

/// MdbHandle *mdb_open_buffer(void *buffer, size_t len, MdbFileFlags flags)
///
/// In C, this used `fmemopen` to alias the caller's buffer. In the Rust port
/// we copy `buffer` into a `Box<[u8]>` and wrap it in a `Cursor`. Callers are
/// expected to treat the buffer as read-only after this call (matches the
/// existing `mdb_open_buffer` test usage).
pub fn mdb_open_buffer(buffer: &[u8], flags: MdbFileFlags) -> Option<Box<MdbHandle>> {
    let owned: Box<[u8]> = buffer.to_vec().into_boxed_slice();
    mdb_handle_from_stream(MdbStream::Mem(std::io::Cursor::new(owned)), flags).ok()
}

/// Open an MDB file from disk.
pub fn mdb_open(filename: &[u8], flags: MdbFileFlags) -> Option<Box<MdbHandle>> {
    try_open(filename, flags)
        .inspect_err(|error| eprintln!("{error}"))
        .ok()
}

/// Open a database while preserving the operating system or format error.
pub fn try_open(filename: &[u8], flags: MdbFileFlags) -> std::io::Result<Box<MdbHandle>> {
    let filepath = mdb_find_file(filename).unwrap_or_else(|| filename.to_vec());
    // Open via `OsStr` so non-UTF-8 paths work on unix.
    let path = bytes_to_pathbuf(&filepath);

    let writable = (flags as i32) & (MdbFileFlags::MDB_WRITABLE as i32) != 0;
    let open_res = if writable {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
    } else {
        std::fs::File::open(&path)
    };

    let file = open_res?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "expected a database file",
        ));
    }
    mdb_handle_from_stream(MdbStream::File(file), flags)
}

/// void mdb_close(MdbHandle *mdb)
///
/// Explicit-close entry point mirroring the C API. `MdbHandle` owns all its
/// state in self-freeing Rust containers (`catalog: Vec`, `backends: HashMap`,
/// `iconv_in/out: Option<IconvDesc>` — pure data, no OS handle, `f: Option<Rc<…>>`),
/// so dropping the `Box` frees everything. The old manual teardown
/// (`mdb_free_catalog`/`mdb_iconv_close`/`mdb_remove_backends`) only cleared
/// collections the `Box` drop already clears — kept here as an explicit `drop`
/// for API familiarity.
pub fn mdb_close(mdb: Box<MdbHandle>) {
    drop(mdb);
}

/// MdbHandle *mdb_clone_handle(MdbHandle *mdb)
pub fn mdb_clone_handle(mdb: &MdbHandle) -> Box<MdbHandle> {
    // Box-allocate a fresh handle and copy only the "cloneable" prefix fields
    // (everything before `catalog`); the rest start at their `Default` and are
    // re-initialised below. (Replaces the old whole-struct `g_memdup2` +
    // `write_bytes`, which is UB now that `catalog` owns a `Vec`.)
    let mut newmdb = Box::new(MdbHandle::default());
    newmdb.f = mdb.f.clone(); // share the same MdbFile (Rc refcount++)
    newmdb.cur_pg = mdb.cur_pg;
    newmdb.row_num = mdb.row_num;
    newmdb.cur_pos = mdb.cur_pos;
    newmdb.pg_buf = mdb.pg_buf;
    newmdb.alt_pg_buf = mdb.alt_pg_buf;
    newmdb.fmt = mdb.fmt;
    newmdb.bind_size = mdb.bind_size;
    newmdb.repid_fmt = mdb.repid_fmt;
    newmdb.boolean_false_value = mdb.boolean_false_value;
    newmdb.boolean_true_value = mdb.boolean_true_value;
    newmdb.num_catalog = mdb.num_catalog;

    for entry in &mdb.catalog {
        // `MdbCatalogEntry`'s `Clone` resets `props` to an empty `Vec` (the C
        // code memdup'd then nulled `props`).
        let data = entry.clone();
        newmdb.catalog.push(data);
    }

    mdb_iconv_init(&mut newmdb);
    mdb_set_default_backend(&mut newmdb, &mdb.backend_name);

    // formats for the source handle may have been changed from
    // the backend's default formats, so we need to explicitly copy them here
    mdb_set_date_fmt(&mut newmdb, mdb.date_fmt().to_bytes());
    mdb_set_shortdate_fmt(&mut newmdb, mdb.shortdate_fmt().to_bytes());
    mdb_set_repid_fmt(&mut newmdb, mdb.repid_fmt);

    // (The shared `MdbFile` refcount was already bumped by the `Rc::clone`
    // of `(*mdb).f` above.)

    newmdb
}

/*
** mdb_read a wrapper for read that bails if anything is wrong
*/
/// ssize_t mdb_read_pg(MdbHandle *mdb, unsigned long pg)
pub fn mdb_read_pg(mdb: &mut MdbHandle, pg: u64) -> isize {
    // Fast-path early-out reads. Can't hold a &mut across the
    // `_mdb_read_pg(mdb, ...)` call because it also takes the raw pointer.
    if pg != 0 && mdb.cur_pg as u64 == pg {
        return mdb.fmt.pg_size;
    }

    let len = _mdb_read_pg(mdb, false, pg);
    //fprintf(stderr, "read page %ld type %02x\n", pg, mdb->pg_buf[0]);
    let mdb: &mut MdbHandle = &mut *mdb;
    mdb.cur_pg = if len > 0 { pg as u32 } else { 0 };
    /* kan - reset the cur_pos on a new page read */
    mdb.cur_pos = 0; /* kan */
    len
}

/// ssize_t mdb_read_alt_pg(MdbHandle *mdb, unsigned long pg)
pub fn mdb_read_alt_pg(mdb: &mut MdbHandle, pg: u64) -> isize {
    _mdb_read_pg(mdb, true, pg)
}

/// static ssize_t _mdb_read_pg(MdbHandle *mdb, void *pg_buf, unsigned long pg)
fn _mdb_read_pg(mdb: &mut MdbHandle, alt: bool, pg: u64) -> isize {
    // `fmt` is a `&'static` (copied out) and `fb` borrows a *cloned* `Rc` (not
    // `mdb`), so the stream borrow is independent of `mdb`'s field borrows —
    // leaving us free to take a `&mut` to the destination page buffer below.
    let len = read_page_bytes(mdb, alt, pg);
    if len == 0 {
        mdb.read_error = Some(format!("failed to read page {pg}"));
    }
    len
}

fn read_page_bytes(mdb: &mut MdbHandle, alt: bool, pg: u64) -> isize {
    let pg_size_isize = mdb.fmt.pg_size;
    let pg_size = pg_size_isize as u64;
    if pg_size == 0 || pg_size > MDB_PGSIZE as u64 || pg > u32::MAX as u64 {
        return 0;
    }
    let offset = pg * pg_size;
    let Some(f_rc) = mdb.f.clone() else {
        return 0;
    };
    let Ok(mut fb) = f_rc.try_borrow_mut() else {
        return 0;
    };
    let db_key = fb.db_key;
    let stream: &mut MdbStream = &mut fb.stream;

    let end_pos = match stream.seek(SeekFrom::End(0)) {
        Ok(p) => p,
        Err(_) => {
            eprintln!("Unable to seek to end of file");
            return 0;
        }
    };
    if end_pos < offset + pg_size {
        eprintln!("offset {} is beyond EOF", offset);
        return 0;
    }
    if let Some(s) = &mut mdb.stats {
        if s.collect != 0 {
            s.pg_reads = s.pg_reads.saturating_add(1);
        }
    }

    if stream.seek(SeekFrom::Start(offset)).is_err() {
        eprintln!("Unable to seek to page {}", pg);
        return 0;
    }
    // Pick the destination buffer by field (no aliased raw pointer needed).
    let buf_slice: &mut [u8] = if alt {
        &mut mdb.alt_pg_buf[..]
    } else {
        &mut mdb.pg_buf[..]
    };
    if stream
        .read_exact(&mut buf_slice[..pg_size as usize])
        .is_err()
    {
        return 0;
    }
    buf_slice[pg_size as usize..].fill(0);
    if pg != 0 && db_key != 0 {
        let tmp_key_i: u32 = db_key ^ (pg as u32);
        let tmp_key: [u8; 4] = [
            (tmp_key_i & 0xFF) as u8,
            ((tmp_key_i >> 8) & 0xFF) as u8,
            ((tmp_key_i >> 16) & 0xFF) as u8,
            ((tmp_key_i >> 24) & 0xFF) as u8,
        ];
        mdbi_rc4(&tmp_key, &mut buf_slice[..pg_size as usize]);
    }

    pg_size_isize
}

/// void mdb_swap_pgbuf(MdbHandle *mdb)
pub fn mdb_swap_pgbuf(mdb: &mut MdbHandle) {
    std::mem::swap(&mut mdb.pg_buf, &mut mdb.alt_pg_buf);
    mdb.cur_pg = 0;
}

/// unsigned char mdb_get_byte(void *buf, int offset)
pub fn mdb_get_byte(buf: &[u8], offset: i32) -> u8 {
    buf.get(offset as usize).copied().unwrap_or_default()
}

/// unsigned char mdb_pg_get_byte(MdbHandle *mdb, int offset)
pub fn mdb_pg_get_byte(mdb: &mut MdbHandle, offset: i32) -> u8 {
    if offset < 0 || offset as isize > mdb.fmt.pg_size - 1 {
        return u8::MAX;
    }
    mdb.cur_pos = mdb.cur_pos.saturating_add(1);
    mdb.pg_buf[offset as usize]
}

/// int mdb_get_int16(void *buf, int offset)
pub fn mdb_get_int16(buf: &[u8], offset: i32) -> i32 {
    buf.get(offset as usize..)
        .and_then(|b| b.first_chunk())
        .map(|b| i32::from(u16::from_le_bytes(*b)))
        .unwrap_or_default()
}

/// int mdb_pg_get_int16(MdbHandle *mdb, int offset)
pub fn mdb_pg_get_int16(mdb: &mut MdbHandle, offset: i32) -> i32 {
    if offset < 0 || offset as isize > mdb.fmt.pg_size - 2 {
        return -1;
    }
    mdb.cur_pos = mdb.cur_pos.saturating_add(2);
    mdb_get_int16(&mdb.pg_buf, offset)
}

/// long mdb_get_int32_msb(void *buf, int offset)
pub fn mdb_get_int32_msb(buf: &[u8], offset: i32) -> i64 {
    buf.get(offset as usize..)
        .and_then(|b| b.first_chunk())
        .map(|b| i64::from(u32::from_be_bytes(*b)))
        .unwrap_or_default()
}

/// long mdb_get_int32(void *buf, int offset)
pub fn mdb_get_int32(buf: &[u8], offset: i32) -> i64 {
    buf.get(offset as usize..)
        .and_then(|b| b.first_chunk())
        .map(|b| i64::from(u32::from_le_bytes(*b)))
        .unwrap_or_default()
}

/// long mdb_pg_get_int32(MdbHandle *mdb, int offset)
pub fn mdb_pg_get_int32(mdb: &mut MdbHandle, offset: i32) -> i64 {
    if offset < 0 || offset as isize > mdb.fmt.pg_size - 4 {
        return -1;
    }
    mdb.cur_pos = mdb.cur_pos.saturating_add(4);
    mdb_get_int32(&mdb.pg_buf, offset)
}

/// float mdb_get_single(void *buf, int offset)
pub fn mdb_get_single(buf: &[u8], offset: i32) -> f32 {
    buf.get(offset as usize..)
        .and_then(|b| b.first_chunk())
        .map(|b| f32::from_le_bytes(*b))
        .unwrap_or_default()
}

/// float mdb_pg_get_single(MdbHandle *mdb, int offset)
pub fn mdb_pg_get_single(mdb: &mut MdbHandle, offset: i32) -> f32 {
    if offset < 0 || offset as isize > mdb.fmt.pg_size - 4 {
        return -1.0;
    }
    mdb.cur_pos = mdb.cur_pos.saturating_add(4);
    mdb_get_single(&mdb.pg_buf, offset)
}

/// double mdb_get_double(void *buf, int offset)
pub fn mdb_get_double(buf: &[u8], offset: i32) -> f64 {
    buf.get(offset as usize..)
        .and_then(|b| b.first_chunk())
        .map(|b| f64::from_le_bytes(*b))
        .unwrap_or_default()
}

/// double mdb_pg_get_double(MdbHandle *mdb, int offset)
pub fn mdb_pg_get_double(mdb: &mut MdbHandle, offset: i32) -> f64 {
    if offset < 0 || offset as isize > mdb.fmt.pg_size - 8 {
        return -1.0;
    }
    mdb.cur_pos = mdb.cur_pos.saturating_add(8);
    mdb_get_double(&mdb.pg_buf, offset)
}

/// int mdb_set_pos(MdbHandle *mdb, int pos)
pub fn mdb_set_pos(mdb: &mut MdbHandle, pos: i32) -> i32 {
    if pos < 0 || pos as isize >= mdb.fmt.pg_size {
        return 0;
    }

    mdb.cur_pos = pos as u32;
    pos
}

/// int mdb_get_pos(MdbHandle *mdb)
pub fn mdb_get_pos(mdb: &MdbHandle) -> i32 {
    mdb.cur_pos as i32
}

pub(crate) fn page_exists(mdb: &MdbHandle, page: u32) -> std::io::Result<bool> {
    let file = mdb
        .f
        .as_ref()
        .ok_or_else(|| std::io::Error::other("no open database"))?;
    let mut f = file
        .try_borrow_mut()
        .map_err(|_| std::io::Error::other("database is busy"))?;
    let end = f.stream.seek(SeekFrom::End(0))?;
    // A partial final page must reach the normal short-read error path.
    Ok(u64::from(page) * (mdb.fmt.pg_size as u64) < end)
}
