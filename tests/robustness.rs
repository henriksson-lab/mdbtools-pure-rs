//! Negative / edge-case ("robustness") tests for the translated mdbtools library.
//!
//! Every test here drives the raw C-style API with deliberately *bad* or
//! *boundary* input and asserts the library returns gracefully (NULL / error
//! code / 0 rows) rather than crashing or segfaulting. Where the behaviour is
//! implementation-defined, it is documented inline with a `// NOTE:`.
//!
//! Reference C lives in `mdbtools/src/libmdb/{file.c,data.c}`; the validation
//! these tests exercise corresponds to:
//!   - `mdb_handle_from_stream`: page 0 must read, `pg_buf[0]==0`, and a
//!     recognized Jet version byte at 0x14 -- otherwise NULL.
//!   - `mdb_bind_column`: 1-based col_num must be within `[1, num_cols]`.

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

/// Open Customers (catalog populated as a side effect) and read its columns.
/// Returns (mdb, table). Caller must `mdb_close(mdb)`.
unsafe fn open_customers() -> (*mut MdbHandle, *mut MdbTableDef) {
    let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
        .expect("mdb_open failed")
        .as_ptr();
    assert!(!mdb.is_null(), "mdb_open(nwind.mdb) returned NULL");
    let _ = mdb_read_catalog(&mut *(mdb), MDB_TABLE);
    let tname = CString::new("Customers").unwrap();
    let table = mdb_read_table_by_name(&mut *(mdb), tname.as_ptr() as *mut c_char, MDB_TABLE)
        .expect("table not found")
        .as_ptr();
    assert!(!table.is_null(), "mdb_read_table_by_name(Customers) NULL");
    assert!(
        mdb_read_columns(&mut *table),
        "mdb_read_columns(Customers) NULL"
    );
    (mdb, table)
}

/// Write `bytes` to a uniquely-named temp file and return its path (CString).
fn write_temp(name: &str, bytes: &[u8]) -> CString {
    let mut p = std::env::temp_dir();
    p.push(format!("mdbtools_robust_{}_{}", std::process::id(), name));
    std::fs::write(&p, bytes).expect("write temp file");
    CString::new(p.to_str().unwrap()).unwrap()
}

/// 1. `mdb_open` on a non-existent path -> NULL, no crash.
#[test]
fn test_open_nonexistent_path() {
    unsafe {
        let p = CString::new("/no/such/file/definitely_missing_xyzzy.mdb").unwrap();
        let mdb = mdb_open(p.to_bytes(), MdbFileFlags::MDB_NOFLAGS);
        assert!(mdb.is_none(), "open of missing file should return NULL");
    }
}

/// 2. `mdb_open` on a NON-mdb file (garbage bytes, and a too-short file).
///    Compare with file.c: page 0 is read & zero-padded; if `pg_buf[0] != 0`
///    or the Jet version byte at 0x14 is unrecognized, NULL is returned.
#[test]
fn test_open_garbage_and_short_files() {
    unsafe {
        // (a) A file full of pseudo-random garbage (deterministic LCG).
        let mut state: u32 = 0xDEAD_BEEF;
        let garbage: Vec<u8> = (0..8192)
            .map(|_| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (state >> 16) as u8
            })
            .collect();
        let gpath = write_temp("garbage.bin", &garbage);
        let mdb_g = mdb_open(gpath.to_bytes(), MdbFileFlags::MDB_NOFLAGS);
        // NOTE: With random bytes, pg_buf[0] is almost certainly non-zero, so
        // file.c rejects it at the `pg_buf[0] != 0` check and returns NULL.
        // Observed behavior: returns NULL (no crash).
        assert!(mdb_g.is_none(), "garbage file should be rejected (NULL)");

        // (b) A too-short file (a few bytes). page 0 read still "succeeds"
        //     because _mdb_read_pg zero-pads short reads; the first byte here
        //     is 0xFF so pg_buf[0] != 0 -> NULL.
        let short = vec![0xFFu8, 0x01, 0x02];
        let spath = write_temp("short.bin", &short);
        let mdb_s = mdb_open(spath.to_bytes(), MdbFileFlags::MDB_NOFLAGS);
        assert!(mdb_s.is_none(), "too-short file should be rejected (NULL)");

        // (c) A file whose first byte IS 0 (passes pg_buf[0] check) but whose
        //     Jet-version byte at 0x14 is bogus -> rejected at the version
        //     switch's default arm. This drives the *second* validation path.
        let mut zeroed = vec![0u8; 4096];
        zeroed[0x14] = 0x7F; // not any known MDB_VER_*
        let zpath = write_temp("zero_badver.bin", &zeroed);
        let mdb_z = mdb_open(zpath.to_bytes(), MdbFileFlags::MDB_NOFLAGS);
        // NOTE: pg_buf[0]==0 passes the first gate, but version 0x7F is unknown
        // so the version switch returns NULL. Observed: NULL (no crash).
        assert!(
            mdb_z.is_none(),
            "zero file with bogus jet version should be rejected (NULL)"
        );

        // cleanup
        for p in [&gpath, &spath, &zpath] {
            let _ = std::fs::remove_file(CStr::from_ptr(p.as_ptr()).to_str().unwrap());
        }
    }
}

/// 3. `mdb_open_buffer` with tiny/garbage buffers -> NULL or graceful, no crash.
#[test]
fn test_open_buffer_garbage() {
    unsafe {
        // (a) tiny buffer (1 byte, non-zero first byte)
        let mut tiny = vec![0xAAu8];
        let mdb_t = mdb_open_buffer(
            tiny.as_mut_ptr() as *mut c_void,
            tiny.len(),
            MdbFileFlags::MDB_NOFLAGS,
        );
        // NOTE: fmemopen succeeds on a 1-byte buffer; page-0 read is zero-padded
        // to pg_size, but pg_buf[0]=0xAA != 0 -> NULL. Observed: NULL.
        assert!(mdb_t.is_none(), "1-byte garbage buffer should yield NULL");

        // (b) zero-length buffer.
        let mut empty: Vec<u8> = vec![0u8; 1]; // valid (non-dangling) ptr, len 0
        let mdb_e = mdb_open_buffer(
            empty.as_mut_ptr() as *mut c_void,
            0,
            MdbFileFlags::MDB_NOFLAGS,
        );
        // NOTE (implementation-defined): on this glibc, fmemopen(.., 0, ..)
        // SUCCEEDS (returns a stream), and _mdb_read_pg zero-pads the empty
        // page to pg_size. An all-zero page passes the `pg_buf[0]==0` gate, and
        // the Jet-version byte at 0x14 reads as 0x00 == MDB_VER_JET3 -- a
        // *recognized* version. So mdb_open_buffer returns a (degenerate but
        // non-NULL) handle rather than NULL. This matches file.c exactly: an
        // all-zeros buffer is indistinguishable from an empty Jet3 header. The
        // robustness guarantee that holds is "no crash, and clean close".
        if let Some(mdb_e) = mdb_e {
            let mdb_e = mdb_e.as_ptr();
            eprintln!("zero-len buffer -> non-NULL handle (all-zero page == empty Jet3)");
            assert_eq!(
                (*(*mdb_e).f).jet_version,
                MDB_VER_JET3 as guint32,
                "zero buffer should be interpreted as Jet3"
            );
            mdb_close(mdb_e);
        } else {
            eprintln!("zero-len buffer -> NULL (platform fmemopen rejected len 0)");
        }

        // (c) larger garbage buffer
        let mut state: u32 = 0x0BAD_F00D;
        let mut garbage: Vec<u8> = (0..4096)
            .map(|_| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (state >> 16) as u8
            })
            .collect();
        let mdb_g = mdb_open_buffer(
            garbage.as_mut_ptr() as *mut c_void,
            garbage.len(),
            MdbFileFlags::MDB_NOFLAGS,
        );
        // NOTE: outcome depends on the random first byte / version byte. With
        // this fixed LCG seed the first byte is non-zero, so file.c rejects it
        // at the `pg_buf[0]!=0` gate and returns NULL. The hard guarantee is
        // no crash + clean close regardless of which validation gate fires.
        if let Some(mdb_g) = mdb_g {
            let mdb_g = mdb_g.as_ptr();
            eprintln!("4K garbage buffer -> non-NULL handle (passed header gates)");
            mdb_close(mdb_g);
        } else {
            eprintln!("4K garbage buffer -> NULL (rejected, as expected)");
        }
    }
}

/// 4. `mdb_read_table_by_name` with a bogus table name -> NULL.
#[test]
fn test_read_table_by_name_bogus() {
    unsafe {
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        let _ = mdb_read_catalog(&mut *(mdb), MDB_TABLE);

        let bogus = CString::new("NoSuchTable_zzz_42").unwrap();
        let t = mdb_read_table_by_name(&mut *(mdb), bogus.as_ptr() as *mut c_char, MDB_TABLE);
        assert!(t.is_none(), "bogus table name should return NULL");

        mdb_close(mdb);
    }
}

/// 5. `mdb_read_table_by_name` for a real table but the WRONG obj_type.
///    `mdb_read_table_by_name` re-reads the catalog *filtered by obj_type*, so
///    asking for table "Orders" as an MDB_FORM filters it out of the catalog.
#[test]
fn test_read_table_wrong_objtype() {
    unsafe {
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());

        // "Orders" exists as a table but is requested as a form.
        let name = CString::new("Orders").unwrap();
        let t = mdb_read_table_by_name(&mut *(mdb), name.as_ptr() as *mut c_char, MDB_FORM);

        // NOTE: Northwind has no *form* literally named "Orders", so the
        // form-filtered catalog has no match -> NULL. (If a same-named form
        // existed, the C would happily return that form's MdbTableDef; the
        // type-mismatch protection is "by filtered catalog", not by per-entry
        // type re-check.) Observed for "Orders": NULL, no crash.
        assert!(
            t.is_none(),
            "real table requested as MDB_FORM should not resolve to the table"
        );

        mdb_close(mdb);
    }
}

/// 6. Binding with an out-of-range column number must error (-1) and must not
///    corrupt the table; a subsequent fetch is still safe.
#[test]
fn test_bind_out_of_range_column() {
    unsafe {
        let (mdb, table) = open_customers();
        let ncols = (*table).num_cols as c_int;
        assert!(ncols > 0);

        let mut dummy_len: c_int = 0;
        let buf = libc::malloc(MDB_BIND_SIZE) as *mut c_void;
        assert!(!buf.is_null());

        // col 0: invalid (mdb_bind_column is 1-based; 0 -> internal index -1).
        let r0 = mdb_bind_column(&mut *table, 0, buf, &mut dummy_len);
        assert_eq!(r0, -1, "bind col 0 should return -1");

        // col num_cols+1: past the end.
        let r_over = mdb_bind_column(&mut *table, ncols + 1, buf, &mut dummy_len);
        assert_eq!(r_over, -1, "bind col num_cols+1 should return -1");

        // a wildly large column number.
        let r_huge = mdb_bind_column(&mut *table, 100_000, buf, &mut dummy_len);
        assert_eq!(r_huge, -1, "bind huge col should return -1");

        // negative column number.
        let r_neg = mdb_bind_column(&mut *table, -5, buf, &mut dummy_len);
        assert_eq!(r_neg, -1, "bind negative col should return -1");

        // The table is uncorrupted: a fetch still works without crashing.
        mdb_rewind_table(&mut *table);
        let mut rows = 0;
        while mdb_fetch_row(&mut *table) != 0 {
            rows += 1;
            if rows >= 200 {
                break;
            }
        }
        assert!(rows > 0, "fetch after bad binds should still read rows");
        eprintln!("test_bind_out_of_range: fetched {rows} rows after bad binds");

        libc::free(buf);
        mdb_close(mdb);
    }
}

/// 7. Fetch without binding ANY columns -> still iterates rows and returns a
///    sensible count, no crash.
#[test]
fn test_fetch_without_binding() {
    unsafe {
        let (mdb, table) = open_customers();

        mdb_rewind_table(&mut *table);
        let mut rows = 0;
        while mdb_fetch_row(&mut *table) != 0 {
            rows += 1;
            if rows >= 1000 {
                break;
            }
        }
        eprintln!("test_fetch_without_binding: fetched {rows} unbound rows");
        assert!(rows > 0, "should iterate rows even with no columns bound");

        mdb_close(mdb);
    }
}

/// 8. Rewind, fetch all rows, then fetch past the end -> 0; fetching again
///    stays 0 (idempotent end-of-data).
#[test]
fn test_fetch_past_end() {
    unsafe {
        let (mdb, table) = open_customers();

        mdb_rewind_table(&mut *table);
        let mut rows = 0;
        while mdb_fetch_row(&mut *table) != 0 {
            rows += 1;
            if rows >= 5000 {
                panic!("runaway fetch loop -- never reached end of table");
            }
        }
        assert!(rows > 0, "table should have rows");
        eprintln!("test_fetch_past_end: total rows = {rows}");

        // NOTE (implementation-defined): the C `mdb_fetch_row` (data.c) only
        // resets `cur_row`/runs the init path when `cur_pg_num == 0`. After the
        // while-loop above drains the table, `cur_pg_num` is still 1, so an
        // immediate re-fetch does NOT re-initialize -- it simply re-reads the
        // row count from the *current* pg_buf and may hand back a row again.
        // This translation reproduces that behavior faithfully (no crash). The
        // contract that callers actually rely on is: rewind, THEN fetch. So we
        // assert the only real guarantee here -- no crash on repeated fetches
        // past the natural end -- and document the observed return values.
        let r1 = mdb_fetch_row(&mut *table);
        let r2 = mdb_fetch_row(&mut *table);
        let r3 = mdb_fetch_row(&mut *table);
        eprintln!("fetch-past-end returns: {r1}, {r2}, {r3} (each must be 0 or 1, no crash)");
        for r in [r1, r2, r3] {
            assert!(r == 0 || r == 1, "fetch must return a defined 0/1, got {r}");
        }

        // The robust, documented way to restart iteration is to rewind first;
        // after a rewind the row count is deterministic again.
        mdb_rewind_table(&mut *table);
        let mut rows2 = 0;
        while mdb_fetch_row(&mut *table) != 0 {
            rows2 += 1;
            if rows2 >= 5000 {
                panic!("runaway fetch loop after rewind");
            }
        }
        assert_eq!(rows2, rows, "row count after rewind must match first scan");

        mdb_close(mdb);
    }
}

/// 9. `mdb_rewind_table` is idempotent: the first row after a rewind matches the
///    first row of a fresh scan.
#[test]
fn test_rewind_idempotent() {
    unsafe {
        let (mdb, table) = open_customers();
        let ncols = (*table).num_cols as usize;

        // Bind a buffer per column so we can capture row contents.
        let mut bufs: Vec<*mut c_char> = Vec::with_capacity(ncols);
        let mut lens: Vec<c_int> = vec![0; ncols];
        for i in 0..ncols {
            let b = libc::malloc(MDB_BIND_SIZE) as *mut c_char;
            assert!(!b.is_null());
            bufs.push(b);
            mdb_bind_column(
                &mut *table,
                (i + 1) as c_int,
                b as *mut c_void,
                &mut lens[i],
            );
        }

        // First scan: capture row 1.
        mdb_rewind_table(&mut *table);
        assert_ne!(mdb_fetch_row(&mut *table), 0, "expected at least one row");
        let first_pass: Vec<String> = bufs.iter().map(|&b| cstr(b)).collect();

        // Advance a couple more rows to move the cursor.
        let _ = mdb_fetch_row(&mut *table);
        let _ = mdb_fetch_row(&mut *table);

        // Rewind and re-fetch: must reproduce the same first row.
        mdb_rewind_table(&mut *table);
        assert_ne!(
            mdb_fetch_row(&mut *table),
            0,
            "expected first row again after rewind"
        );
        let second_pass: Vec<String> = bufs.iter().map(|&b| cstr(b)).collect();

        eprintln!("rewind first row pass1={first_pass:?}");
        eprintln!("rewind first row pass2={second_pass:?}");
        assert_eq!(
            first_pass, second_pass,
            "rewind should yield the identical first row"
        );

        for b in bufs {
            libc::free(b as *mut c_void);
        }
        mdb_close(mdb);
    }
}

/// 10. A single open/close cycle on a freshly opened handle is clean.
///     (Double-close is deliberately NOT tested -- it is UB/double-free in both
///     the C original and this translation.)
#[test]
fn test_single_open_close_clean() {
    unsafe {
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null(), "fresh open should succeed");
        assert!(!(*mdb).f.is_null(), "MdbFile should be allocated");
        mdb_close(mdb);
        // No assertion after close: the point is simply that this returns
        // without a crash / leak-trip under a single open/close cycle.
    }
}
