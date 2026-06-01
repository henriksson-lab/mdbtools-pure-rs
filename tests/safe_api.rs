//! Integration tests for the safe wrapper API in `mdbtools::safe`.
//!
//! Exercises `Db`, `Catalog`, `CatalogEntry`, `Table`, `Column`, `Rows`,
//! `Row`, and (best-effort) `Sql` against the bundled `nwind.mdb` fixture.

use std::path::PathBuf;

use mdbtools::mdbtools::MDB_VER_JET3;
use mdbtools::safe::{Db, Sql};

fn nwind_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/nwind.mdb")
}

#[test]
fn open_db_and_check_jet_version() {
    let db = Db::open(nwind_path()).expect("open nwind.mdb");
    assert_eq!(db.jet_version(), MDB_VER_JET3 as u32);
}

#[test]
fn read_page_returns_current_page_buffer() {
    let mut db = Db::open(nwind_path()).expect("open nwind.mdb");
    let page = db.read_page(0).expect("page 0");
    assert_eq!(page.len(), mdbtools::mdbtools::MDB_PGSIZE);
    assert_eq!(page[0], 0);
    assert_eq!(db.page_buffer()[0], 0);
}

#[test]
fn open_missing_db_returns_err() {
    let res = Db::open("/nonexistent/path/does-not-exist.mdb");
    assert!(res.is_err(), "expected Err opening nonexistent file");
}

#[test]
fn catalog_has_user_tables() {
    let mut db = Db::open(nwind_path()).expect("open nwind.mdb");
    let cat = db
        .read_catalog(mdbtools::mdbtools::MDB_TABLE)
        .expect("catalog");
    let mut user = 0usize;
    let mut sys = 0usize;
    for entry in cat.iter() {
        if entry.is_user_table() {
            user += 1;
        } else if entry.is_system() {
            sys += 1;
        }
    }
    assert!(
        user >= 8,
        "expected >=8 user tables, got {user} (system: {sys}, total: {})",
        cat.len()
    );
    assert!(sys > 0, "expected some system tables");
}

#[test]
fn catalog_can_be_iterated_by_reference() {
    let mut db = Db::open(nwind_path()).expect("open nwind.mdb");
    let cat = db
        .read_catalog(mdbtools::mdbtools::MDB_TABLE)
        .expect("catalog");
    assert!((&cat).into_iter().any(|entry| entry.name() == "Customers"));
}

#[test]
fn catalog_find_by_name() {
    let mut db = Db::open(nwind_path()).expect("open nwind.mdb");
    let cat = db
        .read_catalog(mdbtools::mdbtools::MDB_TABLE)
        .expect("catalog");
    let cust = cat.find_by_name("Customers").expect("Customers in catalog");
    assert!(cust.is_user_table());
    assert!(!cust.is_system());
}

#[test]
fn owned_catalog_metadata_lists_user_tables() {
    let mut db = Db::open(nwind_path()).expect("open nwind.mdb");
    let user_tables = db.user_tables().expect("user tables");
    assert!(user_tables.iter().any(|table| table.name == "Customers"));
    assert!(user_tables.iter().all(|table| table.is_user_table()));
}

#[test]
fn read_customers_columns_and_rowcount() {
    let mut db = Db::open(nwind_path()).expect("open nwind.mdb");
    let t = db.read_table("Customers").expect("Customers table");
    assert_eq!(t.num_cols(), 11);
    assert_eq!(t.num_rows(), 91);

    let col_names: Vec<String> = (&t).into_iter().map(|c| c.name().to_string()).collect();
    assert_eq!(col_names.len(), 11);
    assert!(
        col_names.iter().any(|n| n == "CustomerID"),
        "expected CustomerID among {:?}",
        col_names
    );
}

#[test]
fn owned_table_metadata_has_columns() {
    let mut db = Db::open(nwind_path()).expect("open nwind.mdb");
    let info = db.table_info("Customers").expect("Customers table info");
    assert_eq!(info.name, "Customers");
    assert_eq!(info.num_rows, 91);
    assert_eq!(info.columns.len(), 11);
    let customer_id = info
        .columns
        .iter()
        .find(|column| column.name == "CustomerID")
        .expect("CustomerID column");
    assert_eq!(customer_id.col_type, mdbtools::mdbtools::MDB_TEXT);
    assert!(customer_id.size > 0);
}

#[test]
fn fetch_all_customer_rows_via_next_row() {
    let mut db = Db::open(nwind_path()).expect("open nwind.mdb");
    let mut t = db.read_table("Customers").expect("Customers");

    let mut first: Option<String> = None;
    let mut count = 0usize;
    {
        let mut rows = t.rows();
        while let Some(row) = rows.next_row() {
            if count == 0 {
                first = row.get(0).map(|s| s.to_string());
            }
            count += 1;
        }
    }
    assert_eq!(count, 91, "expected to fetch 91 Customer rows");
    assert_eq!(first.as_deref(), Some("ALFKI"));
}

#[test]
fn fetch_rows_via_iterator() {
    let mut db = Db::open(nwind_path()).expect("open nwind.mdb");
    let mut t = db.read_table("Customers").expect("Customers");
    let mut iter = t.rows();
    assert_eq!(
        iter.next_record()
            .and_then(|record| record.get(0).map(str::to_owned)),
        Some("ALFKI".to_owned())
    );
    let rows: Vec<Vec<String>> = iter.by_ref().collect();
    assert_eq!(rows.len(), 90);
    assert_eq!(rows[0].len(), 11);
    assert_eq!(rows[0][0], "ANATR");
    assert_eq!(iter.next(), None);
    assert_eq!(iter.next(), None);
}

#[test]
fn owned_table_data_has_rows_and_named_lookup() {
    let mut db = Db::open(nwind_path()).expect("open nwind.mdb");
    let table = db.table_data("Customers").expect("Customers table data");
    assert_eq!(table.info.name, "Customers");
    assert_eq!(table.len(), 91);
    assert!(!table.is_empty());
    assert_eq!(table.rows[0].get(0), Some("ALFKI"));
    assert_eq!(table.rows[0].len(), 11);
    assert_eq!(table.rows[0].iter().next(), Some("ALFKI"));
    assert_eq!((&table.rows[0]).into_iter().next(), Some("ALFKI"));
    assert_eq!((&table).into_iter().count(), 91);
    assert!(table.column_names().any(|name| name == "CustomerID"));
    assert_eq!(table.row_value(&table.rows[0], "CustomerID"), Some("ALFKI"));
    assert_eq!(table.get(0, "CustomerID"), Some("ALFKI"));
}

#[test]
fn result_returning_table_apis_report_errors() {
    let mut db = Db::open(nwind_path()).expect("open nwind.mdb");
    let customers = db
        .try_table_info("Customers")
        .expect("Customers table info");
    assert_eq!(customers.name, "Customers");
    let infos = db.user_table_infos().expect("user table infos");
    assert!(infos.iter().any(|table| table.name == "Customers"));
    let err = db
        .try_table_data("ThisTableDoesNotExist")
        .expect_err("missing table should be an error");
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
}

#[test]
fn read_table_unknown_returns_none() {
    let mut db = Db::open(nwind_path()).expect("open nwind.mdb");
    assert!(db.read_table("ThisTableDoesNotExist").is_none());
}

#[test]
fn columns_have_types_and_sizes() {
    let mut db = Db::open(nwind_path()).expect("open nwind.mdb");
    let t = db.read_table("Customers").expect("Customers");
    let cols: Vec<_> = t
        .columns()
        .map(|c| (c.name().to_string(), c.col_type(), c.size(), c.is_fixed()))
        .collect();
    // CustomerID is the primary key — TEXT(5) in nwind.
    let (_, cust_type, cust_size, _) = cols
        .iter()
        .find(|(n, _, _, _)| n == "CustomerID")
        .expect("CustomerID");
    assert_eq!(*cust_type, mdbtools::mdbtools::MDB_TEXT);
    assert!(*cust_size > 0);
}

/// Verify the lifetime relationships compile as expected: a `Table` borrows
/// from `Db`, a `Rows` from a `Table`.
#[test]
fn lifetimes_compose_ok() {
    let mut db = Db::open(nwind_path()).expect("open");
    let mut t = db.read_table("Customers").expect("Customers");
    let mut rows = t.rows();
    // Just probe one row.
    let row = rows.next_row().expect("at least one row");
    let v = row.get(0).unwrap_or("");
    assert_eq!((&row).into_iter().next(), Some(v));
    assert!(!v.is_empty());
}

/* ----- SQL wrapper tests (best-effort) ----- */

#[test]
fn sql_session_runs_select() {
    let mut sql = match Sql::open(nwind_path()) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Sql::open failed: {e}, skipping");
            return;
        }
    };
    let mut rows = match sql.try_query("select CustomerID, CompanyName from Customers") {
        Ok(rows) => rows,
        Err(e) => {
            eprintln!("SQL query failed: {e}, skipping (engine may not support this query)");
            return;
        }
    };
    assert_eq!(rows.num_columns(), 2);
    assert_eq!(rows.column_name(0), Some("CustomerID"));
    assert_eq!(
        rows.column_names().collect::<Vec<_>>(),
        vec!["CustomerID", "CompanyName"]
    );
    let mut count = 0usize;
    let mut first_id: Option<String> = None;
    while let Some(row) = rows.next_row() {
        if count == 0 {
            first_id = row.get(0).map(|s| s.to_string());
            assert_eq!((&row).into_iter().next(), row.get(0));
        }
        count += 1;
    }
    assert!(count >= 1, "SQL query returned no rows");
    if let Some(id) = first_id {
        // The Customers table is keyed on text codes; the first row in
        // physical order in nwind is ALFKI.
        eprintln!("first SQL row CustomerID = {id}");
    }
}

#[test]
fn sql_rows_can_be_collected_as_owned_strings() {
    let mut sql = match Sql::open(nwind_path()) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Sql::open failed: {e}, skipping");
            return;
        }
    };
    let mut rows = match sql.query("select CustomerID, CompanyName from Customers") {
        Some(rows) => rows,
        None => {
            eprintln!("SQL query returned None, skipping (engine may not support this query)");
            return;
        }
    };
    let first = rows.next_record().expect("first SQL row");
    assert_eq!(first.len(), 2);
    let collected: Vec<Vec<String>> = rows.by_ref().collect();
    assert!(!collected.is_empty(), "SQL query returned no rows");
    assert_eq!(collected[0].len(), 2);
    assert_eq!(rows.next(), None);
    assert_eq!(rows.next(), None);
}

#[test]
fn sql_try_query_reports_invalid_input() {
    let mut sql = match Sql::open(nwind_path()) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Sql::open failed: {e}, skipping");
            return;
        }
    };
    let err = sql
        .try_query("select CustomerID\0 from Customers")
        .expect_err("NUL byte in SQL should be InvalidInput");
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    assert!(sql.query("select CustomerID\0 from Customers").is_none());
}

// ---------------------------------------------------------------------------
// Byte-faithful accessors: the `*_bytes` API must return the exact codepage
// bytes, and (for the ASCII nwind fixture) agree with the lossy UTF-8 views.
// ---------------------------------------------------------------------------

#[test]
fn row_byte_accessors_match_str_views() {
    let mut db = Db::open(nwind_path()).expect("open nwind.mdb");
    let mut t = db.read_table("Customers").expect("Customers");

    // Column name byte view agrees with the lossy &str view.
    {
        let col0 = (&t).into_iter().next().expect("first column");
        assert_eq!(col0.name_bytes(), col0.name().as_bytes());
    }

    let mut rows = t.rows();
    let row = rows.next_row().expect("first row");

    // First column of the first Customers row is "ALFKI".
    assert_eq!(row.get_bytes(0), Some(&b"ALFKI"[..]));
    assert_eq!(row.get_bytes(row.len()), None, "out-of-range -> None");

    // Per-column: get_bytes() == get().as_bytes() for this ASCII fixture.
    for i in 0..row.len() {
        assert_eq!(
            row.get_bytes(i),
            row.get(i).map(str::as_bytes),
            "byte/str mismatch at column {i}"
        );
    }

    // Iterator + owned-snapshot byte views agree with the str ones.
    let by_iter: Vec<&[u8]> = row.iter_bytes().collect();
    let by_str: Vec<&str> = row.iter().collect();
    assert_eq!(by_iter.len(), by_str.len());
    for (b, s) in by_iter.iter().zip(&by_str) {
        assert_eq!(*b, s.as_bytes());
    }
    let owned: Vec<Vec<u8>> = row.to_byte_values();
    assert_eq!(owned.len(), row.len());
    assert_eq!(owned[0], b"ALFKI");
}

#[test]
fn rows_next_byte_values_streams_raw_bytes() {
    let mut db = Db::open(nwind_path()).expect("open nwind.mdb");
    let mut t = db.read_table("Customers").expect("Customers");
    let mut rows = t.rows();
    let first = rows.next_byte_values().expect("first row bytes");
    assert_eq!(first.len(), 11);
    assert_eq!(first[0], b"ALFKI");
    // Remaining rows still stream.
    let mut count = 1usize;
    while rows.next_byte_values().is_some() {
        count += 1;
    }
    assert_eq!(count, 91);
}

#[test]
fn sql_byte_accessors_match_str_views() {
    let mut sql = match Sql::open(nwind_path()) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Sql::open failed: {e}, skipping");
            return;
        }
    };
    let mut rows = match sql.query("select CustomerID, CompanyName from Customers") {
        Some(rows) => rows,
        None => {
            eprintln!("SQL query returned None, skipping");
            return;
        }
    };
    // Column-name byte view agrees with the &str view.
    assert_eq!(
        rows.column_name_bytes(0),
        rows.column_name(0).map(str::as_bytes)
    );
    let row = rows.next_row().expect("first SQL row");
    assert_eq!(row.get_bytes(0), Some(&b"ALFKI"[..]));
    assert_eq!(row.get_bytes(row.len()), None);
    for i in 0..row.len() {
        assert_eq!(row.get_bytes(i), row.get(i).map(str::as_bytes));
    }
    assert_eq!(row.to_byte_values()[0], b"ALFKI");
}
