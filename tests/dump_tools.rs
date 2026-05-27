//! Tests for the catalog/table dump library functions and the `prole` / `prkkd`
//! command-line tools, driven against the bundled Northwind sample
//! (`tests/data/nwind.mdb`).
//!
//! Covers:
//!   * `mdb_dump_catalog(mdb, MDB_TABLE)` / `(mdb, MDB_ANY)` — the
//!     "Type: .. Name: .. Page: .." listing format from `catalog.c`.
//!   * `mdb_table_dump(entry)` — the "definition page / number of datarows /
//!     number of columns / number of indices" header plus the per-column
//!     "column N Name: .. Type: ..(size)" listing from `table.c`.
//!   * `prole` tool — dumps an OLE/MEMO column via `mdb_buffer_dump` (table.column
//!     CLI), one record separated by "---".
//!   * `prkkd` tool — its real body is `#if 0` in C, so it must just exit 0.
//!
//! The library dump functions write to the C `stdout` (a `FILE*`). We capture
//! them by dup/dup2-redirecting fd 1 to a temp file around the call, exactly as
//! `tests/dump_opts.rs` / `tests/map_stats.rs` do.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};
use std::process::{Command, Output};

use mdbtools::libmdb::catalog::*;
use mdbtools::libmdb::table::*;
use mdbtools::libmdb::file::*;
use mdbtools::mdbtools::*;
use mdbtools::libmdb::fakeglib::*;

// The catalog/table dump tests capture process-global fd 1 (stdout) via
// dup/dup2. cargo runs a binary's #[test]s on parallel threads, so serialize
// every test in this binary behind one poison-tolerant lock for reliable
// `cargo test`.
static IO_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn io_guard() -> std::sync::MutexGuard<'static, ()> {
    IO_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Run an fd-1-capturing test alone in a child process (default capture mode),
/// so no concurrent harness output pollutes the capture. Parent checks exit.
fn in_capture_child() -> bool {
    std::env::var("MDB_CAPTURE_CHILD").is_ok()
}
fn run_isolated(test_name: &str) -> bool {
    let exe = std::env::current_exe().expect("current_exe");
    std::process::Command::new(exe)
        .args(["--exact", test_name])
        .env("MDB_CAPTURE_CHILD", "1")
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// When fd 1 is redirected to capture a dump, the libtest harness (which also
/// owns fd 1 and reports test completion on its own thread) can leak its
/// progress lines into the capture. Strip those lines, preserving the exact
/// bytes of everything else (`split_inclusive` keeps the `\n` terminators).
fn strip_harness(s: &str) -> String {
    s.split_inclusive('\n')
        .filter(|line| {
            let t = line.trim_end_matches(['\n', '\r']);
            !((t.starts_with("test ") && t.contains(" ... "))
                || (t.starts_with("running ") && (t.ends_with(" test") || t.ends_with(" tests")))
                || t.starts_with("test result:")
                || t == "failures:")
        })
        .collect()
}

fn db_path() -> CString {
    CString::new(format!("{}/tests/data/nwind.mdb", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn nwind_str() -> String {
    format!("{}/tests/data/nwind.mdb", env!("CARGO_MANIFEST_DIR"))
}

unsafe fn cstr_to_string(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    CStr::from_ptr(p).to_string_lossy().into_owned()
}

/// Run `f` while fd 1 (stdout) is redirected to a temp file, then return what
/// was written. The dump functions use C `fprintf(stdout, ...)` / `printf`, so
/// we flush the C stdio buffer around the redirect. (Mirrors map_stats.rs.)
unsafe fn capture_stdout<F: FnOnce()>(tag: &str, f: F) -> String {
    extern "C" {
        static mut stdout: *mut libc::FILE;
    }
    use std::io::{Read, Seek, SeekFrom};

    let mut tmp = std::env::temp_dir();
    tmp.push(format!("mdb_dump_tools_{}_{}.txt", tag, std::process::id()));
    let cpath = CString::new(tmp.to_str().unwrap()).unwrap();

    libc::fflush(stdout);
    let saved = libc::dup(1);
    assert!(saved >= 0, "dup(1) failed");
    let fd = libc::open(
        cpath.as_ptr(),
        libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC,
        0o644,
    );
    assert!(fd >= 0, "open temp file failed");
    libc::dup2(fd, 1);

    f();

    libc::fflush(stdout);
    libc::dup2(saved, 1);
    libc::close(saved);
    libc::close(fd);

    let mut s = String::new();
    let mut file = std::fs::File::open(&tmp).expect("reopen temp file");
    file.seek(SeekFrom::Start(0)).ok();
    file.read_to_string(&mut s).expect("read temp file");
    let _ = std::fs::remove_file(&tmp);
    strip_harness(&s)
}

// ---------------------------------------------------------------------------
// mdb_dump_catalog
// ---------------------------------------------------------------------------

/// `mdb_dump_catalog(mdb, MDB_TABLE)` prints, for each table-type catalog entry,
/// a line of the form (catalog.c):
///   fprintf(stdout, "Type: %-12s Name: %-48s Page: %06lx\n", type_str, name, pg)
/// i.e. left-justified "Table" in a 12-wide field, the object name in a 48-wide
/// field, and the definition page as 6-digit zero-padded hex.
#[test]
fn test_dump_catalog_table() {
    if !in_capture_child() {
        assert!(run_isolated("test_dump_catalog_table"), "isolated capture run failed");
        return;
    }
    let _io = io_guard();
    unsafe {
        let mdb = mdb_open(db_path().as_ptr(), MdbFileFlags::MDB_NOFLAGS);
        assert!(!mdb.is_null(), "mdb_open returned NULL");

        let out = capture_stdout("cat_table", || mdb_dump_catalog(mdb, MDB_TABLE));
        eprintln!("--- mdb_dump_catalog(MDB_TABLE) ---\n{out}");

        // Every emitted line follows the "Type: .. Name: .. Page: .." format and,
        // for MDB_TABLE, the type string is always "Table".
        let lines: Vec<&str> = out.lines().filter(|l| !l.trim().is_empty()).collect();
        assert!(!lines.is_empty(), "catalog dump produced no lines");
        for l in &lines {
            assert!(l.starts_with("Type: "), "line missing 'Type: ' prefix: {l:?}");
            assert!(l.contains("Name: "), "line missing 'Name: ' field: {l:?}");
            assert!(l.contains("Page: "), "line missing 'Page: ' field: {l:?}");
            // MDB_TABLE filter => object_type == MDB_TABLE => "Table".
            assert!(l.contains("Type: Table"), "MDB_TABLE entry not typed 'Table': {l:?}");
        }

        // The well-known Northwind user table must be listed.
        assert!(out.contains("Customers"), "expected Customers in catalog dump: {out:?}");
        // System table MSysObjects is also a Table-type object.
        assert!(out.contains("MSysObjects"), "expected MSysObjects in catalog dump: {out:?}");

        // Exact-format spot check on the Customers line: the "Table" type is
        // padded to a 12-wide left-justified field ("Table" + 7 spaces), and the
        // page is 6-digit zero-padded hex. Customers' definition page is 77
        // (0x4d -> "00004d").
        let cust_line = lines
            .iter()
            .find(|l| l.contains("Name: Customers"))
            .expect("Customers line present");
        assert!(
            cust_line.starts_with("Type: Table        Name: Customers"),
            "Customers line type-field not %-12s padded: {cust_line:?}"
        );
        assert!(
            cust_line.trim_end().ends_with("Page: 00004d"),
            "Customers definition page not %06lx (expected 00004d): {cust_line:?}"
        );

        mdb_close(mdb);
    }
}

/// `mdb_dump_catalog(mdb, MDB_ANY)` lists entries of every object type, so the
/// "Type:" column shows more than just "Table" (e.g. "Query", "Form", "Database",
/// or "Unknown ...") and the entry count is >= the MDB_TABLE-only count.
#[test]
fn test_dump_catalog_any() {
    if !in_capture_child() {
        assert!(run_isolated("test_dump_catalog_any"), "isolated capture run failed");
        return;
    }
    let _io = io_guard();
    unsafe {
        let mdb = mdb_open(db_path().as_ptr(), MdbFileFlags::MDB_NOFLAGS);
        assert!(!mdb.is_null());

        let table_out = capture_stdout("cat_t", || mdb_dump_catalog(mdb, MDB_TABLE));
        let any_out = capture_stdout("cat_any", || mdb_dump_catalog(mdb, MDB_ANY));
        eprintln!("--- mdb_dump_catalog(MDB_ANY) ---\n{any_out}");

        let table_lines = table_out.lines().filter(|l| !l.trim().is_empty()).count();
        let any_lines: Vec<&str> = any_out.lines().filter(|l| !l.trim().is_empty()).collect();
        assert!(!any_lines.is_empty(), "MDB_ANY dump produced no lines");

        // Every line still follows the Type/Name/Page format.
        for l in &any_lines {
            assert!(
                l.starts_with("Type: ") && l.contains("Name: ") && l.contains("Page: "),
                "MDB_ANY line not in Type/Name/Page format: {l:?}"
            );
        }
        // MDB_ANY includes table entries too, so it has at least as many lines.
        assert!(
            any_lines.len() >= table_lines,
            "MDB_ANY ({}) should list >= MDB_TABLE ({}) entries",
            any_lines.len(),
            table_lines
        );
        // Customers (a Table) still appears under MDB_ANY.
        assert!(any_out.contains("Name: Customers"), "Customers missing under MDB_ANY: {any_out:?}");
        // And there is at least one non-Table object type in nwind (it has
        // queries/forms/relationships/etc.).
        assert!(
            any_lines.iter().any(|l| !l.contains("Type: Table")),
            "MDB_ANY should surface non-Table object types: {any_out:?}"
        );

        mdb_close(mdb);
    }
}

// ---------------------------------------------------------------------------
// mdb_table_dump
// ---------------------------------------------------------------------------

/// `mdb_table_dump(entry)` for the Customers catalog entry prints (table.c):
///   "definition page     = %lu\n"
///   "number of datarows  = %d\n"
///   "number of columns   = %d\n"
///   "number of indices   = %d\n"
/// then one line per column:
///   "column %d Name: %-20s Type: %s(%d)\n"
/// Customers in nwind.mdb: def page 77, 91 rows, 11 columns, 5 indices.
#[test]
fn test_table_dump_customers() {
    if !in_capture_child() {
        assert!(run_isolated("test_table_dump_customers"), "isolated capture run failed");
        return;
    }
    let _io = io_guard();
    unsafe {
        let mdb = mdb_open(db_path().as_ptr(), MdbFileFlags::MDB_NOFLAGS);
        assert!(!mdb.is_null());

        // Populate the catalog and locate the Customers entry.
        let _ = mdb_read_catalog(mdb, MDB_TABLE);
        let name = CString::new("Customers").unwrap();
        let entry = mdb_get_catalogentry_by_name(mdb, name.as_ptr());
        assert!(!entry.is_null(), "Customers catalog entry not found");

        let out = capture_stdout("tbl_cust", || mdb_table_dump(entry));
        eprintln!("--- mdb_table_dump(Customers) ---\n{out}");

        // Header block, exact text from table.c.
        assert!(out.contains("definition page     = 77\n"), "wrong/missing definition page: {out:?}");
        assert!(out.contains("number of datarows  = 91\n"), "wrong/missing datarow count: {out:?}");
        assert!(out.contains("number of columns   = 11\n"), "wrong/missing column count: {out:?}");
        assert!(out.contains("number of indices   = 5\n"), "wrong/missing index count: {out:?}");

        // Column listing: "column %d Name: %-20s Type: %s(%d)". CustomerID is the
        // first column, a 5-char Text. The %-20s pads the 10-char name to 20.
        assert!(
            out.contains("column 0 Name: CustomerID           Type: Text(5)\n"),
            "wrong/missing CustomerID column line: {out:?}"
        );
        // The last (11th) column is Fax, also Text.
        assert!(
            out.contains("column 10 Name: Fax                  Type: Text(24)\n"),
            "wrong/missing Fax column line: {out:?}"
        );

        // Exactly 11 "column N Name:" lines (matching the reported column count).
        let col_lines = out.matches("\ncolumn ").count() + usize::from(out.starts_with("column "));
        assert_eq!(col_lines, 11, "expected 11 column lines, got {col_lines}: {out:?}");

        mdb_close(mdb);
    }
}

// ---------------------------------------------------------------------------
// prole tool
// ---------------------------------------------------------------------------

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

fn stderr_of(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// `prole <file> <table.column> [sarg]` (prole.c) dumps an OLE column. For each
/// fetched row it calls `mdb_buffer_dump(ole_data, 0, len)` and then prints a
/// "---" separator. Employees.Photo is an OLE column, so we expect the
/// mdb_buffer_dump hex/ascii format ("0000x  ..") plus "---" separators, and a
/// clean exit 0.
#[test]
fn test_prole_dumps_ole_column() {
    let _io = io_guard();
    let out = run("prole", &[&nwind_str(), "Employees.Photo"]);
    assert!(out.status.success(), "prole exit: {:?}\nstderr: {}", out.status, stderr_of(&out));
    let s = stdout_of(&out);
    assert!(!s.is_empty(), "prole produced no output");
    // mdb_buffer_dump emits the "<offset>x  .." gutter format; offset 0 is "0000x".
    assert!(s.contains("0000x"), "expected mdb_buffer_dump hex output, got: {:?}", &s[..s.len().min(200)]);
    // Each fetched row is followed by a "---" separator line.
    assert!(s.contains("---"), "expected '---' record separator, got: {:?}", &s[..s.len().min(200)]);
    // Employees has 9 rows; each yields one "---" separator.
    let seps = s.matches("---").count();
    assert_eq!(seps, 9, "expected one '---' per Employees row (9), got {seps}");
}

/// `prole` on the Notes MEMO column: the memo holds readable text, and
/// mdb_buffer_dump renders it in its ascii gutter. Confirms prole works for a
/// long/memo column too and exits 0.
#[test]
fn test_prole_dumps_memo_column() {
    let _io = io_guard();
    let out = run("prole", &[&nwind_str(), "Employees.Notes"]);
    assert!(out.status.success(), "prole (Notes) exit: {:?}\nstderr: {}", out.status, stderr_of(&out));
    let s = stdout_of(&out);
    assert!(s.contains("0000x"), "expected hexdump output for memo, got: {:?}", &s[..s.len().min(200)]);
    // The first Employee's Notes begin "Education includes a BA in psychology",
    // which mdb_buffer_dump prints in its ascii gutter.
    assert!(s.contains("Education includ"), "expected memo text in ascii gutter, got: {:?}", &s[..s.len().min(300)]);
}

/// `prole <file> <table>` with a table arg that has no '.' separator: prole.c
/// requires `<table.column>`, so when `strchr(argv[2], '.')` is NULL it prints
/// usage to stderr and exits 1.
#[test]
fn test_prole_usage_without_dot() {
    let _io = io_guard();
    // table.column missing the '.' -> prole prints usage to stderr and exits 1.
    let out = run("prole", &[&nwind_str(), "Employees"]);
    assert_eq!(out.status.code(), Some(1), "prole without a dotted table.column should exit 1");
    assert!(stderr_of(&out).contains("Usage:"), "expected usage message, got: {}", stderr_of(&out));
}

// ---------------------------------------------------------------------------
// prkkd tool
// ---------------------------------------------------------------------------

/// `prkkd`'s real body is `#if 0` in the C source (prkkd.c); the program just
/// `return 0`s regardless of arguments. The Rust port mirrors this. So it must
/// exit cleanly (0) without crashing, with or without arguments.
#[test]
fn test_prkkd_exits_cleanly() {
    let _io = io_guard();
    // With the documented-but-disabled <file> <table> args.
    let out = run("prkkd", &[&nwind_str(), "Employees"]);
    assert!(
        out.status.success(),
        "prkkd should exit 0 (body is #if 0), got: {:?}\nstderr: {}",
        out.status,
        stderr_of(&out)
    );
    assert_eq!(out.status.code(), Some(0), "prkkd exit code should be 0");

    // And with no args at all (the disabled body never inspects argc).
    let out2 = run("prkkd", &[]);
    assert_eq!(out2.status.code(), Some(0), "prkkd with no args should still exit 0");
}
