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
use std::iter::FusedIterator;
use std::marker::PhantomData;
use std::os::raw::{c_char, c_void};
use std::path::Path;
use std::ptr::NonNull;

use crate::libmdb::catalog::{mdb_catalog_entry, mdb_read_catalog};
use crate::libmdb::data::{mdb_bind_column, mdb_fetch_row, mdb_rewind_table};
use crate::libmdb::fakeglib::{c_str_bytes, g_ptr_array_item, GPtrArray};
use crate::libmdb::file::{mdb_close, mdb_open, mdb_read_pg};
use crate::libmdb::table::{
    mdb_column, mdb_free_tabledef, mdb_is_system_table, mdb_read_columns, mdb_read_table_by_name,
};
use crate::mdbtools::{
    MdbCatalogEntry, MdbColumn, MdbFileFlags, MdbHandle, MdbTableDef, MDB_BIND_SIZE, MDB_TABLE,
};

/// Helper: convert a C-string field (e.g. `[c_char; N]` array) to a borrowed
/// `&str`. Returns `""` on non-UTF-8.
#[inline]
fn cstr_to_str<'a>(p: *const c_char) -> &'a str {
    if p.is_null() {
        return "";
    }
    unsafe { std::str::from_utf8(c_str_bytes(p)).unwrap_or("") }
}

#[inline]
fn ptr_array_len(array: NonNull<GPtrArray>) -> usize {
    unsafe { array.as_ref().len as usize }
}

#[inline]
fn ptr_array_item<T>(array: NonNull<GPtrArray>, idx: usize) -> Option<NonNull<T>> {
    NonNull::new(unsafe { g_ptr_array_item::<T>(array.as_ptr(), idx) })
}

/// Owned catalog metadata detached from the raw MDB handle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogObject {
    pub name: String,
    pub object_type: i32,
    pub page: u64,
    pub is_system: bool,
}

impl CatalogObject {
    pub fn is_user_table(&self) -> bool {
        self.object_type == MDB_TABLE && !self.is_system
    }
}

/// Owned column metadata detached from the raw table definition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnInfo {
    pub name: String,
    pub col_type: i32,
    pub size: i32,
    pub is_fixed: bool,
}

/// Owned table metadata detached from the raw table definition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableInfo {
    pub name: String,
    pub num_rows: u32,
    pub columns: Vec<ColumnInfo>,
}

/// Owned row values detached from MDB bind buffers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowRecord {
    pub values: Vec<String>,
}

impl RowRecord {
    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub fn get(&self, idx: usize) -> Option<&str> {
        self.values.get(idx).map(String::as_str)
    }

    pub fn iter(&self) -> RowRecordIter<'_> {
        RowRecordIter {
            values: self.values.iter(),
        }
    }

    pub fn into_values(self) -> Vec<String> {
        self.values
    }
}

/// Iterator over values in an owned [`RowRecord`].
#[derive(Debug)]
pub struct RowRecordIter<'a> {
    values: std::slice::Iter<'a, String>,
}

impl<'a> Iterator for RowRecordIter<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        self.values.next().map(String::as_str)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.values.size_hint()
    }
}

impl ExactSizeIterator for RowRecordIter<'_> {}
impl FusedIterator for RowRecordIter<'_> {}

impl<'a> IntoIterator for &'a RowRecord {
    type Item = &'a str;
    type IntoIter = RowRecordIter<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// Owned table metadata plus all rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableData {
    pub info: TableInfo,
    pub rows: Vec<RowRecord>,
}

impl TableData {
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn column_names(&self) -> impl Iterator<Item = &str> {
        self.info.columns.iter().map(|column| column.name.as_str())
    }

    pub fn rows(&self) -> std::slice::Iter<'_, RowRecord> {
        self.rows.iter()
    }

    pub fn column_index(&self, name: &str) -> Option<usize> {
        self.info
            .columns
            .iter()
            .position(|column| column.name.eq_ignore_ascii_case(name))
    }

    pub fn row_value<'a>(&'a self, row: &'a RowRecord, column: &str) -> Option<&'a str> {
        row.get(self.column_index(column)?)
    }

    pub fn get(&self, row: usize, column: &str) -> Option<&str> {
        self.row_value(self.rows.get(row)?, column)
    }
}

impl<'a> IntoIterator for &'a TableData {
    type Item = &'a RowRecord;
    type IntoIter = std::slice::Iter<'a, RowRecord>;

    fn into_iter(self) -> Self::IntoIter {
        self.rows()
    }
}

/* ============================================================ */
/* Db                                                            */
/* ============================================================ */

/// An open MDB database. Owns the underlying `*mut MdbHandle` and closes it
/// on `Drop`.
///
/// `Db` is intentionally `!Send`/`!Sync` (because `*mut MdbHandle` is) — the
/// underlying C state machine is not thread-safe.
#[derive(Debug)]
pub struct Db {
    raw: NonNull<MdbHandle>,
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
        Ok(Db {
            raw: NonNull::new(raw).expect("mdb_open returned non-null"),
        })
    }

    /// Wrap an already-opened raw handle.
    ///
    /// # Safety
    /// `raw` must be a non-null pointer obtained from a `mdb_*` call and not
    /// already owned by another `Db`. On drop, `mdb_close` will be called.
    pub unsafe fn from_raw(raw: *mut MdbHandle) -> Self {
        Db {
            raw: NonNull::new(raw).expect("Db::from_raw received NULL"),
        }
    }

    #[inline]
    fn raw_ptr(&self) -> *mut MdbHandle {
        self.raw.as_ptr()
    }

    #[inline]
    fn handle(&self) -> &MdbHandle {
        unsafe { self.raw.as_ref() }
    }

    /// The Jet/ACCDB version of the file.
    ///
    /// `MDB_VER_JET3 = 0`, `MDB_VER_JET4 = 1`, etc.
    pub fn jet_version(&self) -> u32 {
        unsafe { (*self.handle().f).jet_version }
    }

    /// Read `page` into the database handle's page buffer and return it.
    pub fn read_page(&mut self, page: u64) -> io::Result<&[u8]> {
        let rc = unsafe { mdb_read_pg(self.raw_ptr(), page as u64) };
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
        &self.handle().pg_buf
    }

    /// Read the catalog of objects of `obj_type`. Pass `MDB_ANY` for all
    /// objects, or `MDB_TABLE` for user + system tables.
    ///
    /// The returned `Catalog` borrows from `self`; you can iterate its
    /// entries, look up by name, etc.
    pub fn read_catalog(&mut self, obj_type: i32) -> Option<Catalog<'_>> {
        if !unsafe { mdb_read_catalog(self.raw_ptr(), obj_type) } {
            return None;
        }
        Some(Catalog {
            mdb: self.raw_ptr(),
            _db: PhantomData,
        })
    }

    /// Read catalog objects into owned Rust metadata.
    pub fn catalog_objects(&mut self, obj_type: i32) -> io::Result<Vec<CatalogObject>> {
        let catalog = self
            .read_catalog(obj_type)
            .ok_or_else(|| io::Error::other("mdb_read_catalog returned NULL"))?;
        Ok((&catalog).into_iter().map(|entry| entry.info()).collect())
    }

    /// Read user table catalog entries into owned Rust metadata.
    pub fn user_tables(&mut self) -> io::Result<Vec<CatalogObject>> {
        Ok(self
            .catalog_objects(MDB_TABLE)?
            .into_iter()
            .filter(CatalogObject::is_user_table)
            .collect())
    }

    /// Look up a user/system table by name and read its columns. Returns
    /// `None` if no such table exists.
    ///
    /// Takes `&mut self` because the underlying handle's "current row" state
    /// is shared; only one `Table` (and its `Rows` iterator) can be active at
    /// a time.
    pub fn read_table(&mut self, name: &str) -> Option<Table<'_>> {
        self.try_read_table(name).ok()
    }

    /// Look up a user/system table by name and read its columns.
    pub fn try_read_table(&mut self, name: &str) -> io::Result<Table<'_>> {
        let cname = CString::new(name).map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidInput, "table name contains NUL byte")
        })?;
        let raw =
            unsafe { mdb_read_table_by_name(self.raw_ptr(), cname.as_ptr().cast_mut(), MDB_TABLE) };
        let raw = NonNull::new(raw).ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, format!("table `{name}` not found"))
        })?;
        if unsafe { !mdb_read_columns(raw.as_ptr()) } {
            // free the partial table so we don't leak
            unsafe { mdb_free_tabledef(raw.as_ptr()) };
            return Err(io::Error::other(format!(
                "failed to read columns for table `{name}`"
            )));
        }
        Ok(Table {
            raw,
            _db: PhantomData,
        })
    }

    /// Read a table definition into owned Rust metadata.
    pub fn table_info(&mut self, name: &str) -> Option<TableInfo> {
        self.try_table_info(name).ok()
    }

    /// Read a table definition into owned Rust metadata.
    pub fn try_table_info(&mut self, name: &str) -> io::Result<TableInfo> {
        Ok(self.try_read_table(name)?.info())
    }

    /// Read a whole table into owned Rust metadata and row values.
    pub fn table_data(&mut self, name: &str) -> Option<TableData> {
        self.try_table_data(name).ok()
    }

    /// Read a whole table into owned Rust metadata and row values.
    pub fn try_table_data(&mut self, name: &str) -> io::Result<TableData> {
        Ok(self.try_read_table(name)?.read_all())
    }

    /// Read metadata for all user tables.
    pub fn user_table_infos(&mut self) -> io::Result<Vec<TableInfo>> {
        let table_names: Vec<String> = self
            .user_tables()?
            .into_iter()
            .map(|table| table.name)
            .collect();
        table_names
            .iter()
            .map(|name| self.try_table_info(name))
            .collect()
    }

    /// Access the raw handle (for code that needs to drop into the C API).
    pub fn as_raw(&self) -> *mut MdbHandle {
        self.raw_ptr()
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        unsafe { mdb_close(self.raw_ptr()) };
    }
}

/* ============================================================ */
/* Catalog                                                       */
/* ============================================================ */

/// A borrowed view of the database catalog returned by [`Db::read_catalog`].
///
/// The lifetime ties the catalog to its `Db`; the entries themselves live on
/// the `MdbHandle` and are freed when the `Db` is dropped.
#[derive(Debug)]
pub struct Catalog<'a> {
    mdb: *const MdbHandle,
    _db: PhantomData<&'a Db>,
}

impl<'a> Catalog<'a> {
    /// Number of entries in the catalog.
    pub fn len(&self) -> usize {
        unsafe { (*self.mdb).catalog.len() }
    }

    /// True if the catalog has no entries.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Iterate over all entries.
    pub fn iter(&self) -> CatalogIter<'_> {
        CatalogIter {
            mdb: self.mdb,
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
        let raw = NonNull::new(unsafe { mdb_catalog_entry(&(*self.mdb).catalog, idx) })?;
        Some(CatalogEntry {
            raw,
            _cat: PhantomData,
        })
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

impl<'a, 'b> IntoIterator for &'b Catalog<'a> {
    type Item = CatalogEntry<'b>;
    type IntoIter = CatalogIter<'b>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// Iterator over a [`Catalog`]'s entries.
#[derive(Debug)]
pub struct CatalogIter<'a> {
    mdb: *const MdbHandle,
    idx: usize,
    len: usize,
    _cat: PhantomData<&'a ()>,
}

impl<'a> Iterator for CatalogIter<'a> {
    type Item = CatalogEntry<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        while self.idx < self.len {
            let raw = NonNull::new(unsafe { mdb_catalog_entry(&(*self.mdb).catalog, self.idx) });
            self.idx += 1;
            if let Some(raw) = raw {
                return Some(CatalogEntry {
                    raw,
                    _cat: PhantomData,
                });
            }
        }
        None
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, Some(self.len.saturating_sub(self.idx)))
    }
}

impl FusedIterator for CatalogIter<'_> {}

/// One entry in the catalog.
#[derive(Debug)]
pub struct CatalogEntry<'a> {
    raw: NonNull<MdbCatalogEntry>,
    _cat: PhantomData<&'a ()>,
}

impl<'a> CatalogEntry<'a> {
    #[inline]
    fn entry(&self) -> &MdbCatalogEntry {
        unsafe { self.raw.as_ref() }
    }

    /// The object's name (borrowed from the entry).
    pub fn name(&self) -> &str {
        self.entry().name().to_str().unwrap_or("")
    }

    /// One of the `MDB_TABLE`/`MDB_FORM`/`MDB_QUERY`/... constants.
    pub fn object_type(&self) -> i32 {
        self.entry().object_type
    }

    /// Page number (or, for non-table objects, the location of the object).
    pub fn page(&self) -> u64 {
        self.entry().table_pg as u64
    }

    /// True if this is a system table (e.g. `MSysObjects`).
    pub fn is_system(&self) -> bool {
        unsafe { mdb_is_system_table(self.raw.as_ptr()) != 0 }
    }

    /// True if this is a user table (non-system MDB_TABLE).
    pub fn is_user_table(&self) -> bool {
        self.object_type() == MDB_TABLE && !self.is_system()
    }

    /// Return owned metadata for this catalog entry.
    pub fn info(&self) -> CatalogObject {
        CatalogObject {
            name: self.name().to_owned(),
            object_type: self.object_type(),
            page: self.page(),
            is_system: self.is_system(),
        }
    }

    /// Access the raw entry pointer (for interop with the C API).
    pub fn as_raw(&self) -> *mut MdbCatalogEntry {
        self.raw.as_ptr()
    }
}

/* ============================================================ */
/* Table                                                         */
/* ============================================================ */

/// A table whose columns have been read. Frees the underlying `MdbTableDef`
/// on drop.
#[derive(Debug)]
pub struct Table<'a> {
    raw: NonNull<MdbTableDef>,
    _db: PhantomData<&'a mut Db>,
}

impl<'a> Table<'a> {
    #[inline]
    fn raw_ptr(&self) -> *mut MdbTableDef {
        self.raw.as_ptr()
    }

    #[inline]
    fn table(&self) -> &MdbTableDef {
        unsafe { self.raw.as_ref() }
    }

    /// Table name.
    pub fn name(&self) -> &str {
        self.table().name().to_str().unwrap_or("")
    }

    /// Number of columns.
    pub fn num_cols(&self) -> u32 {
        self.table().num_cols as u32
    }

    /// Declared row count (note: this is the count stored in the table
    /// metadata, not the count of rows you'd see by iterating).
    pub fn num_rows(&self) -> u32 {
        self.table().num_rows as u32
    }

    /// Iterator over the table's columns.
    pub fn columns(&self) -> ColumnsIter<'_> {
        let t = self.table() as *const MdbTableDef;
        let len = unsafe { (*t).columns.len() };
        ColumnsIter {
            table: t,
            idx: 0,
            len,
            _t: PhantomData,
        }
    }

    /// Return owned metadata for this table and its columns.
    pub fn info(&self) -> TableInfo {
        TableInfo {
            name: self.name().to_owned(),
            num_rows: self.num_rows(),
            columns: self.into_iter().map(|column| column.info()).collect(),
        }
    }

    /// Read all rows as owned records.
    pub fn read_all_records(&mut self) -> Vec<RowRecord> {
        self.rows().map(|values| RowRecord { values }).collect()
    }

    /// Read metadata and all rows into an owned table snapshot.
    pub fn read_all(&mut self) -> TableData {
        let info = self.info();
        let rows = self.read_all_records();
        TableData { info, rows }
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
        let mut lens: Vec<i32> = vec![0; ncols];
        for _ in 0..ncols {
            bufs.push(vec![0u8; MDB_BIND_SIZE].into_boxed_slice());
        }
        unsafe {
            for (i, (buf, len)) in bufs.iter_mut().zip(lens.iter_mut()).enumerate() {
                mdb_bind_column(
                    self.raw_ptr(),
                    (i + 1) as i32,
                    buf.as_mut_ptr().cast::<c_void>(),
                    std::ptr::from_mut(len),
                );
            }
            mdb_rewind_table(self.raw_ptr());
        }
        Rows {
            raw: self.raw,
            bufs,
            lens,
            exhausted: false,
            _t: PhantomData,
        }
    }

    /// Access the raw `MdbTableDef` pointer.
    pub fn as_raw(&self) -> *mut MdbTableDef {
        self.raw_ptr()
    }
}

impl<'a, 'b> IntoIterator for &'b Table<'a> {
    type Item = Column<'b>;
    type IntoIter = ColumnsIter<'b>;

    fn into_iter(self) -> Self::IntoIter {
        self.columns()
    }
}

impl<'a> Drop for Table<'a> {
    fn drop(&mut self) {
        unsafe { mdb_free_tabledef(self.raw_ptr()) };
    }
}

/* ============================================================ */
/* Columns                                                       */
/* ============================================================ */

/// Iterator over [`Column`]s in a [`Table`].
#[derive(Debug)]
pub struct ColumnsIter<'a> {
    table: *const MdbTableDef,
    idx: usize,
    len: usize,
    _t: PhantomData<&'a Table<'a>>,
}

impl<'a> Iterator for ColumnsIter<'a> {
    type Item = Column<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        while self.idx < self.len {
            let raw = unsafe { mdb_column(&(*self.table).columns, self.idx) };
            self.idx += 1;
            if let Some(raw) = NonNull::new(raw) {
                return Some(Column {
                    raw,
                    _t: PhantomData,
                });
            }
        }
        None
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, Some(self.len.saturating_sub(self.idx)))
    }
}

impl FusedIterator for ColumnsIter<'_> {}

/// One column of a [`Table`].
#[derive(Debug)]
pub struct Column<'a> {
    raw: NonNull<MdbColumn>,
    _t: PhantomData<&'a ()>,
}

impl<'a> Column<'a> {
    #[inline]
    fn column(&self) -> &MdbColumn {
        unsafe { self.raw.as_ref() }
    }

    /// Column name (borrowed from the underlying `MdbColumn`).
    pub fn name(&self) -> &str {
        self.column().name().to_str().unwrap_or("")
    }

    /// Column type — one of the `MDB_BOOL`/`MDB_INT`/`MDB_TEXT`/... constants.
    pub fn col_type(&self) -> i32 {
        self.column().col_type
    }

    /// Column storage size (in bytes for fixed types, max chars for text).
    pub fn size(&self) -> i32 {
        self.column().col_size
    }

    /// Current column number in table order, excluding deleted columns.
    pub fn col_num(&self) -> i32 {
        self.column().col_num
    }

    /// Whether this is a fixed-width column (vs variable-length).
    pub fn is_fixed(&self) -> bool {
        self.column().is_fixed != 0
    }

    /// Return owned metadata for this column.
    pub fn info(&self) -> ColumnInfo {
        ColumnInfo {
            name: self.name().to_owned(),
            col_type: self.col_type(),
            size: self.size(),
            is_fixed: self.is_fixed(),
        }
    }

    /// Access the raw `MdbColumn` pointer.
    pub fn as_raw(&self) -> *mut MdbColumn {
        self.raw.as_ptr()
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
#[derive(Debug)]
pub struct Rows<'a> {
    raw: NonNull<MdbTableDef>,
    bufs: Vec<Box<[u8]>>,
    lens: Vec<i32>,
    exhausted: bool,
    _t: PhantomData<&'a mut Table<'a>>,
}

impl<'a> Rows<'a> {
    /// Fetch the next row. The returned [`Row`] borrows from `self`; you must
    /// drop / finish using it before calling `next_row` again (Rust enforces
    /// this).
    pub fn next_row(&mut self) -> Option<Row<'_>> {
        if self.exhausted {
            return None;
        }
        let rc = unsafe { mdb_fetch_row(self.raw.as_ptr()) };
        if rc == 0 {
            self.exhausted = true;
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
        self.next_row().map(|row| row.to_strings())
    }

    /// Convenience: collect the next row as an owned [`RowRecord`].
    pub fn next_record(&mut self) -> Option<RowRecord> {
        self.next_row().map(|row| row.to_record())
    }
}

impl<'a> Iterator for Rows<'a> {
    type Item = Vec<String>;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_strings()
    }
}

impl FusedIterator for Rows<'_> {}

/// A view of the most recently fetched row. Lifetime borrows the `Rows`
/// iterator, so the view is invalidated by the next fetch.
#[derive(Debug)]
pub struct Row<'a> {
    bufs: &'a [Box<[u8]>],
    lens: &'a [i32],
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

    /// Copy this borrowed row into owned strings.
    pub fn to_strings(&self) -> Vec<String> {
        self.iter().map(str::to_owned).collect()
    }

    /// Copy this borrowed row into an owned [`RowRecord`].
    pub fn to_record(&self) -> RowRecord {
        RowRecord {
            values: self.to_strings(),
        }
    }
}

impl<'a, 'b> IntoIterator for &'b Row<'a> {
    type Item = &'b str;
    type IntoIter = RowIter<'b>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// Iterator over column values in a [`Row`].
#[derive(Debug)]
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

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = self.row.len().saturating_sub(self.idx);
        (remaining, Some(remaining))
    }
}

impl ExactSizeIterator for RowIter<'_> {}
impl FusedIterator for RowIter<'_> {}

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
#[derive(Debug)]
pub struct Sql {
    raw: NonNull<MdbSQL>,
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
        let h = unsafe { mdb_sql_open(raw, cpath.as_ptr().cast_mut()) };
        if h.is_null() {
            unsafe { mdb_sql_exit(raw) };
            return Err(io::Error::other(format!(
                "mdb_sql_open failed for `{}`",
                p.display()
            )));
        }
        Ok(Sql {
            raw: NonNull::new(raw).expect("mdb_sql_init returned non-null"),
        })
    }

    #[inline]
    fn raw_ptr(&self) -> *mut MdbSQL {
        self.raw.as_ptr()
    }

    #[inline]
    fn sql(&self) -> &MdbSQL {
        unsafe { self.raw.as_ref() }
    }

    /// Run a query. Returns a `SqlRows` iterator over the result set, or
    /// `None` if the query failed to parse/bind.
    pub fn query(&mut self, sql_text: &str) -> Option<SqlRows<'_>> {
        self.try_query(sql_text).ok()
    }

    /// Run a query and return an error when the query cannot be prepared.
    pub fn try_query(&mut self, sql_text: &str) -> io::Result<SqlRows<'_>> {
        let q = CString::new(sql_text).map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidInput, "SQL text contains NUL byte")
        })?;
        let res = unsafe { mdb_sql_run_query(self.raw_ptr(), q.as_ptr().cast()) };
        if res.is_null() {
            return Err(io::Error::other("mdb_sql_run_query returned NULL"));
        }
        // After a successful query, sql.cur_table is the result-set table
        // and sql.columns + sql.bound_values describe the bound output
        // buffers.
        if self.sql().cur_table.is_null() {
            return Err(io::Error::other("query did not produce a result table"));
        }
        Ok(SqlRows {
            sql: self.raw,
            exhausted: false,
            _s: PhantomData,
        })
    }

    /// Access the raw `MdbSQL` pointer.
    pub fn as_raw(&self) -> *mut MdbSQL {
        self.raw_ptr()
    }
}

impl Drop for Sql {
    fn drop(&mut self) {
        // mdb_sql_close closes the handle if open; mdb_sql_exit frees
        // the rest. mdb_sql_exit also calls mdb_close internally when
        // mdb is non-null, so just call exit.
        unsafe { mdb_sql_exit(self.raw_ptr()) };
    }
}

/// Iterator over rows from a [`Sql::query`].
#[derive(Debug)]
pub struct SqlRows<'a> {
    sql: NonNull<MdbSQL>,
    exhausted: bool,
    _s: PhantomData<&'a mut Sql>,
}

impl<'a> SqlRows<'a> {
    #[inline]
    fn sql(&self) -> &MdbSQL {
        unsafe { self.sql.as_ref() }
    }

    /// Number of columns in the result set.
    pub fn num_columns(&self) -> usize {
        self.sql().num_columns as usize
    }

    /// Name of column `idx`, or `None` if out of range.
    pub fn column_name(&self, idx: usize) -> Option<&str> {
        let s = self.sql();
        if idx >= s.num_columns as usize {
            return None;
        }
        let col = ptr_array_item::<MdbSQLColumn>(NonNull::new(s.columns)?, idx)?;
        std::str::from_utf8(unsafe { col.as_ref().name_bytes() }).ok()
    }

    /// Iterate result column names.
    pub fn column_names(&self) -> SqlColumnNames<'_> {
        SqlColumnNames {
            rows: self,
            idx: 0,
            len: self.num_columns(),
        }
    }

    /// Fetch the next row of the result set, or `None` at the end.
    pub fn next_row(&mut self) -> Option<SqlRow<'_>> {
        if self.exhausted {
            return None;
        }
        let cur = self.sql().cur_table;
        if cur.is_null() {
            self.exhausted = true;
            return None;
        }
        let rc = unsafe { mdb_sql_fetch_row(self.sql.as_ptr(), cur) };
        if rc == 0 {
            self.exhausted = true;
            None
        } else {
            Some(SqlRow {
                sql: self.sql,
                _r: PhantomData,
            })
        }
    }

    /// Convenience: collect the next SQL result row as owned `String`s.
    pub fn next_strings(&mut self) -> Option<Vec<String>> {
        self.next_row().map(|row| row.to_strings())
    }

    /// Convenience: collect the next SQL result row as an owned [`RowRecord`].
    pub fn next_record(&mut self) -> Option<RowRecord> {
        self.next_row().map(|row| row.to_record())
    }
}

impl<'a> Iterator for SqlRows<'a> {
    type Item = Vec<String>;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_strings()
    }
}

impl FusedIterator for SqlRows<'_> {}

/// Iterator over SQL result column names.
#[derive(Debug)]
pub struct SqlColumnNames<'a> {
    rows: &'a SqlRows<'a>,
    idx: usize,
    len: usize,
}

impl<'a> Iterator for SqlColumnNames<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        let name = self.rows.column_name(self.idx)?;
        self.idx += 1;
        Some(name)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = self.len.saturating_sub(self.idx);
        (remaining, Some(remaining))
    }
}

impl ExactSizeIterator for SqlColumnNames<'_> {}
impl FusedIterator for SqlColumnNames<'_> {}

impl<'a> Drop for SqlRows<'a> {
    fn drop(&mut self) {
        // Close the result set so the engine is ready for the next query.
        // (mdb_sql_close closes the *file*; here we just reset the result
        // set.)
        unsafe {
            // mdb_sql_reset is the canonical reset; call via the public
            // re-export.
            crate::sql::mdbsql::mdb_sql_reset(self.sql.as_ptr());
        }
    }
}

/// A SQL result row. Borrows from the [`SqlRows`] iterator.
#[derive(Debug)]
pub struct SqlRow<'a> {
    sql: NonNull<MdbSQL>,
    _r: PhantomData<&'a ()>,
}

impl<'a> SqlRow<'a> {
    #[inline]
    fn sql(&self) -> &MdbSQL {
        unsafe { self.sql.as_ref() }
    }

    /// Number of columns.
    pub fn len(&self) -> usize {
        self.sql().num_columns as usize
    }

    /// True if there are no columns.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Get column `idx` as a `&str`. The SQL engine binds each column to a
    /// `bound_values` slot; we read it as a NUL-terminated C string.
    pub fn get(&self, idx: usize) -> Option<&str> {
        let s = self.sql();
        if idx >= s.num_columns as usize {
            return None;
        }
        let p = ptr_array_item::<c_char>(NonNull::new(s.bound_values)?, idx)?.as_ptr();
        if p.is_null() {
            return Some("");
        }
        Some(cstr_to_str(p))
    }

    /// Iterate column values.
    pub fn iter(&self) -> SqlRowIter<'_> {
        SqlRowIter { row: self, idx: 0 }
    }

    /// Copy this borrowed SQL result row into owned strings.
    pub fn to_strings(&self) -> Vec<String> {
        self.iter().map(str::to_owned).collect()
    }

    /// Copy this borrowed SQL result row into an owned [`RowRecord`].
    pub fn to_record(&self) -> RowRecord {
        RowRecord {
            values: self.to_strings(),
        }
    }
}

impl<'a, 'b> IntoIterator for &'b SqlRow<'a> {
    type Item = &'b str;
    type IntoIter = SqlRowIter<'b>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// Iterator over column values in a [`SqlRow`].
#[derive(Debug)]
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

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = self.row.len().saturating_sub(self.idx);
        (remaining, Some(remaining))
    }
}

impl ExactSizeIterator for SqlRowIter<'_> {}
impl FusedIterator for SqlRowIter<'_> {}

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
