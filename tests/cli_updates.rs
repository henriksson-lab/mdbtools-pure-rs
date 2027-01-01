#![cfg(feature = "cli")]

use std::io::Write;
use std::process::{Command, Stdio};

const DB: &str = "tests/data/nwind.mdb";
const BIN: &str = env!("CARGO_BIN_EXE_mdbtools");
fn run(args: &[&str]) -> String {
    let output = Command::new(BIN).args(args).output().unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn arrays_and_limits() {
    assert_eq!(run(&["json", "-A", "--limit", "0", DB, "Shippers"]), "[]\n");
    assert_eq!(run(&["json", "--limit", "0", DB, "Shippers"]), "");
    let rows = run(&["json", "--limit", "2", DB, "Shippers"]);
    assert_eq!(rows.lines().count(), 2);
    assert_eq!(
        run(&["json", "--array", "--limit", "2", DB, "Shippers"]),
        format!("[{}]\n", rows.lines().collect::<Vec<_>>().join(",\n"))
    );
    assert_eq!(
        run(&["json", "--limit", "-1", DB, "Shippers"])
            .lines()
            .count(),
        3
    );
}

#[test]
fn insert_formatting_and_batch_boundaries() {
    let pg = run(&["export", "--limit", "1", "-I", "postgres", DB, "Products"]);
    assert!(pg.ends_with(",FALSE);\n"));
    let sql = run(&[
        "export", "-I", "sqlite", "--limit", "3", "-S", "2", DB, "Shippers",
    ]);
    assert_eq!(sql.lines().count(), 2);
    assert!(sql
        .lines()
        .all(|l| l.starts_with("INSERT INTO ") && l.ends_with(");")));
    let out = run(&[
        "export",
        "--limit",
        "1",
        "--bind-size",
        "16384",
        "-b",
        "null",
        "-0",
        "(null)",
        DB,
        "Categories",
    ]);
    assert!(out.ends_with(",(null)\n"));
    for opt in ["--bind-size", "--batch-size"] {
        assert!(!Command::new(BIN)
            .args(["export", opt, "0", DB, "Shippers"])
            .output()
            .unwrap()
            .status
            .success());
    }
}

#[test]
fn saved_join_and_union() {
    let sql = run(&["queries", DB, "Order Details Extended"]);
    assert!(sql.contains(" AS [ExtendedPrice] FROM [Products] INNER JOIN [Order Details] ON Products.ProductID = [Order Details].ProductID ORDER BY [Order Details].OrderID"));
    let union = run(&["queries", DB, "Customers and Suppliers by City"]);
    assert!(union.contains("FROM Customers UNION SELECT "));
    assert!(union.ends_with(" ORDER BY City,CompanyName\n"));
    assert!(!Command::new(BIN)
        .args(["queries", DB, "Customers"])
        .output()
        .unwrap()
        .status
        .success());
}

#[test]
fn sql_date_format_and_long_line() {
    let mut child = Command::new(BIN)
        .args(["sql", "-P", "-H", "-F", "-T", "%Y", "-D", "%Y", DB])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    writeln!(
        input,
        "{}select OrderDate from Orders order by OrderDate limit 2;",
        " ".repeat(4088)
    )
    .unwrap();
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"1994\n1994\n");
}

#[cfg(target_os = "linux")]
#[test]
fn failing_output_is_reported() {
    for argv in [
        vec!["json", DB, "Shippers"],
        vec!["export", DB, "Shippers"],
        vec!["schema", DB],
    ] {
        let sink = std::fs::File::options()
            .write(true)
            .open("/dev/full")
            .unwrap();
        let out = Command::new(BIN).args(argv).stdout(sink).output().unwrap();
        assert_eq!(out.status.code(), Some(1));
    }
}

#[test]
fn export_reports_open_and_catalog_failures() {
    let absent = "tests/data/absent-database.mdb";
    let out = Command::new(BIN)
        .args(["export", absent, "Customers"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains(absent));

    let tmp = std::env::temp_dir().join(format!("mdb-catalog-{}.mdb", std::process::id()));
    let mut f = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&tmp)
        .unwrap();
    f.write_all(&std::fs::read(DB).unwrap()[..2048]).unwrap();
    drop(f);
    let out = Command::new(BIN)
        .arg("export")
        .arg(&tmp)
        .arg("Customers")
        .output();
    std::fs::remove_file(tmp).unwrap();
    let out = out.unwrap();
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    let msg = String::from_utf8_lossy(&out.stderr);
    assert!(!msg.contains("does not exist"));
    assert!(msg.contains("page") || msg.contains("catalog"));
}
