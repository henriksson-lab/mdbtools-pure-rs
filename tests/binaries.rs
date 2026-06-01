#![cfg(feature = "cli")]

//! Integration tests that run the built command-line tool binaries as
//! subprocesses against the `tests/data/nwind.mdb` Jet3 Northwind fixture and
//! check their behaviour. CLI argument order follows the real C tools in
//! `mdbtools/src/util/*.c` (file is argv[1], optional table is argv[2]).

use std::path::PathBuf;
use std::process::{Command, Output};

/// Absolute path to the test MDB fixture.
fn db_path() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.push("tests/data/nwind.mdb");
    assert!(p.exists(), "fixture missing: {}", p.display());
    p
}

/// Run the unified `mdbtools` binary with `<subcommand> <args...>`, returning
/// its captured Output. (The tools are now clap subcommands of one binary.)
fn run(subcommand: &str, args: &[&str]) -> Output {
    let bin = env!("CARGO_BIN_EXE_mdbtools");
    let mut full: Vec<&str> = Vec::with_capacity(args.len() + 1);
    full.push(subcommand);
    full.extend_from_slice(args);
    Command::new(bin)
        .args(&full)
        .output()
        .unwrap_or_else(|e| panic!("failed to spawn mdbtools {subcommand}: {e}"))
}

fn stdout_of(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// `mdb-ver <file>` prints the Jet version. nwind.mdb is Jet3 -> "JET3".
#[test]
fn mdb_ver_prints_jet3() {
    let out = run("ver", &[db_path().to_str().unwrap()]);
    assert!(
        out.status.success(),
        "mdb-ver exit: {:?}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let s = stdout_of(&out);
    assert!(
        s.contains("JET3"),
        "expected JET3 in mdb-ver output, got: {s:?}"
    );
}

/// `mdb-tables <file>` lists user tables (space separated).
#[test]
fn mdb_tables_lists_user_tables() {
    let out = run("tables", &[db_path().to_str().unwrap()]);
    assert!(
        out.status.success(),
        "mdb-tables exit: {:?}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let s = stdout_of(&out);
    assert!(
        s.contains("Customers"),
        "expected Customers in tables list, got: {s:?}"
    );
    assert!(
        s.contains("Orders"),
        "expected Orders in tables list, got: {s:?}"
    );
    // System tables (MSys*) must NOT be listed without -S.
    assert!(
        !s.contains("MSysObjects"),
        "system tables should be hidden, got: {s:?}"
    );
}

/// `mdb-count <file> <table>` prints the number of rows. Customers has 91.
#[test]
fn mdb_count_customers_is_91() {
    let out = run("count", &[db_path().to_str().unwrap(), "Customers"]);
    assert!(
        out.status.success(),
        "mdb-count exit: {:?}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let s = stdout_of(&out);
    assert_eq!(s.trim(), "91", "expected 91 rows, got: {s:?}");
}

/// `mdb-schema <file>` emits CREATE TABLE statements including Customers.
#[test]
fn mdb_schema_has_create_table() {
    let out = run("schema", &[db_path().to_str().unwrap()]);
    assert!(
        out.status.success(),
        "mdb-schema exit: {:?}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let s = stdout_of(&out);
    assert!(
        s.contains("CREATE TABLE"),
        "expected CREATE TABLE, got: {s:?}"
    );
    assert!(
        s.contains("Customers"),
        "expected Customers table in schema, got: {s:?}"
    );
}

/// `mdb-export <file> <table>` prints CSV: a header row plus one logical
/// record per row. The Customers table has 91 rows and a header whose first
/// column is CustomerID.
///
/// Note: a couple of address fields contain embedded newlines, so the raw
/// physical line count exceeds 92. CustomerID is a quoted text field, so each
/// record begins with a `"` at the start of a physical line; counting those
/// gives the logical record count (91).
#[test]
fn mdb_export_customers_csv() {
    let out = run("export", &[db_path().to_str().unwrap(), "Customers"]);
    assert!(
        out.status.success(),
        "mdb-export exit: {:?}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let s = stdout_of(&out);

    let mut lines = s.lines();
    let header = lines.next().expect("expected a CSV header line");
    assert!(
        header.contains("CustomerID"),
        "expected CustomerID in header, got: {header:?}"
    );

    // Header is the only line that does not start with a quote; every data
    // record starts with the quoted CustomerID value.
    let record_lines = s.lines().filter(|l| l.starts_with('"')).count();
    assert_eq!(
        record_lines, 91,
        "expected 91 data records, got {record_lines}"
    );
}

/// `mdb-json <file> <table>` prints one JSON object per row.
#[test]
fn mdb_json_customers() {
    let out = run("json", &[db_path().to_str().unwrap(), "Customers"]);
    assert!(
        out.status.success(),
        "mdb-json exit: {:?}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let s = stdout_of(&out);
    assert!(
        s.contains("\"CustomerID\""),
        "expected CustomerID key in JSON, got first 200 bytes: {:?}",
        &s[..s.len().min(200)]
    );
    // One JSON object per data row -> 91 lines starting with '{'.
    let obj_lines = s
        .lines()
        .filter(|l| l.trim_start().starts_with('{'))
        .count();
    assert_eq!(obj_lines, 91, "expected 91 JSON objects, got {obj_lines}");
    // Sanity: the first customer (ALFKI) should be present.
    assert!(
        s.contains("ALFKI"),
        "expected ALFKI customer in JSON output"
    );
}

/// `prcat <file>` dumps catalog entries (Type/Name/Page columns).
#[test]
fn prcat_dumps_catalog() {
    let out = run("prcat", &[db_path().to_str().unwrap()]);
    assert!(
        out.status.success(),
        "prcat exit: {:?}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let s = stdout_of(&out);
    assert!(
        s.contains("Type:") && s.contains("Name:") && s.contains("Page:"),
        "expected catalog columns, got: {s:?}"
    );
    assert!(
        s.contains("Customers"),
        "expected Customers catalog entry, got: {s:?}"
    );
}

/// `mdb-prop <file> <table>` prints object properties. The Customers form/table
/// has a Description property in this database.
#[test]
fn mdb_prop_customers() {
    let out = run("prop", &[db_path().to_str().unwrap(), "Customers"]);
    assert!(
        out.status.success(),
        "mdb-prop exit: {:?}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let s = stdout_of(&out);
    assert!(
        s.contains("Description"),
        "expected a Description property, got: {s:?}"
    );
}
