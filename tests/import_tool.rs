#![cfg(feature = "cli")]

//! Subprocess tests for the `mdb-sql` and `mdb-import` tool binaries.
//!
//! These exercise the actual compiled binaries via `std::process::Command`,
//! matching the real CLI forms taken from `mdbtools/src/util/mdb-sql.c` and
//! `mdbtools/src/util/mdb-import.c`.
//!
//! Run with:
//!   cargo test --test import_tool -- --test-threads=1 --nocapture

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

const FIXTURE: &str = "tests/data/nwind.mdb";

/// The unified binary; the old per-tool binaries are now clap subcommands.
const MDBTOOLS: &str = env!("CARGO_BIN_EXE_mdbtools");

/// Build a unique temp path under the system temp dir (pid + nanos), so
/// parallel/serial runs never collide and the fixture stays pristine.
fn unique_temp(suffix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let mut p = std::env::temp_dir();
    p.push(format!(
        "mdb_import_tool_{}_{}_{}",
        std::process::id(),
        nanos,
        suffix
    ));
    p
}

/// Copy the pristine fixture to a unique temp file we can mutate.
fn copy_fixture() -> PathBuf {
    let dst = unique_temp("nwind.mdb");
    fs::copy(FIXTURE, &dst).expect("copy fixture");
    dst
}

/// Run `mdb-sql <db>`, feeding `sql_input` on stdin. Returns (stdout, stderr, success).
fn run_sql(db: &str, sql_input: &str) -> (String, String, bool) {
    let mut child = Command::new(MDBTOOLS)
        .arg("sql")
        .arg(db)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mdb-sql");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(sql_input.as_bytes())
        .expect("write stdin");
    let out = child.wait_with_output().expect("wait mdb-sql");
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
        out.status.success(),
    )
}

/// Run `mdb-export <db> <table>`. Returns stdout as a String.
fn run_export(db: &str, table: &str) -> String {
    let out = Command::new(MDBTOOLS)
        .arg("export")
        .arg(db)
        .arg(table)
        .output()
        .expect("spawn mdbtools export");
    assert!(
        out.status.success(),
        "mdb-export failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

// ---------------------------------------------------------------------------
// Item 1: mdb-sql REPL tests (reading SQL from stdin, terminated by `go`)
// ---------------------------------------------------------------------------

#[test]
fn sql_select_german_customers() {
    // mdb-sql.c: db is the single positional arg; SQL is read from stdin when
    // stdin is a pipe; a query is executed when a line equal to "go" is read.
    let (stdout, stderr, ok) = run_sql(
        FIXTURE,
        "select CustomerID, CompanyName from Customers where Country = 'Germany'\ngo\n",
    );
    assert!(ok, "mdb-sql exited non-zero. stderr:\n{stderr}");

    // Column headers (pretty-printed) must be present.
    assert!(
        stdout.contains("CustomerID"),
        "missing CustomerID header in:\n{stdout}"
    );
    assert!(
        stdout.contains("CompanyName"),
        "missing CompanyName header in:\n{stdout}"
    );

    // Spot-check several actual German customers from the fixture.
    for needle in [
        "ALFKI",
        "Alfreds Futterkiste",
        "BLAUS",
        "Blauer See Delikatessen",
        "FRANK",
        "Frankenversand",
        "WANDK",
    ] {
        assert!(
            stdout.contains(needle),
            "expected German-customer row containing {needle:?} in:\n{stdout}"
        );
    }

    // A non-German customer must NOT appear (sanity on the WHERE clause).
    // "Around the Horn" (AROUT) is in the UK.
    assert!(
        !stdout.contains("Around the Horn"),
        "WHERE filter leaked a non-German row:\n{stdout}"
    );

    // The fixture has exactly 11 German customers.
    assert!(
        stdout.contains("11 Rows retrieved"),
        "expected '11 Rows retrieved' footer in:\n{stdout}"
    );
}

#[test]
fn sql_count_customers() {
    let (stdout, stderr, ok) = run_sql(FIXTURE, "select count(*) from Customers\ngo\n");
    assert!(ok, "mdb-sql exited non-zero. stderr:\n{stderr}");
    // The Customers table has 91 rows.
    assert!(stdout.contains("91"), "expected count of 91 in:\n{stdout}");
    assert!(
        stdout.contains("1 Row retrieved"),
        "expected single aggregate row footer in:\n{stdout}"
    );
}

#[test]
fn sql_query_terminated_by_semicolon() {
    // mdb-sql.c also supports `;` as a query terminator (find_sql_terminator).
    let (stdout, stderr, ok) = run_sql(FIXTURE, "select count(*) from Shippers;\n");
    assert!(ok, "mdb-sql exited non-zero. stderr:\n{stderr}");
    // The Shippers table has 3 rows in the pristine fixture.
    assert!(
        stdout.contains("3"),
        "expected Shippers count of 3 in:\n{stdout}"
    );
}

// ---------------------------------------------------------------------------
// Item 2: mdb-import round-trip (write path exercised via the tool)
// ---------------------------------------------------------------------------

/// Count the data rows (non-header, non-empty) produced by `mdb-export`.
fn export_row_count(db: &str, table: &str) -> usize {
    let body = run_export(db, table);
    // First line is the CSV header.
    body.lines()
        .skip(1)
        .filter(|l| !l.trim().is_empty())
        .count()
}

#[test]
fn import_roundtrip_shippers() {
    // mdb-import.c CLI: mdb-import <mdbfile> <table> <csvfile>
    // Shippers schema: ShipperID (Long Integer), CompanyName (Text 40),
    // Phone (Text 24). Note mdb-import parses integer columns as HEX
    // (strtol base 16) per convert_field() in mdb-import.c, so we use a
    // value that is unambiguous either way and verify via the readback.
    let db = copy_fixture();
    let db_str = db.to_str().unwrap();

    let before = export_row_count(db_str, "Shippers");
    assert_eq!(before, 3, "fixture Shippers should start with 3 rows");

    let csv = unique_temp("shippers.csv");
    {
        let mut f = fs::File::create(&csv).expect("create csv");
        // Two new rows. ShipperID parsed base-16 by mdb-import: "a" -> 10,
        // "b" -> 11. CompanyName / Phone are plain text.
        write!(f, "a,\"Quick Ship Co\",5550100\r\n").unwrap();
        write!(f, "b,Air Cargo Intl,").unwrap();
    }

    let out = Command::new(MDBTOOLS)
        .arg("import")
        .arg(db_str)
        .arg("Shippers")
        .arg(csv.to_str().unwrap())
        .output()
        .expect("spawn mdbtools import");
    let imp_stdout = String::from_utf8_lossy(&out.stdout);
    let imp_stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "mdb-import failed (exit {:?}).\nstdout:\n{imp_stdout}\nstderr:\n{imp_stderr}",
        out.status.code()
    );

    // Read back via mdb-export and verify the new content + row count.
    let after_body = run_export(db_str, "Shippers");
    let after = after_body
        .lines()
        .skip(1)
        .filter(|l| !l.trim().is_empty())
        .count();

    assert_eq!(
        after,
        before + 2,
        "expected 2 imported rows. Shippers now:\n{after_body}"
    );

    // New text values must round-trip intact.
    assert!(
        after_body.contains("Quick Ship Co"),
        "imported CompanyName missing:\n{after_body}"
    );
    assert!(
        after_body
            .lines()
            .any(|l| l.contains("Air Cargo Intl") && l.ends_with(',')),
        "imported CompanyName missing:\n{after_body}"
    );
    assert!(
        after_body.contains("5550100"),
        "imported Phone missing:\n{after_body}"
    );

    // Original rows must still be present (append, not overwrite).
    assert!(
        after_body.contains("Speedy Express"),
        "original row lost after import:\n{after_body}"
    );

    let _ = fs::remove_file(&csv);
    let _ = fs::remove_file(&db);
}

#[test]
fn import_wrong_arg_count_errors() {
    // mdb-import.c: argc != 4 -> "Wrong number of arguments." + help, exit 1.
    let out = Command::new(MDBTOOLS)
        .arg("import")
        .arg("only-one-arg.mdb")
        .output()
        .expect("spawn mdbtools import");
    assert!(
        !out.status.success(),
        "mdb-import with too few args should exit non-zero"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("Wrong number of arguments"),
        "expected usage error, got stderr:\n{stderr}"
    );
}
#[test]
fn update_only_the_matched_row() {
    let path = copy_fixture();
    let db = path.to_str().unwrap();
    let update = |filter: &str| {
        Command::new(MDBTOOLS)
            .args(["updrow", db, "Shippers", filter, "Phone=5550100"])
            .output()
            .unwrap()
    };
    assert!(!update("ShipperID = 9999").status.success());
    assert_eq!(fs::read(&path).unwrap(), fs::read(FIXTURE).unwrap());
    assert!(update("ShipperID = 2").status.success());
    let after = run_export(db, "Shippers");
    fs::remove_file(path).unwrap();
    assert_eq!(
        after,
        run_export(FIXTURE, "Shippers").replace("(503) 555-3199", "5550100")
    );
}
#[test]
fn sql_rejects_output_alias_through_mdbpath() {
    let path = copy_fixture();
    let out = Command::new(MDBTOOLS)
        .env("MDBPATH", path.parent().unwrap())
        .args(["sql", "-o"])
        .arg(&path)
        .arg(path.file_name().unwrap())
        .output()
        .unwrap();
    let after = fs::read(&path).unwrap();
    fs::remove_file(path).unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(after, fs::read(FIXTURE).unwrap());
}
