//! Using `mdbtools` as a library.
//!
//! Run against the bundled fixture with:
//!
//! ```sh
//! cargo run --example library_usage
//! ```
//!
//! The package is `mdbtools-rs`; the library is imported as `mdbtools`. Prefer
//! the `mdbtools::safe` module for new Rust code — it gives owned database
//! handles (closed automatically on drop), borrowed catalog/table views, and
//! row iterators. The lower-level `mdbtools::libmdb`/`sql`/`odbc` modules mirror
//! the original C API for code that needs exact mdbtools behavior.

use mdbtools::safe::{Db, Sql};

// Works regardless of the current directory.
const DB_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/nwind.mdb");

fn main() -> std::io::Result<()> {
    list_tables()?;
    read_columns_and_rows()?;
    byte_faithful_access()?;
    run_sql_query()?;
    Ok(())
}

/// List the user (non-system) tables in a database.
fn list_tables() -> std::io::Result<()> {
    println!("== tables ==");
    let mut db = Db::open(DB_PATH)?;
    for table in db.user_tables()? {
        // `table` is owned metadata (`CatalogObject`) detached from the handle.
        println!("{}", table.name);
    }
    Ok(())
}

/// Read a table's columns and rows.
fn read_columns_and_rows() -> std::io::Result<()> {
    println!("\n== Customers: columns + first 3 rows ==");
    let mut db = Db::open(DB_PATH)?;
    let mut table = db.read_table("Customers").expect("no Customers table");

    println!("{} rows", table.num_rows());
    for col in table.columns() {
        println!("  column {}: type {}", col.name(), col.col_type());
    }

    // Each row is yielded as a `Vec<String>` (lossy-UTF-8, convenient for
    // display). The iterator fetches row-by-row — it never materializes the
    // whole table.
    for row in table.rows().take(3) {
        println!("  {:?}", row);
    }
    Ok(())
}

/// Byte-faithful access: Access stores text in a codepage, not necessarily
/// UTF-8. The `String`/`&str` accessors are lossy (invalid bytes become `""`);
/// the `*_bytes` accessors return the exact bytes.
fn byte_faithful_access() -> std::io::Result<()> {
    println!("\n== Customers: raw bytes of column 0, first 3 rows ==");
    let mut db = Db::open(DB_PATH)?;
    let mut table = db.read_table("Customers").expect("no Customers table");

    let mut rows = table.rows();
    let mut seen = 0;
    while let Some(row) = rows.next_row() {
        if seen >= 3 {
            break;
        }
        // `get_bytes(i)` returns the column's raw value bytes (no charset
        // conversion); `get(i)` is the lossy `&str` view of the same data.
        // `row.to_byte_values()` collects the whole row as owned `Vec<Vec<u8>>`.
        if let Some(raw) = row.get_bytes(0) {
            println!("  {:?}", raw);
        }
        seen += 1;
    }
    Ok(())
}

/// Run a SQL query through the translated SQL engine.
fn run_sql_query() -> std::io::Result<()> {
    println!("\n== SQL: first 3 rows ==");
    let mut sql = Sql::open(DB_PATH)?;

    if let Some(mut rows) = sql.query("select CustomerID, CompanyName from Customers") {
        // Column names borrow `rows`, so print them before iterating the rows
        // (which consumes `rows`).
        println!("columns: {:?}", rows.column_names().collect::<Vec<_>>());

        // `SqlRows` iterates `Vec<String>`; byte-faithful rows are available
        // via `rows.next_byte_values()`.
        for row in rows.by_ref().take(3) {
            println!("  {:?}", row);
        }
    }
    Ok(())
}
