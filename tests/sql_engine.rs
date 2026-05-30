//! Engine-level tests for `sql::mdbsql` that exercise the builder/evaluator API
//! *directly* (not only through `mdb_sql_run_query` and the grammar). Driven
//! against `tests/data/nwind.mdb`.
//!
//! These cover the helper functions the bison/flex parser drives at parse time:
//!  * `mdb_sql_eval_expr`  - constant-vs-constant comparison, pushes a result node.
//!  * `mdb_sql_strptime`   - date-string parser -> JET serial-date string.
//!  * `mdb_sql_add_limit` / `mdb_sql_get_limit` - the LIMIT machinery.
//!  * `mdb_sql_add_table` / `mdb_sql_all_columns` / `mdb_sql_add_column` /
//!    `mdb_sql_select` - programmatic query construction with no SQL text.
//!  * error state: `mdb_sql_has_error` / `mdb_sql_last_error` / `mdb_sql_reset`.
//!
//! Notes on faithful-upstream behaviour that constrains the assertions:
//!  * `mdb_sql_eval_expr` only does a *string* compare (strcoll) when BOTH
//!    operands begin with a `'` quote; otherwise both are run through `atol`
//!    and compared numerically. So an unquoted "abc" parses to 0 (see the C
//!    source `src/sql/mdbsql.c`). Tests assert exactly this C behaviour.
//!  * LIMIT is enforced only by `mdb_sql_fetch_row` (which increments
//!    `sql->row_count` and stops once it would exceed `limit`), not by the
//!    low-level `mdb_fetch_row`.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_void};

use mdbtools::libmdb::data::mdb_fetch_row;
use mdbtools::libmdb::fakeglib::*;
use mdbtools::mdbtools::*;
use mdbtools::sql::mdbsql::*;

fn db_path_c() -> CString {
    CString::new(format!(
        "{}/tests/data/nwind.mdb",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

unsafe fn cstr(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

unsafe fn open() -> *mut MdbSQL {
    let sql = mdb_sql_init();
    assert!(!sql.is_null());
    let h = mdb_sql_open(sql, db_path_c().as_ptr() as *mut c_char)
        .expect("mdb_sql_open failed")
        .as_ptr();
    assert!(!h.is_null(), "mdb_sql_open failed");
    sql
}

/// Evaluate a constant comparison and return the pushed boolean result.
///
/// `mdb_sql_eval_expr` returns 0 on success / 1 on error, and on success
/// pushes an `MDB_EQUAL` node whose `value.i` is the 0/1 comparison result.
/// We pop that node back off the stack to read the answer.
unsafe fn eval(sql: *mut MdbSQL, a: &str, op: i32, b: &str) -> i32 {
    let ca = CString::new(a).unwrap();
    let cb = CString::new(b).unwrap();
    let rc = mdb_sql_eval_expr(
        sql,
        ca.as_ptr() as *mut c_char,
        op,
        cb.as_ptr() as *mut c_char,
    );
    assert_eq!(
        rc, 0,
        "mdb_sql_eval_expr({a:?},{op},{b:?}) returned error rc={rc}"
    );
    let node = mdb_sql_pop_node(sql)
        .expect("eval_expr pushed no node")
        .as_ptr();
    assert!(
        !node.is_null(),
        "eval_expr pushed no node for ({a:?},{op},{b:?})"
    );
    assert_eq!(
        (*node).op,
        MDB_EQUAL,
        "eval_expr should push an MDB_EQUAL node"
    );
    (*node).value.i
}

// -------------------- 1. mdb_sql_eval_expr --------------------

#[test]
fn test_eval_expr_numeric() {
    unsafe {
        let sql = mdb_sql_init();

        // Both operands unquoted -> numeric (atol) path.
        assert_eq!(eval(sql, "5", MDB_GT, "3"), 1, "5 > 3 is true");
        assert_eq!(eval(sql, "3", MDB_GT, "5"), 0, "3 > 5 is false");
        assert_eq!(eval(sql, "3", MDB_LT, "5"), 1, "3 < 5 is true");
        assert_eq!(eval(sql, "5", MDB_LT, "3"), 0, "5 < 3 is false");
        assert_eq!(eval(sql, "5", MDB_EQUAL, "5"), 1, "5 == 5 is true");
        assert_eq!(eval(sql, "5", MDB_EQUAL, "6"), 0, "5 == 6 is false");
        assert_eq!(eval(sql, "5", MDB_NEQ, "6"), 1, "5 <> 6 is true");
        assert_eq!(eval(sql, "5", MDB_NEQ, "5"), 0, "5 <> 5 is false");
        assert_eq!(eval(sql, "5", MDB_GTEQ, "5"), 1, "5 >= 5 is true");
        assert_eq!(eval(sql, "4", MDB_GTEQ, "5"), 0, "4 >= 5 is false");
        assert_eq!(eval(sql, "5", MDB_LTEQ, "5"), 1, "5 <= 5 is true");
        assert_eq!(eval(sql, "6", MDB_LTEQ, "5"), 0, "6 <= 5 is false");

        // Per the C source: an unquoted "abc" goes through atol -> 0, so
        // "abc" EQUAL "abc" compares 0 == 0 -> true (NOT a string compare).
        assert_eq!(
            eval(sql, "abc", MDB_EQUAL, "abc"),
            1,
            "unquoted abc == abc -> atol(0)==atol(0) -> true per C eval_expr"
        );

        mdb_sql_exit(sql);
    }
}

#[test]
fn test_eval_expr_string() {
    unsafe {
        let sql = mdb_sql_init();

        // Both operands quoted -> strcoll string path.
        // strcoll('abc','abc') == 0 -> EQUAL true, GT/LT false.
        assert_eq!(eval(sql, "'abc'", MDB_EQUAL, "'abc'"), 1, "'abc' == 'abc'");
        assert_eq!(
            eval(sql, "'abc'", MDB_NEQ, "'abc'"),
            0,
            "'abc' <> 'abc' is false"
        );
        assert_eq!(
            eval(sql, "'abc'", MDB_GT, "'abc'"),
            0,
            "'abc' > 'abc' is false"
        );
        assert_eq!(
            eval(sql, "'abc'", MDB_GTEQ, "'abc'"),
            1,
            "'abc' >= 'abc' is true"
        );
        assert_eq!(
            eval(sql, "'abc'", MDB_LTEQ, "'abc'"),
            1,
            "'abc' <= 'abc' is true"
        );

        // 'abc' < 'abd' (strcoll < 0).
        assert_eq!(eval(sql, "'abc'", MDB_LT, "'abd'"), 1, "'abc' < 'abd'");
        assert_eq!(
            eval(sql, "'abc'", MDB_GT, "'abd'"),
            0,
            "'abc' > 'abd' is false"
        );
        assert_eq!(eval(sql, "'abd'", MDB_GT, "'abc'"), 1, "'abd' > 'abc'");
        assert_eq!(eval(sql, "'abc'", MDB_NEQ, "'abd'"), 1, "'abc' <> 'abd'");

        mdb_sql_exit(sql);
    }
}

#[test]
fn test_eval_expr_mixed_is_error() {
    unsafe {
        let sql = mdb_sql_init();

        // One quoted, one not -> "Comparison of strings and numbers not allowed",
        // returns 1 and sets the error state.
        let a = CString::new("'abc'").unwrap();
        let b = CString::new("5").unwrap();
        let rc = mdb_sql_eval_expr(
            sql,
            a.as_ptr() as *mut c_char,
            MDB_EQUAL,
            b.as_ptr() as *mut c_char,
        );
        assert_eq!(rc, 1, "mixed string/number comparison should return 1");
        assert_ne!(
            mdb_sql_has_error(&*sql),
            0,
            "mixed comparison should set error"
        );
        let msg = cstr(mdb_sql_last_error(&mut *sql));
        assert!(
            msg.contains("strings and numbers"),
            "unexpected error message: `{msg}`"
        );

        mdb_sql_exit(sql);
    }
}

// -------------------- 2. mdb_sql_strptime --------------------

#[test]
fn test_strptime_valid_parse() {
    unsafe {
        let sql = mdb_sql_init();

        // data and format must each be a quoted string literal (leading and
        // trailing '\''); the function strips the quotes itself.
        let data = CString::new("'2000-01-01'").unwrap();
        let fmt = CString::new("'%Y-%m-%d'").unwrap();
        let res = mdb_sql_strptime(
            sql,
            data.as_ptr() as *mut c_char,
            fmt.as_ptr() as *mut c_char,
        );
        assert!(
            !res.is_null(),
            "strptime of a valid date should not be null"
        );
        let s = cstr(res);
        libc::free(res as *mut c_void);

        // The output is a JET serial date rendered with "%lf". The decimal
        // separator is normalised to '.'. We assert it parses as a float and
        // matches the value produced by mdb_tm_to_date for 2000-01-01.
        // NOTE: mdb_tm_to_date uses its own day-count convention (it yields
        // 36527 for 2000-01-01, one more than the strict Excel/JET epoch of
        // 1899-12-30 -> 36526). We assert the port's actual value rather than
        // re-deriving the epoch, since the exact convention is what the C code
        // (mdb_tm_to_date in src/libmdb/data.c) implements; the time-of-day
        // part is 0 here so the fractional part is .000000.
        let v: f64 = s
            .parse()
            .unwrap_or_else(|_| panic!("strptime output not a float: `{s}`"));
        assert_eq!(
            v, 36527.0,
            "2000-01-01 should map to JET serial 36527 (mdb_tm_to_date convention)"
        );
        assert!(
            s.contains('.'),
            "output should use '.' decimal separator: `{s}`"
        );

        mdb_sql_exit(sql);
    }
}

#[test]
fn test_strptime_unquoted_is_error() {
    unsafe {
        let sql = mdb_sql_init();

        // Missing surrounding quotes on the data argument -> error, null return.
        let data = CString::new("2000-01-01").unwrap();
        let fmt = CString::new("'%Y-%m-%d'").unwrap();
        let res = mdb_sql_strptime(
            sql,
            data.as_ptr() as *mut c_char,
            fmt.as_ptr() as *mut c_char,
        );
        assert!(res.is_null(), "unquoted data should fail");
        assert_ne!(mdb_sql_has_error(&*sql), 0, "error state should be set");
        let msg = cstr(mdb_sql_last_error(&mut *sql));
        assert!(
            msg.contains("must be a string"),
            "unexpected error: `{msg}`"
        );

        mdb_sql_exit(sql);
    }
}

// -------------------- 3. LIMIT API --------------------

#[test]
fn test_limit_get_set() {
    unsafe {
        let sql = mdb_sql_init();

        // Plain count limit.
        let ten = CString::new("10").unwrap();
        let rc = mdb_sql_add_limit(&mut *sql, ten.as_ptr() as *mut c_char, 0);
        assert_eq!(rc, 0, "add_limit(10,0) should succeed");
        assert_eq!(mdb_sql_get_limit(&*sql), 10, "get_limit should report 10");

        // Percent variant within [0,100] is accepted.
        let fifty = CString::new("50").unwrap();
        let rc = mdb_sql_add_limit(&mut *sql, fifty.as_ptr() as *mut c_char, 1);
        assert_eq!(rc, 0, "add_limit(50, percent) should succeed");
        assert_eq!(mdb_sql_get_limit(&*sql), 50);

        // Percent out of range (>100) is rejected with rc=1.
        let big = CString::new("150").unwrap();
        let rc = mdb_sql_add_limit(&mut *sql, big.as_ptr() as *mut c_char, 1);
        assert_eq!(rc, 1, "percent limit > 100 should return 1");

        mdb_sql_exit(sql);
    }
}

#[test]
fn test_limit_caps_fetch() {
    unsafe {
        let sql = open();

        // Run a query, then install a limit and fetch through mdb_sql_fetch_row
        // (the path that enforces LIMIT).
        let q = CString::new("select CustomerID from Customers").unwrap();
        let res = mdb_sql_run_query(sql, q.as_ptr());
        assert!(res.is_some());

        let five = CString::new("5").unwrap();
        assert_eq!(
            mdb_sql_add_limit(&mut *sql, five.as_ptr() as *mut c_char, 0),
            0
        );
        assert_eq!(mdb_sql_get_limit(&*sql), 5);

        let mut n = 0;
        let cur_table = (*sql).cur_table.expect("cur_table").as_ptr();
        while mdb_sql_fetch_row(sql, cur_table) != 0 {
            n += 1;
            if n > 100 {
                break;
            }
        }
        assert_eq!(n, 5, "LIMIT 5 should cap mdb_sql_fetch_row to 5 rows");
        mdb_sql_reset(sql);

        // Without a limit, the same query yields all 91 rows via the raw path.
        let res = mdb_sql_run_query(sql, q.as_ptr());
        assert!(res.is_some());
        let mut all = 0;
        let cur_table = (*sql).cur_table.expect("cur_table").as_ptr();
        while mdb_fetch_row(&mut *cur_table) != 0 {
            all += 1;
            if all > 1000 {
                break;
            }
        }
        assert_eq!(all, 91, "unlimited scan should return all 91 customers");
        mdb_sql_reset(sql);

        mdb_sql_exit(sql);
    }
}

// -------------------- 4. Programmatic query build (no parser) --------------------

#[test]
fn test_programmatic_build_all_columns() {
    unsafe {
        let sql = open();

        // Build "select * from Customers" with no SQL text.
        let tbl = CString::new("Customers").unwrap();
        assert_eq!(mdb_sql_add_table(&mut *sql, tbl.as_ptr() as *mut c_char), 0);
        mdb_sql_all_columns(&mut *sql);
        mdb_sql_select(sql);
        assert_eq!(
            mdb_sql_has_error(&*sql),
            0,
            "select should not error: {}",
            cstr(mdb_sql_last_error(&mut *sql))
        );
        assert!((*sql).cur_table.is_some(), "cur_table should be set");

        // Customers has 11 columns; all_columns should populate them.
        assert_eq!(
            (*sql).num_columns,
            11,
            "select * should expand to 11 columns"
        );

        // Bind and fetch -> 91 rows, matching the run_query path.
        assert_ne!(mdb_sql_bind_all(sql), -1, "bind_all should succeed");
        let mut n = 0;
        let cur_table = (*sql).cur_table.expect("cur_table").as_ptr();
        while mdb_fetch_row(&mut *cur_table) != 0 {
            n += 1;
            if n > 1000 {
                break;
            }
        }
        assert_eq!(
            n, 91,
            "programmatic select * from Customers should yield 91 rows"
        );

        mdb_sql_exit(sql);
    }
}

#[test]
fn test_programmatic_build_specific_columns() {
    unsafe {
        let sql = open();

        let tbl = CString::new("Customers").unwrap();
        let c1 = CString::new("CustomerID").unwrap();
        let c2 = CString::new("City").unwrap();
        assert_eq!(mdb_sql_add_table(&mut *sql, tbl.as_ptr() as *mut c_char), 0);
        assert_eq!(mdb_sql_add_column(&mut *sql, c1.as_ptr() as *mut c_char), 0);
        assert_eq!(mdb_sql_add_column(&mut *sql, c2.as_ptr() as *mut c_char), 0);
        mdb_sql_select(sql);
        assert_eq!(
            mdb_sql_has_error(&*sql),
            0,
            "select error: {}",
            cstr(mdb_sql_last_error(&mut *sql))
        );
        assert_eq!((*sql).num_columns, 2);

        // Bind the two columns explicitly and read the first row.
        let mut buf1 = vec![0u8; (*(*sql).mdb.expect("mdb").as_ptr()).bind_size as usize];
        let mut buf2 = vec![0u8; (*(*sql).mdb.expect("mdb").as_ptr()).bind_size as usize];
        assert_ne!(
            mdb_sql_bind_column(
                sql,
                1,
                buf1.as_mut_ptr() as *mut c_void,
                std::ptr::null_mut()
            ),
            -1
        );
        assert_ne!(
            mdb_sql_bind_column(
                sql,
                2,
                buf2.as_mut_ptr() as *mut c_void,
                std::ptr::null_mut()
            ),
            -1
        );

        let mut n = 0;
        let mut first_id = String::new();
        let mut first_city = String::new();
        let cur_table = (*sql).cur_table.expect("cur_table").as_ptr();
        while mdb_fetch_row(&mut *cur_table) != 0 {
            if n == 0 {
                first_id = cstr(buf1.as_ptr() as *const c_char);
                first_city = cstr(buf2.as_ptr() as *const c_char);
            }
            n += 1;
            if n > 1000 {
                break;
            }
        }
        assert_eq!(n, 91, "two-column programmatic select should yield 91 rows");
        // First customer is ALFKI in Berlin (matches tests/sql.rs run_query path).
        assert_eq!(first_id, "ALFKI");
        assert_eq!(first_city, "Berlin");

        mdb_sql_exit(sql);
    }
}

#[test]
fn test_programmatic_matches_run_query() {
    unsafe {
        // run_query path row count.
        let sql = open();
        let q = CString::new("select * from Customers").unwrap();
        let res = mdb_sql_run_query(sql, q.as_ptr());
        assert!(res.is_some());
        let mut rq = 0;
        let cur_table = (*sql).cur_table.expect("cur_table").as_ptr();
        while mdb_fetch_row(&mut *cur_table) != 0 {
            rq += 1;
            if rq > 1000 {
                break;
            }
        }
        let rq_cols = (*sql).num_columns;
        mdb_sql_exit(sql);

        // programmatic path row count.
        let sql = open();
        let tbl = CString::new("Customers").unwrap();
        mdb_sql_add_table(&mut *sql, tbl.as_ptr() as *mut c_char);
        mdb_sql_all_columns(&mut *sql);
        mdb_sql_select(sql);
        mdb_sql_bind_all(sql);
        let mut pb = 0;
        let cur_table = (*sql).cur_table.expect("cur_table").as_ptr();
        while mdb_fetch_row(&mut *cur_table) != 0 {
            pb += 1;
            if pb > 1000 {
                break;
            }
        }
        let pb_cols = (*sql).num_columns;
        mdb_sql_exit(sql);

        assert_eq!(rq, pb, "programmatic and run_query row counts should match");
        assert_eq!(rq_cols, pb_cols, "column counts should match");
        assert_eq!(rq, 91);
    }
}

// -------------------- 5. Error state --------------------

#[test]
fn test_error_state_nonexistent_column() {
    unsafe {
        let sql = open();

        // A column that doesn't exist -> mdb_sql_select records an error and
        // resets the builder state.
        let tbl = CString::new("Customers").unwrap();
        let bad = CString::new("NoSuchColumn").unwrap();
        mdb_sql_add_table(&mut *sql, tbl.as_ptr() as *mut c_char);
        mdb_sql_add_column(&mut *sql, bad.as_ptr() as *mut c_char);
        mdb_sql_select(sql);

        assert_ne!(
            mdb_sql_has_error(&*sql),
            0,
            "selecting a bad column should set error"
        );
        let msg = cstr(mdb_sql_last_error(&mut *sql));
        assert!(
            msg.contains("NoSuchColumn") || msg.contains("not found"),
            "error message should mention the column: `{msg}`"
        );

        // NOTE: in upstream C, mdb_sql_reset() does NOT zero error_msg (see
        // src/sql/mdbsql.c: it only resets columns/tables/bindings/limits).
        // The error string is cleared at the *start* of the next
        // mdb_sql_run_query (sql->error_msg[0]='\0'). The Rust port matches
        // this. So we first reset the builder state, then verify a subsequent
        // successful run_query clears the error flag.
        mdb_sql_reset(sql);
        assert_ne!(
            mdb_sql_has_error(&*sql),
            0,
            "reset() alone does not clear error_msg in upstream (faithful)"
        );

        let q = CString::new("select CustomerID from Customers").unwrap();
        let res = mdb_sql_run_query(sql, q.as_ptr());
        assert!(res.is_some(), "valid query after error should succeed");
        assert_eq!(
            mdb_sql_has_error(&*sql),
            0,
            "run_query should clear the error flag"
        );
        mdb_sql_reset(sql);

        mdb_sql_exit(sql);
    }
}

#[test]
fn test_error_state_nonexistent_table() {
    unsafe {
        let sql = open();

        let bad = CString::new("NoSuchTable").unwrap();
        mdb_sql_add_table(&mut *sql, bad.as_ptr() as *mut c_char);
        mdb_sql_all_columns(&mut *sql);
        mdb_sql_select(sql);

        assert_ne!(
            mdb_sql_has_error(&*sql),
            0,
            "selecting from a bad table should set error"
        );
        let msg = cstr(mdb_sql_last_error(&mut *sql));
        assert!(
            msg.contains("NoSuchTable") || msg.contains("not a table"),
            "error message should mention the table: `{msg}`"
        );

        mdb_sql_exit(sql);
    }
}
