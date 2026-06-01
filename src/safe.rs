//! Safe, lifetime-checked Rust API over the raw-pointer `mdb_*` core.
//!
//! This module wraps the now-mostly-safe `mdb_*` API in lifetime-parameterized
//! types. Owners hold their resource in an `Option<Box<…>>` and free it once on
//! `Drop`; views hold real `&'a` references into their parent:
//!
//! ```text
//!   Db                       (owns Box<MdbHandle>, drops via mdb_close)
//!   └── Catalog<'a>          (borrows &MdbHandle)
//!   │     └── CatalogEntry<'a>  (borrows &MdbCatalogEntry)
//!   └── Table<'a>            (owns Box<MdbTableDef> + borrows &mut MdbHandle;
//!   │                         drops via mdb_free_tabledef)
//!         ├── Column<'a>     (borrows &MdbColumn)
//!         └── Rows<'a>       (borrows &mut MdbHandle + &mut MdbTableDef)
//!               └── Row<'a>  (borrows &MdbTableDef; tied to next fetch)
//! ```
//!
//! The remaining `unsafe` is confined to owner boundaries: `Box::from_raw` /
//! `Box::into_raw` paired with the two `unsafe fn`s `mdb_close` and
//! `mdb_free_tabledef`.
//!
//! There is also a small [`Sql`] wrapper over the SQL engine (`MdbSQL`).

use std::ffi::CString;
use std::io;
use std::iter::FusedIterator;
use std::path::Path;

use crate::libmdb::catalog::{mdb_catalog_entry_ref, mdb_read_catalog};
use crate::libmdb::data::{
    mdb_bind_column, mdb_col_bound_len, mdb_col_bound_value, mdb_fetch_row, mdb_rewind_table,
};
use crate::libmdb::file::{mdb_close, mdb_open, mdb_read_pg};
use crate::libmdb::table::{
    mdb_column_ref, mdb_free_tabledef, mdb_is_system_table, mdb_read_columns,
    mdb_read_table_by_name,
};
use crate::mdbtools::{
    MdbCatalogEntry, MdbColumn, MdbFileFlags, MdbHandle, MdbTableDef, MDB_BIND_SIZE, MDB_TABLE,
};

/// Helper: convert a C-string field (e.g. `[c_char; N]` array) to a borrowed
/// `&str`. Returns `""` on non-UTF-8.
#[inline]
fn cstr_to_str(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap_or("")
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

/// An open MDB database. Owns the underlying `MdbHandle` (as a `Box`) and
/// closes it on `Drop`.
///
/// `Db` is `!Send`/`!Sync` (the handle holds an `Rc<RefCell<…>>`) — the
/// underlying state machine is not thread-safe.
pub struct Db {
    /// Owned handle. `Option` so `Drop` can `take` it and hand the raw pointer
    /// to `mdb_close` exactly once.
    mdb: Option<Box<MdbHandle>>,
}

impl std::fmt::Debug for Db {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Db")
            .field("open", &self.mdb.is_some())
            .finish()
    }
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
        let mdb = mdb_open(cpath.to_bytes(), flags)
            .ok_or_else(|| io::Error::other(format!("mdb_open failed for `{}`", p.display())))?;
        Ok(Db { mdb: Some(mdb) })
    }

    /// Wrap an already-opened owned handle (e.g. from `mdb_clone_handle`). On
    /// drop, `mdb_close` will be called.
    pub fn from_box(mdb: Box<MdbHandle>) -> Self {
        Db { mdb: Some(mdb) }
    }

    #[inline]
    fn handle(&self) -> &MdbHandle {
        self.mdb.as_deref().unwrap()
    }

    #[inline]
    fn handle_box_mut(&mut self) -> &mut MdbHandle {
        self.mdb.as_deref_mut().unwrap()
    }

    /// The Jet/ACCDB version of the file.
    ///
    /// `MDB_VER_JET3 = 0`, `MDB_VER_JET4 = 1`, etc.
    pub fn jet_version(&self) -> u32 {
        self.handle().f.as_ref().unwrap().borrow().jet_version
    }

    /// Read `page` into the database handle's page buffer and return it.
    pub fn read_page(&mut self, page: u64) -> io::Result<&[u8]> {
        let rc = mdb_read_pg(self.handle_box_mut(), page);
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
        if !mdb_read_catalog(self.handle_box_mut(), obj_type) {
            return None;
        }
        Some(Catalog {
            mdb: self.handle(),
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
        let mut tabledef = mdb_read_table_by_name(self.handle_box_mut(), cname.to_bytes(), MDB_TABLE)
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, format!("table `{name}` not found"))
            })?;
        if !mdb_read_columns(self.handle_box_mut(), &mut tabledef) {
            // free the partial table so we don't leak
            mdb_free_tabledef(tabledef);
            return Err(io::Error::other(format!(
                "failed to read columns for table `{name}`"
            )));
        }
        Ok(Table {
            tabledef: Some(tabledef),
            mdb: self.handle_box_mut(),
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
        // We only ever expose a pointer derived from the owned `Box`; the `Db`
        // retains ownership.
        self.mdb.as_deref().unwrap() as *const MdbHandle as *mut MdbHandle
    }

    /// Borrow the underlying handle mutably for the now-safe `mdb_*` table-op
    /// API (which takes `&mut MdbHandle`). Encapsulates the single raw-pointer
    /// deref so callers don't need their own `unsafe`.
    #[inline]
    pub fn handle_mut(&mut self) -> &mut MdbHandle {
        self.handle_box_mut()
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        if let Some(b) = self.mdb.take() {
            mdb_close(b);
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
    mdb: &'a MdbHandle,
}

impl std::fmt::Debug for Catalog<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Catalog")
            .field("len", &self.len())
            .finish()
    }
}

impl<'a> Catalog<'a> {
    /// Number of entries in the catalog.
    pub fn len(&self) -> usize {
        self.mdb.catalog.len()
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
        }
    }

    /// Return entry `idx`, or `None` when out of range.
    pub fn get(&self, idx: usize) -> Option<CatalogEntry<'_>> {
        if idx >= self.len() {
            return None;
        }
        Some(CatalogEntry {
            entry: mdb_catalog_entry_ref(&self.mdb.catalog, idx),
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
pub struct CatalogIter<'a> {
    mdb: &'a MdbHandle,
    idx: usize,
    len: usize,
}

impl std::fmt::Debug for CatalogIter<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CatalogIter")
            .field("idx", &self.idx)
            .field("len", &self.len)
            .finish()
    }
}

impl<'a> Iterator for CatalogIter<'a> {
    type Item = CatalogEntry<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.idx < self.len {
            let entry = mdb_catalog_entry_ref(&self.mdb.catalog, self.idx);
            self.idx += 1;
            return Some(CatalogEntry { entry });
        }
        None
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, Some(self.len.saturating_sub(self.idx)))
    }
}

impl FusedIterator for CatalogIter<'_> {}

/// One entry in the catalog.
pub struct CatalogEntry<'a> {
    entry: &'a MdbCatalogEntry,
}

impl std::fmt::Debug for CatalogEntry<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CatalogEntry")
            .field("name", &self.name())
            .field("object_type", &self.object_type())
            .finish()
    }
}

impl<'a> CatalogEntry<'a> {
    #[inline]
    fn entry(&self) -> &MdbCatalogEntry {
        self.entry
    }

    /// The object's name (borrowed from the entry).
    pub fn name(&self) -> &str {
        self.entry().name().to_str().unwrap_or("")
    }

    /// The object's name as a borrowed `&CStr` (byte-faithful, no UTF-8
    /// assumption).
    pub fn name_cstr(&self) -> &std::ffi::CStr {
        self.entry().name()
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
        mdb_is_system_table(self.entry) != 0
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
        self.entry as *const MdbCatalogEntry as *mut MdbCatalogEntry
    }
}

/* ============================================================ */
/* Table                                                         */
/* ============================================================ */

/// A table whose columns have been read. Frees the underlying `MdbTableDef`
/// on drop.
pub struct Table<'a> {
    /// Owned table definition. `Option` so `Drop` can `take` it and free the
    /// allocation exactly once via `mdb_free_tabledef`.
    tabledef: Option<Box<MdbTableDef>>,
    /// The owning database handle (needed by the table-op API now that the
    /// `entry.mdb` back-pointer is gone). Borrowed mutably from the `Db`.
    mdb: &'a mut MdbHandle,
}

impl std::fmt::Debug for Table<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Table")
            .field("name", &self.name())
            .field("num_cols", &self.num_cols())
            .finish()
    }
}

impl<'a> Table<'a> {
    #[inline]
    fn table(&self) -> &MdbTableDef {
        self.tabledef.as_deref().unwrap()
    }

    #[inline]
    fn table_mut(&mut self) -> &mut MdbTableDef {
        self.tabledef.as_deref_mut().unwrap()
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
        let t = self.table();
        let len = t.columns.len();
        ColumnsIter {
            table: t,
            idx: 0,
            len,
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
        {
            let def = self.table_mut();
            for i in 0..ncols {
                mdb_bind_column(def, (i + 1) as i32, MDB_BIND_SIZE);
            }
            mdb_rewind_table(def);
        }
        // Borrow the handle and the (disjoint) owned table-def mutably at once.
        let mdb: &mut MdbHandle = &mut *self.mdb;
        let def: &mut MdbTableDef = self.tabledef.as_deref_mut().unwrap();
        Rows {
            def,
            mdb,
            ncols,
            exhausted: false,
        }
    }

    /// Access the raw `MdbTableDef` pointer.
    pub fn as_raw(&self) -> *mut MdbTableDef {
        self.tabledef.as_deref().unwrap() as *const MdbTableDef as *mut MdbTableDef
    }

    /// Borrow both the owning handle and the table definition mutably at once.
    /// They live in disjoint allocations (the table-def is owned by this
    /// `Table`, the handle is borrowed from the `Db`), so handing out two
    /// `&mut` is sound and expressible directly.
    #[inline]
    pub fn handle_and_def(&mut self) -> (&mut MdbHandle, &mut MdbTableDef) {
        let mdb: &mut MdbHandle = &mut *self.mdb;
        let def: &mut MdbTableDef = self.tabledef.as_deref_mut().unwrap();
        (mdb, def)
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
        if let Some(b) = self.tabledef.take() {
            mdb_free_tabledef(b);
        }
    }
}

/* ============================================================ */
/* Columns                                                       */
/* ============================================================ */

/// Iterator over [`Column`]s in a [`Table`].
pub struct ColumnsIter<'a> {
    table: &'a MdbTableDef,
    idx: usize,
    len: usize,
}

impl std::fmt::Debug for ColumnsIter<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ColumnsIter")
            .field("idx", &self.idx)
            .field("len", &self.len)
            .finish()
    }
}

impl<'a> Iterator for ColumnsIter<'a> {
    type Item = Column<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.idx < self.len {
            let col = mdb_column_ref(&self.table.columns, self.idx);
            self.idx += 1;
            return Some(Column { col });
        }
        None
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, Some(self.len.saturating_sub(self.idx)))
    }
}

impl FusedIterator for ColumnsIter<'_> {}

/// One column of a [`Table`].
pub struct Column<'a> {
    col: &'a MdbColumn,
}

impl std::fmt::Debug for Column<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Column")
            .field("name", &self.name())
            .field("col_type", &self.col_type())
            .finish()
    }
}

impl<'a> Column<'a> {
    #[inline]
    fn column(&self) -> &MdbColumn {
        self.col
    }

    /// Column name as a lossy UTF-8 `&str`. For the exact codepage bytes use
    /// [`name_bytes`](Self::name_bytes).
    pub fn name(&self) -> &str {
        self.column().name().to_str().unwrap_or("")
    }

    /// Column name as raw codepage `&[u8]` (no charset conversion).
    pub fn name_bytes(&self) -> &[u8] {
        self.column().name().to_bytes()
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
        self.col as *const MdbColumn as *mut MdbColumn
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
    /// Borrowed (disjoint) table definition owned by the parent `Table`.
    def: &'a mut MdbTableDef,
    /// Borrowed handle from the parent `Db`.
    mdb: &'a mut MdbHandle,
    ncols: usize,
    exhausted: bool,
}

impl std::fmt::Debug for Rows<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rows")
            .field("ncols", &self.ncols)
            .field("exhausted", &self.exhausted)
            .finish()
    }
}

impl<'a> Rows<'a> {
    /// Fetch the next row. The returned [`Row`] borrows from `self`; you must
    /// drop / finish using it before calling `next_row` again (Rust enforces
    /// this).
    pub fn next_row(&mut self) -> Option<Row<'_>> {
        if self.exhausted {
            return None;
        }
        let rc = mdb_fetch_row(self.mdb, self.def);
        if rc == 0 {
            self.exhausted = true;
            None
        } else {
            Some(Row {
                def: self.def,
                ncols: self.ncols,
            })
        }
    }

    /// Convenience: collect the next row's columns as owned `String`s (lossy
    /// UTF-8). Returns `None` at end-of-table.
    pub fn next_strings(&mut self) -> Option<Vec<String>> {
        self.next_row().map(|row| row.to_strings())
    }

    /// Convenience: collect the next row's columns as owned raw byte values
    /// (codepage-faithful, no charset conversion). Returns `None` at
    /// end-of-table.
    pub fn next_byte_values(&mut self) -> Option<Vec<Vec<u8>>> {
        self.next_row().map(|row| row.to_byte_values())
    }

    /// Convenience: collect the next row as an owned [`RowRecord`] (lossy UTF-8).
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
pub struct Row<'a> {
    def: &'a MdbTableDef,
    ncols: usize,
}

impl std::fmt::Debug for Row<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Row").field("ncols", &self.ncols).finish()
    }
}

impl<'a> Row<'a> {
    /// Number of columns in the row.
    pub fn len(&self) -> usize {
        self.ncols
    }

    /// True if the row has no columns (only possible on degenerate tables).
    pub fn is_empty(&self) -> bool {
        self.ncols == 0
    }

    /// Byte-faithful value of column `idx`, or `None` if `idx` is out of range.
    ///
    /// Each column owns a NUL-terminated buffer that the `mdb_*` C API formats
    /// the value into per the column type. This returns those raw bytes
    /// (sliced to the bound length, trimmed at the first NUL) **without any
    /// charset conversion** — the bytes are in the database's codepage. Use this
    /// when you need the exact bytes; use [`get`](Self::get) for a lossy UTF-8
    /// `&str` view convenient for display.
    pub fn get_bytes(&self, idx: usize) -> Option<&[u8]> {
        if idx >= self.ncols {
            return None;
        }
        let col = mdb_column_ref(&self.def.columns, idx);
        let len = mdb_col_bound_len(col) as usize;
        let buf = mdb_col_bound_value(col);
        // Some columns NUL-terminate within `len`; trim to the first NUL.
        let upper = std::cmp::min(len, buf.len());
        let slice = &buf[..upper];
        let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
        Some(&slice[..end])
    }

    /// Borrowed value of column `idx` as a lossy UTF-8 `&str`, or `None` if
    /// `idx` is out of range. Non-UTF-8 (codepage) bytes yield `""`; for the
    /// exact bytes use [`get_bytes`](Self::get_bytes).
    pub fn get(&self, idx: usize) -> Option<&str> {
        self.get_bytes(idx)
            .map(|b| std::str::from_utf8(b).unwrap_or(""))
    }

    /// Iterate column values as lossy UTF-8 `&str`.
    pub fn iter(&self) -> RowIter<'_> {
        RowIter { row: self, idx: 0 }
    }

    /// Iterate column values as raw codepage `&[u8]` (no charset conversion).
    pub fn iter_bytes(&self) -> RowBytesIter<'_> {
        RowBytesIter { row: self, idx: 0 }
    }

    /// Copy this borrowed row into owned strings (lossy UTF-8).
    pub fn to_strings(&self) -> Vec<String> {
        self.iter().map(str::to_owned).collect()
    }

    /// Copy this borrowed row into owned raw byte values (codepage-faithful).
    pub fn to_byte_values(&self) -> Vec<Vec<u8>> {
        self.iter_bytes().map(<[u8]>::to_vec).collect()
    }

    /// Copy this borrowed row into an owned [`RowRecord`] (lossy UTF-8).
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

/// Iterator over raw codepage `&[u8]` column values in a [`Row`] (no charset
/// conversion). The byte-faithful counterpart of [`RowIter`].
#[derive(Debug)]
pub struct RowBytesIter<'a> {
    row: &'a Row<'a>,
    idx: usize,
}

impl<'a> Iterator for RowBytesIter<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<Self::Item> {
        let b = self.row.get_bytes(self.idx)?;
        self.idx += 1;
        Some(b)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = self.row.len().saturating_sub(self.idx);
        (remaining, Some(remaining))
    }
}

impl ExactSizeIterator for RowBytesIter<'_> {}
impl FusedIterator for RowBytesIter<'_> {}

/* ============================================================ */
/* SQL wrapper                                                   */
/* ============================================================ */

use crate::sql::mdbsql::{
    mdb_sql_bound_value, mdb_sql_close, mdb_sql_exit, mdb_sql_fetch_cur_row, mdb_sql_init,
    mdb_sql_open, mdb_sql_run_query, MdbSQL, MdbSQLColumn,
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
    /// Owned SQL state. `Option` so `Drop` can `take` it and hand the raw
    /// pointer to `mdb_sql_exit` exactly once.
    sql: Option<Box<MdbSQL>>,
}

impl std::fmt::Debug for Sql {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sql")
            .field("open", &self.sql.is_some())
            .finish()
    }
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
        let mut boxed = mdb_sql_init();
        let h = mdb_sql_open(&mut boxed, cpath.to_bytes());
        if h.is_none() {
            // `mdb_sql_exit` frees the state; surrender ownership to it.
            mdb_sql_exit(boxed);
            return Err(io::Error::other(format!(
                "mdb_sql_open failed for `{}`",
                p.display()
            )));
        }
        Ok(Sql { sql: Some(boxed) })
    }

    #[inline]
    fn sql(&self) -> &MdbSQL {
        self.sql.as_deref().unwrap()
    }

    #[inline]
    fn sql_box_mut(&mut self) -> &mut MdbSQL {
        self.sql.as_deref_mut().unwrap()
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
        let ok = mdb_sql_run_query(self.sql_box_mut(), q.to_bytes());
        if !ok {
            return Err(io::Error::other("mdb_sql_run_query failed"));
        }
        // After a successful query, sql.cur_table is the result-set table
        // and sql.columns + sql.bound_values describe the bound output
        // buffers.
        if self.sql().cur_table.is_none() {
            return Err(io::Error::other("query did not produce a result table"));
        }
        Ok(SqlRows {
            sql: self.sql_box_mut(),
            exhausted: false,
        })
    }

    /// Access the raw `MdbSQL` pointer.
    pub fn as_raw(&self) -> *mut MdbSQL {
        self.sql.as_deref().unwrap() as *const MdbSQL as *mut MdbSQL
    }
}

impl Drop for Sql {
    fn drop(&mut self) {
        // mdb_sql_close closes the handle if open; mdb_sql_exit frees
        // the rest. mdb_sql_exit also calls mdb_close internally when
        // mdb is non-null, so just call exit.
        if let Some(b) = self.sql.take() {
            mdb_sql_exit(b);
        }
    }
}

/// Iterator over rows from a [`Sql::query`].
pub struct SqlRows<'a> {
    sql: &'a mut MdbSQL,
    exhausted: bool,
}

impl std::fmt::Debug for SqlRows<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqlRows")
            .field("num_columns", &self.num_columns())
            .field("exhausted", &self.exhausted)
            .finish()
    }
}

impl<'a> SqlRows<'a> {
    #[inline]
    fn sql(&self) -> &MdbSQL {
        self.sql
    }

    /// Number of columns in the result set.
    pub fn num_columns(&self) -> usize {
        self.sql().num_columns as usize
    }

    /// Name of column `idx` as a lossy UTF-8 `&str`, or `None` if out of range.
    /// For the exact codepage bytes use [`column_name_bytes`](Self::column_name_bytes).
    pub fn column_name(&self, idx: usize) -> Option<&str> {
        // Preserves the original semantics: `None` when out of range OR when the
        // name is not valid UTF-8.
        std::str::from_utf8(self.column_name_bytes(idx)?).ok()
    }

    /// Name of column `idx` as raw codepage `&[u8]` (no charset conversion), or
    /// `None` if out of range.
    pub fn column_name_bytes(&self, idx: usize) -> Option<&[u8]> {
        let s = self.sql();
        if idx >= s.num_columns as usize {
            return None;
        }
        s.columns.get(idx).map(|col| col.name_bytes())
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
        // `mdb_sql_fetch_cur_row` fetches against the SQL state's own current
        // table, taking disjoint `&mut` borrows of `sql.mdb` and
        // `sql.cur_table` internally — no interior aliasing needed here. It
        // returns 0 when there is no current table (treated as end-of-rows).
        let rc = mdb_sql_fetch_cur_row(self.sql);
        if rc == 0 {
            self.exhausted = true;
            None
        } else {
            Some(SqlRow { sql: self.sql })
        }
    }

    /// Convenience: collect the next SQL result row as owned `String`s (lossy
    /// UTF-8).
    pub fn next_strings(&mut self) -> Option<Vec<String>> {
        self.next_row().map(|row| row.to_strings())
    }

    /// Convenience: collect the next SQL result row as owned raw byte values
    /// (codepage-faithful, no charset conversion).
    pub fn next_byte_values(&mut self) -> Option<Vec<Vec<u8>>> {
        self.next_row().map(|row| row.to_byte_values())
    }

    /// Convenience: collect the next SQL result row as an owned [`RowRecord`]
    /// (lossy UTF-8).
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
        // mdb_sql_reset is the canonical reset; call via the public
        // re-export.
        crate::sql::mdbsql::mdb_sql_reset(self.sql);
    }
}

/// A SQL result row. Borrows from the [`SqlRows`] iterator.
pub struct SqlRow<'a> {
    sql: &'a MdbSQL,
}

impl std::fmt::Debug for SqlRow<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqlRow")
            .field("len", &self.len())
            .finish()
    }
}

impl<'a> SqlRow<'a> {
    #[inline]
    fn sql(&self) -> &MdbSQL {
        self.sql
    }

    /// Number of columns.
    pub fn len(&self) -> usize {
        self.sql().num_columns as usize
    }

    /// True if there are no columns.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Byte-faithful value of column `idx`: the bound column's NUL-terminated
    /// value bytes **without charset conversion** (database codepage). `&[]` for
    /// a column that is in range but not bound to a value; `None` if `idx` is
    /// out of range. Use this for exact bytes; [`get`](Self::get) is the lossy
    /// UTF-8 view.
    pub fn get_bytes(&self, idx: usize) -> Option<&[u8]> {
        let s = self.sql();
        if idx >= s.num_columns as usize {
            return None;
        }
        // `mdb_sql_bound_value` already trims at the first NUL and yields `&[]`
        // for an unbound/out-of-range slot.
        Some(mdb_sql_bound_value(s, idx))
    }

    /// Get column `idx` as a lossy UTF-8 `&str`. The SQL engine binds each
    /// column to a `cur_table` column; we read its value bytes on demand. For
    /// the exact codepage bytes use [`get_bytes`](Self::get_bytes).
    pub fn get(&self, idx: usize) -> Option<&str> {
        self.get_bytes(idx).map(cstr_to_str)
    }

    /// Iterate column values as lossy UTF-8 `&str`.
    pub fn iter(&self) -> SqlRowIter<'_> {
        SqlRowIter { row: self, idx: 0 }
    }

    /// Iterate column values as raw codepage `&[u8]` (no charset conversion).
    pub fn iter_bytes(&self) -> SqlRowBytesIter<'_> {
        SqlRowBytesIter { row: self, idx: 0 }
    }

    /// Copy this borrowed SQL result row into owned strings (lossy UTF-8).
    pub fn to_strings(&self) -> Vec<String> {
        self.iter().map(str::to_owned).collect()
    }

    /// Copy this borrowed SQL result row into owned raw byte values
    /// (codepage-faithful, no charset conversion).
    pub fn to_byte_values(&self) -> Vec<Vec<u8>> {
        self.iter_bytes().map(<[u8]>::to_vec).collect()
    }

    /// Copy this borrowed SQL result row into an owned [`RowRecord`] (lossy UTF-8).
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

/// Iterator over raw codepage `&[u8]` column values in a [`SqlRow`] (no charset
/// conversion). The byte-faithful counterpart of [`SqlRowIter`].
#[derive(Debug)]
pub struct SqlRowBytesIter<'a> {
    row: &'a SqlRow<'a>,
    idx: usize,
}

impl<'a> Iterator for SqlRowBytesIter<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<Self::Item> {
        let v = self.row.get_bytes(self.idx)?;
        self.idx += 1;
        Some(v)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = self.row.len().saturating_sub(self.idx);
        (remaining, Some(remaining))
    }
}

impl ExactSizeIterator for SqlRowBytesIter<'_> {}
impl FusedIterator for SqlRowBytesIter<'_> {}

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
