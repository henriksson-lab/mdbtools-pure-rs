//! Integration tests against the bundled Northwind sample (`tests/data/nwind.mdb`).
//!
//! These drive the translated library through its real (raw-pointer, `unsafe`)
//! C API, mirroring how the `mdb-*` tools use it: open -> read catalog ->
//! read a table's columns -> bind -> fetch rows.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};

use mdbtools::libmdb::fakeglib::*;
use mdbtools::mdbtools::*;

use mdbtools::libmdb::catalog::{mdb_get_objtype_string, mdb_read_catalog};
use mdbtools::libmdb::data::{mdb_bind_column, mdb_col_to_string, mdb_fetch_row, mdb_rewind_table};
use mdbtools::libmdb::file::{mdb_close, mdb_open};
use mdbtools::libmdb::table::{mdb_column, mdb_read_columns, mdb_read_table_by_name};

fn db_path() -> CString {
    let p = format!("{}/tests/data/nwind.mdb", env!("CARGO_MANIFEST_DIR"));
    CString::new(p).unwrap()
}

unsafe fn cstr_to_string(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    CStr::from_ptr(p).to_string_lossy().into_owned()
}

/// Open the database and confirm we get a handle with the expected jet version.
#[test]
fn test_open_close() {
    unsafe {
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null(), "mdb_open returned NULL");
        assert!(!(*mdb).f.is_null(), "MdbFile is NULL");
        let ver = (*(*mdb).f).jet_version;
        // nwind.mdb is a Jet 3 (Access 97) database.
        assert_eq!(ver, MDB_VER_JET3 as guint32, "unexpected jet version {ver}");
        mdb_close(mdb);
    }
}

/// Read the table catalog and confirm the well-known Northwind tables are present.
#[test]
fn test_catalog_table_names() {
    unsafe {
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());

        assert!(
            mdb_read_catalog(&mut *(mdb), MDB_TABLE),
            "mdb_read_catalog returned NULL"
        );
        let catalog = &(*mdb).catalog;

        let mut names = Vec::new();
        let len = catalog.len();
        assert!(len > 0, "catalog is empty");
        for i in 0..len {
            let entry = &catalog[i] as *const MdbCatalogEntry as *mut MdbCatalogEntry;
            let name = (*entry).name_str().into_owned();
            names.push(name);
        }

        eprintln!("catalog entries ({}): {:?}", len, names);
        for expected in ["Customers", "Orders", "Products", "Employees"] {
            assert!(
                names.iter().any(|n| n == expected),
                "expected table `{expected}` not found in catalog"
            );
        }
        mdb_close(mdb);
    }
}

/// Read the columns of the Customers table and check known column names/count.
#[test]
fn test_read_columns() {
    unsafe {
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        // populate the catalog first (mdb_read_table_by_name relies on it)
        let _ = mdb_read_catalog(&mut *(mdb), MDB_TABLE);

        let tname = CString::new("Customers").unwrap();
        let table = mdb_read_table_by_name(&mut *(mdb), tname.as_ptr() as *mut c_char, MDB_TABLE)
            .expect("table not found")
            .as_ptr();
        assert!(!table.is_null(), "mdb_read_table_by_name(Customers) NULL");

        assert!(
            mdb_read_columns(&mut *table),
            "mdb_read_columns returned NULL"
        );
        let cols = &(*table).columns;
        let ncols = (*table).num_cols;
        assert!(ncols > 0, "Customers has zero columns");

        let mut colnames = Vec::new();
        for i in 0..ncols {
            let col = mdb_column(cols, i as usize);
            colnames.push((*col).name_str().into_owned());
        }
        eprintln!("Customers columns ({ncols}): {:?}", colnames);
        assert!(
            colnames.iter().any(|n| n == "CustomerID"),
            "expected column CustomerID"
        );
        mdb_close(mdb);
    }
}

/// Bind columns and fetch the first few rows of Customers, stringifying values.
#[test]
fn test_fetch_rows() {
    unsafe {
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        let _ = mdb_read_catalog(&mut *(mdb), MDB_TABLE);

        let tname = CString::new("Customers").unwrap();
        let table = mdb_read_table_by_name(&mut *(mdb), tname.as_ptr() as *mut c_char, MDB_TABLE)
            .expect("table not found")
            .as_ptr();
        assert!(!table.is_null());
        let _ = mdb_read_columns(&mut *table);
        let ncols = (*table).num_cols as usize;

        mdb_rewind_table(&mut *table);

        // bind a buffer + length per column (mirrors mdb-export)
        let bind_size = MDB_BIND_SIZE;
        let mut bufs: Vec<*mut c_char> = Vec::with_capacity(ncols);
        let mut lens: Vec<c_int> = vec![0; ncols];
        for i in 0..ncols {
            let buf = libc::malloc(bind_size) as *mut c_char;
            assert!(!buf.is_null());
            bufs.push(buf);
            // columns are 1-based in mdb_bind_column
            mdb_bind_column(
                &mut *table,
                (i + 1) as c_int,
                buf as *mut c_void,
                &mut lens[i],
            );
        }

        let mut rows_read = 0;
        while mdb_fetch_row(&mut *table) != 0 {
            if rows_read < 3 {
                let mut fields = Vec::new();
                for i in 0..ncols {
                    fields.push(cstr_to_string(bufs[i]));
                }
                eprintln!("row {}: {:?}", rows_read, fields);
            }
            rows_read += 1;
            if rows_read >= 100 {
                break; // don't loop forever if something is off
            }
        }
        eprintln!("fetched {rows_read} rows from Customers");
        assert!(rows_read > 0, "fetched zero rows from Customers");

        for b in bufs {
            libc::free(b as *mut c_void);
        }
        mdb_close(mdb);
    }
}
