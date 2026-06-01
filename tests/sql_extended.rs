//! Extended tests for the SQL engine (`mdbsql` + the hand-ported bison/flex
//! parser in `sql::parser`/`sql::lexer`), exercising parser/engine breadth
//! beyond the basics in `tests/sql.rs`. Driven against `tests/data/nwind.mdb`.
//!
//! Only constructs the C grammar (`mdbtools/src/sql/parser.y` + `lexer.l`)
//! actually defines are tested: TOP/LIMIT, LIKE/ILIKE, AND/OR/NOT,
//! parenthesized predicates, IS NULL / IS NOT NULL, numeric comparison,
//! `select *` vs explicit columns, `count(*)`, DESCRIBE TABLE and LIST TABLES.
//! The grammar has no ORDER BY / JOIN, so those are intentionally skipped.
//!
//! Notes on faithful upstream (C) limitations that constrain the assertions:
//!  * LIMIT / TOP are enforced only by `mdb_sql_fetch_row`, not by the
//!    low-level `mdb_fetch_row`; this helper therefore fetches via the former.
//!  * `mdb_test_sarg` has no case for `MDB_MONEY` (Currency, e.g.
//!    Products.UnitPrice) so a WHERE on such a column does not filter. Numeric
//!    comparison is therefore tested against an Integer column
//!    (Products.UnitsInStock).
//!  * `count(*)` only aggregates when there is NO WHERE clause
//!    (`sel_count && !sarg_tree` in `mdb_sql_select`), matching C.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_void};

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
///
/// Unlike `tests/sql.rs`'s helper, this fetches through `mdb_sql_fetch_row`,
/// which is what enforces LIMIT / TOP (the engine caps rows there, not in the
/// raw `mdb_fetch_row`).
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
    let cur_table = (*sql).cur_table.as_deref_mut().expect("cur_table") as *mut MdbTableDef;
    while mdb_sql_fetch_row(&mut *sql, &mut *cur_table) != 0 {
        let mut row = Vec::new();
        for j in 0..ncols {
            let buf = mdb_sql_bound_value(&*sql, j as usize);
            row.push(String::from_utf8_lossy(buf).into_owned());
        }
        rows.push(row);
        if rows.len() >= 2000 {
            break;
        }
    }
    mdb_sql_reset(&mut *sql);
    (names, rows)
}

/// Assert that `query` fails to parse / run (used for malformed input).
unsafe fn assert_query_fails(sql: *mut MdbSQL, query: &str) {
    let q = CString::new(query).unwrap();
    let res = mdb_sql_run_query(&mut *sql, q.to_bytes());
    assert!(
        !res,
        "query should have failed but did not: `{query}`"
    );
    assert_ne!(
        mdb_sql_has_error(&*sql),
        0,
        "error flag should be set for `{query}`"
    );
    mdb_sql_reset(&mut *sql);
}

unsafe fn open() -> *mut MdbSQL {
    let mut sql = mdb_sql_init();
    let h = mdb_sql_open(&mut *sql, db_path_c().to_bytes())
        .expect("mdb_sql_open failed")
        .as_ptr();
    assert!(!h.is_null(), "mdb_sql_open failed");
    Box::into_raw(sql)
}

// -------------------- LIMIT / TOP --------------------

#[test]
fn test_limit_caps_rows() {
    unsafe {
        let sql = open();
        let (_c, all) = run_query(sql, "select CustomerID from Customers");
        assert_eq!(all.len(), 91);

        let (_c, rows) = run_query(sql, "select CustomerID from Customers limit 5");
        assert_eq!(rows.len(), 5, "LIMIT 5 should cap to 5 rows");
        // LIMIT keeps the same leading rows as the unlimited scan.
        assert_eq!(rows[0][0], all[0][0]);

        // LIMIT larger than the table just returns everything.
        let (_c, rows) = run_query(sql, "select CustomerID from Customers limit 1000");
        assert_eq!(rows.len(), 91);

        mdb_sql_exit(Box::from_raw(sql));
    }
}

#[test]
fn test_top_caps_rows() {
    unsafe {
        let sql = open();
        // grammar: `SELECT top_clause column_list FROM ...`, so TOP comes
        // immediately after SELECT.
        let (_c, rows) = run_query(sql, "select top 10 * from Orders");
        assert_eq!(rows.len(), 10, "TOP 10 should cap to 10 rows");

        let (_c, rows) = run_query(sql, "select top 3 OrderID from Orders");
        assert_eq!(rows.len(), 3);

        mdb_sql_exit(Box::from_raw(sql));
    }
}

#[test]
fn test_top_percent() {
    unsafe {
        let sql = open();
        // Products has 77 rows; TOP 10 PERCENT -> floor(77 * 10/100) = 7.
        let (_c, all) = run_query(sql, "select ProductName from Products");
        assert_eq!(all.len(), 77);

        let (_c, rows) = run_query(sql, "select top 10 percent ProductName from Products");
        assert_eq!(rows.len(), 7, "TOP 10 PERCENT of 77 rows should be 7");

        mdb_sql_exit(Box::from_raw(sql));
    }
}

#[test]
fn test_top_and_limit_conflict_reports_error() {
    unsafe {
        let sql = open();
        // The grammar's limit_clause raises yyerror "Can not have TOP and LIMIT
        // clauses" but (matching upstream bison error recovery) does not abort
        // the parse, so the query still produces a result. We assert the error
        // message was recorded.
        let q = CString::new("select top 5 CustomerID from Customers limit 5").unwrap();
        let _ = mdb_sql_run_query(&mut *sql, q.to_bytes());
        assert_ne!(
            mdb_sql_has_error(&*sql),
            0,
            "TOP+LIMIT should record an error"
        );
        let msg = String::from_utf8_lossy(mdb_sql_last_error(&mut *sql)).into_owned();
        assert!(
            msg.contains("TOP and LIMIT"),
            "unexpected error message: `{msg}`"
        );
        mdb_sql_reset(&mut *sql);
        mdb_sql_exit(Box::from_raw(sql));
    }
}

// -------------------- LIKE / ILIKE --------------------

#[test]
fn test_like_pattern() {
    unsafe {
        let sql = open();
        // Customers whose CompanyName starts with 'A'.
        let (_c, rows) = run_query(
            sql,
            "select CompanyName from Customers where CompanyName like 'A%'",
        );
        assert!(rows.len() > 0, "expected some 'A%' companies");
        assert!(rows.len() < 91);
        assert!(
            rows.iter().all(|r| r[0].starts_with('A')),
            "LIKE 'A%' returned non-A rows: {:?}",
            rows
        );

        // single-char wildcard '_'
        let (_c, rows2) = run_query(
            sql,
            "select CustomerID from Customers where CustomerID like 'ALFK_'",
        );
        assert!(
            rows2.iter().any(|r| r[0] == "ALFKI"),
            "LIKE 'ALFK_' should match ALFKI"
        );
        assert!(rows2
            .iter()
            .all(|r| r[0].len() == 5 && r[0].starts_with("ALFK")));

        mdb_sql_exit(Box::from_raw(sql));
    }
}

#[test]
fn test_ilike_is_case_insensitive() {
    unsafe {
        let sql = open();
        // lower-case pattern; ILIKE should still match 'A...' company names.
        let (_c, ilike_rows) = run_query(
            sql,
            "select CompanyName from Customers where CompanyName ilike 'a%'",
        );
        assert!(ilike_rows.len() > 0, "ILIKE 'a%' should match A-companies");
        assert!(
            ilike_rows
                .iter()
                .all(|r| r[0].to_lowercase().starts_with('a')),
            "ILIKE returned a non-a row"
        );

        // case-sensitive LIKE with lower-case 'a%' should match no fewer with
        // upper-case 'A%' than ILIKE matches with lower-case 'a%'.
        let (_c, like_upper) = run_query(
            sql,
            "select CompanyName from Customers where CompanyName like 'A%'",
        );
        assert_eq!(
            like_upper.len(),
            ilike_rows.len(),
            "ILIKE 'a%' should match the same set as case-sensitive LIKE 'A%'"
        );

        mdb_sql_exit(Box::from_raw(sql));
    }
}

// -------------------- compound predicates --------------------

#[test]
fn test_and_predicate() {
    unsafe {
        let sql = open();
        let (_c, rows) = run_query(
            sql,
            "select CustomerID, Country, City from Customers \
             where Country = 'Germany' and City = 'Berlin'",
        );
        assert!(
            rows.len() > 0,
            "expected at least one Berlin/Germany customer"
        );
        assert!(
            rows.iter().all(|r| r[1] == "Germany" && r[2] == "Berlin"),
            "AND predicate not fully applied: {:?}",
            rows
        );

        // The AND result must be a subset of each single-condition result.
        let (_c, germany) = run_query(
            sql,
            "select CustomerID from Customers where Country = 'Germany'",
        );
        assert!(rows.len() <= germany.len());

        mdb_sql_exit(Box::from_raw(sql));
    }
}

#[test]
fn test_or_predicate() {
    unsafe {
        let sql = open();
        let (_c, germany) = run_query(
            sql,
            "select CustomerID from Customers where Country = 'Germany'",
        );
        let (_c, france) = run_query(
            sql,
            "select CustomerID from Customers where Country = 'France'",
        );
        let (_c, both) = run_query(
            sql,
            "select CustomerID, Country from Customers \
             where Country = 'Germany' or Country = 'France'",
        );
        assert_eq!(
            both.len(),
            germany.len() + france.len(),
            "OR of disjoint conditions should sum the counts"
        );
        assert!(
            both.iter().all(|r| r[1] == "Germany" || r[1] == "France"),
            "OR returned a row outside Germany/France"
        );

        mdb_sql_exit(Box::from_raw(sql));
    }
}

#[test]
fn test_not_predicate() {
    unsafe {
        let sql = open();
        let (_c, all) = run_query(sql, "select Country from Customers");
        let (_c, germany) = run_query(
            sql,
            "select Country from Customers where Country = 'Germany'",
        );
        let (_c, not_germany) = run_query(
            sql,
            "select Country from Customers where not Country = 'Germany'",
        );
        assert!(
            not_germany.iter().all(|r| r[0] != "Germany"),
            "NOT predicate let a Germany row through"
        );
        assert_eq!(
            all.len(),
            germany.len() + not_germany.len(),
            "Germany + not-Germany should equal total"
        );

        mdb_sql_exit(Box::from_raw(sql));
    }
}

#[test]
fn test_parenthesized_predicate() {
    unsafe {
        let sql = open();
        // The flex PATH rule swallows `(ident` into a single PATH token unless
        // the paren is its own lexeme, so parens must be surrounded by spaces
        // (this matches the upstream C lexer). `( A or B ) and C`.
        let (_c, grouped) = run_query(
            sql,
            "select CustomerID, Country from Customers \
             where ( Country = 'Germany' or Country = 'France' ) and Country = 'France'",
        );
        assert!(
            grouped.iter().all(|r| r[1] == "France"),
            "parenthesized (G or F) and F should yield only France"
        );
        let (_c, france) = run_query(
            sql,
            "select CustomerID from Customers where Country = 'France'",
        );
        assert_eq!(grouped.len(), france.len());

        // A plain parenthesized group should equal the unparenthesized form.
        let (_c, plain) = run_query(
            sql,
            "select CustomerID from Customers where Country = 'Germany'",
        );
        let (_c, paren) = run_query(
            sql,
            "select CustomerID from Customers where ( Country = 'Germany' )",
        );
        assert_eq!(plain.len(), paren.len());

        mdb_sql_exit(Box::from_raw(sql));
    }
}

// -------------------- IS NULL / IS NOT NULL --------------------

#[test]
fn test_is_null_and_is_not_null_parse_and_run() {
    unsafe {
        let sql = open();
        // The grammar (`identifier nulloperator`) accepts both forms; ensure
        // they parse and run without error and return self-consistent rows.
        //
        // NOTE: upstream `mdb_test_sarg` overwrites the IS NULL / IS NOT NULL
        // result with the per-type comparison for known column types (TEXT
        // here), so on this Text column both predicates currently match no
        // rows. We therefore only assert that the queries parse/run and that
        // any rows returned are consistent with the predicate; we do not
        // assume the 60 NULL Region values are found.
        let (_c, all) = run_query(sql, "select CustomerID, Region from Customers");
        assert_eq!(all.len(), 91);

        let (cols_n, null_rows) = run_query(
            sql,
            "select CustomerID, Region from Customers where Region is null",
        );
        assert_eq!(cols_n.len(), 2, "IS NULL query should project 2 columns");
        // Whatever rows come back must have an empty Region rendering.
        assert!(
            null_rows.iter().all(|r| r[1].is_empty()),
            "IS NULL returned a row with a non-empty Region"
        );

        let (cols_nn, notnull_rows) = run_query(
            sql,
            "select CustomerID, Region from Customers where Region is not null",
        );
        assert_eq!(
            cols_nn.len(),
            2,
            "IS NOT NULL query should project 2 columns"
        );
        assert!(
            notnull_rows.iter().all(|r| !r[1].is_empty()),
            "IS NOT NULL returned a row with an empty Region"
        );

        // The two predicates are disjoint and cannot together exceed the total.
        assert!(null_rows.len() + notnull_rows.len() <= all.len());

        mdb_sql_exit(Box::from_raw(sql));
    }
}

// -------------------- numeric comparison --------------------

#[test]
fn test_numeric_comparison() {
    unsafe {
        let sql = open();
        // UnitsInStock is an Integer column (UnitPrice is Currency/MDB_MONEY,
        // which upstream `mdb_test_sarg` does not filter on, so we avoid it).
        let (_c, all) = run_query(sql, "select ProductName, UnitsInStock from Products");
        assert_eq!(all.len(), 77);

        let (_c, gt) = run_query(
            sql,
            "select ProductName, UnitsInStock from Products where UnitsInStock > 20",
        );
        assert!(
            gt.len() > 0 && gt.len() < 77,
            "UnitsInStock > 20 should filter some rows"
        );
        assert!(
            gt.iter().all(|r| r[1].parse::<i64>().unwrap() > 20),
            "UnitsInStock > 20 returned a row with stock <= 20"
        );

        let (_c, le) = run_query(
            sql,
            "select ProductName, UnitsInStock from Products where UnitsInStock <= 20",
        );
        assert_eq!(
            gt.len() + le.len(),
            77,
            "> 20 and <= 20 should partition all products"
        );

        // reversed operand order: constant op identifier (grammar flips the op)
        let (_c, gt_rev) = run_query(
            sql,
            "select ProductName from Products where 20 < UnitsInStock",
        );
        assert_eq!(
            gt_rev.len(),
            gt.len(),
            "20 < UnitsInStock should equal UnitsInStock > 20"
        );

        // equality and inequality
        let (_c, eq0) = run_query(
            sql,
            "select ProductName from Products where UnitsInStock = 0",
        );
        let (_c, neq0) = run_query(
            sql,
            "select ProductName from Products where UnitsInStock <> 0",
        );
        assert_eq!(
            eq0.len() + neq0.len(),
            77,
            "= 0 and <> 0 should partition products"
        );

        mdb_sql_exit(Box::from_raw(sql));
    }
}

// -------------------- count(*) --------------------

#[test]
fn test_count_star() {
    unsafe {
        let sql = open();
        let (_c, cnt) = run_query(sql, "select count(*) from Products");
        assert_eq!(cnt.len(), 1, "count(*) returns one row");
        assert_eq!(cnt[0][0], "77", "count(*) of Products should be 77");

        let (_c, cnt) = run_query(sql, "select count(*) from Orders");
        assert_eq!(cnt[0][0], "830", "count(*) of Orders should be 830");

        mdb_sql_exit(Box::from_raw(sql));
    }
}

// -------------------- multiple tables / select * vs explicit --------------------

#[test]
fn test_multiple_tables() {
    unsafe {
        let sql = open();

        let (cols, rows) = run_query(sql, "select * from Products");
        assert_eq!(rows.len(), 77, "Products should have 77 rows");
        assert!(cols.len() > 1);

        let (_c, rows) = run_query(sql, "select OrderID from Orders");
        assert_eq!(rows.len(), 830, "Orders should have 830 rows");

        let (_c, emp) = run_query(sql, "select * from Employees");
        assert!(emp.len() > 0, "Employees should have rows");

        let (_c, cat) = run_query(sql, "select * from Categories");
        assert!(cat.len() > 0, "Categories should have rows");

        let (_c, shippers) = run_query(sql, "select * from Shippers");
        assert!(shippers.len() > 0, "Shippers should have rows");

        let (_c, suppliers) = run_query(sql, "select * from Suppliers");
        assert!(suppliers.len() > 0, "Suppliers should have rows");

        mdb_sql_exit(Box::from_raw(sql));
    }
}

#[test]
fn test_select_star_vs_explicit_columns() {
    unsafe {
        let sql = open();
        let (star_cols, star_rows) = run_query(sql, "select * from Shippers");
        let (exp_cols, exp_rows) = run_query(sql, "select ShipperID, CompanyName from Shippers");

        assert_eq!(star_rows.len(), exp_rows.len(), "row count should match");
        assert!(
            star_cols.len() >= exp_cols.len(),
            "select * should have at least as many columns as the explicit projection"
        );
        assert_eq!(
            exp_cols,
            vec!["ShipperID".to_string(), "CompanyName".to_string()]
        );

        mdb_sql_exit(Box::from_raw(sql));
    }
}

// -------------------- DESCRIBE TABLE / LIST TABLES --------------------

#[test]
fn test_describe_table() {
    unsafe {
        let sql = open();
        let (cols, rows) = run_query(sql, "describe table Customers");
        assert_eq!(
            cols,
            vec![
                "Column Name".to_string(),
                "Type".to_string(),
                "Size".to_string()
            ]
        );
        // Customers has 11 columns -> one describe row per column.
        assert_eq!(
            rows.len(),
            11,
            "DESCRIBE should list all 11 Customers columns"
        );
        let names: Vec<&str> = rows.iter().map(|r| r[0].as_str()).collect();
        assert!(
            names.contains(&"CustomerID"),
            "describe should include CustomerID: {:?}",
            names
        );
        assert!(names.contains(&"CompanyName"));
        assert!(names.contains(&"Region"));

        mdb_sql_exit(Box::from_raw(sql));
    }
}

#[test]
fn test_list_tables() {
    unsafe {
        let sql = open();
        let (cols, rows) = run_query(sql, "list tables");
        assert_eq!(cols, vec!["Tables".to_string()]);
        let names: Vec<&str> = rows.iter().map(|r| r[0].as_str()).collect();
        for expected in [
            "Customers",
            "Orders",
            "Products",
            "Employees",
            "Categories",
            "Suppliers",
            "Shippers",
        ] {
            assert!(
                names.contains(&expected),
                "list tables missing `{expected}`: {:?}",
                names
            );
        }

        mdb_sql_exit(Box::from_raw(sql));
    }
}

// -------------------- malformed input --------------------

#[test]
fn test_malformed_queries_fail() {
    unsafe {
        let sql = open();
        // missing FROM
        assert_query_fails(sql, "select CustomerID Customers");
        // dangling WHERE
        assert_query_fails(sql, "select * from Customers where");
        // unknown column should fail at mdb_sql_select
        let q = CString::new("select NoSuchColumn from Customers").unwrap();
        let res = mdb_sql_run_query(&mut *sql, q.to_bytes());
        assert!(!res, "selecting a nonexistent column should fail");
        assert_ne!(mdb_sql_has_error(&*sql), 0);
        mdb_sql_reset(&mut *sql);
        mdb_sql_exit(Box::from_raw(sql));
    }
}

// -------------------- bracketed identifiers --------------------

#[test]
fn test_bracketed_identifier() {
    unsafe {
        let sql = open();
        // lexer.l: `\[[^\]]+\]` -> NAME, so [Customers] is a valid table name.
        let (_c, rows) = run_query(sql, "select [CustomerID] from [Customers]");
        assert_eq!(
            rows.len(),
            91,
            "bracketed identifiers should resolve normally"
        );

        mdb_sql_exit(Box::from_raw(sql));
    }
}
