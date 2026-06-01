#![cfg(feature = "cli")]

//! Additional integration tests that run the built command-line tool binaries
//! as subprocesses, covering tools and option flags not exercised by
//! `tests/binaries.rs`. CLI argument order and option flags follow the real C
//! tools in `mdbtools/src/util/*.c`.
//!
//! Two fixtures are used:
//!   * `tests/data/nwind.mdb`              (Jet3 Northwind)
//!   * `tests/data/ASampleDatabase.accdb`  (Jet4 / ACE)

use std::path::PathBuf;
use std::process::{Command, Output};

/// Absolute path to the Jet3 nwind fixture.
fn nwind() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.push("tests/data/nwind.mdb");
    assert!(p.exists(), "fixture missing: {}", p.display());
    p
}

/// Absolute path to the Jet4/ACE accdb fixture.
fn accdb() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.push("tests/data/ASampleDatabase.accdb");
    assert!(p.exists(), "fixture missing: {}", p.display());
    p
}

/// Run the unified `mdbtools` binary with `<subcommand> <args...>`.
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

/// Path to the unified binary, for the few call sites that build Command directly.
fn mdbtools_bin() -> &'static str {
    env!("CARGO_BIN_EXE_mdbtools")
}

fn stdout_of(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr_of(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn nwind_str() -> String {
    nwind().to_str().unwrap().to_owned()
}

/// `prtable <file> <table>` (prtable.c: argv[1]=file, argv[2]=table) dumps the
/// table definition: indexes (incl. the "PrimaryKey" index) and columns.
#[test]
fn prtable_customers_dumps_indexes_and_columns() {
    let out = run("prtable", &[&nwind_str(), "Customers"]);
    assert!(
        out.status.success(),
        "prtable exit: {:?}\nstderr: {}",
        out.status,
        stderr_of(&out)
    );
    let s = stdout_of(&out);
    assert!(
        s.contains("PrimaryKey"),
        "expected PrimaryKey index, got: {s:?}"
    );
    assert!(
        s.contains("CustomerID"),
        "expected CustomerID column, got: {s:?}"
    );
    assert!(
        s.contains("number of columns"),
        "expected column summary, got: {s:?}"
    );
}

/// `prdata <file> <table>` (prdata.c) dumps the row data column by column.
/// The first Customers row is ALFKI.
#[test]
fn prdata_customers_dumps_rows() {
    let out = run("prdata", &[&nwind_str(), "Customers"]);
    assert!(
        out.status.success(),
        "prdata exit: {:?}\nstderr: {}",
        out.status,
        stderr_of(&out)
    );
    let s = stdout_of(&out);
    assert!(
        s.contains("ALFKI"),
        "expected ALFKI in row data, got first 200 bytes: {:?}",
        &s[..s.len().min(200)]
    );
}

/// `prindex <file> <table> <index>` requires an index name. The original C tool
/// hand-checked argc and exited 1; the clap subcommand now enforces the required
/// positional, so a missing index is a clap argument error (exit code 2) with a
/// "Usage:" message on stderr.
#[test]
fn prindex_requires_index_name() {
    let out = run("prindex", &[&nwind_str(), "Customers"]);
    assert!(
        !out.status.success(),
        "prindex without index name should fail"
    );
    assert_eq!(
        out.status.code(),
        Some(2),
        "clap arg-validation error exit code"
    );
    assert!(
        stderr_of(&out).contains("Usage:"),
        "expected usage message, got: {}",
        stderr_of(&out)
    );
}

/// `prindex <file> <table> <index>` walks the named index. "PrimaryKey" is a
/// valid index of Customers (confirmed via prtable). walk_index() prints
/// "name <idx>", "root page <n>", and a "row = .. pg = .." line per index
/// entry.
///
/// (Previously this crashed via a bad `mdb_crack_row` call in prindex's
/// check_row(); fixed by passing the real row_size — see prindex.rs. The walk
/// now completes cleanly.)
#[test]
fn prindex_customers_primarykey_walks() {
    let out = run("prindex", &[&nwind_str(), "Customers", "PrimaryKey"]);
    assert!(
        out.status.success(),
        "prindex exit: {:?}\nstderr: {}",
        out.status,
        stderr_of(&out)
    );
    let s = stdout_of(&out);
    // walk_index() prints "name <idx>" and "root page <n>" before walking.
    assert!(
        s.contains("name PrimaryKey"),
        "expected index name line, got: {s:?}\nstderr: {}",
        stderr_of(&out)
    );
    assert!(
        s.contains("root page"),
        "expected root page line, got: {s:?}"
    );
    // Customers has 91 rows -> 91 walked index entries (one "row = N pg =" each).
    let walked = s.matches("row = ").count();
    assert_eq!(walked, 91, "expected 91 walked index rows, got {walked}");
}

/// `prcat <file> [<objtype>]` (prcat.c: argc 2 or 3; objtype is atoi(argv[2]),
/// -1 means all). Test both the plain form and an explicit object type.
#[test]
fn prcat_plain_and_objtype() {
    // Plain: defaults to MDB_TABLE (1).
    let out = run("prcat", &[&nwind_str()]);
    assert!(
        out.status.success(),
        "prcat plain exit: {:?}\nstderr: {}",
        out.status,
        stderr_of(&out)
    );
    let s = stdout_of(&out);
    assert!(
        s.contains("Type:") && s.contains("Name:") && s.contains("Page:"),
        "expected catalog columns, got: {s:?}"
    );

    // Explicit objtype 1 (MDB_TABLE): only table entries.
    let out1 = run("prcat", &[&nwind_str(), "1"]);
    assert!(
        out1.status.success(),
        "prcat 1 exit: {:?}\nstderr: {}",
        out1.status,
        stderr_of(&out1)
    );
    let s1 = stdout_of(&out1);
    assert!(
        s1.contains("MSysObjects"),
        "expected a table catalog entry, got: {s1:?}"
    );

    // Explicit objtype -1 (all object types): "Use objtype -1 for all".
    let outall = run("prcat", &[&nwind_str(), "-1"]);
    assert!(
        outall.status.success(),
        "prcat -1 exit: {:?}\nstderr: {}",
        outall.status,
        stderr_of(&outall)
    );
    let sall = stdout_of(&outall);
    assert!(
        sall.contains("Type:"),
        "expected catalog entries for all types, got: {sall:?}"
    );
}

/// `prdump <file> <page> <start> <stop>` (prdump.c: argc<4 -> usage; pulls
/// page/start/stop from argv[2..4]). It hexdumps a byte range of a page.
/// Page 2 is the first data page; dump bytes 0..100.
///
/// NOTE: prdump writes its hexdump to *stderr*, not stdout — this is faithful
/// to the C source (`fprintf(stderr, "%4x %4x %c\n", ...)` in prdump.c), so
/// the assertions inspect stderr. The lines use hex offsets with a leading-
/// space "%4x" format.
#[test]
fn prdump_valid_page() {
    let out = run("prdump", &[&nwind_str(), "2", "0", "100"]);
    assert!(
        out.status.success(),
        "prdump exit: {:?}\nstderr: {}",
        out.status,
        stderr_of(&out)
    );
    let s = stderr_of(&out);
    // Each line is "<hex offset> <hex byte> <char>"; the first offset is 0.
    let first = s.lines().next().unwrap_or("");
    assert!(
        first.trim_start().starts_with('0'),
        "expected dump starting at offset 0, got: {first:?}"
    );
    // The loop runs j in [start, stop) = [0, 100) -> 100 hexdump lines. A
    // dumped byte equal to 0x0a is printed verbatim as the "%c" char and can
    // split one logical line into two, so the physical line count is >= 100.
    assert!(
        s.lines().count() >= 100,
        "expected at least 100 dump lines, got: {}",
        s.lines().count()
    );
    // Sanity: the final offset dumped is 0x63 (99).
    assert!(
        s.contains("\n  63 ")
            || s.lines()
                .last()
                .map_or(false, |l| l.trim_start().starts_with("63")),
        "expected the dump to reach offset 0x63 (99), got tail: {:?}",
        s.lines().rev().take(3).collect::<Vec<_>>()
    );
}

/// `mdb-header <file>` (mdb-header.c) writes three C files into the *current*
/// working directory: `types.h`, `dumptypes.h`, `dumptypes.c`. We run it with
/// a temp CWD so the artifacts land in an isolated directory.
///
/// NOTE: the tool exits with the `unsupported` flag (1 if it encountered any
/// column type it can't render, e.g. DateTime/Currency in nwind). This is
/// faithful to the C source (`exit(unsupported)` at mdb-header.c:157), so we
/// accept exit 0 or 1 and instead assert on the files actually produced.
#[test]
fn mdb_header_writes_c_files() {
    let dir = std::env::temp_dir().join(format!("mdbhdr_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("mk tempdir");

    let out = Command::new(mdbtools_bin())
        .arg("header")
        .arg(nwind())
        .current_dir(&dir)
        .output()
        .expect("spawn mdbtools header");

    let code = out.status.code();
    assert!(
        matches!(code, Some(0) | Some(1)),
        "mdb-header exit (expected 0 or the `unsupported` flag 1): {:?}\nstderr: {}",
        out.status,
        stderr_of(&out)
    );

    for f in ["types.h", "dumptypes.h", "dumptypes.c"] {
        let p = dir.join(f);
        assert!(p.exists(), "mdb-header did not create {f}");
        let content = std::fs::read_to_string(&p).expect("read output");
        assert!(
            content.contains("AUTOMATICALLY GENERATED"),
            "{f} missing generated-file banner"
        );
    }
    // types.h declares a struct per user table; Customers is one.
    let types = std::fs::read_to_string(dir.join("types.h")).unwrap();
    assert!(
        types.contains("Customers"),
        "types.h should reference Customers struct, got: {types:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// `mdb-array <file> <table>` (mdb-array.c: argv[1]=file, argv[2]=table)
/// emits a C array literal named `<table>_array`. Deprecation banner goes to
/// stderr; the array goes to stdout.
#[test]
fn mdb_array_emits_c_array() {
    let out = run("array", &[&nwind_str(), "Customers"]);
    assert!(
        out.status.success(),
        "mdb-array exit: {:?}\nstderr: {}",
        out.status,
        stderr_of(&out)
    );
    let s = stdout_of(&out);
    // mdb-array.c: fprintf(stdout, "const %s %s_array [] = {\n", argv[2], argv[2]);
    assert!(
        s.contains("Customers_array"),
        "expected Customers_array declaration, got: {:?}",
        &s[..s.len().min(400)]
    );
    assert!(
        s.contains("const"),
        "expected a C array declaration, got: {:?}",
        &s[..s.len().min(400)]
    );
}

/// `mdb-ver <file>` on the accdb fixture prints the ACE/Jet4 version string.
#[test]
fn mdb_ver_accdb_is_ace() {
    let p = accdb();
    let out = run("ver", &[p.to_str().unwrap()]);
    assert!(
        out.status.success(),
        "mdb-ver exit: {:?}\nstderr: {}",
        out.status,
        stderr_of(&out)
    );
    let s = stdout_of(&out);
    // accdb (ACE) reports "ACE12" (vs "JET3"/"JET4" for older mdb).
    assert!(
        s.contains("ACE") || s.contains("JET4"),
        "expected an ACE/JET4 version for accdb, got: {s:?}"
    );
}

/// `mdb-export -d '|' <file> <table>` (mdb-export.c: --delimiter/-d) uses the
/// custom column delimiter in the header row.
#[test]
fn mdb_export_custom_delimiter() {
    let out = run("export", &["-d", "|", &nwind_str(), "Customers"]);
    assert!(
        out.status.success(),
        "mdb-export -d exit: {:?}\nstderr: {}",
        out.status,
        stderr_of(&out)
    );
    let s = stdout_of(&out);
    let header = s.lines().next().expect("expected a header line");
    assert!(
        header.contains("CustomerID|CompanyName"),
        "expected pipe-delimited header, got: {header:?}"
    );
    assert!(
        !header.contains(','),
        "header should not contain default comma delimiter, got: {header:?}"
    );
}

/// `mdb-export -H <file> <table>` (mdb-export.c: --no-header/-H, REVERSE flag)
/// suppresses the header row, so the first line is data (ALFKI), not the
/// CustomerID header.
#[test]
fn mdb_export_no_header() {
    let out = run("export", &["-H", &nwind_str(), "Customers"]);
    assert!(
        out.status.success(),
        "mdb-export -H exit: {:?}\nstderr: {}",
        out.status,
        stderr_of(&out)
    );
    let s = stdout_of(&out);
    let first = s.lines().next().expect("expected at least one line");
    assert!(
        !first.contains("CustomerID"),
        "header should be suppressed, got first line: {first:?}"
    );
    assert!(
        first.contains("ALFKI"),
        "first line should be the first data row, got: {first:?}"
    );
}

/// `mdb-export -I postgres <file> <table>` (mdb-export.c: --insert/-I <backend>)
/// emits INSERT statements instead of CSV.
#[test]
fn mdb_export_insert_dialect() {
    let out = run("export", &["-I", "postgres", &nwind_str(), "Customers"]);
    assert!(
        out.status.success(),
        "mdb-export -I exit: {:?}\nstderr: {}",
        out.status,
        stderr_of(&out)
    );
    let s = stdout_of(&out);
    assert!(
        s.contains("INSERT INTO"),
        "expected INSERT statements, got: {:?}",
        &s[..s.len().min(200)]
    );
    assert!(
        s.contains("ALFKI"),
        "expected ALFKI value in an INSERT, got first 200: {:?}",
        &s[..s.len().min(200)]
    );
}

/// `mdb-schema --drop-table -T Customers <file>` (mdb-schema.c: --drop-table,
/// -T/--table) includes a DROP TABLE statement; the default (no --drop-table)
/// does not.
#[test]
fn mdb_schema_drop_table_option() {
    let with = run("schema", &["--drop-table", "-T", "Customers", &nwind_str()]);
    assert!(
        with.status.success(),
        "mdb-schema --drop-table exit: {:?}\nstderr: {}",
        with.status,
        stderr_of(&with)
    );
    let sw = stdout_of(&with);
    assert!(
        sw.contains("DROP TABLE"),
        "expected DROP TABLE with --drop-table, got: {sw:?}"
    );
    assert!(
        sw.contains("CREATE TABLE [Customers]"),
        "expected CREATE TABLE for the single named table, got: {sw:?}"
    );
    // -T limited output to one table: Orders must not appear.
    assert!(
        !sw.contains("CREATE TABLE [Orders]"),
        "-T Customers should restrict to one table, got: {sw:?}"
    );

    let without = run("schema", &["-T", "Customers", &nwind_str()]);
    assert!(
        without.status.success(),
        "mdb-schema default exit: {:?}\nstderr: {}",
        without.status,
        stderr_of(&without)
    );
    let so = stdout_of(&without);
    assert!(
        !so.contains("DROP TABLE"),
        "default schema should not contain DROP TABLE, got: {so:?}"
    );
}

/// `mdb-schema --no-indexes -T Customers <file> postgres` (mdb-schema.c:
/// --indexes/--no-indexes) suppresses CREATE INDEX output.
///
/// NOTE: CREATE INDEX is only emitted by the postgres backend (the default
/// "access" backend never prints indexes for this fixture), so we pass the
/// `postgres` backend positional arg to make the option observable.
#[test]
fn mdb_schema_no_indexes_option() {
    let default = run("schema", &["-T", "Customers", &nwind_str(), "postgres"]);
    assert!(
        default.status.success(),
        "mdb-schema postgres exit: {:?}\nstderr: {}",
        default.status,
        stderr_of(&default)
    );
    let sd = stdout_of(&default);
    let idx_default = sd.matches("CREATE INDEX").count();
    assert!(
        idx_default > 0,
        "postgres backend should emit CREATE INDEX by default, got: {sd:?}"
    );

    let no_idx = run(
        "schema",
        &["--no-indexes", "-T", "Customers", &nwind_str(), "postgres"],
    );
    assert!(
        no_idx.status.success(),
        "mdb-schema --no-indexes exit: {:?}\nstderr: {}",
        no_idx.status,
        stderr_of(&no_idx)
    );
    let sn = stdout_of(&no_idx);
    assert_eq!(
        sn.matches("CREATE INDEX").count(),
        0,
        "--no-indexes should suppress all CREATE INDEX, got: {sn:?}"
    );
}

/// `mdb-tables -1 <file>` (mdb-tables.c: --single-column/-1) prints one table
/// name per line.
#[test]
fn mdb_tables_one_per_line() {
    let out = run("tables", &["-1", &nwind_str()]);
    assert!(
        out.status.success(),
        "mdb-tables -1 exit: {:?}\nstderr: {}",
        out.status,
        stderr_of(&out)
    );
    let s = stdout_of(&out);
    // Each user table on its own line; Customers and Orders both present.
    let lines: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).collect();
    assert!(
        lines.iter().any(|l| l.trim() == "Customers"),
        "expected Customers on its own line, got: {lines:?}"
    );
    assert!(
        lines.iter().any(|l| l.trim() == "Orders"),
        "expected Orders on its own line, got: {lines:?}"
    );
    // No MSys* without -S.
    assert!(
        !s.contains("MSysObjects"),
        "system tables should be hidden without -S, got: {s:?}"
    );
}

/// `mdb-tables -S <file>` (mdb-tables.c: --system/-S, REVERSE flag) includes
/// system tables such as MSysObjects.
#[test]
fn mdb_tables_show_system() {
    let out = run("tables", &["-S", &nwind_str()]);
    assert!(
        out.status.success(),
        "mdb-tables -S exit: {:?}\nstderr: {}",
        out.status,
        stderr_of(&out)
    );
    let s = stdout_of(&out);
    assert!(
        s.contains("MSysObjects"),
        "expected MSysObjects with -S, got: {s:?}"
    );
    // User tables still present.
    assert!(
        s.contains("Customers"),
        "expected Customers still listed, got: {s:?}"
    );
}

/// `mdb-json <file> <table>` on the accdb fixture emits one JSON object per
/// row. The accdb has an "Asset Items" table (discovered via mdb-tables).
#[test]
fn mdb_json_accdb_asset_items() {
    let p = accdb();
    let out = run("json", &[p.to_str().unwrap(), "Asset Items"]);
    assert!(
        out.status.success(),
        "mdb-json accdb exit: {:?}\nstderr: {}",
        out.status,
        stderr_of(&out)
    );
    let s = stdout_of(&out);
    let first = s
        .lines()
        .find(|l| l.trim_start().starts_with('{'))
        .expect("expected at least one JSON object line");
    assert!(
        first.trim_start().starts_with('{') && first.trim_end().ends_with('}'),
        "expected a JSON object per line, got: {first:?}"
    );
    // The table has an "Asset No" column.
    assert!(
        s.contains("\"Asset No\""),
        "expected an Asset No key, got first 200: {:?}",
        &s[..s.len().min(200)]
    );
}
