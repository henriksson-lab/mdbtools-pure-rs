//! Translation of `src/odbc/odbcw.c` - the Unicode (W) ODBC entry points.

use crate::odbc::mdbodbc::*;
use crate::odbc::odbc::*;
use std::ptr::null_mut;

/// Produce a terminated UTF-8 argument even for explicit-length input.
unsafe fn utf8(p: *mut u16, len: i32) -> Result<Vec<u8>, SQLRETURN> {
    if p.is_null() {
        return Err(SQL_ERROR);
    }
    let n = if len == SQL_NTS {
        let mut i = 0;
        while p.add(i).read_unaligned() != 0 {
            i += 1
        }
        i
    } else {
        usize::try_from(len).map_err(|_| SQL_ERROR)?
    };
    let units = std::slice::from_raw_parts(p, n);
    let mut b = String::from_utf16_lossy(units).into_bytes();
    b.push(0);
    Ok(b)
}

unsafe fn wide_output(
    src: &[u8],
    out: *mut u16,
    capacity: i16,
    len: *mut i16,
    unit: i16,
) -> SQLRETURN {
    if capacity < 0 {
        return SQL_ERROR;
    }
    let end = src.iter().position(|&b| b == 0).unwrap_or(src.len());
    let units: Vec<_> = String::from_utf8_lossy(&src[..end])
        .encode_utf16()
        .collect();
    if !len.is_null() {
        *len = (units.len() * unit as usize).min(i16::MAX as usize) as i16
    }
    let count = (capacity / unit) as usize;
    write_wide(out, count, &units);
    if !out.is_null() && count <= units.len() {
        SQL_SUCCESS_WITH_INFO
    } else {
        SQL_SUCCESS
    }
}

unsafe fn stmt_output(
    handle: SQLHSTMT,
    src: &[u8],
    out: *mut u16,
    capacity: i16,
    len: *mut i16,
    unit: i16,
) -> SQLRETURN {
    let Some(stmt) = handle.cast::<_hstmt>().as_mut() else {
        return SQL_INVALID_HANDLE;
    };
    let rc = wide_output(src, out, capacity, len, unit);
    if rc == SQL_SUCCESS_WITH_INFO {
        statement_error(stmt, "01004", "String data, right truncated");
    }
    if rc == SQL_ERROR {
        statement_error(stmt, "HY090", "Invalid buffer length");
    }
    rc
}

/// SQLRETURN SQL_API SQLDriverConnectW(SQLHDBC hdbc, SQLHWND hwnd, SQLWCHAR *szConnStrIn, SQLSMALLINT cbConnStrIn, SQLWCHAR *szConnStrOut, SQLSMALLINT cbConnStrOutMax, SQLSMALLINT *pcbConnStrOut, SQLUSMALLINT fDriverCompletion);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
/// Inputs with SQL_NTS length must be NUL-terminated.
#[allow(clippy::too_many_arguments)] // Preserve the ODBC signature.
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
    let Ok(mut b) = utf8(szConnStrIn, cbConnStrIn.into()) else {
        return SQL_ERROR;
    };
    if cbConnStrOutMax < 0 {
        return SQL_ERROR;
    }
    if !szConnStrOut.is_null() && cbConnStrOutMax > 0 {
        *szConnStrOut = 0
    }
    if !pcbConnStrOut.is_null() {
        *pcbConnStrOut = 0
    }
    SQLDriverConnect(
        hdbc,
        hwnd,
        b.as_mut_ptr(),
        SQL_NTS as i16,
        null_mut(),
        0,
        null_mut(),
        fDriverCompletion,
    )
}

/// SQLRETURN SQL_API SQLConnectW(SQLHDBC hdbc, SQLWCHAR *szDSN, SQLSMALLINT cbDSN, SQLWCHAR *szUID, SQLSMALLINT cbUID, SQLWCHAR *szAuthStr, SQLSMALLINT cbAuthStr);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
/// Inputs with SQL_NTS length must be NUL-terminated.
pub unsafe fn SQLConnectW(
    hdbc: SQLHDBC,
    szDSN: *mut SQLWCHAR,
    cbDSN: SQLSMALLINT,
    szUID: *mut SQLWCHAR,
    cbUID: SQLSMALLINT,
    szAuthStr: *mut SQLWCHAR,
    cbAuthStr: SQLSMALLINT,
) -> SQLRETURN {
    let Ok(mut b) = utf8(szDSN, cbDSN.into()) else {
        return SQL_ERROR;
    };
    SQLConnect(
        hdbc,
        b.as_mut_ptr(),
        SQL_NTS as i16,
        null_mut(),
        0,
        null_mut(),
        0,
    )
}

/// SQLRETURN SQL_API SQLDescribeColW(SQLHSTMT hstmt, SQLUSMALLINT icol, SQLWCHAR *szColName, SQLSMALLINT cbColNameMax, SQLSMALLINT *pcbColName, SQLSMALLINT *pfSqlType, SQLULEN *pcbColDef, SQLSMALLINT *pibScale, SQLSMALLINT *pfNullable);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
/// Inputs with SQL_NTS length must be NUL-terminated.
#[allow(clippy::too_many_arguments)] // Preserve the ODBC signature.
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
    let mut buf = vec![0u8; i16::MAX as usize];
    let rc = SQLDescribeCol(
        hstmt,
        icol,
        buf.as_mut_ptr(),
        i16::MAX,
        null_mut(),
        pfSqlType,
        pcbColDef,
        pibScale,
        pfNullable,
    );
    if rc != SQL_SUCCESS {
        return rc;
    }
    stmt_output(hstmt, &buf, szColName, cbColNameMax, pcbColName, 1)
}

/// SQLRETURN SQL_API SQLColAttributesW(SQLHSTMT hstmt, SQLUSMALLINT icol, SQLUSMALLINT fDescType, SQLPOINTER rgbDesc, SQLSMALLINT cbDescMax, SQLSMALLINT *pcbDesc, SQLLEN *pfDesc);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
pub unsafe fn SQLColAttributesW(
    hstmt: SQLHSTMT,
    icol: SQLUSMALLINT,
    fDescType: SQLUSMALLINT,
    rgbDesc: SQLPOINTER,
    cbDescMax: SQLSMALLINT,
    pcbDesc: *mut SQLSMALLINT,
    pfDesc: *mut SQLLEN,
) -> SQLRETURN {
    if !matches!(
        fDescType,
        SQL_COLUMN_NAME
            | SQL_COLUMN_LABEL
            | SQL_DESC_NAME
            | SQL_COLUMN_TYPE_NAME
            | SQL_DESC_BASE_COLUMN_NAME
            | SQL_DESC_BASE_TABLE_NAME
            | SQL_DESC_TABLE_NAME
    ) {
        return SQLColAttributes(hstmt, icol, fDescType, rgbDesc, cbDescMax, pcbDesc, pfDesc);
    }
    let mut buf = vec![0u8; i16::MAX as usize];
    let rc = SQLColAttributes(
        hstmt,
        icol,
        fDescType,
        buf.as_mut_ptr().cast(),
        i16::MAX,
        null_mut(),
        pfDesc,
    );
    if rc != SQL_SUCCESS {
        return rc;
    }
    stmt_output(hstmt, &buf, rgbDesc.cast(), cbDescMax, pcbDesc, 2)
}

/// SQLRETURN SQL_API SQLErrorW(SQLHENV henv, SQLHDBC hdbc, SQLHSTMT hstmt, SQLWCHAR *szSqlState, SQLINTEGER *pfNativeError, SQLWCHAR *szErrorMsg, SQLSMALLINT cbErrorMsgMax, SQLSMALLINT *pcbErrorMsg);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
/// Inputs with SQL_NTS length must be NUL-terminated.
#[allow(clippy::too_many_arguments)] // Preserve the ODBC signature.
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
    if cbErrorMsgMax < 0 {
        return SQL_ERROR;
    }
    let mut state = [0u8; 6];
    let mut msg = [0u8; SQL_MAX_MESSAGE_LENGTH];
    let rc = SQLError(
        henv,
        hdbc,
        hstmt,
        state.as_mut_ptr(),
        pfNativeError,
        msg.as_mut_ptr(),
        msg.len() as i16,
        null_mut(),
    );
    if rc != SQL_SUCCESS {
        return rc;
    }
    wide_output(&state, szSqlState, 6, null_mut(), 1);
    wide_output(&msg, szErrorMsg, cbErrorMsgMax, pcbErrorMsg, 1)
}

/// SQLRETURN SQL_API SQLExecDirectW(SQLHSTMT hstmt, SQLWCHAR *szSqlStr, SQLINTEGER cbSqlStr);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
/// Keep bound data and indicators valid until unbound or the statement is dropped.
/// Inputs with SQL_NTS length must be NUL-terminated.
pub unsafe fn SQLExecDirectW(
    hstmt: SQLHSTMT,
    szSqlStr: *mut SQLWCHAR,
    cbSqlStr: SQLINTEGER,
) -> SQLRETURN {
    let rc = SQLPrepareW(hstmt, szSqlStr, cbSqlStr);
    if rc == SQL_SUCCESS {
        SQLExecute(hstmt)
    } else {
        rc
    }
}

/// SQLRETURN SQL_API SQLColumnsW(SQLHSTMT hstmt, SQLWCHAR *szCatalogName, SQLSMALLINT cbCatalogName, SQLWCHAR *szSchemaName, SQLSMALLINT cbSchemaName, SQLWCHAR *szTableName, SQLSMALLINT cbTableName, SQLWCHAR *szColumnName, SQLSMALLINT cbColumnName);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
/// Inputs with SQL_NTS length must be NUL-terminated.
#[allow(clippy::too_many_arguments)] // Preserve the ODBC signature.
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
    if szTableName.is_null() {
        return SQLColumns(
            hstmt,
            null_mut(),
            0,
            null_mut(),
            0,
            null_mut(),
            0,
            null_mut(),
            0,
        );
    }
    let Ok(mut b) = utf8(szTableName, cbTableName.into()) else {
        return SQL_ERROR;
    };
    SQLColumns(
        hstmt,
        null_mut(),
        0,
        null_mut(),
        0,
        b.as_mut_ptr(),
        SQL_NTS as i16,
        null_mut(),
        0,
    )
}

/// SQLRETURN SQL_API SQLGetInfoW(SQLHDBC hdbc, SQLUSMALLINT fInfoType, SQLPOINTER rgbInfoValue, SQLSMALLINT cbInfoValueMax, SQLSMALLINT *pcbInfoValue);
///
/// # Safety
/// Use live handles of the requested types with exclusive access.
/// Buffers must be disjoint, aligned and valid for their ODBC types and lengths.
pub unsafe fn SQLGetInfoW(
    hdbc: SQLHDBC,
    fInfoType: SQLUSMALLINT,
    rgbInfoValue: SQLPOINTER,
    cbInfoValueMax: SQLSMALLINT,
    pcbInfoValue: *mut SQLSMALLINT,
) -> SQLRETURN {
    if matches!(
        fInfoType,
        SQL_MAX_STATEMENT_LEN | SQL_SCHEMA_USAGE | SQL_CATALOG_LOCATION
    ) {
        return SQLGetInfo(hdbc, fInfoType, rgbInfoValue, cbInfoValueMax, pcbInfoValue);
    }
    let mut buf = [0u8; 128];
    let rc = SQLGetInfo(
        hdbc,
        fInfoType,
        buf.as_mut_ptr().cast(),
        buf.len() as i16,
        null_mut(),
    );
    if rc != SQL_SUCCESS {
        return rc;
    }
    let ret = wide_output(&buf, rgbInfoValue.cast(), cbInfoValueMax, pcbInfoValue, 2);
    if ret != SQL_SUCCESS {
        let state = if ret == SQL_SUCCESS_WITH_INFO {
            c"01004"
        } else {
            c"HY090"
        };
        std::ptr::copy_nonoverlapping(
            state.as_ptr(),
            (*hdbc.cast::<_hdbc>()).sqlState.as_mut_ptr(),
            6,
        );
    }
    ret
}

/// # Safety
/// Caller supplies a valid statement and a readable UTF-16 SQL string.
pub unsafe fn SQLPrepareW(
    hstmt: SQLHSTMT,
    szSqlStr: *mut SQLWCHAR,
    cbSqlStr: SQLINTEGER,
) -> SQLRETURN {
    if cbSqlStr < 0 && cbSqlStr != SQL_NTS {
        let Some(stmt) = hstmt.cast::<_hstmt>().as_mut() else {
            return SQL_INVALID_HANDLE;
        };
        return statement_error(stmt, "HY090", "Invalid SQL length");
    }
    let Ok(mut b) = utf8(szSqlStr, cbSqlStr) else {
        return SQLPrepare(hstmt, null_mut(), cbSqlStr);
    };
    SQLPrepare(hstmt, b.as_mut_ptr(), SQL_NTS)
}

/// # Safety
/// Caller supplies a valid statement and readable UTF-16 table name.
pub unsafe fn SQLPrimaryKeysW(
    hstmt: SQLHSTMT,
    szCatalogName: *mut SQLWCHAR,
    cbCatalogName: SQLSMALLINT,
    szSchemaName: *mut SQLWCHAR,
    cbSchemaName: SQLSMALLINT,
    szTableName: *mut SQLWCHAR,
    cbTableName: SQLSMALLINT,
) -> SQLRETURN {
    if szTableName.is_null() {
        return SQLPrimaryKeys(hstmt, null_mut(), 0, null_mut(), 0, null_mut(), 0);
    }
    let Ok(mut b) = utf8(szTableName, cbTableName.into()) else {
        return SQL_ERROR;
    };
    SQLPrimaryKeys(
        hstmt,
        null_mut(),
        0,
        null_mut(),
        0,
        b.as_mut_ptr(),
        SQL_NTS as i16,
    )
}
