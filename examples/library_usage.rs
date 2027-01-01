//! Using `mdbtools` as a library.
//!
//! Run against the Northwind fixture (see README) with:
//!
//! ```sh
//! cargo run --example library_usage
//! ```
//!
//! The package is `mdbtools-pure-rs`; the library is imported as `mdbtools`. Prefer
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
    binding_bytes()?;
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
    let mut table = db.try_read_table("Customers")?;

    println!("{} rows", table.num_rows());
    for col in table.columns() {
        println!("  column {}: type {}", col.name(), col.col_type());
    }

    let mut rows = table.rows();
    for _ in 0..3 {
        let Some(row) = rows.try_next_row()? else {
            break;
        };
        println!("  {:?}", row.to_strings());
    }
    Ok(())
}

/// Inspect the formatted bytes of a bound value. Text is already decoded.
fn binding_bytes() -> std::io::Result<()> {
    println!("\n== Customers: raw bytes of column 0, first 3 rows ==");
    let mut db = Db::open(DB_PATH)?;
    let mut table = db.try_read_table("Customers")?;

    let mut rows = table.rows();
    for _ in 0..3 {
        let Some(row) = rows.try_next_row()? else {
            break;
        };
        if let Some(raw) = row.get_bytes(0) {
            println!("  {:?}", raw);
        }
    }
    Ok(())
}

/// Run a SQL query through the translated SQL engine.
fn run_sql_query() -> std::io::Result<()> {
    println!("\n== SQL: first 3 rows ==");
    let mut sql = Sql::open(DB_PATH)?;

    let mut rows = sql.try_query("select CustomerID, CompanyName from Customers")?;
    println!("columns: {:?}", rows.column_names().collect::<Vec<_>>());
    for _ in 0..3 {
        let Some(row) = rows.try_next_row()? else {
            break;
        };
        println!("  {:?}", row.to_strings());
    }
    Ok(())
}
