//! Additional integration tests for the translated ODBC driver, covering the
//! `src/odbc/odbc.rs` entry points NOT already exercised by `tests/odbc.rs`:
//!   - `SQLGetData` (column value fetched by C type)
//!   - `SQLDescribeCol` (narrow)
//!   - `SQLColAttributes`
//!   - `SQLRowCount`
//!   - `SQLGetInfo` (narrow)
//!   - `SQLNumParams` / `SQLMoreResults`
//!   - `SQLFreeStmt` options (CLOSE / UNBIND) + re-exec
//!   - `SQLBindCol` rebinding
//!   - `SQLExtendedFetch`
//! plus `src/odbc/getproperties.rs::ODBCINSTGetProperties`.
//!
//! These all go through raw-pointer / `unsafe` C-style APIs.

use std::ffi::{CStr, CString};
use std::os::raw::c_char;

use mdbtools::odbc::getproperties::*;
use mdbtools::odbc::mdbodbc::*;
use mdbtools::odbc::odbc::*;

/// Absolute path to the bundled Northwind database.
fn db_path() -> String {
    format!("{}/tests/data/nwind.mdb", env!("CARGO_MANIFEST_DIR"))
}

unsafe fn cstr_to_string(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    CStr::from_ptr(p).to_string_lossy().into_owned()
}

/// Allocate env+dbc, set read-only/autocommit options, and DriverConnect to the
/// bundled nwind.mdb via `DBQ=<abs path>`. Returns (henv, hdbc).
/// (Copied from tests/odbc.rs.)
unsafe fn connect() -> (SQLHENV, SQLHDBC) {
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

    let conn = CString::new(format!("DBQ={}", db_path())).unwrap();
    let rc = SQLDriverConnect(
        hdbc,
        std::ptr::null_mut(),
        conn.as_ptr() as *mut SQLCHAR,
        SQL_NTS as SQLSMALLINT,
        std::ptr::null_mut(),
        0,
        std::ptr::null_mut(),
        SQL_DRIVER_NOPROMPT,
    );
    assert!(
        rc == SQL_SUCCESS || rc == SQL_SUCCESS_WITH_INFO,
        "SQLDriverConnect failed: {rc}"
    );

    (henv, hdbc)
}

/// Allocate a stmt and run `select CustomerID, CompanyName from Customers` via
/// SQLPrepare + SQLExecute. Returns the stmt handle (no columns bound).
unsafe fn exec_customers(hdbc: SQLHDBC) -> SQLHSTMT {
    let mut hstmt: SQLHSTMT = std::ptr::null_mut();
    assert_eq!(SQLAllocStmt(hdbc, &mut hstmt), SQL_SUCCESS, "SQLAllocStmt");
    assert!(!hstmt.is_null());

    let query = CString::new("select CustomerID, CompanyName from Customers").unwrap();
    let rc = SQLPrepare(hstmt, query.as_ptr() as *mut SQLCHAR, SQL_NTS);
    assert!(
        rc == SQL_SUCCESS || rc == SQL_SUCCESS_WITH_INFO,
        "SQLPrepare failed: {rc}"
    );
    let rc = SQLExecute(hstmt);
    assert!(
        rc == SQL_SUCCESS || rc == SQL_SUCCESS_WITH_INFO,
        "SQLExecute failed: {rc}"
    );
    hstmt
}

// ---------------------------------------------------------------------------
// 2. SQLGetData: pull column values by C type after a fetch (no SQLBindCol)
// ---------------------------------------------------------------------------

#[test]
fn test_sqlgetdata_char() {
    unsafe {
        let (_henv, hdbc) = connect();
        let hstmt = exec_customers(hdbc);

        // Verify 2 result columns.
        let mut ncols: SQLSMALLINT = 0;
        assert_eq!(SQLNumResultCols(hstmt, &mut ncols), SQL_SUCCESS);
        assert_eq!(ncols, 2);

        // Fetch first row, but pull values via SQLGetData rather than bound cols.
        let rc = SQLFetch(hstmt);
        assert_eq!(rc, SQL_SUCCESS, "SQLFetch (row 1) failed: {rc}");

        // Column 1: CustomerID -> "ALFKI"
        let mut buf1 = [0u8; 64];
        let mut ind1: SQLLEN = -123; // poison
        let rc = SQLGetData(
            hstmt,
            1,
            SQL_C_CHAR,
            buf1.as_mut_ptr() as SQLPOINTER,
            buf1.len() as SQLLEN,
            &mut ind1,
        );
        assert_eq!(rc, SQL_SUCCESS, "SQLGetData(col 1) failed: {rc}");
        let id = cstr_to_string(buf1.as_ptr() as *const c_char);
        eprintln!("SQLGetData col1 CustomerID={id:?} ind={ind1}");
        assert_eq!(id, "ALFKI", "first CustomerID should be ALFKI");
        // Length indicator must equal the byte length of "ALFKI" (5).
        assert_eq!(ind1, 5, "length indicator for ALFKI should be 5");

        // Column 2: CompanyName -> "Alfreds Futterkiste"
        let mut buf2 = [0u8; 256];
        let mut ind2: SQLLEN = -123;
        let rc = SQLGetData(
            hstmt,
            2,
            SQL_C_CHAR,
            buf2.as_mut_ptr() as SQLPOINTER,
            buf2.len() as SQLLEN,
            &mut ind2,
        );
        assert_eq!(rc, SQL_SUCCESS, "SQLGetData(col 2) failed: {rc}");
        let name = cstr_to_string(buf2.as_ptr() as *const c_char);
        eprintln!("SQLGetData col2 CompanyName={name:?} ind={ind2}");
        assert_eq!(name, "Alfreds Futterkiste");
        assert_eq!(
            ind2,
            "Alfreds Futterkiste".len() as SQLLEN,
            "length indicator for CompanyName mismatch"
        );

        // Out-of-range column -> SQL_ERROR with sqlState 07009.
        let mut junk = [0u8; 8];
        let mut jind: SQLLEN = 0;
        let rc = SQLGetData(
            hstmt,
            99,
            SQL_C_CHAR,
            junk.as_mut_ptr() as SQLPOINTER,
            junk.len() as SQLLEN,
            &mut jind,
        );
        assert_eq!(rc, SQL_ERROR, "SQLGetData on bad column should error");

        SQLFreeStmt(hstmt, SQL_CLOSE);
        SQLDisconnect(hdbc);
    }
}

// ---------------------------------------------------------------------------
// 3. SQLDescribeCol (narrow)
// ---------------------------------------------------------------------------

#[test]
fn test_sqldescribecol() {
    unsafe {
        let (_henv, hdbc) = connect();
        let hstmt = exec_customers(hdbc);

        let mut name = [0u8; 64];
        let mut name_len: SQLSMALLINT = -1;
        let mut sql_type: SQLSMALLINT = -1;
        let mut col_size: SQLULEN = 0;
        let mut scale: SQLSMALLINT = -1;
        let mut nullable: SQLSMALLINT = -1;

        let rc = SQLDescribeCol(
            hstmt,
            1,
            name.as_mut_ptr() as *mut SQLCHAR,
            name.len() as SQLSMALLINT,
            &mut name_len,
            &mut sql_type,
            &mut col_size,
            &mut scale,
            &mut nullable,
        );
        assert_eq!(rc, SQL_SUCCESS, "SQLDescribeCol(1) failed: {rc}");

        let col_name = cstr_to_string(name.as_ptr() as *const c_char);
        eprintln!(
            "SQLDescribeCol(1): name={col_name:?} name_len={name_len} sql_type={sql_type} \
             col_size={col_size} scale={scale} nullable={nullable}"
        );
        assert_eq!(col_name, "CustomerID", "column 1 name");
        assert_eq!(name_len, "CustomerID".len() as SQLSMALLINT, "name length");
        // CustomerID is a TEXT column -> SQL_VARCHAR per _odbc_get_client_type.
        assert_eq!(
            sql_type, SQL_VARCHAR,
            "CustomerID SQL type should be VARCHAR"
        );
        // Northwind CustomerID is CHAR(5); col_size should be a small positive #.
        assert!(col_size > 0, "col_size should be positive, got {col_size}");
        assert!(col_size < 1024, "col_size should be sane, got {col_size}");
        // scale is hardwired to 0 in the C ("FIX ME").
        assert_eq!(scale, 0, "scale should be 0");
        // nullable is (is_fixed == 0) -> 0 or 1.
        assert!(
            nullable == 0 || nullable == 1,
            "nullable should be 0/1, got {nullable}"
        );

        // Out-of-range descriptor index -> SQL_ERROR.
        let rc = SQLDescribeCol(
            hstmt,
            0,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        assert_eq!(rc, SQL_ERROR, "SQLDescribeCol(0) should error");

        SQLFreeStmt(hstmt, SQL_CLOSE);
        SQLDisconnect(hdbc);
    }
}

// ---------------------------------------------------------------------------
// 4. SQLColAttributes
// ---------------------------------------------------------------------------

#[test]
fn test_sqlcolattributes() {
    unsafe {
        let (_henv, hdbc) = connect();
        let hstmt = exec_customers(hdbc);

        // SQL_COLUMN_COUNT does not require a valid icol and uses pfDesc.
        let mut count: SQLLEN = -1;
        let rc = SQLColAttributes(
            hstmt,
            0,
            SQL_COLUMN_COUNT,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            &mut count,
        );
        assert_eq!(
            rc, SQL_SUCCESS,
            "SQLColAttributes(COLUMN_COUNT) failed: {rc}"
        );
        assert_eq!(count, 2, "column count should be 2");

        // SQL_COLUMN_NAME for column 1 -> "CustomerID".
        let mut name = [0u8; 64];
        let mut name_len: SQLSMALLINT = -1;
        let rc = SQLColAttributes(
            hstmt,
            1,
            SQL_COLUMN_NAME,
            name.as_mut_ptr() as SQLPOINTER,
            name.len() as SQLSMALLINT,
            &mut name_len,
            std::ptr::null_mut(),
        );
        assert_eq!(
            rc, SQL_SUCCESS,
            "SQLColAttributes(COLUMN_NAME) failed: {rc}"
        );
        let col_name = cstr_to_string(name.as_ptr() as *const c_char);
        eprintln!("SQLColAttributes col1 name={col_name:?}");
        assert_eq!(col_name, "CustomerID");

        // SQL_COLUMN_DISPLAY_SIZE -> sane positive value in pfDesc.
        let mut disp: SQLLEN = -1;
        let rc = SQLColAttributes(
            hstmt,
            1,
            SQL_COLUMN_DISPLAY_SIZE,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            &mut disp,
        );
        assert_eq!(
            rc, SQL_SUCCESS,
            "SQLColAttributes(DISPLAY_SIZE) failed: {rc}"
        );
        eprintln!("SQLColAttributes col1 display_size={disp}");
        assert!(disp > 0, "display size should be positive, got {disp}");

        SQLFreeStmt(hstmt, SQL_CLOSE);
        SQLDisconnect(hdbc);
    }
}

// ---------------------------------------------------------------------------
// 5. SQLRowCount
// ---------------------------------------------------------------------------

#[test]
fn test_sqlrowcount() {
    unsafe {
        let (_henv, hdbc) = connect();
        let hstmt = exec_customers(hdbc);

        // NOTE: SQLRowCount returns stmt->rows_affected, which for a forward-only
        // SELECT cursor reflects the number of rows fetched SO FAR (it is bumped
        // by SQLFetch / SQLExtendedFetch). Before any fetch it is 0. This matches
        // the C driver behavior; it is NOT a pre-known total row count.
        let mut rows: SQLLEN = -999;
        let rc = SQLRowCount(hstmt, &mut rows);
        assert_eq!(rc, SQL_SUCCESS, "SQLRowCount failed: {rc}");
        eprintln!("SQLRowCount before any fetch = {rows}");
        assert_eq!(rows, 0, "rows_affected should be 0 before fetching");

        // Fetch a few rows, then SQLRowCount should reflect rows fetched so far.
        let mut buf = [0u8; 64];
        let mut ind: SQLLEN = 0;
        assert_eq!(
            SQLBindCol(
                hstmt,
                1,
                SQL_C_CHAR,
                buf.as_mut_ptr() as SQLPOINTER,
                buf.len() as SQLLEN,
                &mut ind,
            ),
            SQL_SUCCESS
        );
        for _ in 0..3 {
            assert_eq!(SQLFetch(hstmt), SQL_SUCCESS);
        }
        let mut rows2: SQLLEN = -999;
        assert_eq!(SQLRowCount(hstmt, &mut rows2), SQL_SUCCESS);
        eprintln!("SQLRowCount after 3 fetches = {rows2}");
        assert_eq!(rows2, 3, "rows_affected should track fetched rows");

        SQLFreeStmt(hstmt, SQL_CLOSE);
        SQLDisconnect(hdbc);
    }
}

// ---------------------------------------------------------------------------
// 6. SQLGetInfo (narrow)
// ---------------------------------------------------------------------------

#[test]
fn test_sqlgetinfo() {
    unsafe {
        let (_henv, hdbc) = connect();

        // SQL_DBMS_NAME -> "MDBTOOLS"
        let mut buf = [0u8; 64];
        let mut len: SQLSMALLINT = -1;
        let rc = SQLGetInfo(
            hdbc,
            SQL_DBMS_NAME,
            buf.as_mut_ptr() as SQLPOINTER,
            buf.len() as SQLSMALLINT,
            &mut len,
        );
        assert_eq!(rc, SQL_SUCCESS, "SQLGetInfo(DBMS_NAME) failed: {rc}");
        let dbms = cstr_to_string(buf.as_ptr() as *const c_char);
        eprintln!("SQLGetInfo DBMS_NAME={dbms:?} len={len}");
        assert_eq!(dbms, "MDBTOOLS");
        // The C sets pcbInfoValue to strlen("MDBTOOLS")+1 = 9 (includes the NUL).
        assert_eq!(len, 9, "DBMS_NAME reported length");

        // SQL_MAX_STATEMENT_LEN -> 65000 (a SQLUINTEGER).
        let mut maxlen: SQLUINTEGER = 0;
        let mut len2: SQLSMALLINT = -1;
        let rc = SQLGetInfo(
            hdbc,
            SQL_MAX_STATEMENT_LEN,
            &mut maxlen as *mut SQLUINTEGER as SQLPOINTER,
            std::mem::size_of::<SQLUINTEGER>() as SQLSMALLINT,
            &mut len2,
        );
        assert_eq!(
            rc, SQL_SUCCESS,
            "SQLGetInfo(MAX_STATEMENT_LEN) failed: {rc}"
        );
        eprintln!("SQLGetInfo MAX_STATEMENT_LEN={maxlen} len={len2}");
        assert_eq!(maxlen, 65000);
        assert_eq!(len2, std::mem::size_of::<SQLUINTEGER>() as SQLSMALLINT);

        // SQL_IDENTIFIER_QUOTE_CHAR -> "\""
        let mut qbuf = [0u8; 8];
        let mut qlen: SQLSMALLINT = -1;
        let rc = SQLGetInfo(
            hdbc,
            SQL_IDENTIFIER_QUOTE_CHAR,
            qbuf.as_mut_ptr() as SQLPOINTER,
            qbuf.len() as SQLSMALLINT,
            &mut qlen,
        );
        assert_eq!(rc, SQL_SUCCESS, "SQLGetInfo(QUOTE_CHAR) failed: {rc}");
        assert_eq!(
            qbuf[0], b'"',
            "identifier quote char should be a double-quote"
        );
        assert_eq!(qlen, 1);

        // An unsupported info type -> SQL_ERROR (HYC00, driver not capable).
        let mut dummy: SQLUINTEGER = 0;
        let mut dlen: SQLSMALLINT = -1;
        let rc = SQLGetInfo(
            hdbc,
            9999,
            &mut dummy as *mut SQLUINTEGER as SQLPOINTER,
            std::mem::size_of::<SQLUINTEGER>() as SQLSMALLINT,
            &mut dlen,
        );
        assert_eq!(rc, SQL_ERROR, "unknown SQLGetInfo type should error");

        SQLDisconnect(hdbc);
    }
}

// ---------------------------------------------------------------------------
// 7. SQLFreeStmt CLOSE/UNBIND + re-exec, SQLBindCol rebinding
// ---------------------------------------------------------------------------

#[test]
fn test_sqlfreestmt_options_and_reexec() {
    unsafe {
        let (_henv, hdbc) = connect();
        let hstmt = exec_customers(hdbc);

        // Bind col 1 then fetch one row.
        let mut buf = [0u8; 64];
        let mut ind: SQLLEN = 0;
        assert_eq!(
            SQLBindCol(
                hstmt,
                1,
                SQL_C_CHAR,
                buf.as_mut_ptr() as SQLPOINTER,
                buf.len() as SQLLEN,
                &mut ind,
            ),
            SQL_SUCCESS
        );
        assert_eq!(SQLFetch(hstmt), SQL_SUCCESS);
        assert_eq!(cstr_to_string(buf.as_ptr() as *const c_char), "ALFKI");

        // SQL_CLOSE resets the cursor (rows_affected -> 0).
        assert_eq!(SQLFreeStmt(hstmt, SQL_CLOSE), SQL_SUCCESS, "SQL_CLOSE");
        let mut rows: SQLLEN = -1;
        assert_eq!(SQLRowCount(hstmt, &mut rows), SQL_SUCCESS);
        assert_eq!(rows, 0, "SQL_CLOSE should reset rows_affected");

        // SQL_UNBIND drops the bound column.
        assert_eq!(SQLFreeStmt(hstmt, SQL_UNBIND), SQL_SUCCESS, "SQL_UNBIND");

        // SQL_RESET_PARAMS is accepted as a no-op (params unimplemented).
        assert_eq!(
            SQLFreeStmt(hstmt, SQL_RESET_PARAMS),
            SQL_SUCCESS,
            "SQL_RESET_PARAMS"
        );

        // Re-execute the same prepared statement.
        let rc = SQLExecute(hstmt);
        assert!(
            rc == SQL_SUCCESS || rc == SQL_SUCCESS_WITH_INFO,
            "re-SQLExecute failed: {rc}"
        );

        // Rebind a fresh buffer to column 1 (rebinding path in SQLBindCol) and
        // confirm the first row again.
        let mut buf2 = [0u8; 64];
        let mut ind2: SQLLEN = 0;
        assert_eq!(
            SQLBindCol(
                hstmt,
                1,
                SQL_C_CHAR,
                buf2.as_mut_ptr() as SQLPOINTER,
                buf2.len() as SQLLEN,
                &mut ind2,
            ),
            SQL_SUCCESS,
            "SQLBindCol rebind"
        );
        assert_eq!(SQLFetch(hstmt), SQL_SUCCESS);
        assert_eq!(
            cstr_to_string(buf2.as_ptr() as *const c_char),
            "ALFKI",
            "first row after re-exec should be ALFKI"
        );
        assert_eq!(ind2, 5);

        SQLFreeStmt(hstmt, SQL_CLOSE);
        SQLDisconnect(hdbc);
    }
}

// ---------------------------------------------------------------------------
// 8. SQLNumParams / SQLMoreResults / SQLExtendedFetch
// ---------------------------------------------------------------------------

#[test]
fn test_numparams_moreresults() {
    unsafe {
        let (_henv, hdbc) = connect();
        let hstmt = exec_customers(hdbc);

        // No parameter markers in this query. SQLNumParams is a stub that always
        // returns SQL_SUCCESS in the C driver.
        let mut npar: SQLSMALLINT = 42; // poison; the stub leaves it untouched
        let rc = SQLNumParams(hstmt, &mut npar);
        assert_eq!(rc, SQL_SUCCESS, "SQLNumParams failed: {rc}");
        eprintln!("SQLNumParams returned SQL_SUCCESS (pcpar left as {npar})");

        // The driver supports a single result set, so SQLMoreResults -> SQL_NO_DATA.
        let rc = SQLMoreResults(hstmt);
        assert_eq!(rc, SQL_NO_DATA, "SQLMoreResults should be SQL_NO_DATA");

        SQLFreeStmt(hstmt, SQL_CLOSE);
        SQLDisconnect(hdbc);
    }
}

#[test]
fn test_extended_fetch() {
    unsafe {
        let (_henv, hdbc) = connect();
        let hstmt = exec_customers(hdbc);

        // Bind col 1 so SQLExtendedFetch fills it via SQLGetData internally.
        let mut buf = [0u8; 64];
        let mut ind: SQLLEN = 0;
        assert_eq!(
            SQLBindCol(
                hstmt,
                1,
                SQL_C_CHAR,
                buf.as_mut_ptr() as SQLPOINTER,
                buf.len() as SQLLEN,
                &mut ind,
            ),
            SQL_SUCCESS
        );

        let mut nrow: SQLULEN = 0;
        let mut status: SQLUSMALLINT = 0xFFFF;
        let rc = SQLExtendedFetch(hstmt, SQL_FETCH_NEXT, 1, &mut nrow, &mut status);
        assert_eq!(rc, SQL_SUCCESS, "SQLExtendedFetch failed: {rc}");
        assert_eq!(nrow, 1, "SQLExtendedFetch reports 1 row");
        assert_eq!(
            cstr_to_string(buf.as_ptr() as *const c_char),
            "ALFKI",
            "first ExtendedFetch row CustomerID"
        );

        // An unsupported fetch type must be rejected with SQL_ERROR.
        // (Only SQL_FETCH_NEXT (1) is supported; 2 == SQL_FETCH_PRIOR in ODBC.)
        let rc = SQLExtendedFetch(hstmt, 2, 1, std::ptr::null_mut(), std::ptr::null_mut());
        assert_eq!(
            rc, SQL_ERROR,
            "non-NEXT fetch type should be rejected by SQLExtendedFetch"
        );

        SQLFreeStmt(hstmt, SQL_CLOSE);
        SQLDisconnect(hdbc);
    }
}

// ---------------------------------------------------------------------------
// 9. ODBCINSTGetProperties (getproperties.rs)
// ---------------------------------------------------------------------------

#[test]
fn test_odbcinst_getproperties() {
    // NOTE: The C contract is awkward: ODBCINSTGetProperties(hLastProperty)
    // allocates a *new* node, links it onto hLastProperty->pNext, then fills
    // THAT new node (name="Database", prompt type FILENAME, help text). It does
    // NOT touch the node the caller passed in. So we pass a zeroed "head" node
    // and read the populated property back out of head.pNext, then free the
    // g_malloc'd node + strdup'd help string via g_free (mirroring the
    // driver-manager's ownership of the list).
    unsafe {
        let mut head: ODBCINSTPROPERTY = std::mem::zeroed();

        let rc = ODBCINSTGetProperties(&mut head as HODBCINSTPROPERTY);
        assert_eq!(rc, 1, "ODBCINSTGetProperties should return 1");

        let prop = head.pNext;
        assert!(
            !prop.is_null(),
            "pNext should point at the new property node"
        );

        let name = cstr_to_string((*prop).szName.as_ptr());
        eprintln!(
            "ODBCINSTGetProperties: szName={name:?} nPromptType={}",
            (*prop).nPromptType
        );
        assert_eq!(name, "Database", "property name should be Database");

        // Value is initialized empty.
        let value = cstr_to_string((*prop).szValue.as_ptr());
        assert_eq!(value, "", "property value should be empty initially");

        // Prompt type is FILENAME.
        assert_eq!(
            (*prop).nPromptType,
            ODBCINST_PROMPTTYPE_FILENAME,
            "prompt type should be FILENAME"
        );

        // Help text mentions the MDB file.
        let help = cstr_to_string((*prop).pszHelp);
        assert!(
            help.contains("MDB file"),
            "help text should mention the MDB file, got {help:?}"
        );

        // Reclaim what the function allocated (a `Box`-allocated node + a
        // `CString::into_raw`'d help string); in production unixODBC frees
        // these with libc free(), which shares the allocator on Unix.
        if !(*prop).pszHelp.is_null() {
            drop(std::ffi::CString::from_raw((*prop).pszHelp));
        }
        drop(Box::from_raw(prop));
    }
}
