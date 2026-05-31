//! Translation of `src/odbc/odbc.c` - the ANSI ODBC entry points.

use crate::libmdb::catalog::*;
use crate::libmdb::data::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
use crate::libmdb::iconv::*;
use crate::libmdb::money::*;
use crate::libmdb::table::*;
use crate::libmdb::worktable::*;
use crate::libmdb::write::*;
use crate::mdbtools::*;
use crate::odbc::connectparams::*;
use crate::odbc::mdbodbc::*;
use crate::sql::mdbsql::*;
use std::ffi::CStr;
use std::os::raw::{c_char, c_void};
use std::ptr::NonNull;

pub const NUM_TYPE_INFO_COLS: usize = 19;
pub const MAX_TYPE_INFO: usize = 11;

// ---------------------------------------------------------------------------
// local helpers — small inline replacements for the libc calls the C code
// originally used.
// ---------------------------------------------------------------------------

/// strcpy semantics over a `&mut [u8]` destination, copying the NUL terminator
/// too. `src` is the NUL-included source bytes. The destination is the raw
/// struct buffer (e.g. `_hstmt::sqlState`).
fn r_strcpy_bytes(dst: &mut [u8], src: &[u8]) {
    let n = src.len().min(dst.len());
    if n > 0 {
        dst[..n].copy_from_slice(&src[..n]);
    }
}

unsafe fn sql_mdb_ptr(sql: *mut MdbSQL) -> Option<*mut MdbHandle> {
    (*sql).mdb.map(NonNull::as_ptr)
}

unsafe fn sql_cur_table_ptr(sql: *mut MdbSQL) -> Option<*mut MdbTableDef> {
    (*sql).cur_table.map(NonNull::as_ptr)
}

/// FFI-boundary shim: invoke `r_strcpy_bytes` with raw pointers, treating the
/// destination as an unbounded buffer (matches strcpy's contract; the caller
/// guarantees there's room for `strlen(src) + 1` bytes). Used at the many
/// callsites that write small fixed strings into struct buffers.
#[inline]
unsafe fn r_strcpy(dst: *mut c_char, src: *const c_char) {
    let src_bytes = c_str_bytes_with_nul(src);
    // Unbounded copy — safe core is r_strcpy_bytes but the destination here
    // is a raw pointer with no length, so we copy the full nul-terminated
    // source. Caller responsibility, identical to libc strcpy.
    let dst_slice = std::slice::from_raw_parts_mut(dst as *mut u8, src_bytes.len());
    r_strcpy_bytes(dst_slice, src_bytes);
}

#[inline]
unsafe fn cstr_len(p: *const c_char) -> usize {
    c_str_bytes(p).len()
}

/// snprintf for the trivial `"%s"` case — copy `src` into `dst` truncating to
/// `dst.len() - 1` bytes, NUL-terminating. Returns the would-be full length
/// per libc snprintf semantics.
fn r_snprintf_s_bytes(dst: &mut [u8], src: &[u8]) -> i32 {
    let src_bytes = src;
    let total = src_bytes.len();
    if !dst.is_empty() {
        let copy = total.min(dst.len() - 1);
        if copy > 0 {
            dst[..copy].copy_from_slice(&src_bytes[..copy]);
        }
        dst[copy] = 0;
    }
    total as i32
}

fn r_snprintf_raw_bytes(dst: *mut c_char, size: usize, src: &[u8]) -> i32 {
    if dst.is_null() || size == 0 {
        return src.len() as i32;
    }
    unsafe {
        let dst = std::slice::from_raw_parts_mut(dst.cast::<u8>(), size);
        let copy = src.len().min(size - 1);
        if copy > 0 {
            dst[..copy].copy_from_slice(&src[..copy]);
        }
        dst[copy] = 0;
    }
    src.len() as i32
}

unsafe fn bytes_eq_cstr_ignore_ascii_case(bytes: &[u8], cstr: *const c_char) -> bool {
    bytes.eq_ignore_ascii_case(c_str_bytes(cstr))
}

/// FFI-boundary shim: invoke `r_snprintf_s_bytes` with a raw `(dst, size, src)`
/// triple. Existing callsites pass an `SQLCHAR*` buffer plus an externally-
/// supplied capacity, so the slice has to be built at the boundary.
#[inline]
unsafe fn r_snprintf_s(dst: *mut c_char, size: usize, src: *const c_char) -> i32 {
    let src_bytes = c_str_bytes(src);
    if dst.is_null() || size == 0 {
        return src_bytes.len() as i32;
    }
    let dst_slice = std::slice::from_raw_parts_mut(dst as *mut u8, size);
    r_snprintf_s_bytes(dst_slice, src_bytes)
}

/// snprintf for the `"%.*s"` case — copy first `precision` bytes of `src`
/// (excluding any NUL inside that span) into `dst`, NUL-terminating.
fn r_snprintf_precision_s_bytes(dst: &mut [u8], precision: i32, src: &[u8]) -> i32 {
    let prec = if precision < 0 { 0 } else { precision as usize };
    // The original `%.*s` only outputs up to `prec` bytes (or until NUL).
    let src_bytes = src;
    let total = prec.min(src_bytes.len());
    if !dst.is_empty() {
        let copy = total.min(dst.len() - 1);
        if copy > 0 {
            dst[..copy].copy_from_slice(&src_bytes[..copy]);
        }
        dst[copy] = 0;
    }
    total as i32
}

/// FFI-boundary shim for `r_snprintf_precision_s_bytes`.
#[inline]
unsafe fn r_snprintf_precision_s(
    dst: *mut c_char,
    size: usize,
    precision: i32,
    src: *const c_char,
) -> i32 {
    let src_bytes = c_str_bytes(src);
    if dst.is_null() || size == 0 {
        let prec = if precision < 0 { 0 } else { precision as usize };
        return prec.min(src_bytes.len()) as i32;
    }
    let dst_slice = std::slice::from_raw_parts_mut(dst as *mut u8, size);
    r_snprintf_precision_s_bytes(dst_slice, precision, src_bytes)
}

/// Store an owned `Vec<u8>` into the statement's raw `ole_str`/`ole_len`
/// pointer pair, releasing any buffer previously held there. The vec is leaked
/// (shrunk to fit so capacity == len) so the raw pointer can be reconstituted
/// and dropped later by `free_ole_buf`. This replaces the original
/// `g_malloc`/`g_free`-backed OLE scratch buffer with a Rust-owned allocation
/// while keeping the existing struct field types intact.
unsafe fn set_ole_buf(stmt: *mut _hstmt, mut v: Vec<u8>) {
    free_ole_buf(stmt);
    v.shrink_to_fit();
    let len = v.len();
    let ptr = v.as_mut_ptr();
    std::mem::forget(v);
    (*stmt).ole_str = ptr as *mut c_char;
    (*stmt).ole_len = len;
}

/// Reconstitute and drop the `Vec<u8>` previously leaked into the statement's
/// `ole_str`/`ole_len` fields (if any), then clear them. Safe to call when the
/// pointer is null.
unsafe fn free_ole_buf(stmt: *mut _hstmt) {
    if !(*stmt).ole_str.is_null() {
        // Reconstruct with capacity == len (set_ole_buf shrank to fit).
        drop(Vec::from_raw_parts(
            (*stmt).ole_str as *mut u8,
            (*stmt).ole_len,
            (*stmt).ole_len,
        ));
        (*stmt).ole_str = std::ptr::null_mut();
        (*stmt).ole_len = 0;
    }
}

//#define TRACE(x) fprintf(stderr,"Function %s\n", x);
macro_rules! TRACE {
    ($x:expr) => {};
}

/// #define FILL_FIELD(f,v,s) mdb_fill_temp_field(f,v,s,0,0,0,0)
unsafe fn FILL_FIELD(f: *mut MdbField, v: *mut c_void, s: i32) {
    mdb_fill_temp_field(&mut *f, v, s, false, false, 0, 0);
}

/// typedef struct { ... } TypeInfo;
#[repr(C)]
pub struct TypeInfo {
    pub type_name: *mut SQLCHAR,
    pub data_type: SQLSMALLINT,
    pub column_size: SQLINTEGER,
    // These string columns are absent for every Access type, so the original
    // C table stored NULL. `None` carries that "no value" meaning; the bytes
    // are a NUL-terminated static C-string when present (consumed by
    // `mdb_ascii2unicode`, which reads up to the NUL).
    pub literal_prefix: Option<&'static [u8]>,
    pub literal_suffix: Option<&'static [u8]>,
    pub create_params: Option<&'static [u8]>,
    pub nullable: SQLSMALLINT,
    pub case_sensitive: SQLSMALLINT,
    pub searchable: SQLSMALLINT,
    // Scalar columns left NULL ("not applicable") for every row.
    pub unsigned_attribute: Option<&'static SQLSMALLINT>,
    pub fixed_prec_scale: SQLSMALLINT,
    pub auto_unique_value: SQLSMALLINT,
    pub local_type_name: Option<&'static [u8]>,
    pub minimum_scale: SQLSMALLINT,
    pub maximum_scale: SQLSMALLINT,
    pub sql_data_type: SQLSMALLINT,
    pub sql_datetime_sub: Option<&'static SQLSMALLINT>,
    pub num_prec_radix: Option<&'static SQLSMALLINT>,
    pub interval_precision: Option<&'static SQLSMALLINT>,
}

/// TypeInfo type_info[] = { ... };
pub static mut type_info: [TypeInfo; MAX_TYPE_INFO] = [
    TypeInfo {
        type_name: c"text".as_ptr() as *mut SQLCHAR,
        data_type: SQL_VARCHAR,
        column_size: 255,
        literal_prefix: None,
        literal_suffix: None,
        create_params: None,
        nullable: SQL_TRUE as SQLSMALLINT,
        case_sensitive: SQL_TRUE as SQLSMALLINT,
        searchable: SQL_TRUE as SQLSMALLINT,
        unsigned_attribute: None,
        fixed_prec_scale: SQL_FALSE as SQLSMALLINT,
        auto_unique_value: SQL_FALSE as SQLSMALLINT,
        local_type_name: None,
        minimum_scale: 0,
        maximum_scale: 255,
        sql_data_type: SQL_VARCHAR,
        sql_datetime_sub: None,
        num_prec_radix: None,
        interval_precision: None,
    },
    TypeInfo {
        type_name: c"memo".as_ptr() as *mut SQLCHAR,
        data_type: SQL_VARCHAR,
        column_size: 4096,
        literal_prefix: None,
        literal_suffix: None,
        create_params: None,
        nullable: SQL_TRUE as SQLSMALLINT,
        case_sensitive: SQL_TRUE as SQLSMALLINT,
        searchable: SQL_TRUE as SQLSMALLINT,
        unsigned_attribute: None,
        fixed_prec_scale: SQL_FALSE as SQLSMALLINT,
        auto_unique_value: SQL_FALSE as SQLSMALLINT,
        local_type_name: None,
        minimum_scale: 0,
        maximum_scale: 4096,
        sql_data_type: SQL_VARCHAR,
        sql_datetime_sub: None,
        num_prec_radix: None,
        interval_precision: None,
    },
    TypeInfo {
        type_name: c"ole".as_ptr() as *mut SQLCHAR,
        data_type: SQL_VARCHAR,
        column_size: MDB_BIND_SIZE as SQLINTEGER,
        literal_prefix: None,
        literal_suffix: None,
        create_params: None,
        nullable: SQL_TRUE as SQLSMALLINT,
        case_sensitive: SQL_TRUE as SQLSMALLINT,
        searchable: SQL_TRUE as SQLSMALLINT,
        unsigned_attribute: None,
        fixed_prec_scale: SQL_FALSE as SQLSMALLINT,
        auto_unique_value: SQL_FALSE as SQLSMALLINT,
        local_type_name: None,
        minimum_scale: 0,
        maximum_scale: MDB_BIND_SIZE as SQLSMALLINT,
        sql_data_type: SQL_VARCHAR,
        sql_datetime_sub: None,
        num_prec_radix: None,
        interval_precision: None,
    },
    TypeInfo {
        type_name: c"text".as_ptr() as *mut SQLCHAR,
        data_type: SQL_CHAR,
        column_size: 255,
        literal_prefix: None,
        literal_suffix: None,
        create_params: None,
        nullable: SQL_TRUE as SQLSMALLINT,
        case_sensitive: SQL_TRUE as SQLSMALLINT,
        searchable: SQL_TRUE as SQLSMALLINT,
        unsigned_attribute: None,
        fixed_prec_scale: SQL_FALSE as SQLSMALLINT,
        auto_unique_value: SQL_FALSE as SQLSMALLINT,
        local_type_name: None,
        minimum_scale: 0,
        maximum_scale: 255,
        sql_data_type: SQL_CHAR,
        sql_datetime_sub: None,
        num_prec_radix: None,
        interval_precision: None,
    },
    TypeInfo {
        type_name: c"numeric".as_ptr() as *mut SQLCHAR,
        data_type: SQL_NUMERIC,
        column_size: 255,
        literal_prefix: None,
        literal_suffix: None,
        create_params: None,
        nullable: SQL_TRUE as SQLSMALLINT,
        case_sensitive: SQL_TRUE as SQLSMALLINT,
        searchable: SQL_TRUE as SQLSMALLINT,
        unsigned_attribute: None,
        fixed_prec_scale: SQL_FALSE as SQLSMALLINT,
        auto_unique_value: SQL_FALSE as SQLSMALLINT,
        local_type_name: None,
        minimum_scale: 0,
        maximum_scale: 255,
        sql_data_type: SQL_NUMERIC,
        sql_datetime_sub: None,
        num_prec_radix: None,
        interval_precision: None,
    },
    TypeInfo {
        type_name: c"numeric".as_ptr() as *mut SQLCHAR,
        data_type: SQL_DECIMAL,
        column_size: 255,
        literal_prefix: None,
        literal_suffix: None,
        create_params: None,
        nullable: SQL_TRUE as SQLSMALLINT,
        case_sensitive: SQL_TRUE as SQLSMALLINT,
        searchable: SQL_TRUE as SQLSMALLINT,
        unsigned_attribute: None,
        fixed_prec_scale: SQL_FALSE as SQLSMALLINT,
        auto_unique_value: SQL_FALSE as SQLSMALLINT,
        local_type_name: None,
        minimum_scale: 0,
        maximum_scale: 255,
        sql_data_type: SQL_DECIMAL,
        sql_datetime_sub: None,
        num_prec_radix: None,
        interval_precision: None,
    },
    TypeInfo {
        type_name: c"long integer".as_ptr() as *mut SQLCHAR,
        data_type: SQL_INTEGER,
        column_size: 4,
        literal_prefix: None,
        literal_suffix: None,
        create_params: None,
        nullable: SQL_TRUE as SQLSMALLINT,
        case_sensitive: SQL_TRUE as SQLSMALLINT,
        searchable: SQL_TRUE as SQLSMALLINT,
        unsigned_attribute: None,
        fixed_prec_scale: SQL_FALSE as SQLSMALLINT,
        auto_unique_value: SQL_TRUE as SQLSMALLINT,
        local_type_name: None,
        minimum_scale: 0,
        maximum_scale: 4,
        sql_data_type: SQL_INTEGER,
        sql_datetime_sub: None,
        num_prec_radix: None,
        interval_precision: None,
    },
    TypeInfo {
        type_name: c"integer".as_ptr() as *mut SQLCHAR,
        data_type: SQL_SMALLINT,
        column_size: 4,
        literal_prefix: None,
        literal_suffix: None,
        create_params: None,
        nullable: SQL_TRUE as SQLSMALLINT,
        case_sensitive: SQL_TRUE as SQLSMALLINT,
        searchable: SQL_TRUE as SQLSMALLINT,
        unsigned_attribute: None,
        fixed_prec_scale: SQL_FALSE as SQLSMALLINT,
        auto_unique_value: SQL_TRUE as SQLSMALLINT,
        local_type_name: None,
        minimum_scale: 0,
        maximum_scale: 4,
        sql_data_type: SQL_SMALLINT,
        sql_datetime_sub: None,
        num_prec_radix: None,
        interval_precision: None,
    },
    TypeInfo {
        type_name: c"integer".as_ptr() as *mut SQLCHAR,
        data_type: SQL_SMALLINT,
        column_size: 4,
        literal_prefix: None,
        literal_suffix: None,
        create_params: None,
        nullable: SQL_TRUE as SQLSMALLINT,
        case_sensitive: SQL_TRUE as SQLSMALLINT,
        searchable: SQL_TRUE as SQLSMALLINT,
        unsigned_attribute: None,
        fixed_prec_scale: SQL_FALSE as SQLSMALLINT,
        auto_unique_value: SQL_TRUE as SQLSMALLINT,
        local_type_name: None,
        minimum_scale: 0,
        maximum_scale: 4,
        sql_data_type: SQL_SMALLINT,
        sql_datetime_sub: None,
        num_prec_radix: None,
        interval_precision: None,
    },
    TypeInfo {
        type_name: c"single".as_ptr() as *mut SQLCHAR,
        data_type: SQL_REAL,
        column_size: 4,
        literal_prefix: None,
        literal_suffix: None,
        create_params: None,
        nullable: SQL_TRUE as SQLSMALLINT,
        case_sensitive: SQL_TRUE as SQLSMALLINT,
        searchable: SQL_TRUE as SQLSMALLINT,
        unsigned_attribute: None,
        fixed_prec_scale: SQL_FALSE as SQLSMALLINT,
        auto_unique_value: SQL_TRUE as SQLSMALLINT,
        local_type_name: None,
        minimum_scale: 0,
        maximum_scale: 4,
        sql_data_type: SQL_REAL,
        sql_datetime_sub: None,
        num_prec_radix: None,
        interval_precision: None,
    },
    TypeInfo {
        type_name: c"double".as_ptr() as *mut SQLCHAR,
        data_type: SQL_DOUBLE,
        column_size: 8,
        literal_prefix: None,
        literal_suffix: None,
        create_params: None,
        nullable: SQL_TRUE as SQLSMALLINT,
        case_sensitive: SQL_TRUE as SQLSMALLINT,
        searchable: SQL_TRUE as SQLSMALLINT,
        unsigned_attribute: None,
        fixed_prec_scale: SQL_FALSE as SQLSMALLINT,
        auto_unique_value: SQL_TRUE as SQLSMALLINT,
        local_type_name: None,
        minimum_scale: 0,
        maximum_scale: 8,
        sql_data_type: SQL_FLOAT,
        sql_datetime_sub: None,
        num_prec_radix: None,
        interval_precision: None,
    },
];

const VERSION: &[u8] = b"1.0.1\0";

/// Store `msg` in the handle's lastError buffer (truncated to fit, NUL-terminated)
/// and emit to stderr. Replaces the original variadic `LogHandleError`, which
/// wrote `vsnprintf(dbc->lastError, sizeof(dbc->lastError), format, argp)`.
unsafe fn log_handle_error(dbc: *mut _hdbc, msg: &str) {
    let buf = &mut (*dbc).lastError;
    write_last_error(buf, msg);
}

/// Store `msg` in the statement's lastError buffer (truncated to fit,
/// NUL-terminated) and emit to stderr. Replaces the original variadic
/// `LogStatementError`.
unsafe fn log_statement_error(stmt: *mut _hstmt, msg: &str) {
    let buf = &mut (*stmt).lastError;
    write_last_error(buf, msg);
}

/// Shared core: copy `msg` (truncated to `buf.len() - 1`) into the buffer,
/// NUL-terminate, then emit to stderr. Any trailing `\n` from the message is
/// trimmed before emission since `eprintln!` adds its own newline.
fn write_last_error(buf: &mut [c_char; 256], msg: &str) {
    let bytes = msg.as_bytes();
    let n = bytes.len().min(buf.len() - 1);
    // SAFETY: copying bytes from a &str slice into a fixed-size c_char array.
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf.as_mut_ptr() as *mut u8, n);
    }
    buf[n] = 0;
    let trimmed = msg.trim_end_matches('\n');
    eprintln!("{}", trimmed);
}

/// static SQLRETURN do_connect (SQLHDBC hdbc, char *database);
unsafe fn do_connect(hdbc: SQLHDBC, database: *mut c_char) -> SQLRETURN {
    let dbc: &_hdbc = &*(hdbc as *mut _hdbc);
    let sqlconn = dbc.sqlconn;

    if let Some(mdb) = mdb_sql_open(&mut *sqlconn, c_str_bytes(database)) {
        let mdb = mdb.as_ptr();
        // ODBC requires ISO format dates, see
        // https://docs.microsoft.com/en-us/sql/relational-databases/native-client-odbc-date-time/datetime-data-type-conversions-odbc?view=sql-server-ver15
        mdb_set_date_fmt(&mut *mdb, b"%F %H:%M:%S");
        mdb_set_shortdate_fmt(&mut *mdb, b"%F");
        // Match formatting of REPID type values to MS Access ODBC driver
        mdb_set_repid_fmt(&mut *mdb, MdbUuidFormat::MDB_NOBRACES_4_2_2_2_6);
        SQL_SUCCESS
    } else {
        SQL_ERROR
    }
}

/// size_t _mdb_odbc_ascii2unicode(struct _hdbc* dbc, const char *_in, size_t _in_len, SQLWCHAR *_out, size_t _out_count);
///
/// Originally went UTF-8 -> wchar_t (via mbstowcs in the "C.UTF-8" locale)
/// then downcast each wchar_t to SQLWCHAR (16-bit). Equivalently this is a
/// UTF-8 -> UTF-16 conversion where any non-BMP codepoint is emitted as a
/// surrogate pair (this matches what wcstombs would have produced).
pub unsafe fn _mdb_odbc_ascii2unicode(
    _dbc: *mut _hdbc,
    _in: *const c_char,
    _in_len: usize,
    _out: *mut SQLWCHAR,
    _out_count: usize,
) -> usize {
    if _out.is_null() || _out_count == 0 {
        return 0;
    }
    let mut produced: usize = 0;
    let mut i = 0usize;
    // mbstowcs stops at the first NUL — match that here.
    while *_in.add(i) != 0 {
        // Decode one UTF-8 codepoint starting at byte index `i`.
        let b0 = *_in.add(i) as u8;
        let (cp, len) = if b0 < 0x80 {
            (b0 as u32, 1usize)
        } else if (b0 & 0xE0) == 0xC0 {
            let b1 = *_in.add(i + 1) as u8;
            ((((b0 & 0x1F) as u32) << 6) | (b1 & 0x3F) as u32, 2)
        } else if (b0 & 0xF0) == 0xE0 {
            let b1 = *_in.add(i + 1) as u8;
            let b2 = *_in.add(i + 2) as u8;
            (
                (((b0 & 0x0F) as u32) << 12) | (((b1 & 0x3F) as u32) << 6) | (b2 & 0x3F) as u32,
                3,
            )
        } else if (b0 & 0xF8) == 0xF0 {
            let b1 = *_in.add(i + 1) as u8;
            let b2 = *_in.add(i + 2) as u8;
            let b3 = *_in.add(i + 3) as u8;
            (
                (((b0 & 0x07) as u32) << 18)
                    | (((b1 & 0x3F) as u32) << 12)
                    | (((b2 & 0x3F) as u32) << 6)
                    | (b3 & 0x3F) as u32,
                4,
            )
        } else {
            // Invalid lead byte — skip it (mirrors mbstowcs returning (size_t)-1
            // but in practice the C code never feeds invalid bytes).
            (0xFFFD, 1)
        };
        i += len;

        if cp <= 0xFFFF {
            if produced >= _out_count {
                break;
            }
            *_out.add(produced) = cp as SQLWCHAR;
            produced += 1;
        } else {
            // Surrogate pair encoding.
            if produced + 2 > _out_count {
                break;
            }
            let v = cp - 0x10000;
            let hi = 0xD800 + (v >> 10);
            let lo = 0xDC00 + (v & 0x3FF);
            *_out.add(produced) = hi as SQLWCHAR;
            *_out.add(produced + 1) = lo as SQLWCHAR;
            produced += 2;
        }
    }
    if produced < _out_count {
        *_out.add(produced) = 0;
    }
    produced
}

/// SQLRETURN SQL_API SQLDriverConnect(SQLHDBC hdbc, SQLHWND hwnd, SQLCHAR *szConnStrIn, SQLSMALLINT cbConnStrIn, SQLCHAR *szConnStrOut, SQLSMALLINT cbConnStrOutMax, SQLSMALLINT *pcbConnStrOut, SQLUSMALLINT fDriverCompletion);
pub unsafe fn SQLDriverConnect(
    hdbc: SQLHDBC,
    hwnd: SQLHWND,
    szConnStrIn: *mut SQLCHAR,
    cbConnStrIn: SQLSMALLINT,
    szConnStrOut: *mut SQLCHAR,
    cbConnStrOutMax: SQLSMALLINT,
    pcbConnStrOut: *mut SQLSMALLINT,
    fDriverCompletion: SQLUSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLDriverConnect");
    let params: *mut ConnectParams = {
        let dbc: &mut _hdbc = &mut *(hdbc as *mut _hdbc);
        r_strcpy(dbc.lastError.as_mut_ptr(), c"".as_ptr());
        dbc.params
    };

    if ExtractDSN(params, szConnStrIn as *const c_char).is_some() {
        SetConnectString(params, szConnStrIn as *const c_char);
        let Some(database) = GetConnectParam(params, c"Database".as_ptr()) else {
            let s = String::from_utf8_lossy(c_str_bytes(szConnStrIn as *const c_char));
            log_handle_error(
                hdbc as *mut _hdbc,
                &format!("Could not find Database parameter in '{}'", s),
            );
            return SQL_ERROR;
        };
        return do_connect(hdbc, database.as_ptr());
    }
    if let Some(database) = ExtractDBQ(params, szConnStrIn as *const c_char) {
        return do_connect(hdbc, database.as_ptr());
    }
    let s = String::from_utf8_lossy(c_str_bytes(szConnStrIn as *const c_char));
    log_handle_error(
        hdbc as *mut _hdbc,
        &format!("Could not find DSN nor DBQ in connect string '{}'", s),
    );
    SQL_ERROR
}

/// SQLRETURN SQL_API SQLBrowseConnect(SQLHDBC hdbc, SQLCHAR *szConnStrIn, SQLSMALLINT cbConnStrIn, SQLCHAR *szConnStrOut, SQLSMALLINT cbConnStrOutMax, SQLSMALLINT *pcbConnStrOut);
pub unsafe fn SQLBrowseConnect(
    hdbc: SQLHDBC,
    szConnStrIn: *mut SQLCHAR,
    cbConnStrIn: SQLSMALLINT,
    szConnStrOut: *mut SQLCHAR,
    cbConnStrOutMax: SQLSMALLINT,
    pcbConnStrOut: *mut SQLSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLBrowseConnect");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLColumnPrivileges(SQLHSTMT hstmt, SQLCHAR *szCatalogName, SQLSMALLINT cbCatalogName, SQLCHAR *szSchemaName, SQLSMALLINT cbSchemaName, SQLCHAR *szTableName, SQLSMALLINT cbTableName, SQLCHAR *szColumnName, SQLSMALLINT cbColumnName);
pub unsafe fn SQLColumnPrivileges(
    hstmt: SQLHSTMT,
    szCatalogName: *mut SQLCHAR,
    cbCatalogName: SQLSMALLINT,
    szSchemaName: *mut SQLCHAR,
    cbSchemaName: SQLSMALLINT,
    szTableName: *mut SQLCHAR,
    cbTableName: SQLSMALLINT,
    szColumnName: *mut SQLCHAR,
    cbColumnName: SQLSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLColumnPrivileges");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLDescribeParam(SQLHSTMT hstmt, SQLUSMALLINT ipar, SQLSMALLINT *pfSqlType, SQLULEN *pcbParamDef, SQLSMALLINT *pibScale, SQLSMALLINT *pfNullable);
pub unsafe fn SQLDescribeParam(
    hstmt: SQLHSTMT,
    ipar: SQLUSMALLINT,
    pfSqlType: *mut SQLSMALLINT,
    pcbParamDef: *mut SQLULEN,
    pibScale: *mut SQLSMALLINT,
    pfNullable: *mut SQLSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLDescribeParam");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLExtendedFetch(SQLHSTMT hstmt, SQLUSMALLINT fFetchType, SQLLEN irow, SQLULEN *pcrow, SQLUSMALLINT *rgfRowStatus);
pub unsafe fn SQLExtendedFetch(
    hstmt: SQLHSTMT,
    fFetchType: SQLUSMALLINT,
    irow: SQLLEN,
    pcrow: *mut SQLULEN,
    rgfRowStatus: *mut SQLUSMALLINT,
) -> SQLRETURN {
    let stmt = hstmt as *mut _hstmt;
    let mut cur = (*stmt).bind_head;

    TRACE!("SQLExtendedFetch");
    if fFetchType != SQL_FETCH_NEXT {
        log_statement_error(stmt, "Fetch type not supported in SQLExtendedFetch");
        return SQL_ERROR;
    }
    if !pcrow.is_null() {
        *pcrow = 1;
    }
    if !rgfRowStatus.is_null() {
        *rgfRowStatus = SQL_SUCCESS as SQLUSMALLINT; /* what is the row status value? */
    }

    let Some(cur_table) = sql_cur_table_ptr((*stmt).sql) else {
        return SQL_NO_DATA_FOUND;
    };
    let mdb: *mut MdbHandle = (*(*stmt).sql).mdb.map_or(std::ptr::null_mut(), |h| h.as_ptr());
    if mdb_fetch_row(&mut *mdb, &mut *cur_table) != 0 {
        let mut final_retval: SQLRETURN = SQL_SUCCESS;
        while !cur.is_null()
            && (final_retval == SQL_SUCCESS || final_retval == SQL_SUCCESS_WITH_INFO)
        {
            /* log error ? */
            let mut lenbind: SQLLEN = 0;
            let this_retval = SQLGetData(
                hstmt,
                (*cur).column_number as SQLUSMALLINT,
                (*cur).column_bindtype as SQLSMALLINT,
                (*cur).varaddr as SQLPOINTER,
                (*cur).column_bindlen,
                &mut lenbind,
            );
            if !(*cur).column_lenbind.is_null() {
                *(*cur).column_lenbind = lenbind;
            }
            if this_retval != SQL_SUCCESS {
                final_retval = this_retval;
            }
            cur = (*cur).next;
        }
        (*stmt).rows_affected += 1;
        final_retval
    } else {
        SQL_NO_DATA_FOUND
    }
}

/// SQLRETURN SQL_API SQLForeignKeys(SQLHSTMT hstmt, SQLCHAR *szPkCatalogName, SQLSMALLINT cbPkCatalogName, SQLCHAR *szPkSchemaName, SQLSMALLINT cbPkSchemaName, SQLCHAR *szPkTableName, SQLSMALLINT cbPkTableName, SQLCHAR *szFkCatalogName, SQLSMALLINT cbFkCatalogName, SQLCHAR *szFkSchemaName, SQLSMALLINT cbFkSchemaName, SQLCHAR *szFkTableName, SQLSMALLINT cbFkTableName);
pub unsafe fn SQLForeignKeys(
    hstmt: SQLHSTMT,
    szPkCatalogName: *mut SQLCHAR,
    cbPkCatalogName: SQLSMALLINT,
    szPkSchemaName: *mut SQLCHAR,
    cbPkSchemaName: SQLSMALLINT,
    szPkTableName: *mut SQLCHAR,
    cbPkTableName: SQLSMALLINT,
    szFkCatalogName: *mut SQLCHAR,
    cbFkCatalogName: SQLSMALLINT,
    szFkSchemaName: *mut SQLCHAR,
    cbFkSchemaName: SQLSMALLINT,
    szFkTableName: *mut SQLCHAR,
    cbFkTableName: SQLSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLForeignKeys");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLMoreResults(SQLHSTMT hstmt);
pub unsafe fn SQLMoreResults(hstmt: SQLHSTMT) -> SQLRETURN {
    TRACE!("SQLMoreResults");
    SQL_NO_DATA
}

/// SQLRETURN SQL_API SQLNativeSql(SQLHDBC hdbc, SQLCHAR *szSqlStrIn, SQLINTEGER cbSqlStrIn, SQLCHAR *szSqlStr, SQLINTEGER cbSqlStrMax, SQLINTEGER *pcbSqlStr);
pub unsafe fn SQLNativeSql(
    hdbc: SQLHDBC,
    szSqlStrIn: *mut SQLCHAR,
    cbSqlStrIn: SQLINTEGER,
    szSqlStr: *mut SQLCHAR,
    cbSqlStrMax: SQLINTEGER,
    pcbSqlStr: *mut SQLINTEGER,
) -> SQLRETURN {
    TRACE!("SQLNativeSql");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLNumParams(SQLHSTMT hstmt, SQLSMALLINT *pcpar);
pub unsafe fn SQLNumParams(hstmt: SQLHSTMT, pcpar: *mut SQLSMALLINT) -> SQLRETURN {
    TRACE!("SQLNumParams");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLParamOptions(SQLHSTMT hstmt, SQLULEN crow, SQLULEN *pirow);
pub unsafe fn SQLParamOptions(hstmt: SQLHSTMT, crow: SQLULEN, pirow: *mut SQLULEN) -> SQLRETURN {
    TRACE!("SQLParamOptions");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLPrimaryKeys(SQLHSTMT hstmt, SQLCHAR *szCatalogName, SQLSMALLINT cbCatalogName, SQLCHAR *szSchemaName, SQLSMALLINT cbSchemaName, SQLCHAR *szTableName, SQLSMALLINT cbTableName);
pub unsafe fn SQLPrimaryKeys(
    hstmt: SQLHSTMT,
    szCatalogName: *mut SQLCHAR,
    cbCatalogName: SQLSMALLINT,
    szSchemaName: *mut SQLCHAR,
    cbSchemaName: SQLSMALLINT,
    szTableName: *mut SQLCHAR,
    cbTableName: SQLSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLPrimaryKeys");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLProcedureColumns(SQLHSTMT hstmt, SQLCHAR *szCatalogName, SQLSMALLINT cbCatalogName, SQLCHAR *szSchemaName, SQLSMALLINT cbSchemaName, SQLCHAR *szProcName, SQLSMALLINT cbProcName, SQLCHAR *szColumnName, SQLSMALLINT cbColumnName);
pub unsafe fn SQLProcedureColumns(
    hstmt: SQLHSTMT,
    szCatalogName: *mut SQLCHAR,
    cbCatalogName: SQLSMALLINT,
    szSchemaName: *mut SQLCHAR,
    cbSchemaName: SQLSMALLINT,
    szProcName: *mut SQLCHAR,
    cbProcName: SQLSMALLINT,
    szColumnName: *mut SQLCHAR,
    cbColumnName: SQLSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLProcedureColumns");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLProcedures(SQLHSTMT hstmt, SQLCHAR *szCatalogName, SQLSMALLINT cbCatalogName, SQLCHAR *szSchemaName, SQLSMALLINT cbSchemaName, SQLCHAR *szProcName, SQLSMALLINT cbProcName);
pub unsafe fn SQLProcedures(
    hstmt: SQLHSTMT,
    szCatalogName: *mut SQLCHAR,
    cbCatalogName: SQLSMALLINT,
    szSchemaName: *mut SQLCHAR,
    cbSchemaName: SQLSMALLINT,
    szProcName: *mut SQLCHAR,
    cbProcName: SQLSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLProcedures");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLSetPos(SQLHSTMT hstmt, SQLSETPOSIROW irow, SQLUSMALLINT fOption, SQLUSMALLINT fLock);
pub unsafe fn SQLSetPos(
    hstmt: SQLHSTMT,
    irow: SQLSETPOSIROW,
    fOption: SQLUSMALLINT,
    fLock: SQLUSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLSetPos");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLTablePrivileges(SQLHSTMT hstmt, SQLCHAR *szCatalogName, SQLSMALLINT cbCatalogName, SQLCHAR *szSchemaName, SQLSMALLINT cbSchemaName, SQLCHAR *szTableName, SQLSMALLINT cbTableName);
pub unsafe fn SQLTablePrivileges(
    hstmt: SQLHSTMT,
    szCatalogName: *mut SQLCHAR,
    cbCatalogName: SQLSMALLINT,
    szSchemaName: *mut SQLCHAR,
    cbSchemaName: SQLSMALLINT,
    szTableName: *mut SQLCHAR,
    cbTableName: SQLSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLTablePrivileges");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLDrivers(SQLHENV henv, SQLUSMALLINT fDirection, SQLCHAR *szDriverDesc, SQLSMALLINT cbDriverDescMax, SQLSMALLINT *pcbDriverDesc, SQLCHAR *szDriverAttributes, SQLSMALLINT cbDrvrAttrMax, SQLSMALLINT *pcbDrvrAttr);
pub unsafe fn SQLDrivers(
    henv: SQLHENV,
    fDirection: SQLUSMALLINT,
    szDriverDesc: *mut SQLCHAR,
    cbDriverDescMax: SQLSMALLINT,
    pcbDriverDesc: *mut SQLSMALLINT,
    szDriverAttributes: *mut SQLCHAR,
    cbDrvrAttrMax: SQLSMALLINT,
    pcbDrvrAttr: *mut SQLSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLDrivers");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLSetEnvAttr(SQLHENV EnvironmentHandle, SQLINTEGER Attribute, SQLPOINTER Value, SQLINTEGER StringLength);
pub unsafe fn SQLSetEnvAttr(
    EnvironmentHandle: SQLHENV,
    Attribute: SQLINTEGER,
    Value: SQLPOINTER,
    StringLength: SQLINTEGER,
) -> SQLRETURN {
    TRACE!("SQLSetEnvAttr");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLBindParameter(SQLHSTMT hstmt, SQLUSMALLINT ipar, SQLSMALLINT fParamType, SQLSMALLINT fCType, SQLSMALLINT fSqlType, SQLULEN cbColDef, SQLSMALLINT ibScale, SQLPOINTER rgbValue, SQLLEN cbValueMax, SQLLEN *pcbValue);
pub unsafe fn SQLBindParameter(
    hstmt: SQLHSTMT,
    ipar: SQLUSMALLINT,
    fParamType: SQLSMALLINT,
    fCType: SQLSMALLINT,
    fSqlType: SQLSMALLINT,
    cbColDef: SQLULEN,
    ibScale: SQLSMALLINT,
    rgbValue: SQLPOINTER,
    cbValueMax: SQLLEN,
    pcbValue: *mut SQLLEN,
) -> SQLRETURN {
    /*struct _hstmt *stmt;*/

    TRACE!("SQLBindParameter");
    /*stmt = (struct _hstmt *) hstmt;*/
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLAllocConnect(SQLHENV henv, SQLHDBC *phdbc);
pub unsafe fn SQLAllocConnect(henv: SQLHENV, phdbc: *mut SQLHDBC) -> SQLRETURN {
    TRACE!("SQLAllocConnect");
    let env: *mut _henv = henv as *mut _henv;
    let dbc: *mut _hdbc = Box::into_raw(Box::new(_hdbc {
        henv: env,
        sqlconn: std::ptr::null_mut(),
        params: std::ptr::null_mut(),
        statements: Vec::new(),
        lastError: [0; 256],
        sqlState: [0; 6],
        locale: std::ptr::null_mut(),
    }));
    {
        let d: &mut _hdbc = &mut *dbc;
        (*env).connections.push(dbc);
        d.params = NewConnectParams();
        d.sqlconn = mdb_sql_init();
        // The original C used newlocale("C.UTF-8") to scope mbstowcs/wcstombs
        // (which we no longer call). We keep the field non-null as a sentinel so
        // any caller that previously checked `dbc->locale != NULL` still sees
        // something there, but it's now an opaque tag — never dereferenced.
        d.locale = 1usize as mdb_locale_t;
    }
    *phdbc = dbc as SQLHDBC;

    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLAllocEnv(SQLHENV *phenv);
pub unsafe fn SQLAllocEnv(phenv: *mut SQLHENV) -> SQLRETURN {
    TRACE!("SQLAllocEnv");
    let env: *mut _henv = Box::into_raw(Box::new(_henv {
        connections: Vec::new(),
        sqlState: [0; 6],
    }));
    *phenv = env as SQLHENV;
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLAllocStmt(SQLHDBC hdbc, SQLHSTMT *phstmt);
pub unsafe fn SQLAllocStmt(hdbc: SQLHDBC, phstmt: *mut SQLHSTMT) -> SQLRETURN {
    TRACE!("SQLAllocStmt");
    let dbc: *mut _hdbc = hdbc as *mut _hdbc;
    let stmt: *mut _hstmt = Box::into_raw(Box::new(_hstmt {
        sql: std::ptr::null_mut(),
        hdbc: dbc,
        query: [0; 4096],
        lastError: [0; 256],
        sqlState: [0; 6],
        ole_str: std::ptr::null_mut(),
        ole_len: 0,
        bind_head: std::ptr::null_mut(),
        rows_affected: 0,
        icol: 0,
        pos: 0,
    }));
    {
        let s: &mut _hstmt = &mut *stmt;
        (*dbc).statements.push(stmt);
        s.sql = mdb_sql_init();
        (*s.sql).mdb =
            sql_mdb_ptr((*dbc).sqlconn).and_then(|mdb| NonNull::new(mdb_clone_handle(&*mdb)));
    }

    *phstmt = stmt as SQLHSTMT;
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLAllocHandle(SQLSMALLINT HandleType, SQLHANDLE InputHandle, SQLHANDLE *OutputHandle);
pub unsafe fn SQLAllocHandle(
    HandleType: SQLSMALLINT,
    InputHandle: SQLHANDLE,
    OutputHandle: *mut SQLHANDLE,
) -> SQLRETURN {
    let mut retval: SQLRETURN = SQL_ERROR;
    TRACE!("SQLAllocHandle");
    match HandleType {
        SQL_HANDLE_STMT => {
            retval = SQLAllocStmt(InputHandle, OutputHandle);
        }
        SQL_HANDLE_DBC => {
            retval = SQLAllocConnect(InputHandle, OutputHandle);
        }
        SQL_HANDLE_ENV => {
            retval = SQLAllocEnv(OutputHandle);
        }
        _ => {}
    }
    retval
}

/// SQLRETURN SQL_API SQLBindCol(SQLHSTMT hstmt, SQLUSMALLINT icol, SQLSMALLINT fCType, SQLPOINTER rgbValue, SQLLEN cbValueMax, SQLLEN *pcbValue);
pub unsafe fn SQLBindCol(
    hstmt: SQLHSTMT,
    icol: SQLUSMALLINT,
    fCType: SQLSMALLINT,
    rgbValue: SQLPOINTER,
    cbValueMax: SQLLEN,
    pcbValue: *mut SQLLEN,
) -> SQLRETURN {
    let stmt = hstmt as *mut _hstmt;

    TRACE!("SQLBindCol");
    /* find available item in list */
    let mut cur: *mut _sql_bind_info = (*stmt).bind_head;
    while !cur.is_null() {
        if (*cur).column_number == icol as i32 {
            break;
        }
        cur = (*cur).next;
    }
    /* if this is a repeat */
    if !cur.is_null() {
        let c: &mut _sql_bind_info = &mut *cur;
        c.column_bindtype = fCType as i32;
        c.column_lenbind = pcbValue;
        c.column_bindlen = cbValueMax;
        c.varaddr = rgbValue as *mut c_char;
    } else {
        /* didn't find it create a new one */
        let newitem: *mut _sql_bind_info = Box::into_raw(Box::new(_sql_bind_info {
            column_number: icol as i32,
            column_bindtype: fCType as i32,
            column_bindlen: cbValueMax,
            column_lenbind: pcbValue,
            varaddr: rgbValue as *mut c_char,
            next: std::ptr::null_mut(),
        }));
        /* if there's no head yet */
        if (*stmt).bind_head.is_null() {
            (*stmt).bind_head = newitem;
        } else {
            /* find the tail of the list */
            cur = (*stmt).bind_head;
            while !(*cur).next.is_null() {
                cur = (*cur).next;
            }
            (*cur).next = newitem;
        }
    }

    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLCancel(SQLHSTMT hstmt);
pub unsafe fn SQLCancel(hstmt: SQLHSTMT) -> SQLRETURN {
    TRACE!("SQLCancel");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLConnect(SQLHDBC hdbc, SQLCHAR *szDSN, SQLSMALLINT cbDSN, SQLCHAR *szUID, SQLSMALLINT cbUID, SQLCHAR *szAuthStr, SQLSMALLINT cbAuthStr);
pub unsafe fn SQLConnect(
    hdbc: SQLHDBC,
    szDSN: *mut SQLCHAR,
    cbDSN: SQLSMALLINT,
    szUID: *mut SQLCHAR,
    cbUID: SQLSMALLINT,
    szAuthStr: *mut SQLCHAR,
    cbAuthStr: SQLSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLConnect");
    let params: *mut ConnectParams = {
        let dbc: &mut _hdbc = &mut *(hdbc as *mut _hdbc);
        r_strcpy(dbc.lastError.as_mut_ptr(), c"".as_ptr());
        dbc.params
    };

    (*params).dsnName = Some(CStr::from_ptr(szDSN as *const c_char).to_owned());

    let Some(database) = GetConnectParam(params, c"Database".as_ptr()) else {
        let s = String::from_utf8_lossy(c_str_bytes(szDSN as *const c_char));
        log_handle_error(
            hdbc as *mut _hdbc,
            &format!("Could not find Database parameter in '{}'", s),
        );
        return SQL_ERROR;
    };

    do_connect(hdbc, database.as_ptr())
}

/// SQLRETURN SQL_API SQLDescribeCol(SQLHSTMT hstmt, SQLUSMALLINT icol, SQLCHAR *szColName, SQLSMALLINT cbColNameMax, SQLSMALLINT *pcbColName, SQLSMALLINT *pfSqlType, SQLULEN *pcbColDef, SQLSMALLINT *pibScale, SQLSMALLINT *pfNullable);
pub unsafe fn SQLDescribeCol(
    hstmt: SQLHSTMT,
    icol: SQLUSMALLINT,
    szColName: *mut SQLCHAR,
    cbColNameMax: SQLSMALLINT,
    pcbColName: *mut SQLSMALLINT,
    pfSqlType: *mut SQLSMALLINT,
    pcbColDef: *mut SQLULEN,
    pibScale: *mut SQLSMALLINT,
    pfNullable: *mut SQLSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLDescribeCol");
    let stmt: *mut _hstmt = hstmt as *mut _hstmt;
    let sql: *mut MdbSQL = (*stmt).sql;
    let sql_ref: &MdbSQL = &*sql;
    if (icol as i32) < 1 || icol as u32 > sql_ref.num_columns {
        r_strcpy((*stmt).sqlState.as_mut_ptr(), c"07009".as_ptr()); // Invalid descriptor index
        return SQL_ERROR;
    }
    let sqlcol: &MdbSQLColumn = &*sql_ref.columns[(icol - 1) as usize];
    let Some(table) = sql_ref.cur_table.map(NonNull::as_ptr) else {
        return SQL_ERROR;
    };
    let table_ref: &MdbTableDef = &*table;
    let mut col: *mut MdbColumn = std::ptr::null_mut();
    let mut i: i32 = 0;
    while (i as u32) < table_ref.num_cols {
        col = mdb_column(&table_ref.columns, i as usize);
        if bytes_eq_cstr_ignore_ascii_case(sqlcol.name_bytes(), (*col).name().as_ptr()) {
            break;
        }
        i += 1;
    }
    if i as u32 == table_ref.num_cols {
        eprintln!("Column {} lost", sqlcol.name_string());
        r_strcpy((*stmt).sqlState.as_mut_ptr(), c"07009".as_ptr()); // Invalid descriptor index
        return SQL_ERROR;
    }

    let mut ret: SQLRETURN = SQL_SUCCESS;
    if !pcbColName.is_null() {
        *pcbColName = sqlcol.name_bytes().len() as SQLSMALLINT;
    }
    if !szColName.is_null() {
        if cbColNameMax < 0 {
            r_strcpy((*stmt).sqlState.as_mut_ptr(), c"HY090".as_ptr()); // Invalid string or buffer length
            return SQL_ERROR;
        }
        if r_snprintf_raw_bytes(
            szColName as *mut c_char,
            cbColNameMax as usize,
            sqlcol.name_bytes(),
        ) + 1
            > cbColNameMax as i32
        {
            r_strcpy((*stmt).sqlState.as_mut_ptr(), c"01004".as_ptr()); // String data, right truncated
            ret = SQL_SUCCESS_WITH_INFO;
        }
    }
    if !pfSqlType.is_null() {
        *pfSqlType = _odbc_get_client_type(&*col);
    }
    if !pcbColDef.is_null() {
        *pcbColDef = (*col).col_size as SQLULEN;
    }
    if !pibScale.is_null() {
        /* FIX ME */
        *pibScale = 0;
    }
    if !pfNullable.is_null() {
        *pfNullable = ((*col).is_fixed == 0) as SQLSMALLINT;
    }

    ret
}

/// SQLRETURN SQL_API SQLColAttributes(SQLHSTMT hstmt, SQLUSMALLINT icol, SQLUSMALLINT fDescType, SQLPOINTER rgbDesc, SQLSMALLINT cbDescMax, SQLSMALLINT *pcbDesc, SQLLEN *pfDesc);
pub unsafe fn SQLColAttributes(
    hstmt: SQLHSTMT,
    icol: SQLUSMALLINT,
    fDescType: SQLUSMALLINT,
    rgbDesc: SQLPOINTER,
    cbDescMax: SQLSMALLINT,
    pcbDesc: *mut SQLSMALLINT,
    pfDesc: *mut SQLLEN,
) -> SQLRETURN {
    TRACE!("SQLColAttributes");
    let stmt: *mut _hstmt = hstmt as *mut _hstmt;
    let sql: *mut MdbSQL = (*stmt).sql;

    /* dont check column index for these */
    match fDescType {
        SQL_COLUMN_COUNT | SQL_DESC_COUNT => {
            *pfDesc = (*sql).num_columns as SQLLEN;
            return SQL_SUCCESS;
        }
        _ => {}
    }

    let sql_ref: &MdbSQL = &*sql;
    if (icol as i32) < 1 || icol as u32 > sql_ref.num_columns {
        r_strcpy((*stmt).sqlState.as_mut_ptr(), c"07009".as_ptr()); // Invalid descriptor index
        return SQL_ERROR;
    }

    /* find the column */
    let sqlcol: &MdbSQLColumn = &*sql_ref.columns[(icol - 1) as usize];
    let Some(table) = sql_ref.cur_table.map(NonNull::as_ptr) else {
        return SQL_ERROR;
    };
    let table_ref: &MdbTableDef = &*table;
    let mut col: *mut MdbColumn = std::ptr::null_mut();
    let mut i: i32 = 0;
    while (i as u32) < table_ref.num_cols {
        col = mdb_column(&table_ref.columns, i as usize);
        if bytes_eq_cstr_ignore_ascii_case(sqlcol.name_bytes(), (*col).name().as_ptr()) {
            break;
        }
        i += 1;
    }
    if i as u32 == table_ref.num_cols {
        r_strcpy((*stmt).sqlState.as_mut_ptr(), c"07009".as_ptr()); // Invalid descriptor index
        return SQL_ERROR;
    }

    // fprintf(stderr,"fDescType = %d\n", fDescType);
    let mut ret: SQLRETURN = SQL_SUCCESS;
    match fDescType {
        SQL_COLUMN_NAME | SQL_DESC_NAME | SQL_COLUMN_LABEL /* = SQL_DESC_LABEL */ => {
            if cbDescMax < 0 {
                r_strcpy((*stmt).sqlState.as_mut_ptr(), c"HY090".as_ptr()); // Invalid string or buffer length
                return SQL_ERROR;
            }
            if r_snprintf_raw_bytes(
                rgbDesc as *mut c_char,
                cbDescMax as usize,
                sqlcol.name_bytes(),
            ) + 1
                > cbDescMax as i32
            {
                r_strcpy((*stmt).sqlState.as_mut_ptr(), c"01004".as_ptr()); // String data, right truncated
                ret = SQL_SUCCESS_WITH_INFO;
            }
        }
        SQL_COLUMN_TYPE /* =SQL_DESC_CONCISE_TYPE */ => {
            //*pfDesc = SQL_CHAR;
            *pfDesc = _odbc_get_client_type(&*col) as SQLLEN;
        }
        SQL_COLUMN_TYPE_NAME => {
            let type_name = _odbc_get_client_type_name(&*col);
            if !type_name.is_null() {
                *pcbDesc = r_snprintf_s(rgbDesc as *mut c_char, cbDescMax as usize, type_name) as SQLSMALLINT;
            }
        }
        SQL_COLUMN_LENGTH => {}
        SQL_COLUMN_DISPLAY_SIZE /* =SQL_DESC_DISPLAY_SIZE */ => {
            *pfDesc = mdb_col_disp_size(&*col) as SQLLEN;
        }
        SQL_DESC_UNSIGNED => {
            match (*col).col_type {
                MDB_INT | MDB_LONGINT | MDB_FLOAT | MDB_DOUBLE | MDB_NUMERIC => {
                    *pfDesc = SQL_FALSE as SQLLEN;
                }
                // MDB_BYTE and everything else returns true per MSDN
                _ => {
                    *pfDesc = SQL_TRUE as SQLLEN;
                }
            }
        }
        SQL_DESC_UPDATABLE => {
            *pfDesc = SQL_ATTR_READONLY;
        }
        _ => {
            r_strcpy((*stmt).sqlState.as_mut_ptr(), c"HYC00".as_ptr()); // Driver not capable
            ret = SQL_ERROR;
        }
    }
    ret
}

/// SQLRETURN SQL_API SQLDisconnect(SQLHDBC hdbc);
pub unsafe fn SQLDisconnect(hdbc: SQLHDBC) -> SQLRETURN {
    TRACE!("SQLDisconnect");

    let dbc: *mut _hdbc = hdbc as *mut _hdbc;
    let sqlconn = (*dbc).sqlconn;
    // Automatically close all statements:
    while let Some(&stmt) = (&(*dbc).statements).first() {
        SQLFreeStmt(stmt as SQLHSTMT, SQL_DROP);
    }
    mdb_sql_close(&mut *sqlconn);

    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLError(SQLHENV henv, SQLHDBC hdbc, SQLHSTMT hstmt, SQLCHAR *szSqlState, SQLINTEGER *pfNativeError, SQLCHAR *szErrorMsg, SQLSMALLINT cbErrorMsgMax, SQLSMALLINT *pcbErrorMsg);
pub unsafe fn SQLError(
    henv: SQLHENV,
    hdbc: SQLHDBC,
    hstmt: SQLHSTMT,
    szSqlState: *mut SQLCHAR,
    pfNativeError: *mut SQLINTEGER,
    szErrorMsg: *mut SQLCHAR,
    cbErrorMsgMax: SQLSMALLINT,
    pcbErrorMsg: *mut SQLSMALLINT,
) -> SQLRETURN {
    let mut result: SQLRETURN = SQL_NO_DATA_FOUND;

    TRACE!("SQLError");
    //if(pfNativeError)fprintf(stderr,"NativeError %05d\n", *pfNativeError);
    // `src`/`state` point into whichever supplied handle's lastError/sqlState
    // buffer; `None` means no handle of that kind was passed.
    let mut src: Option<NonNull<c_char>> = None;
    let mut state: Option<NonNull<c_char>> = None;
    if !hstmt.is_null() {
        src = NonNull::new((*(hstmt as *mut _hstmt)).lastError.as_mut_ptr());
        state = NonNull::new((*(hstmt as *mut _hstmt)).sqlState.as_mut_ptr());
    } else if !hdbc.is_null() {
        src = NonNull::new((*(hdbc as *mut _hdbc)).lastError.as_mut_ptr());
        state = NonNull::new((*(hdbc as *mut _hdbc)).sqlState.as_mut_ptr());
    } else if !henv.is_null() {
        state = NonNull::new((*(henv as *mut _henv)).sqlState.as_mut_ptr());
    }

    if let Some(state) = state {
        r_strcpy(szSqlState as *mut c_char, state.as_ptr());
    }

    if let Some(src) = src {
        let src = src.as_ptr();
        if *src != 0 {
            let l = r_snprintf_s(szErrorMsg as *mut c_char, cbErrorMsgMax as usize, src);
            if !pcbErrorMsg.is_null() {
                *pcbErrorMsg = l as SQLSMALLINT;
            }
            if !pfNativeError.is_null() {
                *pfNativeError = 1;
            }

            result = SQL_SUCCESS;
            r_strcpy(src, c"".as_ptr());
        }
    }

    result
}

/// SQLRETURN SQL_API SQLExecute(SQLHSTMT hstmt);
pub unsafe fn SQLExecute(hstmt: SQLHSTMT) -> SQLRETURN {
    TRACE!("SQLExecute");
    let stmt: *mut _hstmt = hstmt as *mut _hstmt;

    /* fprintf(stderr,"query = %s\n",stmt->query); */
    _odbc_fix_literals(&mut *stmt);

    let sql = (*stmt).sql;
    let query_ptr = (*stmt).query.as_ptr();
    mdb_sql_reset(&mut *sql);

    mdb_sql_run_query(sql, c_str_bytes(query_ptr));
    if mdb_sql_has_error(&*sql) != 0 {
        log_statement_error(stmt, "Couldn't parse SQL\n");
        mdb_sql_reset(&mut *sql);
        SQL_ERROR
    } else {
        SQL_SUCCESS
    }
}

/// SQLRETURN SQL_API SQLExecDirect(SQLHSTMT hstmt, SQLCHAR *szSqlStr, SQLINTEGER cbSqlStr);
pub unsafe fn SQLExecDirect(
    hstmt: SQLHSTMT,
    szSqlStr: *mut SQLCHAR,
    cbSqlStr: SQLINTEGER,
) -> SQLRETURN {
    SQLPrepare(hstmt, szSqlStr, cbSqlStr);
    SQLExecute(hstmt)
}

/// static void unbind_columns(struct _hstmt *stmt);
unsafe fn unbind_columns(stmt: *mut _hstmt) {
    TRACE!("unbind_columns");
    let s: &mut _hstmt = &mut *stmt;
    //Free the memory allocated for bound columns
    let mut cur: *mut _sql_bind_info = s.bind_head;
    while !cur.is_null() {
        let next: *mut _sql_bind_info = (*cur).next;
        drop(Box::from_raw(cur));
        cur = next;
    }
    s.bind_head = std::ptr::null_mut();
}

/// SQLRETURN SQLFetch(SQLHSTMT hstmt);
pub unsafe fn SQLFetch(hstmt: SQLHSTMT) -> SQLRETURN {
    TRACE!("SQLFetch");
    let stmt: *mut _hstmt = hstmt as *mut _hstmt;
    let sql = (*stmt).sql;
    let mut cur: *mut _sql_bind_info = (*stmt).bind_head;

    if (*sql).limit >= 0 && (*stmt).rows_affected == (*sql).limit {
        return SQL_NO_DATA_FOUND;
    }
    let Some(cur_table) = sql_cur_table_ptr(sql) else {
        return SQL_NO_DATA_FOUND;
    };
    let mdb: *mut MdbHandle = (*sql).mdb.map_or(std::ptr::null_mut(), |h| h.as_ptr());
    if mdb_fetch_row(&mut *mdb, &mut *cur_table) != 0 {
        let mut final_retval: SQLRETURN = SQL_SUCCESS;
        while !cur.is_null()
            && (final_retval == SQL_SUCCESS || final_retval == SQL_SUCCESS_WITH_INFO)
        {
            /* log error ? */
            let mut lenbind: SQLLEN = 0;
            let c: &_sql_bind_info = &*cur;
            let this_retval = SQLGetData(
                hstmt,
                c.column_number as SQLUSMALLINT,
                c.column_bindtype as SQLSMALLINT,
                c.varaddr as SQLPOINTER,
                c.column_bindlen,
                &mut lenbind,
            );
            if !c.column_lenbind.is_null() {
                *c.column_lenbind = lenbind;
            }
            if this_retval != SQL_SUCCESS {
                final_retval = this_retval;
            }
            cur = c.next;
        }
        (*stmt).rows_affected += 1;
        (*stmt).pos = 0;
        final_retval
    } else {
        SQL_NO_DATA_FOUND
    }
}

/// SQLRETURN SQL_API SQLFreeConnect(SQLHDBC hdbc);
pub unsafe fn SQLFreeConnect(hdbc: SQLHDBC) -> SQLRETURN {
    TRACE!("SQLFreeConnect");
    let dbc: *mut _hdbc = hdbc as *mut _hdbc;
    let env: *mut _henv = (*dbc).henv;
    let params = (*dbc).params;
    let sqlconn = (*dbc).sqlconn;

    if !(*dbc).statements.is_empty() {
        // Function sequence error
        r_strcpy((*dbc).sqlState.as_mut_ptr(), c"HY010".as_ptr());
        return SQL_ERROR;
    }
    let Some(pos) = (&(*env).connections).iter().position(|&conn| conn == dbc) else {
        return SQL_INVALID_HANDLE;
    };
    (&mut (*env).connections).remove(pos);

    FreeConnectParams(params);
    mdb_sql_exit(sqlconn);
    // dbc->locale is now an opaque non-null sentinel — nothing to free.
    (*dbc).locale = std::ptr::null_mut();
    drop(Box::from_raw(dbc));

    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLFreeEnv(SQLHENV henv);
pub unsafe fn SQLFreeEnv(henv: SQLHENV) -> SQLRETURN {
    TRACE!("SQLFreeEnv");
    let env: *mut _henv = henv as *mut _henv;
    if !(*env).connections.is_empty() {
        // Function sequence error
        r_strcpy((*env).sqlState.as_mut_ptr(), c"HY010".as_ptr());
        return SQL_ERROR;
    }
    drop(Box::from_raw(env));

    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLFreeStmt(SQLHSTMT hstmt, SQLUSMALLINT fOption);
pub unsafe fn SQLFreeStmt(hstmt: SQLHSTMT, fOption: SQLUSMALLINT) -> SQLRETURN {
    TRACE!("SQLFreeStmt");
    let stmt: *mut _hstmt = hstmt as *mut _hstmt;
    let dbc: *mut _hdbc = (*stmt).hdbc as *mut _hdbc;

    free_ole_buf(stmt);
    if fOption == SQL_DROP {
        let Some(pos) = (&(*dbc).statements)
            .iter()
            .position(|&statement| statement == stmt)
        else {
            return SQL_INVALID_HANDLE;
        };
        (&mut (*dbc).statements).remove(pos);
        let sql = (*stmt).sql;
        mdb_sql_exit(sql);
        unbind_columns(stmt);
        drop(Box::from_raw(stmt));
    } else if fOption == SQL_CLOSE {
        (*stmt).rows_affected = 0;
    } else if fOption == SQL_UNBIND {
        unbind_columns(stmt);
    } else if fOption == SQL_RESET_PARAMS {
        /* Bound parameters not currently implemented */
    } else {
    }
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLFreeHandle(SQLSMALLINT HandleType, SQLHANDLE Handle);
pub unsafe fn SQLFreeHandle(HandleType: SQLSMALLINT, Handle: SQLHANDLE) -> SQLRETURN {
    let mut retval: SQLRETURN = SQL_ERROR;
    TRACE!("SQLFreeHandle");
    match HandleType {
        SQL_HANDLE_STMT => {
            retval = SQLFreeStmt(Handle, SQL_DROP);
        }
        SQL_HANDLE_DBC => {
            retval = SQLFreeConnect(Handle);
        }
        SQL_HANDLE_ENV => {
            retval = SQLFreeEnv(Handle);
        }
        _ => {}
    }
    retval
}

/// SQLRETURN SQL_API SQLGetStmtAttr(SQLHSTMT StatementHandle, SQLINTEGER Attribute, SQLPOINTER Value, SQLINTEGER BufferLength, SQLINTEGER *StringLength);
pub unsafe fn SQLGetStmtAttr(
    StatementHandle: SQLHSTMT,
    Attribute: SQLINTEGER,
    Value: SQLPOINTER,
    BufferLength: SQLINTEGER,
    StringLength: *mut SQLINTEGER,
) -> SQLRETURN {
    TRACE!("SQLGetStmtAttr");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLGetCursorName(SQLHSTMT hstmt, SQLCHAR *szCursor, SQLSMALLINT cbCursorMax, SQLSMALLINT *pcbCursor);
pub unsafe fn SQLGetCursorName(
    hstmt: SQLHSTMT,
    szCursor: *mut SQLCHAR,
    cbCursorMax: SQLSMALLINT,
    pcbCursor: *mut SQLSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLGetCursorName");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLNumResultCols(SQLHSTMT hstmt, SQLSMALLINT *pccol);
pub unsafe fn SQLNumResultCols(hstmt: SQLHSTMT, pccol: *mut SQLSMALLINT) -> SQLRETURN {
    TRACE!("SQLNumResultCols");
    let stmt: &_hstmt = &*(hstmt as *mut _hstmt);
    *pccol = (*stmt.sql).num_columns as SQLSMALLINT;
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLPrepare(SQLHSTMT hstmt, SQLCHAR *szSqlStr, SQLINTEGER cbSqlStr);
pub unsafe fn SQLPrepare(
    hstmt: SQLHSTMT,
    szSqlStr: *mut SQLCHAR,
    cbSqlStr: SQLINTEGER,
) -> SQLRETURN {
    TRACE!("SQLPrepare");
    let stmt: &mut _hstmt = &mut *(hstmt as *mut _hstmt);
    let sqllen = _odbc_get_string_size(cbSqlStr, szSqlStr);

    let size = std::mem::size_of_val(&stmt.query);
    r_snprintf_precision_s(
        stmt.query.as_mut_ptr(),
        size,
        sqllen,
        szSqlStr as *mut c_char,
    );

    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLRowCount(SQLHSTMT hstmt, SQLLEN *pcrow);
pub unsafe fn SQLRowCount(hstmt: SQLHSTMT, pcrow: *mut SQLLEN) -> SQLRETURN {
    TRACE!("SQLRowCount");
    let stmt: &_hstmt = &*(hstmt as *mut _hstmt);
    *pcrow = stmt.rows_affected as SQLLEN;
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLSetCursorName(SQLHSTMT hstmt, SQLCHAR *szCursor, SQLSMALLINT cbCursor);
pub unsafe fn SQLSetCursorName(
    hstmt: SQLHSTMT,
    szCursor: *mut SQLCHAR,
    cbCursor: SQLSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLSetCursorName");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLTransact(SQLHENV henv, SQLHDBC hdbc, SQLUSMALLINT fType);
pub unsafe fn SQLTransact(henv: SQLHENV, hdbc: SQLHDBC, fType: SQLUSMALLINT) -> SQLRETURN {
    TRACE!("SQLTransact");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLSetParam(SQLHSTMT hstmt, SQLUSMALLINT ipar, SQLSMALLINT fCType, SQLSMALLINT fSqlType, SQLULEN cbParamDef, SQLSMALLINT ibScale, SQLPOINTER rgbValue, SQLLEN *pcbValue);
pub unsafe fn SQLSetParam(
    hstmt: SQLHSTMT,
    ipar: SQLUSMALLINT,
    fCType: SQLSMALLINT,
    fSqlType: SQLSMALLINT,
    cbParamDef: SQLULEN,
    ibScale: SQLSMALLINT,
    rgbValue: SQLPOINTER,
    pcbValue: *mut SQLLEN,
) -> SQLRETURN {
    TRACE!("SQLSetParam");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLColumns(SQLHSTMT hstmt, SQLCHAR *szCatalogName, SQLSMALLINT cbCatalogName, SQLCHAR *szSchemaName, SQLSMALLINT cbSchemaName, SQLCHAR *szTableName, SQLSMALLINT cbTableName, SQLCHAR *szColumnName, SQLSMALLINT cbColumnName);
pub unsafe fn SQLColumns(
    hstmt: SQLHSTMT,
    szCatalogName: *mut SQLCHAR,
    cbCatalogName: SQLSMALLINT,
    szSchemaName: *mut SQLCHAR,
    cbSchemaName: SQLSMALLINT,
    szTableName: *mut SQLCHAR,
    cbTableName: SQLSMALLINT,
    szColumnName: *mut SQLCHAR,
    cbColumnName: SQLSMALLINT,
) -> SQLRETURN {
    let stmt = hstmt as *mut _hstmt;
    let sql: *mut MdbSQL = (*stmt).sql;
    let Some(mdb) = sql_mdb_ptr(sql) else {
        return SQL_ERROR;
    };
    let ttable: *mut MdbTableDef;
    let mut fields: [MdbField; 18] = std::array::from_fn(|_| MdbField::default());
    let mut row_buffer: [u8; MDB_PGSIZE] = [0; MDB_PGSIZE];
    let mut row_size: i32;
    let mut entry: *mut MdbCatalogEntry;
    let mut table: *mut MdbTableDef;
    let mut col: *mut MdbColumn;
    let mut ts2: u32;
    let mut ts3: u32;
    let mut ts5: u32;
    let mut t2: [u8; MDB_BIND_SIZE] = [0; MDB_BIND_SIZE];
    let mut t3: [u8; MDB_BIND_SIZE] = [0; MDB_BIND_SIZE];
    let mut t5: [u8; MDB_BIND_SIZE] = [0; MDB_BIND_SIZE];
    let mut nullable: SQLSMALLINT; /* SQL_NULLABLE or SQL_NO_NULLS */
    let mut datatype: SQLSMALLINT; /* For datetime, use concise data type */
    let mut sqldatatype: SQLSMALLINT; /* For datetime, use nonconcise data type */
    let mut ordinal: SQLINTEGER;

    TRACE!("SQLColumns");

    mdb_read_catalog(&mut *(mdb), MDB_ANY);

    ttable = mdb_create_temp_table(&mut *mdb, b"#columns");
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        0,
        c"TABLE_CAT".as_ptr() as *mut c_char,
        MDB_TEXT,
        128,
        false,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        1,
        c"TABLE_SCHEM".as_ptr() as *mut c_char,
        MDB_TEXT,
        128,
        false,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        2,
        c"TABLE_NAME".as_ptr() as *mut c_char,
        MDB_TEXT,
        128,
        false,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        3,
        c"COLUMN_NAME".as_ptr() as *mut c_char,
        MDB_TEXT,
        128,
        false,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        4,
        c"DATA_TYPE".as_ptr() as *mut c_char,
        MDB_INT,
        0,
        true,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        5,
        c"TYPE_NAME".as_ptr() as *mut c_char,
        MDB_TEXT,
        128,
        false,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        6,
        c"COLUMN_SIZE".as_ptr() as *mut c_char,
        MDB_LONGINT,
        0,
        true,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        7,
        c"BUFFER_LENGTH".as_ptr() as *mut c_char,
        MDB_LONGINT,
        0,
        true,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        8,
        c"DECIMAL_DIGITS".as_ptr() as *mut c_char,
        MDB_INT,
        0,
        true,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        9,
        c"NUM_PREC_RADIX".as_ptr() as *mut c_char,
        MDB_INT,
        0,
        true,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        10,
        c"NULLABLE".as_ptr() as *mut c_char,
        MDB_INT,
        0,
        true,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        11,
        c"REMARKS".as_ptr() as *mut c_char,
        MDB_TEXT,
        254,
        false,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        12,
        c"COLUMN_DEF".as_ptr() as *mut c_char,
        MDB_TEXT,
        254,
        false,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        13,
        c"SQL_DATA_TYPE".as_ptr() as *mut c_char,
        MDB_INT,
        0,
        true,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        14,
        c"SQL_DATETIME_SUB".as_ptr() as *mut c_char,
        MDB_INT,
        0,
        true,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        15,
        c"CHAR_OCTET_LENGTH".as_ptr() as *mut c_char,
        MDB_LONGINT,
        0,
        true,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        16,
        c"ORDINAL_POSITION".as_ptr() as *mut c_char,
        MDB_LONGINT,
        0,
        true,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        17,
        c"IS_NULLABLE".as_ptr() as *mut c_char,
        MDB_TEXT,
        254,
        false,
    );
    mdb_temp_columns_end(&mut *ttable);

    let num_catalog = (*mdb).num_catalog;
    for i in 0..num_catalog {
        entry = mdb_catalog_entry(&(*mdb).catalog, i as usize);
        /* TODO: Do more advanced matching */
        {
            let e: &MdbCatalogEntry = &*entry;
            if e.object_type != MDB_TABLE
                || g_ascii_strcasecmp(szTableName as *mut c_char, e.name().as_ptr()) != 0
            {
                continue;
            }
        }
        let Some(table_ptr) = mdb_read_table(&mut *mdb, &mut *entry) else {
            let s = String::from_utf8_lossy(c_str_bytes(szTableName as *const c_char));
            log_statement_error(stmt, &format!("Could not read table '{}'", s));
            return SQL_ERROR;
        };
        table = table_ptr.as_ptr();
        if !mdb_read_columns(&mut *mdb, &mut *table) {
            let s = String::from_utf8_lossy(c_str_bytes(szTableName as *const c_char));
            log_statement_error(stmt, &format!("Could not read columns of table '{}'", s));
            return SQL_ERROR;
        }
        let num_cols = (*table).num_cols;
        let table_columns = &(*table).columns;
        let table_name_ptr = (*table).name().as_ptr();
        for j in 0..num_cols {
            col = mdb_column(table_columns, j as usize);

            ts2 = mdb_ascii2unicode(
                &mut *mdb,
                table_name_ptr,
                0,
                t2.as_mut_ptr() as *mut c_char,
                std::mem::size_of_val(&t2),
            ) as u32;
            ts3 = mdb_ascii2unicode(
                &mut *mdb,
                (*col).name().as_ptr(),
                0,
                t3.as_mut_ptr() as *mut c_char,
                std::mem::size_of_val(&t3),
            ) as u32;
            ts5 = mdb_ascii2unicode(
                &mut *mdb,
                _odbc_get_client_type_name(&*col),
                0,
                t5.as_mut_ptr() as *mut c_char,
                std::mem::size_of_val(&t5),
            ) as u32;

            nullable = SQL_NO_NULLS;
            datatype = _odbc_get_client_type(&*col);
            sqldatatype = _odbc_get_client_type(&*col);
            ordinal = (j + 1) as SQLINTEGER;

            /* Set all fields to NULL */
            for k in 0..18 {
                FILL_FIELD(&mut fields[k as usize], std::ptr::null_mut(), 0);
            }

            FILL_FIELD(&mut fields[2], t2.as_mut_ptr() as *mut c_void, ts2 as i32);
            FILL_FIELD(&mut fields[3], t3.as_mut_ptr() as *mut c_void, ts3 as i32);
            FILL_FIELD(
                &mut fields[4],
                &mut datatype as *mut SQLSMALLINT as *mut c_void,
                0,
            );
            FILL_FIELD(&mut fields[5], t5.as_mut_ptr() as *mut c_void, ts5 as i32);
            FILL_FIELD(
                &mut fields[10],
                &mut nullable as *mut SQLSMALLINT as *mut c_void,
                0,
            );
            FILL_FIELD(
                &mut fields[13],
                &mut sqldatatype as *mut SQLSMALLINT as *mut c_void,
                0,
            );
            FILL_FIELD(
                &mut fields[16],
                &mut ordinal as *mut SQLINTEGER as *mut c_void,
                0,
            );

            row_size = mdb_pack_row(&mut *mdb, &mut *ttable, row_buffer.as_mut_ptr(), 18, fields.as_mut_ptr());
            mdb_add_row_to_pg(&mut *mdb, &mut *ttable, row_buffer.as_mut_ptr(), row_size);
            (*ttable).num_rows += 1;
        }
        mdb_free_tabledef(table);
    }
    (*sql).cur_table = NonNull::new(ttable);

    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLGetConnectOption(SQLHDBC hdbc, SQLUSMALLINT fOption, SQLPOINTER pvParam);
pub unsafe fn SQLGetConnectOption(
    hdbc: SQLHDBC,
    fOption: SQLUSMALLINT,
    pvParam: SQLPOINTER,
) -> SQLRETURN {
    TRACE!("SQLGetConnectOption");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLGetData(SQLHSTMT hstmt, SQLUSMALLINT icol, SQLSMALLINT fCType, SQLPOINTER rgbValue, SQLLEN cbValueMax, SQLLEN *pcbValue);
pub unsafe fn SQLGetData(
    hstmt: SQLHSTMT,
    icol: SQLUSMALLINT,
    fCType: SQLSMALLINT,
    rgbValue: SQLPOINTER,
    cbValueMax: SQLLEN,
    pcbValue: *mut SQLLEN,
) -> SQLRETURN {
    TRACE!("SQLGetData");
    let stmt: *mut _hstmt = hstmt as *mut _hstmt;
    let sql: *mut MdbSQL = (*stmt).sql;
    let Some(mdb) = sql_mdb_ptr(sql) else {
        return SQL_ERROR;
    };
    let intValue: i32;
    let mut fCType = fCType;

    let sql_ref: &MdbSQL = &*sql;
    if (icol as i32) < 1 || icol as u32 > sql_ref.num_columns {
        r_strcpy((*stmt).sqlState.as_mut_ptr(), c"07009".as_ptr());
        return SQL_ERROR;
    }

    let sqlcol: &MdbSQLColumn = &*sql_ref.columns[(icol - 1) as usize];
    let Some(table) = sql_ref.cur_table.map(NonNull::as_ptr) else {
        return SQL_ERROR;
    };
    let table_ref: &MdbTableDef = &*table;
    let mut col: *mut MdbColumn = std::ptr::null_mut();
    let mut i: i32 = 0;
    while (i as u32) < table_ref.num_cols {
        col = mdb_column(&table_ref.columns, i as usize);
        if bytes_eq_cstr_ignore_ascii_case(sqlcol.name_bytes(), (*col).name().as_ptr()) {
            break;
        }
        i += 1;
    }
    if i as u32 == table_ref.num_cols {
        return SQL_ERROR;
    }

    if icol as i32 != (*stmt).icol {
        (*stmt).icol = icol as i32;
        (*stmt).pos = 0;
    }

    if rgbValue.is_null() {
        r_strcpy((*stmt).sqlState.as_mut_ptr(), c"HY009".as_ptr());
        return SQL_ERROR;
    }

    if (*col).col_type == MDB_BOOL {
        // bool cannot be null
        if fCType == SQL_C_CHAR {
            *(rgbValue as *mut SQLCHAR).add(0) = if (*col).cur_value_len != 0 {
                b'0'
            } else {
                b'1'
            };
            *(rgbValue as *mut SQLCHAR).add(1) = b'\0';
            if !pcbValue.is_null() {
                *pcbValue = std::mem::size_of::<SQLCHAR>() as SQLLEN;
            }
        } else if fCType == SQL_C_WCHAR {
            *(rgbValue as *mut SQLWCHAR).add(0) = if (*col).cur_value_len != 0 {
                b'0' as SQLWCHAR
            } else {
                b'1' as SQLWCHAR
            };
            *(rgbValue as *mut SQLWCHAR).add(1) = b'\0' as SQLWCHAR;
            if !pcbValue.is_null() {
                *pcbValue = std::mem::size_of::<SQLWCHAR>() as SQLLEN;
            }
        } else {
            *(rgbValue as *mut BOOL) = if (*col).cur_value_len != 0 { 0 } else { 1 };
            if !pcbValue.is_null() {
                *pcbValue = 1;
            }
        }
        return SQL_SUCCESS;
    }
    if (*col).cur_value_len == 0 {
        /* When NULL data is retrieved, non-null pcbValue is
        required */
        if pcbValue.is_null() {
            r_strcpy((*stmt).sqlState.as_mut_ptr(), c"22002".as_ptr());
            return SQL_ERROR;
        }
        *pcbValue = SQL_NULL_DATA;
        return SQL_SUCCESS;
    }

    if fCType == SQL_ARD_TYPE {
        // Get _sql_bind_info
        let mut cur = (*stmt).bind_head;
        let mut found = false;
        while !cur.is_null() {
            if (*cur).column_number == icol as i32 {
                fCType = (*cur).column_bindtype as SQLSMALLINT;
                found = true;
                break;
            }
            cur = (*cur).next;
        }
        if !found {
            r_strcpy((*stmt).sqlState.as_mut_ptr(), c"07009".as_ptr());
            return SQL_ERROR;
        }
    }
    // found_bound_type:
    if fCType == SQL_C_DEFAULT {
        fCType = _odbc_get_client_type(&*col);
    }
    if fCType == SQL_C_CHAR || fCType == SQL_C_WCHAR {
        return get_data_to_c_char(
            hstmt, stmt, mdb, col, fCType, rgbValue, cbValueMax, pcbValue,
        );
    }
    match (*col).col_type {
        MDB_BYTE | MDB_INT | MDB_LONGINT => {
            intValue = match (*col).col_type {
                MDB_BYTE => mdb_get_byte(&(*mdb).pg_buf, (*col).cur_value_start) as i32,
                MDB_INT => mdb_get_int16(&(*mdb).pg_buf, (*col).cur_value_start) as i32,
                _ /* MDB_LONGINT */ => mdb_get_int32(&(*mdb).pg_buf, (*col).cur_value_start) as i32,
            };
            // to_integer_type:
            match fCType {
                SQL_C_UTINYINT => {
                    if intValue < 0 || intValue > u8::MAX as i32 {
                        r_strcpy((*stmt).sqlState.as_mut_ptr(), c"22003".as_ptr()); // Numeric value out of range
                        return SQL_ERROR;
                    }
                    *(rgbValue as *mut SQLCHAR) = intValue as SQLCHAR;
                    if !pcbValue.is_null() {
                        *pcbValue = std::mem::size_of::<SQLCHAR>() as SQLLEN;
                    }
                }
                SQL_C_TINYINT | SQL_C_STINYINT => {
                    if intValue < i8::MIN as i32 || intValue > i8::MAX as i32 {
                        r_strcpy((*stmt).sqlState.as_mut_ptr(), c"22003".as_ptr()); // Numeric value out of range
                        return SQL_ERROR;
                    }
                    *(rgbValue as *mut SQLSCHAR) = intValue as SQLSCHAR;
                    if !pcbValue.is_null() {
                        *pcbValue = std::mem::size_of::<SQLSCHAR>() as SQLLEN;
                    }
                }
                SQL_C_USHORT | SQL_C_SHORT => {
                    if intValue < 0 || intValue > u16::MAX as i32 {
                        r_strcpy((*stmt).sqlState.as_mut_ptr(), c"22003".as_ptr()); // Numeric value out of range
                        return SQL_ERROR;
                    }
                    *(rgbValue as *mut SQLSMALLINT) = intValue as SQLSMALLINT;
                    if !pcbValue.is_null() {
                        *pcbValue = std::mem::size_of::<SQLSMALLINT>() as SQLLEN;
                    }
                }
                SQL_C_SSHORT => {
                    if intValue < i16::MIN as i32 || intValue > i16::MAX as i32 {
                        r_strcpy((*stmt).sqlState.as_mut_ptr(), c"22003".as_ptr()); // Numeric value out of range
                        return SQL_ERROR;
                    }
                    *(rgbValue as *mut SQLSMALLINT) = intValue as SQLSMALLINT;
                    if !pcbValue.is_null() {
                        *pcbValue = std::mem::size_of::<SQLSMALLINT>() as SQLLEN;
                    }
                }
                SQL_C_ULONG => {
                    // (intValue<0 || intValue>UINT_MAX) - intValue is int so >UINT_MAX impossible
                    if intValue < 0 {
                        r_strcpy((*stmt).sqlState.as_mut_ptr(), c"22003".as_ptr()); // Numeric value out of range
                        return SQL_ERROR;
                    }
                    *(rgbValue as *mut SQLUINTEGER) = intValue as SQLUINTEGER;
                    if !pcbValue.is_null() {
                        *pcbValue = std::mem::size_of::<SQLINTEGER>() as SQLLEN;
                    }
                }
                SQL_C_LONG | SQL_C_SLONG => {
                    // intValue is already int so within INT range
                    *(rgbValue as *mut SQLINTEGER) = intValue;
                    if !pcbValue.is_null() {
                        *pcbValue = std::mem::size_of::<SQLINTEGER>() as SQLLEN;
                    }
                }
                _ => {
                    r_strcpy((*stmt).sqlState.as_mut_ptr(), c"HYC00".as_ptr()); // Not implemented
                    return SQL_ERROR;
                }
            }
        }
        // case MDB_MONEY: TODO
        MDB_FLOAT => {
            match fCType {
                SQL_C_FLOAT => {
                    *(rgbValue as *mut f32) = mdb_get_single(
                        &(*mdb).pg_buf,
                        (*col).cur_value_start,
                    );
                    if !pcbValue.is_null() {
                        *pcbValue = std::mem::size_of::<f32>() as SQLLEN;
                    }
                }
                SQL_C_DOUBLE => {
                    *(rgbValue as *mut f64) = mdb_get_single(
                        &(*mdb).pg_buf,
                        (*col).cur_value_start,
                    ) as f64;
                    if !pcbValue.is_null() {
                        *pcbValue = std::mem::size_of::<f64>() as SQLLEN;
                    }
                }
                SQL_C_CHAR
                | SQL_C_WCHAR
                | SQL_C_STINYINT
                | SQL_C_UTINYINT
                | SQL_C_TINYINT
                | SQL_C_SBIGINT
                | SQL_C_UBIGINT
                | SQL_C_SSHORT
                | SQL_C_USHORT
                | SQL_C_SHORT
                | SQL_C_SLONG
                | SQL_C_ULONG
                | SQL_C_LONG
                | SQL_C_NUMERIC
                | SQL_C_BIT
                | SQL_C_BINARY
                | SQL_C_INTERVAL_YEAR_TO_MONTH
                | SQL_C_INTERVAL_DAY_TO_HOUR
                | SQL_C_INTERVAL_DAY_TO_MINUTE
                | SQL_C_INTERVAL_DAY_TO_SECOND
                | SQL_C_INTERVAL_HOUR_TO_MINUTE
                | SQL_C_INTERVAL_HOUR_TO_SECOND => {
                    r_strcpy((*stmt).sqlState.as_mut_ptr(), c"HYC00".as_ptr()); // Not implemented
                    return SQL_ERROR;
                }
                _ => {
                    r_strcpy((*stmt).sqlState.as_mut_ptr(), c"07006".as_ptr()); // Not allowed
                    return SQL_ERROR;
                }
            }
        }
        MDB_DOUBLE => {
            match fCType {
                SQL_C_DOUBLE => {
                    *(rgbValue as *mut f64) = mdb_get_double(
                        &(*mdb).pg_buf,
                        (*col).cur_value_start,
                    );
                    if !pcbValue.is_null() {
                        *pcbValue = std::mem::size_of::<f64>() as SQLLEN;
                    }
                }
                SQL_C_CHAR
                | SQL_C_WCHAR
                | SQL_C_STINYINT
                | SQL_C_UTINYINT
                | SQL_C_TINYINT
                | SQL_C_SBIGINT
                | SQL_C_UBIGINT
                | SQL_C_SSHORT
                | SQL_C_USHORT
                | SQL_C_SHORT
                | SQL_C_SLONG
                | SQL_C_ULONG
                | SQL_C_LONG
                | SQL_C_NUMERIC
                | SQL_C_FLOAT
                | SQL_C_BIT
                | SQL_C_BINARY
                | SQL_C_INTERVAL_YEAR_TO_MONTH
                | SQL_C_INTERVAL_DAY_TO_HOUR
                | SQL_C_INTERVAL_DAY_TO_MINUTE
                | SQL_C_INTERVAL_DAY_TO_SECOND
                | SQL_C_INTERVAL_HOUR_TO_MINUTE
                | SQL_C_INTERVAL_HOUR_TO_SECOND => {
                    r_strcpy((*stmt).sqlState.as_mut_ptr(), c"HYC00".as_ptr()); // Not implemented
                    return SQL_ERROR;
                }
                _ => {
                    r_strcpy((*stmt).sqlState.as_mut_ptr(), c"07006".as_ptr()); // Not allowed
                    return SQL_ERROR;
                }
            }
        }
        // #if ODBCVER >= 0x0300 -- returns text if old odbc
        MDB_DATETIME => {
            let mut tmp_t: Tm = Tm::default();
            mdb_date_to_tm(
                mdb_get_double(
                    &(*mdb).pg_buf,
                    (*col).cur_value_start,
                ),
                &mut tmp_t,
            );

            if mdb_col_is_shortdate(&*col) != 0 {
                let sql_dt = DATE_STRUCT {
                    year: (tmp_t.tm_year + 1900) as SQLSMALLINT,
                    month: (tmp_t.tm_mon + 1) as SQLUSMALLINT,
                    day: tmp_t.tm_mday as SQLUSMALLINT,
                };
                *(rgbValue as *mut DATE_STRUCT) = sql_dt;
                if !pcbValue.is_null() {
                    *pcbValue = std::mem::size_of::<DATE_STRUCT>() as SQLLEN;
                }
            } else {
                let sql_ts = TIMESTAMP_STRUCT {
                    year: (tmp_t.tm_year + 1900) as SQLSMALLINT,
                    month: (tmp_t.tm_mon + 1) as SQLUSMALLINT,
                    day: tmp_t.tm_mday as SQLUSMALLINT,
                    hour: tmp_t.tm_hour as SQLUSMALLINT,
                    minute: tmp_t.tm_min as SQLUSMALLINT,
                    second: tmp_t.tm_sec as SQLUSMALLINT,
                    fraction: 0,
                };

                *(rgbValue as *mut TIMESTAMP_STRUCT) = sql_ts;
                if !pcbValue.is_null() {
                    *pcbValue = std::mem::size_of::<TIMESTAMP_STRUCT>() as SQLLEN;
                }
            }
        }
        MDB_OLE => {
            if cbValueMax < 0 {
                r_strcpy((*stmt).sqlState.as_mut_ptr(), c"HY090".as_ptr()); // Invalid string or buffer length
                return SQL_ERROR;
            }
            if (*stmt).pos == 0 {
                let ole = mdb_ole_read_full(&mut *mdb, &mut *col);
                set_ole_buf(stmt, ole);
            }
            if (*stmt).pos as usize >= (*stmt).ole_len {
                return SQL_NO_DATA;
            }
            if !pcbValue.is_null() {
                *pcbValue = ((*stmt).ole_len - (*stmt).pos as usize) as SQLLEN;
            }
            if cbValueMax == 0 {
                return SQL_SUCCESS_WITH_INFO;
            }
            /* if the column type is OLE, then we don't add terminators
            see https://docs.microsoft.com/en-us/sql/odbc/reference/syntax/sqlgetdata-function?view=sql-server-ver15
            and https://www.ibm.com/support/knowledgecenter/SSEPEK_11.0.0/odbc/src/tpc/db2z_fngetdata.html

            "The buffer that the rgbValue argument specifies contains nul-terminated values, unless you retrieve
            binary data, or the SQL data type of the column is graphic (DBCS) and the C buffer type is SQL_C_CHAR."
            */
            let total_size_remaining = (*stmt).ole_len as i32 - (*stmt).pos;
            let parts_remain = (cbValueMax as i32) < total_size_remaining;
            let size_to_read_this_part = if parts_remain {
                cbValueMax as i32
            } else {
                total_size_remaining
            };
            std::ptr::copy_nonoverlapping(
                (*stmt).ole_str.add((*stmt).pos as usize) as *const u8,
                rgbValue as *mut u8,
                size_to_read_this_part as usize,
            );

            if parts_remain {
                (*stmt).pos += cbValueMax as i32;
                r_strcpy((*stmt).sqlState.as_mut_ptr(), c"01004".as_ptr()); // truncated
                return SQL_SUCCESS_WITH_INFO;
            }
            (*stmt).pos = (*stmt).ole_len as i32;
            free_ole_buf(stmt);
        }
        _ => {
            /* FIXME here we assume fCType == SQL_C_CHAR || fCType == SQL_C_WCHAR */
            // to_c_char:
            return get_data_to_c_char(
                hstmt, stmt, mdb, col, fCType, rgbValue, cbValueMax, pcbValue,
            );
        }
    }
    SQL_SUCCESS
}

/// Helper implementing the `to_c_char:` label block of SQLGetData.
unsafe fn get_data_to_c_char(
    hstmt: SQLHSTMT,
    stmt: *mut _hstmt,
    mdb: *mut MdbHandle,
    col: *mut MdbColumn,
    fCType: SQLSMALLINT,
    rgbValue: SQLPOINTER,
    cbValueMax: SQLLEN,
    pcbValue: *mut SQLLEN,
) -> SQLRETURN {
    if cbValueMax < 0 {
        r_strcpy((*stmt).sqlState.as_mut_ptr(), c"HY090".as_ptr()); // Invalid string or buffer length
        return SQL_ERROR;
    }
    // `None` outside the SQL_C_WCHAR branch; `Some` selects the wide copy path.
    let mut wstr: Option<NonNull<SQLWCHAR>> = None;
    // Core value-formatters now return owned bytes; build a Rust-owned,
    // NUL-terminated buffer for the C-shaped ODBC code below.
    let v: Vec<u8> = if (*col).col_type == MDB_NUMERIC {
        mdb_numeric_to_string(
            &*mdb,
            (*col).cur_value_start,
            (*col).col_scale,
            (*col).col_prec,
        )
    } else {
        {
            let page = (*mdb).pg_buf;
            mdb_col_to_string(
                &mut *mdb,
                &page,
                (*col).cur_value_start,
                (*col).col_type,
                (*col).cur_value_len,
            )
        }
    };
    // Owned NUL-terminated copy backing `str_`; lives until function exit.
    let mut str_buf: Vec<u8> = Vec::with_capacity(v.len() + 1);
    str_buf.extend_from_slice(&v);
    str_buf.push(0);
    let str_: *mut c_char = str_buf.as_mut_ptr() as *mut c_char;
    let mut len: usize = cstr_len(str_);
    let mut charsize: usize = 1;
    // Owned wide buffer backing `wstr` (only used in the SQL_C_WCHAR branch);
    // declared here so it outlives all uses of `wstr`.
    let mut wstr_buf: Vec<SQLWCHAR> = Vec::new();
    if fCType == SQL_C_WCHAR {
        charsize = std::mem::size_of::<SQLWCHAR>();
        wstr_buf = vec![0 as SQLWCHAR; len + 1];
        let wstr_ptr = wstr_buf.as_mut_ptr();
        wstr = NonNull::new(wstr_ptr);
        len = _mdb_odbc_ascii2unicode((*(hstmt as *mut _hstmt)).hdbc, str_, len, wstr_ptr, len + 1);
    }

    if (*stmt).pos as usize >= len {
        return SQL_NO_DATA;
    }
    if !pcbValue.is_null() {
        *pcbValue = ((len - (*stmt).pos as usize) * charsize) as SQLLEN;
    }
    if cbValueMax == 0 {
        return SQL_SUCCESS_WITH_INFO;
    }

    let total_characters_remaining = len as i32 - (*stmt).pos;
    let parts_remain = (cbValueMax as i32) / charsize as i32 - 1 < total_characters_remaining;
    let characters_to_read_this_part = if parts_remain {
        (cbValueMax as i32) / charsize as i32 - 1
    } else {
        total_characters_remaining
    };

    if let Some(wstr) = wstr {
        std::ptr::copy_nonoverlapping(
            wstr.as_ptr().add((*stmt).pos as usize) as *const u8,
            rgbValue as *mut u8,
            characters_to_read_this_part as usize * std::mem::size_of::<SQLWCHAR>(),
        );
        *(rgbValue as *mut SQLWCHAR).add(characters_to_read_this_part as usize) = b'\0' as SQLWCHAR;
    } else {
        std::ptr::copy_nonoverlapping(
            str_.add((*stmt).pos as usize) as *const u8,
            rgbValue as *mut u8,
            characters_to_read_this_part as usize,
        );
        *(rgbValue as *mut SQLCHAR).add(characters_to_read_this_part as usize) = b'\0';
    }

    // `str_buf` / `wstr_buf` own the buffers; the raw `str_`/`wstr` aliases are
    // no longer used past this point. Explicitly drop the owners (they would
    // otherwise drop at function exit) to mirror the original free site.
    drop(str_buf);
    drop(wstr_buf);

    if parts_remain {
        (*stmt).pos += characters_to_read_this_part;
        r_strcpy((*stmt).sqlState.as_mut_ptr(), c"01004".as_ptr()); // truncated
        return SQL_SUCCESS_WITH_INFO;
    }
    (*stmt).pos = len as i32;
    SQL_SUCCESS
}

/// static void _set_func_exists(SQLUSMALLINT *pfExists, SQLUSMALLINT fFunction);
unsafe fn _set_func_exists(pfExists: *mut SQLUSMALLINT, fFunction: SQLUSMALLINT) {
    let mod_: *mut SQLUSMALLINT;
    mod_ = pfExists.add((fFunction >> 4) as usize);
    *mod_ |= (1u16 << (fFunction & 0x0f)) as SQLUSMALLINT;
}

/// SQLRETURN SQL_API SQLGetFunctions(SQLHDBC hdbc, SQLUSMALLINT fFunction, SQLUSMALLINT *pfExists);
pub unsafe fn SQLGetFunctions(
    hdbc: SQLHDBC,
    fFunction: SQLUSMALLINT,
    pfExists: *mut SQLUSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLGetFunctions");
    match fFunction {
        SQL_API_ODBC3_ALL_FUNCTIONS => {
            std::ptr::write_bytes(pfExists as *mut u8, 0, SQL_API_ODBC3_ALL_FUNCTIONS_SIZE);
            _set_func_exists(pfExists, SQL_API_SQLALLOCCONNECT);
            _set_func_exists(pfExists, SQL_API_SQLALLOCENV);
            _set_func_exists(pfExists, SQL_API_SQLALLOCHANDLE);
            _set_func_exists(pfExists, SQL_API_SQLALLOCSTMT);
            _set_func_exists(pfExists, SQL_API_SQLBINDCOL);
            _set_func_exists(pfExists, SQL_API_SQLBINDPARAMETER);
            _set_func_exists(pfExists, SQL_API_SQLCANCEL);
            //_set_func_exists(pfExists,SQL_API_SQLCLOSECURSOR);
            _set_func_exists(pfExists, SQL_API_SQLCOLATTRIBUTE);
            _set_func_exists(pfExists, SQL_API_SQLCOLUMNS);
            _set_func_exists(pfExists, SQL_API_SQLCONNECT);
            //_set_func_exists(pfExists,SQL_API_SQLCOPYDESC);
            _set_func_exists(pfExists, SQL_API_SQLDATASOURCES);
            _set_func_exists(pfExists, SQL_API_SQLDESCRIBECOL);
            _set_func_exists(pfExists, SQL_API_SQLDISCONNECT);
            //_set_func_exists(pfExists,SQL_API_SQLENDTRAN);
            _set_func_exists(pfExists, SQL_API_SQLERROR);
            _set_func_exists(pfExists, SQL_API_SQLEXECDIRECT);
            _set_func_exists(pfExists, SQL_API_SQLEXECUTE);
            _set_func_exists(pfExists, SQL_API_SQLFETCH);
            //_set_func_exists(pfExists,SQL_API_SQLFETCHSCROLL);
            _set_func_exists(pfExists, SQL_API_SQLFREECONNECT);
            _set_func_exists(pfExists, SQL_API_SQLFREEENV);
            _set_func_exists(pfExists, SQL_API_SQLFREEHANDLE);
            _set_func_exists(pfExists, SQL_API_SQLFREESTMT);
            //_set_func_exists(pfExists,SQL_API_SQLGETCONNECTATTR);
            _set_func_exists(pfExists, SQL_API_SQLGETCONNECTOPTION);
            _set_func_exists(pfExists, SQL_API_SQLGETCURSORNAME);
            _set_func_exists(pfExists, SQL_API_SQLGETDATA);
            //_set_func_exists(pfExists,SQL_API_SQLGETDESCFIELD);
            //_set_func_exists(pfExists,SQL_API_SQLGETDESCREC);
            //_set_func_exists(pfExists,SQL_API_SQLGETDIAGFIELD);
            //_set_func_exists(pfExists,SQL_API_SQLGETDIAGREC);
            //_set_func_exists(pfExists,SQL_API_SQLGETENVATTR);
            _set_func_exists(pfExists, SQL_API_SQLGETFUNCTIONS);
            _set_func_exists(pfExists, SQL_API_SQLGETINFO);
            _set_func_exists(pfExists, SQL_API_SQLGETSTMTATTR);
            _set_func_exists(pfExists, SQL_API_SQLGETSTMTOPTION);
            _set_func_exists(pfExists, SQL_API_SQLGETTYPEINFO);
            _set_func_exists(pfExists, SQL_API_SQLNUMRESULTCOLS);
            _set_func_exists(pfExists, SQL_API_SQLPARAMDATA);
            _set_func_exists(pfExists, SQL_API_SQLPREPARE);
            _set_func_exists(pfExists, SQL_API_SQLPUTDATA);
            _set_func_exists(pfExists, SQL_API_SQLROWCOUNT);
            //_set_func_exists(pfExists,SQL_API_SQLSETCONNECTATTR);
            _set_func_exists(pfExists, SQL_API_SQLSETCONNECTOPTION);
            _set_func_exists(pfExists, SQL_API_SQLSETCURSORNAME);
            //_set_func_exists(pfExists,SQL_API_SQLSETDESCFIELD);
            //_set_func_exists(pfExists,SQL_API_SQLSETDESCREC);
            _set_func_exists(pfExists, SQL_API_SQLSETENVATTR);
            _set_func_exists(pfExists, SQL_API_SQLSETPARAM);
            //_set_func_exists(pfExists,SQL_API_SQLSETSTMTATTR);
            _set_func_exists(pfExists, SQL_API_SQLSETSTMTOPTION);
            _set_func_exists(pfExists, SQL_API_SQLSPECIALCOLUMNS);
            _set_func_exists(pfExists, SQL_API_SQLSTATISTICS);
            _set_func_exists(pfExists, SQL_API_SQLTABLES);
            _set_func_exists(pfExists, SQL_API_SQLTRANSACT);
        }
        SQL_API_ALL_FUNCTIONS => {
            std::ptr::write_bytes(pfExists as *mut u8, 0, 100); // 100 by spec
            _set_func_exists(pfExists, SQL_API_SQLALLOCCONNECT);
            _set_func_exists(pfExists, SQL_API_SQLALLOCENV);
            _set_func_exists(pfExists, SQL_API_SQLALLOCSTMT);
            _set_func_exists(pfExists, SQL_API_SQLBINDCOL);
            _set_func_exists(pfExists, SQL_API_SQLCANCEL);
            _set_func_exists(pfExists, SQL_API_SQLCOLATTRIBUTE);
            _set_func_exists(pfExists, SQL_API_SQLCOLUMNS);
            _set_func_exists(pfExists, SQL_API_SQLCONNECT);
            _set_func_exists(pfExists, SQL_API_SQLDATASOURCES);
            _set_func_exists(pfExists, SQL_API_SQLDESCRIBECOL);
            _set_func_exists(pfExists, SQL_API_SQLDISCONNECT);
            _set_func_exists(pfExists, SQL_API_SQLERROR);
            _set_func_exists(pfExists, SQL_API_SQLEXECDIRECT);
            _set_func_exists(pfExists, SQL_API_SQLEXECUTE);
            _set_func_exists(pfExists, SQL_API_SQLFETCH);
            _set_func_exists(pfExists, SQL_API_SQLFREECONNECT);
            _set_func_exists(pfExists, SQL_API_SQLFREEENV);
            _set_func_exists(pfExists, SQL_API_SQLFREEHANDLE);
            _set_func_exists(pfExists, SQL_API_SQLFREESTMT);
            _set_func_exists(pfExists, SQL_API_SQLGETCONNECTOPTION);
            _set_func_exists(pfExists, SQL_API_SQLGETCURSORNAME);
            _set_func_exists(pfExists, SQL_API_SQLGETDATA);
            _set_func_exists(pfExists, SQL_API_SQLGETFUNCTIONS);
            _set_func_exists(pfExists, SQL_API_SQLGETINFO);
            _set_func_exists(pfExists, SQL_API_SQLGETSTMTATTR);
            _set_func_exists(pfExists, SQL_API_SQLGETSTMTOPTION);
            _set_func_exists(pfExists, SQL_API_SQLGETTYPEINFO);
            _set_func_exists(pfExists, SQL_API_SQLNUMRESULTCOLS);
            _set_func_exists(pfExists, SQL_API_SQLPARAMDATA);
            _set_func_exists(pfExists, SQL_API_SQLPREPARE);
            _set_func_exists(pfExists, SQL_API_SQLPUTDATA);
            _set_func_exists(pfExists, SQL_API_SQLROWCOUNT);
            _set_func_exists(pfExists, SQL_API_SQLSETCONNECTOPTION);
            _set_func_exists(pfExists, SQL_API_SQLSETCURSORNAME);
            _set_func_exists(pfExists, SQL_API_SQLSETENVATTR);
            _set_func_exists(pfExists, SQL_API_SQLSETPARAM);
            _set_func_exists(pfExists, SQL_API_SQLSETSTMTOPTION);
            _set_func_exists(pfExists, SQL_API_SQLSPECIALCOLUMNS);
            _set_func_exists(pfExists, SQL_API_SQLSTATISTICS);
            _set_func_exists(pfExists, SQL_API_SQLTABLES);
            _set_func_exists(pfExists, SQL_API_SQLTRANSACT);
        }

        SQL_API_SQLALLOCCONNECT
        | SQL_API_SQLALLOCENV
        | SQL_API_SQLALLOCSTMT
        | SQL_API_SQLBINDCOL
        | SQL_API_SQLCANCEL
        | SQL_API_SQLCOLATTRIBUTE
        | SQL_API_SQLCOLUMNS
        | SQL_API_SQLCONNECT
        | SQL_API_SQLDATASOURCES
        | SQL_API_SQLDESCRIBECOL
        | SQL_API_SQLDISCONNECT
        | SQL_API_SQLERROR
        | SQL_API_SQLEXECDIRECT
        | SQL_API_SQLEXECUTE
        | SQL_API_SQLFETCH
        | SQL_API_SQLFREECONNECT
        | SQL_API_SQLFREEENV
        | SQL_API_SQLFREEHANDLE
        | SQL_API_SQLFREESTMT
        | SQL_API_SQLGETCONNECTOPTION
        | SQL_API_SQLGETCURSORNAME
        | SQL_API_SQLGETDATA
        | SQL_API_SQLGETFUNCTIONS
        | SQL_API_SQLGETINFO
        | SQL_API_SQLGETSTMTATTR
        | SQL_API_SQLGETSTMTOPTION
        | SQL_API_SQLGETTYPEINFO
        | SQL_API_SQLNUMRESULTCOLS
        | SQL_API_SQLPARAMDATA
        | SQL_API_SQLPREPARE
        | SQL_API_SQLPUTDATA
        | SQL_API_SQLROWCOUNT
        | SQL_API_SQLSETCONNECTOPTION
        | SQL_API_SQLSETCURSORNAME
        | SQL_API_SQLSETENVATTR
        | SQL_API_SQLSETPARAM
        | SQL_API_SQLSETSTMTOPTION
        | SQL_API_SQLSPECIALCOLUMNS
        | SQL_API_SQLSTATISTICS
        | SQL_API_SQLTABLES
        | SQL_API_SQLTRANSACT => {
            *pfExists = 1; /* SQL_TRUE */
        }

        _ => {
            *pfExists = 0; /* SQL_FALSE */
        }
    }
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLGetInfo(SQLHDBC hdbc, SQLUSMALLINT fInfoType, SQLPOINTER rgbInfoValue, SQLSMALLINT cbInfoValueMax, SQLSMALLINT *pcbInfoValue);
pub unsafe fn SQLGetInfo(
    hdbc: SQLHDBC,
    fInfoType: SQLUSMALLINT,
    rgbInfoValue: SQLPOINTER,
    cbInfoValueMax: SQLSMALLINT,
    pcbInfoValue: *mut SQLSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLGetInfo");
    match fInfoType {
        SQL_MAX_STATEMENT_LEN => {
            if !rgbInfoValue.is_null() {
                *(rgbInfoValue as *mut SQLUINTEGER) = 65000 as SQLUINTEGER;
            }
            if !pcbInfoValue.is_null() {
                *pcbInfoValue = std::mem::size_of::<SQLUINTEGER>() as SQLSMALLINT;
            }
        }
        SQL_SCHEMA_USAGE => {
            if !rgbInfoValue.is_null() {
                *(rgbInfoValue as *mut SQLSMALLINT) = 0 as SQLSMALLINT;
            }
            if !pcbInfoValue.is_null() {
                *pcbInfoValue = std::mem::size_of::<SQLSMALLINT>() as SQLSMALLINT;
            }
        }
        SQL_CATALOG_NAME_SEPARATOR => {
            if !rgbInfoValue.is_null() {
                *(rgbInfoValue as *mut u8) = b'.';
            }
            if !pcbInfoValue.is_null() {
                *pcbInfoValue = 1;
            }
        }
        SQL_CATALOG_LOCATION => {
            if !rgbInfoValue.is_null() {
                *(rgbInfoValue as *mut SQLSMALLINT) = 1 as SQLSMALLINT;
            }
            if !pcbInfoValue.is_null() {
                *pcbInfoValue = std::mem::size_of::<SQLSMALLINT>() as SQLSMALLINT;
            }
        }
        SQL_IDENTIFIER_QUOTE_CHAR => {
            if !rgbInfoValue.is_null() {
                *(rgbInfoValue as *mut u8) = b'"';
            }
            if !pcbInfoValue.is_null() {
                *pcbInfoValue = 1;
            }
        }
        SQL_DBMS_NAME => {
            if !rgbInfoValue.is_null() {
                r_snprintf_s(
                    rgbInfoValue as *mut c_char,
                    cbInfoValueMax as usize,
                    c"MDBTOOLS".as_ptr(),
                );
            }
            if !pcbInfoValue.is_null() {
                *pcbInfoValue = b"MDBTOOLS\0".len() as SQLSMALLINT;
            }
        }
        SQL_DBMS_VER => {
            if !rgbInfoValue.is_null() {
                r_snprintf_s(
                    rgbInfoValue as *mut c_char,
                    cbInfoValueMax as usize,
                    VERSION.as_ptr() as *const c_char,
                );
            }
            if !pcbInfoValue.is_null() {
                *pcbInfoValue = VERSION.len() as SQLSMALLINT;
            }
        }
        _ => {
            if !pcbInfoValue.is_null() {
                *pcbInfoValue = 0;
            }
            r_strcpy(
                (*(hdbc as *mut _hdbc)).sqlState.as_mut_ptr(),
                c"HYC00".as_ptr(),
            );
            return SQL_ERROR;
        }
    }

    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLGetStmtOption(SQLHSTMT hstmt, SQLUSMALLINT fOption, SQLPOINTER pvParam);
pub unsafe fn SQLGetStmtOption(
    hstmt: SQLHSTMT,
    fOption: SQLUSMALLINT,
    pvParam: SQLPOINTER,
) -> SQLRETURN {
    TRACE!("SQLGetStmtOption");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLGetTypeInfo(SQLHSTMT hstmt, SQLSMALLINT fSqlType);
pub unsafe fn SQLGetTypeInfo(hstmt: SQLHSTMT, fSqlType: SQLSMALLINT) -> SQLRETURN {
    let stmt = hstmt as *mut _hstmt;
    let ttable: *mut MdbTableDef;
    let sql: *mut MdbSQL = (*stmt).sql;
    let Some(mdb) = sql_mdb_ptr(sql) else {
        return SQL_ERROR;
    };
    let mut row_size: i32;
    let mut row_buffer: [u8; MDB_PGSIZE] = [0; MDB_PGSIZE];
    let mut ts0: u32;
    let mut ts3: u32;
    let mut ts4: u32;
    let mut ts5: u32;
    let mut ts12: u32;
    let mut t0: [u8; MDB_BIND_SIZE] = [0; MDB_BIND_SIZE];
    let mut t3: [u8; MDB_BIND_SIZE] = [0; MDB_BIND_SIZE];
    let mut t4: [u8; MDB_BIND_SIZE] = [0; MDB_BIND_SIZE];
    let mut t5: [u8; MDB_BIND_SIZE] = [0; MDB_BIND_SIZE];
    let mut t12: [u8; MDB_BIND_SIZE] = [0; MDB_BIND_SIZE];
    let mut fields: [MdbField; NUM_TYPE_INFO_COLS] = std::array::from_fn(|_| MdbField::default());

    TRACE!("SQLGetTypeInfo");

    ttable = mdb_create_temp_table(&mut *mdb, b"#typeinfo");
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        0,
        c"TYPE_NAME".as_ptr() as *mut c_char,
        MDB_TEXT,
        30,
        false,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        1,
        c"DATA_TYPE".as_ptr() as *mut c_char,
        MDB_INT,
        0,
        true,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        2,
        c"COLUMN_SIZE".as_ptr() as *mut c_char,
        MDB_LONGINT,
        0,
        true,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        3,
        c"LITERAL_PREFIX".as_ptr() as *mut c_char,
        MDB_TEXT,
        30,
        false,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        4,
        c"LITERAL_SUFFIX".as_ptr() as *mut c_char,
        MDB_TEXT,
        30,
        false,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        5,
        c"CREATE_PARAMS".as_ptr() as *mut c_char,
        MDB_TEXT,
        30,
        false,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        6,
        c"NULLABLE".as_ptr() as *mut c_char,
        MDB_INT,
        0,
        true,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        7,
        c"CASE_SENSITIVE".as_ptr() as *mut c_char,
        MDB_INT,
        0,
        true,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        8,
        c"SEARCHABLE".as_ptr() as *mut c_char,
        MDB_INT,
        0,
        true,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        9,
        c"UNSIGNED_ATTRIBUTE".as_ptr() as *mut c_char,
        MDB_INT,
        0,
        true,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        10,
        c"FIXED_PREC_SCALE".as_ptr() as *mut c_char,
        MDB_INT,
        0,
        true,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        11,
        c"AUTO_UNIQUE_VALUE".as_ptr() as *mut c_char,
        MDB_INT,
        0,
        true,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        12,
        c"LOCAL_TYPE_NAME".as_ptr() as *mut c_char,
        MDB_TEXT,
        30,
        false,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        13,
        c"MINIMUM_SCALE".as_ptr() as *mut c_char,
        MDB_INT,
        0,
        true,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        14,
        c"MAXIMUM_SCALE".as_ptr() as *mut c_char,
        MDB_INT,
        0,
        true,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        15,
        c"SQL_DATA_TYPE".as_ptr() as *mut c_char,
        MDB_INT,
        0,
        true,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        16,
        c"SQL_DATETIME_SUB".as_ptr() as *mut c_char,
        MDB_INT,
        0,
        true,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        17,
        c"NUM_PREC_RADIX".as_ptr() as *mut c_char,
        MDB_INT,
        0,
        true,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        18,
        c"INTERVAL_PRECISION".as_ptr() as *mut c_char,
        MDB_INT,
        0,
        true,
    );
    mdb_temp_columns_end(&mut *ttable);

    for i in 0..MAX_TYPE_INFO {
        let ti = &mut type_info[i];
        if fSqlType != 0 && (fSqlType != ti.data_type) {
            continue;
        }

        ts0 = mdb_ascii2unicode(
            &mut *mdb,
            ti.type_name as *mut c_char,
            0,
            t0.as_mut_ptr() as *mut c_char,
            std::mem::size_of_val(&t0),
        ) as u32;
        ts3 = mdb_ascii2unicode(
            &mut *mdb,
            ti.literal_prefix.map_or(std::ptr::null(), |b| b.as_ptr()) as *mut c_char,
            0,
            t3.as_mut_ptr() as *mut c_char,
            std::mem::size_of_val(&t3),
        ) as u32;
        ts4 = mdb_ascii2unicode(
            &mut *mdb,
            ti.literal_suffix.map_or(std::ptr::null(), |b| b.as_ptr()) as *mut c_char,
            0,
            t4.as_mut_ptr() as *mut c_char,
            std::mem::size_of_val(&t4),
        ) as u32;
        ts5 = mdb_ascii2unicode(
            &mut *mdb,
            ti.create_params.map_or(std::ptr::null(), |b| b.as_ptr()) as *mut c_char,
            0,
            t5.as_mut_ptr() as *mut c_char,
            std::mem::size_of_val(&t5),
        ) as u32;
        ts12 = mdb_ascii2unicode(
            &mut *mdb,
            ti.local_type_name.map_or(std::ptr::null(), |b| b.as_ptr()) as *mut c_char,
            0,
            t12.as_mut_ptr() as *mut c_char,
            std::mem::size_of_val(&t12),
        ) as u32;

        FILL_FIELD(&mut fields[0], t0.as_mut_ptr() as *mut c_void, ts0 as i32);
        FILL_FIELD(
            &mut fields[1],
            &mut ti.data_type as *mut SQLSMALLINT as *mut c_void,
            0,
        );
        FILL_FIELD(
            &mut fields[2],
            &mut ti.column_size as *mut SQLINTEGER as *mut c_void,
            0,
        );
        FILL_FIELD(&mut fields[3], t3.as_mut_ptr() as *mut c_void, ts3 as i32);
        FILL_FIELD(&mut fields[4], t4.as_mut_ptr() as *mut c_void, ts4 as i32);
        FILL_FIELD(&mut fields[5], t5.as_mut_ptr() as *mut c_void, ts5 as i32);
        FILL_FIELD(
            &mut fields[6],
            &mut ti.nullable as *mut SQLSMALLINT as *mut c_void,
            0,
        );
        FILL_FIELD(
            &mut fields[7],
            &mut ti.case_sensitive as *mut SQLSMALLINT as *mut c_void,
            0,
        );
        FILL_FIELD(
            &mut fields[8],
            &mut ti.searchable as *mut SQLSMALLINT as *mut c_void,
            0,
        );
        FILL_FIELD(
            &mut fields[9],
            ti.unsigned_attribute
                .map_or(std::ptr::null(), |v| v as *const SQLSMALLINT) as *mut c_void,
            0,
        );
        FILL_FIELD(
            &mut fields[10],
            &mut ti.fixed_prec_scale as *mut SQLSMALLINT as *mut c_void,
            0,
        );
        FILL_FIELD(
            &mut fields[11],
            &mut ti.auto_unique_value as *mut SQLSMALLINT as *mut c_void,
            0,
        );
        FILL_FIELD(
            &mut fields[12],
            t12.as_mut_ptr() as *mut c_void,
            ts12 as i32,
        );
        FILL_FIELD(
            &mut fields[13],
            &mut ti.minimum_scale as *mut SQLSMALLINT as *mut c_void,
            0,
        );
        FILL_FIELD(
            &mut fields[14],
            &mut ti.maximum_scale as *mut SQLSMALLINT as *mut c_void,
            0,
        );
        FILL_FIELD(
            &mut fields[15],
            &mut ti.sql_data_type as *mut SQLSMALLINT as *mut c_void,
            0,
        );
        FILL_FIELD(
            &mut fields[16],
            ti.sql_datetime_sub
                .map_or(std::ptr::null(), |v| v as *const SQLSMALLINT) as *mut c_void,
            0,
        );
        FILL_FIELD(
            &mut fields[17],
            ti.num_prec_radix
                .map_or(std::ptr::null(), |v| v as *const SQLSMALLINT) as *mut c_void,
            0,
        );
        FILL_FIELD(
            &mut fields[18],
            ti.interval_precision
                .map_or(std::ptr::null(), |v| v as *const SQLSMALLINT) as *mut c_void,
            0,
        );

        row_size = mdb_pack_row(
            &mut *mdb,
            &mut *ttable,
            row_buffer.as_mut_ptr(),
            NUM_TYPE_INFO_COLS as u32,
            fields.as_mut_ptr(),
        );
        mdb_add_row_to_pg(&mut *mdb, &mut *ttable, row_buffer.as_mut_ptr(), row_size);
        (*ttable).num_rows += 1;
    }
    (*sql).cur_table = NonNull::new(ttable);

    /* return SQLExecute(hstmt); */
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLParamData(SQLHSTMT hstmt, SQLPOINTER *prgbValue);
pub unsafe fn SQLParamData(hstmt: SQLHSTMT, prgbValue: *mut SQLPOINTER) -> SQLRETURN {
    TRACE!("SQLParamData");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLPutData(SQLHSTMT hstmt, SQLPOINTER rgbValue, SQLLEN cbValue);
pub unsafe fn SQLPutData(hstmt: SQLHSTMT, rgbValue: SQLPOINTER, cbValue: SQLLEN) -> SQLRETURN {
    TRACE!("SQLPutData");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLSetConnectOption(SQLHDBC hdbc, SQLUSMALLINT fOption, SQLULEN vParam);
pub unsafe fn SQLSetConnectOption(
    hdbc: SQLHDBC,
    fOption: SQLUSMALLINT,
    vParam: SQLULEN,
) -> SQLRETURN {
    TRACE!("SQLSetConnectOption");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLSetStmtOption(SQLHSTMT hstmt, SQLUSMALLINT fOption, SQLULEN vParam);
pub unsafe fn SQLSetStmtOption(
    hstmt: SQLHSTMT,
    fOption: SQLUSMALLINT,
    vParam: SQLULEN,
) -> SQLRETURN {
    TRACE!("SQLSetStmtOption");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLSpecialColumns(SQLHSTMT hstmt, SQLUSMALLINT fColType, SQLCHAR *szCatalogName, SQLSMALLINT cbCatalogName, SQLCHAR *szSchemaName, SQLSMALLINT cbSchemaName, SQLCHAR *szTableName, SQLSMALLINT cbTableName, SQLUSMALLINT fScope, SQLUSMALLINT fNullable);
pub unsafe fn SQLSpecialColumns(
    hstmt: SQLHSTMT,
    fColType: SQLUSMALLINT,
    szCatalogName: *mut SQLCHAR,
    cbCatalogName: SQLSMALLINT,
    szSchemaName: *mut SQLCHAR,
    cbSchemaName: SQLSMALLINT,
    szTableName: *mut SQLCHAR,
    cbTableName: SQLSMALLINT,
    fScope: SQLUSMALLINT,
    fNullable: SQLUSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLSpecialColumns");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLStatistics(SQLHSTMT hstmt, SQLCHAR *szCatalogName, SQLSMALLINT cbCatalogName, SQLCHAR *szSchemaName, SQLSMALLINT cbSchemaName, SQLCHAR *szTableName, SQLSMALLINT cbTableName, SQLUSMALLINT fUnique, SQLUSMALLINT fAccuracy);
pub unsafe fn SQLStatistics(
    hstmt: SQLHSTMT,
    szCatalogName: *mut SQLCHAR,
    cbCatalogName: SQLSMALLINT,
    szSchemaName: *mut SQLCHAR,
    cbSchemaName: SQLSMALLINT,
    szTableName: *mut SQLCHAR,
    cbTableName: SQLSMALLINT,
    fUnique: SQLUSMALLINT,
    fAccuracy: SQLUSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLStatistics");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLTables(SQLHSTMT hstmt, SQLCHAR *szCatalogName, SQLSMALLINT cbCatalogName, SQLCHAR *szSchemaName, SQLSMALLINT cbSchemaName, SQLCHAR *szTableName, SQLSMALLINT cbTableName, SQLCHAR *szTableType, SQLSMALLINT cbTableType);
pub unsafe fn SQLTables(
    hstmt: SQLHSTMT,
    szCatalogName: *mut SQLCHAR,
    cbCatalogName: SQLSMALLINT,
    szSchemaName: *mut SQLCHAR,
    cbSchemaName: SQLSMALLINT,
    szTableName: *mut SQLCHAR,
    cbTableName: SQLSMALLINT,
    szTableType: *mut SQLCHAR,
    cbTableType: SQLSMALLINT,
) -> SQLRETURN {
    let stmt = hstmt as *mut _hstmt;
    let sql: *mut MdbSQL = (*stmt).sql;
    let Some(mdb) = sql_mdb_ptr(sql) else {
        return SQL_ERROR;
    };
    let ttable: *mut MdbTableDef;
    let mut fields: [MdbField; 5] = std::array::from_fn(|_| MdbField::default());
    let mut entry: *mut MdbCatalogEntry;
    let mut row_buffer: [u8; MDB_PGSIZE] = [0; MDB_PGSIZE];
    let table_types: [*const c_char; 3] = [
        c"TABLE".as_ptr(),
        c"SYSTEM TABLE".as_ptr(),
        c"VIEW".as_ptr(),
    ];
    let mut row_size: u32;
    let mut ttype: u32;
    let mut ts2: u32;
    let mut ts3: u32;
    let mut t2: [u8; MDB_BIND_SIZE] = [0; MDB_BIND_SIZE];
    let mut t3: [u8; MDB_BIND_SIZE] = [0; MDB_BIND_SIZE];

    TRACE!("SQLTables");

    mdb_read_catalog(&mut *(mdb), MDB_ANY);

    ttable = mdb_create_temp_table(&mut *mdb, b"#tables");
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        0,
        c"TABLE_CAT".as_ptr() as *mut c_char,
        MDB_TEXT,
        128,
        false,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        1,
        c"TABLE_SCHEM".as_ptr() as *mut c_char,
        MDB_TEXT,
        128,
        false,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        2,
        c"TABLE_NAME".as_ptr() as *mut c_char,
        MDB_TEXT,
        128,
        false,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        3,
        c"TABLE_TYPE".as_ptr() as *mut c_char,
        MDB_TEXT,
        128,
        false,
    );
    mdb_sql_add_temp_col(
        &mut *sql,
        &mut *ttable,
        4,
        c"REMARKS".as_ptr() as *mut c_char,
        MDB_TEXT,
        254,
        false,
    );
    mdb_temp_columns_end(&mut *ttable);

    /* TODO: Sort the return list by TYPE, CAT, SCHEM, NAME */
    let num_catalog = (*mdb).num_catalog;
    let catalog = &(*mdb).catalog;
    for i in 0..num_catalog {
        entry = mdb_catalog_entry(catalog, i as usize);
        let entry_ref: &MdbCatalogEntry = &*entry;

        if mdb_is_user_table(&*entry) != 0 {
            ttype = 0;
        } else if mdb_is_system_table(&*entry) != 0 {
            ttype = 1;
        } else if entry_ref.object_type == MDB_QUERY {
            ttype = 2;
        } else {
            continue;
        }

        /* Set all fields to NULL */
        for j in 0..5 {
            FILL_FIELD(&mut fields[j as usize], std::ptr::null_mut(), 0);
        }

        ts2 = mdb_ascii2unicode(
            &mut *mdb,
            entry_ref.name().as_ptr(),
            0,
            t2.as_mut_ptr() as *mut c_char,
            std::mem::size_of_val(&t2),
        ) as u32;
        ts3 = mdb_ascii2unicode(
            &mut *mdb,
            table_types[ttype as usize],
            0,
            t3.as_mut_ptr() as *mut c_char,
            std::mem::size_of_val(&t3),
        ) as u32;

        FILL_FIELD(&mut fields[2], t2.as_mut_ptr() as *mut c_void, ts2 as i32);
        FILL_FIELD(&mut fields[3], t3.as_mut_ptr() as *mut c_void, ts3 as i32);

        row_size = mdb_pack_row(&mut *mdb, &mut *ttable, row_buffer.as_mut_ptr(), 5, fields.as_mut_ptr()) as u32;
        mdb_add_row_to_pg(&mut *mdb, &mut *ttable, row_buffer.as_mut_ptr(), row_size as i32);
        (*ttable).num_rows += 1;
    }
    (*sql).cur_table = NonNull::new(ttable);

    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLDataSources(SQLHENV henv, SQLUSMALLINT fDirection, SQLCHAR *szDSN, SQLSMALLINT cbDSNMax, SQLSMALLINT *pcbDSN, SQLCHAR *szDescription, SQLSMALLINT cbDescriptionMax, SQLSMALLINT *pcbDescription);
pub unsafe fn SQLDataSources(
    henv: SQLHENV,
    fDirection: SQLUSMALLINT,
    szDSN: *mut SQLCHAR,
    cbDSNMax: SQLSMALLINT,
    pcbDSN: *mut SQLSMALLINT,
    szDescription: *mut SQLCHAR,
    cbDescriptionMax: SQLSMALLINT,
    pcbDescription: *mut SQLSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLDataSources");
    SQL_SUCCESS
}

/// static int _odbc_fix_literals(struct _hstmt *stmt);
unsafe fn _odbc_fix_literals(stmt: &mut _hstmt) -> i32 {
    let mut tmp: [u8; 4096] = [0; 4096];
    let mut s: *mut c_char;
    let mut d: *mut u8;
    let mut p: *mut c_char;
    let mut i: i32;
    let mut quoted: i32 = 0;
    let mut find_end: i32 = 0;
    let mut quote_char: c_char = b'\0' as c_char;

    s = stmt.query.as_mut_ptr();
    d = tmp.as_mut_ptr();
    while *s != 0 && d < tmp.as_mut_ptr().add(std::mem::size_of_val(&tmp)) {
        if quoted == 0 && (*s == b'"' as c_char || *s == b'\'' as c_char) {
            quoted = 1;
            quote_char = *s;
        } else if quoted != 0 && *s == quote_char {
            quoted = 0;
        }
        if quoted == 0 && find_end != 0 && *s == b'}' as c_char {
            s = s.add(1); /* ignore the end of tag */
        } else if quoted == 0 && *s == b'{' as c_char {
            p = s;
            i = 0;
            while *p != 0 && *p != b' ' as c_char {
                p = p.add(1);
                i += 1;
            }
            if i > 10 {
                /* garbage */
                *d = *s as u8;
                d = d.add(1);
                s = s.add(1);
            } else {
                /* printf("begin tag %.*s\n", i, s); */
                s = s.add(i as usize);
                find_end = 1;
            }
        } else {
            *d = *s as u8;
            d = d.add(1);
            s = s.add(1);
        }
    }

    let size = std::mem::size_of_val(&stmt.query);
    r_snprintf_precision_s(
        stmt.query.as_mut_ptr(),
        size,
        (d as isize - tmp.as_mut_ptr() as isize) as i32,
        tmp.as_ptr().cast::<c_char>(),
    );

    0
}

/// static int _odbc_get_string_size(int size, SQLCHAR *str);
unsafe fn _odbc_get_string_size(size: i32, str_: *mut SQLCHAR) -> i32 {
    if str_.is_null() {
        return 0;
    }
    if size == SQL_NTS {
        return cstr_len(str_ as *const c_char) as i32;
    } else {
        return size;
    }
}

/// static SQLSMALLINT _odbc_get_client_type(MdbColumn *col);
unsafe fn _odbc_get_client_type(col: &MdbColumn) -> SQLSMALLINT {
    match col.col_type {
        MDB_BOOL => return SQL_BIT,
        MDB_BYTE => return SQL_TINYINT,
        MDB_INT => return SQL_SMALLINT,
        MDB_LONGINT => return SQL_INTEGER,
        MDB_MONEY => return SQL_DECIMAL,
        MDB_FLOAT => return SQL_REAL,
        MDB_DOUBLE => return SQL_DOUBLE,
        MDB_DATETIME => {
            // #if ODBCVER >= 0x0300
            if let Some(format) = mdb_col_get_prop(
                &*(col as *const MdbColumn as *mut MdbColumn),
                b"Format",
            ) {
                if format == b"Short Date" {
                    return SQL_TYPE_DATE;
                }
            }
            return SQL_TYPE_TIMESTAMP;
            // returns text otherwise
        }
        MDB_TEXT | MDB_MEMO => return SQL_VARCHAR,
        MDB_OLE => return SQL_LONGVARBINARY,
        _ => {
            // fprintf(stderr,"Unknown type %d\n",srv_type);
        }
    }
    -1
}

/// static const char * _odbc_get_client_type_name(MdbColumn *col);
unsafe fn _odbc_get_client_type_name(col: &MdbColumn) -> *const c_char {
    match col.col_type {
        MDB_BOOL => return c"BOOL".as_ptr(),
        MDB_BYTE => return c"BYTE".as_ptr(),
        MDB_INT => return c"INT".as_ptr(),
        MDB_LONGINT => return c"LONGINT".as_ptr(),
        MDB_MONEY => return c"MONEY".as_ptr(),
        MDB_FLOAT => return c"FLOAT".as_ptr(),
        MDB_DOUBLE => return c"DOUBLE".as_ptr(),
        MDB_DATETIME => return c"DATETIME".as_ptr(),
        MDB_TEXT => return c"TEXT".as_ptr(),
        MDB_BINARY => return c"BINARY".as_ptr(),
        MDB_MEMO => return c"MEMO".as_ptr(),
        MDB_OLE => return c"OLE".as_ptr(),
        MDB_REPID => return c"REPID".as_ptr(),
        MDB_NUMERIC => return c"NUMERIC".as_ptr(),
        MDB_COMPLEX => return c"COMPLEX".as_ptr(),
        _ => {
            eprintln!(
                "Unknown type for column {}: {}",
                col.name_str(),
                col.col_type
            );
        }
    }
    std::ptr::null()
}
