//! Tests for the SQL engine (`mdbsql` + the hand-ported bison/flex parser in
//! `sql::parser`/`sql::lexer`), driven against `tests/data/nwind.mdb`.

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

/// Run `query`, returning (column names, rows-as-string-vectors).
unsafe fn run_query(sql: *mut MdbSQL, query: &str) -> (Vec<String>, Vec<Vec<String>>) {
    let q = CString::new(query).unwrap();
    let res = mdb_sql_run_query(&mut *sql, q.to_bytes());
    assert!(
        res,
        "query failed: `{query}` err=`{}`",
        String::from_utf8_lossy(mdb_sql_last_error(&mut *sql)).into_owned()
    );

    let ncols = (*sql).num_columns;
    let mut names = Vec::new();
    for j in 0..ncols {
        let col = &(&(*sql).columns)[j as usize];
        names.push((*col).name_string());
    }

    let mut rows = Vec::new();
    let mdb = (*sql).mdb.as_deref_mut().expect("sql mdb handle") as *mut MdbHandle;
    let cur_table = (*sql).cur_table.as_deref_mut().expect("cur_table") as *mut MdbTableDef;
    while mdb_fetch_row(&mut *mdb, &mut *cur_table) != 0 {
        let mut row = Vec::new();
        for j in 0..ncols {
            let buf = mdb_sql_bound_value(&*sql, j as usize);
            row.push(String::from_utf8_lossy(buf).into_owned());
        }
        rows.push(row);
        if rows.len() >= 1000 {
            break;
        }
    }
    mdb_sql_reset(&mut *sql);
    (names, rows)
}

#[test]
fn test_sql_select_star() {
    unsafe {
        let mut sql = mdb_sql_init();
        let h = mdb_sql_open(&mut sql, db_path_c().to_bytes())
            .expect("mdb_sql_open failed")
            .as_ptr();
        assert!(!h.is_null(), "mdb_sql_open failed");

        let (cols, rows) = run_query(&mut *sql, "select * from Customers");
        eprintln!(
            "select * from Customers -> {} cols, {} rows",
            cols.len(),
            rows.len()
        );
        assert_eq!(cols.len(), 11, "expected 11 columns");
        assert_eq!(rows.len(), 91, "expected 91 rows");
        assert_eq!(rows[0][0], "ALFKI");

        mdb_sql_exit(sql);
    }
}

#[test]
fn test_sql_projection() {
    unsafe {
        let mut sql = mdb_sql_init();
        let _ = mdb_sql_open(&mut sql, db_path_c().to_bytes());

        let (cols, rows) = run_query(&mut *sql, "select CustomerID, City from Customers");
        assert_eq!(cols, vec!["CustomerID".to_string(), "City".to_string()]);
        assert_eq!(rows.len(), 91);
        // first customer ALFKI is in Berlin
        assert_eq!(rows[0][0], "ALFKI");
        assert_eq!(rows[0][1], "Berlin");

        mdb_sql_exit(sql);
    }
}

#[test]
fn test_sql_where_clause() {
    unsafe {
        let mut sql = mdb_sql_init();
        let _ = mdb_sql_open(&mut sql, db_path_c().to_bytes());

        let (_cols, rows) = run_query(
            &mut *sql,
            "select CustomerID, Country from Customers where Country = 'Germany'",
        );
        eprintln!("Germany customers: {}", rows.len());
        assert!(!rows.is_empty(), "expected some German customers");
        assert!(rows.len() < 91, "WHERE did not filter anything");
        assert!(
            rows.iter().all(|r| r[1] == "Germany"),
            "WHERE returned non-Germany rows"
        );

        mdb_sql_exit(sql);
    }
}

#[test]
fn test_sql_count_star() {
    unsafe {
        let mut sql = mdb_sql_init();
        let _ = mdb_sql_open(&mut sql, db_path_c().to_bytes());

        let (_cols, rows) = run_query(&mut *sql, "select count(*) from Customers");
        eprintln!("count(*) -> {:?}", rows);
        assert_eq!(rows.len(), 1, "count(*) should return one row");
        assert_eq!(rows[0][0], "91", "count(*) should be 91");

        mdb_sql_exit(sql);
    }
}

#[test]
fn test_sql_parse_error_is_reported() {
    {
        let mut sql = mdb_sql_init();
        let _ = mdb_sql_open(&mut sql, db_path_c().to_bytes());

        let q = CString::new("this is not valid sql").unwrap();
        let res = mdb_sql_run_query(&mut sql, q.to_bytes());
        assert!(!res, "invalid SQL should fail");
        assert_ne!(mdb_sql_has_error(&sql), 0, "error flag should be set");
        eprintln!(
            "parse error msg: {}",
            String::from_utf8_lossy(mdb_sql_last_error(&mut sql)).into_owned()
        );

        mdb_sql_exit(sql);
    }
}
