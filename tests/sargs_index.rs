//! Tests for SQL LIKE matching, search-argument (sarg) predicates, end-to-end
//! sarg-based row filtering, and MONEY/NUMERIC stringification.
//!
//! Mirrors the C utilities `src/util/sargtest.c` and `src/util/prole.c` for the
//! open -> read_table_by_name -> read_columns -> add sarg -> bind -> fetch path.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};

use mdbtools::libmdb::fakeglib::*;
use mdbtools::mdbtools::*;

use mdbtools::libmdb::catalog::mdb_read_catalog;
use mdbtools::libmdb::data::{mdb_bind_column, mdb_fetch_row, mdb_rewind_table};
use mdbtools::libmdb::file::{mdb_close, mdb_open};
use mdbtools::libmdb::like::{mdb_ilike_cmp, mdb_like_cmp};
use mdbtools::libmdb::sargs::{mdb_add_sarg_by_name, mdb_test_int, mdb_test_string};
use mdbtools::libmdb::table::{mdb_read_columns, mdb_read_table_by_name};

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

/// Run mdb_like_cmp with owned CStrings; returns true on match.
fn like(s: &str, pat: &str) -> bool {
    let mut s = CString::new(s).unwrap().into_bytes_with_nul();
    let mut pat = CString::new(pat).unwrap().into_bytes_with_nul();
    unsafe {
        mdb_like_cmp(
            s.as_mut_ptr() as *mut c_char,
            pat.as_mut_ptr() as *mut c_char,
        ) != 0
    }
}

fn ilike(s: &str, pat: &str) -> bool {
    let mut s = CString::new(s).unwrap().into_bytes_with_nul();
    let mut pat = CString::new(pat).unwrap().into_bytes_with_nul();
    unsafe {
        mdb_ilike_cmp(
            s.as_mut_ptr() as *mut c_char,
            pat.as_mut_ptr() as *mut c_char,
        ) != 0
    }
}

#[test]
fn test_like_cmp() {
    // exact match
    assert!(like("Germany", "Germany"), "exact match should succeed");
    assert!(
        !like("Germany", "France"),
        "different strings must not match"
    );

    // % wildcard: prefix, suffix, middle
    assert!(like("Germany", "Ger%"), "% suffix prefix-match");
    assert!(like("Germany", "%many"), "% prefix suffix-match");
    assert!(like("Germany", "%rma%"), "% on both sides middle-match");
    assert!(like("Germany", "%"), "lone %% matches anything");
    assert!(
        !like("Germany", "Fra%"),
        "% with wrong prefix must not match"
    );
    assert!(
        !like("Germany", "%xyz"),
        "% with wrong suffix must not match"
    );

    // _ single-char wildcard
    assert!(like("cat", "c_t"), "_ matches a single char");
    assert!(like("Germany", "Ger_any"), "_ matches the 'm'");
    assert!(!like("ct", "c_t"), "_ requires exactly one char");
    assert!(!like("caat", "c_t"), "_ matches exactly one char only");

    // combined
    assert!(like("Germany", "G_r%"), "_ and %% combined");

    // case sensitivity of plain LIKE
    assert!(
        !like("Germany", "germany"),
        "mdb_like_cmp is case-sensitive"
    );

    // empty pattern only matches empty string
    assert!(like("", ""), "empty pattern matches empty string");
    assert!(!like("x", ""), "empty pattern must not match non-empty");
}

#[test]
fn test_ilike_cmp_case_insensitive() {
    assert!(ilike("Germany", "germany"), "ilike ignores case (exact)");
    assert!(ilike("Germany", "GERMANY"), "ilike ignores case (upper)");
    assert!(ilike("Germany", "ger%"), "ilike with %% ignores case");
    assert!(ilike("Germany", "%MANY"), "ilike %% suffix ignores case");
    assert!(ilike("Germany", "g_rmany"), "ilike _ ignores case");
    assert!(
        !ilike("Germany", "france"),
        "ilike still rejects non-matches"
    );
}

/// Build a string sarg node and run mdb_test_string directly across ops.
#[test]
fn test_sarg_string_ops() {
    unsafe {
        let mk = |op: c_int, val: &str| -> MdbSargNode {
            let mut node: MdbSargNode = std::mem::zeroed();
            node.op = op;
            let bytes = val.as_bytes();
            for (i, b) in bytes.iter().enumerate() {
                node.value.s[i] = *b as u8;
            }
            node.value.s[bytes.len()] = 0;
            node
        };

        // EQUAL
        let mut n = mk(MDB_EQUAL, "Germany");
        assert_eq!(
            mdb_test_string(&mut n, c"Germany".as_ptr() as *mut c_char),
            1
        );
        assert_eq!(
            mdb_test_string(&mut n, c"France".as_ptr() as *mut c_char),
            0
        );

        // NEQ
        let mut n = mk(MDB_NEQ, "Germany");
        assert_eq!(
            mdb_test_string(&mut n, c"France".as_ptr() as *mut c_char),
            1
        );
        assert_eq!(
            mdb_test_string(&mut n, c"Germany".as_ptr() as *mut c_char),
            0
        );

        // GT / LT.  Note mdb_test_string computes strcoll(node.value, s):
        //   GT returns 1 when rc<0, i.e. node.value < s  =>  "field s > node.value".
        // So sarg "GT 'M'" is satisfied by strings collating after "M".
        let mut n = mk(MDB_GT, "M");
        assert_eq!(
            mdb_test_string(&mut n, c"Norway".as_ptr() as *mut c_char),
            1,
            "Norway > M"
        );
        assert_eq!(
            mdb_test_string(&mut n, c"Austria".as_ptr() as *mut c_char),
            0,
            "Austria !> M"
        );

        let mut n = mk(MDB_LT, "M");
        assert_eq!(
            mdb_test_string(&mut n, c"Austria".as_ptr() as *mut c_char),
            1,
            "Austria < M"
        );
        assert_eq!(
            mdb_test_string(&mut n, c"Norway".as_ptr() as *mut c_char),
            0,
            "Norway !< M"
        );

        // LIKE
        let mut n = mk(MDB_LIKE, "Ger%");
        assert_eq!(
            mdb_test_string(&mut n, c"Germany".as_ptr() as *mut c_char),
            1
        );
        assert_eq!(
            mdb_test_string(&mut n, c"France".as_ptr() as *mut c_char),
            0
        );
    }
}

/// Build an int sarg node and run mdb_test_int directly across ops.
#[test]
fn test_sarg_int_ops() {
    unsafe {
        let mk = |op: c_int, val: c_int| -> MdbSargNode {
            let mut node: MdbSargNode = std::mem::zeroed();
            node.op = op;
            node.val_type = MDB_INT as u8;
            node.value.i = val;
            node
        };

        // EQUAL
        let mut n = mk(MDB_EQUAL, 10);
        assert_eq!(mdb_test_int(&mut n, 10), 1);
        assert_eq!(mdb_test_int(&mut n, 11), 0);

        // NEQ
        let mut n = mk(MDB_NEQ, 10);
        assert_eq!(mdb_test_int(&mut n, 11), 1);
        assert_eq!(mdb_test_int(&mut n, 10), 0);

        // GT: mdb_test_int returns 1 when node.value < field i  => "field > value".
        let mut n = mk(MDB_GT, 10);
        assert_eq!(mdb_test_int(&mut n, 20), 1, "20 > 10");
        assert_eq!(mdb_test_int(&mut n, 5), 0, "5 !> 10");

        // LT: returns 1 when node.value > field i => "field < value".
        let mut n = mk(MDB_LT, 10);
        assert_eq!(mdb_test_int(&mut n, 5), 1, "5 < 10");
        assert_eq!(mdb_test_int(&mut n, 20), 0, "20 !< 10");

        // GTEQ / LTEQ boundary
        let mut n = mk(MDB_GTEQ, 10);
        assert_eq!(mdb_test_int(&mut n, 10), 1, "10 >= 10");
        let mut n = mk(MDB_LTEQ, 10);
        assert_eq!(mdb_test_int(&mut n, 10), 1, "10 <= 10");
    }
}

/// Locate a column pointer by name in a (columns-loaded) table.
unsafe fn find_col(table: *mut MdbTableDef, name: &str) -> *mut MdbColumn {
    let ncols = (*table).num_cols as usize;
    for i in 0..ncols {
        let col = (&(*table).columns)[i];
        if (*col).name_str() == name {
            return col;
        }
    }
    std::ptr::null_mut()
}

/// End-to-end: filter Customers to Country = 'Germany' and confirm every fetched
/// row matches.  The row-level filter consumes `table->sarg_tree` during fetch,
/// so we build a one-node tree pointing at the Country column.  We also exercise
/// `mdb_add_sarg_by_name` and assert it registers the sarg on the column.
#[test]
fn test_sarg_filter_country_germany() {
    unsafe {
        let mdb = mdb_open(db_path().as_ptr(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        let _ = mdb_read_catalog(mdb, MDB_TABLE);

        let tname = CString::new("Customers").unwrap();
        let table = mdb_read_table_by_name(mdb, tname.as_ptr() as *mut c_char, MDB_TABLE)
            .expect("table not found")
            .as_ptr();
        assert!(!table.is_null());
        let _ = mdb_read_columns(&mut *table);
        let ncols = (*table).num_cols as usize;

        let country = find_col(table, "Country");
        assert!(!country.is_null(), "Country column not found");
        assert_eq!((*country).col_type, MDB_TEXT, "Country should be text");

        // --- exercise mdb_add_sarg_by_name (mirrors prole.c / sargtest.c) ---
        let mut sarg: MdbSarg = std::mem::zeroed();
        sarg.op = MDB_EQUAL;
        let germany = b"Germany";
        for (i, b) in germany.iter().enumerate() {
            sarg.value.s[i] = *b as u8;
        }
        sarg.value.s[germany.len()] = 0;
        let colname = CString::new("Country").unwrap();
        let added = mdb_add_sarg_by_name(table, colname.as_ptr() as *mut c_char, &mut sarg);
        assert_eq!(added, 1, "mdb_add_sarg_by_name should find the column");
        assert_eq!(
            (*country).num_sargs,
            1,
            "sarg should be registered on column"
        );
        assert!(!(*country).sargs.is_empty());
        assert_eq!((&(*country).sargs).len(), 1);

        // --- build a one-node sarg tree so row-level fetch filtering applies ---
        let mut node: MdbSargNode = std::mem::zeroed();
        node.op = MDB_EQUAL;
        node.col = country;
        for (i, b) in germany.iter().enumerate() {
            node.value.s[i] = *b as u8;
        }
        node.value.s[germany.len()] = 0;
        (*table).sarg_tree = &mut node;

        mdb_rewind_table(&mut *table);

        // bind every column
        let mut bufs: Vec<*mut c_char> = Vec::with_capacity(ncols);
        let mut lens: Vec<c_int> = vec![0; ncols];
        let mut country_idx = usize::MAX;
        for i in 0..ncols {
            let buf = libc::malloc(MDB_BIND_SIZE) as *mut c_char;
            *buf = 0;
            bufs.push(buf);
            mdb_bind_column(
                &mut *table,
                (i + 1) as c_int,
                buf as *mut c_void,
                &mut lens[i],
            );
            let col = (&(*table).columns)[i];
            if (*col).name_str() == "Country" {
                country_idx = i;
            }
        }
        assert_ne!(country_idx, usize::MAX);

        let mut matched = 0;
        let mut total = 0;
        while mdb_fetch_row(&mut *table) != 0 {
            total += 1;
            let c = cstr(bufs[country_idx]);
            assert_eq!(c, "Germany", "fetched row whose Country != Germany: {c:?}");
            matched += 1;
            if total > 1000 {
                break;
            }
        }
        eprintln!("Customers with Country='Germany': {matched}");
        assert!(matched > 0, "expected at least one German customer");
        // Northwind has 91 customers; the filtered subset must be a proper subset.
        assert!(
            matched < 91,
            "filter returned too many rows ({matched}); not filtering"
        );

        // sanity: clear sarg_tree before closing (node is stack-local)
        (*table).sarg_tree = std::ptr::null_mut();

        for b in bufs {
            libc::free(b as *mut c_void);
        }
        mdb_close(mdb);
    }
}

/// MONEY/NUMERIC: Products.UnitPrice is a currency (MDB_MONEY) column.  Fetch
/// rows and confirm the bound string is a sensible non-empty decimal that
/// parses as f64.
#[test]
fn test_money_unitprice_stringifies() {
    unsafe {
        let mdb = mdb_open(db_path().as_ptr(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        let _ = mdb_read_catalog(mdb, MDB_TABLE);

        let tname = CString::new("Products").unwrap();
        let table = mdb_read_table_by_name(mdb, tname.as_ptr() as *mut c_char, MDB_TABLE)
            .expect("table not found")
            .as_ptr();
        assert!(!table.is_null());
        let _ = mdb_read_columns(&mut *table);
        let ncols = (*table).num_cols as usize;

        // locate the UnitPrice (money) column
        let mut price_idx = usize::MAX;
        for i in 0..ncols {
            let col = (&(*table).columns)[i];
            if (*col).name_str() == "UnitPrice" {
                assert_eq!(
                    (*col).col_type,
                    MDB_MONEY,
                    "UnitPrice should be MONEY/currency"
                );
                price_idx = i;
            }
        }
        assert_ne!(price_idx, usize::MAX, "UnitPrice column not found");

        mdb_rewind_table(&mut *table);
        let mut bufs: Vec<*mut c_char> = Vec::with_capacity(ncols);
        let mut lens: Vec<c_int> = vec![0; ncols];
        for i in 0..ncols {
            let buf = libc::malloc(MDB_BIND_SIZE) as *mut c_char;
            *buf = 0;
            bufs.push(buf);
            mdb_bind_column(
                &mut *table,
                (i + 1) as c_int,
                buf as *mut c_void,
                &mut lens[i],
            );
        }

        let mut checked = 0;
        while mdb_fetch_row(&mut *table) != 0 {
            let s = cstr(bufs[price_idx]);
            if s.is_empty() {
                continue; // null price; skip
            }
            let v: f64 = s
                .parse()
                .unwrap_or_else(|_| panic!("UnitPrice {s:?} does not parse as f64"));
            assert!(v >= 0.0, "negative unit price {v}");
            // money has scale 4 -> there should be a decimal point in a typical price
            assert!(s.contains('.'), "money value {s:?} lacks a decimal point");
            if checked < 5 {
                eprintln!("UnitPrice row {checked}: {s:?} -> {v}");
            }
            checked += 1;
            if checked >= 50 {
                break;
            }
        }
        assert!(checked > 0, "no non-null UnitPrice values fetched");

        for b in bufs {
            libc::free(b as *mut c_void);
        }
        mdb_close(mdb);
    }
}
