//! Tests for `src/libmdb/money.rs` (translation of `mdbtools/src/libmdb/money.c`).
//!
//! Covers:
//!  - `mdb_money_to_string`: 8-byte little-endian Access Currency
//!    (signed integer scaled by 10000) rendered with 4 fraction digits,
//!    including two's-complement negatives and near-i64 magnitudes.
//!  - `mdb_numeric_to_string`: sign byte + 4 little-endian 32-bit groups
//!    rendered with a chosen number of fraction digits (prec), with sign.
//!  - Real-data cross-check against Northwind: Products.UnitPrice and
//!    Orders.Freight are MDB_MONEY; the bound string must equal what
//!    `mdb_money_to_string` yields for the same raw bytes.
//!
//! These functions read from `mdb->pg_buf`, so we obtain a real handle via
//! `mdb_open` (which allocates the page buffer), write known bytes directly
//! into `pg_buf[..]`, then call the function and assert the EXACT string.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};

use mdbtools::libmdb::catalog::*;
use mdbtools::libmdb::data::*;
use mdbtools::libmdb::fakeglib::*;
use mdbtools::libmdb::file::*;
use mdbtools::libmdb::money::*;
use mdbtools::libmdb::table::*;
use mdbtools::mdbtools::*;

fn db_path() -> CString {
    CString::new(format!(
        "{}/tests/data/nwind.mdb",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

unsafe fn cstr(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

/// Take a freshly-malloc'd C string from money.rs, copy to a Rust String, free it.
unsafe fn take_cstr(p: *mut c_char) -> String {
    assert!(!p.is_null(), "money function returned NULL");
    let s = cstr(p);
    libc::free(p as *mut c_void);
    s
}

/// Write raw bytes into pg_buf starting at `start`.
unsafe fn put_bytes(mdb: *mut MdbHandle, start: usize, bytes: &[u8]) {
    let dst = (*mdb).pg_buf.as_mut_ptr().add(start);
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
}

// ---------------------------------------------------------------------------
// 1. mdb_money_to_string — known values
// ---------------------------------------------------------------------------

#[test]
fn test_money_known_values() {
    unsafe {
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());

        // (scaled-by-10000 i64 value, expected exact string)
        // The currency is stored as an 8-byte little-endian signed integer
        // representing value*10000; rendering inserts a '.' before the last
        // 4 digits and is always zero-padded to 4 fraction digits.
        let cases: &[(i64, &str)] = &[
            (0, "0.0000"),
            (123_450_000, "12345.0000"), // 12345.0000
            (12_750, "1.2750"),          // 1.2750
            (-12_345, "-1.2345"),        // -1.2345 (two's complement on disk)
            (1, "0.0001"),               // smallest positive unit
            (-1, "-0.0001"),
            (10_000, "1.0000"), // exactly 1
            // Near i64 range: i64::MAX = 9223372036854775807 -> 922337203685477.5807
            (i64::MAX, "922337203685477.5807"),
            // Near i64 min (use MIN+1 so two's complement stays in 8 bytes cleanly).
            (i64::MIN + 1, "-922337203685477.5807"),
        ];

        let start = 16usize; // arbitrary in-page offset
        for &(val, expected) in cases {
            let raw = val.to_le_bytes();
            put_bytes(mdb, start, &raw);
            let got =
                String::from_utf8_lossy(&mdb_money_to_string(&*mdb, start as c_int)).into_owned();
            eprintln!("money {val} -> {got:?} (expected {expected:?})");
            assert_eq!(got, expected, "money rendering wrong for value {val}");
        }

        mdb_close(mdb);
    }
}

// ---------------------------------------------------------------------------
// 2. mdb_numeric_to_string — known values
// ---------------------------------------------------------------------------

/// Build the 17-byte NUMERIC on-disk layout: 1 sign byte at `start` (0x00
/// positive, 0x80 negative) followed by four little-endian 32-bit groups.
/// The group at byte offset 12..16 (group index 3) is the least significant
/// overall (see money.c index expression `12-4*(i/4)+i%4`), so we spread a
/// u128 magnitude across the four groups accordingly.
fn numeric_layout(magnitude: u128, neg: bool) -> [u8; 17] {
    let mut out = [0u8; 17];
    out[0] = if neg { 0x80 } else { 0x00 };
    // group3 (offset 12) = least significant 32 bits, then group2, group1, group0.
    let g3 = (magnitude & 0xFFFF_FFFF) as u32;
    let g2 = ((magnitude >> 32) & 0xFFFF_FFFF) as u32;
    let g1 = ((magnitude >> 64) & 0xFFFF_FFFF) as u32;
    let g0 = ((magnitude >> 96) & 0xFFFF_FFFF) as u32;
    out[1..5].copy_from_slice(&g0.to_le_bytes()); // group0 at bytes[0..4]
    out[5..9].copy_from_slice(&g1.to_le_bytes()); // group1 at bytes[4..8]
    out[9..13].copy_from_slice(&g2.to_le_bytes()); // group2 at bytes[8..12]
    out[13..17].copy_from_slice(&g3.to_le_bytes()); // group3 at bytes[12..16]
    out
}

#[test]
fn test_numeric_known_values() {
    unsafe {
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());

        // (magnitude, neg, scale (unused by impl), prec, expected)
        // prec is the number of fraction digits. The '.' is inserted before
        // the last `prec` digits; if magnitude has more integer digits they
        // appear to the left.
        let cases: &[(u128, bool, c_int, c_int, &str)] = &[
            (0, false, 0, 0, "0"),
            (12_345, false, 2, 2, "123.45"),
            (12_345, true, 2, 2, "-123.45"),
            (5, false, 4, 4, "0.0005"),
            (1, false, 0, 0, "1"),
            (100, false, 2, 2, "1.00"),
            // value spanning into the 2nd 32-bit group (> 2^32)
            (10_000_000_000, false, 0, 0, "10000000000"),
            (123_456_789_012_345, false, 4, 4, "12345678901.2345"),
        ];

        let start = 24usize;
        for &(mag, neg, scale, prec, expected) in cases {
            let raw = numeric_layout(mag, neg);
            put_bytes(mdb, start, &raw);
            let got =
                String::from_utf8_lossy(&mdb_numeric_to_string(&*mdb, start as c_int, scale, prec))
                    .into_owned();
            eprintln!("numeric mag={mag} neg={neg} prec={prec} -> {got:?} (expected {expected:?})");
            assert_eq!(
                got, expected,
                "numeric rendering wrong for mag={mag} neg={neg} prec={prec}"
            );
        }

        mdb_close(mdb);
    }
}

// ---------------------------------------------------------------------------
// 3. Real-data cross-check against Northwind currency columns
// ---------------------------------------------------------------------------

unsafe fn open_table(mdb: *mut MdbHandle, name: &str) -> *mut MdbTableDef {
    let _ = mdb_read_catalog(&mut *(mdb), MDB_TABLE);
    let tname = CString::new(name).unwrap();
    let table = mdb_read_table_by_name(&mut *(mdb), tname.as_ptr() as *mut c_char, MDB_TABLE)
        .expect("table not found")
        .as_ptr();
    assert!(!table.is_null(), "table `{name}` not found");
    assert!(
        mdb_read_columns(&mut *table),
        "columns for `{name}` not read"
    );
    table
}

unsafe fn col_at(table: *mut MdbTableDef, i: usize) -> *mut MdbColumn {
    mdb_column(&(*table).columns, i)
}

unsafe fn col_index(table: *mut MdbTableDef, name: &str) -> Option<usize> {
    let ncols = (*table).num_cols as usize;
    for i in 0..ncols {
        if (*col_at(table, i)).name_str() == name {
            return Some(i);
        }
    }
    None
}

unsafe fn bind_all(table: *mut MdbTableDef) -> (Vec<*mut c_char>, Box<Vec<c_int>>) {
    let ncols = (*table).num_cols as usize;
    let mut lens = Box::new(vec![0 as c_int; ncols]);
    let mut bufs: Vec<*mut c_char> = Vec::with_capacity(ncols);
    for i in 0..ncols {
        let buf = libc::malloc(MDB_BIND_SIZE) as *mut c_char;
        assert!(!buf.is_null());
        bufs.push(buf);
        mdb_bind_column(
            &mut *table,
            (i + 1) as c_int,
            buf as *mut c_void,
            &mut lens[i],
        );
    }
    (bufs, lens)
}

unsafe fn free_bufs(bufs: &[*mut c_char]) {
    for &b in bufs {
        libc::free(b as *mut c_void);
    }
}

/// For a MDB_MONEY column, fetch rows and check that:
///  - the bound string is a 4-decimal currency value (matches /-?\d+\.\d{4}/),
///  - it round-trips: parsing the string back to a scaled-by-10000 integer and
///    re-rendering via mdb_money_to_string (writing those bytes to pg_buf)
///    reproduces the SAME string exactly.
unsafe fn check_money_column(
    mdb: *mut MdbHandle,
    table_name: &str,
    col_name: &str,
    expect_first: Option<&str>,
) {
    let table = open_table(mdb, table_name);
    let ci = col_index(table, col_name).unwrap_or_else(|| panic!("{col_name} column"));
    assert_eq!(
        (*col_at(table, ci)).col_type,
        MDB_MONEY,
        "{table_name}.{col_name} should be MDB_MONEY"
    );

    mdb_rewind_table(&mut *table);
    let (bufs, _lens) = bind_all(table);

    // Collect the bound strings first. We must NOT write into pg_buf while the
    // fetch loop is live, since mdb_fetch_row reads/cracks rows straight out of
    // pg_buf and corrupting it derails the row parser.
    let mut values: Vec<String> = Vec::new();
    while mdb_fetch_row(&mut *table) != 0 {
        let s = cstr(bufs[ci]);
        if s.is_empty() {
            continue;
        }
        values.push(s);
        if values.len() >= 30 {
            break;
        }
    }
    free_bufs(&bufs);

    assert!(
        !values.is_empty(),
        "no non-empty {table_name}.{col_name} values found"
    );
    let first = values[0].clone();
    eprintln!(
        "{table_name}.{col_name} first value = {first:?} ({} rows)",
        values.len()
    );
    if let Some(exp) = expect_first {
        assert_eq!(first, exp, "first {table_name}.{col_name} value");
    }

    // Now validate format and round-trip each value through mdb_money_to_string.
    // Safe to scribble pg_buf here: we're done fetching from this handle.
    let start = 32usize;
    for s in &values {
        // Must be exactly N.NNNN with optional leading '-'.
        let body = s.strip_prefix('-').unwrap_or(s);
        let dot = body
            .find('.')
            .unwrap_or_else(|| panic!("no decimal point in {s:?}"));
        let frac = &body[dot + 1..];
        assert_eq!(
            frac.len(),
            4,
            "currency {s:?} must have exactly 4 fraction digits"
        );
        assert!(
            body.bytes()
                .enumerate()
                .all(|(i, c)| i == dot || c.is_ascii_digit()),
            "currency {s:?} has unexpected characters"
        );

        // Round-trip: parse the bound string to a scaled-by-10000 integer,
        // write its 8-byte LE form into pg_buf, and re-render. The result must
        // be byte-for-byte identical to the originally bound string.
        let neg = s.starts_with('-');
        let digits: String = body.chars().filter(|c| *c != '.').collect();
        let scaled: i128 = digits.parse::<i128>().unwrap_or(0);
        let scaled = if neg { -scaled } else { scaled };
        // All Northwind currency fits comfortably in i64.
        let v = scaled as i64;
        put_bytes(mdb, start, &v.to_le_bytes());
        let rendered =
            String::from_utf8_lossy(&mdb_money_to_string(&*mdb, start as c_int)).into_owned();
        assert_eq!(
            rendered, *s,
            "round-trip mismatch for {table_name}.{col_name}: bound {s:?} vs re-rendered {rendered:?}"
        );
    }
}

#[test]
fn test_real_currency_products_unitprice() {
    unsafe {
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        // Northwind Products row 1 (Chai) has UnitPrice 18.0000.
        check_money_column(mdb, "Products", "UnitPrice", Some("18.0000"));
        mdb_close(mdb);
    }
}

#[test]
fn test_real_currency_orders_freight() {
    unsafe {
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        // Don't pin the exact first Freight value; just enforce format + round-trip.
        check_money_column(mdb, "Orders", "Freight", None);
        mdb_close(mdb);
    }
}
