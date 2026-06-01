#![cfg(feature = "cli")]

//! Option-behaviour tests for the `mdb-export` command-line tool, run as a
//! subprocess against the `tests/data/nwind.mdb` Jet3 Northwind fixture.
//!
//! The CLI flags exercised here are exactly those declared in the
//! `GOptionEntry` table of `mdbtools/src/util/mdb-export.c` (mirrored by the
//! Rust port in `src/util/mdb-export.rs`):
//!
//!   -H/--no-header   -d/--delimiter   -R/--row-delimiter
//!   -q/--quote       -Q/--no-quote    -X/--escape   -e/--escape-invisible
//!   -I/--insert      -N/--namespace   -S/--batch-size
//!   -D/--date-format -T/--datetime-format
//!   -0/--null        -b/--bin (strip|raw|octal|hex)   -B/--boolean-words
//!
//! Each test asserts a concrete difference versus the default CSV output.
//!
//! Note on record counting: a few address/memo fields contain embedded
//! newlines, so the raw physical line count exceeds the logical row count.
//! As in `tests/binaries.rs`, we count physical lines that begin with the
//! quoted first column value (a `"`), which gives the logical record count.

use std::path::PathBuf;
use std::process::{Command, Output};

/// Absolute path to the test MDB fixture.
fn db_path() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.push("tests/data/nwind.mdb");
    assert!(p.exists(), "fixture missing: {}", p.display());
    p
}

/// Run `mdb-export` with the given args (the db path is prepended), returning
/// the captured Output.
fn export(args: &[&str]) -> Output {
    let db = db_path();
    let mut full: Vec<&str> = Vec::with_capacity(args.len() + 2);
    full.push("export"); // mdbtools subcommand
    full.push(db.to_str().unwrap());
    full.extend_from_slice(args);
    Command::new(env!("CARGO_BIN_EXE_mdbtools"))
        .args(&full)
        .output()
        .expect("failed to spawn mdbtools export")
}

fn stdout_ok(out: &Output) -> String {
    assert!(
        out.status.success(),
        "mdb-export exit: {:?}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Logical data-record count for the Customers table: physical lines that
/// begin with the quoted CustomerID (i.e. a leading double quote).
fn quoted_record_count(s: &str) -> usize {
    s.lines().filter(|l| l.starts_with('"')).count()
}

// ---------------------------------------------------------------------------
// 1. Default CSV: header line + 91 logical records.
// ---------------------------------------------------------------------------
#[test]
fn default_csv_header_and_record_count() {
    let s = stdout_ok(&export(&["Customers"]));
    let header = s.lines().next().expect("expected a header line");
    assert_eq!(
        header,
        "CustomerID,CompanyName,ContactName,ContactTitle,Address,City,Region,PostalCode,Country,Phone,Fax",
        "unexpected default CSV header"
    );
    assert_eq!(
        quoted_record_count(&s),
        91,
        "expected 91 logical data records in default CSV"
    );
    // First data record is ALFKI, with text fields double-quoted by default.
    let first = s.lines().nth(1).expect("expected first data row");
    assert!(
        first.starts_with("\"ALFKI\","),
        "first row not ALFKI: {first:?}"
    );
}

// ---------------------------------------------------------------------------
// 2. -d / --delimiter : custom column delimiter is used in header and rows.
// ---------------------------------------------------------------------------
#[test]
fn custom_field_delimiter() {
    let s = stdout_ok(&export(&["-d", "|", "Customers"]));
    let header = s.lines().next().unwrap();
    assert_eq!(
        header,
        "CustomerID|CompanyName|ContactName|ContactTitle|Address|City|Region|PostalCode|Country|Phone|Fax",
        "header should use the '|' delimiter"
    );
    // Default comma must no longer separate the header columns.
    assert!(
        !header.contains(','),
        "header still contains commas: {header:?}"
    );
    // Long form behaves identically.
    let s2 = stdout_ok(&export(&["--delimiter", "|", "Customers"]));
    assert_eq!(s2.lines().next().unwrap(), header);
}

// ---------------------------------------------------------------------------
// 3. -R / --row-delimiter : rows separated by the chosen terminator.
// ---------------------------------------------------------------------------
#[test]
fn custom_row_delimiter() {
    // Use a printable terminator with no embedded newlines so the whole output
    // is a single physical line ending each record with ';'.
    let s = stdout_ok(&export(&["-R", ";", "Customers"]));
    // Header is terminated by the custom row delimiter, then the first record
    // begins immediately (no newline terminator was emitted between them).
    assert!(
        s.starts_with("CustomerID,CompanyName,ContactName,ContactTitle,Address,City,Region,PostalCode,Country,Phone,Fax;\"ALFKI\""),
        "expected header followed by ';' then first record, got: {:?}",
        &s[..s.len().min(140)]
    );
    // The default output terminates 92 lines (header + 91 rows) with newlines.
    // With -R ';' those terminators become ';' instead. Any '\n' still present
    // are embedded within data fields, not record terminators.
    let semis = s.matches(';').count();
    assert_eq!(
        semis, 92,
        "expected exactly 92 ';' terminators (header + 91 rows), got {semis}"
    );
    let embedded_newlines = s.matches('\n').count();
    let default = stdout_ok(&export(&["Customers"]));
    // Default emits 92 newline terminators + the same embedded newlines, so it
    // must contain far more newlines than the -R ';' variant.
    assert!(
        default.matches('\n').count() > embedded_newlines + 90,
        "default newline count should exceed the -R ';' embedded-newline count by ~92"
    );
}

// ---------------------------------------------------------------------------
// 4. -H / --no-header : first line is data, not column names.
// ---------------------------------------------------------------------------
#[test]
fn no_header_flag() {
    let s = stdout_ok(&export(&["-H", "Customers"]));
    let first = s.lines().next().expect("expected a first line");
    assert!(
        first.starts_with("\"ALFKI\","),
        "with -H the first line should be the ALFKI data row, got: {first:?}"
    );
    assert!(
        !s.contains("CustomerID,CompanyName"),
        "header line must be absent with -H"
    );
    // All physical record lines start with a quote; total logical records = 91.
    assert_eq!(quoted_record_count(&s), 91);
}

// ---------------------------------------------------------------------------
// 5a. -q / --quote : text fields wrapped with the given character.
// ---------------------------------------------------------------------------
#[test]
fn custom_quote_char() {
    let s = stdout_ok(&export(&["-q", "|", "Customers"]));
    // Header columns are never quoted, only data text fields are.
    let first = s.lines().nth(1).expect("expected first data row");
    assert!(
        first.starts_with("|ALFKI|,|Alfreds Futterkiste|,"),
        "text fields should be wrapped in '|', got: {first:?}"
    );
    // The default double-quote should no longer wrap fields.
    assert!(!first.contains('"'), "no double quotes expected: {first:?}");
}

// ---------------------------------------------------------------------------
// 5b. -Q / --no-quote : text fields are not wrapped at all.
// ---------------------------------------------------------------------------
#[test]
fn no_quote_flag() {
    let s = stdout_ok(&export(&["-Q", "Customers"]));
    let first = s.lines().nth(1).expect("expected first data row");
    assert_eq!(
        first,
        "ALFKI,Alfreds Futterkiste,Maria Anders,Sales Representative,Obere Str. 57,Berlin,,12209,Germany,030-0074321,030-0076545",
        "with -Q text fields must be unquoted"
    );
    assert!(
        !first.contains('"'),
        "no quotes expected with -Q: {first:?}"
    );
}

// ---------------------------------------------------------------------------
// 6a. -I postgres : emits INSERT INTO ... VALUES (...) statements; the
//     postgres backend supports bulk insert so all 91 rows land in a single
//     statement by default (batch-size 1000).
// ---------------------------------------------------------------------------
#[test]
fn insert_postgres() {
    let s = stdout_ok(&export(&["-I", "postgres", "Customers"]));
    assert!(
        s.contains("INSERT INTO \"customers\" ("),
        "expected postgres INSERT with quoted lowercased table name"
    );
    assert!(
        s.contains(") VALUES "),
        "expected VALUES clause: {:?}",
        &s[..s.len().min(200)]
    );
    // postgres quotes string literals with single quotes.
    assert!(
        s.contains("'ALFKI'"),
        "expected single-quoted literal 'ALFKI'"
    );
    // NULLs are emitted as the bare keyword, never quoted.
    assert!(s.contains(",NULL,"), "expected bare NULL for null Region");
    // No CSV header is emitted in insert mode.
    assert!(
        !s.contains("CustomerID,CompanyName"),
        "no CSV header in insert mode"
    );
    // Bulk insert: exactly one INSERT statement (91 rows < batch size 1000).
    assert_eq!(
        s.matches("INSERT INTO").count(),
        1,
        "expected a single bulk INSERT"
    );
}

// ---------------------------------------------------------------------------
// 6b. -I mysql : also a bulk-insert backend, quotes identifiers with backticks
//     and string literals with double quotes.
// ---------------------------------------------------------------------------
#[test]
fn insert_mysql() {
    let s = stdout_ok(&export(&["-I", "mysql", "Customers"]));
    assert!(
        s.contains("INSERT INTO `Customers` (`CustomerID`,"),
        "expected mysql INSERT with backtick-quoted identifiers"
    );
    assert!(s.contains(") VALUES "), "expected VALUES clause");
    assert!(
        s.contains("\"ALFKI\""),
        "mysql should double-quote string literals"
    );
    assert_eq!(
        s.matches("INSERT INTO").count(),
        1,
        "expected a single bulk INSERT"
    );
}

// ---------------------------------------------------------------------------
// 6c. -S / --batch-size : with batch size 1, every row becomes its own
//     INSERT statement (91 statements for Customers).
// ---------------------------------------------------------------------------
#[test]
fn insert_batch_size_one() {
    let s = stdout_ok(&export(&["-I", "postgres", "-S", "1", "Customers"]));
    assert_eq!(
        s.matches("INSERT INTO").count(),
        91,
        "batch-size 1 should yield one INSERT per row"
    );
    // Each statement is closed with ');'.
    assert_eq!(
        s.matches(");").count(),
        91,
        "each batched statement ends with ');'"
    );
}

// ---------------------------------------------------------------------------
// 6d. -N / --namespace : prefixes the table identifier with the namespace.
// ---------------------------------------------------------------------------
#[test]
fn insert_namespace_prefix() {
    let s = stdout_ok(&export(&["-I", "postgres", "-N", "myschema", "Customers"]));
    assert!(
        s.contains("INSERT INTO \"myschema\".\"customers\""),
        "expected namespace-qualified table name, got: {:?}",
        &s[..s.len().min(120)]
    );
}

// ---------------------------------------------------------------------------
// 7. -b / --bin <strip|raw|octal|hex> : binary OLE export modes, exercised on
//    Categories.Picture (an OLE column).
// ---------------------------------------------------------------------------
#[test]
fn bin_mode_strip() {
    // -H so the first physical line is data (the first Categories record),
    // not the column-name header.
    let s = stdout_ok(&export(&["-H", "-b", "strip", "Categories"]));
    let first = s.lines().next().expect("expected first row");
    // Picture is the last column; strip mode emits an empty (quoted) value.
    assert!(
        first.ends_with(",\"\""),
        "strip mode should leave the Picture field empty, got: {first:?}"
    );
}

#[test]
fn bin_mode_hex() {
    let s = stdout_ok(&export(&["-H", "-b", "hex", "Categories"]));
    let first = s.lines().next().expect("expected first row");
    // The Picture field should now contain a run of uppercase hex digits.
    // Grab the quoted last field and confirm it is all hex characters.
    let last_quote = first.rfind('"').unwrap();
    let open_quote = first[..last_quote].rfind('"').unwrap();
    let hex = &first[open_quote + 1..last_quote];
    assert!(!hex.is_empty(), "hex Picture field should be non-empty");
    assert!(
        hex.chars().all(|c| c.is_ascii_hexdigit()),
        "hex mode field should be all hex digits, got: {:?}",
        &hex[..hex.len().min(40)]
    );
    assert!(
        hex.chars()
            .any(|c| c.is_ascii_uppercase() && c.is_ascii_hexdigit()),
        "expected uppercase hex digits"
    );
}

#[test]
fn bin_mode_octal() {
    let s = stdout_ok(&export(&["-H", "-b", "octal", "Categories"]));
    let first = s.lines().next().expect("expected first row");
    // Octal mode emits \NNN escape sequences inside the Picture field.
    assert!(
        first.contains("\\025") || first.contains("\\000"),
        "octal mode should emit \\NNN sequences, got tail: {:?}",
        &first[first.len().saturating_sub(60)..]
    );
    // The default (raw) output for the same row should not contain those
    // backslash-octal escapes (binary bytes are emitted verbatim).
    let raw = stdout_ok(&export(&["-H", "-b", "raw", "Categories"]));
    let raw_first = raw.lines().next().unwrap_or("");
    assert!(
        !raw_first.contains("\\025"),
        "raw mode must not octal-escape bytes"
    );
}

// ---------------------------------------------------------------------------
// 8. -T / --datetime-format : datetime columns render in the given format.
//    The Orders OrderDate/RequiredDate/ShippedDate columns carry a time
//    component, so they are governed by the datetime format (-T). The plain
//    date format (-D/--date-format) governs columns with no time component.
// ---------------------------------------------------------------------------
#[test]
fn datetime_format_override() {
    // Default rendering uses MM/DD/YY HH:MM:SS.
    let def = stdout_ok(&export(&["Orders"]));
    let def_first = def.lines().nth(1).expect("expected first Orders row");
    assert!(
        def_first.contains("\"11/16/94 00:00:00\""),
        "default OrderDate not as expected, got: {def_first:?}"
    );

    // -T changes the datetime rendering.
    let s = stdout_ok(&export(&["-T", "%Y/%m/%d", "Orders"]));
    let first = s.lines().nth(1).expect("expected first Orders row");
    assert!(
        first.contains("\"1994/11/16\""),
        "with -T '%Y/%m/%d' OrderDate should render as 1994/11/16, got: {first:?}"
    );
    assert!(
        !first.contains("11/16/94"),
        "old date format should be gone after -T"
    );
    // Long form behaves identically.
    let s2 = stdout_ok(&export(&["--datetime-format", "%Y/%m/%d", "Orders"]));
    assert!(s2.lines().nth(1).unwrap().contains("\"1994/11/16\""));
}

// ---------------------------------------------------------------------------
// 8b. -D / --date-format : accepted and applied to the short-date format. The
//     Orders dates carry a time component (datetime), so -D alone does not
//     alter them; we assert the flag is accepted and is independent of -T.
// ---------------------------------------------------------------------------
#[test]
fn date_format_flag_accepted() {
    // -D combined with -T: -T governs these datetime columns. Confirm the
    // combination is accepted and -T still drives the output.
    let s = stdout_ok(&export(&[
        "-D",
        "%Y-%m-%d",
        "-T",
        "%d.%m.%Y %H:%M",
        "Orders",
    ]));
    let first = s.lines().nth(1).expect("expected first Orders row");
    assert!(
        first.contains("\"16.11.1994 00:00\""),
        "with -T set, datetime columns should use the datetime format, got: {first:?}"
    );
    // NOTE: Orders has no pure-date (time-less) column in nwind.mdb, so the
    // effect of -D/--date-format in isolation cannot be observed on this
    // fixture; the flag is parsed and forwarded to mdb_set_shortdate_fmt as in
    // the C tool.
}

// ---------------------------------------------------------------------------
// 9. -B / --boolean-words : Boolean columns render as TRUE/FALSE instead of
//    0/1. Products.Discontinued is a Boolean column.
// ---------------------------------------------------------------------------
#[test]
fn boolean_words() {
    // Default: numeric 0/1.
    let def = stdout_ok(&export(&["Products"]));
    let def_first = def.lines().nth(1).expect("expected first Products row");
    assert!(
        def_first.ends_with(",0") || def_first.ends_with(",1"),
        "default Discontinued should be numeric, got: {def_first:?}"
    );

    // -B: textual TRUE/FALSE.
    let s = stdout_ok(&export(&["-B", "Products"]));
    let first = s.lines().nth(1).expect("expected first Products row");
    assert!(
        first.ends_with(",FALSE") || first.ends_with(",TRUE"),
        "with -B Discontinued should be TRUE/FALSE, got: {first:?}"
    );
    assert!(
        !first.ends_with(",0") && !first.ends_with(",1"),
        "numeric boolean should be gone with -B"
    );
    // Long form behaves identically.
    let s2 = stdout_ok(&export(&["--boolean-words", "Products"]));
    let f2 = s2.lines().nth(1).unwrap();
    assert!(f2.ends_with(",FALSE") || f2.ends_with(",TRUE"));
}

// ---------------------------------------------------------------------------
// Extra: -0 / --null : NULL values are rendered with the chosen placeholder.
//    Customers.Region is NULL for ALFKI.
// ---------------------------------------------------------------------------
#[test]
fn null_placeholder() {
    // Default: an empty field (two adjacent delimiters).
    let def = stdout_ok(&export(&["Customers"]));
    let def_first = def.lines().nth(1).unwrap();
    assert!(
        def_first.contains("\"Berlin\",,\"12209\""),
        "default NULL Region should be an empty field, got: {def_first:?}"
    );

    // -0 'NULL': placeholder substituted for empty (NULL) fields.
    let s = stdout_ok(&export(&["-0", "NULL", "Customers"]));
    let first = s.lines().nth(1).unwrap();
    assert!(
        first.contains("\"Berlin\",NULL,\"12209\""),
        "with -0 NULL the null Region should render as NULL, got: {first:?}"
    );
}

// ---------------------------------------------------------------------------
// Extra: -X / --escape : a custom escape character is used in place of the
//    default quote-doubling when an embedded quote occurs. BONAP's company
//    name contains an apostrophe ("Bon app'"), which under -q ' becomes the
//    quote char and must be escaped.
// ---------------------------------------------------------------------------
#[test]
fn custom_escape_char() {
    // Use single quote as the field quote so the apostrophe in "Bon app'"
    // becomes an embedded quote that must be escaped.
    let doubled = stdout_ok(&export(&["-q", "'", "Customers"]));
    let bonap_doubled = doubled
        .lines()
        .find(|l| l.contains("Bon app"))
        .expect("expected BONAP row");
    // Default escaping doubles the embedded quote: Bon app'' .
    assert!(
        bonap_doubled.contains("Bon app''"),
        "default escaping should double the embedded quote, got: {bonap_doubled:?}"
    );

    // With -X '#' the embedded quote is prefixed with the escape char instead
    // of being doubled.
    let custom = stdout_ok(&export(&["-q", "'", "-X", "#", "Customers"]));
    let bonap_esc = custom
        .lines()
        .find(|l| l.contains("Bon app"))
        .expect("expected BONAP row");
    assert!(
        bonap_esc.contains("Bon app#'"),
        "with -X '#' the embedded quote should be escaped as #', got: {bonap_esc:?}"
    );
    assert!(
        !bonap_esc.contains("Bon app''"),
        "quote-doubling should be replaced by the custom escape char"
    );
}

// ---------------------------------------------------------------------------
// Extra: -e / --escape-invisible : control characters (embedded newlines) are
//    rendered as C-style escapes. Some Customers address fields contain
//    embedded newlines; with -e the data fits on one physical line per record.
// ---------------------------------------------------------------------------
#[test]
fn escape_invisible() {
    // Without -e, embedded newlines push the physical line count above 91.
    let plain = stdout_ok(&export(&["-H", "Customers"]));
    let plain_physical = plain.lines().count();

    // With -e, control chars are escaped so each record stays on one line.
    let s = stdout_ok(&export(&["-H", "-e", "Customers"]));
    let escaped_physical = s.lines().count();
    assert_eq!(
        escaped_physical, 91,
        "with -e each of the 91 records should occupy exactly one physical line"
    );
    assert!(
        plain_physical > escaped_physical,
        "plain output should have more physical lines (embedded newlines) than -e output: {plain_physical} vs {escaped_physical}"
    );
    // The escaped backslash sequences should be present somewhere.
    assert!(
        s.contains("\\n") || s.contains("\\r"),
        "expected C-style escape sequences in -e output"
    );
}
