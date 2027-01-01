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
use std::os::raw::c_char;
use std::ptr::NonNull;

#[path = "statement.rs"]
mod statement;
use crate::libmdb::index::mdb_read_indices;
pub(super) use statement::statement_error;
use statement::{count_params, default_c_type, set_params, state_text};
pub use statement::{SQLGetStmtAttr, SQLSetStmtAttr};
#[path = "metadata.rs"]
mod metadata;
use metadata::*;
#[path = "values.rs"]
mod values;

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
    (*sql).mdb.as_deref_mut().map(|m| m as *mut MdbHandle)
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

/// Bytes of `s` up to (not including) the first NUL — the logical C-string
/// content. Used at `mdb_ascii2unicode` call sites that historically passed
/// `slen = 0` (meaning "use strlen of a NUL-terminated source").
#[inline]
fn cstr_prefix(s: &[u8]) -> &[u8] {
    let n = s.iter().position(|&b| b == 0).unwrap_or(s.len());
    &s[..n]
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

//#define TRACE(x) fprintf(stderr,"Function %s\n", x);
macro_rules! TRACE {
    ($x:expr) => {};
}

/// #define FILL_FIELD(f,v,s) mdb_fill_temp_field(f,v,s,0,0,0,0)
fn FILL_FIELD(f: &mut MdbField, v: &[u8], s: i32) {
    mdb_fill_temp_field(f, v, s, false, false, 0, 0);
}

/// typedef struct { ... } TypeInfo;
#[repr(C)]
pub struct TypeInfo {
    pub type_name: &'static [u8],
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
pub static type_info: [TypeInfo; MAX_TYPE_INFO] = [
    TypeInfo {
        type_name: b"text\0",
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
        type_name: b"memo\0",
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
        type_name: b"ole\0",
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
        type_name: b"text\0",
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
        type_name: b"numeric\0",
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
        type_name: b"numeric\0",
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
        type_name: b"long integer\0",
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
        type_name: b"integer\0",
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
        type_name: b"integer\0",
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
        type_name: b"single\0",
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
        type_name: b"double\0",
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
/// in place of the original variadic `LogHandleError`, which
/// wrote `vsnprintf(dbc->lastError, sizeof(dbc->lastError), format, argp)`.
fn log_handle_error(dbc: &mut _hdbc, msg: &str) {
    write_last_error(&mut dbc.lastError, msg);
}

/// Retain diagnostics for SQLError. Applications choose where to log them.
fn write_last_error(buf: &mut [c_char; 256], msg: &str) {
    let bytes = msg.as_bytes();
    let n = bytes.len().min(buf.len() - 1);
    // Both sides are owned; copy byte-by-byte into the c_char destination
    // (element types differ: c_char vs u8), then NUL-terminate.
    for (d, &s) in buf[..n].iter_mut().zip(bytes) {
        *d = s as c_char;
    }
    buf[n] = 0;
}

/// static SQLRETURN do_connect (SQLHDBC hdbc, char *database);
unsafe fn do_connect(hdbc: SQLHDBC, database: &[u8]) -> SQLRETURN {
    let dbc: &_hdbc = &*(hdbc as *mut _hdbc);
    let sqlconn = dbc.sqlconn;

    if let Some(mdb) = mdb_sql_open(&mut *sqlconn, database) {
        let mdb = mdb.as_ptr();
        // ODBC requires ISO format dates, see
        // https://docs.microsoft.com/en-us/sql/relational-databases/native-client-odbc-date-time/datetime-data-type-conversions-odbc?view=sql-server-ver15
        mdb_set_date_fmt(&mut *mdb, b"%F %H:%M:%S");
        mdb_set_shortdate_fmt(&mut *mdb, b"%F");
        // Match formatting of REPID type values to MS Access ODBC driver
        mdb_set_repid_fmt(&mut *mdb, MdbUuidFormat::MDB_NOBRACES_4_2_2_2_6);
        SQL_SUCCESS
    } else {
        let dbc = &mut *hdbc.cast::<_hdbc>();
        log_handle_error(dbc, "Could not open database");
        r_strcpy(dbc.sqlState.as_mut_ptr(), c"08001".as_ptr());
        SQL_ERROR
    }
}

pub(super) unsafe fn write_wide(out: *mut u16, capacity: usize, value: &[u16]) -> usize {
    if out.is_null() || capacity == 0 {
        return 0;
    }
    let mut n = value.len().min(capacity - 1);
    if n > 0 && n < value.len() && (0xd800..=0xdbff).contains(&value[n - 1]) {
        n -= 1
    }
    for (i, &unit) in value[..n].iter().enumerate() {
        out.add(i).write_unaligned(unit)
    }
    out.add(n).write_unaligned(0);
    n
}

/// size_t _mdb_odbc_ascii2unicode(struct _hdbc* dbc, const char *_in, size_t _in_len, SQLWCHAR *_out, size_t _out_count);
///
/// Originally went UTF-8 -> wchar_t (via mbstowcs in the "C.UTF-8" locale)
/// then downcast each wchar_t to SQLWCHAR (16-bit). Equivalently this is a
/// UTF-8 -> UTF-16 conversion where any non-BMP codepoint is emitted as a
/// surrogate pair (this matches what wcstombs would have produced).
///
/// # Safety
/// Supply readable input bytes (NUL-terminated if length is zero) and writable, disjoint output units.
pub unsafe fn _mdb_odbc_ascii2unicode(
    _dbc: *mut _hdbc,
    _in: *const c_char,
    _in_len: usize,
    _out: *mut SQLWCHAR,
    _out_count: usize,
) -> usize {
    if _in.is_null() {
        return 0;
    }
    let source = if _in_len == 0 {
        c_str_bytes(_in)
    } else {
        cstr_prefix(std::slice::from_raw_parts(_in.cast(), _in_len))
    };
    let units: Vec<u16> = String::from_utf8_lossy(source).encode_utf16().collect();
    write_wide(_out, _out_count, &units);
    units.len()
}

/// SQLRETURN SQL_API SQLDriverConnect(SQLHDBC hdbc, SQLHWND hwnd, SQLCHAR *szConnStrIn, SQLSMALLINT cbConnStrIn, SQLCHAR *szConnStrOut, SQLSMALLINT cbConnStrOutMax, SQLSMALLINT *pcbConnStrOut, SQLUSMALLINT fDriverCompletion);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
/// Inputs with SQL_NTS length must be NUL-terminated.
#[allow(clippy::too_many_arguments)] // Preserve the ODBC signature.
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
    if hdbc.is_null() {
        return SQL_INVALID_HANDLE;
    }
    if cbConnStrOutMax < 0 {
        return SQL_ERROR;
    }
    let Ok(Some(bytes)) = name_arg(szConnStrIn, cbConnStrIn) else {
        return SQL_ERROR;
    };
    let mut input = bytes.to_vec();
    input.push(0);
    let szConnStrIn = input.as_mut_ptr();
    if !szConnStrOut.is_null() && cbConnStrOutMax > 0 {
        *szConnStrOut = 0
    }
    if !pcbConnStrOut.is_null() {
        *pcbConnStrOut = 0
    }
    let params: *mut ConnectParams = {
        let dbc: &mut _hdbc = &mut *(hdbc as *mut _hdbc);
        r_strcpy(dbc.lastError.as_mut_ptr(), c"".as_ptr());
        dbc.params
    };

    if ExtractDSN(params, szConnStrIn as *const c_char).is_some() {
        SetConnectString(params, szConnStrIn as *const c_char);
        let Some(database) = GetConnectParam(params, c"Database".as_ptr()) else {
            log_handle_error(
                &mut *(hdbc as *mut _hdbc),
                "Could not find Database parameter",
            );
            return SQL_ERROR;
        };
        return do_connect(hdbc, &database);
    }
    if let Some(database) = ExtractDBQ(params, szConnStrIn as *const c_char) {
        return do_connect(hdbc, &database);
    }

    log_handle_error(
        &mut *(hdbc as *mut _hdbc),
        "Could not find DSN nor DBQ in connect string",
    );
    SQL_ERROR
}

/// SQLRETURN SQL_API SQLBrowseConnect(SQLHDBC hdbc, SQLCHAR *szConnStrIn, SQLSMALLINT cbConnStrIn, SQLCHAR *szConnStrOut, SQLSMALLINT cbConnStrOutMax, SQLSMALLINT *pcbConnStrOut);
pub fn SQLBrowseConnect(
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
#[allow(clippy::too_many_arguments)] // Preserve the ODBC signature.
pub fn SQLColumnPrivileges(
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
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
pub unsafe fn SQLDescribeParam(
    hstmt: SQLHSTMT,
    ipar: SQLUSMALLINT,
    pfSqlType: *mut SQLSMALLINT,
    pcbParamDef: *mut SQLULEN,
    pibScale: *mut SQLSMALLINT,
    pfNullable: *mut SQLSMALLINT,
) -> SQLRETURN {
    let Some(stmt) = hstmt.cast::<_hstmt>().as_mut() else {
        return SQL_INVALID_HANDLE;
    };
    if ipar == 0 || usize::from(ipar) > count_params(stmt) {
        return statement_error(stmt, "07009", "Invalid parameter number");
    }
    let binding = stmt.params.get(usize::from(ipar) - 1).copied().flatten();
    if !pfSqlType.is_null() {
        *pfSqlType = binding.map_or(SQL_VARCHAR, |p| p.sql_type)
    }
    if !pcbParamDef.is_null() {
        *pcbParamDef = binding.map_or(255, |p| p.column_size)
    }
    if !pibScale.is_null() {
        *pibScale = 0
    }
    if !pfNullable.is_null() {
        *pfNullable = SQL_NULLABLE
    }
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLExtendedFetch(SQLHSTMT hstmt, SQLUSMALLINT fFetchType, SQLLEN irow, SQLULEN *pcrow, SQLUSMALLINT *rgfRowStatus);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
/// Keep bound data and indicators valid until unbound or the statement is dropped.
pub unsafe fn SQLExtendedFetch(
    hstmt: SQLHSTMT,
    fFetchType: SQLUSMALLINT,
    irow: SQLLEN,
    pcrow: *mut SQLULEN,
    rgfRowStatus: *mut SQLUSMALLINT,
) -> SQLRETURN {
    let Some(stmt) = hstmt.cast::<_hstmt>().as_mut() else {
        return SQL_INVALID_HANDLE;
    };
    if fFetchType != SQL_FETCH_NEXT {
        return statement_error(
            stmt,
            "HYC00",
            "Fetch type not supported in SQLExtendedFetch",
        );
    }
    let ret = SQLFetch(hstmt);
    if !pcrow.is_null() {
        *pcrow = usize::from(matches!(ret, SQL_SUCCESS | SQL_SUCCESS_WITH_INFO))
    }
    if !rgfRowStatus.is_null() {
        *rgfRowStatus = match ret {
            SQL_SUCCESS => 0,
            SQL_NO_DATA => 3,
            SQL_SUCCESS_WITH_INFO => 6,
            _ => 5,
        }
    }
    ret
}

/// SQLRETURN SQL_API SQLForeignKeys(SQLHSTMT hstmt, SQLCHAR *szPkCatalogName, SQLSMALLINT cbPkCatalogName, SQLCHAR *szPkSchemaName, SQLSMALLINT cbPkSchemaName, SQLCHAR *szPkTableName, SQLSMALLINT cbPkTableName, SQLCHAR *szFkCatalogName, SQLSMALLINT cbFkCatalogName, SQLCHAR *szFkSchemaName, SQLSMALLINT cbFkSchemaName, SQLCHAR *szFkTableName, SQLSMALLINT cbFkTableName);
#[allow(clippy::too_many_arguments)] // Preserve the ODBC signature.
pub fn SQLForeignKeys(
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
pub fn SQLMoreResults(hstmt: SQLHSTMT) -> SQLRETURN {
    TRACE!("SQLMoreResults");
    SQL_NO_DATA
}

/// SQLRETURN SQL_API SQLNativeSql(SQLHDBC hdbc, SQLCHAR *szSqlStrIn, SQLINTEGER cbSqlStrIn, SQLCHAR *szSqlStr, SQLINTEGER cbSqlStrMax, SQLINTEGER *pcbSqlStr);
pub fn SQLNativeSql(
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
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
pub unsafe fn SQLNumParams(hstmt: SQLHSTMT, pcpar: *mut SQLSMALLINT) -> SQLRETURN {
    let Some(stmt) = hstmt.cast::<_hstmt>().as_mut() else {
        return SQL_INVALID_HANDLE;
    };
    if !pcpar.is_null() {
        *pcpar = count_params(stmt) as SQLSMALLINT
    }
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLParamOptions(SQLHSTMT hstmt, SQLULEN crow, SQLULEN *pirow);
pub fn SQLParamOptions(hstmt: SQLHSTMT, crow: SQLULEN, pirow: *mut SQLULEN) -> SQLRETURN {
    TRACE!("SQLParamOptions");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLPrimaryKeys(SQLHSTMT hstmt, SQLCHAR *szCatalogName, SQLSMALLINT cbCatalogName, SQLCHAR *szSchemaName, SQLSMALLINT cbSchemaName, SQLCHAR *szTableName, SQLSMALLINT cbTableName);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
/// Inputs with SQL_NTS length must be NUL-terminated.
pub unsafe fn SQLPrimaryKeys(
    hstmt: SQLHSTMT,
    szCatalogName: *mut SQLCHAR,
    cbCatalogName: SQLSMALLINT,
    szSchemaName: *mut SQLCHAR,
    cbSchemaName: SQLSMALLINT,
    szTableName: *mut SQLCHAR,
    cbTableName: SQLSMALLINT,
) -> SQLRETURN {
    let Some(stmt) = hstmt.cast::<_hstmt>().as_mut() else {
        return SQL_INVALID_HANDLE;
    };
    match name_arg(szTableName, cbTableName) {
        Ok(Some(name)) => Catalog::Primary(name).run(stmt),
        Ok(None) => statement_error(stmt, "HY009", "SQLPrimaryKeys requires a table name"),
        Err(msg) => statement_error(stmt, "HY090", msg),
    }
}

/// SQLRETURN SQL_API SQLProcedureColumns(SQLHSTMT hstmt, SQLCHAR *szCatalogName, SQLSMALLINT cbCatalogName, SQLCHAR *szSchemaName, SQLSMALLINT cbSchemaName, SQLCHAR *szProcName, SQLSMALLINT cbProcName, SQLCHAR *szColumnName, SQLSMALLINT cbColumnName);
#[allow(clippy::too_many_arguments)] // Preserve the ODBC signature.
pub fn SQLProcedureColumns(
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
pub fn SQLProcedures(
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
pub fn SQLSetPos(
    hstmt: SQLHSTMT,
    irow: SQLSETPOSIROW,
    fOption: SQLUSMALLINT,
    fLock: SQLUSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLSetPos");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLTablePrivileges(SQLHSTMT hstmt, SQLCHAR *szCatalogName, SQLSMALLINT cbCatalogName, SQLCHAR *szSchemaName, SQLSMALLINT cbSchemaName, SQLCHAR *szTableName, SQLSMALLINT cbTableName);
pub fn SQLTablePrivileges(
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
#[allow(clippy::too_many_arguments)] // Preserve the ODBC signature.
pub fn SQLDrivers(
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
pub fn SQLSetEnvAttr(
    EnvironmentHandle: SQLHENV,
    Attribute: SQLINTEGER,
    Value: SQLPOINTER,
    StringLength: SQLINTEGER,
) -> SQLRETURN {
    TRACE!("SQLSetEnvAttr");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLBindParameter(SQLHSTMT hstmt, SQLUSMALLINT ipar, SQLSMALLINT fParamType, SQLSMALLINT fCType, SQLSMALLINT fSqlType, SQLULEN cbColDef, SQLSMALLINT ibScale, SQLPOINTER rgbValue, SQLLEN cbValueMax, SQLLEN *pcbValue);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
/// Keep bound data and indicators valid until unbound or the statement is dropped.
#[allow(clippy::too_many_arguments)] // Preserve the ODBC signature.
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
    let Some(stmt) = hstmt.cast::<_hstmt>().as_mut() else {
        return SQL_INVALID_HANDLE;
    };
    if ipar == 0 {
        return statement_error(stmt, "07009", "Invalid parameter number");
    }
    if !matches!(fParamType, SQL_PARAM_INPUT | SQL_PARAM_INPUT_OUTPUT) {
        return statement_error(stmt, "HYC00", "Only input parameters are supported");
    }
    let i = usize::from(ipar) - 1;
    if stmt.params.len() <= i {
        stmt.params.resize(i + 1, None)
    }
    stmt.params[i] = Some(_sql_param_info {
        c_type: if fCType == SQL_C_DEFAULT {
            default_c_type(fSqlType)
        } else {
            fCType
        },
        sql_type: fSqlType,
        column_size: cbColDef,
        value: rgbValue,
        buffer_length: cbValueMax,
        len_ind: pcbValue,
    });
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLAllocConnect(SQLHENV henv, SQLHDBC *phdbc);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
pub unsafe fn SQLAllocConnect(henv: SQLHENV, phdbc: *mut SQLHDBC) -> SQLRETURN {
    if henv.is_null() {
        return SQL_INVALID_HANDLE;
    }
    if phdbc.is_null() {
        return SQL_ERROR;
    }
    TRACE!("SQLAllocConnect");
    let env: *mut _henv = henv as *mut _henv;
    let dbc: *mut _hdbc = Box::into_raw(Box::new(_hdbc {
        henv: env,
        sqlconn: std::ptr::null_mut(),
        params: std::ptr::null_mut(),
        statements: Vec::new(),
        lastError: [0; 256],
        sqlState: [0; 6],
        // `0 as mdb_locale_t` is the zero/null value under either typedef
        // (`*mut c_void` -> null, `usize` -> 0); set to the non-null sentinel
        // below.
        locale: 0 as mdb_locale_t,
    }));
    {
        let d: &mut _hdbc = &mut *dbc;
        (*env).connections.push(dbc);
        d.params = NewConnectParams();
        d.sqlconn = Box::into_raw(mdb_sql_init());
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
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
pub unsafe fn SQLAllocEnv(phenv: *mut SQLHENV) -> SQLRETURN {
    if phenv.is_null() {
        return SQL_ERROR;
    }
    TRACE!("SQLAllocEnv");
    let env: *mut _henv = Box::into_raw(Box::new(_henv {
        connections: Vec::new(),
        sqlState: [0; 6],
    }));
    *phenv = env as SQLHENV;
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLAllocStmt(SQLHDBC hdbc, SQLHSTMT *phstmt);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
pub unsafe fn SQLAllocStmt(hdbc: SQLHDBC, phstmt: *mut SQLHSTMT) -> SQLRETURN {
    if hdbc.is_null() {
        return SQL_INVALID_HANDLE;
    }
    if phstmt.is_null() {
        return SQL_ERROR;
    }
    TRACE!("SQLAllocStmt");
    let dbc: *mut _hdbc = hdbc as *mut _hdbc;
    let stmt: *mut _hstmt = Box::into_raw(Box::new(_hstmt {
        sql: std::ptr::null_mut(),
        hdbc: dbc,
        query: Vec::new(),
        lastError: [0; 256],
        sqlState: [0; 6],
        ole_data: Vec::new(),
        bind_columns: Vec::new(),
        params: Vec::new(),
        noscan: 0,
        row_bind_type: 0,
        metadata_id: 0,
        rows_affected: 0,
        positioned: false,
        icol: 0,
        pos: 0,
    }));
    {
        let s: &mut _hstmt = &mut *stmt;
        (*dbc).statements.push(stmt);
        s.sql = Box::into_raw(mdb_sql_init());
        (*s.sql).mdb = sql_mdb_ptr((*dbc).sqlconn).map(|mdb| mdb_clone_handle(&*mdb));
    }

    *phstmt = stmt as SQLHSTMT;
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLAllocHandle(SQLSMALLINT HandleType, SQLHANDLE InputHandle, SQLHANDLE *OutputHandle);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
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
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
/// Keep bound data and indicators valid until unbound or the statement is dropped.
pub unsafe fn SQLBindCol(
    hstmt: SQLHSTMT,
    icol: SQLUSMALLINT,
    fCType: SQLSMALLINT,
    rgbValue: SQLPOINTER,
    cbValueMax: SQLLEN,
    pcbValue: *mut SQLLEN,
) -> SQLRETURN {
    if hstmt.is_null() {
        return SQL_INVALID_HANDLE;
    }
    let stmt = hstmt as *mut _hstmt;

    TRACE!("SQLBindCol");
    let stmt: &mut _hstmt = &mut *stmt;
    if icol == 0 {
        return statement_error(stmt, "07009", "Invalid descriptor index");
    }
    if cbValueMax < 0 {
        return statement_error(stmt, "HY090", "Invalid buffer length");
    }
    if rgbValue.is_null() {
        stmt.bind_columns
            .retain(|c| c.column_number != i32::from(icol));
        return SQL_SUCCESS;
    }
    /* find available item in list */
    if let Some(c) = stmt
        .bind_columns
        .iter_mut()
        .find(|c| c.column_number == icol as i32)
    {
        /* if this is a repeat */
        c.column_bindtype = fCType as i32;
        c.column_lenbind = pcbValue;
        c.column_bindlen = cbValueMax;
        c.varaddr = rgbValue as *mut c_char;
    } else {
        /* didn't find it create a new one */
        stmt.bind_columns.push(_sql_bind_info {
            column_number: icol as i32,
            column_bindtype: fCType as i32,
            column_bindlen: cbValueMax,
            column_lenbind: pcbValue,
            varaddr: rgbValue as *mut c_char,
        });
    }

    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLCancel(SQLHSTMT hstmt);
pub fn SQLCancel(hstmt: SQLHSTMT) -> SQLRETURN {
    TRACE!("SQLCancel");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLConnect(SQLHDBC hdbc, SQLCHAR *szDSN, SQLSMALLINT cbDSN, SQLCHAR *szUID, SQLSMALLINT cbUID, SQLCHAR *szAuthStr, SQLSMALLINT cbAuthStr);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
/// Inputs with SQL_NTS length must be NUL-terminated.
pub unsafe fn SQLConnect(
    hdbc: SQLHDBC,
    szDSN: *mut SQLCHAR,
    cbDSN: SQLSMALLINT,
    szUID: *mut SQLCHAR,
    cbUID: SQLSMALLINT,
    szAuthStr: *mut SQLCHAR,
    cbAuthStr: SQLSMALLINT,
) -> SQLRETURN {
    if hdbc.is_null() {
        return SQL_INVALID_HANDLE;
    }
    let Ok(Some(bytes)) = name_arg(szDSN, cbDSN) else {
        return SQL_ERROR;
    };
    let mut input = bytes.to_vec();
    input.push(0);
    let szDSN = input.as_mut_ptr();
    let params: *mut ConnectParams = {
        let dbc: &mut _hdbc = &mut *(hdbc as *mut _hdbc);
        r_strcpy(dbc.lastError.as_mut_ptr(), c"".as_ptr());
        dbc.params
    };

    (*params).dsnName = Some(CStr::from_ptr(szDSN as *const c_char).to_owned());

    let Some(database) = GetConnectParam(params, c"Database".as_ptr()) else {
        log_handle_error(
            &mut *(hdbc as *mut _hdbc),
            "Could not find Database parameter",
        );
        return SQL_ERROR;
    };

    do_connect(hdbc, &database)
}

/// SQLRETURN SQL_API SQLDescribeCol(SQLHSTMT hstmt, SQLUSMALLINT icol, SQLCHAR *szColName, SQLSMALLINT cbColNameMax, SQLSMALLINT *pcbColName, SQLSMALLINT *pfSqlType, SQLULEN *pcbColDef, SQLSMALLINT *pibScale, SQLSMALLINT *pfNullable);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
/// Inputs with SQL_NTS length must be NUL-terminated.
#[allow(clippy::too_many_arguments)] // Preserve the ODBC signature.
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
    let Some(stmt) = hstmt.cast::<_hstmt>().as_mut() else {
        return SQL_INVALID_HANDLE;
    };
    let Some((col, label, _)) = result_column(&*stmt.sql, icol) else {
        return statement_error(stmt, "07009", "Invalid descriptor index");
    };
    let (size, scale) = exact_info(col).unwrap_or((col.col_size, 0));
    if !pfSqlType.is_null() {
        *pfSqlType = _odbc_get_client_type(col)
    }
    if !pcbColDef.is_null() {
        *pcbColDef = size.max(0) as usize
    }
    if !pibScale.is_null() {
        *pibScale = scale as i16
    }
    if !pfNullable.is_null() {
        *pfNullable = column_nullability(col)
    }
    copy_attr(
        stmt,
        label.name_bytes(),
        szColName.cast(),
        cbColNameMax,
        pcbColName,
    )
}

/// SQLRETURN SQL_API SQLColAttributes(SQLHSTMT hstmt, SQLUSMALLINT icol, SQLUSMALLINT fDescType, SQLPOINTER rgbDesc, SQLSMALLINT cbDescMax, SQLSMALLINT *pcbDesc, SQLLEN *pfDesc);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
pub unsafe fn SQLColAttributes(
    hstmt: SQLHSTMT,
    icol: SQLUSMALLINT,
    fDescType: SQLUSMALLINT,
    rgbDesc: SQLPOINTER,
    cbDescMax: SQLSMALLINT,
    pcbDesc: *mut SQLSMALLINT,
    pfDesc: *mut SQLLEN,
) -> SQLRETURN {
    let Some(stmt) = hstmt.cast::<_hstmt>().as_mut() else {
        return SQL_INVALID_HANDLE;
    };
    let sql = &*stmt.sql;
    if matches!(fDescType, SQL_COLUMN_COUNT | SQL_DESC_COUNT) {
        if !pfDesc.is_null() {
            *pfDesc = sql.num_columns as SQLLEN
        }
        return SQL_SUCCESS;
    }
    let Some((col, label, table)) = result_column(sql, icol) else {
        return statement_error(stmt, "07009", "Invalid descriptor index");
    };
    let (precision, scale) = exact_info(col).unwrap_or_default();
    let name: &[u8] = match fDescType {
        SQL_COLUMN_NAME | SQL_DESC_NAME | SQL_COLUMN_LABEL => label.name_bytes(),
        SQL_DESC_BASE_COLUMN_NAME => col.name_bytes(),
        SQL_DESC_BASE_TABLE_NAME | SQL_DESC_TABLE_NAME => {
            if table.is_temp_table != 0 {
                b""
            } else {
                table.name_bytes()
            }
        }
        SQL_COLUMN_TYPE_NAME => {
            let p = _odbc_get_client_type_name(col);
            if p.is_null() {
                b""
            } else {
                c_str_bytes(p)
            }
        }
        _ => {
            let value = match fDescType {
                SQL_COLUMN_TYPE => _odbc_get_client_type(col) as SQLLEN,
                SQL_COLUMN_LENGTH => col.col_size as SQLLEN,
                SQL_COLUMN_DISPLAY_SIZE => mdb_col_disp_size(col) as SQLLEN,
                SQL_COLUMN_PRECISION | SQL_DESC_PRECISION => precision as SQLLEN,
                SQL_COLUMN_SCALE | SQL_DESC_SCALE => scale as SQLLEN,
                SQL_COLUMN_NULLABLE | SQL_DESC_NULLABLE => column_nullability(col) as SQLLEN,
                SQL_DESC_UPDATABLE => SQL_ATTR_READONLY,
                SQL_DESC_UNSIGNED => SQLLEN::from(!matches!(
                    col.col_type,
                    MDB_INT | MDB_LONGINT | MDB_FLOAT | MDB_DOUBLE | MDB_NUMERIC | MDB_MONEY
                )),
                _ => return statement_error(stmt, "HYC00", "Unsupported column attribute"),
            };
            if !pfDesc.is_null() {
                *pfDesc = value
            }
            return SQL_SUCCESS;
        }
    };
    copy_attr(stmt, name, rgbDesc, cbDescMax, pcbDesc)
}

/// SQLRETURN SQL_API SQLDisconnect(SQLHDBC hdbc);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Do not reuse released handles or their descendants.
pub unsafe fn SQLDisconnect(hdbc: SQLHDBC) -> SQLRETURN {
    if hdbc.is_null() {
        return SQL_INVALID_HANDLE;
    }
    TRACE!("SQLDisconnect");

    let dbc: *mut _hdbc = hdbc as *mut _hdbc;
    let sqlconn = (*dbc).sqlconn;
    // Automatically close all statements:
    while let Some(&stmt) = (*dbc).statements.first() {
        SQLFreeStmt(stmt as SQLHSTMT, SQL_DROP);
    }
    mdb_sql_close(&mut *sqlconn);

    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLError(SQLHENV henv, SQLHDBC hdbc, SQLHSTMT hstmt, SQLCHAR *szSqlState, SQLINTEGER *pfNativeError, SQLCHAR *szErrorMsg, SQLSMALLINT cbErrorMsgMax, SQLSMALLINT *pcbErrorMsg);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
/// Inputs with SQL_NTS length must be NUL-terminated.
#[allow(clippy::too_many_arguments)] // Preserve the ODBC signature.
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
    TRACE!("SQLError");
    //if(pfNativeError)fprintf(stderr,"NativeError %05d\n", *pfNativeError);
    // FFI: `src`/`state` are raw aliases into the chosen SQLHANDLE's
    // (`_hstmt`/`_hdbc`/`_henv`) lastError/sqlState buffer, used as NUL-terminated
    // C strings (read via r_snprintf_s and written back via r_strcpy). `None`
    // means no handle of that kind was passed. KEEP: handle-derived pointers.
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

    if cbErrorMsgMax < 0 {
        return SQL_ERROR;
    }
    let code = state.map_or(&[][..], |p| c_str_bytes(p.as_ptr()));
    let msg = src.map_or(&[][..], |p| c_str_bytes(p.as_ptr()));
    if !szSqlState.is_null() && state.is_some() {
        r_snprintf_raw_bytes(szSqlState.cast(), 6, code);
    }
    let text = if !msg.is_empty() {
        msg
    } else if !code.is_empty() && code != b"00000" {
        state_text(code).as_bytes()
    } else {
        return SQL_NO_DATA_FOUND;
    };
    if !pcbErrorMsg.is_null() {
        *pcbErrorMsg = text.len() as i16
    }
    if !pfNativeError.is_null() {
        *pfNativeError = 1
    }
    if !szErrorMsg.is_null() {
        r_snprintf_raw_bytes(szErrorMsg.cast(), cbErrorMsgMax as usize, text);
    }
    if let Some(p) = src {
        *p.as_ptr() = 0
    }
    if let Some(p) = state {
        *p.as_ptr() = 0
    }
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLExecute(SQLHSTMT hstmt);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Keep bound data and indicators valid until unbound or the statement is dropped.
pub unsafe fn SQLExecute(hstmt: SQLHSTMT) -> SQLRETURN {
    let Some(stmt) = hstmt.cast::<_hstmt>().as_mut() else {
        return SQL_INVALID_HANDLE;
    };
    mdb_sql_reset(&mut *stmt.sql);
    stmt.positioned = false;
    stmt.rows_affected = 0;
    stmt.icol = 0;
    stmt.pos = 0;
    if set_params(stmt) != SQL_SUCCESS {
        return SQL_ERROR;
    }
    let sql = &mut *stmt.sql;
    if stmt.noscan == SQL_NOSCAN_ON {
        mdb_sql_run_query(sql, &stmt.query);
    } else {
        mdb_sql_run_query(sql, &fixed_literals(&stmt.query));
    }
    if mdb_sql_has_error(sql) != 0 {
        let message = format!(
            "Couldn't parse SQL: {}",
            String::from_utf8_lossy(mdb_sql_last_error(sql))
        );
        mdb_sql_reset(sql);
        statement_error(stmt, "42000", &message)
    } else {
        SQL_SUCCESS
    }
}

/// SQLRETURN SQL_API SQLExecDirect(SQLHSTMT hstmt, SQLCHAR *szSqlStr, SQLINTEGER cbSqlStr);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
/// Keep bound data and indicators valid until unbound or the statement is dropped.
/// Inputs with SQL_NTS length must be NUL-terminated.
pub unsafe fn SQLExecDirect(
    hstmt: SQLHSTMT,
    szSqlStr: *mut SQLCHAR,
    cbSqlStr: SQLINTEGER,
) -> SQLRETURN {
    let rc = SQLPrepare(hstmt, szSqlStr, cbSqlStr);
    if rc == SQL_SUCCESS {
        SQLExecute(hstmt)
    } else {
        rc
    }
}

/// static void unbind_columns(struct _hstmt *stmt);
fn unbind_columns(stmt: &mut _hstmt) {
    TRACE!("unbind_columns");
    //Free the memory allocated for bound columns (Vec drops its contents).
    stmt.bind_columns.clear();
}

/// SQLRETURN SQLFetch(SQLHSTMT hstmt);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Keep bound data and indicators valid until unbound or the statement is dropped.
pub unsafe fn SQLFetch(hstmt: SQLHSTMT) -> SQLRETURN {
    if hstmt.is_null() {
        return SQL_INVALID_HANDLE;
    }
    TRACE!("SQLFetch");
    let stmt: *mut _hstmt = hstmt as *mut _hstmt;
    let sql = (*stmt).sql;

    if (*sql).cur_table.is_none() {
        return statement_error(&mut *stmt, "24000", "No result set");
    }
    (*stmt).positioned = false;
    if mdb_sql_fetch_cur_row(&mut *sql) != 0 {
        (*stmt).positioned = true;
        (*stmt).icol = 0;
        (*stmt).pos = 0;
        let mut final_retval: SQLRETURN = SQL_SUCCESS;
        // Iterate by index: SQLGetData(hstmt, ...) may re-borrow stmt.bind_columns,
        // so copy out the (Copy) fields of each binding before the call rather than
        // holding a borrow across it.
        let mut i = 0;
        while i < (*stmt).bind_columns.len()
            && (final_retval == SQL_SUCCESS || final_retval == SQL_SUCCESS_WITH_INFO)
        {
            /* log error ? */
            let c = &(&(*stmt).bind_columns)[i];
            let column_number = c.column_number;
            let column_bindtype = c.column_bindtype;
            let varaddr = c.varaddr;
            let column_bindlen = c.column_bindlen;
            let column_lenbind = c.column_lenbind;
            let this_retval = SQLGetData(
                hstmt,
                column_number as SQLUSMALLINT,
                column_bindtype as SQLSMALLINT,
                varaddr.cast(),
                column_bindlen,
                column_lenbind,
            );
            if this_retval != SQL_SUCCESS {
                final_retval = this_retval;
            }
            i += 1;
        }
        (*stmt).rows_affected = (*stmt).rows_affected.saturating_add(1);
        (*stmt).pos = 0;
        final_retval
    } else if mdb_sql_has_error(&*sql) != 0 {
        let msg = String::from_utf8_lossy(mdb_sql_last_error(&mut *sql));
        statement_error(&mut *stmt, "HY000", &msg)
    } else {
        SQL_NO_DATA_FOUND
    }
}

/// SQLRETURN SQL_API SQLFreeConnect(SQLHDBC hdbc);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Do not reuse released handles or their descendants.
pub unsafe fn SQLFreeConnect(hdbc: SQLHDBC) -> SQLRETURN {
    if hdbc.is_null() {
        return SQL_INVALID_HANDLE;
    }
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
    let Some(pos) = (*env).connections.iter().position(|&conn| conn == dbc) else {
        return SQL_INVALID_HANDLE;
    };
    (*env).connections.remove(pos);

    FreeConnectParams(params);
    mdb_sql_exit(Box::from_raw(sqlconn));
    // dbc->locale is now an opaque non-null sentinel — nothing to free.
    // `0 as mdb_locale_t` is the zero/null value under either typedef form
    // (`*mut c_void` or `usize`).
    (*dbc).locale = 0 as mdb_locale_t;
    drop(Box::from_raw(dbc));

    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLFreeEnv(SQLHENV henv);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Do not reuse released handles or their descendants.
pub unsafe fn SQLFreeEnv(henv: SQLHENV) -> SQLRETURN {
    if henv.is_null() {
        return SQL_INVALID_HANDLE;
    }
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
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Do not reuse released handles or their descendants.
pub unsafe fn SQLFreeStmt(hstmt: SQLHSTMT, fOption: SQLUSMALLINT) -> SQLRETURN {
    if hstmt.is_null() {
        return SQL_INVALID_HANDLE;
    }
    TRACE!("SQLFreeStmt");
    let stmt: *mut _hstmt = hstmt as *mut _hstmt;
    let dbc: *mut _hdbc = (*stmt).hdbc;

    if fOption == SQL_DROP {
        let Some(pos) = (*dbc)
            .statements
            .iter()
            .position(|&statement| statement == stmt)
        else {
            return SQL_INVALID_HANDLE;
        };
        (*dbc).statements.remove(pos);
        let sql = (*stmt).sql;
        mdb_sql_exit(Box::from_raw(sql));
        unbind_columns(&mut *stmt);
        drop(Box::from_raw(stmt));
    } else if fOption == SQL_CLOSE {
        mdb_sql_reset(&mut *(*stmt).sql);
        (*stmt).ole_data = Vec::new();
        (*stmt).positioned = false;
        (*stmt).rows_affected = 0;
    } else if fOption == SQL_UNBIND {
        unbind_columns(&mut *stmt);
    } else if fOption == SQL_RESET_PARAMS {
        (*stmt).params.clear();
        mdb_sql_clear_params(&mut *(*stmt).sql);
    } else {
        return statement_error(&mut *stmt, "HY092", "Invalid option");
    }
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLFreeHandle(SQLSMALLINT HandleType, SQLHANDLE Handle);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Do not reuse released handles or their descendants.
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

/// SQLRETURN SQL_API SQLGetCursorName(SQLHSTMT hstmt, SQLCHAR *szCursor, SQLSMALLINT cbCursorMax, SQLSMALLINT *pcbCursor);
pub fn SQLGetCursorName(
    hstmt: SQLHSTMT,
    szCursor: *mut SQLCHAR,
    cbCursorMax: SQLSMALLINT,
    pcbCursor: *mut SQLSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLGetCursorName");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLNumResultCols(SQLHSTMT hstmt, SQLSMALLINT *pccol);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
pub unsafe fn SQLNumResultCols(hstmt: SQLHSTMT, pccol: *mut SQLSMALLINT) -> SQLRETURN {
    if hstmt.is_null() {
        return SQL_INVALID_HANDLE;
    }
    if pccol.is_null() {
        return SQL_ERROR;
    }
    TRACE!("SQLNumResultCols");
    let stmt: &_hstmt = &*(hstmt as *mut _hstmt);
    *pccol = (*stmt.sql).num_columns as SQLSMALLINT;
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLPrepare(SQLHSTMT hstmt, SQLCHAR *szSqlStr, SQLINTEGER cbSqlStr);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
/// Inputs with SQL_NTS length must be NUL-terminated.
pub unsafe fn SQLPrepare(
    hstmt: SQLHSTMT,
    szSqlStr: *mut SQLCHAR,
    cbSqlStr: SQLINTEGER,
) -> SQLRETURN {
    let Some(stmt) = hstmt.cast::<_hstmt>().as_mut() else {
        return SQL_INVALID_HANDLE;
    };
    if szSqlStr.is_null() {
        return statement_error(stmt, "HY009", "Missing statement text");
    }
    let n = _odbc_get_string_size(cbSqlStr, szSqlStr);
    if !(0..=65000).contains(&n) {
        return statement_error(stmt, "HY090", "Invalid statement length");
    }
    let query = std::slice::from_raw_parts(szSqlStr, n as usize);
    stmt.query = cstr_prefix(query).to_vec();
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLRowCount(SQLHSTMT hstmt, SQLLEN *pcrow);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
pub unsafe fn SQLRowCount(hstmt: SQLHSTMT, pcrow: *mut SQLLEN) -> SQLRETURN {
    if hstmt.is_null() {
        return SQL_INVALID_HANDLE;
    }
    if pcrow.is_null() {
        return SQL_ERROR;
    }
    TRACE!("SQLRowCount");
    let stmt: &_hstmt = &*(hstmt as *mut _hstmt);
    *pcrow = stmt.rows_affected as SQLLEN;
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLSetCursorName(SQLHSTMT hstmt, SQLCHAR *szCursor, SQLSMALLINT cbCursor);
pub fn SQLSetCursorName(
    hstmt: SQLHSTMT,
    szCursor: *mut SQLCHAR,
    cbCursor: SQLSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLSetCursorName");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLTransact(SQLHENV henv, SQLHDBC hdbc, SQLUSMALLINT fType);
pub fn SQLTransact(henv: SQLHENV, hdbc: SQLHDBC, fType: SQLUSMALLINT) -> SQLRETURN {
    TRACE!("SQLTransact");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLSetParam(SQLHSTMT hstmt, SQLUSMALLINT ipar, SQLSMALLINT fCType, SQLSMALLINT fSqlType, SQLULEN cbParamDef, SQLSMALLINT ibScale, SQLPOINTER rgbValue, SQLLEN *pcbValue);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
/// Keep bound data and indicators valid until unbound or the statement is dropped.
#[allow(clippy::too_many_arguments)] // Preserve the ODBC signature.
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
    SQLBindParameter(
        hstmt,
        ipar,
        SQL_PARAM_INPUT_OUTPUT,
        fCType,
        fSqlType,
        cbParamDef,
        ibScale,
        rgbValue,
        SQL_SETPARAM_VALUE_MAX,
        pcbValue,
    )
}

/// SQLRETURN SQL_API SQLColumns(SQLHSTMT hstmt, SQLCHAR *szCatalogName, SQLSMALLINT cbCatalogName, SQLCHAR *szSchemaName, SQLSMALLINT cbSchemaName, SQLCHAR *szTableName, SQLSMALLINT cbTableName, SQLCHAR *szColumnName, SQLSMALLINT cbColumnName);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
/// Inputs with SQL_NTS length must be NUL-terminated.
#[allow(clippy::too_many_arguments)] // Preserve the ODBC signature.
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
    let Some(stmt) = hstmt.cast::<_hstmt>().as_mut() else {
        return SQL_INVALID_HANDLE;
    };
    match name_arg(szTableName, cbTableName) {
        Ok(filter) => Catalog::Columns(filter).run(stmt),
        Err(msg) => statement_error(stmt, "HY090", msg),
    }
}

/// SQLRETURN SQL_API SQLGetConnectOption(SQLHDBC hdbc, SQLUSMALLINT fOption, SQLPOINTER pvParam);
pub fn SQLGetConnectOption(hdbc: SQLHDBC, fOption: SQLUSMALLINT, pvParam: SQLPOINTER) -> SQLRETURN {
    TRACE!("SQLGetConnectOption");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLGetData(SQLHSTMT hstmt, SQLUSMALLINT icol, SQLSMALLINT fCType, SQLPOINTER rgbValue, SQLLEN cbValueMax, SQLLEN *pcbValue);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
pub unsafe fn SQLGetData(
    hstmt: SQLHSTMT,
    icol: SQLUSMALLINT,
    fCType: SQLSMALLINT,
    rgbValue: SQLPOINTER,
    cbValueMax: SQLLEN,
    pcbValue: *mut SQLLEN,
) -> SQLRETURN {
    let Some(stmt) = hstmt.cast::<_hstmt>().as_mut() else {
        return SQL_INVALID_HANDLE;
    };
    values::get_data(stmt, icol, fCType, rgbValue, cbValueMax, pcbValue)
}

/// static void _set_func_exists(SQLUSMALLINT *pfExists, SQLUSMALLINT fFunction);
unsafe fn _set_func_exists(pfExists: *mut SQLUSMALLINT, fFunction: SQLUSMALLINT) {
    let mod_ = pfExists.add((fFunction >> 4) as usize);
    *mod_ |= (1u16 << (fFunction & 0x0f)) as SQLUSMALLINT;
}

/// SQLRETURN SQL_API SQLGetFunctions(SQLHDBC hdbc, SQLUSMALLINT fFunction, SQLUSMALLINT *pfExists);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
pub unsafe fn SQLGetFunctions(
    hdbc: SQLHDBC,
    fFunction: SQLUSMALLINT,
    pfExists: *mut SQLUSMALLINT,
) -> SQLRETURN {
    if hdbc.is_null() {
        return SQL_INVALID_HANDLE;
    }
    if pfExists.is_null() {
        return SQL_ERROR;
    }
    const SUPPORTED: &[u16] = &[
        SQL_API_SQLALLOCCONNECT,
        SQL_API_SQLALLOCENV,
        SQL_API_SQLALLOCHANDLE,
        SQL_API_SQLALLOCSTMT,
        SQL_API_SQLBINDCOL,
        SQL_API_SQLBINDPARAMETER,
        SQL_API_SQLCANCEL,
        SQL_API_SQLCOLATTRIBUTE,
        SQL_API_SQLCOLUMNS,
        SQL_API_SQLCONNECT,
        SQL_API_SQLDATASOURCES,
        SQL_API_SQLDESCRIBECOL,
        SQL_API_SQLDESCRIBEPARAM,
        SQL_API_SQLDISCONNECT,
        SQL_API_SQLERROR,
        SQL_API_SQLEXECDIRECT,
        SQL_API_SQLEXECUTE,
        SQL_API_SQLFETCH,
        SQL_API_SQLFREECONNECT,
        SQL_API_SQLFREEENV,
        SQL_API_SQLFREEHANDLE,
        SQL_API_SQLFREESTMT,
        SQL_API_SQLGETCONNECTOPTION,
        SQL_API_SQLGETCURSORNAME,
        SQL_API_SQLGETDATA,
        SQL_API_SQLGETFUNCTIONS,
        SQL_API_SQLGETINFO,
        SQL_API_SQLGETSTMTATTR,
        SQL_API_SQLGETSTMTOPTION,
        SQL_API_SQLGETTYPEINFO,
        SQL_API_SQLNUMPARAMS,
        SQL_API_SQLNUMRESULTCOLS,
        SQL_API_SQLPARAMDATA,
        SQL_API_SQLPREPARE,
        SQL_API_SQLPRIMARYKEYS,
        SQL_API_SQLPUTDATA,
        SQL_API_SQLROWCOUNT,
        SQL_API_SQLSETCONNECTOPTION,
        SQL_API_SQLSETCURSORNAME,
        SQL_API_SQLSETENVATTR,
        SQL_API_SQLSETPARAM,
        SQL_API_SQLSETSTMTATTR,
        SQL_API_SQLSETSTMTOPTION,
        SQL_API_SQLSPECIALCOLUMNS,
        SQL_API_SQLSTATISTICS,
        SQL_API_SQLTABLES,
        SQL_API_SQLTRANSACT,
    ];
    match fFunction {
        SQL_API_ODBC3_ALL_FUNCTIONS => {
            std::ptr::write_bytes(pfExists, 0, SQL_API_ODBC3_ALL_FUNCTIONS_SIZE);
            for &id in SUPPORTED {
                _set_func_exists(pfExists, id)
            }
        }
        SQL_API_ALL_FUNCTIONS => {
            std::ptr::write_bytes(pfExists, 0, 100);
            for &id in SUPPORTED {
                if id < 100 {
                    *pfExists.add(id as usize) = 1;
                }
            }
        }
        id => *pfExists = u16::from(SUPPORTED.contains(&id)),
    }
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLGetInfo(SQLHDBC hdbc, SQLUSMALLINT fInfoType, SQLPOINTER rgbInfoValue, SQLSMALLINT cbInfoValueMax, SQLSMALLINT *pcbInfoValue);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
pub unsafe fn SQLGetInfo(
    hdbc: SQLHDBC,
    fInfoType: SQLUSMALLINT,
    rgbInfoValue: SQLPOINTER,
    cbInfoValueMax: SQLSMALLINT,
    pcbInfoValue: *mut SQLSMALLINT,
) -> SQLRETURN {
    if hdbc.is_null() {
        return SQL_INVALID_HANDLE;
    }
    if cbInfoValueMax < 0 {
        r_strcpy(
            (*hdbc.cast::<_hdbc>()).sqlState.as_mut_ptr(),
            c"HY090".as_ptr(),
        );
        return SQL_ERROR;
    }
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
                *(rgbInfoValue as *mut SQLUINTEGER) = 0 as SQLUINTEGER;
            }
            if !pcbInfoValue.is_null() {
                *pcbInfoValue = std::mem::size_of::<SQLUINTEGER>() as SQLSMALLINT;
            }
        }
        SQL_CATALOG_NAME_SEPARATOR => {
            if !rgbInfoValue.is_null() {
                r_snprintf_raw_bytes(rgbInfoValue.cast(), cbInfoValueMax as usize, b".");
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
                r_snprintf_raw_bytes(rgbInfoValue.cast(), cbInfoValueMax as usize, b"\"");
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
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
pub unsafe fn SQLGetStmtOption(
    hstmt: SQLHSTMT,
    fOption: SQLUSMALLINT,
    pvParam: SQLPOINTER,
) -> SQLRETURN {
    SQLGetStmtAttr(hstmt, i32::from(fOption), pvParam, 0, std::ptr::null_mut())
}

/// SQLRETURN SQL_API SQLGetTypeInfo(SQLHSTMT hstmt, SQLSMALLINT fSqlType);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
pub unsafe fn SQLGetTypeInfo(hstmt: SQLHSTMT, fSqlType: SQLSMALLINT) -> SQLRETURN {
    let Some(stmt) = hstmt.cast::<_hstmt>().as_mut() else {
        return SQL_INVALID_HANDLE;
    };
    Catalog::Types(fSqlType).run(stmt)
}

/// SQLRETURN SQL_API SQLParamData(SQLHSTMT hstmt, SQLPOINTER *prgbValue);
pub fn SQLParamData(hstmt: SQLHSTMT, prgbValue: *mut SQLPOINTER) -> SQLRETURN {
    TRACE!("SQLParamData");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLPutData(SQLHSTMT hstmt, SQLPOINTER rgbValue, SQLLEN cbValue);
pub fn SQLPutData(hstmt: SQLHSTMT, rgbValue: SQLPOINTER, cbValue: SQLLEN) -> SQLRETURN {
    TRACE!("SQLPutData");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLSetConnectOption(SQLHDBC hdbc, SQLUSMALLINT fOption, SQLULEN vParam);
pub fn SQLSetConnectOption(hdbc: SQLHDBC, fOption: SQLUSMALLINT, vParam: SQLULEN) -> SQLRETURN {
    TRACE!("SQLSetConnectOption");
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLSetStmtOption(SQLHSTMT hstmt, SQLUSMALLINT fOption, SQLULEN vParam);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
pub unsafe fn SQLSetStmtOption(
    hstmt: SQLHSTMT,
    fOption: SQLUSMALLINT,
    vParam: SQLULEN,
) -> SQLRETURN {
    SQLSetStmtAttr(hstmt, i32::from(fOption), vParam as SQLPOINTER, 0)
}

/// SQLRETURN SQL_API SQLSpecialColumns(SQLHSTMT hstmt, SQLUSMALLINT fColType, SQLCHAR *szCatalogName, SQLSMALLINT cbCatalogName, SQLCHAR *szSchemaName, SQLSMALLINT cbSchemaName, SQLCHAR *szTableName, SQLSMALLINT cbTableName, SQLUSMALLINT fScope, SQLUSMALLINT fNullable);
#[allow(clippy::too_many_arguments)] // Preserve the ODBC signature.
pub fn SQLSpecialColumns(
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
#[allow(clippy::too_many_arguments)] // Preserve the ODBC signature.
pub fn SQLStatistics(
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
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
/// Inputs with SQL_NTS length must be NUL-terminated.
#[allow(clippy::too_many_arguments)] // Preserve the ODBC signature.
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
    let Some(stmt) = hstmt.cast::<_hstmt>().as_mut() else {
        return SQL_INVALID_HANDLE;
    };
    Catalog::Tables.run(stmt)
}

/// SQLRETURN SQL_API SQLDataSources(SQLHENV henv, SQLUSMALLINT fDirection, SQLCHAR *szDSN, SQLSMALLINT cbDSNMax, SQLSMALLINT *pcbDSN, SQLCHAR *szDescription, SQLSMALLINT cbDescriptionMax, SQLSMALLINT *pcbDescription);
#[allow(clippy::too_many_arguments)] // Preserve the ODBC signature.
pub fn SQLDataSources(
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

/// Remove ODBC escape tags outside of literals and quoted identifiers.
fn fixed_literals(query: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(query.len());
    let mut quote = None;
    let mut depth = 0;
    let mut i = 0;
    while i < query.len() {
        let b = query[i];
        if Some(b) == quote {
            quote = None
        } else if quote.is_none() {
            match b {
                b'"' | b'\'' => quote = Some(b),
                b'[' => quote = Some(b']'),
                b'{' => {
                    if let Some(tag) = query[i..].iter().take(11).position(u8::is_ascii_whitespace)
                    {
                        i += tag;
                        depth += 1;
                        continue;
                    }
                }
                b'}' if depth > 0 => {
                    depth -= 1;
                    i += 1;
                    continue;
                }
                _ => {}
            }
        }
        bytes.push(b);
        i += 1;
    }
    bytes
}

/// static int _odbc_get_string_size(int size, SQLCHAR *str);
unsafe fn _odbc_get_string_size(size: i32, str_: *mut SQLCHAR) -> i32 {
    if str_.is_null() {
        return 0;
    }
    if size == SQL_NTS {
        i32::try_from(cstr_len(str_ as *const c_char)).unwrap_or(-1)
    } else {
        size
    }
}

/// static SQLSMALLINT _odbc_get_client_type(MdbColumn *col);
///
/// Internal helper: parameter is a safe `&MdbColumn` and every operation here
/// (including `mdb_col_get_prop`, itself a safe fn) is safe, so this is a plain
/// safe `fn`.
fn _odbc_get_client_type(col: &MdbColumn) -> SQLSMALLINT {
    match col.col_type {
        MDB_BOOL => return SQL_BIT,
        MDB_BYTE => return SQL_TINYINT,
        MDB_INT => return SQL_SMALLINT,
        MDB_LONGINT => return SQL_INTEGER,
        MDB_MONEY => return SQL_DECIMAL,
        MDB_NUMERIC => return SQL_NUMERIC,
        MDB_FLOAT => return SQL_REAL,
        MDB_DOUBLE => return SQL_DOUBLE,
        MDB_DATETIME => {
            // #if ODBCVER >= 0x0300
            if let Some(format) = mdb_col_get_prop(col, b"Format") {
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
fn _odbc_get_client_type_name(col: &MdbColumn) -> *const c_char {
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
