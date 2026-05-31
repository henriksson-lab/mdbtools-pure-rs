//! Integration tests for the translated ODBC driver (`src/odbc/*`).
//!
//! Two layers are exercised:
//!   1. `connectparams` — connection-string parsing helpers.
//!   2. The end-to-end ODBC client flow against the bundled Northwind sample,
//!      mirroring `src/odbc/unittest.rs` (alloc env/dbc/stmt, DriverConnect,
//!      Prepare/Execute, BindCol, Fetch), plus the metadata catalog calls
//!      (`SQLTables`, `SQLColumns`, `SQLGetTypeInfo`).
//!
//! All of these go through raw-pointer / `unsafe` C-style APIs.

use std::ffi::{CStr, CString};
use std::os::raw::c_char;

use mdbtools::odbc::connectparams::*;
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

/// `ExtractDSN`/`ExtractDBQ`/`GetConnectParam` now return `Option<NonNull<..>>`
/// (`None` == the old NULL); render lossily for the assertions below.
unsafe fn opt_cstr_to_string(p: Option<std::ptr::NonNull<c_char>>) -> String {
    cstr_to_string(p.map_or(std::ptr::null(), |p| p.as_ptr()))
}

// ---------------------------------------------------------------------------
// 1. connectparams round-trip
// ---------------------------------------------------------------------------

#[test]
fn test_connectparams_setconnectstring_no_crash() {
    // NOTE: In mdbtools, `GetConnectParam` does NOT read back the hash table
    // populated by `SetConnectString` -- it reads `[<dsnName>]` entries from an
    // odbc.ini via SQLGetPrivateProfileString. So a `SetConnectString` ->
    // `GetConnectParam` round-trip through the *same* params object only works
    // for an INI-registered DSN, not for arbitrary keys. (See the dedicated
    // `test_connectparams_getconnectparam_ini` test for the lookup path.)
    //
    // Here we only assert that parsing a typical connection string succeeds,
    // dedupes repeated keys, and frees cleanly without crashing.
    unsafe {
        let params = NewConnectParams();
        assert!(!params.is_null(), "NewConnectParams returned NULL");

        // Includes a duplicate key to exercise the remove-old-value branch.
        let cs = CString::new("DBQ=/path/to.mdb;Driver=MDBTools;DBQ=/other.mdb").unwrap();
        SetConnectString(params, cs.as_ptr());

        FreeConnectParams(params);
    }
}

#[test]
fn test_connectparams_getconnectparam_ini() {
    // Drive the real GetConnectParam lookup path: write a temp odbc.ini, point
    // ODBCINI at it, set the params' DSN name to our section (via ExtractDSN),
    // then read keys back out.
    unsafe {
        let dir = std::env::temp_dir();
        let ini_path = dir.join(format!("mdbtools_odbc_test_{}.ini", std::process::id()));
        std::fs::write(
            &ini_path,
            "[MyDSN]\nDatabase = /tmp/some.mdb\nDescription = test dsn\n",
        )
        .unwrap();
        std::env::set_var("ODBCINI", &ini_path);

        let params = NewConnectParams();
        assert!(!params.is_null());

        // ExtractDSN sets params->dsnName to "MyDSN", which becomes the INI
        // section that GetConnectParam looks under.
        let cs = CString::new("DSN=MyDSN;UID=x").unwrap();
        let dsn = ExtractDSN(params, cs.as_ptr());
        assert_eq!(opt_cstr_to_string(dsn), "MyDSN");

        let db_key = CString::new("Database").unwrap();
        let db = GetConnectParam(params, db_key.as_ptr());
        assert!(db.is_some(), "GetConnectParam(Database) returned NULL");
        assert_eq!(opt_cstr_to_string(db), "/tmp/some.mdb");

        // A key absent from the section comes back None.
        let missing = CString::new("NoSuchParam").unwrap();
        assert!(
            GetConnectParam(params, missing.as_ptr()).is_none(),
            "missing param should be NULL"
        );

        FreeConnectParams(params);
        std::env::remove_var("ODBCINI");
        let _ = std::fs::remove_file(&ini_path);
    }
}

#[test]
fn test_connectparams_extract_dbq() {
    unsafe {
        let params = NewConnectParams();
        assert!(!params.is_null());

        let cs = CString::new("DBQ=/path/to.mdb;Driver=MDBTools").unwrap();
        let dbq = ExtractDBQ(params, cs.as_ptr());
        assert!(dbq.is_some(), "ExtractDBQ returned NULL");
        assert_eq!(
            opt_cstr_to_string(dbq),
            "/path/to.mdb",
            "ExtractDBQ returned wrong value"
        );

        // No DBQ present -> None.
        let cs2 = CString::new("Driver=MDBTools;UID=foo").unwrap();
        let none = ExtractDBQ(params, cs2.as_ptr());
        assert!(none.is_none(), "ExtractDBQ should be NULL when absent");

        FreeConnectParams(params);
    }
}

#[test]
fn test_connectparams_extract_dsn() {
    unsafe {
        let params = NewConnectParams();
        assert!(!params.is_null());

        let cs = CString::new("DSN=MyDataSource;UID=foo;PWD=bar").unwrap();
        let dsn = ExtractDSN(params, cs.as_ptr());
        assert!(dsn.is_some(), "ExtractDSN returned NULL");
        assert_eq!(
            opt_cstr_to_string(dsn),
            "MyDataSource",
            "ExtractDSN returned wrong value"
        );

        // No DSN present -> None.
        let cs2 = CString::new("DBQ=/path/to.mdb").unwrap();
        let none = ExtractDSN(params, cs2.as_ptr());
        assert!(none.is_none(), "ExtractDSN should be NULL when absent");

        FreeConnectParams(params);
    }
}

// ---------------------------------------------------------------------------
// helpers for the driver flow
// ---------------------------------------------------------------------------

/// Allocate env+dbc, set read-only/autocommit options, and DriverConnect to the
/// bundled nwind.mdb via `DBQ=<abs path>`. Returns (henv, hdbc).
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

// ---------------------------------------------------------------------------
// 2. end-to-end driver flow
// ---------------------------------------------------------------------------

#[test]
fn test_driver_select_customers() {
    unsafe {
        let (_henv, hdbc) = connect();

        let mut hstmt: SQLHSTMT = std::ptr::null_mut();
        let rc = SQLAllocStmt(hdbc, &mut hstmt);
        assert_eq!(rc, SQL_SUCCESS, "SQLAllocStmt failed");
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

        // Two result columns were requested.
        let mut ncols: SQLSMALLINT = 0;
        let rc = SQLNumResultCols(hstmt, &mut ncols);
        assert_eq!(rc, SQL_SUCCESS, "SQLNumResultCols failed");
        assert_eq!(ncols, 2, "expected 2 result columns");

        // Bind two char buffers.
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
        loop {
            let rc = SQLFetch(hstmt);
            if rc == SQL_NO_DATA_FOUND {
                break;
            }
            assert_eq!(rc, SQL_SUCCESS, "SQLFetch failed at row {rows}: {rc}");

            let id = cstr_to_string(cust_id.as_ptr() as *const c_char);
            let name = cstr_to_string(company.as_ptr() as *const c_char);
            if rows < 3 {
                eprintln!("row {rows}: CustomerID={id:?} CompanyName={name:?}");
            }
            assert!(!id.is_empty(), "CustomerID empty at row {rows}");

            rows += 1;
            if rows > 1000 {
                panic!("runaway fetch loop");
            }
        }
        eprintln!("fetched {rows} rows from Customers");
        // Northwind Customers has 91 rows.
        assert_eq!(rows, 91, "expected 91 Customers rows, got {rows}");

        let rc = SQLFreeStmt(hstmt, SQL_CLOSE);
        assert_eq!(rc, SQL_SUCCESS, "SQLFreeStmt failed");
        let rc = SQLDisconnect(hdbc);
        assert_eq!(rc, SQL_SUCCESS, "SQLDisconnect failed");
    }
}

// ---------------------------------------------------------------------------
// 3. metadata calls
// ---------------------------------------------------------------------------

/// Bind one char buffer to `col` and count fetched rows (with the buffer of the
/// first row returned for inspection). Stops at `max` rows.
unsafe fn fetch_first_col(hstmt: SQLHSTMT, col: SQLUSMALLINT, max: usize) -> (usize, String) {
    let mut buf = [0u8; 256];
    let mut len: SQLLEN = 0;
    let rc = SQLBindCol(
        hstmt,
        col,
        SQL_C_CHAR,
        buf.as_mut_ptr() as SQLPOINTER,
        buf.len() as SQLLEN,
        &mut len,
    );
    assert_eq!(rc, SQL_SUCCESS, "SQLBindCol failed");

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
        if rows >= max {
            break;
        }
    }
    (rows, first)
}

#[test]
fn test_metadata_tables() {
    unsafe {
        let (_henv, hdbc) = connect();
        let mut hstmt: SQLHSTMT = std::ptr::null_mut();
        assert_eq!(SQLAllocStmt(hdbc, &mut hstmt), SQL_SUCCESS);

        let rc = SQLTables(
            hstmt,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            0,
        );
        assert_eq!(rc, SQL_SUCCESS, "SQLTables failed: {rc}");

        // TABLE_NAME is column 3. Collect all of them.
        let mut buf = [0u8; 256];
        let mut len: SQLLEN = 0;
        assert_eq!(
            SQLBindCol(
                hstmt,
                3,
                SQL_C_CHAR,
                buf.as_mut_ptr() as SQLPOINTER,
                buf.len() as SQLLEN,
                &mut len,
            ),
            SQL_SUCCESS
        );

        let mut names = Vec::new();
        loop {
            let rc = SQLFetch(hstmt);
            if rc != SQL_SUCCESS && rc != SQL_SUCCESS_WITH_INFO {
                break;
            }
            names.push(cstr_to_string(buf.as_ptr() as *const c_char));
            if names.len() > 1000 {
                panic!("runaway fetch loop");
            }
        }
        eprintln!("SQLTables fetched {} rows: {:?}", names.len(), names);
        assert!(!names.is_empty(), "SQLTables returned no rows");
        // The Northwind user tables must be present in the catalog listing.
        for expected in ["Customers", "Orders", "Products", "Employees"] {
            assert!(
                names.iter().any(|n| n == expected),
                "expected table `{expected}` in SQLTables output"
            );
        }

        SQLFreeStmt(hstmt, SQL_CLOSE);
        SQLDisconnect(hdbc);
    }
}

#[test]
fn test_metadata_columns() {
    unsafe {
        let (_henv, hdbc) = connect();
        let mut hstmt: SQLHSTMT = std::ptr::null_mut();
        assert_eq!(SQLAllocStmt(hdbc, &mut hstmt), SQL_SUCCESS);

        let tbl = CString::new("Customers").unwrap();
        let rc = SQLColumns(
            hstmt,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            0,
            tbl.as_ptr() as *mut SQLCHAR,
            SQL_NTS as SQLSMALLINT,
            std::ptr::null_mut(),
            0,
        );
        assert_eq!(rc, SQL_SUCCESS, "SQLColumns failed: {rc}");

        // COLUMN_NAME is column 4.
        let (rows, first) = fetch_first_col(hstmt, 4, 1000);
        eprintln!("SQLColumns(Customers) fetched {rows} rows, first COLUMN_NAME={first:?}");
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

#[test]
fn test_metadata_gettypeinfo() {
    unsafe {
        let (_henv, hdbc) = connect();
        let mut hstmt: SQLHSTMT = std::ptr::null_mut();
        assert_eq!(SQLAllocStmt(hdbc, &mut hstmt), SQL_SUCCESS);

        // 0 == SQL_ALL_TYPES: return all type rows.
        let rc = SQLGetTypeInfo(hstmt, 0);
        assert_eq!(rc, SQL_SUCCESS, "SQLGetTypeInfo failed: {rc}");

        // TYPE_NAME is column 1.
        let (rows, first) = fetch_first_col(hstmt, 1, 1000);
        eprintln!("SQLGetTypeInfo fetched {rows} rows, first TYPE_NAME={first:?}");
        // The driver advertises MAX_TYPE_INFO (11) type rows for SQL_ALL_TYPES.
        assert_eq!(rows, 11, "expected 11 type-info rows for SQL_ALL_TYPES");
        assert!(!first.is_empty(), "first TYPE_NAME should be non-empty");

        SQLFreeStmt(hstmt, SQL_CLOSE);
        SQLDisconnect(hdbc);
    }
}
