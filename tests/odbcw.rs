//! Integration tests for the WIDE-character (UTF-16) ODBC entry points in
//! `src/odbc/odbcw.rs` (translation of `src/odbc/odbcw.c`).
//!
//! These wrap the narrow functions in `src/odbc/odbc.rs`. The narrow alloc /
//! bind / fetch primitives are used for setup (env/dbc/stmt, SQLBindCol,
//! SQLFetch), while the W variants drive connect, exec, catalog and metadata.
//!
//! `sqlwlen` and `unicode2ascii` are private `unsafe fn`s in odbcw.rs, so they
//! cannot be called directly from an integration test; they are exercised
//! indirectly through the public W entry points (every W function that takes a
//! UTF-16 string runs both helpers).
//!
//! All of these go through raw-pointer / `unsafe` C-style APIs.

use std::ffi::CStr;
use std::os::raw::c_char;

use mdbtools::odbc::mdbodbc::*;
use mdbtools::odbc::odbc::*;
use mdbtools::odbc::odbcw::*;

/// Absolute path to the bundled Northwind database.
fn db_path() -> String {
    format!("{}/tests/data/nwind.mdb", env!("CARGO_MANIFEST_DIR"))
}

/// Decode a NUL-terminated narrow C string into a Rust `String`.
unsafe fn cstr_to_string(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    CStr::from_ptr(p).to_string_lossy().into_owned()
}

/// Encode a Rust `&str` into a NUL-terminated UTF-16 buffer (`Vec<SQLWCHAR>`).
fn to_wide(s: &str) -> Vec<SQLWCHAR> {
    let mut v: Vec<SQLWCHAR> = s.encode_utf16().collect();
    v.push(0);
    v
}

/// Decode a NUL-terminated UTF-16 buffer back into a Rust `String`.
fn wide_to_string(buf: &[SQLWCHAR]) -> String {
    let units: Vec<u16> = buf.iter().copied().take_while(|&u| u != 0).collect();
    String::from_utf16_lossy(&units)
}

// ---------------------------------------------------------------------------
// connect helper (narrow alloc + SQLDriverConnectW)
// ---------------------------------------------------------------------------

/// Allocate env+dbc, set read-only/autocommit options, and connect to the
/// bundled nwind.mdb via `SQLDriverConnectW` with a UTF-16 `DBQ=<abs path>`
/// connection string. Returns (henv, hdbc).
unsafe fn connect_w() -> (SQLHENV, SQLHDBC) {
    let mut henv: SQLHENV = std::ptr::null_mut();
    let mut hdbc: SQLHDBC = std::ptr::null_mut();

    let rc = SQLAllocEnv(&mut henv);
    assert_eq!(rc, SQL_SUCCESS, "SQLAllocEnv failed");
    assert!(!henv.is_null());

    let rc = SQLAllocConnect(henv, &mut hdbc);
    assert_eq!(rc, SQL_SUCCESS, "SQLAllocConnect failed");
    assert!(!hdbc.is_null());

    let rc = SQLSetConnectOption(hdbc, SQL_ACCESS_MODE, SQL_MODE_READ_ONLY as SQLULEN);
    assert!(
        rc == SQL_SUCCESS || rc == SQL_SUCCESS_WITH_INFO,
        "SQLSetConnectOption(ACCESS_MODE) failed: {rc}"
    );

    let rc = SQLSetConnectOption(hdbc, SQL_AUTOCOMMIT, SQL_AUTOCOMMIT_ON as SQLULEN);
    assert!(
        rc == SQL_SUCCESS || rc == SQL_SUCCESS_WITH_INFO,
        "SQLSetConnectOption(AUTOCOMMIT) failed: {rc}"
    );

    let mut conn = to_wide(&format!("DBQ={}", db_path()));
    // Pass an explicit output buffer to exercise the szConnStrOut/pcbConnStrOut
    // reset paths in SQLDriverConnectW.
    let mut out_buf = [0u16; 256];
    let mut out_len: SQLSMALLINT = -1;
    let rc = SQLDriverConnectW(
        hdbc,
        std::ptr::null_mut(),
        conn.as_mut_ptr(),
        SQL_NTS as SQLSMALLINT,
        out_buf.as_mut_ptr(),
        out_buf.len() as SQLSMALLINT,
        &mut out_len,
        SQL_DRIVER_NOPROMPT,
    );
    assert!(
        rc == SQL_SUCCESS || rc == SQL_SUCCESS_WITH_INFO,
        "SQLDriverConnectW failed: {rc}"
    );
    // Per the C translation, the connect-string-out is reset to empty / 0.
    assert_eq!(out_len, 0, "pcbConnStrOut should be reset to 0");
    assert_eq!(out_buf[0], 0, "szConnStrOut[0] should be reset to NUL");

    (henv, hdbc)
}

// ---------------------------------------------------------------------------
// 2. wide connect + exec + fetch
// ---------------------------------------------------------------------------

#[test]
fn test_w_execdirect_select_customers() {
    unsafe {
        let (_henv, hdbc) = connect_w();

        let mut hstmt: SQLHSTMT = std::ptr::null_mut();
        let rc = SQLAllocStmt(hdbc, &mut hstmt);
        assert_eq!(rc, SQL_SUCCESS, "SQLAllocStmt failed");
        assert!(!hstmt.is_null());

        // Wide-char SQL through SQLExecDirectW (drives sqlwlen + unicode2ascii).
        let mut query = to_wide("select CustomerID, CompanyName from Customers");
        let rc = SQLExecDirectW(hstmt, query.as_mut_ptr(), SQL_NTS);
        assert!(
            rc == SQL_SUCCESS || rc == SQL_SUCCESS_WITH_INFO,
            "SQLExecDirectW failed: {rc}"
        );

        let mut ncols: SQLSMALLINT = 0;
        let rc = SQLNumResultCols(hstmt, &mut ncols);
        assert_eq!(rc, SQL_SUCCESS, "SQLNumResultCols failed");
        assert_eq!(ncols, 2, "expected 2 result columns");

        // Bind narrow output buffers (SQLBindCol from odbc.rs).
        let mut cust_id = [0u8; 64];
        let mut company = [0u8; 256];
        let mut cust_len: SQLLEN = 0;
        let mut comp_len: SQLLEN = 0;

        let rc = SQLBindCol(
            hstmt,
            1,
            SQL_C_CHAR,
            cust_id.as_mut_ptr() as SQLPOINTER,
            cust_id.len() as SQLLEN,
            &mut cust_len,
        );
        assert_eq!(rc, SQL_SUCCESS, "SQLBindCol(1) failed");
        let rc = SQLBindCol(
            hstmt,
            2,
            SQL_C_CHAR,
            company.as_mut_ptr() as SQLPOINTER,
            company.len() as SQLLEN,
            &mut comp_len,
        );
        assert_eq!(rc, SQL_SUCCESS, "SQLBindCol(2) failed");

        let mut rows = 0;
        let mut first_id = String::new();
        loop {
            let rc = SQLFetch(hstmt);
            if rc == SQL_NO_DATA_FOUND {
                break;
            }
            assert_eq!(rc, SQL_SUCCESS, "SQLFetch failed at row {rows}: {rc}");

            let id = cstr_to_string(cust_id.as_ptr() as *const c_char);
            if rows == 0 {
                first_id = id.clone();
            }
            assert!(!id.is_empty(), "CustomerID empty at row {rows}");

            rows += 1;
            if rows > 1000 {
                panic!("runaway fetch loop");
            }
        }
        eprintln!("SQLExecDirectW fetched {rows} rows; first CustomerID={first_id:?}");
        assert_eq!(rows, 91, "expected 91 Customers rows, got {rows}");
        assert_eq!(first_id, "ALFKI", "first CustomerID should be ALFKI");

        SQLFreeStmt(hstmt, SQL_CLOSE);
        SQLDisconnect(hdbc);
    }
}

// ---------------------------------------------------------------------------
// 3a. SQLColumnsW (wide table name)
// ---------------------------------------------------------------------------

#[test]
fn test_w_columns() {
    unsafe {
        let (_henv, hdbc) = connect_w();
        let mut hstmt: SQLHSTMT = std::ptr::null_mut();
        assert_eq!(SQLAllocStmt(hdbc, &mut hstmt), SQL_SUCCESS);

        let mut tbl = to_wide("Customers");
        let rc = SQLColumnsW(
            hstmt,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            0,
            tbl.as_mut_ptr(),
            SQL_NTS as SQLSMALLINT,
            std::ptr::null_mut(),
            0,
        );
        assert_eq!(rc, SQL_SUCCESS, "SQLColumnsW failed: {rc}");

        // COLUMN_NAME is column 4 (narrow result set).
        let mut buf = [0u8; 256];
        let mut len: SQLLEN = 0;
        assert_eq!(
            SQLBindCol(
                hstmt,
                4,
                SQL_C_CHAR,
                buf.as_mut_ptr() as SQLPOINTER,
                buf.len() as SQLLEN,
                &mut len,
            ),
            SQL_SUCCESS
        );

        let mut rows = 0;
        let mut first = String::new();
        loop {
            let rc = SQLFetch(hstmt);
            if rc != SQL_SUCCESS && rc != SQL_SUCCESS_WITH_INFO {
                break;
            }
            if rows == 0 {
                first = cstr_to_string(buf.as_ptr() as *const c_char);
            }
            rows += 1;
            if rows > 1000 {
                panic!("runaway fetch loop");
            }
        }
        eprintln!("SQLColumnsW(Customers) fetched {rows} rows, first COLUMN_NAME={first:?}");
        assert!(rows >= 1, "SQLColumnsW returned no column rows");
        // Customers has 11 columns, the first being CustomerID.
        assert_eq!(rows, 11, "expected 11 columns for Customers");
        assert_eq!(
            first, "CustomerID",
            "first COLUMN_NAME should be CustomerID"
        );

        SQLFreeStmt(hstmt, SQL_CLOSE);
        SQLDisconnect(hdbc);
    }
}

// ---------------------------------------------------------------------------
// 3b. SQLDescribeColW (wide column-name buffer out)
// ---------------------------------------------------------------------------

#[test]
fn test_w_describecol() {
    unsafe {
        let (_henv, hdbc) = connect_w();
        let mut hstmt: SQLHSTMT = std::ptr::null_mut();
        assert_eq!(SQLAllocStmt(hdbc, &mut hstmt), SQL_SUCCESS);

        // Prepare/execute a statement so the result-set descriptor exists.
        let mut query = to_wide("select CustomerID, CompanyName from Customers");
        let rc = SQLExecDirectW(hstmt, query.as_mut_ptr(), SQL_NTS);
        assert!(
            rc == SQL_SUCCESS || rc == SQL_SUCCESS_WITH_INFO,
            "SQLExecDirectW failed: {rc}"
        );

        // Describe column 1 into a UTF-16 buffer.
        let mut name_buf = [0u16; 128];
        let mut name_len: SQLSMALLINT = -1;
        let mut sql_type: SQLSMALLINT = 0;
        let mut col_def: SQLULEN = 0;
        let mut scale: SQLSMALLINT = 0;
        let mut nullable: SQLSMALLINT = 0;

        let rc = SQLDescribeColW(
            hstmt,
            1,
            name_buf.as_mut_ptr(),
            name_buf.len() as SQLSMALLINT,
            &mut name_len,
            &mut sql_type,
            &mut col_def,
            &mut scale,
            &mut nullable,
        );
        assert!(
            rc == SQL_SUCCESS || rc == SQL_SUCCESS_WITH_INFO,
            "SQLDescribeColW failed: {rc}"
        );

        let name = wide_to_string(&name_buf);
        eprintln!(
            "SQLDescribeColW col1: name={name:?} name_len={name_len} sql_type={sql_type} \
             col_def={col_def} scale={scale} nullable={nullable}"
        );
        assert_eq!(
            name, "CustomerID",
            "SQLDescribeColW should fill a UTF-16 column name decoding to CustomerID"
        );
        assert_eq!(
            name_len as usize,
            "CustomerID".len(),
            "pcbColName should be the column-name length"
        );

        // Sanity-check a second column too.
        let mut name_buf2 = [0u16; 128];
        let rc = SQLDescribeColW(
            hstmt,
            2,
            name_buf2.as_mut_ptr(),
            name_buf2.len() as SQLSMALLINT,
            &mut name_len,
            &mut sql_type,
            &mut col_def,
            &mut scale,
            &mut nullable,
        );
        assert!(
            rc == SQL_SUCCESS || rc == SQL_SUCCESS_WITH_INFO,
            "SQLDescribeColW(2) failed: {rc}"
        );
        assert_eq!(
            wide_to_string(&name_buf2),
            "CompanyName",
            "second column name should be CompanyName"
        );

        SQLFreeStmt(hstmt, SQL_CLOSE);
        SQLDisconnect(hdbc);
    }
}

// ---------------------------------------------------------------------------
// 4. SQLGetInfoW
// ---------------------------------------------------------------------------

#[test]
fn test_w_getinfo_dbms_name() {
    unsafe {
        let (_henv, hdbc) = connect_w();

        // SQL_DBMS_NAME returns a string ("MDBTOOLS"), so SQLGetInfoW must
        // ascii2unicode it into the UTF-16 output buffer.
        let mut info_buf = [0u16; 128];
        let mut info_len: SQLSMALLINT = -1;
        let rc = SQLGetInfoW(
            hdbc,
            SQL_DBMS_NAME,
            info_buf.as_mut_ptr() as SQLPOINTER,
            info_buf.len() as SQLSMALLINT,
            &mut info_len,
        );
        assert_eq!(rc, SQL_SUCCESS, "SQLGetInfoW(SQL_DBMS_NAME) failed: {rc}");

        let name = wide_to_string(&info_buf);
        eprintln!("SQLGetInfoW(SQL_DBMS_NAME) = {name:?} (len={info_len})");
        assert_eq!(name, "MDBTOOLS", "SQL_DBMS_NAME should decode to MDBTOOLS");

        SQLDisconnect(hdbc);
    }
}
