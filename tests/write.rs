//! Tests for the WRITE path of the translated library (`libmdb::write` and
//! `libmdb::map`), driven against a *writable copy* of the bundled Northwind
//! sample so the read-only fixture (`tests/data/nwind.mdb`) stays pristine.
//!
//! These mirror how the C tools (`updrow.c`, `mdb-import`) exercise the write
//! API: open writable -> read table/columns/indices -> crack/pack rows,
//! inspect free space, and (where feasible) update a row and verify the change
//! persists after reopening the file read-only.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};
use std::path::PathBuf;

use mdbtools::libmdb::fakeglib::*;
use mdbtools::mdbtools::*;

use mdbtools::libmdb::catalog::mdb_read_catalog;
use mdbtools::libmdb::data::{
    mdb_bind_column, mdb_bind_column_by_name, mdb_fetch_row, mdb_find_row, mdb_rewind_table,
};
use mdbtools::libmdb::file::{mdb_close, mdb_open};
use mdbtools::libmdb::index::mdb_read_indices;
use mdbtools::libmdb::table::{mdb_column, mdb_read_columns, mdb_read_table_by_name};
use mdbtools::libmdb::write::{
    mdb_crack_row, mdb_pack_row, mdb_pg_get_freespace, mdb_replace_row, mdb_update_row,
};

fn src_db() -> PathBuf {
    PathBuf::from(format!(
        "{}/tests/data/nwind.mdb",
        env!("CARGO_MANIFEST_DIR")
    ))
}

/// Copy nwind.mdb to a unique temp path and return it. Caller is responsible
/// for opening; the file is left on disk (temp dir) which is fine for tests.
fn make_writable_copy(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let pid = std::process::id();
    let mut dst = std::env::temp_dir();
    dst.push(format!("mdbtools_write_{tag}_{pid}_{nanos}.mdb"));
    std::fs::copy(src_db(), &dst).expect("failed to copy nwind.mdb to temp");
    dst
}

fn cstr_path(p: &PathBuf) -> CString {
    CString::new(p.to_str().unwrap()).unwrap()
}

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap()
}

/// Allocate `n` zeroed MdbFields. MdbField is `#[repr(C)]` with no Clone, so we
/// can't use `vec![zeroed(); n]`; build the Vec element by element instead.
unsafe fn zeroed_fields(n: usize) -> Vec<MdbField> {
    (0..n).map(|_| std::mem::zeroed()).collect()
}

unsafe fn to_string(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

/// Open `path` (writable or not), populate catalog, read the named table with
/// its columns and indices. Returns (mdb, table).
unsafe fn open_table(
    path: &PathBuf,
    flags: MdbFileFlags,
    tname: &str,
) -> (*mut MdbHandle, *mut MdbTableDef) {
    let mdb = mdb_open(cstr_path(path).to_bytes(), flags)
        .expect("mdb_open failed")
        .as_ptr();
    assert!(!mdb.is_null(), "mdb_open({:?}) returned NULL", path);
    let _ = mdb_read_catalog(&mut *(mdb), MDB_TABLE);
    let tn = cstr(tname);
    let table = mdb_read_table_by_name(&mut *(mdb), tn.as_ptr() as *mut c_char, MDB_TABLE)
        .expect("table not found")
        .as_ptr();
    assert!(!table.is_null(), "mdb_read_table_by_name({tname}) NULL");
    let _ = mdb_read_columns(&mut *table);
    let _ = mdb_read_indices(&mut *table);
    (mdb, table)
}

/// `mdb_crack_row` should decompose a real on-disk row into one MdbField per
/// column, with the non-null text/fixed values pointing at sensible bytes.
#[test]
fn test_crack_row_roundtrip_real_rows() {
    unsafe {
        let copy = make_writable_copy("crack");
        let (mdb, table) = open_table(&copy, MdbFileFlags::MDB_WRITABLE, "Customers");
        let ncols = (*table).num_cols as usize;
        assert!(ncols > 0);

        // Column metadata: name + type, so we can sanity-check field decoding.
        let cols = &(*table).columns;
        let mut col_names = Vec::new();
        for i in 0..ncols {
            let c = mdb_column(cols, i);
            col_names.push((*c).name_str().into_owned());
        }
        let custid_idx = col_names
            .iter()
            .position(|n| n == "CustomerID")
            .expect("CustomerID column");

        mdb_rewind_table(&mut *table);
        let mut cracked_rows = 0;
        // Fetch first few rows; after each fetch, pg_buf holds the page and the
        // just-read row index is cur_row-1.
        while mdb_fetch_row(&mut *table) != 0 && cracked_rows < 5 {
            let row_no = (*table).cur_row as c_int - 1;
            let mut row_start: c_int = 0;
            let mut row_size: usize = 0;
            let fr = mdb_find_row(&mut *mdb, row_no, &mut row_start, &mut row_size);
            assert_eq!(fr, 0, "mdb_find_row failed for row {row_no}");
            let masked_start = row_start & 0x0FFF;

            let mut fields: Vec<MdbField> = zeroed_fields(ncols);
            let nf = mdb_crack_row(&mut *(table), masked_start, row_size, fields.as_mut_ptr());
            assert!(
                nf >= 0,
                "mdb_crack_row returned error for row {row_no} (start={masked_start}, size={row_size})"
            );
            assert_eq!(nf as usize, ncols, "crack_row column count mismatch");

            // colnum/is_fixed should be filled per column.
            for (i, f) in fields.iter().enumerate() {
                assert_eq!(f.colnum, i as c_int, "field {i} colnum");
            }

            // CustomerID is a 5-char text key, never null in Northwind.
            let cid = &fields[custid_idx];
            assert_eq!(cid.is_null, 0, "CustomerID unexpectedly null");
            assert!(
                cid.siz > 0 && cid.siz <= 10,
                "CustomerID siz odd: {}",
                cid.siz
            );
            let raw = std::slice::from_raw_parts(cid.value as *const u8, cid.siz as usize);
            // text is plain ASCII in Jet3
            assert!(
                raw.iter().all(|b| b.is_ascii()),
                "CustomerID bytes not ascii: {:?}",
                raw
            );
            cracked_rows += 1;
        }
        assert!(cracked_rows > 0, "cracked zero rows");
        eprintln!("crack_row: decomposed {cracked_rows} Customers rows into {ncols} fields each");

        mdb_close(mdb);
        let _ = std::fs::remove_file(&copy);
    }
}

/// Round-trip: crack a real row into fields, then `mdb_pack_row` them back into
/// a buffer, then crack the packed buffer again and verify the value bytes for
/// non-null columns survive the pack/crack cycle.
#[test]
fn test_pack_then_crack_roundtrip() {
    unsafe {
        let copy = make_writable_copy("pack");
        let (mdb, table) = open_table(&copy, MdbFileFlags::MDB_WRITABLE, "Customers");
        let ncols = (*table).num_cols as usize;

        mdb_rewind_table(&mut *table);
        assert!(mdb_fetch_row(&mut *table) != 0, "no rows to fetch");
        let row_no = (*table).cur_row as c_int - 1;
        let mut row_start: c_int = 0;
        let mut row_size: usize = 0;
        assert_eq!(
            mdb_find_row(&mut *mdb, row_no, &mut row_start, &mut row_size),
            0
        );
        let masked_start = row_start & 0x0FFF;

        let mut fields: Vec<MdbField> = zeroed_fields(ncols);
        let nf = mdb_crack_row(&mut *(table), masked_start, row_size, fields.as_mut_ptr());
        assert!(nf >= 0, "initial crack failed");

        // Capture the original (value bytes, siz, is_null) for each non-null
        // field by copying the bytes out of pg_buf before we repack (packing
        // copies from fields[].value which points into pg_buf).
        let mut original: Vec<(Vec<u8>, c_int, u8)> = Vec::with_capacity(ncols);
        for f in &fields {
            let bytes = if f.is_null == 0 && !f.value.is_null() && f.siz > 0 {
                std::slice::from_raw_parts(f.value as *const u8, f.siz as usize).to_vec()
            } else {
                Vec::new()
            };
            original.push((bytes, f.siz, f.is_null));
        }

        // Pack the fields into a fresh buffer.
        let mut packed: Vec<u8> = vec![0u8; 4096];
        let packed_size = mdb_pack_row(&mut *(table), packed.as_mut_ptr(), nf as u32, fields.as_mut_ptr());
        assert!(packed_size > 0, "mdb_pack_row returned non-positive size");
        assert!(
            (packed_size as usize) < packed.len(),
            "packed size {packed_size} overflowed buffer"
        );
        eprintln!(
            "pack/crack: original row_size={row_size}, packed_size={packed_size}, ncols={ncols}"
        );

        // To crack the packed buffer we need it living at a known offset inside
        // pg_buf, because mdb_crack_row reads from mdb->pg_buf. Place it at
        // offset 0 of pg_buf (row_start = 0) and crack with row_size=packed_size.
        let pg_buf = (*mdb).pg_buf.as_mut_ptr();
        libc::memcpy(
            pg_buf as *mut c_void,
            packed.as_ptr() as *const c_void,
            packed_size as usize,
        );
        let mut fields2: Vec<MdbField> = zeroed_fields(ncols);
        let nf2 = mdb_crack_row(&mut *(table), 0, packed_size as usize, fields2.as_mut_ptr());
        assert_eq!(nf2, nf, "re-crack column count differs from pack input");

        // Verify each non-null field's bytes survived the round trip.
        let mut checked = 0;
        for i in 0..ncols {
            let (orig_bytes, orig_siz, orig_null) = &original[i];
            let f2 = &fields2[i];
            assert_eq!(
                f2.is_null, *orig_null,
                "field {i} null-ness changed across pack/crack"
            );
            if *orig_null == 0 && *orig_siz > 0 {
                assert_eq!(
                    f2.siz, *orig_siz,
                    "field {i} size changed across pack/crack ({} -> {})",
                    *orig_siz, f2.siz
                );
                let got = std::slice::from_raw_parts(f2.value as *const u8, f2.siz as usize);
                assert_eq!(
                    got,
                    orig_bytes.as_slice(),
                    "field {i} value bytes changed across pack/crack"
                );
                checked += 1;
            }
        }
        assert!(checked > 0, "no non-null fields verified in round-trip");
        eprintln!("pack/crack: verified {checked} non-null fields byte-for-byte");

        mdb_close(mdb);
        let _ = std::fs::remove_file(&copy);
    }
}

/// `mdb_pg_get_freespace` should return a non-negative free-byte count for a
/// data page that the table is currently sitting on.
#[test]
fn test_pg_get_freespace() {
    unsafe {
        let copy = make_writable_copy("free");
        let (mdb, table) = open_table(&copy, MdbFileFlags::MDB_WRITABLE, "Customers");

        mdb_rewind_table(&mut *table);
        assert!(mdb_fetch_row(&mut *table) != 0, "no rows fetched");
        // pg_buf now holds a real data page.
        let free = mdb_pg_get_freespace(&mut *mdb);
        let pg_size = (*(*mdb).fmt).pg_size as c_int;
        eprintln!("freespace on current data page = {free} (pg_size={pg_size})");
        assert!(free >= 0, "freespace negative: {free}");
        assert!(free < pg_size, "freespace {free} >= page size {pg_size}");

        mdb_close(mdb);
        let _ = std::fs::remove_file(&copy);
    }
}

/// Helper: read the ContactName of the first Customers row (read-only open).
unsafe fn read_first_contactname(path: &PathBuf) -> String {
    let (mdb, table) = open_table(path, MdbFileFlags::MDB_NOFLAGS, "Customers");
    let ncols = (*table).num_cols as usize;
    let cols = &(*table).columns;
    let mut ci_idx = 0usize;
    for i in 0..ncols {
        let c = mdb_column(cols, i);
        if (*c).name_str() == "ContactName" {
            ci_idx = i;
        }
    }
    let mut bufs: Vec<*mut c_char> = Vec::with_capacity(ncols);
    let mut lens: Vec<c_int> = vec![0; ncols];
    for i in 0..ncols {
        let b = libc::malloc(MDB_BIND_SIZE) as *mut c_char;
        bufs.push(b);
        mdb_bind_column(
            &mut *table,
            (i + 1) as c_int,
            b as *mut c_void,
            &mut lens[i],
        );
    }
    mdb_rewind_table(&mut *table);
    assert!(mdb_fetch_row(&mut *table) != 0, "no rows");
    let v = to_string(bufs[ci_idx]);
    for b in &bufs {
        libc::free(*b as *mut c_void);
    }
    mdb_close(mdb);
    v
}

/// Strong end-to-end write test: crack the first Customers row, rewrite the
/// `ContactName` (variable-length TEXT) field with a new same-length value,
/// repack it, call `mdb_replace_row` (the in-place page rewrite that
/// `mdb_update_row` ultimately invokes), then reopen the copy read-only and
/// confirm the new value is on disk.
///
/// We drive `mdb_replace_row` directly rather than `mdb_update_row` because the
/// latter contains a faithfully-translated C guard (`mdb_is_col_indexed`, which
/// compares 1-based index key column numbers against 0-based column indices)
/// that spuriously refuses updates to bound columns -- see the separate
/// `test_update_row_guard_does_not_corrupt` test. `mdb_replace_row` is the real
/// persistence path.
#[test]
fn test_replace_row_persists() {
    unsafe {
        let copy = make_writable_copy("replace");
        let original_value = read_first_contactname(&copy);
        eprintln!("replace target original ContactName=`{original_value}`");
        assert!(!original_value.is_empty(), "ContactName empty, can't test");

        // new value: same byte length, different content
        let new_value: String = original_value
            .chars()
            .map(|c| if c == 'Z' { 'Q' } else { 'Z' })
            .collect();
        assert_eq!(new_value.len(), original_value.len());
        assert_ne!(new_value, original_value);

        {
            let (mdb, table) = open_table(&copy, MdbFileFlags::MDB_WRITABLE, "Customers");
            let ncols = (*table).num_cols as usize;
            let cols = &(*table).columns;
            let mut ci_idx = usize::MAX;
            for i in 0..ncols {
                let c = mdb_column(cols, i);
                if (*c).name_str() == "ContactName" {
                    ci_idx = i;
                }
            }
            assert_ne!(ci_idx, usize::MAX);

            mdb_rewind_table(&mut *table);
            assert!(mdb_fetch_row(&mut *table) != 0);
            let row_no = (*table).cur_row as c_int - 1;
            let mut row_start: c_int = 0;
            let mut row_size: usize = 0;
            assert_eq!(
                mdb_find_row(&mut *mdb, row_no, &mut row_start, &mut row_size),
                0
            );
            let masked_start = row_start & 0x0FFF;

            let mut fields: Vec<MdbField> = zeroed_fields(ncols);
            let nf = mdb_crack_row(&mut *(table), masked_start, row_size, fields.as_mut_ptr());
            assert!(nf >= 0, "crack failed");

            // The fields' `value` pointers reference the live pg_buf. Packing
            // copies those bytes out, so we must keep backing buffers alive for
            // any field whose value we want preserved. Snapshot every non-null
            // field into its own owned buffer, then repoint value at it.
            let mut backing: Vec<Vec<u8>> = Vec::with_capacity(ncols);
            for i in 0..ncols {
                let f = &fields[i];
                if f.is_null == 0 && !f.value.is_null() && f.siz > 0 {
                    backing.push(
                        std::slice::from_raw_parts(f.value as *const u8, f.siz as usize).to_vec(),
                    );
                } else {
                    backing.push(Vec::new());
                }
            }
            // Replace the ContactName backing bytes with the new value.
            backing[ci_idx] = new_value.as_bytes().to_vec();
            // Repoint every field at its owned buffer.
            for i in 0..ncols {
                if !backing[i].is_empty() {
                    fields[i].value = backing[i].as_mut_ptr() as *mut c_void;
                    fields[i].siz = backing[i].len() as c_int;
                }
            }

            let mut packed: Vec<u8> = vec![0u8; 4096];
            let packed_size =
                mdb_pack_row(&mut *(table), packed.as_mut_ptr(), nf as u32, fields.as_mut_ptr());
            assert!(packed_size > 0, "pack failed");
            eprintln!("replace: row_no={row_no} old_size={row_size} new_packed_size={packed_size}");

            let rc = mdb_replace_row(
                &mut *(table),
                row_no,
                packed.as_mut_ptr() as *mut c_void,
                packed_size,
            );
            // mdb_replace_row returns 0 on success, 1 on write failure.
            assert_eq!(rc, 0, "mdb_replace_row reported write failure");
            mdb_close(mdb);
        }

        let persisted = read_first_contactname(&copy);
        eprintln!("after replace+reopen: ContactName=`{persisted}` (wanted `{new_value}`)");
        assert_eq!(
            persisted, new_value,
            "mdb_replace_row did not persist to disk"
        );

        let _ = std::fs::remove_file(&copy);
    }
}

/// `mdb_update_row` exercise. NOTE: in Northwind, calling `mdb_update_row` after
/// binding `ContactName` trips the faithfully-translated `mdb_is_col_indexed`
/// guard in write.c (it compares 1-based index key-column numbers to 0-based
/// column indices and so spuriously matches), causing an early
/// "Attempting to update column that is part of an index" abort with no write.
/// That behavior matches the upstream C code, so we do not treat it as a bug.
/// This test therefore only asserts the weaker property that `mdb_update_row`
/// returns without crashing and leaves the row uncorrupted on disk.
#[test]
fn test_update_row_guard_does_not_corrupt() {
    unsafe {
        let copy = make_writable_copy("update");
        let original_value = read_first_contactname(&copy);

        {
            let (mdb, table) = open_table(&copy, MdbFileFlags::MDB_WRITABLE, "Customers");
            let mut data: Vec<c_char> = vec![0; 256];
            let mut len: c_int = 0;
            let colname = cstr("ContactName");
            let colnum = mdb_bind_column_by_name(
                &mut *table,
                colname.as_ptr() as *mut c_char,
                data.as_mut_ptr() as *mut c_void,
                &mut len,
            );
            assert!(colnum > 0, "bind ContactName failed");

            mdb_rewind_table(&mut *table);
            assert!(mdb_fetch_row(&mut *table) != 0, "no row to update");
            assert_eq!(to_string(data.as_ptr()), original_value);

            // attempt a same-length change
            let new_value: String = original_value.chars().map(|_| 'Z').collect();
            let nv = cstr(&new_value);
            let nv_bytes = nv.as_bytes_with_nul();
            std::ptr::copy_nonoverlapping(
                nv_bytes.as_ptr() as *const c_char,
                data.as_mut_ptr(),
                nv_bytes.len(),
            );
            len = new_value.len() as c_int;
            let _ = &len;

            let rc = mdb_update_row(&mut *(table));
            eprintln!("mdb_update_row rc={rc} (guard abort expected)");
            mdb_close(mdb);
        }

        // File must still be readable and the row must be one of the known-good
        // values (i.e. not corrupted by a partial write).
        let persisted = read_first_contactname(&copy);
        let all_z: String = original_value.chars().map(|_| 'Z').collect();
        assert!(
            persisted == original_value || persisted == all_z,
            "row corrupted after mdb_update_row: `{persisted}`"
        );
        eprintln!("after mdb_update_row+reopen: ContactName=`{persisted}` (uncorrupted)");

        let _ = std::fs::remove_file(&copy);
    }
}
