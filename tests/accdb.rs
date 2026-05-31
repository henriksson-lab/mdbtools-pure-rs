//! Deep exercise of the Access-2007 (`.accdb`, Jet4/ACE) on-disk format path.
//!
//! Fixture: `tests/data/ASampleDatabase.accdb`, which reports
//! `jet_version == MDB_VER_ACCDB_2007` and contains a single user table
//! `Asset Items` (13 columns) among the system tables.
//!
//! These tests drive the raw C-style API (open -> catalog -> read_table ->
//! read_columns -> bind -> fetch) and the SQL engine, and cross-check the two
//! paths against each other.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};

use mdbtools::libmdb::fakeglib::*;
use mdbtools::mdbtools::*;

use mdbtools::libmdb::catalog::{mdb_catalog_entry, mdb_read_catalog};
use mdbtools::libmdb::data::{mdb_bind_column, mdb_fetch_row, mdb_rewind_table};
use mdbtools::libmdb::file::{mdb_close, mdb_open};
use mdbtools::libmdb::table::{
    mdb_column, mdb_is_system_table, mdb_read_columns, mdb_read_table, mdb_read_table_by_name,
};
use mdbtools::sql::mdbsql::*;

fn accdb_path_c() -> CString {
    CString::new(format!(
        "{}/tests/data/ASampleDatabase.accdb",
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

/// Bind every column of `table` to a fresh buffer and fetch up to `cap` rows,
/// returning the stringified values.
unsafe fn read_all_rows(table: *mut MdbTableDef, cap: usize) -> Vec<Vec<String>> {
    let ncols = (*table).num_cols as usize;
    mdb_rewind_table(&mut *table);
    let mut bufs: Vec<*mut c_char> = Vec::with_capacity(ncols);
    let mut lens: Vec<c_int> = vec![0; ncols];
    for i in 0..ncols {
        let buf = libc::malloc(MDB_BIND_SIZE) as *mut c_char;
        assert!(!buf.is_null(), "malloc failed");
        bufs.push(buf);
        // columns are 1-based in mdb_bind_column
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

/// Human-readable name for an MDB column type, for diagnostics.
fn type_name(t: c_int) -> &'static str {
    match t {
        MDB_BOOL => "BOOL",
        MDB_BYTE => "BYTE",
        MDB_INT => "INT",
        MDB_LONGINT => "LONGINT",
        MDB_MONEY => "MONEY",
        MDB_FLOAT => "FLOAT",
        MDB_DOUBLE => "DOUBLE",
        MDB_DATETIME => "DATETIME",
        MDB_BINARY => "BINARY",
        MDB_TEXT => "TEXT",
        MDB_OLE => "OLE",
        MDB_MEMO => "MEMO",
        MDB_REPID => "REPID",
        MDB_NUMERIC => "NUMERIC",
        MDB_COMPLEX => "COMPLEX",
        _ => "UNKNOWN",
    }
}

/// (1) Enumerate ALL user tables in the .accdb. For each, read columns and
/// fetch up to ~10 rows. Assert columns>0; assert at least one table yields a
/// non-empty fetched value.
#[test]
fn test_accdb_all_user_tables() {
    unsafe {
        let mdb = mdb_open(accdb_path_c().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null(), "failed to open .accdb");

        assert!(
            mdb_read_catalog(&mut *(mdb), MDB_TABLE),
            "mdb_read_catalog returned NULL"
        );
        let catalog = &(*mdb).catalog;

        let mut user_tables = 0usize;
        let mut any_nonempty_value = false;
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
            assert!(ncols > 0, "user table `{name}` has zero columns");

            let rows = read_all_rows(table, 10);
            if rows.iter().any(|r| r.iter().any(|v| !v.is_empty())) {
                any_nonempty_value = true;
            }
            eprintln!(
                "user table `{name}`: {ncols} cols, {} declared rows, fetched {} (cap 10)",
                (*table).num_rows,
                rows.len()
            );
            user_tables += 1;
        }
        assert!(
            user_tables >= 1,
            "expected at least one user table in .accdb"
        );
        // Known: this fixture has the user table `Asset Items`.
        assert!(
            any_nonempty_value,
            "no user table produced any non-empty fetched value"
        );
        mdb_close(mdb);
    }
}

/// (2) Focus on `Asset Items` (13 cols): read columns, list names/types, fetch
/// rows, and assert concrete invariants.
#[test]
fn test_accdb_asset_items_table() {
    unsafe {
        let mdb = mdb_open(accdb_path_c().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        // Populate catalog (mdb_read_table_by_name relies on it).
        let _ = mdb_read_catalog(&mut *(mdb), MDB_TABLE);

        let tname = CString::new("Asset Items").unwrap();
        let table = mdb_read_table_by_name(&mut *(mdb), tname.to_bytes(), MDB_TABLE)
            .expect("table not found")
            .as_ptr();
        assert!(!table.is_null(), "mdb_read_table_by_name(Asset Items) NULL");

        assert!(
            mdb_read_columns(&mut *table),
            "mdb_read_columns returned NULL"
        );
        let cols = &(*table).columns;
        let ncols = (*table).num_cols as usize;
        assert_eq!(ncols, 13, "Asset Items should have 13 columns");

        let mut colmeta: Vec<(String, c_int)> = Vec::new();
        for i in 0..ncols {
            let c = mdb_column(cols, i);
            let cname = (*c).name_str().into_owned();
            // Every column must have a non-empty name (Unicode-decoded).
            assert!(!cname.is_empty(), "column {i} has empty name");
            colmeta.push((cname, (*c).col_type));
        }
        eprintln!("Asset Items columns:");
        for (n, t) in &colmeta {
            eprintln!("  {n}: {} ({t})", type_name(*t));
        }

        // There must be at least one TEXT/MEMO column in this table.
        let text_idx = colmeta
            .iter()
            .position(|(_, t)| *t == MDB_TEXT || *t == MDB_MEMO);
        assert!(
            text_idx.is_some(),
            "expected at least one TEXT/MEMO column in Asset Items"
        );

        let declared_rows = (*table).num_rows;
        eprintln!("Asset Items declared num_rows = {declared_rows}");

        // Fetch all rows (use a generous cap well above declared count).
        let cap = (declared_rows as usize).max(1) + 100;
        let rows = read_all_rows(table, cap);
        eprintln!("Asset Items fetched {} rows", rows.len());

        // Each fetched row must have exactly ncols fields.
        for (r, row) in rows.iter().enumerate() {
            assert_eq!(row.len(), ncols, "row {r} has wrong field count");
        }

        if declared_rows > 0 {
            // Row count from fetch must match the table's declared num_rows.
            assert_eq!(
                rows.len(),
                declared_rows as usize,
                "fetched row count != table->num_rows"
            );
            // A text column should yield at least one non-empty string across rows.
            let ti = text_idx.unwrap();
            let any_text = rows.iter().any(|r| !r[ti].is_empty());
            assert!(
                any_text,
                "text column `{}` was empty in every row",
                colmeta[ti].0
            );
            eprintln!("Asset Items row 0: {:?}", rows[0]);
        }
        mdb_close(mdb);
    }
}

/// (3) SQL engine on the accdb: cross-check `select *` against the direct-read
/// path, plus a projection and a count(*).
#[test]
fn test_accdb_sql() {
    unsafe {
        // First, gather the ground truth via the direct-read path.
        let mdb = mdb_open(accdb_path_c().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        let _ = mdb_read_catalog(&mut *(mdb), MDB_TABLE);
        let tname = CString::new("Asset Items").unwrap();
        let table = mdb_read_table_by_name(&mut *(mdb), tname.to_bytes(), MDB_TABLE)
            .expect("table not found")
            .as_ptr();
        assert!(!table.is_null());
        assert!(mdb_read_columns(&mut *table));
        let cols = &(*table).columns;
        let direct_ncols = (*table).num_cols as usize;
        let mut direct_colnames: Vec<String> = Vec::new();
        for i in 0..direct_ncols {
            let c = mdb_column(cols, i);
            direct_colnames.push((*c).name_str().into_owned());
        }
        let direct_rows = read_all_rows(table, (*table).num_rows as usize + 100);
        mdb_close(mdb);

        // Now drive the SQL engine.
        let sql = mdb_sql_init();
        assert!(!sql.is_null());
        let h = mdb_sql_open(&mut *(sql), accdb_path_c().to_bytes())
            .expect("mdb_sql_open failed")
            .as_ptr();
        assert!(!h.is_null(), "mdb_sql_open failed on .accdb");

        // select * from [Asset Items] -- bracketed name with a space.
        let (sql_cols, sql_rows) = run_query(sql, "select * from [Asset Items]");
        eprintln!(
            "select * from [Asset Items] -> {} cols, {} rows",
            sql_cols.len(),
            sql_rows.len()
        );
        assert_eq!(
            sql_cols.len(),
            direct_ncols,
            "SQL column count != direct-read column count"
        );
        assert_eq!(
            sql_cols, direct_colnames,
            "SQL column names != direct-read column names"
        );
        assert_eq!(
            sql_rows.len(),
            direct_rows.len(),
            "SQL row count != direct-read row count"
        );
        if !direct_rows.is_empty() {
            assert_eq!(
                sql_rows[0], direct_rows[0],
                "SQL first row != direct-read first row"
            );
        }

        // Projection of the first two columns; verify those values match.
        let proj_query = format!(
            "select [{}], [{}] from [Asset Items]",
            direct_colnames[0], direct_colnames[1]
        );
        let (proj_cols, proj_rows) = run_query(sql, &proj_query);
        assert_eq!(proj_cols.len(), 2, "projection should return 2 columns");
        assert_eq!(proj_cols[0], direct_colnames[0]);
        assert_eq!(proj_cols[1], direct_colnames[1]);
        assert_eq!(
            proj_rows.len(),
            direct_rows.len(),
            "projection row count mismatch"
        );
        if !direct_rows.is_empty() {
            assert_eq!(proj_rows[0][0], direct_rows[0][0]);
            assert_eq!(proj_rows[0][1], direct_rows[0][1]);
        }

        // count(*) should equal the direct-read row count.
        let (_cnt_cols, cnt_rows) = run_query(sql, "select count(*) from [Asset Items]");
        eprintln!("count(*) -> {:?}", cnt_rows);
        assert_eq!(cnt_rows.len(), 1, "count(*) should return one row");
        assert_eq!(
            cnt_rows[0][0],
            direct_rows.len().to_string(),
            "count(*) disagrees with direct-read row count"
        );

        mdb_sql_exit(sql);
    }
}

/// (4) Confirm the jet_version is an ACCDB version and that text decoding works.
#[test]
fn test_accdb_version_and_unicode() {
    unsafe {
        let mdb = mdb_open(accdb_path_c().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        assert!((*mdb).f.is_some(), "MdbFile is NULL");
        let ver = (*mdb).f.as_ref().unwrap().borrow().jet_version;
        eprintln!("accdb jet_version = {ver}");
        // This fixture reports MDB_VER_ACCDB_2007 specifically.
        assert_eq!(
            ver, MDB_VER_ACCDB_2007 as guint32,
            "expected MDB_VER_ACCDB_2007"
        );
        assert!(
            ver >= MDB_VER_ACCDB_2007 as guint32,
            "expected an ACCDB version"
        );

        // Unicode/text decoding: the catalog object names and a table's column
        // names come back as well-formed ASCII/Unicode strings.
        assert!(mdb_read_catalog(&mut *(mdb), MDB_TABLE));
        let catalog = &(*mdb).catalog;
        let mut saw_asset_items = false;
        for i in 0..catalog.len() {
            let entry = mdb_catalog_entry(catalog, i as usize);
            let name = (*entry).name_str().into_owned();
            assert!(!name.is_empty(), "catalog entry {i} has empty name");
            if name == "Asset Items" {
                saw_asset_items = true;
            }
        }
        assert!(
            saw_asset_items,
            "expected catalog to contain `Asset Items` (Unicode-decoded with a space)"
        );
        mdb_close(mdb);
    }
}

/// Helper: run a SQL query and return (column names, rows-as-strings).
unsafe fn run_query(sql: *mut MdbSQL, query: &str) -> (Vec<String>, Vec<Vec<String>>) {
    let q = CString::new(query).unwrap();
    let res = mdb_sql_run_query(sql, q.to_bytes());
    assert!(
        res.is_some(),
        "query failed: `{query}` err=`{}`",
        String::from_utf8_lossy(mdb_sql_last_error(&mut *sql)).into_owned()
    );

    let ncols = (*sql).num_columns;
    let mut names = Vec::new();
    for j in 0..ncols {
        let col = &(&(*sql).columns)[j as usize];
        names.push((*col).name_string());
    }

    let mut rows = Vec::new();
    let cur_table = (*sql).cur_table.expect("cur_table").as_ptr();
    while mdb_fetch_row(&mut *cur_table) != 0 {
        let mut row = Vec::new();
        for j in 0..ncols {
            let buf = (&(*sql).bound_values)[j as usize];
            row.push(cstr(buf));
        }
        rows.push(row);
        if rows.len() >= 100000 {
            break;
        }
    }
    mdb_sql_reset(&mut *(sql));
    (names, rows)
}
