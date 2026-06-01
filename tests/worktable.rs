//! Tests for the temp-table routines (`src/libmdb/worktable.rs`), the
//! translation of `src/libmdb/worktable.c`.
//!
//! Temp tables are in-memory `MdbTableDef`s the SQL engine builds to produce
//! mock results for commands like `LIST TABLES` and `DESCRIBE TABLE`. These
//! tests build temp tables directly (mirroring `mdb_sql_add_temp_col`) and
//! exercise the SQL engine end-to-end.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_void};

use mdbtools::libmdb::fakeglib::*;
use mdbtools::libmdb::file::*;
use mdbtools::libmdb::table::mdb_column;
use mdbtools::libmdb::worktable::*;
use mdbtools::mdbtools::*;

use mdbtools::libmdb::data::mdb_fetch_row;
use mdbtools::sql::mdbsql::*;

fn db_path_c() -> CString {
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

unsafe fn open_handle() -> *mut MdbHandle {
    let path = db_path_c();
    let mdb = mdb_open(path.to_bytes(), MdbFileFlags::MDB_NOFLAGS)
        .expect("mdb_open failed")
        .as_ptr();
    assert!(!mdb.is_null(), "mdb_open returned NULL");
    mdb
}

/// Build a temp table with one variable TEXT col and one fixed INT col, then
/// verify all the bookkeeping that `mdb_temp_table_add_col` and
/// `mdb_temp_columns_end` compute (compare against `worktable.c`).
#[test]
fn test_create_temp_table_and_columns() {
    unsafe {
        let mdb = open_handle();

        let name = CString::new("mytemp").unwrap();
        let table = mdb_create_temp_table(&mut *mdb, name.to_bytes());
        assert!(!table.is_null(), "mdb_create_temp_table returned NULL");

        // is_temp_table flag set, columns array allocated, no cols yet.
        assert_eq!((*table).is_temp_table, 1, "is_temp_table not set");
        assert!(
            (*table).columns.is_empty(),
            "fresh temp table should have no columns yet"
        );
        assert!(
            (*table).temp_table_pages.is_empty(),
            "fresh temp table should have no pages yet"
        );
        assert_eq!((*table).num_cols, 0, "fresh temp table should have 0 cols");
        assert_eq!(
            (*table).num_var_cols,
            0,
            "fresh temp table should have 0 var cols"
        );

        // The catalog entry name is copied into the table def's name.
        assert_eq!((*table).name_str(), "mytemp", "table name mismatch");

        // Column 0: variable TEXT "name" size 30, not fixed.
        let cname0 = CString::new("name").unwrap();
        let mut tcol0: MdbColumn = MdbColumn::default();
        mdb_fill_temp_col(
            &mut tcol0,
            cname0.as_bytes(),
            30,
            MDB_TEXT,
            false,
        );
        // fill sets the name/type/size on the stack column.
        assert_eq!(tcol0.name_str(), "name");
        assert_eq!(tcol0.col_type, MDB_TEXT);
        // TEXT keeps the requested col_size verbatim.
        assert_eq!(
            tcol0.col_size, 30,
            "TEXT col_size should be the requested size"
        );
        assert_eq!(tcol0.is_fixed, 0);
        mdb_temp_table_add_col(&mut *table, &mut tcol0);

        // After adding one col: num_cols==1, num_var_cols==1 (col is variable),
        // and the stack col got col_num/var_col_num assigned.
        assert_eq!((*table).num_cols, 1, "num_cols after first add");
        assert_eq!(
            (*table).num_var_cols,
            1,
            "num_var_cols after a variable col"
        );
        assert_eq!(tcol0.col_num, 0, "first col_num should be 0");
        assert_eq!(tcol0.var_col_num, 0, "first var_col_num should be 0");
        // (col.table back-pointer removed — columns no longer alias their table)

        // Column 1: fixed INT "id". For non-TEXT/MEMO, fill uses
        // mdb_col_fixed_size -> INT == 2 bytes.
        let cname1 = CString::new("id").unwrap();
        let mut tcol1: MdbColumn = MdbColumn::default();
        mdb_fill_temp_col(&mut tcol1, cname1.as_bytes(), 0, MDB_INT, true);
        assert_eq!(tcol1.name_str(), "id");
        assert_eq!(tcol1.col_type, MDB_INT);
        assert_eq!(tcol1.col_size, 2, "INT col_size should be fixed size 2");
        assert_eq!(tcol1.is_fixed, 1);
        mdb_temp_table_add_col(&mut *table, &mut tcol1);

        // Fixed col does NOT bump num_var_cols.
        assert_eq!((*table).num_cols, 2, "num_cols after second add");
        assert_eq!(
            (*table).num_var_cols,
            1,
            "num_var_cols unchanged by fixed col"
        );
        assert_eq!(tcol1.col_num, 1, "second col_num should be 1");

        // Finalize: compute fixed_offset for the fixed columns.
        mdb_temp_columns_end(&mut *table);

        // Inspect the *stored* copies (g_memdup'd into the columns array), which
        // is what the rest of the engine reads.
        let stored0 = mdb_column(&(*table).columns, 0);
        let stored1 = mdb_column(&(*table).columns, 1);
        assert!(!stored0.is_null() && !stored1.is_null());

        assert_eq!((*stored0).name_str(), "name");
        assert_eq!((*stored0).col_type, MDB_TEXT);
        assert_eq!((*stored0).col_size, 30);
        assert_eq!((*stored0).is_fixed, 0);
        assert_eq!((*stored0).col_num, 0);
        assert_eq!((*stored0).var_col_num, 0);

        assert_eq!((*stored1).name_str(), "id");
        assert_eq!((*stored1).col_type, MDB_INT);
        assert_eq!((*stored1).col_size, 2);
        assert_eq!((*stored1).is_fixed, 1);
        assert_eq!((*stored1).col_num, 1);

        // mdb_temp_columns_end walks cols in order and only assigns fixed_offset
        // to fixed cols, accumulating col_size. Here only col 1 (id) is fixed,
        // it is the first fixed col seen, so its fixed_offset must be 0.
        assert_eq!(
            (*stored1).fixed_offset,
            0,
            "first fixed col fixed_offset should be 0 (start began at 0)"
        );

        mdb_close(mdb);
    }
}

/// Two fixed columns: verify fixed_offset accumulates by col_size, matching the
/// `start += col->col_size` loop in `mdb_temp_columns_end`.
#[test]
fn test_temp_columns_end_fixed_offsets() {
    unsafe {
        let mdb = open_handle();
        let name = CString::new("fixedtemp").unwrap();
        let table = mdb_create_temp_table(&mut *mdb, name.to_bytes());

        // col0: fixed INT (size 2), col1: fixed LONGINT (size 4).
        let a = CString::new("a").unwrap();
        let mut c0: MdbColumn = MdbColumn::default();
        mdb_fill_temp_col(&mut c0, a.as_bytes(), 0, MDB_INT, true);
        mdb_temp_table_add_col(&mut *table, &mut c0);

        let b = CString::new("b").unwrap();
        let mut c1: MdbColumn = MdbColumn::default();
        mdb_fill_temp_col(&mut c1, b.as_bytes(), 0, MDB_LONGINT, true);
        mdb_temp_table_add_col(&mut *table, &mut c1);

        assert_eq!((*table).num_cols, 2);
        assert_eq!((*table).num_var_cols, 0, "both fixed -> no var cols");

        mdb_temp_columns_end(&mut *table);

        let s0 = mdb_column(&(*table).columns, 0);
        let s1 = mdb_column(&(*table).columns, 1);
        assert_eq!((*s0).col_size, 2);
        assert_eq!((*s1).col_size, 4);
        // start=0 for first fixed col, then start += 2 -> second offset == 2.
        assert_eq!((*s0).fixed_offset, 0, "first fixed offset");
        assert_eq!(
            (*s1).fixed_offset,
            2,
            "second fixed offset == prior col_size"
        );

        mdb_close(mdb);
    }
}

/// `mdb_fill_temp_field` should copy each argument verbatim into the MdbField.
#[test]
fn test_fill_temp_field() {
    {
        let mut field: MdbField = MdbField::default();
        let payload: [u8; 4] = [1, 2, 3, 4];

        mdb_fill_temp_field(
            &mut field, &payload, /*siz*/ 4, /*is_fixed*/ true, /*is_null*/ false,
            /*start*/ 7, /*colnum*/ 2,
        );

        // The raw bytes are captured into an owned MdbValue.
        assert_eq!(field.value.as_bytes(), &payload, "value bytes");
        assert_eq!(field.siz, 4, "siz");
        assert_eq!(field.is_fixed, 1, "is_fixed");
        assert_eq!(field.is_null, 0, "is_null");
        assert_eq!(field.start, 7, "start");
        assert_eq!(field.colnum, 2, "colnum");

        // A second fill with different (null) values overwrites cleanly.
        mdb_fill_temp_field(&mut field, &[], 0, false, true, 0, 0);
        assert!(!field.value.is_set(), "value reset to null");
        assert_eq!(field.siz, 0);
        assert_eq!(field.is_fixed, 0);
        assert_eq!(field.is_null, 1);
        assert_eq!(field.start, 0);
        assert_eq!(field.colnum, 0);
    }
}

/// End-to-end: `LIST TABLES` builds a temp table with a single synthetic
/// "Tables" column whose rows are the user table names.
#[test]
fn test_sql_list_tables() {
    unsafe {
        let sql = mdb_sql_init();
        assert!(!sql.is_null());
        let h = mdb_sql_open(&mut *sql, db_path_c().to_bytes())
            .expect("mdb_sql_open failed")
            .as_ptr();
        assert!(!h.is_null(), "mdb_sql_open failed");

        let q = CString::new("list tables").unwrap();
        let res = mdb_sql_run_query(&mut *sql, q.to_bytes());
        assert!(
            res.is_some(),
            "list tables failed: {}",
            String::from_utf8_lossy(mdb_sql_last_error(&mut *sql)).into_owned()
        );

        // Single synthetic column named "Tables".
        assert_eq!((*sql).num_columns, 1, "LIST TABLES should yield one column");
        let col0 = &(&(*sql).columns)[0];
        assert_eq!(
            (*col0).name_string(),
            "Tables",
            "column should be named Tables"
        );

        let mut names = Vec::new();
        let mdb = (*sql).mdb.as_deref_mut().expect("sql mdb handle") as *mut MdbHandle;
        let cur_table = (*sql).cur_table.as_deref_mut().expect("cur_table") as *mut MdbTableDef;
        while mdb_fetch_row(&mut *mdb, &mut *cur_table) != 0 {
            let buf = mdb_sql_bound_value(&*sql, 0);
            names.push(String::from_utf8_lossy(buf).into_owned());
            if names.len() >= 1000 {
                break;
            }
        }
        eprintln!("LIST TABLES -> {} rows: {:?}", names.len(), names);
        assert!(!names.is_empty(), "LIST TABLES returned no rows");
        assert!(
            names.iter().any(|n| n == "Customers"),
            "expected Customers in LIST TABLES output"
        );

        mdb_sql_reset(&mut *sql);
        mdb_sql_exit(sql);
    }
}

/// End-to-end: `DESCRIBE TABLE Customers` builds a 3-column temp table
/// (Column Name / Type / Size) with one row per column of Customers.
#[test]
fn test_sql_describe_table() {
    unsafe {
        let sql = mdb_sql_init();
        assert!(!sql.is_null());
        let h = mdb_sql_open(&mut *sql, db_path_c().to_bytes())
            .expect("mdb_sql_open failed")
            .as_ptr();
        assert!(!h.is_null(), "mdb_sql_open failed");

        let q = CString::new("describe table Customers").unwrap();
        let res = mdb_sql_run_query(&mut *sql, q.to_bytes());
        assert!(
            res.is_some(),
            "describe table failed: {}",
            String::from_utf8_lossy(mdb_sql_last_error(&mut *sql)).into_owned()
        );

        // Three synthetic columns.
        assert_eq!((*sql).num_columns, 3, "DESCRIBE should yield 3 columns");
        let mut colnames = Vec::new();
        for j in 0..(*sql).num_columns {
            let c = &(&(*sql).columns)[j as usize];
            colnames.push((*c).name_string());
        }
        eprintln!("DESCRIBE columns: {:?}", colnames);
        assert_eq!(colnames, vec!["Column Name", "Type", "Size"]);

        let mut rows = Vec::new();
        let mdb = (*sql).mdb.as_deref_mut().expect("sql mdb handle") as *mut MdbHandle;
        let cur_table = (*sql).cur_table.as_deref_mut().expect("cur_table") as *mut MdbTableDef;
        while mdb_fetch_row(&mut *mdb, &mut *cur_table) != 0 {
            let mut row = Vec::new();
            for j in 0..(*sql).num_columns {
                let buf = mdb_sql_bound_value(&*sql, j as usize);
                row.push(String::from_utf8_lossy(buf).into_owned());
            }
            rows.push(row);
            if rows.len() >= 1000 {
                break;
            }
        }
        eprintln!("DESCRIBE Customers -> {} rows", rows.len());
        // NOTE: lenient on exact count, but Customers has multiple columns and
        // CustomerID should appear as a described column name.
        assert!(!rows.is_empty(), "DESCRIBE returned no rows");
        assert!(
            rows.iter().any(|r| r[0] == "CustomerID"),
            "expected a row describing CustomerID, got: {:?}",
            rows
        );

        mdb_sql_reset(&mut *sql);
        mdb_sql_exit(sql);
    }
}
