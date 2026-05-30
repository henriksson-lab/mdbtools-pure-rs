//! Schema generation, OLE/MEMO blob reading, and table-property coverage for
//! the bundled Northwind sample (`tests/data/nwind.mdb`).
//!
//! These drive the translated library through its raw-pointer `unsafe` C API:
//!  - `mdb_print_schema` (with multiple SQL backends) -> CREATE TABLE DDL
//!  - `mdb_ole_read_full` on the Employees `Photo` (OLE) column
//!  - MEMO text via `mdb_col_to_string` / the bound buffer (`Notes` column)
//!  - table `props` (lenient: only exercised if present)

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};

use mdbtools::libmdb::fakeglib::*;
use mdbtools::mdbtools::*;

use mdbtools::libmdb::backend::{mdb_print_schema, mdb_set_default_backend};
use mdbtools::libmdb::catalog::mdb_read_catalog;
use mdbtools::libmdb::data::{mdb_bind_column, mdb_fetch_row, mdb_ole_read_full, mdb_rewind_table};
use mdbtools::libmdb::file::{mdb_close, mdb_open};
use mdbtools::libmdb::table::{mdb_column, mdb_read_columns, mdb_read_table_by_name};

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

/// Run `mdb_print_schema` into a `Vec<u8>` and return the captured text.
///
/// (Pre-refactor this drove fd 1 via fopen+fclose; the dump functions now
/// take `&mut dyn Write`, so we just use a Vec writer.)
unsafe fn capture_schema(
    mdb: *mut MdbHandle,
    tabname: *mut c_char,
    export_options: guint32,
) -> String {
    let mut buf: Vec<u8> = Vec::new();
    let rc = mdb_print_schema(&mut *mdb, &mut buf, tabname, std::ptr::null_mut(), export_options);
    assert_eq!(rc, 1, "mdb_print_schema reported failure");
    String::from_utf8_lossy(&buf).into_owned()
}

/// Whole-db schema must contain CREATE TABLE for the well-known Northwind tables.
#[test]
fn test_schema_whole_db_default_backend() {
    unsafe {
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        let _ = mdb_read_catalog(&mut *(mdb), MDB_TABLE);

        let out = capture_schema(mdb, std::ptr::null_mut(), MDB_SHEXP_DEFAULT as guint32);
        eprintln!(
            "--- default (access) schema (first 600 chars) ---\n{}",
            &out[..out.len().min(600)]
        );

        assert!(out.contains("CREATE TABLE"), "no CREATE TABLE in schema");
        assert!(
            out.contains("Customers"),
            "Customers table missing from schema"
        );
        assert!(
            out.contains("CustomerID"),
            "CustomerID column missing from schema"
        );
        // multiple user tables present
        assert!(
            out.contains("Orders") && out.contains("Employees"),
            "expected multiple user tables in whole-db schema"
        );
        mdb_close(mdb);
    }
}

/// Single-table schema for "Customers" only.
#[test]
fn test_schema_single_table() {
    unsafe {
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        let _ = mdb_read_catalog(&mut *(mdb), MDB_TABLE);

        let tab = CString::new("Customers").unwrap();
        let out = capture_schema(
            mdb,
            tab.as_ptr() as *mut c_char,
            MDB_SHEXP_DEFAULT as guint32,
        );

        assert!(
            out.contains("CREATE TABLE"),
            "no CREATE TABLE for Customers"
        );
        assert!(out.contains("Customers"), "Customers name missing");
        assert!(out.contains("CustomerID"), "CustomerID column missing");
        // Only the requested table should appear in the CREATE TABLE statements.
        assert!(
            !out.contains("CREATE TABLE [Orders]") && !out.contains("CREATE TABLE \"Orders\""),
            "single-table schema leaked the Orders table"
        );
        mdb_close(mdb);
    }
}

/// Two backends (access default vs postgres) both yield non-empty CREATE TABLE
/// DDL, and the dialects differ in their generated text.
#[test]
fn test_schema_backends_differ() {
    unsafe {
        // access (default)
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        let _ = mdb_read_catalog(&mut *(mdb), MDB_TABLE);
        let tab = CString::new("Customers").unwrap();
        let access_out = capture_schema(
            mdb,
            tab.as_ptr() as *mut c_char,
            MDB_SHEXP_DEFAULT as guint32,
        );
        assert!(access_out.contains("CREATE TABLE"));
        assert!(!access_out.trim().is_empty());

        // switch to postgres
        let rc = mdb_set_default_backend(&mut *mdb, b"postgres");
        assert_eq!(rc, 1, "mdb_set_default_backend(postgres) failed");
        let pg_out = capture_schema(
            mdb,
            tab.as_ptr() as *mut c_char,
            MDB_SHEXP_DEFAULT as guint32,
        );
        assert!(pg_out.contains("CREATE TABLE"));
        assert!(!pg_out.trim().is_empty());

        eprintln!(
            "--- postgres schema (first 600 chars) ---\n{}",
            &pg_out[..pg_out.len().min(600)]
        );

        // The two SQL dialects must differ somewhere (quoting, types, comments).
        assert_ne!(
            access_out, pg_out,
            "access and postgres schemas were byte-identical"
        );
        mdb_close(mdb);

        // Bogus backend name must be rejected.
        let mdb2 = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert_eq!(
            mdb_set_default_backend(&mut *mdb2, b"nonexistent"),
            0,
            "unknown backend should return 0"
        );
        mdb_close(mdb2);
    }
}

/// Employees has a MEMO column (`Notes`) and an OLE column (`Photo`).
/// Fetch the first row and verify both decode.
#[test]
fn test_ole_and_memo() {
    unsafe {
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        let _ = mdb_read_catalog(&mut *(mdb), MDB_TABLE);

        let tname = CString::new("Employees").unwrap();
        let table = mdb_read_table_by_name(&mut *mdb, tname.as_ptr() as *mut c_char, MDB_TABLE)
            .expect("table not found")
            .as_ptr();
        assert!(!table.is_null(), "Employees table not found");
        assert!(mdb_read_columns(&mut *table), "mdb_read_columns failed");
        let cols = &(*table).columns;
        let ncols = (*table).num_cols as usize;

        // record column meta + locate Notes (MEMO) and Photo (OLE)
        let mut notes_idx: Option<usize> = None;
        let mut photo_idx: Option<usize> = None;
        let mut col_ptrs: Vec<*mut MdbColumn> = Vec::with_capacity(ncols);
        for i in 0..ncols {
            let col = mdb_column(cols, i);
            col_ptrs.push(col);
            let name = (*col).name_str().into_owned();
            let ctype = (*col).col_type;
            eprintln!("Employees col {i}: `{name}` type={ctype}");
            if name == "Notes" {
                notes_idx = Some(i);
                assert_eq!(ctype, MDB_MEMO, "Notes is not a MEMO column");
            }
            if name == "Photo" {
                photo_idx = Some(i);
                assert_eq!(ctype, MDB_OLE, "Photo is not an OLE column");
            }
        }
        let notes_idx = notes_idx.expect("Notes column not found");
        let photo_idx = photo_idx.expect("Photo column not found");

        // bind a buffer + length per column
        mdb_rewind_table(&mut *table);
        let mut bufs: Vec<*mut c_char> = Vec::with_capacity(ncols);
        let mut lens: Vec<c_int> = vec![0; ncols];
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

        // fetch the first row
        assert!(mdb_fetch_row(&mut *table) != 0, "no rows in Employees");

        // MEMO: Notes should stringify to non-empty text. The bound buffer for a
        // MEMO holds the decoded text after fetch.
        let notes = cstr(bufs[notes_idx]);
        eprintln!(
            "Employees row0 Notes (len {}): {:?}",
            notes.len(),
            &notes[..notes.len().min(80)]
        );
        assert!(
            !notes.trim().is_empty(),
            "Notes MEMO decoded to empty string"
        );

        // OLE: read the full Photo blob via mdb_ole_read_full on the bound column.
        let photo_col = col_ptrs[photo_idx];
        // mdb_ole_read_full reads from col->bind_ptr; the bound buffer carries the
        // OLE descriptor after fetch.
        let mut size: usize = 0;
        let blob = mdb_ole_read_full(&mut *mdb, &mut *photo_col, &mut size);
        eprintln!("Employees row0 Photo OLE size = {size}");
        // NOTE: kept lenient on exact size, but the Northwind Photo OLE objects are
        // bitmap blobs and should be substantial.
        assert!(!blob.is_null(), "mdb_ole_read_full returned NULL");
        assert!(size > 0, "OLE Photo blob had zero length");
        libc::free(blob);

        for b in bufs {
            libc::free(b as *mut c_void);
        }
        mdb_close(mdb);
    }
}

/// Tables carry properties; exercise reading them if present (lenient).
#[test]
fn test_table_props_lenient() {
    unsafe {
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        let _ = mdb_read_catalog(&mut *(mdb), MDB_TABLE);

        let tname = CString::new("Employees").unwrap();
        let table = mdb_read_table_by_name(&mut *mdb, tname.as_ptr() as *mut c_char, MDB_TABLE)
            .expect("table not found")
            .as_ptr();
        assert!(!table.is_null());
        let _ = mdb_read_columns(&mut *table);

        // (*table).props is a single *mut MdbProperties; may be NULL.
        let p = (*table).props;
        if p.is_null() {
            // NOTE: props absent for this table/format; nothing to assert.
            eprintln!("Employees: table->props is NULL (no properties)");
        } else {
            let name = (*p)
                .name
                .as_deref()
                .map_or(String::new(), |n| String::from_utf8_lossy(n).into_owned());
            // The property hash is now an owned `HashMap`.
            let hsize = (&(*p).hash).len();
            eprintln!("Employees: prop group `{name}`, {hsize} hash entries");
            // NOTE: lenient -- reaching here means props were readable without UB.
            let _ = hsize;
        }
        mdb_close(mdb);
    }
}
