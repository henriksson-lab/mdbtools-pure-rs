//! Translation of `src/odbc/odbc.c` - the ANSI ODBC entry points.

use std::os::raw::{c_char, c_int, c_uchar, c_uint, c_void};
use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
use crate::libmdb::data::*;
use crate::libmdb::table::*;
use crate::libmdb::catalog::*;
use crate::libmdb::worktable::*;
use crate::libmdb::write::*;
use crate::libmdb::iconv::*;
use crate::libmdb::money::*;
use crate::sql::mdbsql::*;
use crate::odbc::mdbodbc::*;
use crate::odbc::connectparams::*;

pub const NUM_TYPE_INFO_COLS: usize = 19;
pub const MAX_TYPE_INFO: usize = 11;

// ---------------------------------------------------------------------------
// local glib-ish helpers not present in fakeglib
// ---------------------------------------------------------------------------
unsafe fn g_malloc0(size: usize) -> *mut c_void {
    libc::calloc(1, size)
}
unsafe fn g_free(ptr: *mut c_void) {
    libc::free(ptr);
}
unsafe fn g_ascii_strcasecmp(s1: *const c_char, s2: *const c_char) -> c_int {
    libc::strcasecmp(s1, s2)
}
unsafe fn stderr_ptr() -> *mut libc::FILE {
    extern "C" {
        static mut stderr: *mut libc::FILE;
    }
    stderr
}

//#define TRACE(x) fprintf(stderr,"Function %s\n", x);
macro_rules! TRACE {
    ($x:expr) => {};
}

/// #define FILL_FIELD(f,v,s) mdb_fill_temp_field(f,v,s,0,0,0,0)
unsafe fn FILL_FIELD(f: *mut MdbField, v: *mut c_void, s: c_int) {
    mdb_fill_temp_field(f, v, s, 0, 0, 0, 0);
}

/// typedef struct { ... } TypeInfo;
#[repr(C)]
pub struct TypeInfo {
    pub type_name: *mut SQLCHAR,
    pub data_type: SQLSMALLINT,
    pub column_size: SQLINTEGER,
    pub literal_prefix: *mut SQLCHAR,
    pub literal_suffix: *mut SQLCHAR,
    pub create_params: *mut SQLCHAR,
    pub nullable: SQLSMALLINT,
    pub case_sensitive: SQLSMALLINT,
    pub searchable: SQLSMALLINT,
    pub unsigned_attribute: *mut SQLSMALLINT,
    pub fixed_prec_scale: SQLSMALLINT,
    pub auto_unique_value: SQLSMALLINT,
    pub local_type_name: *mut SQLCHAR,
    pub minimum_scale: SQLSMALLINT,
    pub maximum_scale: SQLSMALLINT,
    pub sql_data_type: SQLSMALLINT,
    pub sql_datetime_sub: *mut SQLSMALLINT,
    pub num_prec_radix: *mut SQLSMALLINT,
    pub interval_precision: *mut SQLSMALLINT,
}

/// TypeInfo type_info[] = { ... };
pub static mut type_info: [TypeInfo; MAX_TYPE_INFO] = [
    TypeInfo { type_name: c"text".as_ptr() as *mut SQLCHAR, data_type: SQL_VARCHAR, column_size: 255, literal_prefix: std::ptr::null_mut(), literal_suffix: std::ptr::null_mut(), create_params: std::ptr::null_mut(), nullable: SQL_TRUE as SQLSMALLINT, case_sensitive: SQL_TRUE as SQLSMALLINT, searchable: SQL_TRUE as SQLSMALLINT, unsigned_attribute: std::ptr::null_mut(), fixed_prec_scale: SQL_FALSE as SQLSMALLINT, auto_unique_value: SQL_FALSE as SQLSMALLINT, local_type_name: std::ptr::null_mut(), minimum_scale: 0, maximum_scale: 255, sql_data_type: SQL_VARCHAR, sql_datetime_sub: std::ptr::null_mut(), num_prec_radix: std::ptr::null_mut(), interval_precision: std::ptr::null_mut() },
    TypeInfo { type_name: c"memo".as_ptr() as *mut SQLCHAR, data_type: SQL_VARCHAR, column_size: 4096, literal_prefix: std::ptr::null_mut(), literal_suffix: std::ptr::null_mut(), create_params: std::ptr::null_mut(), nullable: SQL_TRUE as SQLSMALLINT, case_sensitive: SQL_TRUE as SQLSMALLINT, searchable: SQL_TRUE as SQLSMALLINT, unsigned_attribute: std::ptr::null_mut(), fixed_prec_scale: SQL_FALSE as SQLSMALLINT, auto_unique_value: SQL_FALSE as SQLSMALLINT, local_type_name: std::ptr::null_mut(), minimum_scale: 0, maximum_scale: 4096, sql_data_type: SQL_VARCHAR, sql_datetime_sub: std::ptr::null_mut(), num_prec_radix: std::ptr::null_mut(), interval_precision: std::ptr::null_mut() },
    TypeInfo { type_name: c"ole".as_ptr() as *mut SQLCHAR, data_type: SQL_VARCHAR, column_size: MDB_BIND_SIZE as SQLINTEGER, literal_prefix: std::ptr::null_mut(), literal_suffix: std::ptr::null_mut(), create_params: std::ptr::null_mut(), nullable: SQL_TRUE as SQLSMALLINT, case_sensitive: SQL_TRUE as SQLSMALLINT, searchable: SQL_TRUE as SQLSMALLINT, unsigned_attribute: std::ptr::null_mut(), fixed_prec_scale: SQL_FALSE as SQLSMALLINT, auto_unique_value: SQL_FALSE as SQLSMALLINT, local_type_name: std::ptr::null_mut(), minimum_scale: 0, maximum_scale: MDB_BIND_SIZE as SQLSMALLINT, sql_data_type: SQL_VARCHAR, sql_datetime_sub: std::ptr::null_mut(), num_prec_radix: std::ptr::null_mut(), interval_precision: std::ptr::null_mut() },
    TypeInfo { type_name: c"text".as_ptr() as *mut SQLCHAR, data_type: SQL_CHAR, column_size: 255, literal_prefix: std::ptr::null_mut(), literal_suffix: std::ptr::null_mut(), create_params: std::ptr::null_mut(), nullable: SQL_TRUE as SQLSMALLINT, case_sensitive: SQL_TRUE as SQLSMALLINT, searchable: SQL_TRUE as SQLSMALLINT, unsigned_attribute: std::ptr::null_mut(), fixed_prec_scale: SQL_FALSE as SQLSMALLINT, auto_unique_value: SQL_FALSE as SQLSMALLINT, local_type_name: std::ptr::null_mut(), minimum_scale: 0, maximum_scale: 255, sql_data_type: SQL_CHAR, sql_datetime_sub: std::ptr::null_mut(), num_prec_radix: std::ptr::null_mut(), interval_precision: std::ptr::null_mut() },
    TypeInfo { type_name: c"numeric".as_ptr() as *mut SQLCHAR, data_type: SQL_NUMERIC, column_size: 255, literal_prefix: std::ptr::null_mut(), literal_suffix: std::ptr::null_mut(), create_params: std::ptr::null_mut(), nullable: SQL_TRUE as SQLSMALLINT, case_sensitive: SQL_TRUE as SQLSMALLINT, searchable: SQL_TRUE as SQLSMALLINT, unsigned_attribute: std::ptr::null_mut(), fixed_prec_scale: SQL_FALSE as SQLSMALLINT, auto_unique_value: SQL_FALSE as SQLSMALLINT, local_type_name: std::ptr::null_mut(), minimum_scale: 0, maximum_scale: 255, sql_data_type: SQL_NUMERIC, sql_datetime_sub: std::ptr::null_mut(), num_prec_radix: std::ptr::null_mut(), interval_precision: std::ptr::null_mut() },
    TypeInfo { type_name: c"numeric".as_ptr() as *mut SQLCHAR, data_type: SQL_DECIMAL, column_size: 255, literal_prefix: std::ptr::null_mut(), literal_suffix: std::ptr::null_mut(), create_params: std::ptr::null_mut(), nullable: SQL_TRUE as SQLSMALLINT, case_sensitive: SQL_TRUE as SQLSMALLINT, searchable: SQL_TRUE as SQLSMALLINT, unsigned_attribute: std::ptr::null_mut(), fixed_prec_scale: SQL_FALSE as SQLSMALLINT, auto_unique_value: SQL_FALSE as SQLSMALLINT, local_type_name: std::ptr::null_mut(), minimum_scale: 0, maximum_scale: 255, sql_data_type: SQL_DECIMAL, sql_datetime_sub: std::ptr::null_mut(), num_prec_radix: std::ptr::null_mut(), interval_precision: std::ptr::null_mut() },
    TypeInfo { type_name: c"long integer".as_ptr() as *mut SQLCHAR, data_type: SQL_INTEGER, column_size: 4, literal_prefix: std::ptr::null_mut(), literal_suffix: std::ptr::null_mut(), create_params: std::ptr::null_mut(), nullable: SQL_TRUE as SQLSMALLINT, case_sensitive: SQL_TRUE as SQLSMALLINT, searchable: SQL_TRUE as SQLSMALLINT, unsigned_attribute: std::ptr::null_mut(), fixed_prec_scale: SQL_FALSE as SQLSMALLINT, auto_unique_value: SQL_TRUE as SQLSMALLINT, local_type_name: std::ptr::null_mut(), minimum_scale: 0, maximum_scale: 4, sql_data_type: SQL_INTEGER, sql_datetime_sub: std::ptr::null_mut(), num_prec_radix: std::ptr::null_mut(), interval_precision: std::ptr::null_mut() },
    TypeInfo { type_name: c"integer".as_ptr() as *mut SQLCHAR, data_type: SQL_SMALLINT, column_size: 4, literal_prefix: std::ptr::null_mut(), literal_suffix: std::ptr::null_mut(), create_params: std::ptr::null_mut(), nullable: SQL_TRUE as SQLSMALLINT, case_sensitive: SQL_TRUE as SQLSMALLINT, searchable: SQL_TRUE as SQLSMALLINT, unsigned_attribute: std::ptr::null_mut(), fixed_prec_scale: SQL_FALSE as SQLSMALLINT, auto_unique_value: SQL_TRUE as SQLSMALLINT, local_type_name: std::ptr::null_mut(), minimum_scale: 0, maximum_scale: 4, sql_data_type: SQL_SMALLINT, sql_datetime_sub: std::ptr::null_mut(), num_prec_radix: std::ptr::null_mut(), interval_precision: std::ptr::null_mut() },
    TypeInfo { type_name: c"integer".as_ptr() as *mut SQLCHAR, data_type: SQL_SMALLINT, column_size: 4, literal_prefix: std::ptr::null_mut(), literal_suffix: std::ptr::null_mut(), create_params: std::ptr::null_mut(), nullable: SQL_TRUE as SQLSMALLINT, case_sensitive: SQL_TRUE as SQLSMALLINT, searchable: SQL_TRUE as SQLSMALLINT, unsigned_attribute: std::ptr::null_mut(), fixed_prec_scale: SQL_FALSE as SQLSMALLINT, auto_unique_value: SQL_TRUE as SQLSMALLINT, local_type_name: std::ptr::null_mut(), minimum_scale: 0, maximum_scale: 4, sql_data_type: SQL_SMALLINT, sql_datetime_sub: std::ptr::null_mut(), num_prec_radix: std::ptr::null_mut(), interval_precision: std::ptr::null_mut() },
    TypeInfo { type_name: c"single".as_ptr() as *mut SQLCHAR, data_type: SQL_REAL, column_size: 4, literal_prefix: std::ptr::null_mut(), literal_suffix: std::ptr::null_mut(), create_params: std::ptr::null_mut(), nullable: SQL_TRUE as SQLSMALLINT, case_sensitive: SQL_TRUE as SQLSMALLINT, searchable: SQL_TRUE as SQLSMALLINT, unsigned_attribute: std::ptr::null_mut(), fixed_prec_scale: SQL_FALSE as SQLSMALLINT, auto_unique_value: SQL_TRUE as SQLSMALLINT, local_type_name: std::ptr::null_mut(), minimum_scale: 0, maximum_scale: 4, sql_data_type: SQL_REAL, sql_datetime_sub: std::ptr::null_mut(), num_prec_radix: std::ptr::null_mut(), interval_precision: std::ptr::null_mut() },
    TypeInfo { type_name: c"double".as_ptr() as *mut SQLCHAR, data_type: SQL_DOUBLE, column_size: 8, literal_prefix: std::ptr::null_mut(), literal_suffix: std::ptr::null_mut(), create_params: std::ptr::null_mut(), nullable: SQL_TRUE as SQLSMALLINT, case_sensitive: SQL_TRUE as SQLSMALLINT, searchable: SQL_TRUE as SQLSMALLINT, unsigned_attribute: std::ptr::null_mut(), fixed_prec_scale: SQL_FALSE as SQLSMALLINT, auto_unique_value: SQL_TRUE as SQLSMALLINT, local_type_name: std::ptr::null_mut(), minimum_scale: 0, maximum_scale: 8, sql_data_type: SQL_FLOAT, sql_datetime_sub: std::ptr::null_mut(), num_prec_radix: std::ptr::null_mut(), interval_precision: std::ptr::null_mut() },
];

const VERSION: &[u8] = b"1.0.1\0";

/// static void LogHandleError(struct _hdbc* dbc, const char* format, ...);
unsafe fn LogHandleError(dbc: *mut _hdbc, format: *const c_char, varargs: &[*const c_void]) {
    // variadic in C: vsnprintf(dbc->lastError, sizeof(dbc->lastError), format, argp);
    let buf = (*dbc).lastError.as_mut_ptr();
    let size = std::mem::size_of_val(&(*dbc).lastError);
    odbc_vsnprintf(buf, size, format, varargs);
}

/// static void LogStatementError(struct _hstmt* stmt, const char* format, ...);
unsafe fn LogStatementError(stmt: *mut _hstmt, format: *const c_char, varargs: &[*const c_void]) {
    // variadic in C: vsnprintf(stmt->lastError, sizeof(stmt->lastError), format, argp);
    let buf = (*stmt).lastError.as_mut_ptr();
    let size = std::mem::size_of_val(&(*stmt).lastError);
    odbc_vsnprintf(buf, size, format, varargs);
}

/// Best-effort variadic helper standing in for vsnprintf with the captured args.
unsafe fn odbc_vsnprintf(buf: *mut c_char, size: usize, format: *const c_char, varargs: &[*const c_void]) {
    // Faithful best-effort: forward the captured pointer-sized varargs to snprintf.
    match varargs.len() {
        0 => { libc::snprintf(buf, size, format); }
        1 => { libc::snprintf(buf, size, format, varargs[0]); }
        2 => { libc::snprintf(buf, size, format, varargs[0], varargs[1]); }
        3 => { libc::snprintf(buf, size, format, varargs[0], varargs[1], varargs[2]); }
        _ => { libc::snprintf(buf, size, format, varargs[0], varargs[1], varargs[2], varargs[3]); }
    }
}

/// static SQLRETURN do_connect (SQLHDBC hdbc, char *database);
unsafe fn do_connect(hdbc: SQLHDBC, database: *mut c_char) -> SQLRETURN {
    let dbc = hdbc as *mut _hdbc;

    if !mdb_sql_open((*dbc).sqlconn, database).is_null() {
        // ODBC requires ISO format dates, see
        // https://docs.microsoft.com/en-us/sql/relational-databases/native-client-odbc-date-time/datetime-data-type-conversions-odbc?view=sql-server-ver15
        mdb_set_date_fmt((*(*dbc).sqlconn).mdb, c"%F %H:%M:%S".as_ptr());
        mdb_set_shortdate_fmt((*(*dbc).sqlconn).mdb, c"%F".as_ptr());
        // Match formatting of REPID type values to MS Access ODBC driver
        mdb_set_repid_fmt((*(*dbc).sqlconn).mdb, MdbUuidFormat::MDB_NOBRACES_4_2_2_2_6);
        SQL_SUCCESS
    } else {
        SQL_ERROR
    }
}

/// size_t _mdb_odbc_ascii2unicode(struct _hdbc* dbc, const char *_in, size_t _in_len, SQLWCHAR *_out, size_t _out_count);
pub unsafe fn _mdb_odbc_ascii2unicode(
    dbc: *mut _hdbc,
    _in: *const c_char,
    _in_len: usize,
    _out: *mut SQLWCHAR,
    _out_count: usize,
) -> usize {
    extern "C" {
        fn mbstowcs(dest: *mut libc::wchar_t, src: *const c_char, n: libc::size_t) -> libc::size_t;
    }
    let w = libc::malloc(_out_count * std::mem::size_of::<libc::wchar_t>()) as *mut libc::wchar_t;
    let count: usize;
    // Non-Windows: locale_t oldlocale = uselocale(dbc->locale); count = mbstowcs(...); uselocale(oldlocale);
    let oldlocale = libc::uselocale((*dbc).locale as libc::locale_t);
    count = mbstowcs(w, _in, _out_count);
    libc::uselocale(oldlocale);
    let mut i = 0usize;
    while i < count {
        *_out.add(i) = *w.add(i) as SQLWCHAR;
        i += 1;
    }
    libc::free(w as *mut c_void);
    if count < _out_count {
        *_out.add(count) = 0;
    }
    count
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
    let mut database: *mut c_char;
    let params: *mut ConnectParams;
    let ret: SQLRETURN;

    TRACE!("SQLDriverConnect");
    libc::strcpy((*(hdbc as *mut _hdbc)).lastError.as_mut_ptr(), c"".as_ptr());

    params = (*(hdbc as *mut _hdbc)).params;

    if !ExtractDSN(params, szConnStrIn as *const gchar).is_null() {
        SetConnectString(params, szConnStrIn as *const gchar);
        database = GetConnectParam(params, c"Database".as_ptr());
        if database.is_null() {
            LogHandleError(hdbc as *mut _hdbc, c"Could not find Database parameter in '%s'".as_ptr(), &[szConnStrIn as *const c_void]);
            return SQL_ERROR;
        }
        ret = do_connect(hdbc, database);
        return ret;
    }
    database = ExtractDBQ(params, szConnStrIn as *const gchar);
    if !database.is_null() {
        ret = do_connect(hdbc, database);
        return ret;
    }
    LogHandleError(hdbc as *mut _hdbc, c"Could not find DSN nor DBQ in connect string '%s'".as_ptr(), &[szConnStrIn as *const c_void]);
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
        LogStatementError(stmt, c"Fetch type not supported in SQLExtendedFetch".as_ptr(), &[]);
        return SQL_ERROR;
    }
    if !pcrow.is_null() {
        *pcrow = 1;
    }
    if !rgfRowStatus.is_null() {
        *rgfRowStatus = SQL_SUCCESS as SQLUSMALLINT; /* what is the row status value? */
    }

    if mdb_fetch_row((*(*stmt).sql).cur_table) != 0 {
        let mut final_retval: SQLRETURN = SQL_SUCCESS;
        while !cur.is_null() && (final_retval == SQL_SUCCESS || final_retval == SQL_SUCCESS_WITH_INFO) {
            /* log error ? */
            let mut lenbind: SQLLEN = 0;
            let this_retval = SQLGetData(hstmt, (*cur).column_number as SQLUSMALLINT, (*cur).column_bindtype as SQLSMALLINT,
                    (*cur).varaddr as SQLPOINTER, (*cur).column_bindlen, &mut lenbind);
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
    let env: *mut _henv;
    let dbc: *mut _hdbc;

    TRACE!("SQLAllocConnect");
    env = henv as *mut _henv;
    dbc = g_malloc0(std::mem::size_of::<_hdbc>()) as *mut _hdbc;
    (*dbc).henv = env;
    g_ptr_array_add((*env).connections, dbc as *mut c_void);
    (*dbc).params = NewConnectParams();
    (*dbc).statements = g_ptr_array_new();
    (*dbc).sqlconn = mdb_sql_init();
    // Non-Windows: dbc->locale = newlocale(LC_CTYPE_MASK, "C.UTF-8", NULL);
    (*dbc).locale = libc::newlocale(libc::LC_CTYPE_MASK, c"C.UTF-8".as_ptr(), std::ptr::null_mut()) as mdb_locale_t;
    *phdbc = dbc as SQLHDBC;

    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLAllocEnv(SQLHENV *phenv);
pub unsafe fn SQLAllocEnv(phenv: *mut SQLHENV) -> SQLRETURN {
    let env: *mut _henv;

    TRACE!("SQLAllocEnv");
    env = g_malloc0(std::mem::size_of::<_henv>()) as *mut _henv;
    (*env).connections = g_ptr_array_new();
    *phenv = env as SQLHENV;
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLAllocStmt(SQLHDBC hdbc, SQLHSTMT *phstmt);
pub unsafe fn SQLAllocStmt(hdbc: SQLHDBC, phstmt: *mut SQLHSTMT) -> SQLRETURN {
    let dbc: *mut _hdbc;
    let stmt: *mut _hstmt;

    TRACE!("SQLAllocStmt");
    dbc = hdbc as *mut _hdbc;

    stmt = g_malloc0(std::mem::size_of::<_hstmt>()) as *mut _hstmt;
    (*stmt).hdbc = dbc;
    g_ptr_array_add((*dbc).statements, stmt as *mut c_void);
    (*stmt).sql = mdb_sql_init();
    (*(*stmt).sql).mdb = mdb_clone_handle((*(*dbc).sqlconn).mdb);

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
    let mut cur: *mut _sql_bind_info;
    let newitem: *mut _sql_bind_info;

    TRACE!("SQLBindCol");
    /* find available item in list */
    cur = (*stmt).bind_head;
    while !cur.is_null() {
        if (*cur).column_number == icol as c_int {
            break;
        }
        cur = (*cur).next;
    }
    /* if this is a repeat */
    if !cur.is_null() {
        (*cur).column_bindtype = fCType as c_int;
        (*cur).column_lenbind = pcbValue;
        (*cur).column_bindlen = cbValueMax;
        (*cur).varaddr = rgbValue as *mut c_char;
    } else {
        /* didn't find it create a new one */
        newitem = g_malloc0(std::mem::size_of::<_sql_bind_info>()) as *mut _sql_bind_info;
        (*newitem).column_number = icol as c_int;
        (*newitem).column_bindtype = fCType as c_int;
        (*newitem).column_bindlen = cbValueMax;
        (*newitem).column_lenbind = pcbValue;
        (*newitem).varaddr = rgbValue as *mut c_char;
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
    let database: *mut c_char;
    let params: *mut ConnectParams;
    let ret: SQLRETURN;

    TRACE!("SQLConnect");
    libc::strcpy((*(hdbc as *mut _hdbc)).lastError.as_mut_ptr(), c"".as_ptr());

    params = (*(hdbc as *mut _hdbc)).params;

    (*params).dsnName = g_string_assign((*params).dsnName, szDSN as *const gchar);

    database = GetConnectParam(params, c"Database".as_ptr());
    if database.is_null() {
        LogHandleError(hdbc as *mut _hdbc, c"Could not find Database parameter in '%s'".as_ptr(), &[szDSN as *const c_void]);
        return SQL_ERROR;
    }

    ret = do_connect(hdbc, database);
    ret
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
    let mut i: c_int;
    let stmt = hstmt as *mut _hstmt;
    let sql: *mut MdbSQL = (*stmt).sql;
    let sqlcol: *mut MdbSQLColumn;
    let mut col: *mut MdbColumn = std::ptr::null_mut();
    let table: *mut MdbTableDef;
    let mut ret: SQLRETURN;

    TRACE!("SQLDescribeCol");
    if (icol as c_int) < 1 || icol as c_uint > (*sql).num_columns {
        libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"07009".as_ptr()); // Invalid descriptor index
        return SQL_ERROR;
    }
    sqlcol = g_ptr_array_index((*sql).columns, (icol - 1) as usize) as *mut MdbSQLColumn;
    table = (*sql).cur_table;
    i = 0;
    while (i as c_uint) < (*table).num_cols {
        col = g_ptr_array_index((*table).columns, i as usize) as *mut MdbColumn;
        if g_ascii_strcasecmp((*sqlcol).name, (*col).name.as_ptr()) == 0 {
            break;
        }
        i += 1;
    }
    if i as c_uint == (*table).num_cols {
        libc::fprintf(stderr_ptr(), c"Column %s lost\n".as_ptr(), (*sqlcol).name);
        libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"07009".as_ptr()); // Invalid descriptor index
        return SQL_ERROR;
    }

    ret = SQL_SUCCESS;
    if !pcbColName.is_null() {
        *pcbColName = libc::strlen((*sqlcol).name) as SQLSMALLINT;
    }
    if !szColName.is_null() {
        if cbColNameMax < 0 {
            libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"HY090".as_ptr()); // Invalid string or buffer length
            return SQL_ERROR;
        }
        if libc::snprintf(szColName as *mut c_char, cbColNameMax as libc::size_t, c"%s".as_ptr(), (*sqlcol).name) + 1 > cbColNameMax as c_int {
            libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"01004".as_ptr()); // String data, right truncated
            ret = SQL_SUCCESS_WITH_INFO;
        }
    }
    if !pfSqlType.is_null() {
        *pfSqlType = _odbc_get_client_type(col);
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
    let mut i: c_int;
    let stmt: *mut _hstmt;
    let sql: *mut MdbSQL;
    let sqlcol: *mut MdbSQLColumn;
    let mut col: *mut MdbColumn = std::ptr::null_mut();
    let table: *mut MdbTableDef;
    let mut ret: SQLRETURN;

    TRACE!("SQLColAttributes");
    stmt = hstmt as *mut _hstmt;
    sql = (*stmt).sql;

    /* dont check column index for these */
    match fDescType {
        SQL_COLUMN_COUNT | SQL_DESC_COUNT => {
            *pfDesc = (*(*stmt).sql).num_columns as SQLLEN;
            return SQL_SUCCESS;
        }
        _ => {}
    }

    if (icol as c_int) < 1 || icol as c_uint > (*sql).num_columns {
        libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"07009".as_ptr()); // Invalid descriptor index
        return SQL_ERROR;
    }

    /* find the column */
    sqlcol = g_ptr_array_index((*sql).columns, (icol - 1) as usize) as *mut MdbSQLColumn;
    table = (*sql).cur_table;
    i = 0;
    while (i as c_uint) < (*table).num_cols {
        col = g_ptr_array_index((*table).columns, i as usize) as *mut MdbColumn;
        if g_ascii_strcasecmp((*sqlcol).name, (*col).name.as_ptr()) == 0 {
            break;
        }
        i += 1;
    }
    if i as c_uint == (*table).num_cols {
        libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"07009".as_ptr()); // Invalid descriptor index
        return SQL_ERROR;
    }

    // fprintf(stderr,"fDescType = %d\n", fDescType);
    ret = SQL_SUCCESS;
    match fDescType {
        SQL_COLUMN_NAME | SQL_DESC_NAME | SQL_COLUMN_LABEL /* = SQL_DESC_LABEL */ => {
            if cbDescMax < 0 {
                libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"HY090".as_ptr()); // Invalid string or buffer length
                return SQL_ERROR;
            }
            if libc::snprintf(rgbDesc as *mut c_char, cbDescMax as libc::size_t, c"%s".as_ptr(), (*sqlcol).name) + 1 > cbDescMax as c_int {
                libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"01004".as_ptr()); // String data, right truncated
                ret = SQL_SUCCESS_WITH_INFO;
            }
        }
        SQL_COLUMN_TYPE /* =SQL_DESC_CONCISE_TYPE */ => {
            //*pfDesc = SQL_CHAR;
            *pfDesc = _odbc_get_client_type(col) as SQLLEN;
        }
        SQL_COLUMN_TYPE_NAME => {
            let type_name = _odbc_get_client_type_name(col);
            if !type_name.is_null() {
                *pcbDesc = libc::snprintf(rgbDesc as *mut c_char, cbDescMax as libc::size_t, c"%s".as_ptr(), type_name) as SQLSMALLINT;
            }
        }
        SQL_COLUMN_LENGTH => {}
        SQL_COLUMN_DISPLAY_SIZE /* =SQL_DESC_DISPLAY_SIZE */ => {
            *pfDesc = mdb_col_disp_size(col) as SQLLEN;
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
            libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"HYC00".as_ptr()); // Driver not capable
            ret = SQL_ERROR;
        }
    }
    ret
}

/// SQLRETURN SQL_API SQLDisconnect(SQLHDBC hdbc);
pub unsafe fn SQLDisconnect(hdbc: SQLHDBC) -> SQLRETURN {
    let dbc: *mut _hdbc;

    TRACE!("SQLDisconnect");

    dbc = hdbc as *mut _hdbc;
    // Automatically close all statements:
    while (*(*dbc).statements).len != 0 {
        SQLFreeStmt(g_ptr_array_index((*dbc).statements, 0) as SQLHSTMT, SQL_DROP);
    }
    mdb_sql_close((*dbc).sqlconn);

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
    let mut src: *mut c_char = std::ptr::null_mut();
    let mut state: *mut c_char = std::ptr::null_mut();
    if !hstmt.is_null() {
        src = (*(hstmt as *mut _hstmt)).lastError.as_mut_ptr();
        state = (*(hstmt as *mut _hstmt)).sqlState.as_mut_ptr();
    } else if !hdbc.is_null() {
        src = (*(hdbc as *mut _hdbc)).lastError.as_mut_ptr();
        state = (*(hdbc as *mut _hdbc)).sqlState.as_mut_ptr();
    } else if !henv.is_null() {
        state = (*(henv as *mut _henv)).sqlState.as_mut_ptr();
    }

    if !state.is_null() {
        libc::strcpy(szSqlState as *mut c_char, state);
    }

    if !src.is_null() && *src != 0 {
        let l = libc::snprintf(szErrorMsg as *mut c_char, cbErrorMsgMax as libc::size_t, c"%s".as_ptr(), src);
        if !pcbErrorMsg.is_null() {
            *pcbErrorMsg = l as SQLSMALLINT;
        }
        if !pfNativeError.is_null() {
            *pfNativeError = 1;
        }

        result = SQL_SUCCESS;
        libc::strcpy(src, c"".as_ptr());
    }

    result
}

/// SQLRETURN SQL_API SQLExecute(SQLHSTMT hstmt);
pub unsafe fn SQLExecute(hstmt: SQLHSTMT) -> SQLRETURN {
    let stmt = hstmt as *mut _hstmt;

    TRACE!("SQLExecute");

    /* fprintf(stderr,"query = %s\n",stmt->query); */
    _odbc_fix_literals(stmt);

    mdb_sql_reset((*stmt).sql);

    mdb_sql_run_query((*stmt).sql, (*stmt).query.as_ptr());
    if mdb_sql_has_error((*stmt).sql) != 0 {
        LogStatementError(stmt, c"Couldn't parse SQL\n".as_ptr(), &[]);
        mdb_sql_reset((*stmt).sql);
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
    let mut cur: *mut _sql_bind_info;
    let mut next: *mut _sql_bind_info;

    TRACE!("unbind_columns");

    //Free the memory allocated for bound columns
    cur = (*stmt).bind_head;
    while !cur.is_null() {
        next = (*cur).next;
        g_free(cur as *mut c_void);
        cur = next;
    }
    (*stmt).bind_head = std::ptr::null_mut();
}

/// SQLRETURN SQLFetch(SQLHSTMT hstmt);
pub unsafe fn SQLFetch(hstmt: SQLHSTMT) -> SQLRETURN {
    let stmt = hstmt as *mut _hstmt;
    let mut cur = (*stmt).bind_head;
    TRACE!("SQLFetch");

    if (*(*stmt).sql).limit >= 0 && (*stmt).rows_affected == (*(*stmt).sql).limit {
        return SQL_NO_DATA_FOUND;
    }
    if mdb_fetch_row((*(*stmt).sql).cur_table) != 0 {
        let mut final_retval: SQLRETURN = SQL_SUCCESS;
        while !cur.is_null() && (final_retval == SQL_SUCCESS || final_retval == SQL_SUCCESS_WITH_INFO) {
            /* log error ? */
            let mut lenbind: SQLLEN = 0;
            let this_retval = SQLGetData(hstmt, (*cur).column_number as SQLUSMALLINT, (*cur).column_bindtype as SQLSMALLINT,
                    (*cur).varaddr as SQLPOINTER, (*cur).column_bindlen, &mut lenbind);
            if !(*cur).column_lenbind.is_null() {
                *(*cur).column_lenbind = lenbind;
            }
            if this_retval != SQL_SUCCESS {
                final_retval = this_retval;
            }
            cur = (*cur).next;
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
    let dbc = hdbc as *mut _hdbc;
    let env: *mut _henv;

    TRACE!("SQLFreeConnect");

    env = (*dbc).henv;

    if (*(*dbc).statements).len != 0 {
        // Function sequence error
        libc::strcpy((*dbc).sqlState.as_mut_ptr(), c"HY010".as_ptr());
        return SQL_ERROR;
    }
    if g_ptr_array_remove((*env).connections, dbc as gpointer) == 0 {
        return SQL_INVALID_HANDLE;
    }

    FreeConnectParams((*dbc).params);
    g_ptr_array_free((*dbc).statements, TRUE);
    mdb_sql_exit((*dbc).sqlconn);
    // Non-Windows: if (dbc->locale) freelocale(dbc->locale);
    if !(*dbc).locale.is_null() {
        libc::freelocale((*dbc).locale as libc::locale_t);
    }
    g_free(dbc as *mut c_void);

    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLFreeEnv(SQLHENV henv);
pub unsafe fn SQLFreeEnv(henv: SQLHENV) -> SQLRETURN {
    let env = henv as *mut _henv;

    TRACE!("SQLFreeEnv");

    if (*(*env).connections).len != 0 {
        // Function sequence error
        libc::strcpy((*env).sqlState.as_mut_ptr(), c"HY010".as_ptr());
        return SQL_ERROR;
    }
    g_ptr_array_free((*env).connections, TRUE);
    g_free(env as *mut c_void);

    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLFreeStmt(SQLHSTMT hstmt, SQLUSMALLINT fOption);
pub unsafe fn SQLFreeStmt(hstmt: SQLHSTMT, fOption: SQLUSMALLINT) -> SQLRETURN {
    let stmt = hstmt as *mut _hstmt;
    let dbc = (*stmt).hdbc as *mut _hdbc;

    TRACE!("SQLFreeStmt");
    libc::free((*stmt).ole_str as *mut c_void);
    (*stmt).ole_str = std::ptr::null_mut();
    if fOption == SQL_DROP {
        if g_ptr_array_remove((*dbc).statements, stmt as gpointer) == 0 {
            return SQL_INVALID_HANDLE;
        }
        mdb_sql_exit((*stmt).sql);
        unbind_columns(stmt);
        g_free(stmt as *mut c_void);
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
    let stmt = hstmt as *mut _hstmt;

    TRACE!("SQLNumResultCols");
    *pccol = (*(*stmt).sql).num_columns as SQLSMALLINT;
    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLPrepare(SQLHSTMT hstmt, SQLCHAR *szSqlStr, SQLINTEGER cbSqlStr);
pub unsafe fn SQLPrepare(
    hstmt: SQLHSTMT,
    szSqlStr: *mut SQLCHAR,
    cbSqlStr: SQLINTEGER,
) -> SQLRETURN {
    let stmt = hstmt as *mut _hstmt;
    let sqllen = _odbc_get_string_size(cbSqlStr, szSqlStr);

    TRACE!("SQLPrepare");

    libc::snprintf((*stmt).query.as_mut_ptr(), std::mem::size_of_val(&(*stmt).query), c"%.*s".as_ptr(), sqllen, szSqlStr as *mut c_char);

    SQL_SUCCESS
}

/// SQLRETURN SQL_API SQLRowCount(SQLHSTMT hstmt, SQLLEN *pcrow);
pub unsafe fn SQLRowCount(hstmt: SQLHSTMT, pcrow: *mut SQLLEN) -> SQLRETURN {
    let stmt = hstmt as *mut _hstmt;

    TRACE!("SQLRowCount");
    *pcrow = (*stmt).rows_affected as SQLLEN;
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
    let mdb: *mut MdbHandle = (*sql).mdb;
    let ttable: *mut MdbTableDef;
    let mut fields: [MdbField; 18] = std::mem::zeroed();
    let mut row_buffer: [c_uchar; MDB_PGSIZE] = std::mem::zeroed();
    let mut row_size: c_int;
    let mut i: c_uint;
    let mut j: c_uint;
    let mut k: c_uint;
    let mut entry: *mut MdbCatalogEntry;
    let mut table: *mut MdbTableDef;
    let mut col: *mut MdbColumn;
    let mut ts2: c_uint;
    let mut ts3: c_uint;
    let mut ts5: c_uint;
    let mut t2: [c_uchar; MDB_BIND_SIZE] = std::mem::zeroed();
    let mut t3: [c_uchar; MDB_BIND_SIZE] = std::mem::zeroed();
    let mut t5: [c_uchar; MDB_BIND_SIZE] = std::mem::zeroed();
    let mut nullable: SQLSMALLINT; /* SQL_NULLABLE or SQL_NO_NULLS */
    let mut datatype: SQLSMALLINT; /* For datetime, use concise data type */
    let mut sqldatatype: SQLSMALLINT; /* For datetime, use nonconcise data type */
    let mut ordinal: SQLINTEGER;

    TRACE!("SQLColumns");

    mdb_read_catalog(mdb, MDB_ANY);

    ttable = mdb_create_temp_table(mdb, c"#columns".as_ptr() as *mut c_char);
    mdb_sql_add_temp_col(sql, ttable, 0, c"TABLE_CAT".as_ptr() as *mut c_char, MDB_TEXT, 128, 0);
    mdb_sql_add_temp_col(sql, ttable, 1, c"TABLE_SCHEM".as_ptr() as *mut c_char, MDB_TEXT, 128, 0);
    mdb_sql_add_temp_col(sql, ttable, 2, c"TABLE_NAME".as_ptr() as *mut c_char, MDB_TEXT, 128, 0);
    mdb_sql_add_temp_col(sql, ttable, 3, c"COLUMN_NAME".as_ptr() as *mut c_char, MDB_TEXT, 128, 0);
    mdb_sql_add_temp_col(sql, ttable, 4, c"DATA_TYPE".as_ptr() as *mut c_char, MDB_INT, 0, 1);
    mdb_sql_add_temp_col(sql, ttable, 5, c"TYPE_NAME".as_ptr() as *mut c_char, MDB_TEXT, 128, 0);
    mdb_sql_add_temp_col(sql, ttable, 6, c"COLUMN_SIZE".as_ptr() as *mut c_char, MDB_LONGINT, 0, 1);
    mdb_sql_add_temp_col(sql, ttable, 7, c"BUFFER_LENGTH".as_ptr() as *mut c_char, MDB_LONGINT, 0, 1);
    mdb_sql_add_temp_col(sql, ttable, 8, c"DECIMAL_DIGITS".as_ptr() as *mut c_char, MDB_INT, 0, 1);
    mdb_sql_add_temp_col(sql, ttable, 9, c"NUM_PREC_RADIX".as_ptr() as *mut c_char, MDB_INT, 0, 1);
    mdb_sql_add_temp_col(sql, ttable, 10, c"NULLABLE".as_ptr() as *mut c_char, MDB_INT, 0, 1);
    mdb_sql_add_temp_col(sql, ttable, 11, c"REMARKS".as_ptr() as *mut c_char, MDB_TEXT, 254, 0);
    mdb_sql_add_temp_col(sql, ttable, 12, c"COLUMN_DEF".as_ptr() as *mut c_char, MDB_TEXT, 254, 0);
    mdb_sql_add_temp_col(sql, ttable, 13, c"SQL_DATA_TYPE".as_ptr() as *mut c_char, MDB_INT, 0, 1);
    mdb_sql_add_temp_col(sql, ttable, 14, c"SQL_DATETIME_SUB".as_ptr() as *mut c_char, MDB_INT, 0, 1);
    mdb_sql_add_temp_col(sql, ttable, 15, c"CHAR_OCTET_LENGTH".as_ptr() as *mut c_char, MDB_LONGINT, 0, 1);
    mdb_sql_add_temp_col(sql, ttable, 16, c"ORDINAL_POSITION".as_ptr() as *mut c_char, MDB_LONGINT, 0, 1);
    mdb_sql_add_temp_col(sql, ttable, 17, c"IS_NULLABLE".as_ptr() as *mut c_char, MDB_TEXT, 254, 0);
    mdb_temp_columns_end(ttable);

    i = 0;
    while i < (*mdb).num_catalog {
        entry = g_ptr_array_index((*mdb).catalog, i as usize) as *mut MdbCatalogEntry;
        /* TODO: Do more advanced matching */
        if (*entry).object_type != MDB_TABLE || g_ascii_strcasecmp(szTableName as *mut c_char, (*entry).object_name.as_ptr()) != 0 {
            i += 1;
            continue;
        }
        table = mdb_read_table(entry);
        if table.is_null() {
            LogStatementError(stmt, c"Could not read table '%s'".as_ptr(), &[szTableName as *const c_void]);
            return SQL_ERROR;
        }
        if mdb_read_columns(table).is_null() {
            LogStatementError(stmt, c"Could not read columns of table '%s'".as_ptr(), &[szTableName as *const c_void]);
            return SQL_ERROR;
        }
        j = 0;
        while j < (*table).num_cols {
            col = g_ptr_array_index((*table).columns, j as usize) as *mut MdbColumn;

            ts2 = mdb_ascii2unicode(mdb, (*table).name.as_ptr(), 0, t2.as_mut_ptr() as *mut c_char, std::mem::size_of_val(&t2)) as c_uint;
            ts3 = mdb_ascii2unicode(mdb, (*col).name.as_ptr(), 0, t3.as_mut_ptr() as *mut c_char, std::mem::size_of_val(&t3)) as c_uint;
            ts5 = mdb_ascii2unicode(mdb, _odbc_get_client_type_name(col), 0, t5.as_mut_ptr() as *mut c_char, std::mem::size_of_val(&t5)) as c_uint;

            nullable = SQL_NO_NULLS;
            datatype = _odbc_get_client_type(col);
            sqldatatype = _odbc_get_client_type(col);
            ordinal = (j + 1) as SQLINTEGER;

            /* Set all fields to NULL */
            k = 0;
            while k < 18 {
                FILL_FIELD(&mut fields[k as usize], std::ptr::null_mut(), 0);
                k += 1;
            }

            FILL_FIELD(&mut fields[2], t2.as_mut_ptr() as *mut c_void, ts2 as c_int);
            FILL_FIELD(&mut fields[3], t3.as_mut_ptr() as *mut c_void, ts3 as c_int);
            FILL_FIELD(&mut fields[4], &mut datatype as *mut SQLSMALLINT as *mut c_void, 0);
            FILL_FIELD(&mut fields[5], t5.as_mut_ptr() as *mut c_void, ts5 as c_int);
            FILL_FIELD(&mut fields[10], &mut nullable as *mut SQLSMALLINT as *mut c_void, 0);
            FILL_FIELD(&mut fields[13], &mut sqldatatype as *mut SQLSMALLINT as *mut c_void, 0);
            FILL_FIELD(&mut fields[16], &mut ordinal as *mut SQLINTEGER as *mut c_void, 0);

            row_size = mdb_pack_row(ttable, row_buffer.as_mut_ptr(), 18, fields.as_mut_ptr());
            mdb_add_row_to_pg(ttable, row_buffer.as_mut_ptr(), row_size);
            (*ttable).num_rows += 1;
            j += 1;
        }
        mdb_free_tabledef(table);
        i += 1;
    }
    (*sql).cur_table = ttable;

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
    let stmt: *mut _hstmt;
    let sql: *mut MdbSQL;
    let mdb: *mut MdbHandle;
    let sqlcol: *mut MdbSQLColumn;
    let mut col: *mut MdbColumn = std::ptr::null_mut();
    let table: *mut MdbTableDef;
    let mut i: c_int;
    let intValue: c_int;
    let mut fCType = fCType;

    TRACE!("SQLGetData");
    stmt = hstmt as *mut _hstmt;
    sql = (*stmt).sql;
    mdb = (*sql).mdb;

    if (icol as c_int) < 1 || icol as c_uint > (*sql).num_columns {
        libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"07009".as_ptr());
        return SQL_ERROR;
    }

    sqlcol = g_ptr_array_index((*sql).columns, (icol - 1) as usize) as *mut MdbSQLColumn;
    table = (*sql).cur_table;
    i = 0;
    while (i as c_uint) < (*table).num_cols {
        col = g_ptr_array_index((*table).columns, i as usize) as *mut MdbColumn;
        if g_ascii_strcasecmp((*sqlcol).name, (*col).name.as_ptr()) == 0 {
            break;
        }
        i += 1;
    }
    if i as c_uint == (*table).num_cols {
        return SQL_ERROR;
    }

    if icol as c_int != (*stmt).icol {
        (*stmt).icol = icol as c_int;
        (*stmt).pos = 0;
    }

    if rgbValue.is_null() {
        libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"HY009".as_ptr());
        return SQL_ERROR;
    }

    if (*col).col_type == MDB_BOOL {
        // bool cannot be null
        if fCType == SQL_C_CHAR {
            *(rgbValue as *mut SQLCHAR).add(0) = if (*col).cur_value_len != 0 { b'0' } else { b'1' };
            *(rgbValue as *mut SQLCHAR).add(1) = b'\0';
            if !pcbValue.is_null() {
                *pcbValue = std::mem::size_of::<SQLCHAR>() as SQLLEN;
            }
        } else if fCType == SQL_C_WCHAR {
            *(rgbValue as *mut SQLWCHAR).add(0) = if (*col).cur_value_len != 0 { b'0' as SQLWCHAR } else { b'1' as SQLWCHAR };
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
            libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"22002".as_ptr());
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
            if (*cur).column_number == icol as c_int {
                fCType = (*cur).column_bindtype as SQLSMALLINT;
                found = true;
                break;
            }
            cur = (*cur).next;
        }
        if !found {
            libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"07009".as_ptr());
            return SQL_ERROR;
        }
    }
    // found_bound_type:
    if fCType == SQL_C_DEFAULT {
        fCType = _odbc_get_client_type(col);
    }
    if fCType == SQL_C_CHAR || fCType == SQL_C_WCHAR {
        return get_data_to_c_char(hstmt, stmt, mdb, col, fCType, rgbValue, cbValueMax, pcbValue);
    }
    match (*col).col_type {
        MDB_BYTE | MDB_INT | MDB_LONGINT => {
            intValue = match (*col).col_type {
                MDB_BYTE => mdb_get_byte((*mdb).pg_buf.as_mut_ptr() as *mut c_void, (*col).cur_value_start) as c_int,
                MDB_INT => mdb_get_int16((*mdb).pg_buf.as_mut_ptr() as *mut c_void, (*col).cur_value_start) as c_int,
                _ /* MDB_LONGINT */ => mdb_get_int32((*mdb).pg_buf.as_mut_ptr() as *mut c_void, (*col).cur_value_start) as c_int,
            };
            // to_integer_type:
            match fCType {
                SQL_C_UTINYINT => {
                    if intValue < 0 || intValue > u8::MAX as c_int {
                        libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"22003".as_ptr()); // Numeric value out of range
                        return SQL_ERROR;
                    }
                    *(rgbValue as *mut SQLCHAR) = intValue as SQLCHAR;
                    if !pcbValue.is_null() {
                        *pcbValue = std::mem::size_of::<SQLCHAR>() as SQLLEN;
                    }
                }
                SQL_C_TINYINT | SQL_C_STINYINT => {
                    if intValue < i8::MIN as c_int || intValue > i8::MAX as c_int {
                        libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"22003".as_ptr()); // Numeric value out of range
                        return SQL_ERROR;
                    }
                    *(rgbValue as *mut SQLSCHAR) = intValue as SQLSCHAR;
                    if !pcbValue.is_null() {
                        *pcbValue = std::mem::size_of::<SQLSCHAR>() as SQLLEN;
                    }
                }
                SQL_C_USHORT | SQL_C_SHORT => {
                    if intValue < 0 || intValue > u16::MAX as c_int {
                        libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"22003".as_ptr()); // Numeric value out of range
                        return SQL_ERROR;
                    }
                    *(rgbValue as *mut SQLSMALLINT) = intValue as SQLSMALLINT;
                    if !pcbValue.is_null() {
                        *pcbValue = std::mem::size_of::<SQLSMALLINT>() as SQLLEN;
                    }
                }
                SQL_C_SSHORT => {
                    if intValue < i16::MIN as c_int || intValue > i16::MAX as c_int {
                        libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"22003".as_ptr()); // Numeric value out of range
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
                        libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"22003".as_ptr()); // Numeric value out of range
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
                    libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"HYC00".as_ptr()); // Not implemented
                    return SQL_ERROR;
                }
            }
        }
        // case MDB_MONEY: TODO
        MDB_FLOAT => {
            match fCType {
                SQL_C_FLOAT => {
                    *(rgbValue as *mut f32) = mdb_get_single((*mdb).pg_buf.as_mut_ptr() as *mut c_void, (*col).cur_value_start);
                    if !pcbValue.is_null() {
                        *pcbValue = std::mem::size_of::<f32>() as SQLLEN;
                    }
                }
                SQL_C_DOUBLE => {
                    *(rgbValue as *mut f64) = mdb_get_single((*mdb).pg_buf.as_mut_ptr() as *mut c_void, (*col).cur_value_start) as f64;
                    if !pcbValue.is_null() {
                        *pcbValue = std::mem::size_of::<f64>() as SQLLEN;
                    }
                }
                SQL_C_CHAR | SQL_C_WCHAR | SQL_C_STINYINT | SQL_C_UTINYINT | SQL_C_TINYINT
                | SQL_C_SBIGINT | SQL_C_UBIGINT | SQL_C_SSHORT | SQL_C_USHORT | SQL_C_SHORT
                | SQL_C_SLONG | SQL_C_ULONG | SQL_C_LONG | SQL_C_NUMERIC | SQL_C_BIT
                | SQL_C_BINARY | SQL_C_INTERVAL_YEAR_TO_MONTH | SQL_C_INTERVAL_DAY_TO_HOUR
                | SQL_C_INTERVAL_DAY_TO_MINUTE | SQL_C_INTERVAL_DAY_TO_SECOND
                | SQL_C_INTERVAL_HOUR_TO_MINUTE | SQL_C_INTERVAL_HOUR_TO_SECOND => {
                    libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"HYC00".as_ptr()); // Not implemented
                    return SQL_ERROR;
                }
                _ => {
                    libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"07006".as_ptr()); // Not allowed
                    return SQL_ERROR;
                }
            }
        }
        MDB_DOUBLE => {
            match fCType {
                SQL_C_DOUBLE => {
                    *(rgbValue as *mut f64) = mdb_get_double((*mdb).pg_buf.as_mut_ptr() as *mut c_void, (*col).cur_value_start);
                    if !pcbValue.is_null() {
                        *pcbValue = std::mem::size_of::<f64>() as SQLLEN;
                    }
                }
                SQL_C_CHAR | SQL_C_WCHAR | SQL_C_STINYINT | SQL_C_UTINYINT | SQL_C_TINYINT
                | SQL_C_SBIGINT | SQL_C_UBIGINT | SQL_C_SSHORT | SQL_C_USHORT | SQL_C_SHORT
                | SQL_C_SLONG | SQL_C_ULONG | SQL_C_LONG | SQL_C_NUMERIC | SQL_C_FLOAT
                | SQL_C_BIT | SQL_C_BINARY | SQL_C_INTERVAL_YEAR_TO_MONTH
                | SQL_C_INTERVAL_DAY_TO_HOUR | SQL_C_INTERVAL_DAY_TO_MINUTE
                | SQL_C_INTERVAL_DAY_TO_SECOND | SQL_C_INTERVAL_HOUR_TO_MINUTE
                | SQL_C_INTERVAL_HOUR_TO_SECOND => {
                    libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"HYC00".as_ptr()); // Not implemented
                    return SQL_ERROR;
                }
                _ => {
                    libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"07006".as_ptr()); // Not allowed
                    return SQL_ERROR;
                }
            }
        }
        // #if ODBCVER >= 0x0300 -- returns text if old odbc
        MDB_DATETIME => {
            let mut tmp_t: libc::tm = std::mem::zeroed();
            mdb_date_to_tm(mdb_get_double((*mdb).pg_buf.as_mut_ptr() as *mut c_void, (*col).cur_value_start), &mut tmp_t);

            if mdb_col_is_shortdate(col) != 0 {
                let mut sql_dt: DATE_STRUCT = std::mem::zeroed();
                sql_dt.year = (tmp_t.tm_year + 1900) as SQLSMALLINT;
                sql_dt.month = (tmp_t.tm_mon + 1) as SQLUSMALLINT;
                sql_dt.day = tmp_t.tm_mday as SQLUSMALLINT;
                *(rgbValue as *mut DATE_STRUCT) = sql_dt;
                if !pcbValue.is_null() {
                    *pcbValue = std::mem::size_of::<DATE_STRUCT>() as SQLLEN;
                }
            } else {
                let mut sql_ts: TIMESTAMP_STRUCT = std::mem::zeroed();
                sql_ts.year = (tmp_t.tm_year + 1900) as SQLSMALLINT;
                sql_ts.month = (tmp_t.tm_mon + 1) as SQLUSMALLINT;
                sql_ts.day = tmp_t.tm_mday as SQLUSMALLINT;
                sql_ts.hour = tmp_t.tm_hour as SQLUSMALLINT;
                sql_ts.minute = tmp_t.tm_min as SQLUSMALLINT;
                sql_ts.second = tmp_t.tm_sec as SQLUSMALLINT;
                sql_ts.fraction = 0;

                *(rgbValue as *mut TIMESTAMP_STRUCT) = sql_ts;
                if !pcbValue.is_null() {
                    *pcbValue = std::mem::size_of::<TIMESTAMP_STRUCT>() as SQLLEN;
                }
            }
        }
        MDB_OLE => {
            if cbValueMax < 0 {
                libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"HY090".as_ptr()); // Invalid string or buffer length
                return SQL_ERROR;
            }
            if (*stmt).pos == 0 {
                if !(*stmt).ole_str.is_null() {
                    libc::free((*stmt).ole_str as *mut c_void);
                }
                (*stmt).ole_str = mdb_ole_read_full(mdb, col, &mut (*stmt).ole_len) as *mut c_char;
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
            let total_size_remaining = (*stmt).ole_len as c_int - (*stmt).pos;
            let parts_remain = (cbValueMax as c_int) < total_size_remaining;
            let size_to_read_this_part = if parts_remain { cbValueMax as c_int } else { total_size_remaining };
            libc::memcpy(rgbValue, (*stmt).ole_str.add((*stmt).pos as usize) as *const c_void, size_to_read_this_part as usize);

            if parts_remain {
                (*stmt).pos += cbValueMax as c_int;
                libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"01004".as_ptr()); // truncated
                return SQL_SUCCESS_WITH_INFO;
            }
            (*stmt).pos = (*stmt).ole_len as c_int;
            libc::free((*stmt).ole_str as *mut c_void);
            (*stmt).ole_str = std::ptr::null_mut();
        }
        _ => {
            /* FIXME here we assume fCType == SQL_C_CHAR || fCType == SQL_C_WCHAR */
            // to_c_char:
            return get_data_to_c_char(hstmt, stmt, mdb, col, fCType, rgbValue, cbValueMax, pcbValue);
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
        libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"HY090".as_ptr()); // Invalid string or buffer length
        return SQL_ERROR;
    }
    let mut str_: *mut c_char;
    let mut wstr: *mut SQLWCHAR = std::ptr::null_mut();
    if (*col).col_type == MDB_NUMERIC {
        str_ = mdb_numeric_to_string(mdb, (*col).cur_value_start, (*col).col_scale, (*col).col_prec);
    } else {
        str_ = mdb_col_to_string(mdb, (*mdb).pg_buf.as_mut_ptr() as *mut c_void,
                (*col).cur_value_start, (*col).col_type, (*col).cur_value_len);
    }
    let mut len: usize = libc::strlen(str_);
    let mut charsize: usize = 1;
    if fCType == SQL_C_WCHAR {
        charsize = std::mem::size_of::<SQLWCHAR>();
        wstr = libc::calloc(len + 1, charsize) as *mut SQLWCHAR;
        len = _mdb_odbc_ascii2unicode((*(hstmt as *mut _hstmt)).hdbc, str_, len, wstr, len + 1);
    }

    if (*stmt).pos as usize >= len {
        libc::free(wstr as *mut c_void);
        libc::free(str_ as *mut c_void);
        return SQL_NO_DATA;
    }
    if !pcbValue.is_null() {
        *pcbValue = ((len - (*stmt).pos as usize) * charsize) as SQLLEN;
    }
    if cbValueMax == 0 {
        libc::free(wstr as *mut c_void);
        libc::free(str_ as *mut c_void);
        return SQL_SUCCESS_WITH_INFO;
    }

    let total_characters_remaining = len as c_int - (*stmt).pos;
    let parts_remain = (cbValueMax as c_int) / charsize as c_int - 1 < total_characters_remaining;
    let characters_to_read_this_part = if parts_remain { (cbValueMax as c_int) / charsize as c_int - 1 } else { total_characters_remaining };

    if !wstr.is_null() {
        libc::memcpy(rgbValue, wstr.add((*stmt).pos as usize) as *const c_void, characters_to_read_this_part as usize * std::mem::size_of::<SQLWCHAR>());
        *(rgbValue as *mut SQLWCHAR).add(characters_to_read_this_part as usize) = b'\0' as SQLWCHAR;
    } else {
        libc::memcpy(rgbValue, str_.add((*stmt).pos as usize) as *const c_void, characters_to_read_this_part as usize);
        *(rgbValue as *mut SQLCHAR).add(characters_to_read_this_part as usize) = b'\0';
    }

    libc::free(wstr as *mut c_void);
    wstr = std::ptr::null_mut();
    libc::free(str_ as *mut c_void);
    str_ = std::ptr::null_mut();

    if parts_remain {
        (*stmt).pos += characters_to_read_this_part;
        libc::strcpy((*stmt).sqlState.as_mut_ptr(), c"01004".as_ptr()); // truncated
        return SQL_SUCCESS_WITH_INFO;
    }
    (*stmt).pos = len as c_int;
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
            libc::memset(pfExists as *mut c_void, 0, SQL_API_ODBC3_ALL_FUNCTIONS_SIZE);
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
            libc::memset(pfExists as *mut c_void, 0, 100); // 100 by spec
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

        SQL_API_SQLALLOCCONNECT | SQL_API_SQLALLOCENV | SQL_API_SQLALLOCSTMT
        | SQL_API_SQLBINDCOL | SQL_API_SQLCANCEL | SQL_API_SQLCOLATTRIBUTE
        | SQL_API_SQLCOLUMNS | SQL_API_SQLCONNECT | SQL_API_SQLDATASOURCES
        | SQL_API_SQLDESCRIBECOL | SQL_API_SQLDISCONNECT | SQL_API_SQLERROR
        | SQL_API_SQLEXECDIRECT | SQL_API_SQLEXECUTE | SQL_API_SQLFETCH
        | SQL_API_SQLFREECONNECT | SQL_API_SQLFREEENV | SQL_API_SQLFREEHANDLE
        | SQL_API_SQLFREESTMT | SQL_API_SQLGETCONNECTOPTION | SQL_API_SQLGETCURSORNAME
        | SQL_API_SQLGETDATA | SQL_API_SQLGETFUNCTIONS | SQL_API_SQLGETINFO
        | SQL_API_SQLGETSTMTATTR | SQL_API_SQLGETSTMTOPTION | SQL_API_SQLGETTYPEINFO
        | SQL_API_SQLNUMRESULTCOLS | SQL_API_SQLPARAMDATA | SQL_API_SQLPREPARE
        | SQL_API_SQLPUTDATA | SQL_API_SQLROWCOUNT | SQL_API_SQLSETCONNECTOPTION
        | SQL_API_SQLSETCURSORNAME | SQL_API_SQLSETENVATTR | SQL_API_SQLSETPARAM
        | SQL_API_SQLSETSTMTOPTION | SQL_API_SQLSPECIALCOLUMNS | SQL_API_SQLSTATISTICS
        | SQL_API_SQLTABLES | SQL_API_SQLTRANSACT => {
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
                libc::memcpy(rgbInfoValue, c".".as_ptr() as *const c_void, 1);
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
                libc::memcpy(rgbInfoValue, c"\"".as_ptr() as *const c_void, 1);
            }
            if !pcbInfoValue.is_null() {
                *pcbInfoValue = 1;
            }
        }
        SQL_DBMS_NAME => {
            if !rgbInfoValue.is_null() {
                libc::snprintf(rgbInfoValue as *mut c_char, cbInfoValueMax as libc::size_t, c"%s".as_ptr(), c"MDBTOOLS".as_ptr());
            }
            if !pcbInfoValue.is_null() {
                *pcbInfoValue = b"MDBTOOLS\0".len() as SQLSMALLINT;
            }
        }
        SQL_DBMS_VER => {
            if !rgbInfoValue.is_null() {
                libc::snprintf(rgbInfoValue as *mut c_char, cbInfoValueMax as libc::size_t, c"%s".as_ptr(), VERSION.as_ptr() as *const c_char);
            }
            if !pcbInfoValue.is_null() {
                *pcbInfoValue = VERSION.len() as SQLSMALLINT;
            }
        }
        _ => {
            if !pcbInfoValue.is_null() {
                *pcbInfoValue = 0;
            }
            libc::strcpy((*(hdbc as *mut _hdbc)).sqlState.as_mut_ptr(), c"HYC00".as_ptr());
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
    let mdb: *mut MdbHandle = (*sql).mdb;
    let mut row_size: c_int;
    let mut row_buffer: [c_uchar; MDB_PGSIZE] = std::mem::zeroed();
    let mut ts0: c_uint;
    let mut ts3: c_uint;
    let mut ts4: c_uint;
    let mut ts5: c_uint;
    let mut ts12: c_uint;
    let mut t0: [c_uchar; MDB_BIND_SIZE] = std::mem::zeroed();
    let mut t3: [c_uchar; MDB_BIND_SIZE] = std::mem::zeroed();
    let mut t4: [c_uchar; MDB_BIND_SIZE] = std::mem::zeroed();
    let mut t5: [c_uchar; MDB_BIND_SIZE] = std::mem::zeroed();
    let mut t12: [c_uchar; MDB_BIND_SIZE] = std::mem::zeroed();
    let mut i: c_int;
    let mut fields: [MdbField; NUM_TYPE_INFO_COLS] = std::mem::zeroed();

    TRACE!("SQLGetTypeInfo");

    ttable = mdb_create_temp_table(mdb, c"#typeinfo".as_ptr() as *mut c_char);
    mdb_sql_add_temp_col(sql, ttable, 0, c"TYPE_NAME".as_ptr() as *mut c_char, MDB_TEXT, 30, 0);
    mdb_sql_add_temp_col(sql, ttable, 1, c"DATA_TYPE".as_ptr() as *mut c_char, MDB_INT, 0, 1);
    mdb_sql_add_temp_col(sql, ttable, 2, c"COLUMN_SIZE".as_ptr() as *mut c_char, MDB_LONGINT, 0, 1);
    mdb_sql_add_temp_col(sql, ttable, 3, c"LITERAL_PREFIX".as_ptr() as *mut c_char, MDB_TEXT, 30, 0);
    mdb_sql_add_temp_col(sql, ttable, 4, c"LITERAL_SUFFIX".as_ptr() as *mut c_char, MDB_TEXT, 30, 0);
    mdb_sql_add_temp_col(sql, ttable, 5, c"CREATE_PARAMS".as_ptr() as *mut c_char, MDB_TEXT, 30, 0);
    mdb_sql_add_temp_col(sql, ttable, 6, c"NULLABLE".as_ptr() as *mut c_char, MDB_INT, 0, 1);
    mdb_sql_add_temp_col(sql, ttable, 7, c"CASE_SENSITIVE".as_ptr() as *mut c_char, MDB_INT, 0, 1);
    mdb_sql_add_temp_col(sql, ttable, 8, c"SEARCHABLE".as_ptr() as *mut c_char, MDB_INT, 0, 1);
    mdb_sql_add_temp_col(sql, ttable, 9, c"UNSIGNED_ATTRIBUTE".as_ptr() as *mut c_char, MDB_INT, 0, 1);
    mdb_sql_add_temp_col(sql, ttable, 10, c"FIXED_PREC_SCALE".as_ptr() as *mut c_char, MDB_INT, 0, 1);
    mdb_sql_add_temp_col(sql, ttable, 11, c"AUTO_UNIQUE_VALUE".as_ptr() as *mut c_char, MDB_INT, 0, 1);
    mdb_sql_add_temp_col(sql, ttable, 12, c"LOCAL_TYPE_NAME".as_ptr() as *mut c_char, MDB_TEXT, 30, 0);
    mdb_sql_add_temp_col(sql, ttable, 13, c"MINIMUM_SCALE".as_ptr() as *mut c_char, MDB_INT, 0, 1);
    mdb_sql_add_temp_col(sql, ttable, 14, c"MAXIMUM_SCALE".as_ptr() as *mut c_char, MDB_INT, 0, 1);
    mdb_sql_add_temp_col(sql, ttable, 15, c"SQL_DATA_TYPE".as_ptr() as *mut c_char, MDB_INT, 0, 1);
    mdb_sql_add_temp_col(sql, ttable, 16, c"SQL_DATETIME_SUB".as_ptr() as *mut c_char, MDB_INT, 0, 1);
    mdb_sql_add_temp_col(sql, ttable, 17, c"NUM_PREC_RADIX".as_ptr() as *mut c_char, MDB_INT, 0, 1);
    mdb_sql_add_temp_col(sql, ttable, 18, c"INTERVAL_PRECISION".as_ptr() as *mut c_char, MDB_INT, 0, 1);
    mdb_temp_columns_end(ttable);

    i = 0;
    while (i as usize) < MAX_TYPE_INFO {
        let ti = &mut type_info[i as usize];
        if fSqlType != 0 && (fSqlType != ti.data_type) {
            i += 1;
            continue;
        }

        ts0 = mdb_ascii2unicode(mdb, ti.type_name as *mut c_char, 0, t0.as_mut_ptr() as *mut c_char, std::mem::size_of_val(&t0)) as c_uint;
        ts3 = mdb_ascii2unicode(mdb, ti.literal_prefix as *mut c_char, 0, t3.as_mut_ptr() as *mut c_char, std::mem::size_of_val(&t3)) as c_uint;
        ts4 = mdb_ascii2unicode(mdb, ti.literal_suffix as *mut c_char, 0, t4.as_mut_ptr() as *mut c_char, std::mem::size_of_val(&t4)) as c_uint;
        ts5 = mdb_ascii2unicode(mdb, ti.create_params as *mut c_char, 0, t5.as_mut_ptr() as *mut c_char, std::mem::size_of_val(&t5)) as c_uint;
        ts12 = mdb_ascii2unicode(mdb, ti.local_type_name as *mut c_char, 0, t12.as_mut_ptr() as *mut c_char, std::mem::size_of_val(&t12)) as c_uint;

        FILL_FIELD(&mut fields[0], t0.as_mut_ptr() as *mut c_void, ts0 as c_int);
        FILL_FIELD(&mut fields[1], &mut ti.data_type as *mut SQLSMALLINT as *mut c_void, 0);
        FILL_FIELD(&mut fields[2], &mut ti.column_size as *mut SQLINTEGER as *mut c_void, 0);
        FILL_FIELD(&mut fields[3], t3.as_mut_ptr() as *mut c_void, ts3 as c_int);
        FILL_FIELD(&mut fields[4], t4.as_mut_ptr() as *mut c_void, ts4 as c_int);
        FILL_FIELD(&mut fields[5], t5.as_mut_ptr() as *mut c_void, ts5 as c_int);
        FILL_FIELD(&mut fields[6], &mut ti.nullable as *mut SQLSMALLINT as *mut c_void, 0);
        FILL_FIELD(&mut fields[7], &mut ti.case_sensitive as *mut SQLSMALLINT as *mut c_void, 0);
        FILL_FIELD(&mut fields[8], &mut ti.searchable as *mut SQLSMALLINT as *mut c_void, 0);
        FILL_FIELD(&mut fields[9], ti.unsigned_attribute as *mut c_void, 0);
        FILL_FIELD(&mut fields[10], &mut ti.fixed_prec_scale as *mut SQLSMALLINT as *mut c_void, 0);
        FILL_FIELD(&mut fields[11], &mut ti.auto_unique_value as *mut SQLSMALLINT as *mut c_void, 0);
        FILL_FIELD(&mut fields[12], t12.as_mut_ptr() as *mut c_void, ts12 as c_int);
        FILL_FIELD(&mut fields[13], &mut ti.minimum_scale as *mut SQLSMALLINT as *mut c_void, 0);
        FILL_FIELD(&mut fields[14], &mut ti.maximum_scale as *mut SQLSMALLINT as *mut c_void, 0);
        FILL_FIELD(&mut fields[15], &mut ti.sql_data_type as *mut SQLSMALLINT as *mut c_void, 0);
        FILL_FIELD(&mut fields[16], ti.sql_datetime_sub as *mut c_void, 0);
        FILL_FIELD(&mut fields[17], ti.num_prec_radix as *mut c_void, 0);
        FILL_FIELD(&mut fields[18], ti.interval_precision as *mut c_void, 0);

        row_size = mdb_pack_row(ttable, row_buffer.as_mut_ptr(), NUM_TYPE_INFO_COLS as c_uint, fields.as_mut_ptr());
        mdb_add_row_to_pg(ttable, row_buffer.as_mut_ptr(), row_size);
        (*ttable).num_rows += 1;
        i += 1;
    }
    (*sql).cur_table = ttable;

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
    let mdb: *mut MdbHandle = (*sql).mdb;
    let ttable: *mut MdbTableDef;
    let mut fields: [MdbField; 5] = std::mem::zeroed();
    let mut entry: *mut MdbCatalogEntry;
    let mut row_buffer: [c_uchar; MDB_PGSIZE] = std::mem::zeroed();
    let table_types: [*const c_char; 3] = [c"TABLE".as_ptr(), c"SYSTEM TABLE".as_ptr(), c"VIEW".as_ptr()];
    let mut i: c_uint;
    let mut j: c_uint;
    let mut row_size: c_uint;
    let mut ttype: c_uint;
    let mut ts2: c_uint;
    let mut ts3: c_uint;
    let mut t2: [c_uchar; MDB_BIND_SIZE] = std::mem::zeroed();
    let mut t3: [c_uchar; MDB_BIND_SIZE] = std::mem::zeroed();

    TRACE!("SQLTables");

    mdb_read_catalog(mdb, MDB_ANY);

    ttable = mdb_create_temp_table(mdb, c"#tables".as_ptr() as *mut c_char);
    mdb_sql_add_temp_col(sql, ttable, 0, c"TABLE_CAT".as_ptr() as *mut c_char, MDB_TEXT, 128, 0);
    mdb_sql_add_temp_col(sql, ttable, 1, c"TABLE_SCHEM".as_ptr() as *mut c_char, MDB_TEXT, 128, 0);
    mdb_sql_add_temp_col(sql, ttable, 2, c"TABLE_NAME".as_ptr() as *mut c_char, MDB_TEXT, 128, 0);
    mdb_sql_add_temp_col(sql, ttable, 3, c"TABLE_TYPE".as_ptr() as *mut c_char, MDB_TEXT, 128, 0);
    mdb_sql_add_temp_col(sql, ttable, 4, c"REMARKS".as_ptr() as *mut c_char, MDB_TEXT, 254, 0);
    mdb_temp_columns_end(ttable);

    /* TODO: Sort the return list by TYPE, CAT, SCHEM, NAME */
    i = 0;
    while i < (*mdb).num_catalog {
        entry = g_ptr_array_index((*mdb).catalog, i as usize) as *mut MdbCatalogEntry;

        if mdb_is_user_table(entry) != 0 {
            ttype = 0;
        } else if mdb_is_system_table(entry) != 0 {
            ttype = 1;
        } else if (*entry).object_type == MDB_QUERY {
            ttype = 2;
        } else {
            i += 1;
            continue;
        }

        /* Set all fields to NULL */
        j = 0;
        while j < 5 {
            FILL_FIELD(&mut fields[j as usize], std::ptr::null_mut(), 0);
            j += 1;
        }

        ts2 = mdb_ascii2unicode(mdb, (*entry).object_name.as_ptr(), 0, t2.as_mut_ptr() as *mut c_char, std::mem::size_of_val(&t2)) as c_uint;
        ts3 = mdb_ascii2unicode(mdb, table_types[ttype as usize], 0, t3.as_mut_ptr() as *mut c_char, std::mem::size_of_val(&t3)) as c_uint;

        FILL_FIELD(&mut fields[2], t2.as_mut_ptr() as *mut c_void, ts2 as c_int);
        FILL_FIELD(&mut fields[3], t3.as_mut_ptr() as *mut c_void, ts3 as c_int);

        row_size = mdb_pack_row(ttable, row_buffer.as_mut_ptr(), 5, fields.as_mut_ptr()) as c_uint;
        mdb_add_row_to_pg(ttable, row_buffer.as_mut_ptr(), row_size as c_int);
        (*ttable).num_rows += 1;
        i += 1;
    }
    (*sql).cur_table = ttable;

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
unsafe fn _odbc_fix_literals(stmt: *mut _hstmt) -> c_int {
    let mut tmp: [c_char; 4096] = std::mem::zeroed();
    let mut s: *mut c_char;
    let mut d: *mut c_char;
    let mut p: *mut c_char;
    let mut i: c_int;
    let mut quoted: c_int = 0;
    let mut find_end: c_int = 0;
    let mut quote_char: c_char = b'\0' as c_char;

    s = (*stmt).query.as_mut_ptr();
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
                *d = *s;
                d = d.add(1);
                s = s.add(1);
            } else {
                /* printf("begin tag %.*s\n", i, s); */
                s = s.add(i as usize);
                find_end = 1;
            }
        } else {
            *d = *s;
            d = d.add(1);
            s = s.add(1);
        }
    }

    libc::snprintf((*stmt).query.as_mut_ptr(), std::mem::size_of_val(&(*stmt).query), c"%.*s".as_ptr(), (d as isize - tmp.as_mut_ptr() as isize) as c_int, tmp.as_ptr());

    0
}

/// static int _odbc_get_string_size(int size, SQLCHAR *str);
unsafe fn _odbc_get_string_size(size: c_int, str_: *mut SQLCHAR) -> c_int {
    if str_.is_null() {
        return 0;
    }
    if size == SQL_NTS {
        return libc::strlen(str_ as *const c_char) as c_int;
    } else {
        return size;
    }
}

/// static SQLSMALLINT _odbc_get_client_type(MdbColumn *col);
unsafe fn _odbc_get_client_type(col: *mut MdbColumn) -> SQLSMALLINT {
    match (*col).col_type {
        MDB_BOOL => return SQL_BIT,
        MDB_BYTE => return SQL_TINYINT,
        MDB_INT => return SQL_SMALLINT,
        MDB_LONGINT => return SQL_INTEGER,
        MDB_MONEY => return SQL_DECIMAL,
        MDB_FLOAT => return SQL_REAL,
        MDB_DOUBLE => return SQL_DOUBLE,
        MDB_DATETIME => {
            // #if ODBCVER >= 0x0300
            let format = mdb_col_get_prop(col, c"Format".as_ptr());
            if !format.is_null() && libc::strcmp(format, c"Short Date".as_ptr()) == 0 {
                return SQL_TYPE_DATE;
            } else {
                return SQL_TYPE_TIMESTAMP;
            }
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
unsafe fn _odbc_get_client_type_name(col: *mut MdbColumn) -> *const c_char {
    match (*col).col_type {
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
            libc::fprintf(stderr_ptr(), c"Unknown type for column %s: %d\n".as_ptr(), (*col).name.as_ptr(), (*col).col_type);
        }
    }
    std::ptr::null()
}
