//! Translation of `src/odbc/unittest.c`.
//!
//! This is the standalone ODBC test program. The original `main` is translated
//! as `unittest_main` because `main` is not permitted in a library module.

use crate::libmdb::fakeglib::c_str_bytes;
use crate::odbc::mdbodbc::*;
use crate::odbc::odbc::{
    SQLAllocConnect, SQLAllocEnv, SQLAllocStmt, SQLBindCol, SQLColAttributes, SQLDriverConnect,
    SQLError, SQLExecute, SQLFetch, SQLFreeStmt, SQLNumResultCols, SQLPrepare, SQLSetConnectOption,
};
use std::os::raw::c_char;

pub const SALES_PERSON_LEN: usize = 2;
pub const STATUS_LEN: usize = 6;

/// SQLSMALLINT sOrderID;
pub static mut sOrderID: SQLSMALLINT = 0;
/// SQLSMALLINT sCustID;
pub static mut sCustID: SQLSMALLINT = 0;
/// DATE_STRUCT dsOpenDate;
pub static mut dsOpenDate: DATE_STRUCT = DATE_STRUCT {
    year: 0,
    month: 0,
    day: 0,
};
/// SQLCHAR szSalesPerson[SALES_PERSON_LEN] = "D";
pub static mut szSalesPerson: [SQLCHAR; SALES_PERSON_LEN] = *b"D\0";
/// SQLCHAR szStatus[STATUS_LEN];
pub static mut szStatus: [SQLCHAR; STATUS_LEN] = [0; STATUS_LEN];
/// SQLINTEGER cbOrderID = 0;
pub static mut cbOrderID: SQLINTEGER = 0;
/// SQLINTEGER cbCustID = 0;
pub static mut cbCustID: SQLINTEGER = 0;
/// SQLINTEGER cbOpenDate = 0;
pub static mut cbOpenDate: SQLINTEGER = 0;
/// SQLINTEGER cbSalesPerson = SQL_NTS;
pub static mut cbSalesPerson: SQLINTEGER = SQL_NTS;
/// SQLINTEGER cbStatus = SQL_NTS;
pub static mut cbStatus: SQLINTEGER = SQL_NTS;
/// SQLRETURN retcode;
pub static mut retcode: SQLRETURN = 0;
/// HENV henv;
pub static mut henv: HENV = std::ptr::null_mut();
/// HDBC hdbc;
pub static mut hdbc: HDBC = std::ptr::null_mut();
/// SQLHSTMT hstmt;
pub static mut hstmt: SQLHSTMT = std::ptr::null_mut();

/// Helper: render a C-string array (NUL-terminated, may be ASCII text from
/// SQLError) as a borrowed `&str` for printing.
unsafe fn cstr_to_str<'a>(p: *const SQLCHAR) -> std::borrow::Cow<'a, str> {
    String::from_utf8_lossy(c_str_bytes(p as *const c_char))
}

/// static void printStatementError(HSTMT hstmt, char *msg);
unsafe fn printStatementError(hstmt_: HSTMT, msg: &str) {
    // param renamed (shadows static `hstmt`)
    let mut szSqlState: [UCHAR; 6] = [0; 6];
    let mut szErrorMsg: [UCHAR; SQL_MAX_MESSAGE_LENGTH] = [0; SQL_MAX_MESSAGE_LENGTH];
    let mut dwNativeError: SQLINTEGER = 0;
    let mut wErrorMsg: SWORD = 0;

    SQLError(
        SQL_NULL_HENV,
        SQL_NULL_HDBC,
        hstmt_,
        szSqlState.as_mut_ptr(),
        &mut dwNativeError,
        szErrorMsg.as_mut_ptr(),
        (SQL_MAX_MESSAGE_LENGTH - 1) as SQLSMALLINT,
        &mut wErrorMsg,
    );

    eprintln!(
        "{}\n{}\n{}",
        msg,
        cstr_to_str(szSqlState.as_ptr()),
        cstr_to_str(szErrorMsg.as_ptr()),
    );
}

/// Helper: render a SQLError diagnostic to stderr with a label.
unsafe fn print_diag(label: &str, henv_: HENV, hdbc_: HDBC, hstmt_: SQLHSTMT) {
    let mut szSqlState: [UCHAR; 6] = [0; 6];
    let mut szErrorMsg: [UCHAR; SQL_MAX_MESSAGE_LENGTH] = [0; SQL_MAX_MESSAGE_LENGTH];
    let mut dwNativeError: SQLINTEGER = 0;
    let mut wErrorMsg: SWORD = 0;

    SQLError(
        henv_,
        hdbc_,
        hstmt_,
        szSqlState.as_mut_ptr(),
        &mut dwNativeError,
        szErrorMsg.as_mut_ptr(),
        (SQL_MAX_MESSAGE_LENGTH - 1) as SQLSMALLINT,
        &mut wErrorMsg,
    );

    eprintln!(
        "{}\n{}\n{}",
        label,
        cstr_to_str(szSqlState.as_ptr()),
        cstr_to_str(szErrorMsg.as_ptr()),
    );
}

/// int main(int argc, char **argv);  (renamed from `main` for library build)
///
/// # Safety
/// Run exclusively, with no concurrent use of the test program globals.
pub unsafe fn unittest_main(_argc: i32, _argv: *mut *mut c_char) -> i32 {
    let mut i: i32;

    retcode = SQLAllocEnv(&mut henv);
    if retcode != SQL_SUCCESS {
        eprintln!("SQLAllocEnv failed: {}", retcode as i32);
        return 1;
    }

    if SQLAllocConnect(henv, &mut hdbc) != SQL_SUCCESS {
        print_diag(
            "problem with SQLAllocConnect",
            henv,
            SQL_NULL_HDBC,
            SQL_NULL_HSTMT,
        );
        return 1;
    }

    retcode = SQLSetConnectOption(hdbc, SQL_ACCESS_MODE, SQL_MODE_READ_ONLY as SQLULEN);
    if retcode != SQL_SUCCESS && retcode != SQL_SUCCESS_WITH_INFO {
        print_diag(
            "problem with SQLSetConnectOption",
            SQL_NULL_HENV,
            hdbc,
            SQL_NULL_HSTMT,
        );
        return 1;
    }

    retcode = SQLSetConnectOption(hdbc, SQL_AUTOCOMMIT, SQL_AUTOCOMMIT_ON as SQLULEN);
    if retcode != SQL_SUCCESS && retcode != SQL_SUCCESS_WITH_INFO {
        print_diag(
            "problem with SQLSetConnectOption",
            SQL_NULL_HENV,
            hdbc,
            SQL_NULL_HSTMT,
        );
        return 1;
    }

    retcode = SQLDriverConnect(
        hdbc,
        std::ptr::null_mut(),
        c"DBQ=nwind.mdb".as_ptr() as *mut UCHAR,
        SQL_NTS as SQLSMALLINT,
        std::ptr::null_mut(),
        0,
        std::ptr::null_mut(),
        SQL_DRIVER_NOPROMPT,
    );
    if retcode != SQL_SUCCESS && retcode != SQL_SUCCESS_WITH_INFO {
        print_diag(
            "problem with SQLConnect",
            SQL_NULL_HENV,
            hdbc,
            SQL_NULL_HSTMT,
        );
        return 1;
    }

    if SQLAllocStmt(hdbc, &mut hstmt) != SQL_SUCCESS {
        print_diag(
            "problem with SQLAllocStmt",
            SQL_NULL_HENV,
            hdbc,
            SQL_NULL_HSTMT,
        );
        return 1;
    }

    /* Prepare the SQL statement with parameter markers. */

    retcode = SQLPrepare(
        hstmt,
        c"select * from Shippers".as_ptr() as *mut SQLCHAR,
        SQL_NTS,
    );

    if retcode == SQL_SUCCESS || retcode == SQL_SUCCESS_WITH_INFO {
        let mut id_value: SQLINTEGER = 0;
        let mut szCol1: [UCHAR; 60] = [0; 60];
        let mut length: SQLLEN = 0;

        println!("excecuting first statement");
        retcode = SQLExecute(hstmt);
        if retcode != SQL_SUCCESS {
            print_diag(
                "problem with SQLExecute",
                SQL_NULL_HENV,
                SQL_NULL_HDBC,
                hstmt,
            );
            return 1;
        }
        SQLBindCol(
            hstmt,
            1,
            SQL_C_LONG,
            &mut id_value as *mut SQLINTEGER as SQLPOINTER,
            std::mem::size_of_val(&id_value) as SQLLEN,
            std::ptr::null_mut(),
        );
        SQLBindCol(
            hstmt,
            3,
            SQL_CHAR,
            szCol1.as_mut_ptr() as SQLPOINTER,
            std::mem::size_of_val(&szCol1) as SQLLEN,
            &mut length,
        );

        /* Execute statement with first row. */

        i = 0;
        loop {
            retcode = SQLFetch(hstmt);
            if retcode != SQL_SUCCESS {
                break;
            }
            i += 1;
            println!(
                "{}: id = {}  szCol1 = {} ({})",
                i,
                id_value,
                cstr_to_str(szCol1.as_ptr()),
                length as i32,
            );
        }
        SQLFreeStmt(hstmt, SQL_UNBIND);
        if retcode != SQL_NO_DATA_FOUND {
            printStatementError(hstmt, "problem with SQLFetch");
            return 1;
        }
    }
    println!("Done");

    /* Test for issue #458: MDB_FLOAT should map to SQL_REAL, not SQL_FLOAT
     * This tests the fix in _odbc_get_client_type() where MDB_FLOAT
     * columns return SQL_REAL (7) instead of SQL_FLOAT (6).
     * Single-precision floats in MS Access (Single/MDB_FLOAT) must map to
     * SQL_REAL for correct value interpretation.
     */
    println!("\nTesting column type mapping (issue #458)...");

    /* Reset statement for new query */
    SQLFreeStmt(hstmt, SQL_CLOSE);

    /* Query Order Details table - the Discount column is typically Single (MDB_FLOAT) */
    retcode = SQLPrepare(
        hstmt,
        c"select * from [Order Details]".as_ptr() as *mut SQLCHAR,
        SQL_NTS,
    );

    if retcode == SQL_SUCCESS || retcode == SQL_SUCCESS_WITH_INFO {
        retcode = SQLExecute(hstmt);
        if retcode == SQL_SUCCESS || retcode == SQL_SUCCESS_WITH_INFO {
            let mut numCols: SQLSMALLINT = 0;
            SQLNumResultCols(hstmt, &mut numCols);

            println!(
                "Checking column types for Order Details ({} columns):",
                numCols as i32
            );

            for i in 1..=numCols as i32 {
                let mut colType: SQLLEN = 0;
                let mut nameLen: SQLSMALLINT = 0;
                let mut colName: [SQLCHAR; 128] = [0; 128];

                /* Get column name - use ODBC 2.x SQLColAttributes */
                SQLColAttributes(
                    hstmt,
                    i as SQLUSMALLINT,
                    SQL_COLUMN_NAME,
                    colName.as_mut_ptr() as SQLPOINTER,
                    std::mem::size_of_val(&colName) as SQLSMALLINT,
                    &mut nameLen,
                    std::ptr::null_mut(),
                );

                /* Get column type */
                SQLColAttributes(
                    hstmt,
                    i as SQLUSMALLINT,
                    SQL_COLUMN_TYPE,
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null_mut(),
                    &mut colType,
                );

                // Print without a newline first; suffix branches add it.
                print!(
                    "  Column {} ({}): SQL type = {}",
                    i,
                    cstr_to_str(colName.as_ptr()),
                    colType,
                );

                /* SQL_REAL = 7, SQL_FLOAT = 6, SQL_DOUBLE = 8 */
                if colType == SQL_REAL as SQLLEN {
                    println!(" (SQL_REAL - correct for Single/MDB_FLOAT)");
                } else if colType == SQL_FLOAT as SQLLEN {
                    /* This would indicate the bug is present */
                    eprintln!(
                        "\nERROR: Column {} returned SQL_FLOAT ({}) instead of SQL_REAL ({})!",
                        cstr_to_str(colName.as_ptr()),
                        colType,
                        SQL_REAL as i32,
                    );
                    eprintln!("This indicates issue #458 is not fixed.");
                    return 1;
                } else if colType == SQL_DOUBLE as SQLLEN {
                    println!(" (SQL_DOUBLE - correct for Double/MDB_DOUBLE)");
                } else {
                    println!();
                }
            }
            println!("Column type mapping test passed.");
        } else {
            /* Order Details table might not exist in all test databases */
            printStatementError(
                hstmt,
                "Note: Order Details query failed (table may not exist)",
            );
            println!("Skipping column type test (Order Details table not available)");
        }
    } else {
        println!("Skipping column type test (prepare failed)");
    }

    println!("Done");

    0
}
