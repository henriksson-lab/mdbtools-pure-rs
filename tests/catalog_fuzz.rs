//! Tests for the catalog API (`src/libmdb/catalog.rs`) and the fuzz harness
//! (`src/fuzz/fuzz_mdb.rs`). Mirrors the behaviour of the upstream C in
//! `mdbtools/src/libmdb/catalog.c` and `mdbtools/src/fuzz/fuzz_mdb.c`.

use std::collections::BTreeMap;
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};

use mdbtools::fuzz::fuzz_mdb::*;
use mdbtools::libmdb::catalog::*;
use mdbtools::libmdb::fakeglib::*;
use mdbtools::libmdb::file::*;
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

/// Convert the returned objtype string to an owned Rust String (or None for NULL).
unsafe fn objtype_str(t: c_int) -> Option<String> {
    let p = mdb_get_objtype_string(t);
    if p.is_null() {
        None
    } else {
        Some(cstr(p))
    }
}

/// 1. Exact object-type name strings, matching the `type_name[]` array in catalog.c.
#[test]
fn test_objtype_strings() {
    unsafe {
        // index 0..11, in the same order as the C array.
        assert_eq!(objtype_str(MDB_FORM).as_deref(), Some("Form"));
        assert_eq!(objtype_str(MDB_TABLE).as_deref(), Some("Table"));
        assert_eq!(objtype_str(MDB_MACRO).as_deref(), Some("Macro"));
        assert_eq!(
            objtype_str(MDB_SYSTEM_TABLE).as_deref(),
            Some("System Table")
        );
        assert_eq!(objtype_str(MDB_REPORT).as_deref(), Some("Report"));
        assert_eq!(objtype_str(MDB_QUERY).as_deref(), Some("Query"));
        assert_eq!(
            objtype_str(MDB_LINKED_TABLE).as_deref(),
            Some("Linked Table")
        );
        assert_eq!(objtype_str(MDB_MODULE).as_deref(), Some("Module"));
        assert_eq!(
            objtype_str(MDB_RELATIONSHIP).as_deref(),
            Some("Relationship")
        );
        assert_eq!(objtype_str(MDB_UNKNOWN_09).as_deref(), Some("Unknown 0x09"));
        assert_eq!(objtype_str(MDB_UNKNOWN_0A).as_deref(), Some("User Info"));
        assert_eq!(
            objtype_str(MDB_DATABASE_PROPERTY).as_deref(),
            Some("Database")
        );

        // Out-of-range (>= 12) yields the documented NULL fallback.
        assert_eq!(
            objtype_str(12),
            None,
            "type 12 should be NULL (out of range)"
        );
        assert_eq!(
            objtype_str(100),
            None,
            "type 100 should be NULL (out of range)"
        );
    }
}

/// 2. `mdb_read_catalog(MDB_ANY)` reads every object; assert there are tables AND
///    at least one non-table object, and that MDB_TABLE-only is a subset.
#[test]
fn test_read_catalog_any_vs_tables() {
    unsafe {
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null(), "mdb_open returned NULL");

        // --- MDB_ANY: all objects ---
        assert!(
            mdb_read_catalog(&mut *(mdb), MDB_ANY),
            "mdb_read_catalog(MDB_ANY) returned NULL"
        );
        let catalog = &(*mdb).catalog;
        let any_len = (&(*mdb).catalog).len();
        assert!(any_len > 0, "MDB_ANY catalog is empty");
        assert_eq!(
            (*mdb).num_catalog as usize,
            any_len,
            "num_catalog disagrees with catalog->len"
        );

        let mut counts: BTreeMap<c_int, usize> = BTreeMap::new();
        let mut any_names_by_type: BTreeMap<c_int, Vec<String>> = BTreeMap::new();
        for i in 0..any_len {
            let entry = &catalog[i] as *const MdbCatalogEntry as *mut MdbCatalogEntry;
            let ot = (*entry).object_type;
            *counts.entry(ot).or_insert(0) += 1;
            any_names_by_type
                .entry(ot)
                .or_default()
                .push((*entry).name_str().into_owned());
        }

        eprintln!("=== MDB_ANY catalog: {any_len} entries ===");
        for (ot, n) in &counts {
            let name = objtype_str(*ot).unwrap_or_else(|| "Unknown".to_string());
            eprintln!("  object_type {ot:>3} ({name:<13}) : {n} entries");
        }

        // Must contain tables.
        let n_tables_in_any = *counts.get(&MDB_TABLE).unwrap_or(&0);
        assert!(n_tables_in_any > 0, "MDB_ANY catalog contains no tables");

        // Must contain at least one non-table object. Northwind has forms,
        // reports, modules, queries, etc.
        let n_non_table: usize = counts
            .iter()
            .filter(|(k, _)| **k != MDB_TABLE)
            .map(|(_, v)| *v)
            .sum();
        assert!(
            n_non_table > 0,
            "MDB_ANY catalog had only tables; expected non-table objects too. counts={counts:?}"
        );
        // At least two distinct object types overall.
        assert!(
            counts.len() >= 2,
            "expected >=2 distinct object types, got {}: {counts:?}",
            counts.len()
        );

        // --- MDB_TABLE only: must be a subset of MDB_ANY ---
        // (re-reads the catalog, freeing the previous one)
        let table_names_from_any = any_names_by_type
            .get(&MDB_TABLE)
            .cloned()
            .unwrap_or_default();

        assert!(
            mdb_read_catalog(&mut *(mdb), MDB_TABLE),
            "mdb_read_catalog(MDB_TABLE) returned NULL"
        );
        let tcatalog = &(*mdb).catalog;
        let tlen = (&(*mdb).catalog).len();
        let mut table_names = Vec::new();
        for i in 0..tlen {
            let entry = &tcatalog[i] as *const MdbCatalogEntry as *mut MdbCatalogEntry;
            assert_eq!(
                (*entry).object_type,
                MDB_TABLE,
                "MDB_TABLE catalog contained a non-table object_type"
            );
            table_names.push((*entry).name_str().into_owned());
        }
        eprintln!("=== MDB_TABLE catalog: {tlen} entries ===");

        // Tables-only count must equal the number of tables seen in MDB_ANY.
        assert_eq!(
            tlen as usize, n_tables_in_any,
            "MDB_TABLE count ({tlen}) != tables seen in MDB_ANY ({n_tables_in_any})"
        );
        assert!(
            (tlen as usize) < (any_len as usize),
            "tables-only ({tlen}) should be a strict subset of MDB_ANY ({any_len})"
        );

        // Every tables-only name must appear among the table names from MDB_ANY.
        let mut a = table_names.clone();
        let mut b = table_names_from_any.clone();
        a.sort();
        b.sort();
        assert_eq!(
            a, b,
            "tables-only names differ from table names within MDB_ANY"
        );

        // Well-known Northwind tables must be present.
        for expected in ["Customers", "Orders", "Products", "Employees"] {
            assert!(
                table_names.iter().any(|n| n == expected),
                "expected table `{expected}` missing"
            );
        }

        mdb_close(mdb);
    }
}

/// 3. `mdb_get_catalogentry_by_name`: real name resolves to the right entry,
///    bogus name returns NULL.
#[test]
fn test_get_catalogentry_by_name() {
    unsafe {
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        // Populate with tables only. mdb_get_catalogentry_by_name returns the
        // first by-name match regardless of type (matching the C), and Northwind
        // has a *form* also named "Customers" (object_type 0) which would
        // otherwise win. Reading the MDB_TABLE catalog is the correct usage when
        // you want the table entry.
        assert!(mdb_read_catalog(&mut *(mdb), MDB_TABLE));

        let cust = CString::new("Customers").unwrap();
        let entry = mdb_get_catalogentry_by_name(&mut *(mdb), cust.as_ptr() as *const c_char)
            .expect("Customers not found by name")
            .as_ptr();
        assert_eq!(
            (*entry).name_str(),
            "Customers",
            "returned entry has wrong name"
        );
        assert_eq!(
            (*entry).object_type,
            MDB_TABLE,
            "Customers should be an MDB_TABLE object"
        );

        // case-insensitive lookup (g_ascii_strcasecmp).
        let lower = CString::new("customers").unwrap();
        let entry_lc = mdb_get_catalogentry_by_name(&mut *(mdb), lower.as_ptr() as *const c_char);
        let entry_lc = entry_lc.expect("case-insensitive lookup failed").as_ptr();
        assert_eq!(
            entry_lc, entry,
            "case-insensitive lookup returned a different entry"
        );

        // bogus name -> NULL.
        let bogus = CString::new("ThisTableDoesNotExist_xyzzy").unwrap();
        let none = mdb_get_catalogentry_by_name(&mut *(mdb), bogus.as_ptr() as *const c_char);
        assert!(none.is_none(), "bogus name should return NULL");

        mdb_close(mdb);
    }
}

/// Helper: run the fuzz target over a byte slice. Returns its int result.
/// `fmemopen` needs a mutable, owned buffer; copy into a Vec we control.
unsafe fn run_fuzz(label: &str, data: &[u8]) -> c_int {
    let mut buf = data.to_vec();
    let (ptr, len) = if buf.is_empty() {
        // Pass a valid (non-dangling) pointer with len 0.
        (buf.as_mut_ptr(), 0usize)
    } else {
        (buf.as_mut_ptr(), buf.len())
    };
    let r = LLVMFuzzerTestOneInput(ptr as *const u8, len);
    eprintln!("fuzz[{label}] size={} -> {r}", data.len());
    r
}

/// 4. Fuzz harness must not crash on valid, truncated, zero, garbage, or empty input.
#[test]
fn test_fuzz_no_crash() {
    unsafe {
        let valid = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/nwind.mdb"),
        )
        .expect("read nwind.mdb");
        assert!(!valid.is_empty(), "nwind.mdb was empty");

        // (a) full valid file
        assert_eq!(run_fuzz("valid-full", &valid), 0);

        // (b) truncated prefix
        let trunc_len = valid.len().min(4096);
        assert_eq!(run_fuzz("truncated-4096", &valid[..trunc_len]), 0);
        // a smaller truncation that still has a recognizable header
        assert_eq!(
            run_fuzz("truncated-2048", &valid[..valid.len().min(2048)]),
            0
        );

        // (c) all-zero buffers of various sizes
        assert_eq!(run_fuzz("zeros-4096", &vec![0u8; 4096]), 0);
        assert_eq!(run_fuzz("zeros-16", &vec![0u8; 16]), 0);

        // (d) garbage / pseudo-random bytes (deterministic LCG, no rand dep)
        let mut state: u32 = 0x1234_5678;
        let garbage: Vec<u8> = (0..8192)
            .map(|_| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (state >> 16) as u8
            })
            .collect();
        assert_eq!(run_fuzz("garbage-8192", &garbage), 0);

        // garbage that fakes a Jet header magic at the start, to drive deeper paths.
        let mut spoofed = garbage.clone();
        // MDB files begin with 0x00 0x01 0x00 0x00 "Standard Jet DB"
        let magic = b"\x00\x01\x00\x00Standard Jet DB";
        spoofed[..magic.len()].copy_from_slice(magic);
        assert_eq!(run_fuzz("spoofed-jet-header", &spoofed), 0);

        // (e) empty buffer
        assert_eq!(run_fuzz("empty", &[]), 0);

        // (f) single byte
        assert_eq!(run_fuzz("one-byte", &[0x42u8]), 0);
    }
}
