//! Output-format and low-level data-access coverage for `src/libmdb/data.rs`,
//! validated against the bundled Northwind sample (`tests/data/nwind.mdb`).
//!
//! Covers:
//!  - `mdb_col_disp_size` / `mdb_col_fixed_size` for several column types
//!    (values taken straight from `data.c`).
//!  - DATETIME rendering honoring a custom `mdb_set_date_fmt`.
//!  - BOOLEAN rendering via `mdb_set_boolean_fmt_words` vs `_numbers`.
//!  - OLE blob read: chunked (`mdb_ole_read` + `mdb_ole_read_next`) must
//!    reassemble byte-for-byte identically to `mdb_ole_read_full`.
//!  - `mdb_find_pg_row` returning an in-page offset/len for a real blob ptr.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};

use mdbtools::libmdb::catalog::*;
use mdbtools::libmdb::data::*;
use mdbtools::libmdb::fakeglib::*;
use mdbtools::libmdb::file::*;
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

/// Open nwind, populate catalog, and return a table read by name with columns loaded.
unsafe fn open_table(mdb: *mut MdbHandle, name: &str) -> *mut MdbTableDef {
    let _ = mdb_read_catalog(&mut *(mdb), MDB_TABLE);
    let tname = CString::new(name).unwrap();
    let table = mdb_read_table_by_name(&mut *(mdb), tname.to_bytes(), MDB_TABLE)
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

/// Find a column index by name.
unsafe fn col_index(table: *mut MdbTableDef, name: &str) -> Option<usize> {
    let ncols = (*table).num_cols as usize;
    for i in 0..ncols {
        if (*col_at(table, i)).name_str() == name {
            return Some(i);
        }
    }
    None
}

/// Bind a fresh MDB_BIND_SIZE buffer to every column; returns (bufs, lens).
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

// ---------------------------------------------------------------------------
// 1. mdb_col_disp_size / mdb_col_fixed_size
// ---------------------------------------------------------------------------

/// Build a throwaway MdbColumn with a given type/size and check the size helpers
/// against the constants hard-coded in data.c.
#[test]
fn test_col_size_helpers() {
    unsafe {
        // (col_type, col_size, expected_disp, expected_fixed)
        // disp/fixed values are copied verbatim from data.c
        // (mdb_col_disp_size / mdb_col_fixed_size).
        let cases: &[(c_int, c_int, c_int, c_int)] = &[
            (MDB_BOOL, 0, 1, 1),
            (MDB_BYTE, 0, 4, -1),
            (MDB_INT, 0, 6, 2),
            (MDB_LONGINT, 0, 11, 4),
            (MDB_FLOAT, 0, 10, 4),
            (MDB_DOUBLE, 0, 10, 8),
            (MDB_DATETIME, 0, 20, 4),
            (MDB_MONEY, 0, 21, 8),
            (MDB_MEMO, 0, 64000, -1),
            // TEXT disp size echoes col_size; fixed size is -1 (variable).
            (MDB_TEXT, 40, 40, -1),
            (MDB_TEXT, 255, 255, -1),
        ];

        for &(ct, csize, exp_disp, exp_fixed) in cases {
            let mut col: MdbColumn = MdbColumn::default();
            col.col_type = ct;
            col.col_size = csize;
            let disp = mdb_col_disp_size(&mut col);
            let fixed = mdb_col_fixed_size(&mut col);
            assert_eq!(
                disp, exp_disp,
                "disp_size mismatch for col_type={ct} size={csize}"
            );
            assert_eq!(
                fixed, exp_fixed,
                "fixed_size mismatch for col_type={ct} size={csize}"
            );
        }

        // Cross-check against real Orders columns where we know the type.
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        let table = open_table(mdb, "Orders");
        let ncols = (*table).num_cols as usize;
        for i in 0..ncols {
            let col = col_at(table, i);
            let ct = (*col).col_type;
            let disp = mdb_col_disp_size(&*col);
            let fixed = mdb_col_fixed_size(&*col);
            // Every size must match the type-driven expectation from data.c.
            let exp_fixed = match ct {
                x if x == MDB_BOOL => 1,
                x if x == MDB_BYTE => -1,
                x if x == MDB_INT => 2,
                x if x == MDB_LONGINT => 4,
                x if x == MDB_FLOAT => 4,
                x if x == MDB_DOUBLE => 8,
                x if x == MDB_TEXT => -1,
                x if x == MDB_DATETIME => 4,
                x if x == MDB_MEMO => -1,
                x if x == MDB_MONEY => 8,
                _ => fixed, // don't constrain other types
            };
            assert_eq!(fixed, exp_fixed, "Orders col {i} type {ct} fixed_size");
            if ct == MDB_TEXT {
                assert_eq!(disp, (*col).col_size, "TEXT disp size == col_size");
            }
        }
        mdb_close(mdb);
    }
}

// ---------------------------------------------------------------------------
// 2. DATETIME custom format
// ---------------------------------------------------------------------------

/// Read Orders.OrderDate with the default format, then with a custom
/// `%Y-%m-%d` format, and verify the rendered string changes and matches the
/// custom strftime spec for the same underlying value.
#[test]
fn test_datetime_custom_format() {
    unsafe {
        // --- default format pass ---
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        let table = open_table(mdb, "Orders");
        let od = col_index(table, "OrderDate").expect("OrderDate column");
        assert_eq!((*col_at(table, od)).col_type, MDB_DATETIME);

        mdb_rewind_table(&mut *table);
        let (bufs, _lens) = bind_all(table);
        // first row that actually has an OrderDate
        let mut default_str = String::new();
        let mut steps = 0;
        while mdb_fetch_row(&mut *table) != 0 {
            let s = cstr(bufs[od]);
            if !s.is_empty() {
                default_str = s;
                break;
            }
            steps += 1;
            if steps > 50 {
                break;
            }
        }
        free_bufs(&bufs);
        assert!(!default_str.is_empty(), "no non-empty OrderDate found");
        eprintln!("OrderDate default-format = {default_str:?}");
        mdb_close(mdb);

        // --- custom %Y-%m-%d pass on a fresh handle ---
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        mdb_set_date_fmt(&mut *mdb, b"%Y-%m-%d");
        let table = open_table(mdb, "Orders");
        let od = col_index(table, "OrderDate").unwrap();
        mdb_rewind_table(&mut *table);
        let (bufs, _lens) = bind_all(table);
        let mut custom_str = String::new();
        let mut steps = 0;
        while mdb_fetch_row(&mut *table) != 0 {
            let s = cstr(bufs[od]);
            if !s.is_empty() {
                custom_str = s;
                break;
            }
            steps += 1;
            if steps > 50 {
                break;
            }
        }
        free_bufs(&bufs);
        mdb_close(mdb);

        eprintln!("OrderDate custom-format = {custom_str:?}");
        // The custom format must produce a strict ISO date: YYYY-MM-DD.
        assert!(
            custom_str.len() == 10
                && custom_str.as_bytes()[4] == b'-'
                && custom_str.as_bytes()[7] == b'-'
                && custom_str.bytes().enumerate().all(|(i, c)| {
                    if i == 4 || i == 7 {
                        c == b'-'
                    } else {
                        c.is_ascii_digit()
                    }
                }),
            "custom OrderDate {custom_str:?} is not YYYY-MM-DD"
        );
        // It must differ from the default rendering (default carries a time part).
        assert_ne!(
            default_str, custom_str,
            "custom date format had no effect on output"
        );
    }
}

// ---------------------------------------------------------------------------
// 3. BOOLEAN format words vs numbers
// ---------------------------------------------------------------------------

/// Products.Discontinued is a Yes/No (MDB_BOOL) column. With
/// `mdb_set_boolean_fmt_words` it must render as TRUE/FALSE; with
/// `mdb_set_boolean_fmt_numbers` it must render as 1/0. Every row's two
/// renderings must be consistent (same truth value -> matching token).
#[test]
fn test_boolean_format() {
    unsafe {
        // Collect WORD renderings.
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        mdb_set_boolean_fmt_words(&mut *mdb);
        let table = open_table(mdb, "Products");
        let di = col_index(table, "Discontinued").expect("Discontinued column");
        assert_eq!(
            (*col_at(table, di)).col_type,
            MDB_BOOL,
            "Discontinued is BOOL"
        );
        mdb_rewind_table(&mut *table);
        let (bufs, _lens) = bind_all(table);
        let mut words: Vec<String> = Vec::new();
        while mdb_fetch_row(&mut *table) != 0 {
            words.push(cstr(bufs[di]));
            if words.len() >= 25 {
                break;
            }
        }
        free_bufs(&bufs);
        mdb_close(mdb);

        assert!(!words.is_empty(), "no Products rows fetched");
        eprintln!(
            "Discontinued (words) first rows = {:?}",
            &words[..words.len().min(10)]
        );
        for w in &words {
            assert!(
                w == "TRUE" || w == "FALSE",
                "boolean word rendering was {w:?}, expected TRUE/FALSE"
            );
        }

        // Collect NUMBER renderings on a fresh handle.
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        mdb_set_boolean_fmt_numbers(&mut *mdb);
        let table = open_table(mdb, "Products");
        let di = col_index(table, "Discontinued").unwrap();
        mdb_rewind_table(&mut *table);
        let (bufs, _lens) = bind_all(table);
        let mut nums: Vec<String> = Vec::new();
        while mdb_fetch_row(&mut *table) != 0 {
            nums.push(cstr(bufs[di]));
            if nums.len() >= 25 {
                break;
            }
        }
        free_bufs(&bufs);
        mdb_close(mdb);

        eprintln!(
            "Discontinued (numbers) first rows = {:?}",
            &nums[..nums.len().min(10)]
        );
        for n in &nums {
            assert!(n == "0" || n == "1", "boolean number rendering was {n:?}");
        }

        // The two renderings must agree row-for-row: TRUE<->1, FALSE<->0.
        assert_eq!(words.len(), nums.len(), "row counts differ between passes");
        for (w, n) in words.iter().zip(nums.iter()) {
            let expect = if w == "TRUE" { "1" } else { "0" };
            assert_eq!(n, expect, "word {w:?} did not match number {n:?}");
        }
        // Sanity: there should be at least one of each value across Northwind
        // Products (most are FALSE/0, a few discontinued are TRUE/1).
        assert!(
            words.iter().any(|w| w == "FALSE"),
            "expected some FALSE values"
        );
    }
}

// ---------------------------------------------------------------------------
// 4. OLE chunked vs full read
// ---------------------------------------------------------------------------

/// Read the Employees.Photo OLE blob in full, then re-fetch the same row and
/// read it again in 2 KiB chunks; the concatenated chunked bytes must equal the
/// full-read bytes exactly.
#[test]
fn test_ole_chunked_equals_full() {
    unsafe {
        // ---- full read ----
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        let table = open_table(mdb, "Employees");
        let pi = col_index(table, "Photo").expect("Photo column");
        assert_eq!((*col_at(table, pi)).col_type, MDB_OLE, "Photo is OLE");

        mdb_rewind_table(&mut *table);
        let (bufs, _lens) = bind_all(table);
        assert!(mdb_fetch_row(&mut *table) != 0, "no Employees rows");
        let photo_col = col_at(table, pi);

        let mut full_size: usize = 0;
        let full_ptr = mdb_ole_read_full(&mut *(mdb), &mut *(photo_col), &mut full_size);
        assert!(!full_ptr.is_null(), "mdb_ole_read_full returned NULL");
        assert!(
            full_size > 1000,
            "Photo blob unexpectedly small: {full_size}"
        );
        let full_bytes = std::slice::from_raw_parts(full_ptr as *const u8, full_size).to_vec();
        libc::free(full_ptr);
        free_bufs(&bufs);
        eprintln!("Photo full read size = {full_size}");
        mdb_close(mdb);

        // ---- chunked read on a fresh handle / fresh fetch ----
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        let table = open_table(mdb, "Employees");
        let pi = col_index(table, "Photo").unwrap();
        mdb_rewind_table(&mut *table);
        let (bufs, _lens) = bind_all(table);
        assert!(mdb_fetch_row(&mut *table) != 0);
        let photo_col = col_at(table, pi);

        // Preserve the original OLE descriptor (the bound buffer) so
        // mdb_ole_read_next can do its multi-page check, exactly as
        // mdb_ole_read_full does internally.
        let mut ole_ptr = [0u8; MDB_MEMO_OVERHEAD as usize];
        libc::memcpy(
            ole_ptr.as_mut_ptr() as *mut c_void,
            (*photo_col).bind_ptr,
            MDB_MEMO_OVERHEAD as usize,
        );

        const CHUNK: usize = 2048;
        let mut chunked: Vec<u8> = Vec::with_capacity(full_size);

        let mut len = mdb_ole_read(&mut *(mdb), &mut *(photo_col), ole_ptr.as_mut_ptr() as *mut c_void, CHUNK);
        chunked.extend_from_slice(std::slice::from_raw_parts(
            (*photo_col).bind_ptr as *const u8,
            len,
        ));
        loop {
            len = mdb_ole_read_next(&mut *(mdb), &mut *(photo_col), ole_ptr.as_mut_ptr() as *mut c_void);
            if len == 0 {
                break;
            }
            chunked.extend_from_slice(std::slice::from_raw_parts(
                (*photo_col).bind_ptr as *const u8,
                len,
            ));
        }
        free_bufs(&bufs);
        mdb_close(mdb);

        eprintln!("Photo chunked read size = {}", chunked.len());
        assert_eq!(
            chunked.len(),
            full_size,
            "chunked total length differs from full read"
        );
        assert_eq!(chunked, full_bytes, "chunked bytes differ from full read");
    }
}

// ---------------------------------------------------------------------------
// 5. mdb_find_pg_row on a real blob pointer (lenient)
// ---------------------------------------------------------------------------

/// After fetching an Employees row, the Photo column's bound OLE descriptor
/// carries a pg_row pointer (for single/multi-page blobs). Resolve it with
/// `mdb_find_pg_row` and assert the returned offset/len lie within the page.
#[test]
fn test_find_pg_row_in_page() {
    unsafe {
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        let table = open_table(mdb, "Employees");
        let pi = col_index(table, "Photo").unwrap();

        mdb_rewind_table(&mut *table);
        let (bufs, _lens) = bind_all(table);
        assert!(mdb_fetch_row(&mut *table) != 0);
        let photo_col = col_at(table, pi);

        let pg_size = (*(*mdb).fmt).pg_size as c_int;

        // The OLE descriptor: int32 at offset 0 = length+flags, int32 at offset 4
        // = pg_row (only meaningful for non-inline blobs).
        let ole_ptr = (*photo_col).bind_ptr as *const u8;
        let ole_desc = std::slice::from_raw_parts(ole_ptr, 8);
        let ole_len = mdb_get_int32(ole_desc, 0) as u32;
        let inline = (ole_len & 0x80000000) != 0;

        if inline {
            // NOTE: inline blob has no separate LVAL page; nothing to resolve.
            eprintln!("Photo blob is inline; skipping pg_row resolution");
        } else {
            let pg_row = mdb_get_int32(ole_desc, 4) as c_int;
            let mut buf: *mut c_void = std::ptr::null_mut();
            let mut off: c_int = 0;
            let mut len: usize = 0;
            let rc = mdb_find_pg_row(&mut *mdb, pg_row, &mut buf, &mut off, &mut len);
            eprintln!(
                "find_pg_row(pg_row={pg_row:#x}) -> rc={rc} off={off} len={len} pg_size={pg_size}"
            );
            assert_eq!(rc, 0, "mdb_find_pg_row failed on a real blob pointer");
            assert!(!buf.is_null(), "find_pg_row returned NULL buffer");
            assert!(
                off >= 0 && off < pg_size,
                "offset {off} out of page [0,{pg_size})"
            );
            assert!(len > 0, "row length should be positive");
            assert!(
                off as usize + len <= pg_size as usize,
                "row [{off}, {}) overruns page size {pg_size}",
                off as usize + len
            );
        }
        free_bufs(&bufs);
        mdb_close(mdb);
    }
}
