//! Tests for `src/libmdb/backend.rs` (translation of `mdbtools/src/libmdb/backend.c`):
//!  - per-backend SQL type-name mapping (`mdb_get_colbacktype_string`,
//!    `mdb_colbacktype_takes_length`) against the type tables in backend.c
//!  - `mdb_set_default_backend` validity
//!  - `mdb_print_col` binary-export modes (STRIP/RAW/OCTAL/HEXADECIMAL) and the
//!    ESCAPE_CONTROL_CHARS flag, plus text quote/escape doubling
//!  - `mdb_normalise_and_replace`

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};

use mdbtools::libmdb::backend::*;
use mdbtools::libmdb::catalog::*;
use mdbtools::libmdb::fakeglib::*;
use mdbtools::libmdb::file::*;
use mdbtools::libmdb::table::*;
use mdbtools::mdbtools::*;

fn db_path() -> CString {
    CString::new(format!("{}/tests/data/nwind.mdb", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

unsafe fn cstr(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

/// Find a column of a given `col_type` in a table's columns array.
unsafe fn find_col_of_type(
    cols: *mut GPtrArray,
    ncols: usize,
    want: c_int,
) -> Option<*mut MdbColumn> {
    for i in 0..ncols {
        let c = g_ptr_array_index(cols, i) as *mut MdbColumn;
        if (*c).col_type == want {
            return Some(c);
        }
    }
    None
}

/// Open a table from the *already-read* catalog without re-reading the catalog.
///
/// `mdb_read_table_by_name` re-reads (and frees+rebuilds) the catalog on every
/// call, which would dangle the `col->table->entry` back-pointers of any table
/// opened earlier. Going through the catalog entries with `mdb_read_table`
/// keeps every opened table valid simultaneously.
unsafe fn open_table(mdb: *mut MdbHandle, catalog: *mut GPtrArray, name: &str) -> *mut MdbTableDef {
    for i in 0..(*catalog).len {
        let entry = g_ptr_array_index(catalog, i as usize) as *mut MdbCatalogEntry;
        if cstr((*entry).object_name.as_ptr()) == name {
            let table = mdb_read_table(entry);
            assert!(!table.is_null(), "read_table failed for `{name}`");
            let cols = mdb_read_columns(table);
            assert!(!cols.is_null(), "read_columns failed for `{name}`");
            return table;
        }
    }
    panic!("table `{name}` not found in catalog");
}

unsafe fn set_backend(mdb: *mut MdbHandle, name: &str) {
    let c = CString::new(name).unwrap();
    let rc = mdb_set_default_backend(mdb, c.as_ptr() as *mut c_char);
    assert_eq!(rc, 1, "mdb_set_default_backend({name}) should succeed");
}

unsafe fn typestr(col: *mut MdbColumn) -> String {
    cstr(mdb_get_colbacktype_string(col))
}

/// Per-backend type-name mapping for known column types in Customers/Orders.
///
/// Expected strings are read directly out of the type tables in backend.c.
#[test]
fn test_per_backend_type_mapping() {
    unsafe {
        let mdb = mdb_open(db_path().as_ptr(), MdbFileFlags::MDB_NOFLAGS);
        assert!(!mdb.is_null());
        let catalog = mdb_read_catalog(mdb, MDB_TABLE);
        assert!(!catalog.is_null());

        // Customers: CustomerID is TEXT in Northwind. Find a TEXT column.
        let customers = open_table(mdb, catalog, "Customers");
        let cust_cols = (*customers).columns;
        let cust_n = (*customers).num_cols as usize;
        let text_col =
            find_col_of_type(cust_cols, cust_n, MDB_TEXT).expect("no TEXT column in Customers");

        // Orders: OrderID is LONGINT, OrderDate is DATETIME, Freight is MONEY.
        let orders = open_table(mdb, catalog, "Orders");
        let ord_cols = (*orders).columns;
        let ord_n = (*orders).num_cols as usize;
        // A plain (non-autonumber) LONGINT, so postgres/mysql map it to the
        // ordinary integer type rather than the SERIAL/auto_increment type.
        let long_col = {
            let mut found = None;
            for i in 0..ord_n {
                let c = g_ptr_array_index(ord_cols, i) as *mut MdbColumn;
                if (*c).col_type == MDB_LONGINT && (*c).is_long_auto == 0 {
                    found = Some(c);
                    break;
                }
            }
            found.expect("no non-autonumber LONGINT column in Orders")
        };
        let dt_col =
            find_col_of_type(ord_cols, ord_n, MDB_DATETIME).expect("no DATETIME column in Orders");
        let money_col =
            find_col_of_type(ord_cols, ord_n, MDB_MONEY).expect("no MONEY column in Orders");

        // ---- access ----
        set_backend(mdb, "access");
        assert_eq!(typestr(text_col), "Text");
        assert_eq!(typestr(long_col), "Long Integer");
        assert_eq!(typestr(money_col), "Currency");
        // access has no type_shortdate -> always the table entry "DateTime".
        assert_eq!(typestr(dt_col), "DateTime");
        // TEXT needs char_length; LONGINT/MONEY/DATETIME do not.
        assert_eq!(mdb_colbacktype_takes_length(text_col), 1);
        assert_eq!(mdb_colbacktype_takes_length(long_col), 0);
        assert_eq!(mdb_colbacktype_takes_length(money_col), 0);
        assert_eq!(mdb_colbacktype_takes_length(dt_col), 0);

        // ---- postgres ----
        set_backend(mdb, "postgres");
        assert_eq!(typestr(text_col), "VARCHAR");
        // both MDB_INT and MDB_LONGINT map to INTEGER in postgres
        assert_eq!(typestr(long_col), "INTEGER");
        assert_eq!(typestr(money_col), "NUMERIC(15,2)");
        // postgres has a shortdate type ("DATE") and datetime
        // ("TIMESTAMP WITHOUT TIME ZONE"); which applies depends on
        // mdb_col_is_shortdate(col).
        let pg_dt = typestr(dt_col);
        assert!(
            pg_dt == "TIMESTAMP WITHOUT TIME ZONE" || pg_dt == "DATE",
            "postgres datetime mapped to unexpected `{pg_dt}`"
        );
        assert_eq!(mdb_colbacktype_takes_length(text_col), 1);
        assert_eq!(mdb_colbacktype_takes_length(long_col), 0);

        // ---- mysql ----
        set_backend(mdb, "mysql");
        assert_eq!(typestr(text_col), "varchar");
        assert_eq!(typestr(long_col), "int");
        assert_eq!(typestr(money_col), "float");
        let my_dt = typestr(dt_col);
        assert!(
            my_dt == "datetime" || my_dt == "date",
            "mysql datetime mapped to unexpected `{my_dt}`"
        );
        assert_eq!(mdb_colbacktype_takes_length(text_col), 1);

        // ---- oracle ----
        set_backend(mdb, "oracle");
        assert_eq!(typestr(text_col), "VARCHAR2");
        assert_eq!(typestr(long_col), "NUMBER(11)");
        assert_eq!(typestr(money_col), "NUMBER(15,2)");
        let or_dt = typestr(dt_col);
        assert!(
            or_dt == "TIMESTAMP" || or_dt == "DATE",
            "oracle datetime mapped to unexpected `{or_dt}`"
        );
        assert_eq!(mdb_colbacktype_takes_length(text_col), 1);

        // ---- sybase ----
        set_backend(mdb, "sybase");
        assert_eq!(typestr(text_col), "nvarchar");
        assert_eq!(typestr(long_col), "int");
        assert_eq!(typestr(money_col), "money");
        let sy_dt = typestr(dt_col);
        assert!(
            sy_dt == "smalldatetime" || sy_dt == "DATE",
            "sybase datetime mapped to unexpected `{sy_dt}`"
        );
        assert_eq!(mdb_colbacktype_takes_length(text_col), 1);

        // ---- sqlite ----
        set_backend(mdb, "sqlite");
        // sqlite TEXT maps to "varchar" but with no length flags set.
        assert_eq!(typestr(text_col), "varchar");
        assert_eq!(typestr(long_col), "INTEGER");
        assert_eq!(typestr(money_col), "REAL");
        // sqlite has no type_shortdate -> always table entry "DateTime".
        assert_eq!(typestr(dt_col), "DateTime");
        // sqlite type table has no length flags at all.
        assert_eq!(mdb_colbacktype_takes_length(text_col), 0);
        assert_eq!(mdb_colbacktype_takes_length(long_col), 0);

        // ---- validity of mdb_set_default_backend ----
        for name in ["access", "oracle", "sybase", "postgres", "mysql", "sqlite"] {
            let c = CString::new(name).unwrap();
            assert_eq!(
                mdb_set_default_backend(mdb, c.as_ptr() as *mut c_char),
                1,
                "valid backend `{name}` rejected"
            );
        }
        let bogus = CString::new("nosuchbackend").unwrap();
        assert_eq!(
            mdb_set_default_backend(mdb, bogus.as_ptr() as *mut c_char),
            0,
            "bogus backend should be rejected"
        );

        mdb_close(mdb);
    }
}

/// Capture mdb_print_col output into a temp FILE* and return the bytes written.
unsafe fn capture_print_col(
    col_val: &[u8],
    quote_text: c_int,
    col_type: c_int,
    bin_len: c_int,
    quote_char: &CStr,
    escape_char: Option<&CStr>,
    flags: c_int,
) -> Vec<u8> {
    static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let path = std::env::temp_dir().join(format!(
        "mdb_printcol_{}_{}.bin",
        std::process::id(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let path_c = CString::new(path.to_str().unwrap()).unwrap();
    let f = libc::fopen(path_c.as_ptr(), c"w+".as_ptr());
    assert!(!f.is_null(), "fopen for print_col capture failed");

    // mdb_print_col expects a mutable gchar* buffer; make a NUL-terminated copy.
    let mut buf: Vec<c_char> = col_val.iter().map(|&b| b as c_char).collect();
    buf.push(0);

    let esc_ptr = match escape_char {
        Some(e) => e.as_ptr() as *mut c_char,
        None => std::ptr::null_mut(),
    };

    mdb_print_col(
        f as *mut libc_FILE,
        buf.as_mut_ptr(),
        quote_text,
        col_type,
        bin_len,
        quote_char.as_ptr() as *mut c_char,
        esc_ptr,
        flags,
    );
    libc::fflush(f);
    libc::fclose(f);

    let out = std::fs::read(&path).expect("read back print_col output");
    let _ = std::fs::remove_file(&path);
    out
}

/// Binary-export modes of mdb_print_col on a small byte value.
#[test]
fn test_print_col_binary_modes() {
    unsafe {
        // value with a high byte (0xAB), a low control byte (0x01) and 'Z'.
        let val = [0xABu8, 0x01, b'Z'];
        let bin_len = val.len() as c_int;
        let q = c"'"; // single-quote quoting

        // STRIP: binary content omitted entirely; only the quotes remain.
        let out = capture_print_col(&val, 1, MDB_OLE, bin_len, q, None, MDB_BINEXPORT_STRIP);
        assert_eq!(out, b"''", "STRIP should emit just the quote pair");

        // RAW: bytes emitted verbatim between quotes.
        let out = capture_print_col(&val, 1, MDB_OLE, bin_len, q, None, MDB_BINEXPORT_RAW);
        let mut expected = vec![b'\''];
        expected.extend_from_slice(&val);
        expected.push(b'\'');
        assert_eq!(out, expected, "RAW should emit raw bytes inside quotes");

        // OCTAL: each byte as \%03o.
        let out = capture_print_col(&val, 1, MDB_OLE, bin_len, q, None, MDB_BINEXPORT_OCTAL);
        // 0xAB = 0o253, 0x01 = 0o001, 'Z' = 0x5A = 0o132
        assert_eq!(out, b"'\\253\\001\\132'", "OCTAL encoding mismatch");

        // HEXADECIMAL: each byte as %02X (uppercase, two digits).
        let out =
            capture_print_col(&val, 1, MDB_OLE, bin_len, q, None, MDB_BINEXPORT_HEXADECIMAL);
        assert_eq!(out, b"'AB015A'", "HEX encoding mismatch");

        // HEX without quoting (quote_text=0): no surrounding quotes.
        let out =
            capture_print_col(&val, 0, MDB_OLE, bin_len, q, None, MDB_BINEXPORT_HEXADECIMAL);
        assert_eq!(out, b"AB015A", "unquoted HEX should have no quotes");
    }
}

/// Text quoting / escaping behaviour of mdb_print_col.
#[test]
fn test_print_col_text_quoting() {
    unsafe {
        let q = c"'";

        // Plain text gets wrapped in quotes.
        let out = capture_print_col(b"hello", 1, MDB_TEXT, 0, q, None, 0);
        assert_eq!(out, b"'hello'");

        // quote_text = 0 -> no quoting at all even for a TEXT column.
        let out = capture_print_col(b"hello", 0, MDB_TEXT, 0, q, None, 0);
        assert_eq!(out, b"hello");

        // Embedded quote char, no escape_char passed -> quote is doubled
        // (escape_char defaults to quote_char).
        let out = capture_print_col(b"O'Brien", 1, MDB_TEXT, 0, q, None, 0);
        assert_eq!(out, b"'O''Brien'", "embedded quote should be doubled");

        // Embedded quote char with an explicit backslash escape_char.
        let out = capture_print_col(b"O'Brien", 1, MDB_TEXT, 0, q, Some(c"\\"), 0);
        assert_eq!(out, b"'O\\'Brien'", "embedded quote should be backslash-escaped");

        // With a backslash escape_char, a literal backslash in the value is
        // doubled (the orig_escape_len branch).
        let out = capture_print_col(b"a\\b", 1, MDB_TEXT, 0, q, Some(c"\\"), 0);
        assert_eq!(out, b"'a\\\\b'", "literal escape char should be doubled");

        // ESCAPE_CONTROL_CHARS: CR, LF, TAB and backslash become \r \n \t \\.
        let out = capture_print_col(
            b"x\ry\nz\tw\\v",
            1,
            MDB_TEXT,
            0,
            q,
            None,
            MDB_EXPORT_ESCAPE_CONTROL_CHARS,
        );
        assert_eq!(out, b"'x\\ry\\nz\\tw\\\\v'", "control-char escaping mismatch");

        // Without the flag, control chars pass through literally.
        let out = capture_print_col(b"x\ny", 1, MDB_TEXT, 0, q, None, 0);
        assert_eq!(out, b"'x\ny'", "control chars should pass through without the flag");
    }
}

/// mdb_normalise_and_replace: identity for the default (access) backend, and
/// lower-casing for postgres.
#[test]
fn test_normalise_and_replace() {
    unsafe {
        let mdb = mdb_open(db_path().as_ptr(), MdbFileFlags::MDB_NOFLAGS);
        assert!(!mdb.is_null());
        let _ = mdb_read_catalog(mdb, MDB_TABLE);

        // access -> passthrough_unchanged: same pointer returned, content intact.
        set_backend(mdb, "access");
        let mut s = g_strdup(c"MixedCase".as_ptr());
        let orig = s;
        let r = mdb_normalise_and_replace(mdb, &mut s);
        assert_eq!(r, orig, "access normalise should pass the pointer through");
        assert_eq!(s, orig, "access normalise should not replace the string");
        assert_eq!(cstr(s), "MixedCase");
        g_free(s as *mut c_void);

        // postgres -> to_lower_case: new string, old freed and replaced.
        set_backend(mdb, "postgres");
        let mut s2 = g_strdup(c"MixedCase".as_ptr());
        let r2 = mdb_normalise_and_replace(mdb, &mut s2);
        assert_eq!(r2, s2, "return value should be the (possibly new) string");
        assert_eq!(cstr(s2), "mixedcase", "postgres normalise should lower-case");
        g_free(s2 as *mut c_void);

        mdb_close(mdb);
    }
}
