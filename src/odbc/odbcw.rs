//! Translation of `src/odbc/odbcw.c` - the Unicode (W) ODBC entry points.

use std::os::raw::{c_char, c_int, c_void};
use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::sql::mdbsql::*;
use crate::odbc::mdbodbc::*;
use crate::odbc::odbc::{
    SQLColAttributes, SQLColumns, SQLConnect, SQLDescribeCol, SQLDriverConnect, SQLError,
    SQLExecDirect, SQLGetInfo, _mdb_odbc_ascii2unicode,
};

// TRACE(x) is a no-op macro in the original C.
macro_rules! TRACE {
    ($x:expr) => {};
}

/// static size_t unicode2ascii(struct _hdbc* dbc, const SQLWCHAR *_in, size_t _in_count, SQLCHAR *_out, size_t _out_len);
unsafe fn unicode2ascii(
    dbc: *mut _hdbc,
    _in: *const SQLWCHAR,
    _in_count: usize,
    _out: *mut SQLCHAR,
    _out_len: usize,
) -> usize {
    let w = libc::malloc((_in_count + 1) * std::mem::size_of::<libc::wchar_t>())
        as *mut libc::wchar_t;
    let mut i: usize;
    let mut count: usize;

    i = 0;
    while i < _in_count {
        *w.add(i) = *_in.add(i) as libc::wchar_t; // wchar_t might be larger than SQLWCHAR
        i += 1;
    }
    *w.add(_in_count) = 0;

    // Non-Windows path:
    // locale_t oldlocale = uselocale(dbc->locale);
    // count = wcstombs((char *)_out, w, _out_len);
    // uselocale(oldlocale);
    let oldlocale = libc::uselocale((*dbc).locale as libc::locale_t);
    count = libc::wcstombs(_out as *mut c_char, w, _out_len);
    libc::uselocale(oldlocale);

    libc::free(w as *mut c_void);
    if count == usize::MAX {
        return 0;
    }

    if count < _out_len {
        *_out.add(count) = b'\0';
    }

    count
}

/// static int sqlwlen(SQLWCHAR *p);
unsafe fn sqlwlen(p: *mut SQLWCHAR) -> c_int {
    let mut r: c_int = 0;
    let mut p = p;
    while *p != 0 {
        r += 1;
        p = p.add(1);
    }
    r
}

/// SQLRETURN SQL_API SQLDriverConnectW(SQLHDBC hdbc, SQLHWND hwnd, SQLWCHAR *szConnStrIn, SQLSMALLINT cbConnStrIn, SQLWCHAR *szConnStrOut, SQLSMALLINT cbConnStrOutMax, SQLSMALLINT *pcbConnStrOut, SQLUSMALLINT fDriverCompletion);
pub unsafe fn SQLDriverConnectW(
    hdbc: SQLHDBC,
    hwnd: SQLHWND,
    szConnStrIn: *mut SQLWCHAR,
    cbConnStrIn: SQLSMALLINT,
    szConnStrOut: *mut SQLWCHAR,
    cbConnStrOutMax: SQLSMALLINT,
    pcbConnStrOut: *mut SQLSMALLINT,
    fDriverCompletion: SQLUSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLDriverConnectW");
    let mut cbConnStrIn = cbConnStrIn;
    if cbConnStrIn as SQLINTEGER == SQL_NTS {
        cbConnStrIn = sqlwlen(szConnStrIn) as SQLSMALLINT;
    }
    {
        let mut l: usize = (cbConnStrIn as usize) * 4;
        let tmp = libc::malloc(l + 1) as *mut SQLCHAR;
        let ret: SQLRETURN;
        l = unicode2ascii(hdbc as *mut _hdbc, szConnStrIn, cbConnStrIn as usize, tmp, l);
        let _ = l;
        ret = SQLDriverConnect(
            hdbc,
            hwnd,
            tmp,
            SQL_NTS as SQLSMALLINT,
            std::ptr::null_mut(),
            0,
            pcbConnStrOut,
            fDriverCompletion,
        );
        libc::free(tmp as *mut c_void);
        if !szConnStrOut.is_null() && cbConnStrOutMax > 0 {
            *szConnStrOut = 0;
        }
        if !pcbConnStrOut.is_null() {
            *pcbConnStrOut = 0;
        }
        ret
    }
}

/// SQLRETURN SQL_API SQLConnectW(SQLHDBC hdbc, SQLWCHAR *szDSN, SQLSMALLINT cbDSN, SQLWCHAR *szUID, SQLSMALLINT cbUID, SQLWCHAR *szAuthStr, SQLSMALLINT cbAuthStr);
pub unsafe fn SQLConnectW(
    hdbc: SQLHDBC,
    szDSN: *mut SQLWCHAR,
    cbDSN: SQLSMALLINT,
    szUID: *mut SQLWCHAR,
    cbUID: SQLSMALLINT,
    szAuthStr: *mut SQLWCHAR,
    cbAuthStr: SQLSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLConnectW");
    let mut cbDSN = cbDSN;
    let mut cbUID = cbUID;
    let mut cbAuthStr = cbAuthStr;
    if cbDSN as SQLINTEGER == SQL_NTS {
        cbDSN = sqlwlen(szDSN) as SQLSMALLINT;
    }
    if cbUID as SQLINTEGER == SQL_NTS {
        cbUID = sqlwlen(szUID) as SQLSMALLINT;
    }
    if cbAuthStr as SQLINTEGER == SQL_NTS {
        cbAuthStr = sqlwlen(szAuthStr) as SQLSMALLINT;
    }
    {
        let mut l1: usize = (cbDSN as usize) * 4;
        let mut l2: usize = (cbUID as usize) * 4;
        let mut l3: usize = (cbAuthStr as usize) * 4;
        let tmp1 = libc::calloc(l1, 1) as *mut SQLCHAR;
        let tmp2 = libc::calloc(l2, 1) as *mut SQLCHAR;
        let tmp3 = libc::calloc(l3, 1) as *mut SQLCHAR;
        let ret: SQLRETURN;
        l1 = unicode2ascii(hdbc as *mut _hdbc, szDSN, cbDSN as usize, tmp1, l1);
        l2 = unicode2ascii(hdbc as *mut _hdbc, szUID, cbUID as usize, tmp2, l2);
        l3 = unicode2ascii(hdbc as *mut _hdbc, szAuthStr, cbAuthStr as usize, tmp3, l3);
        ret = SQLConnect(
            hdbc,
            tmp1,
            l1 as SQLSMALLINT,
            tmp2,
            l2 as SQLSMALLINT,
            tmp3,
            l3 as SQLSMALLINT,
        );
        libc::free(tmp1 as *mut c_void);
        libc::free(tmp2 as *mut c_void);
        libc::free(tmp3 as *mut c_void);
        ret
    }
}

/// SQLRETURN SQL_API SQLDescribeColW(SQLHSTMT hstmt, SQLUSMALLINT icol, SQLWCHAR *szColName, SQLSMALLINT cbColNameMax, SQLSMALLINT *pcbColName, SQLSMALLINT *pfSqlType, SQLULEN *pcbColDef, SQLSMALLINT *pibScale, SQLSMALLINT *pfNullable);
pub unsafe fn SQLDescribeColW(
    hstmt: SQLHSTMT,
    icol: SQLUSMALLINT,
    szColName: *mut SQLWCHAR,
    cbColNameMax: SQLSMALLINT,
    pcbColName: *mut SQLSMALLINT,
    pfSqlType: *mut SQLSMALLINT,
    pcbColDef: *mut SQLULEN,
    pibScale: *mut SQLSMALLINT,
    pfNullable: *mut SQLSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLDescribeColW");
    let mut cbColNameMax = cbColNameMax;
    if cbColNameMax as SQLINTEGER == SQL_NTS {
        cbColNameMax = sqlwlen(szColName) as SQLSMALLINT;
    }
    {
        let mut l: usize = (cbColNameMax as usize) * 4 + 1;
        let tmp = libc::calloc(l, 1) as *mut SQLCHAR;
        let ret: SQLRETURN = SQLDescribeCol(
            hstmt,
            icol,
            tmp,
            l as SQLSMALLINT,
            &mut l as *mut usize as *mut SQLSMALLINT,
            pfSqlType,
            pcbColDef,
            pibScale,
            pfNullable,
        );
        *pcbColName = _mdb_odbc_ascii2unicode(
            (*(hstmt as *mut _hstmt)).hdbc,
            tmp as *const c_char,
            l,
            szColName,
            cbColNameMax as usize,
        ) as SQLSMALLINT;
        libc::free(tmp as *mut c_void);
        ret
    }
}

/// SQLRETURN SQL_API SQLColAttributesW(SQLHSTMT hstmt, SQLUSMALLINT icol, SQLUSMALLINT fDescType, SQLPOINTER rgbDesc, SQLSMALLINT cbDescMax, SQLSMALLINT *pcbDesc, SQLLEN *pfDesc);
pub unsafe fn SQLColAttributesW(
    hstmt: SQLHSTMT,
    icol: SQLUSMALLINT,
    fDescType: SQLUSMALLINT,
    rgbDesc: SQLPOINTER,
    cbDescMax: SQLSMALLINT,
    pcbDesc: *mut SQLSMALLINT,
    pfDesc: *mut SQLLEN,
) -> SQLRETURN {
    TRACE!("SQLColAttributesW");
    if fDescType != SQL_COLUMN_NAME && fDescType != SQL_COLUMN_LABEL {
        SQLColAttributes(hstmt, icol, fDescType, rgbDesc, cbDescMax, pcbDesc, pfDesc)
    } else {
        let mut l: usize = (cbDescMax as usize) * 4 + 1;
        let tmp = libc::calloc(l, 1) as *mut SQLCHAR;
        let ret: SQLRETURN = SQLColAttributes(
            hstmt,
            icol,
            fDescType,
            tmp as SQLPOINTER,
            l as SQLSMALLINT,
            &mut l as *mut usize as *mut SQLSMALLINT,
            pfDesc,
        );
        *pcbDesc = _mdb_odbc_ascii2unicode(
            (*(hstmt as *mut _hstmt)).hdbc,
            tmp as *const c_char,
            l,
            rgbDesc as *mut SQLWCHAR,
            cbDescMax as usize,
        ) as SQLSMALLINT;
        libc::free(tmp as *mut c_void);
        ret
    }
}

/// SQLRETURN SQL_API SQLErrorW(SQLHENV henv, SQLHDBC hdbc, SQLHSTMT hstmt, SQLWCHAR *szSqlState, SQLINTEGER *pfNativeError, SQLWCHAR *szErrorMsg, SQLSMALLINT cbErrorMsgMax, SQLSMALLINT *pcbErrorMsg);
pub unsafe fn SQLErrorW(
    henv: SQLHENV,
    hdbc: SQLHDBC,
    hstmt: SQLHSTMT,
    szSqlState: *mut SQLWCHAR,
    pfNativeError: *mut SQLINTEGER,
    szErrorMsg: *mut SQLWCHAR,
    cbErrorMsgMax: SQLSMALLINT,
    pcbErrorMsg: *mut SQLSMALLINT,
) -> SQLRETURN {
    let mut szSqlState8: [SQLCHAR; 6] = [0; 6];
    // VLA in C: SQLCHAR szErrorMsg8[3*cbErrorMsgMax+1];
    let msg8_len: usize = (3 * cbErrorMsgMax as isize + 1) as usize;
    let szErrorMsg8 = libc::calloc(msg8_len, 1) as *mut SQLCHAR;
    let mut pcbErrorMsg8: SQLSMALLINT = 0;
    let result: SQLRETURN;

    TRACE!("SQLErrorW");

    result = SQLError(
        henv,
        hdbc,
        hstmt,
        szSqlState8.as_mut_ptr(),
        pfNativeError,
        szErrorMsg8,
        (3 * cbErrorMsgMax + 1) as SQLSMALLINT,
        &mut pcbErrorMsg8,
    );
    if result == SQL_SUCCESS {
        let dbc: *mut _hdbc = if !hstmt.is_null() {
            (*(hstmt as *mut _hstmt)).hdbc
        } else {
            hdbc as *mut _hdbc
        };
        let pcb: usize;
        _mdb_odbc_ascii2unicode(
            dbc,
            szSqlState8.as_ptr() as *const c_char,
            std::mem::size_of_val(&szSqlState8),
            szSqlState,
            std::mem::size_of_val(&szSqlState8),
        );
        pcb = _mdb_odbc_ascii2unicode(
            dbc,
            szErrorMsg8 as *const c_char,
            pcbErrorMsg8 as usize,
            szErrorMsg,
            cbErrorMsgMax as usize,
        );
        if !pcbErrorMsg.is_null() {
            *pcbErrorMsg = pcb as SQLSMALLINT;
        }
    }
    libc::free(szErrorMsg8 as *mut c_void);
    result
}

/// SQLRETURN SQL_API SQLExecDirectW(SQLHSTMT hstmt, SQLWCHAR *szSqlStr, SQLINTEGER cbSqlStr);
pub unsafe fn SQLExecDirectW(
    hstmt: SQLHSTMT,
    szSqlStr: *mut SQLWCHAR,
    cbSqlStr: SQLINTEGER,
) -> SQLRETURN {
    TRACE!("SQLExecDirectW");
    let mut cbSqlStr = cbSqlStr;
    if cbSqlStr == SQL_NTS {
        cbSqlStr = sqlwlen(szSqlStr);
    }
    {
        let mut l: usize = (cbSqlStr as usize) * 4;
        let tmp = libc::calloc(l, 1) as *mut SQLCHAR;
        let ret: SQLRETURN;
        l = unicode2ascii(
            (*(hstmt as *mut _hstmt)).hdbc,
            szSqlStr,
            cbSqlStr as usize,
            tmp,
            l,
        );
        ret = SQLExecDirect(hstmt, tmp, l as SQLINTEGER);
        TRACE!("SQLExecDirectW end");
        libc::free(tmp as *mut c_void);
        ret
    }
}

/// SQLRETURN SQL_API SQLColumnsW(SQLHSTMT hstmt, SQLWCHAR *szCatalogName, SQLSMALLINT cbCatalogName, SQLWCHAR *szSchemaName, SQLSMALLINT cbSchemaName, SQLWCHAR *szTableName, SQLSMALLINT cbTableName, SQLWCHAR *szColumnName, SQLSMALLINT cbColumnName);
pub unsafe fn SQLColumnsW(
    hstmt: SQLHSTMT,
    szCatalogName: *mut SQLWCHAR,
    cbCatalogName: SQLSMALLINT,
    szSchemaName: *mut SQLWCHAR,
    cbSchemaName: SQLSMALLINT,
    szTableName: *mut SQLWCHAR,
    cbTableName: SQLSMALLINT,
    szColumnName: *mut SQLWCHAR,
    cbColumnName: SQLSMALLINT,
) -> SQLRETURN {
    let mut cbTableName = cbTableName;
    if cbTableName as SQLINTEGER == SQL_NTS {
        cbTableName = sqlwlen(szTableName) as SQLSMALLINT;
    }
    {
        let mut l: usize = (cbTableName as usize) * 4;
        let tmp = libc::calloc(l, 1) as *mut SQLCHAR;
        let ret: SQLRETURN;
        l = unicode2ascii(
            (*(hstmt as *mut _hstmt)).hdbc,
            szTableName,
            cbTableName as usize,
            tmp,
            l,
        );
        ret = SQLColumns(
            hstmt,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            0,
            tmp,
            l as SQLSMALLINT,
            std::ptr::null_mut(),
            0,
        );
        libc::free(tmp as *mut c_void);
        ret
    }
}

/// SQLRETURN SQL_API SQLGetInfoW(SQLHDBC hdbc, SQLUSMALLINT fInfoType, SQLPOINTER rgbInfoValue, SQLSMALLINT cbInfoValueMax, SQLSMALLINT *pcbInfoValue);
pub unsafe fn SQLGetInfoW(
    hdbc: SQLHDBC,
    fInfoType: SQLUSMALLINT,
    rgbInfoValue: SQLPOINTER,
    cbInfoValueMax: SQLSMALLINT,
    pcbInfoValue: *mut SQLSMALLINT,
) -> SQLRETURN {
    TRACE!("SQLGetInfoW");

    if fInfoType == SQL_MAX_STATEMENT_LEN
        || fInfoType == SQL_SCHEMA_USAGE
        || fInfoType == SQL_CATALOG_LOCATION
    {
        return SQLGetInfo(hdbc, fInfoType, rgbInfoValue, cbInfoValueMax, pcbInfoValue);
    }

    let mut l: usize = (cbInfoValueMax as usize) * 4 + 1;
    let tmp = libc::calloc(l, 1) as *mut SQLCHAR;
    let ret: SQLRETURN = SQLGetInfo(
        hdbc,
        fInfoType,
        tmp as SQLPOINTER,
        l as SQLSMALLINT,
        &mut l as *mut usize as *mut SQLSMALLINT,
    );
    let pcb: usize = _mdb_odbc_ascii2unicode(
        hdbc as *mut _hdbc,
        tmp as *const c_char,
        l,
        rgbInfoValue as *mut SQLWCHAR,
        cbInfoValueMax as usize,
    );
    if !pcbInfoValue.is_null() {
        *pcbInfoValue = pcb as SQLSMALLINT;
    }
    libc::free(tmp as *mut c_void);
    ret
}
