//! Broader coverage: every user table, index reading, datatype conversion, and
//! the Access-2007 (`.accdb`, Jet4/ACE) on-disk format.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};

use mdbtools::libmdb::fakeglib::*;
use mdbtools::mdbtools::*;

use mdbtools::libmdb::catalog::{mdb_catalog_entry, mdb_read_catalog};
use mdbtools::libmdb::data::{mdb_bind_column, mdb_fetch_row, mdb_rewind_table};
use mdbtools::libmdb::file::{mdb_close, mdb_open};
use mdbtools::libmdb::index::mdb_read_indices;
use mdbtools::libmdb::table::{
    mdb_column, mdb_is_system_table, mdb_read_columns, mdb_read_table, mdb_read_table_by_name,
};

fn path_c(name: &str) -> CString {
    CString::new(format!(
        "{}/tests/data/{}",
        env!("CARGO_MANIFEST_DIR"),
        name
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

/// Fetch the whole table into Vec<Vec<String>> using a fresh bind.
unsafe fn read_all_rows(table: *mut MdbTableDef, cap: usize) -> Vec<Vec<String>> {
    let ncols = (*table).num_cols as usize;
    mdb_rewind_table(&mut *table);
    let mut bufs: Vec<*mut c_char> = Vec::with_capacity(ncols);
    let mut lens: Vec<c_int> = vec![0; ncols];
    for i in 0..ncols {
        let buf = libc::malloc(MDB_BIND_SIZE) as *mut c_char;
        bufs.push(buf);
        mdb_bind_column(
            &mut *table,
            (i + 1) as c_int,
            buf as *mut c_void,
            &mut lens[i],
        );
    }
    let mut rows = Vec::new();
    while mdb_fetch_row(&mut *table) != 0 {
        let mut row = Vec::new();
        for i in 0..ncols {
            row.push(cstr(bufs[i]));
        }
        rows.push(row);
        if rows.len() >= cap {
            break;
        }
    }
    for b in bufs {
        libc::free(b as *mut c_void);
    }
    rows
}

/// Walk every *user* table in nwind.mdb: read columns and fetch the first row.
#[test]
fn test_all_user_tables_parse() {
    unsafe {
        let mdb = mdb_open(path_c("nwind.mdb").to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        assert!(mdb_read_catalog(&mut *(mdb), MDB_TABLE));
        let catalog = &(*mdb).catalog;

        let mut user_tables = 0;
        for i in 0..catalog.len() {
            let entry = mdb_catalog_entry(catalog, i as usize);
            if mdb_is_system_table(&*entry) != 0 {
                continue;
            }
            let name = (*entry).name_str().into_owned();
            let table = mdb_read_table(&mut *(entry))
                .unwrap_or_else(|| panic!("read_table failed for `{name}`"))
                .as_ptr();
            assert!(
                mdb_read_columns(&mut *table),
                "read_columns failed for `{name}`"
            );
            let ncols = (*table).num_cols;
            assert!(ncols > 0, "table `{name}` has no columns");

            let rows = read_all_rows(table, 5);
            eprintln!(
                "table `{name}`: {ncols} cols, {} declared rows, fetched {} (capped at 5)",
                (*table).num_rows,
                rows.len()
            );
            user_tables += 1;
        }
        assert!(
            user_tables >= 8,
            "expected >=8 user tables, got {user_tables}"
        );
        mdb_close(mdb);
    }
}

/// Read indices on a table that has a primary key (Customers).
#[test]
fn test_read_indices() {
    unsafe {
        let mdb = mdb_open(path_c("nwind.mdb").to_bytes(), MdbFileFlags::MDB_NOFLAGS)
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

        mdb_read_indices(&mut *table);
        eprintln!(
            "Customers: num_idxs={}, num_real_idxs={}",
            (*table).num_idxs,
            (*table).num_real_idxs
        );
        assert!(!(*table).indices.is_empty(), "indices array not populated");
        assert_eq!(
            (&(*table).indices).len() as u32,
            (*table).num_idxs,
            "indices array length disagrees with num_idxs"
        );
        // A table with a CustomerID primary key must have at least one index.
        assert!((*table).num_idxs >= 1, "expected at least one index");
        mdb_close(mdb);
    }
}

/// Orders has an OrderDate (datetime) and freight (currency) — check conversion
/// produces sensible, non-empty strings.
#[test]
fn test_datatype_conversion() {
    unsafe {
        let mdb = mdb_open(path_c("nwind.mdb").to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        let _ = mdb_read_catalog(&mut *(mdb), MDB_TABLE);

        let tname = CString::new("Orders").unwrap();
        let table = mdb_read_table_by_name(&mut *(mdb), tname.as_ptr() as *mut c_char, MDB_TABLE)
            .expect("table not found")
            .as_ptr();
        assert!(!table.is_null());
        let _ = mdb_read_columns(&mut *table);
        let cols = &(*table).columns;

        // map column name -> (index, type)
        let ncols = (*table).num_cols as usize;
        let mut colmeta = Vec::new();
        for i in 0..ncols {
            let c = mdb_column(cols, i);
            colmeta.push(((*c).name_str().into_owned(), (*c).col_type));
        }
        eprintln!("Orders columns: {:?}", colmeta);

        let rows = read_all_rows(table, 3);
        assert!(rows.len() > 0, "Orders returned no rows");
        eprintln!("Orders row 0: {:?}", rows[0]);

        // Find a datetime column and confirm its value is non-empty for row 0.
        if let Some(idx) = colmeta.iter().position(|(_, t)| *t == MDB_DATETIME) {
            assert!(
                !rows[0][idx].is_empty(),
                "datetime column `{}` was empty",
                colmeta[idx].0
            );
            eprintln!("datetime col `{}` = `{}`", colmeta[idx].0, rows[0][idx]);
        }
        mdb_close(mdb);
    }
}

/// Open the Access-2007 (.accdb / Jet4-ACE) sample and read its first user table.
#[test]
fn test_accdb_format() {
    unsafe {
        let mdb = mdb_open(
            path_c("ASampleDatabase.accdb").to_bytes(),
            MdbFileFlags::MDB_NOFLAGS,
        )
        .expect("mdb_open failed")
        .as_ptr();
        assert!(!mdb.is_null(), "failed to open .accdb");
        let ver = (*(*mdb).f).jet_version;
        eprintln!("accdb jet_version = {ver}");
        assert!(
            ver >= MDB_VER_ACCDB_2007 as guint32,
            "expected an ACCDB version"
        );

        assert!(mdb_read_catalog(&mut *(mdb), MDB_TABLE));
        let catalog = &(*mdb).catalog;

        let mut found_user = false;
        for i in 0..catalog.len() {
            let entry = mdb_catalog_entry(catalog, i as usize);
            if mdb_is_system_table(&*entry) != 0 {
                continue;
            }
            let name = (*entry).name_str().into_owned();
            let table = mdb_read_table(&mut *(entry))
                .unwrap_or_else(|| panic!("read_table failed for accdb `{name}`"))
                .as_ptr();
            assert!(mdb_read_columns(&mut *table));
            eprintln!("accdb table `{name}`: {} cols", (*table).num_cols);
            let _ = read_all_rows(table, 3);
            found_user = true;
        }
        assert!(found_user, "no user tables found in .accdb");
        mdb_close(mdb);
    }
}
