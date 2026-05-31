//! Translation of `src/odbc/odbcw.c` - the Unicode (W) ODBC entry points.

use crate::libmdb::fakeglib::*;
use crate::mdbtools::*;
use crate::odbc::mdbodbc::*;
use crate::odbc::odbc::{
    SQLColAttributes, SQLColumns, SQLConnect, SQLDescribeCol, SQLDriverConnect, SQLError,
    SQLExecDirect, SQLGetInfo, _mdb_odbc_ascii2unicode,
};
use crate::sql::mdbsql::*;
use std::os::raw::c_char;

// TRACE(x) is a no-op macro in the original C.
macro_rules! TRACE {
    ($x:expr) => {};
}

/// static size_t unicode2ascii(struct _hdbc* dbc, const SQLWCHAR *_in, size_t _in_count, SQLCHAR *_out, size_t _out_len);
///
/// Originally went UCS-2LE -> wchar_t -> uselocale("C.UTF-8") -> wcstombs ->
/// UTF-8. We can do the same thing directly without the wchar_t / locale
/// hop: SQLWCHAR is 16-bit and Access stores text as UCS-2LE, so this is a
/// straight UTF-16LE -> UTF-8 conversion (surrogate pairs included).
unsafe fn unicode2ascii(
    _dbc: *mut _hdbc,
    _in: *const SQLWCHAR,
    _in_count: usize,
    _out: *mut SQLCHAR,
    _out_len: usize,
) -> usize {
    if _out.is_null() || _out_len == 0 {
        return 0;
    }
    let mut written: usize = 0;
    let mut i: usize = 0;
    while i < _in_count {
        let u = *_in.add(i) as u32;
        i += 1;

        // Decode any surrogate pair into a single codepoint.
        let cp: u32 = if (0xD800..=0xDBFF).contains(&u) && i < _in_count {
            let lo = *_in.add(i) as u32;
            if (0xDC00..=0xDFFF).contains(&lo) {
                i += 1;
                0x10000 + ((u - 0xD800) << 10) + (lo - 0xDC00)
            } else {
                // Lone high surrogate; emit replacement-ish byte (0xFFFD)
                // semantics: leave as-is, libc wcstombs would have stopped.
                u
            }
        } else {
            u
        };

        // Compute UTF-8 length.
        let needed = if cp < 0x80 {
            1
        } else if cp < 0x800 {
            2
        } else if cp < 0x10000 {
            3
        } else if cp <= 0x10FFFF {
            4
        } else {
            // Out-of-range; original wcstombs would return (size_t)-1; mirror
            // by stopping here (and returning 0 per existing convention).
            return 0;
        };
        // Stop if we can't fit one more codepoint AND its NUL terminator
        // logic later. wcstombs stops when output buffer is full but does NOT
        // write a partial codepoint.
        if written + needed > _out_len {
            break;
        }
        match needed {
            1 => {
                *_out.add(written) = cp as u8;
            }
            2 => {
                *_out.add(written) = 0xC0 | ((cp >> 6) as u8 & 0x1F);
                *_out.add(written + 1) = 0x80 | (cp as u8 & 0x3F);
            }
            3 => {
                *_out.add(written) = 0xE0 | ((cp >> 12) as u8 & 0x0F);
                *_out.add(written + 1) = 0x80 | ((cp >> 6) as u8 & 0x3F);
                *_out.add(written + 2) = 0x80 | (cp as u8 & 0x3F);
            }
            _ => {
                *_out.add(written) = 0xF0 | ((cp >> 18) as u8 & 0x07);
                *_out.add(written + 1) = 0x80 | ((cp >> 12) as u8 & 0x3F);
                *_out.add(written + 2) = 0x80 | ((cp >> 6) as u8 & 0x3F);
                *_out.add(written + 3) = 0x80 | (cp as u8 & 0x3F);
            }
        }
        written += needed;
    }

    if written < _out_len {
        *_out.add(written) = b'\0';
    }
    written
}

/// static int sqlwlen(SQLWCHAR *p);
unsafe fn sqlwlen(p: *mut SQLWCHAR) -> i32 {
    let mut r: i32 = 0;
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
        let mut tmp_buf: Vec<u8> = vec![0u8; l + 1];
        let tmp = tmp_buf.as_mut_ptr() as *mut SQLCHAR;
        let ret: SQLRETURN;
        l = unicode2ascii(
            hdbc as *mut _hdbc,
            szConnStrIn,
            cbConnStrIn as usize,
            tmp,
            l,
        );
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
        drop(tmp_buf);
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
        let mut tmp1_buf: Vec<u8> = vec![0u8; l1];
        let mut tmp2_buf: Vec<u8> = vec![0u8; l2];
        let mut tmp3_buf: Vec<u8> = vec![0u8; l3];
        let tmp1 = tmp1_buf.as_mut_ptr() as *mut SQLCHAR;
        let tmp2 = tmp2_buf.as_mut_ptr() as *mut SQLCHAR;
        let tmp3 = tmp3_buf.as_mut_ptr() as *mut SQLCHAR;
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
        drop(tmp1_buf);
        drop(tmp2_buf);
        drop(tmp3_buf);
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
        let mut tmp_buf: Vec<u8> = vec![0u8; l];
        let tmp = tmp_buf.as_mut_ptr() as *mut SQLCHAR;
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
        drop(tmp_buf);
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
        let mut tmp_buf: Vec<u8> = vec![0u8; l];
        let tmp = tmp_buf.as_mut_ptr() as *mut SQLCHAR;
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
        drop(tmp_buf);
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
    let mut szErrorMsg8_buf: Vec<u8> = vec![0u8; msg8_len];
    let szErrorMsg8 = szErrorMsg8_buf.as_mut_ptr() as *mut SQLCHAR;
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
    drop(szErrorMsg8_buf);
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
        let mut tmp_buf: Vec<u8> = vec![0u8; l];
        let tmp = tmp_buf.as_mut_ptr() as *mut SQLCHAR;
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
        drop(tmp_buf);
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
        let mut tmp_buf: Vec<u8> = vec![0u8; l];
        let tmp = tmp_buf.as_mut_ptr() as *mut SQLCHAR;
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
        drop(tmp_buf);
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
    let mut tmp_buf: Vec<u8> = vec![0u8; l];
    let tmp = tmp_buf.as_mut_ptr() as *mut SQLCHAR;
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
    drop(tmp_buf);
    ret
}
