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
use std::path::{Path, PathBuf};

use mdbtools::libmdb::fakeglib::*;
use mdbtools::mdbtools::*;

use mdbtools::libmdb::catalog::mdb_read_catalog;
use mdbtools::libmdb::data::{
    mdb_bind_column, mdb_bind_column_by_name, mdb_col_bound_ptr, mdb_fetch_row, mdb_find_row,
    mdb_rewind_table,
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

fn cstr_path(p: &Path) -> CString {
    CString::new(p.to_str().unwrap()).unwrap()
}

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap()
}

/// Allocate `n` default (empty) MdbFields. `MdbField` owns heap (`MdbValue`),
/// so it must be default-constructed, never `mem::zeroed`.
fn zeroed_fields(n: usize) -> Vec<MdbField> {
    (0..n).map(|_| MdbField::default()).collect()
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
    path: &Path,
    flags: MdbFileFlags,
    tname: &str,
) -> (Box<MdbHandle>, Box<MdbTableDef>) {
    let mut mdb = mdb_open(cstr_path(path).to_bytes(), flags).expect("mdb_open failed");
    let _ = mdb_read_catalog(&mut (mdb), MDB_TABLE);
    let tn = cstr(tname);
    let mut table =
        mdb_read_table_by_name(&mut (mdb), tn.to_bytes(), MDB_TABLE).expect("table not found");
    let _ = mdb_read_columns(&mut mdb, &mut table);
    let _ = mdb_read_indices(&mut mdb, &mut table);
    (mdb, table)
}

/// `mdb_crack_row` should decompose a real on-disk row into one MdbField per
/// column, with the non-null text/fixed values pointing at sensible bytes.
#[test]
fn test_crack_row_roundtrip_real_rows() {
    unsafe {
        let copy = make_writable_copy("crack");
        let (mut mdb, mut table) = open_table(&copy, MdbFileFlags::MDB_WRITABLE, "Customers");
        let ncols = table.num_cols as usize;
        assert!(ncols > 0);

        // Column metadata: name + type, so we can sanity-check field decoding.
        let cols = &table.columns;
        let mut col_names = Vec::new();
        for i in 0..ncols {
            let c = mdb_column(cols, i);
            col_names.push((*c).name_str().into_owned());
        }
        let custid_idx = col_names
            .iter()
            .position(|n| n == "CustomerID")
            .expect("CustomerID column");

        mdb_rewind_table(&mut table);
        let mut cracked_rows = 0;
        // Fetch first few rows; after each fetch, pg_buf holds the page and the
        // just-read row index is cur_row-1.
        while mdb_fetch_row(&mut mdb, &mut table) != 0 && cracked_rows < 5 {
            let row_no = table.cur_row as c_int - 1;
            let mut row_start: c_int = 0;
            let mut row_size: usize = 0;
            let fr = mdb_find_row(&mut mdb, row_no, &mut row_start, &mut row_size);
            assert_eq!(fr, 0, "mdb_find_row failed for row {row_no}");
            let masked_start = row_start & 0x0FFF;

            let mut fields: Vec<MdbField> = zeroed_fields(ncols);
            let nf = mdb_crack_row(&mut mdb, &mut (table), masked_start, row_size, &mut fields);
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
            let raw = cid.value.as_bytes();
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
        let (mut mdb, mut table) = open_table(&copy, MdbFileFlags::MDB_WRITABLE, "Customers");
        let ncols = table.num_cols as usize;

        mdb_rewind_table(&mut table);
        assert!(mdb_fetch_row(&mut mdb, &mut table) != 0, "no rows to fetch");
        let row_no = table.cur_row as c_int - 1;
        let mut row_start: c_int = 0;
        let mut row_size: usize = 0;
        assert_eq!(
            mdb_find_row(&mut mdb, row_no, &mut row_start, &mut row_size),
            0
        );
        let masked_start = row_start & 0x0FFF;

        let mut fields: Vec<MdbField> = zeroed_fields(ncols);
        let nf = mdb_crack_row(&mut mdb, &mut (table), masked_start, row_size, &mut fields);
        assert!(nf >= 0, "initial crack failed");

        // Capture the original (typed value, siz, is_null) for each field.
        // mdb_crack_row now decodes into an owned MdbValue, so cloning is enough
        // (no need to copy bytes out of pg_buf before it is overwritten).
        let mut original: Vec<(MdbValue, c_int, u8)> = Vec::with_capacity(ncols);
        for f in &fields {
            original.push((f.value.clone(), f.siz, f.is_null));
        }

        // Pack the fields into a fresh buffer.
        let mut packed: Vec<u8> = vec![0u8; 4096];
        let packed_size = mdb_pack_row(&mut mdb, &mut (table), &mut packed, nf as u32, &fields);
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
        let pg_buf = mdb.pg_buf.as_mut_ptr();
        libc::memcpy(
            pg_buf as *mut c_void,
            packed.as_ptr() as *const c_void,
            packed_size as usize,
        );
        let mut fields2: Vec<MdbField> = zeroed_fields(ncols);
        let nf2 = mdb_crack_row(
            &mut mdb,
            &mut (table),
            0,
            packed_size as usize,
            &mut fields2,
        );
        assert_eq!(nf2, nf, "re-crack column count differs from pack input");

        // Verify each non-null field's bytes survived the round trip.
        let mut checked = 0;
        for i in 0..ncols {
            let (orig_val, orig_siz, orig_null) = &original[i];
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
                assert_eq!(
                    &f2.value, orig_val,
                    "field {i} value changed across pack/crack"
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
        let (mut mdb, mut table) = open_table(&copy, MdbFileFlags::MDB_WRITABLE, "Customers");

        mdb_rewind_table(&mut table);
        assert!(mdb_fetch_row(&mut mdb, &mut table) != 0, "no rows fetched");
        // pg_buf now holds a real data page.
        let free = mdb_pg_get_freespace(&mut mdb);
        let pg_size = mdb.fmt.pg_size as c_int;
        eprintln!("freespace on current data page = {free} (pg_size={pg_size})");
        assert!(free >= 0, "freespace negative: {free}");
        assert!(free < pg_size, "freespace {free} >= page size {pg_size}");

        mdb_close(mdb);
        let _ = std::fs::remove_file(&copy);
    }
}

/// Helper: read the ContactName of the first Customers row (read-only open).
unsafe fn read_first_contactname(path: &Path) -> String {
    let (mut mdb, mut table) = open_table(path, MdbFileFlags::MDB_NOFLAGS, "Customers");
    let ncols = table.num_cols as usize;
    let cols = &table.columns;
    let mut ci_idx = 0usize;
    for i in 0..ncols {
        let c = mdb_column(cols, i);
        if (*c).name_str() == "ContactName" {
            ci_idx = i;
        }
    }
    for i in 0..ncols {
        mdb_bind_column(&mut table, (i + 1) as c_int, MDB_BIND_SIZE);
    }
    mdb_rewind_table(&mut table);
    assert!(mdb_fetch_row(&mut mdb, &mut table) != 0, "no rows");
    let v = to_string(mdb_col_bound_ptr(&*mdb_column(&table.columns, ci_idx)));
    mdb_close(mdb);
    v
}

/// Strong end-to-end write test: crack the first Customers row, rewrite the
/// `ContactName` (variable-length TEXT) field with a new same-length value,
/// repack it, call `mdb_replace_row` (the in-place page rewrite that
/// `mdb_update_row` ultimately invokes), then reopen the copy read-only and
/// confirm the new value is on disk.
///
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
            let (mut mdb, mut table) = open_table(&copy, MdbFileFlags::MDB_WRITABLE, "Customers");
            let ncols = table.num_cols as usize;
            let cols = &table.columns;
            let mut ci_idx = usize::MAX;
            for i in 0..ncols {
                let c = mdb_column(cols, i);
                if (*c).name_str() == "ContactName" {
                    ci_idx = i;
                }
            }
            assert_ne!(ci_idx, usize::MAX);

            mdb_rewind_table(&mut table);
            assert!(mdb_fetch_row(&mut mdb, &mut table) != 0);
            let row_no = table.cur_row as c_int - 1;
            let mut row_start: c_int = 0;
            let mut row_size: usize = 0;
            assert_eq!(
                mdb_find_row(&mut mdb, row_no, &mut row_start, &mut row_size),
                0
            );
            let masked_start = row_start & 0x0FFF;

            let mut fields: Vec<MdbField> = zeroed_fields(ncols);
            let nf = mdb_crack_row(&mut mdb, &mut (table), masked_start, row_size, &mut fields);
            assert!(nf >= 0, "crack failed");

            // Each field now owns its decoded MdbValue, so the other columns
            // round-trip through pack untouched. Just override ContactName (a
            // text column) with the new value.
            fields[ci_idx].value = MdbValue::Text(new_value.as_bytes().to_vec());
            fields[ci_idx].siz = new_value.len() as c_int;

            let mut packed: Vec<u8> = vec![0u8; 4096];
            let packed_size = mdb_pack_row(&mut mdb, &mut (table), &mut packed, nf as u32, &fields);
            assert!(packed_size > 0, "pack failed");
            eprintln!("replace: row_no={row_no} old_size={row_size} new_packed_size={packed_size}");

            let rc = mdb_replace_row(
                &mut mdb,
                &mut (table),
                row_no,
                &packed[..packed_size as usize],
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

#[test]
fn test_update_row_guard() {
    let path = make_writable_copy("update");
    let expected = "Z".repeat(unsafe { read_first_contactname(&path) }.len());
    for (name, value, rc) in [
        ("CustomerID", "AAAAA", 0),
        ("ContactName", expected.as_str(), 1),
    ] {
        let (mut db, mut table) =
            unsafe { open_table(&path, MdbFileFlags::MDB_WRITABLE, "Customers") };
        let n = mdb_bind_column_by_name(&mut table, name.as_bytes(), 256);
        assert!(n > 0);
        mdb_rewind_table(&mut table);
        assert_ne!(mdb_fetch_row(&mut db, &mut table), 0);
        let col = &mut table.columns[(n - 1) as usize];
        col.bound_value[..value.len()].copy_from_slice(value.as_bytes());
        col.bound_len = value.len() as i32;
        assert_eq!(mdb_update_row(&mut db, &mut table), rc);
        if rc == 0 {
            assert_eq!(
                std::fs::read(&path).unwrap(),
                std::fs::read(src_db()).unwrap()
            );
        }
    }
    assert_eq!(unsafe { read_first_contactname(&path) }, expected);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn insert_maintains_primary_key_and_rejects_duplicate() {
    use mdbtools::libmdb::{index::mdb_index_find_next, write::mdb_insert_row};
    let path = make_writable_copy("insert");
    {
        let (mut db, mut table) =
            unsafe { open_table(&path, MdbFileFlags::MDB_WRITABLE, "Shippers") };
        for id in [5i32, 4, 4] {
            let fields = [
                MdbField {
                    is_fixed: 1,
                    siz: 4,
                    value: MdbValue::Binary(id.to_le_bytes().to_vec()),
                    ..Default::default()
                },
                MdbField {
                    colnum: 1,
                    siz: 3,
                    value: MdbValue::Binary(b"ABC".to_vec()),
                    ..Default::default()
                },
                MdbField {
                    colnum: 2,
                    is_null: 1,
                    ..Default::default()
                },
            ];
            let before = std::fs::read(&path).unwrap();
            let duplicate = table.num_rows == 5;
            assert_eq!(
                mdb_insert_row(&mut db, &mut table, 3, &fields),
                i32::from(!duplicate)
            );
            if duplicate {
                assert_eq!(before, std::fs::read(&path).unwrap());
            }
        }
    }
    let (mut db, mut table) = unsafe { open_table(&path, MdbFileFlags::MDB_NOFLAGS, "Shippers") };
    assert_eq!(table.num_rows, 5);
    let mut chain = MdbIndexChain::default();
    let mut seen = Vec::new();
    let (mut pg, mut row) = (0, 0);
    let table = &mut *table;
    let idx = table
        .indices
        .iter_mut()
        .find(|i| i.index_type == 1)
        .unwrap();
    assert_eq!(idx.num_rows, 5);
    while mdb_index_find_next(
        &mut db,
        idx,
        &mut table.columns,
        &mut chain,
        &mut pg,
        &mut row,
    ) != 0
    {
        seen.push(row);
    }
    assert_eq!(seen, [0, 1, 2, 4, 3]);
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn jet3_column_spanning_two_offset_boundaries_roundtrips() {
    let (mut db, mut table) =
        unsafe { open_table(&src_db(), MdbFileFlags::MDB_NOFLAGS, "Shippers") };
    // Model a wider variable-length column in a scratch row only.
    table.columns[1].col_type = MDB_BINARY;
    table.columns[1].col_size = 600;
    let mut fields = [
        MdbField {
            is_fixed: 1,
            siz: 4,
            value: MdbValue::Binary(7i32.to_le_bytes().to_vec()),
            ..Default::default()
        },
        MdbField {
            colnum: 1,
            siz: 600,
            value: MdbValue::Binary(vec![1; 600]),
            ..Default::default()
        },
        MdbField {
            colnum: 2,
            siz: 3,
            value: MdbValue::Binary(b"XYZ".to_vec()),
            ..Default::default()
        },
    ];
    let mut row = [0; MDB_PGSIZE];
    let size = mdb_pack_row(&mut db, &mut table, &mut row, 3, &fields);
    assert!(size > 0);
    db.pg_buf = row;
    assert_eq!(
        mdb_crack_row(&mut db, &mut table, 0, size as usize, &mut fields),
        3
    );
    assert_eq!(fields[1].siz, 600);
    assert_eq!(fields[2].value.as_bytes(), b"XYZ");
}
