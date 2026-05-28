//! Safe, lifetime-checked Rust API over the raw-pointer `mdb_*` core.
//!
//! This module wraps the C-translated `mdb_*` API in lifetime-parameterized
//! types. Each safe type owns or borrows from another (via `PhantomData`):
//!
//! ```text
//!   Db                       (owns *mut MdbHandle, drops via mdb_close)
//!   └── Catalog<'a>          (borrows &Db)
//!   │     └── CatalogEntry<'a>  (borrows &Catalog)
//!   └── Table<'a>            (borrows &mut Db, drops via mdb_free_tabledef)
//!         ├── Column<'a>     (borrows &Table)
//!         └── Rows<'a>       (borrows &mut Table; owns bind buffers)
//!               └── Row<'a>  (borrows &Rows; lifetime ties view to next fetch)
//! ```
//!
//! The raw API is `unsafe`; the safe layer encapsulates the necessary
//! `unsafe` calls in short blocks at well-defined boundaries.
//!
//! There is also a small [`Sql`] wrapper over the SQL engine (`MdbSQL`).

use std::ffi::{CStr, CString};
use std::io;
use std::marker::PhantomData;
use std::os::raw::{c_char, c_int, c_void};
use std::path::Path;
use std::ptr;

use crate::libmdb::catalog::{mdb_get_catalogentry_by_name, mdb_read_catalog};
use crate::libmdb::data::{mdb_bind_column, mdb_fetch_row, mdb_rewind_table};
use crate::libmdb::fakeglib::{g_ptr_array_index, gchar, GPtrArray};
use crate::libmdb::file::{mdb_close, mdb_open, mdb_read_pg};
use crate::libmdb::table::{
    mdb_free_tabledef, mdb_is_system_table, mdb_read_columns, mdb_read_table_by_name,
};
use crate::mdbtools::{
    MdbCatalogEntry, MdbColumn, MdbFileFlags, MdbHandle, MdbTableDef, MDB_ANY, MDB_BIND_SIZE,
    MDB_TABLE,
};

/// Helper: convert a C-string field (e.g. `[c_char; N]` array) to a borrowed
/// `&str`. Returns `""` on non-UTF-8.
#[inline]
unsafe fn cstr_to_str<'a>(p: *const c_char) -> &'a str {
    if p.is_null() {
        return "";
    }
    CStr::from_ptr(p).to_str().unwrap_or("")
}

/* ============================================================ */
/* Db                                                            */
/* ============================================================ */

/// An open MDB database. Owns the underlying `*mut MdbHandle` and closes it
/// on `Drop`.
///
/// `Db` is intentionally `!Send`/`!Sync` (because `*mut MdbHandle` is) — the
/// underlying C state machine is not thread-safe.
pub struct Db {
    raw: *mut MdbHandle,
}

impl Db {
    /// Open a database for reading.
    ///
    /// Returns `io::Error` if the path is not UTF-8 or if `mdb_open` returns
    /// NULL (file not found / unreadable / not an MDB file).
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        Self::open_with_flags(path, MdbFileFlags::MDB_NOFLAGS)
    }

    /// Open a database for read-write.
    pub fn open_writable(path: impl AsRef<Path>) -> io::Result<Self> {
        Self::open_with_flags(path, MdbFileFlags::MDB_WRITABLE)
    }

    fn open_with_flags(path: impl AsRef<Path>, flags: MdbFileFlags) -> io::Result<Self> {
        let p = path.as_ref();
        let s = p.to_str().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "path is not valid UTF-8")
        })?;
        let cpath = CString::new(s)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains NUL byte"))?;
        let raw = unsafe { mdb_open(cpath.as_ptr(), flags) };
        if raw.is_null() {
            return Err(io::Error::other(format!(
                "mdb_open failed for `{}`",
                p.display()
            )));
        }
        Ok(Db { raw })
    }

    /// Wrap an already-opened raw handle.
    ///
    /// # Safety
    /// `raw` must be a non-null pointer obtained from a `mdb_*` call and not
    /// already owned by another `Db`. On drop, `mdb_close` will be called.
    pub unsafe fn from_raw(raw: *mut MdbHandle) -> Self {
        Db { raw }
    }

    /// The Jet/ACCDB version of the file.
    ///
    /// `MDB_VER_JET3 = 0`, `MDB_VER_JET4 = 1`, etc.
    pub fn jet_version(&self) -> u32 {
        unsafe { (*(*self.raw).f).jet_version }
    }

    /// Read `page` into the database handle's page buffer and return it.
    pub fn read_page(&mut self, page: u64) -> io::Result<&[u8]> {
        let rc = unsafe { mdb_read_pg(self.raw, page as std::os::raw::c_ulong) };
        if rc == 0 {
            Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!("failed to read page {page}"),
            ))
        } else {
            Ok(self.page_buffer())
        }
    }

    /// Borrow the current page buffer.
    pub fn page_buffer(&self) -> &[u8] {
        unsafe { &(*self.raw).pg_buf }
    }

    /// Read the catalog of objects of `obj_type`. Pass `MDB_ANY` for all
    /// objects, or `MDB_TABLE` for user + system tables.
    ///
    /// The returned `Catalog` borrows from `self`; you can iterate its
    /// entries, look up by name, etc.
    pub fn read_catalog(&mut self, obj_type: c_int) -> Option<Catalog<'_>> {
        let arr = unsafe { mdb_read_catalog(self.raw, obj_type) };
        if arr.is_null() {
            None
        } else {
            Some(Catalog {
                entries: arr,
                _db: PhantomData,
            })
        }
    }

    /// Look up a user/system table by name and read its columns. Returns
    /// `None` if no such table exists.
    ///
    /// Takes `&mut self` because the underlying handle's "current row" state
    /// is shared; only one `Table` (and its `Rows` iterator) can be active at
    /// a time.
    pub fn read_table(&mut self, name: &str) -> Option<Table<'_>> {
        let cname = CString::new(name).ok()?;
        let raw =
            unsafe { mdb_read_table_by_name(self.raw, cname.as_ptr() as *mut gchar, MDB_TABLE) };
        if raw.is_null() {
            return None;
        }
        let cols = unsafe { mdb_read_columns(raw) };
        if cols.is_null() {
            // free the partial table so we don't leak
            unsafe { mdb_free_tabledef(raw) };
            return None;
        }
        Some(Table {
            raw,
            _db: PhantomData,
        })
    }

    /// Access the raw handle (for code that needs to drop into the C API).
    pub fn as_raw(&self) -> *mut MdbHandle {
        self.raw
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { mdb_close(self.raw) };
            self.raw = ptr::null_mut();
        }
    }
}

/* ============================================================ */
/* Catalog                                                       */
/* ============================================================ */

/// A borrowed view of the database catalog returned by [`Db::read_catalog`].
///
/// The lifetime ties the catalog to its `Db`; the entries themselves live on
/// the `MdbHandle` and are freed when the `Db` is dropped.
pub struct Catalog<'a> {
    entries: *mut GPtrArray,
    _db: PhantomData<&'a Db>,
}

impl<'a> Catalog<'a> {
    /// Number of entries in the catalog.
    pub fn len(&self) -> usize {
        if self.entries.is_null() {
            0
        } else {
            unsafe { (*self.entries).len as usize }
        }
    }

    /// True if the catalog has no entries.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Iterate over all entries.
    pub fn iter(&self) -> CatalogIter<'_> {
        CatalogIter {
            entries: self.entries,
            idx: 0,
            len: self.len(),
            _cat: PhantomData,
        }
    }

    /// Return entry `idx`, or `None` when out of range.
    pub fn get(&self, idx: usize) -> Option<CatalogEntry<'_>> {
        if idx >= self.len() {
            return None;
        }
        let raw = unsafe { g_ptr_array_index(self.entries, idx) as *mut MdbCatalogEntry };
        if raw.is_null() {
            None
        } else {
            Some(CatalogEntry {
                raw,
                _cat: PhantomData,
            })
        }
    }

    /// Look up an entry by (case-insensitive) name.
    pub fn find_by_name(&self, name: &str) -> Option<CatalogEntry<'_>> {
        let cname = CString::new(name).ok()?;
        // Walk the catalog with a case-insensitive match, mirroring the
        // C helper.
        for entry in self.iter() {
            if entry.name().eq_ignore_ascii_case(name) {
                return Some(entry);
            }
        }
        // Also try the C helper via the handle (handles edge cases like the
        // exact strcasecmp semantics on non-ASCII).
        // Note: we already covered the common case; the C lookup needs an
        // mdb handle which we don't expose here.
        let _ = cname;
        None
    }
}

/// Iterator over a [`Catalog`]'s entries.
pub struct CatalogIter<'a> {
    entries: *mut GPtrArray,
    idx: usize,
    len: usize,
    _cat: PhantomData<&'a ()>,
}

impl<'a> Iterator for CatalogIter<'a> {
    type Item = CatalogEntry<'a>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.idx >= self.len {
            return None;
        }
        let raw = unsafe { g_ptr_array_index(self.entries, self.idx) as *mut MdbCatalogEntry };
        self.idx += 1;
        if raw.is_null() {
            return self.next();
        }
        Some(CatalogEntry {
            raw,
            _cat: PhantomData,
        })
    }
}

/// One entry in the catalog.
pub struct CatalogEntry<'a> {
    raw: *mut MdbCatalogEntry,
    _cat: PhantomData<&'a ()>,
}

impl<'a> CatalogEntry<'a> {
    /// The object's name (borrowed from the entry).
    pub fn name(&self) -> &str {
        unsafe { (*self.raw).name().to_str().unwrap_or("") }
    }

    /// One of the `MDB_TABLE`/`MDB_FORM`/`MDB_QUERY`/... constants.
    pub fn object_type(&self) -> c_int {
        unsafe { (*self.raw).object_type }
    }

    /// Page number (or, for non-table objects, the location of the object).
    pub fn page(&self) -> u64 {
        unsafe { (*self.raw).table_pg as u64 }
    }

    /// True if this is a system table (e.g. `MSysObjects`).
    pub fn is_system(&self) -> bool {
        unsafe { mdb_is_system_table(self.raw) != 0 }
    }

    /// True if this is a user table (non-system MDB_TABLE).
    pub fn is_user_table(&self) -> bool {
        self.object_type() == MDB_TABLE && !self.is_system()
    }

    /// Access the raw entry pointer (for interop with the C API).
    pub fn as_raw(&self) -> *mut MdbCatalogEntry {
        self.raw
    }
}

/* ============================================================ */
/* Table                                                         */
/* ============================================================ */

/// A table whose columns have been read. Frees the underlying `MdbTableDef`
/// on drop.
pub struct Table<'a> {
    raw: *mut MdbTableDef,
    _db: PhantomData<&'a mut Db>,
}

impl<'a> Table<'a> {
    /// Table name.
    pub fn name(&self) -> &str {
        unsafe { (*self.raw).name().to_str().unwrap_or("") }
    }

    /// Number of columns.
    pub fn num_cols(&self) -> u32 {
        unsafe { (*self.raw).num_cols as u32 }
    }

    /// Declared row count (note: this is the count stored in the table
    /// metadata, not the count of rows you'd see by iterating).
    pub fn num_rows(&self) -> u32 {
        unsafe { (*self.raw).num_rows as u32 }
    }

    /// Iterator over the table's columns.
    pub fn columns(&self) -> ColumnsIter<'_> {
        let cols = unsafe { (*self.raw).columns };
        let len = if cols.is_null() {
            0
        } else {
            unsafe { (*cols).len as usize }
        };
        ColumnsIter {
            columns: cols,
            idx: 0,
            len,
            _t: PhantomData,
        }
    }

    /// Start a row scan. The returned `Rows` borrows from `self` mutably;
    /// only one row scan can be active at a time.
    ///
    /// Each call binds one `MDB_BIND_SIZE` (16 KiB) buffer per column. Memo /
    /// OLE columns are read into the same buffer up to `MDB_BIND_SIZE` bytes
    /// (the same behaviour you get from the C `mdb-export` tool).
    pub fn rows(&mut self) -> Rows<'_> {
        let ncols = self.num_cols() as usize;
        let mut bufs: Vec<Box<[u8]>> = Vec::with_capacity(ncols);
        let mut lens: Vec<c_int> = vec![0; ncols];
        for _ in 0..ncols {
            bufs.push(vec![0u8; MDB_BIND_SIZE].into_boxed_slice());
        }
        unsafe {
            for i in 0..ncols {
                mdb_bind_column(
                    self.raw,
                    (i + 1) as c_int,
                    bufs[i].as_mut_ptr() as *mut c_void,
                    &mut lens[i] as *mut c_int,
                );
            }
            mdb_rewind_table(self.raw);
        }
        Rows {
            raw: self.raw,
            bufs,
            lens,
            _t: PhantomData,
        }
    }

    /// Access the raw `MdbTableDef` pointer.
    pub fn as_raw(&self) -> *mut MdbTableDef {
        self.raw
    }
}

impl<'a> Drop for Table<'a> {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { mdb_free_tabledef(self.raw) };
            self.raw = ptr::null_mut();
        }
    }
}

/* ============================================================ */
/* Columns                                                       */
/* ============================================================ */

/// Iterator over [`Column`]s in a [`Table`].
pub struct ColumnsIter<'a> {
    columns: *mut GPtrArray,
    idx: usize,
    len: usize,
    _t: PhantomData<&'a Table<'a>>,
}

impl<'a> Iterator for ColumnsIter<'a> {
    type Item = Column<'a>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.idx >= self.len {
            return None;
        }
        let raw = unsafe { g_ptr_array_index(self.columns, self.idx) as *mut MdbColumn };
        self.idx += 1;
        Some(Column {
            raw,
            _t: PhantomData,
        })
    }
}

/// One column of a [`Table`].
pub struct Column<'a> {
    raw: *mut MdbColumn,
    _t: PhantomData<&'a ()>,
}

impl<'a> Column<'a> {
    /// Column name (borrowed from the underlying `MdbColumn`).
    pub fn name(&self) -> &str {
        unsafe { (*self.raw).name().to_str().unwrap_or("") }
    }

    /// Column type — one of the `MDB_BOOL`/`MDB_INT`/`MDB_TEXT`/... constants.
    pub fn col_type(&self) -> c_int {
        unsafe { (*self.raw).col_type }
    }

    /// Column storage size (in bytes for fixed types, max chars for text).
    pub fn size(&self) -> c_int {
        unsafe { (*self.raw).col_size }
    }

    /// Whether this is a fixed-width column (vs variable-length).
    pub fn is_fixed(&self) -> bool {
        unsafe { (*self.raw).is_fixed != 0 }
    }

    /// Access the raw `MdbColumn` pointer.
    pub fn as_raw(&self) -> *mut MdbColumn {
        self.raw
    }
}

/* ============================================================ */
/* Rows / Row                                                    */
/* ============================================================ */

/// A row iterator. Owns the per-column bind buffers; borrows the [`Table`]
/// mutably so at most one row scan is active at a time.
///
/// Use [`Rows::next_row`] to fetch the next row as a borrowed [`Row<'_>`], or
/// the `Iterator` impl which yields owned `Vec<String>` per row.
pub struct Rows<'a> {
    raw: *mut MdbTableDef,
    bufs: Vec<Box<[u8]>>,
    lens: Vec<c_int>,
    _t: PhantomData<&'a mut Table<'a>>,
}

impl<'a> Rows<'a> {
    /// Fetch the next row. The returned [`Row`] borrows from `self`; you must
    /// drop / finish using it before calling `next_row` again (Rust enforces
    /// this).
    pub fn next_row(&mut self) -> Option<Row<'_>> {
        let rc = unsafe { mdb_fetch_row(self.raw) };
        if rc == 0 {
            None
        } else {
            Some(Row {
                bufs: &self.bufs,
                lens: &self.lens,
            })
        }
    }

    /// Convenience: collect the next row's columns as owned `String`s. Returns
    /// `None` at end-of-table.
    pub fn next_strings(&mut self) -> Option<Vec<String>> {
        self.next_row()
            .map(|r| r.iter().map(|s| s.to_string()).collect())
    }
}

impl<'a> Iterator for Rows<'a> {
    type Item = Vec<String>;
    fn next(&mut self) -> Option<Self::Item> {
        self.next_strings()
    }
}

/// A view of the most recently fetched row. Lifetime borrows the `Rows`
/// iterator, so the view is invalidated by the next fetch.
pub struct Row<'a> {
    bufs: &'a [Box<[u8]>],
    lens: &'a [c_int],
}

impl<'a> Row<'a> {
    /// Number of columns in the row.
    pub fn len(&self) -> usize {
        self.bufs.len()
    }

    /// True if the row has no columns (only possible on degenerate tables).
    pub fn is_empty(&self) -> bool {
        self.bufs.is_empty()
    }

    /// Borrowed value of column `idx`, or `None` if `idx` is out of range.
    ///
    /// The bound buffer contains a NUL-terminated, formatted string (the
    /// `mdb_*` C API formats values into the buffer per the column type).
    /// We slice it to `lens[idx]` bytes and interpret as UTF-8; non-UTF-8
    /// bytes are returned as `""`.
    pub fn get(&self, idx: usize) -> Option<&str> {
        let buf = self.bufs.get(idx)?;
        let len = *self.lens.get(idx)? as usize;
        // Some columns NUL-terminate within `len`; trim to the first NUL.
        let upper = std::cmp::min(len, buf.len());
        let slice = &buf[..upper];
        let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
        Some(std::str::from_utf8(&slice[..end]).unwrap_or(""))
    }

    /// Iterate column values.
    pub fn iter(&self) -> RowIter<'_> {
        RowIter { row: self, idx: 0 }
    }
}

/// Iterator over column values in a [`Row`].
pub struct RowIter<'a> {
    row: &'a Row<'a>,
    idx: usize,
}

impl<'a> Iterator for RowIter<'a> {
    type Item = &'a str;
    fn next(&mut self) -> Option<Self::Item> {
        let s = self.row.get(self.idx)?;
        self.idx += 1;
        Some(s)
    }
}

/* ============================================================ */
/* SQL wrapper                                                   */
/* ============================================================ */

use crate::sql::mdbsql::{
    mdb_sql_close, mdb_sql_exit, mdb_sql_fetch_row, mdb_sql_init, mdb_sql_open, mdb_sql_run_query,
    MdbSQL, MdbSQLColumn,
};

/// A SQL engine session. Owns the `MdbSQL` state and the underlying `MdbHandle`
/// (via `mdb_sql_exit` on drop).
///
/// # Example
/// ```no_run
/// let mut sql = mdbtools::safe::Sql::open("tests/data/nwind.mdb").unwrap();
/// let mut rows = sql.query("select CustomerID, CompanyName from Customers").unwrap();
/// while let Some(row) = rows.next_row() {
///     println!("{} | {}", row.get(0).unwrap_or(""), row.get(1).unwrap_or(""));
/// }
/// ```
pub struct Sql {
    raw: *mut MdbSQL,
}

impl Sql {
    /// Create an SQL session and open the given database file.
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let p = path.as_ref();
        let s = p.to_str().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "path is not valid UTF-8")
        })?;
        let cpath = CString::new(s)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains NUL byte"))?;
        let raw = unsafe { mdb_sql_init() };
        if raw.is_null() {
            return Err(io::Error::other("mdb_sql_init returned NULL"));
        }
        let h = unsafe { mdb_sql_open(raw, cpath.as_ptr() as *mut c_char) };
        if h.is_null() {
            unsafe { mdb_sql_exit(raw) };
            return Err(io::Error::other(format!(
                "mdb_sql_open failed for `{}`",
                p.display()
            )));
        }
        Ok(Sql { raw })
    }

    /// Run a query. Returns a `SqlRows` iterator over the result set, or
    /// `None` if the query failed to parse/bind.
    pub fn query(&mut self, sql_text: &str) -> Option<SqlRows<'_>> {
        let q = CString::new(sql_text).ok()?;
        let res = unsafe { mdb_sql_run_query(self.raw, q.as_ptr() as *const gchar) };
        if res.is_null() {
            return None;
        }
        // After a successful query, sql.cur_table is the result-set table
        // and sql.columns + sql.bound_values describe the bound output
        // buffers.
        unsafe {
            let s = &*self.raw;
            if s.cur_table.is_null() {
                return None;
            }
        }
        Some(SqlRows {
            sql: self.raw,
            _s: PhantomData,
        })
    }

    /// Access the raw `MdbSQL` pointer.
    pub fn as_raw(&self) -> *mut MdbSQL {
        self.raw
    }
}

impl Drop for Sql {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            // mdb_sql_close closes the handle if open; mdb_sql_exit frees
            // the rest. mdb_sql_exit also calls mdb_close internally when
            // mdb is non-null, so just call exit.
            unsafe { mdb_sql_exit(self.raw) };
            self.raw = ptr::null_mut();
        }
    }
}

/// Iterator over rows from a [`Sql::query`].
pub struct SqlRows<'a> {
    sql: *mut MdbSQL,
    _s: PhantomData<&'a mut Sql>,
}

impl<'a> SqlRows<'a> {
    /// Number of columns in the result set.
    pub fn num_columns(&self) -> usize {
        unsafe { (*self.sql).num_columns as usize }
    }

    /// Name of column `idx`, or `None` if out of range.
    pub fn column_name(&self, idx: usize) -> Option<&str> {
        unsafe {
            let s = &*self.sql;
            if idx >= s.num_columns as usize {
                return None;
            }
            let col = g_ptr_array_index(s.columns, idx) as *const MdbSQLColumn;
            if col.is_null() {
                return None;
            }
            Some(cstr_to_str((*col).name))
        }
    }

    /// Fetch the next row of the result set, or `None` at the end.
    pub fn next_row(&mut self) -> Option<SqlRow<'_>> {
        unsafe {
            let cur = (*self.sql).cur_table;
            if cur.is_null() {
                return None;
            }
            let rc = mdb_sql_fetch_row(self.sql, cur);
            if rc == 0 {
                None
            } else {
                Some(SqlRow {
                    sql: self.sql,
                    _r: PhantomData,
                })
            }
        }
    }
}

impl<'a> Drop for SqlRows<'a> {
    fn drop(&mut self) {
        // Close the result set so the engine is ready for the next query.
        // (mdb_sql_close closes the *file*; here we just reset the result
        // set.)
        unsafe {
            // mdb_sql_reset is the canonical reset; call via the public
            // re-export.
            crate::sql::mdbsql::mdb_sql_reset(self.sql);
        }
    }
}

/// A SQL result row. Borrows from the [`SqlRows`] iterator.
pub struct SqlRow<'a> {
    sql: *mut MdbSQL,
    _r: PhantomData<&'a ()>,
}

impl<'a> SqlRow<'a> {
    /// Number of columns.
    pub fn len(&self) -> usize {
        unsafe { (*self.sql).num_columns as usize }
    }

    /// True if there are no columns.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Get column `idx` as a `&str`. The SQL engine binds each column to a
    /// `bound_values` slot; we read it as a NUL-terminated C string.
    pub fn get(&self, idx: usize) -> Option<&str> {
        unsafe {
            let s = &*self.sql;
            if idx >= s.num_columns as usize {
                return None;
            }
            let p = g_ptr_array_index(s.bound_values, idx) as *const c_char;
            if p.is_null() {
                return Some("");
            }
            Some(cstr_to_str(p))
        }
    }

    /// Iterate column values.
    pub fn iter(&self) -> SqlRowIter<'_> {
        SqlRowIter { row: self, idx: 0 }
    }
}

/// Iterator over column values in a [`SqlRow`].
pub struct SqlRowIter<'a> {
    row: &'a SqlRow<'a>,
    idx: usize,
}

impl<'a> Iterator for SqlRowIter<'a> {
    type Item = &'a str;
    fn next(&mut self) -> Option<Self::Item> {
        let v = self.row.get(self.idx)?;
        self.idx += 1;
        Some(v)
    }
}

/* ============================================================ */
/* Compile-fail lifetime smoke tests (doctest)                   */
/* ============================================================ */

/// Compile-fail: a `Table` borrows from its `Db`, so the `Db` must outlive it.
///
/// ```compile_fail
/// use mdbtools::safe::Db;
/// let mut db = Db::open("tests/data/nwind.mdb").unwrap();
/// let t = db.read_table("Customers").unwrap();
/// drop(db); // <-- borrow checker rejects: t still borrows db
/// let _ = t.num_cols();
/// ```
///
/// Compile-fail: a `Rows` iterator mutably borrows its `Table`; you can't
/// open a second one or drop the table while it's live.
///
/// ```compile_fail
/// use mdbtools::safe::Db;
/// let mut db = Db::open("tests/data/nwind.mdb").unwrap();
/// let mut t = db.read_table("Customers").unwrap();
/// let r1 = t.rows();
/// let r2 = t.rows(); // <-- two mutable borrows of t
/// let _ = (r1, r2);
/// ```
#[allow(dead_code)]
struct _LifetimeDocstring;
