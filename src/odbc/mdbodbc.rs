//! Translation of `src/odbc/mdbodbc.h` - shared ODBC types for the driver.

use crate::libmdb::fakeglib::*;
use crate::mdbtools::*;
use crate::odbc::connectparams::*;
use crate::sql::mdbsql::*;
use std::os::raw::{c_char, c_void};

// ---------------------------------------------------------------------------
// unixODBC type aliases (from <sql.h> / <sqlext.h>), matching ABI widths.
// ---------------------------------------------------------------------------
pub type SQLSMALLINT = i16;
pub type SQLUSMALLINT = u16;
pub type SQLINTEGER = i32;
pub type SQLUINTEGER = u32;
pub type SQLRETURN = SQLSMALLINT;
pub type SQLLEN = isize;
pub type SQLULEN = usize;
pub type SQLCHAR = u8;
pub type SQLSCHAR = i8;
pub type SQLWCHAR = u16;
pub type SQLPOINTER = *mut c_void;
pub type SQLHANDLE = *mut c_void;
pub type SQLHENV = SQLHANDLE;
pub type SQLHDBC = SQLHANDLE;
pub type SQLHSTMT = SQLHANDLE;
pub type SQLHWND = SQLHANDLE;
pub type SQLHDESC = SQLHANDLE;
pub type RETCODE = SQLRETURN;
pub type SQLSETPOSIROW = SQLUSMALLINT;

// ODBC 2.x handle/word aliases used by the code.
pub type HENV = SQLHANDLE;
pub type HDBC = SQLHANDLE;
pub type HSTMT = SQLHANDLE;
pub type UCHAR = u8;
pub type SWORD = i16;
pub type SDWORD = i32;
pub type BOOL = i32;

/// SQL_DATE_STRUCT (DATE_STRUCT) from <sqltypes.h>
#[repr(C)]
pub struct DATE_STRUCT {
    pub year: SQLSMALLINT,
    pub month: SQLUSMALLINT,
    pub day: SQLUSMALLINT,
}

/// SQL_TIME_STRUCT (TIME_STRUCT) from <sqltypes.h>
#[repr(C)]
pub struct TIME_STRUCT {
    pub hour: SQLUSMALLINT,
    pub minute: SQLUSMALLINT,
    pub second: SQLUSMALLINT,
}

/// SQL_TIMESTAMP_STRUCT (TIMESTAMP_STRUCT) from <sqltypes.h>
#[repr(C)]
pub struct TIMESTAMP_STRUCT {
    pub year: SQLSMALLINT,
    pub month: SQLUSMALLINT,
    pub day: SQLUSMALLINT,
    pub hour: SQLUSMALLINT,
    pub minute: SQLUSMALLINT,
    pub second: SQLUSMALLINT,
    pub fraction: SQLUINTEGER,
}

// ---------------------------------------------------------------------------
// ODBC SQL return codes and constants (from <sql.h> / <sqlext.h> / <sqltypes.h>)
// Standard unixODBC integer values.
// ---------------------------------------------------------------------------

// Return codes
pub const SQL_SUCCESS: SQLRETURN = 0;
pub const SQL_SUCCESS_WITH_INFO: SQLRETURN = 1;
pub const SQL_NO_DATA: SQLRETURN = 100;
pub const SQL_NO_DATA_FOUND: SQLRETURN = 100;
pub const SQL_ERROR: SQLRETURN = -1;
pub const SQL_INVALID_HANDLE: SQLRETURN = -2;

pub const SQL_NTS: SQLINTEGER = -3;
pub const SQL_NULL_DATA: SQLLEN = -1;

pub const SQL_TRUE: i32 = 1;
pub const SQL_FALSE: i32 = 0;

// Handle types
pub const SQL_HANDLE_ENV: SQLSMALLINT = 1;
pub const SQL_HANDLE_DBC: SQLSMALLINT = 2;
pub const SQL_HANDLE_STMT: SQLSMALLINT = 3;
pub const SQL_HANDLE_DESC: SQLSMALLINT = 4;

// SQLFreeStmt options
pub const SQL_CLOSE: SQLUSMALLINT = 0;
pub const SQL_DROP: SQLUSMALLINT = 1;
pub const SQL_UNBIND: SQLUSMALLINT = 2;
pub const SQL_RESET_PARAMS: SQLUSMALLINT = 3;

// SQL data types (SQL_xxx)
pub const SQL_UNKNOWN_TYPE: SQLSMALLINT = 0;
pub const SQL_CHAR: SQLSMALLINT = 1;
pub const SQL_NUMERIC: SQLSMALLINT = 2;
pub const SQL_DECIMAL: SQLSMALLINT = 3;
pub const SQL_INTEGER: SQLSMALLINT = 4;
pub const SQL_SMALLINT: SQLSMALLINT = 5;
pub const SQL_FLOAT: SQLSMALLINT = 6;
pub const SQL_REAL: SQLSMALLINT = 7;
pub const SQL_DOUBLE: SQLSMALLINT = 8;
pub const SQL_DATETIME: SQLSMALLINT = 9;
pub const SQL_VARCHAR: SQLSMALLINT = 12;
pub const SQL_TYPE_DATE: SQLSMALLINT = 91;
pub const SQL_TYPE_TIME: SQLSMALLINT = 92;
pub const SQL_TYPE_TIMESTAMP: SQLSMALLINT = 93;
pub const SQL_LONGVARBINARY: SQLSMALLINT = -4;
pub const SQL_BIT: SQLSMALLINT = -7;
pub const SQL_TINYINT: SQLSMALLINT = -6;

// SQL C data types (SQL_C_xxx)
pub const SQL_SIGNED_OFFSET: SQLSMALLINT = -20;
pub const SQL_UNSIGNED_OFFSET: SQLSMALLINT = -22;

pub const SQL_C_CHAR: SQLSMALLINT = SQL_CHAR;
pub const SQL_C_WCHAR: SQLSMALLINT = -8;
pub const SQL_C_LONG: SQLSMALLINT = SQL_INTEGER;
pub const SQL_C_SHORT: SQLSMALLINT = SQL_SMALLINT;
pub const SQL_C_FLOAT: SQLSMALLINT = SQL_REAL;
pub const SQL_C_DOUBLE: SQLSMALLINT = SQL_DOUBLE;
pub const SQL_C_NUMERIC: SQLSMALLINT = SQL_NUMERIC;
pub const SQL_C_DEFAULT: SQLSMALLINT = 99;

pub const SQL_C_SLONG: SQLSMALLINT = SQL_C_LONG + SQL_SIGNED_OFFSET;
pub const SQL_C_SSHORT: SQLSMALLINT = SQL_C_SHORT + SQL_SIGNED_OFFSET;
pub const SQL_C_STINYINT: SQLSMALLINT = SQL_TINYINT + SQL_SIGNED_OFFSET;
pub const SQL_C_ULONG: SQLSMALLINT = SQL_C_LONG + SQL_UNSIGNED_OFFSET;
pub const SQL_C_USHORT: SQLSMALLINT = SQL_C_SHORT + SQL_UNSIGNED_OFFSET;
pub const SQL_C_UTINYINT: SQLSMALLINT = SQL_TINYINT + SQL_UNSIGNED_OFFSET;
pub const SQL_C_BIT: SQLSMALLINT = SQL_BIT;
pub const SQL_C_TINYINT: SQLSMALLINT = SQL_TINYINT;
pub const SQL_BINARY: SQLSMALLINT = -2;
pub const SQL_C_BINARY: SQLSMALLINT = SQL_BINARY; // SQL_BINARY
pub const SQL_BIGINT: SQLSMALLINT = -5;
pub const SQL_C_SBIGINT: SQLSMALLINT = SQL_BIGINT + SQL_SIGNED_OFFSET; // SQL_BIGINT + SIGNED_OFFSET
pub const SQL_C_UBIGINT: SQLSMALLINT = SQL_BIGINT + SQL_UNSIGNED_OFFSET; // SQL_BIGINT + UNSIGNED_OFFSET
pub const SQL_C_INTERVAL_YEAR_TO_MONTH: SQLSMALLINT = 107;
pub const SQL_C_INTERVAL_DAY_TO_HOUR: SQLSMALLINT = 108;
pub const SQL_C_INTERVAL_DAY_TO_MINUTE: SQLSMALLINT = 109;
pub const SQL_C_INTERVAL_DAY_TO_SECOND: SQLSMALLINT = 110;
pub const SQL_C_INTERVAL_HOUR_TO_MINUTE: SQLSMALLINT = 111;
pub const SQL_C_INTERVAL_HOUR_TO_SECOND: SQLSMALLINT = 112;

pub const SQL_ARD_TYPE: SQLSMALLINT = -99;

// Nullability
pub const SQL_NO_NULLS: SQLSMALLINT = 0;
pub const SQL_NULLABLE: SQLSMALLINT = 1;
pub const SQL_NULLABLE_UNKNOWN: SQLSMALLINT = 2;

// SQLExtendedFetch / SQLFetchScroll FetchOrientation
pub const SQL_FETCH_NEXT: SQLUSMALLINT = 1;

// SQLColAttributes descriptor field types
pub const SQL_COLUMN_COUNT: SQLUSMALLINT = 0;
pub const SQL_COLUMN_NAME: SQLUSMALLINT = 1;
pub const SQL_COLUMN_TYPE: SQLUSMALLINT = 2;
pub const SQL_COLUMN_LENGTH: SQLUSMALLINT = 3;
pub const SQL_COLUMN_DISPLAY_SIZE: SQLUSMALLINT = 6;
pub const SQL_COLUMN_LABEL: SQLUSMALLINT = 18;
pub const SQL_COLUMN_TYPE_NAME: SQLUSMALLINT = 14;
pub const SQL_DESC_COUNT: SQLUSMALLINT = 1001;
pub const SQL_DESC_NAME: SQLUSMALLINT = 1011;
pub const SQL_DESC_UNSIGNED: SQLUSMALLINT = 8;
pub const SQL_DESC_UPDATABLE: SQLUSMALLINT = 10;
pub const SQL_ATTR_READONLY: SQLLEN = 0;

// SQLGetInfo info types
pub const SQL_MAX_STATEMENT_LEN: SQLUSMALLINT = 105;
pub const SQL_SCHEMA_USAGE: SQLUSMALLINT = 91;
pub const SQL_CATALOG_NAME_SEPARATOR: SQLUSMALLINT = 41;
pub const SQL_CATALOG_LOCATION: SQLUSMALLINT = 114;
pub const SQL_IDENTIFIER_QUOTE_CHAR: SQLUSMALLINT = 29;
pub const SQL_DBMS_NAME: SQLUSMALLINT = 17;
pub const SQL_DBMS_VER: SQLUSMALLINT = 18;

// SQLGetFunctions function ids
pub const SQL_API_ALL_FUNCTIONS: SQLUSMALLINT = 0;
pub const SQL_API_ODBC3_ALL_FUNCTIONS: SQLUSMALLINT = 999;
pub const SQL_API_ODBC3_ALL_FUNCTIONS_SIZE: usize = 250;

pub const SQL_API_SQLALLOCCONNECT: SQLUSMALLINT = 1;
pub const SQL_API_SQLALLOCENV: SQLUSMALLINT = 2;
pub const SQL_API_SQLALLOCHANDLE: SQLUSMALLINT = 1001;
pub const SQL_API_SQLALLOCSTMT: SQLUSMALLINT = 3;
pub const SQL_API_SQLBINDCOL: SQLUSMALLINT = 4;
pub const SQL_API_SQLBINDPARAMETER: SQLUSMALLINT = 72;
pub const SQL_API_SQLCANCEL: SQLUSMALLINT = 5;
pub const SQL_API_SQLCOLATTRIBUTE: SQLUSMALLINT = 6;
pub const SQL_API_SQLCOLUMNS: SQLUSMALLINT = 40;
pub const SQL_API_SQLCONNECT: SQLUSMALLINT = 7;
pub const SQL_API_SQLDATASOURCES: SQLUSMALLINT = 57;
pub const SQL_API_SQLDESCRIBECOL: SQLUSMALLINT = 8;
pub const SQL_API_SQLDISCONNECT: SQLUSMALLINT = 9;
pub const SQL_API_SQLERROR: SQLUSMALLINT = 10;
pub const SQL_API_SQLEXECDIRECT: SQLUSMALLINT = 11;
pub const SQL_API_SQLEXECUTE: SQLUSMALLINT = 12;
pub const SQL_API_SQLFETCH: SQLUSMALLINT = 13;
pub const SQL_API_SQLFREECONNECT: SQLUSMALLINT = 14;
pub const SQL_API_SQLFREEENV: SQLUSMALLINT = 15;
pub const SQL_API_SQLFREEHANDLE: SQLUSMALLINT = 1006;
pub const SQL_API_SQLFREESTMT: SQLUSMALLINT = 16;
pub const SQL_API_SQLGETCONNECTOPTION: SQLUSMALLINT = 42;
pub const SQL_API_SQLGETCURSORNAME: SQLUSMALLINT = 17;
pub const SQL_API_SQLGETDATA: SQLUSMALLINT = 43;
pub const SQL_API_SQLGETFUNCTIONS: SQLUSMALLINT = 44;
pub const SQL_API_SQLGETINFO: SQLUSMALLINT = 45;
pub const SQL_API_SQLGETSTMTATTR: SQLUSMALLINT = 1014;
pub const SQL_API_SQLGETSTMTOPTION: SQLUSMALLINT = 46;
pub const SQL_API_SQLGETTYPEINFO: SQLUSMALLINT = 47;
pub const SQL_API_SQLNUMRESULTCOLS: SQLUSMALLINT = 18;
pub const SQL_API_SQLPARAMDATA: SQLUSMALLINT = 48;
pub const SQL_API_SQLPREPARE: SQLUSMALLINT = 19;
pub const SQL_API_SQLPUTDATA: SQLUSMALLINT = 49;
pub const SQL_API_SQLROWCOUNT: SQLUSMALLINT = 20;
pub const SQL_API_SQLSETCONNECTOPTION: SQLUSMALLINT = 50;
pub const SQL_API_SQLSETCURSORNAME: SQLUSMALLINT = 21;
pub const SQL_API_SQLSETENVATTR: SQLUSMALLINT = 1019;
pub const SQL_API_SQLSETPARAM: SQLUSMALLINT = 22;
pub const SQL_API_SQLSETSTMTOPTION: SQLUSMALLINT = 51;
pub const SQL_API_SQLSPECIALCOLUMNS: SQLUSMALLINT = 52;
pub const SQL_API_SQLSTATISTICS: SQLUSMALLINT = 53;
pub const SQL_API_SQLTABLES: SQLUSMALLINT = 54;
pub const SQL_API_SQLTRANSACT: SQLUSMALLINT = 23;

// Null handle sentinels (from <sql.h>)
pub const SQL_NULL_HENV: SQLHENV = std::ptr::null_mut();
pub const SQL_NULL_HDBC: SQLHDBC = std::ptr::null_mut();
pub const SQL_NULL_HSTMT: SQLHSTMT = std::ptr::null_mut();

// Diagnostics / messages
pub const SQL_MAX_MESSAGE_LENGTH: usize = 512;

// SQLSetConnectOption options and values (from <sqlext.h>)
pub const SQL_ACCESS_MODE: SQLUSMALLINT = 101;
pub const SQL_AUTOCOMMIT: SQLUSMALLINT = 102;
pub const SQL_MODE_READ_ONLY: SQLUINTEGER = 1;
pub const SQL_MODE_READ_WRITE: SQLUINTEGER = 0;
pub const SQL_AUTOCOMMIT_OFF: SQLUINTEGER = 0;
pub const SQL_AUTOCOMMIT_ON: SQLUINTEGER = 1;

// SQLDriverConnect fDriverCompletion values (from <sqlext.h>)
pub const SQL_DRIVER_NOPROMPT: SQLUSMALLINT = 0;
pub const SQL_DRIVER_COMPLETE: SQLUSMALLINT = 1;
pub const SQL_DRIVER_PROMPT: SQLUSMALLINT = 2;
pub const SQL_DRIVER_COMPLETE_REQUIRED: SQLUSMALLINT = 3;

// odbcinst prompt types (from <odbcinstext.h>), used by getproperties.c
pub const ODBCINST_PROMPTTYPE_TEXTEDIT: i32 = 0;
pub const ODBCINST_PROMPTTYPE_LISTBOX: i32 = 1;
pub const ODBCINST_PROMPTTYPE_COMBOBOX: i32 = 2;
pub const ODBCINST_PROMPTTYPE_FILENAME: i32 = 3;
pub const ODBCINST_PROMPTTYPE_HIDDEN: i32 = 4;
pub const ODBCINST_PROMPTTYPE_LABEL: i32 = 5;

// ---------------------------------------------------------------------------
// odbcinst property type (from <odbcinstext.h>), used by getproperties.c
// ---------------------------------------------------------------------------
pub const INI_MAX_PROPERTY_NAME: usize = 1000;
pub const INI_MAX_PROPERTY_VALUE: usize = 1000;

/// ODBCINSTPROPERTY / HODBCINSTPROPERTY from <odbcinstext.h>
#[repr(C)]
pub struct ODBCINSTPROPERTY {
    pub pNext: *mut ODBCINSTPROPERTY,
    pub szName: [c_char; INI_MAX_PROPERTY_NAME + 1],
    pub szValue: [c_char; INI_MAX_PROPERTY_VALUE + 1],
    pub nPromptType: i32,
    pub aPromptData: *mut *mut c_char,
    pub pszHelp: *mut c_char,
    pub bRefresh: i32,
    pub hDLL: *mut c_void,
    pub pWidget: *mut c_void,
    pub bEnabled: i32,
    pub nOrder: i32,
}
pub type HODBCINSTPROPERTY = *mut ODBCINSTPROPERTY;

// ---------------------------------------------------------------------------
// Driver internal structures (struct _henv / _hdbc / _hstmt / _sql_bind_info)
// ---------------------------------------------------------------------------

/// struct _henv
#[repr(C)]
pub struct _henv {
    pub connections: Vec<*mut _hdbc>,
    pub sqlState: [c_char; 6],
}

/// struct _hdbc
#[repr(C)]
pub struct _hdbc {
    pub henv: *mut _henv,
    pub sqlconn: *mut MdbSQL,
    pub params: *mut ConnectParams,
    pub statements: Vec<*mut _hstmt>,
    pub lastError: [c_char; 256],
    pub sqlState: [c_char; 6],
    pub locale: mdb_locale_t,
}

/// struct _hstmt
#[repr(C)]
pub struct _hstmt {
    pub sql: *mut MdbSQL,
    pub hdbc: *mut _hdbc,
    pub query: Vec<u8>,
    pub lastError: [c_char; 256],
    pub sqlState: [c_char; 6],
    pub ole_data: Vec<u8>,
    /// Owned list of column bindings (was a `*mut _sql_bind_info` C linked list).
    pub bind_columns: Vec<_sql_bind_info>,
    pub rows_affected: i32,
    pub positioned: bool,
    pub icol: i32,
    pub pos: i32,
    pub noscan: SQLULEN,
    pub row_bind_type: SQLULEN,
    pub metadata_id: SQLULEN,
    pub params: Vec<Option<_sql_param_info>>,
}

/// struct _sql_bind_info
///
/// Originally a node in a C-style linked list (had a `next: *mut _sql_bind_info`).
/// The list is now an owned `Vec<_sql_bind_info>` on `_hstmt`, so `next` is gone.
/// `column_lenbind` and `varaddr` remain raw: they point at the APPLICATION's
/// caller-supplied buffers (`pcbValue` / `rgbValue` from `SQLBindCol`).
#[repr(C)]
pub struct _sql_bind_info {
    pub column_number: i32,
    pub column_bindtype: i32,
    pub column_bindlen: SQLLEN,
    pub column_lenbind: *mut SQLLEN,
    pub varaddr: *mut c_char,
}

// Note: `_mdb_odbc_ascii2unicode` is declared in mdbodbc.h but defined in
// odbc.c; its stub lives in `crate::odbc::odbc`.

// ODBC statement attributes, metadata, and parameter constants.
pub const SQL_ATTR_CURSOR_TYPE: SQLINTEGER = 6;
pub const SQL_ATTR_CONCURRENCY: SQLINTEGER = 7;
pub const SQL_ATTR_CURSOR_SCROLLABLE: SQLINTEGER = -1;
pub const SQL_ATTR_CURSOR_SENSITIVITY: SQLINTEGER = -2;
pub const SQL_ATTR_ROW_ARRAY_SIZE: SQLINTEGER = 27;
pub const SQL_ROWSET_SIZE: SQLINTEGER = 9;
pub const SQL_ATTR_QUERY_TIMEOUT: SQLINTEGER = 0;
pub const SQL_ATTR_MAX_ROWS: SQLINTEGER = 1;
pub const SQL_ATTR_MAX_LENGTH: SQLINTEGER = 3;
pub const SQL_ATTR_KEYSET_SIZE: SQLINTEGER = 8;
pub const SQL_ATTR_RETRIEVE_DATA: SQLINTEGER = 11;
pub const SQL_ATTR_NOSCAN: SQLINTEGER = 2;
pub const SQL_ATTR_ROW_BIND_TYPE: SQLINTEGER = 5;
pub const SQL_ATTR_METADATA_ID: SQLINTEGER = 10014;
pub const SQL_ATTR_ASYNC_ENABLE: SQLINTEGER = 4;
pub const SQL_ATTR_USE_BOOKMARKS: SQLINTEGER = 12;
pub const SQL_ATTR_ROW_NUMBER: SQLINTEGER = 14;
pub const SQL_ATTR_APP_ROW_DESC: SQLINTEGER = 10010;
pub const SQL_ATTR_APP_PARAM_DESC: SQLINTEGER = 10011;
pub const SQL_ATTR_IMP_ROW_DESC: SQLINTEGER = 10012;
pub const SQL_ATTR_IMP_PARAM_DESC: SQLINTEGER = 10013;
pub const SQL_ATTR_ROWS_FETCHED_PTR: SQLINTEGER = 26;
pub const SQL_ATTR_ROW_STATUS_PTR: SQLINTEGER = 25;
pub const SQL_CURSOR_FORWARD_ONLY: SQLULEN = 0;
pub const SQL_CURSOR_STATIC: SQLULEN = 3;
pub const SQL_CURSOR_DYNAMIC: SQLULEN = 2;
pub const SQL_CURSOR_KEYSET_DRIVEN: SQLULEN = 1;
pub const SQL_CONCUR_READ_ONLY: SQLULEN = 1;
pub const SQL_CONCUR_LOCK: SQLULEN = 2;
pub const SQL_NONSCROLLABLE: SQLULEN = 0;
pub const SQL_SCROLLABLE: SQLULEN = 1;
pub const SQL_UNSPECIFIED: SQLULEN = 0;
pub const SQL_SENSITIVE: SQLULEN = 2;
pub const SQL_INSENSITIVE: SQLULEN = 1;
pub const SQL_RD_ON: SQLULEN = 1;
pub const SQL_RD_OFF: SQLULEN = 0;
pub const SQL_ASYNC_ENABLE_OFF: SQLULEN = 0;
pub const SQL_ASYNC_ENABLE_ON: SQLULEN = 1;
pub const SQL_UB_OFF: SQLULEN = 0;
pub const SQL_UB_ON: SQLULEN = 1;
pub const SQL_NOSCAN_ON: SQLULEN = 1;
pub const SQL_NOSCAN_OFF: SQLULEN = 0;
pub const SQL_BIND_BY_COLUMN: SQLULEN = 0;
pub const SQL_COLUMN_PRECISION: SQLUSMALLINT = 4;
pub const SQL_COLUMN_SCALE: SQLUSMALLINT = 5;
pub const SQL_COLUMN_NULLABLE: SQLUSMALLINT = 7;
pub const SQL_DESC_NULLABLE: SQLUSMALLINT = 1008;
pub const SQL_DESC_PRECISION: SQLUSMALLINT = 1005;
pub const SQL_DESC_SCALE: SQLUSMALLINT = 1006;
pub const SQL_DESC_BASE_COLUMN_NAME: SQLUSMALLINT = 22;
pub const SQL_DESC_BASE_TABLE_NAME: SQLUSMALLINT = 23;
pub const SQL_DESC_TABLE_NAME: SQLUSMALLINT = 15;
pub const SQL_COLUMN_TABLE_NAME: SQLUSMALLINT = 15;
pub const SQL_API_SQLDESCRIBEPARAM: SQLUSMALLINT = 58;
pub const SQL_API_SQLNUMPARAMS: SQLUSMALLINT = 63;
pub const SQL_API_SQLPRIMARYKEYS: SQLUSMALLINT = 65;
pub const SQL_API_SQLSETSTMTATTR: SQLUSMALLINT = 1020;
pub const SQL_CURSOR_TYPE: SQLUSMALLINT = 6;
pub const SQL_CONCURRENCY: SQLUSMALLINT = 7;
pub const SQL_ROW_NUMBER: SQLUSMALLINT = 14;
pub const SQL_BIND_TYPE: SQLUSMALLINT = 5;
pub const SQL_QUERY_TIMEOUT: SQLUSMALLINT = 0;
pub const SQL_MAX_ROWS: SQLUSMALLINT = 1;
pub const SQL_MAX_LENGTH: SQLUSMALLINT = 3;
pub const SQL_NOSCAN: SQLUSMALLINT = 2;
pub const SQL_KEYSET_SIZE: SQLUSMALLINT = 8;
pub const SQL_RETRIEVE_DATA: SQLUSMALLINT = 11;
pub const SQL_USE_BOOKMARKS: SQLUSMALLINT = 12;
pub const SQL_PARAM_INPUT: SQLSMALLINT = 1;
pub const SQL_PARAM_INPUT_OUTPUT: SQLSMALLINT = 2;
pub const SQL_PARAM_OUTPUT: SQLSMALLINT = 4;
pub const SQL_WCHAR: SQLSMALLINT = -8;
pub const SQL_WVARCHAR: SQLSMALLINT = -9;
pub const SQL_WLONGVARCHAR: SQLSMALLINT = -10;
pub const SQL_DATE: SQLSMALLINT = 9;
pub const SQL_TIME: SQLSMALLINT = 10;
pub const SQL_TIMESTAMP: SQLSMALLINT = 11;
pub const SQL_C_DATE: SQLSMALLINT = 9;
pub const SQL_C_TIME: SQLSMALLINT = 10;
pub const SQL_C_TIMESTAMP: SQLSMALLINT = 11;
pub const SQL_C_TYPE_DATE: SQLSMALLINT = 91;
pub const SQL_C_TYPE_TIME: SQLSMALLINT = 92;
pub const SQL_C_TYPE_TIMESTAMP: SQLSMALLINT = 93;
pub const SQL_DATA_AT_EXEC: SQLLEN = -2;
pub const SQL_LEN_DATA_AT_EXEC_OFFSET: SQLLEN = -100;
pub const SQL_SETPARAM_VALUE_MAX: SQLLEN = -1;

pub const SQL_MAX_NUMERIC_LEN: usize = 16;
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct SQL_NUMERIC_STRUCT {
    pub precision: SQLCHAR,
    pub scale: SQLSCHAR,
    pub sign: SQLCHAR,
    pub val: [SQLCHAR; SQL_MAX_NUMERIC_LEN],
}

/// Binding buffers remain owned by the application until reset or rebound.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct _sql_param_info {
    pub c_type: SQLSMALLINT,
    pub sql_type: SQLSMALLINT,
    pub column_size: SQLULEN,
    pub value: SQLPOINTER,
    pub buffer_length: SQLLEN,
    pub len_ind: *mut SQLLEN,
}
pub const SQL_DESC_LABEL: SQLUSMALLINT = SQL_COLUMN_LABEL;
pub const SQL_DESC_DISPLAY_SIZE: SQLUSMALLINT = SQL_COLUMN_DISPLAY_SIZE;
pub const SQL_DESC_TYPE_NAME: SQLUSMALLINT = SQL_COLUMN_TYPE_NAME;
pub const SQL_DESC_CONCISE_TYPE: SQLUSMALLINT = SQL_COLUMN_TYPE;
pub type SQLBIGINT = i64;
pub type SQLUBIGINT = u64;
pub type SQLDOUBLE = f64;
pub type SQLREAL = f32;
