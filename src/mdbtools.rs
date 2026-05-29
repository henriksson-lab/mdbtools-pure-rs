//! `include/mdbtools.h.in` - shared types, enums and constants for the whole
//! library. The C function prototypes declared in this header are implemented
//! (and therefore translated) in the individual `libmdb/*.rs` modules.

use std::os::raw::{c_char, c_void};

use crate::libmdb::fakeglib::{gboolean, guint16, guint32, guint8, GHashTable, GPtrArray};

/* ------------------------------------------------------------------ */
/* simple constants                                                    */
/* ------------------------------------------------------------------ */
pub const MDB_DEBUG: i32 = 0;

pub const MDB_PGSIZE: usize = 4096;
pub const MDB_MAX_OBJ_NAME: usize = 256;
pub const MDB_MAX_COLS: usize = 256;
pub const MDB_MAX_IDX_COLS: usize = 10;
pub const MDB_CATALOG_PG: i32 = 18;
pub const MDB_MEMO_OVERHEAD: i32 = 12;
pub const MDB_BIND_SIZE: usize = 16384;

pub const MDB_MAX_INDEX_DEPTH: usize = 10;

/// `iconv_t` / locale handle (platform dependent); modelled as an opaque ptr.
pub type iconv_t = *mut c_void;
pub type mdb_locale_t = *mut c_void;

/* ------------------------------------------------------------------ */
/* page types                                                          */
/* ------------------------------------------------------------------ */
pub const MDB_PAGE_DB: i32 = 0;
pub const MDB_PAGE_DATA: i32 = 1;
pub const MDB_PAGE_TABLE: i32 = 2;
pub const MDB_PAGE_INDEX: i32 = 3;
pub const MDB_PAGE_LEAF: i32 = 4;
pub const MDB_PAGE_MAP: i32 = 5;

/* jet/accdb versions */
pub const MDB_VER_JET3: i32 = 0;
pub const MDB_VER_JET4: i32 = 0x01;
pub const MDB_VER_ACCDB_2007: i32 = 0x02;
pub const MDB_VER_ACCDB_2010: i32 = 0x03;
pub const MDB_VER_ACCDB_2013: i32 = 0x04;
pub const MDB_VER_ACCDB_2016: i32 = 0x05;
pub const MDB_VER_ACCDB_2019: i32 = 0x06;

/* object types */
pub const MDB_FORM: i32 = 0;
pub const MDB_TABLE: i32 = 1;
pub const MDB_MACRO: i32 = 2;
pub const MDB_SYSTEM_TABLE: i32 = 3;
pub const MDB_REPORT: i32 = 4;
pub const MDB_QUERY: i32 = 5;
pub const MDB_LINKED_TABLE: i32 = 6;
pub const MDB_MODULE: i32 = 7;
pub const MDB_RELATIONSHIP: i32 = 8;
pub const MDB_UNKNOWN_09: i32 = 9;
pub const MDB_UNKNOWN_0A: i32 = 10;
pub const MDB_DATABASE_PROPERTY: i32 = 11;
pub const MDB_ANY: i32 = -1;

/* column data types */
pub const MDB_BOOL: i32 = 0x01;
pub const MDB_BYTE: i32 = 0x02;
pub const MDB_INT: i32 = 0x03;
pub const MDB_LONGINT: i32 = 0x04;
pub const MDB_MONEY: i32 = 0x05;
pub const MDB_FLOAT: i32 = 0x06;
pub const MDB_DOUBLE: i32 = 0x07;
pub const MDB_DATETIME: i32 = 0x08;
pub const MDB_BINARY: i32 = 0x09;
pub const MDB_TEXT: i32 = 0x0a;
pub const MDB_OLE: i32 = 0x0b;
pub const MDB_MEMO: i32 = 0x0c;
pub const MDB_REPID: i32 = 0x0f;
pub const MDB_NUMERIC: i32 = 0x10;
pub const MDB_COMPLEX: i32 = 0x12;

/* SARG operators */
pub const MDB_OR: i32 = 1;
pub const MDB_AND: i32 = 2;
pub const MDB_NOT: i32 = 3;
pub const MDB_EQUAL: i32 = 4;
pub const MDB_GT: i32 = 5;
pub const MDB_LT: i32 = 6;
pub const MDB_GTEQ: i32 = 7;
pub const MDB_LTEQ: i32 = 8;
pub const MDB_LIKE: i32 = 9;
pub const MDB_ISNULL: i32 = 10;
pub const MDB_NOTNULL: i32 = 11;
pub const MDB_ILIKE: i32 = 12;
pub const MDB_NEQ: i32 = 13;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MdbStrategy {
    MDB_TABLE_SCAN,
    MDB_LEAF_SCAN,
    MDB_INDEX_SCAN,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MdbFileFlags {
    MDB_NOFLAGS = 0x00,
    MDB_WRITABLE = 0x01,
}

/* debug / behaviour flags */
pub const MDB_DEBUG_LIKE: i32 = 0x0001;
pub const MDB_DEBUG_WRITE: i32 = 0x0002;
pub const MDB_DEBUG_USAGE: i32 = 0x0004;
pub const MDB_DEBUG_OLE: i32 = 0x0008;
pub const MDB_DEBUG_ROW: i32 = 0x0010;
pub const MDB_DEBUG_PROPS: i32 = 0x0020;
pub const MDB_USE_INDEX: i32 = 0x0040;
pub const MDB_NO_MEMO: i32 = 0x0080;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MdbUuidFormat {
    /// `"{XXXX-XX-XX-XXXXXXXX}"` format
    MDB_BRACES_4_2_2_8,
    /// `"XXXX-XX-XX-XX-XXXXXX"` format (matches MS Access ODBC driver)
    MDB_NOBRACES_4_2_2_2_6,
}

/* sort order */
pub const MDB_ASC: i32 = 0;
pub const MDB_DESC: i32 = 1;

/* index flags */
pub const MDB_IDX_UNIQUE: i32 = 0x01;
pub const MDB_IDX_IGNORENULLS: i32 = 0x02;
pub const MDB_IDX_REQUIRED: i32 = 0x08;

/* export schema options */
pub const MDB_SHEXP_DROPTABLE: i32 = 1 << 0;
pub const MDB_SHEXP_CST_NOTNULL: i32 = 1 << 1;
pub const MDB_SHEXP_CST_NOTEMPTY: i32 = 1 << 2;
pub const MDB_SHEXP_COMMENTS: i32 = 1 << 3;
pub const MDB_SHEXP_DEFVALUES: i32 = 1 << 4;
pub const MDB_SHEXP_INDEXES: i32 = 1 << 5;
pub const MDB_SHEXP_RELATIONS: i32 = 1 << 6;
pub const MDB_SHEXP_BULK_INSERT: i32 = 1 << 7;
pub const MDB_SHEXP_DEFAULT: i32 =
    MDB_SHEXP_CST_NOTNULL | MDB_SHEXP_COMMENTS | MDB_SHEXP_INDEXES | MDB_SHEXP_RELATIONS;

/* csv export binary options */
pub const MDB_BINEXPORT_STRIP: i32 = 0;
pub const MDB_BINEXPORT_RAW: i32 = 1;
pub const MDB_BINEXPORT_OCTAL: i32 = 2;
pub const MDB_BINEXPORT_HEXADECIMAL: i32 = 3;
pub const MDB_EXPORT_ESCAPE_CONTROL_CHARS: i32 = 1 << 4;

/* ------------------------------------------------------------------ */
/* forward-declared types                                              */
/* ------------------------------------------------------------------ */
pub type MdbIndex = mdbindex;
pub type MdbSargNode = mdbsargtree;
/// `struct S_MdbTableDef` forward declaration in C.
pub type S_MdbTableDef = MdbTableDef;

/// `typedef int (*MdbSargTreeFunc)(MdbSargNode *, gpointer data);`
pub type MdbSargTreeFunc = Option<unsafe extern "C" fn(*mut MdbSargNode, *mut c_void) -> i32>;

/// `c_char* (*)(const c_char*, const c_char*)` — backend name-quoting callback.
pub type QuoteSchemaNameFunc =
    Option<unsafe extern "C" fn(*const c_char, *const c_char) -> *mut c_char>;
/// `c_char* (*)(const c_char*)` — backend case-normalisation callback.
pub type NormaliseCaseFunc = Option<unsafe extern "C" fn(*const c_char) -> *mut c_char>;

/* ------------------------------------------------------------------ */
/* structs                                                             */
/* ------------------------------------------------------------------ */
pub struct MdbBackendType {
    pub name: Option<&'static std::ffi::CStr>,
    pub needs_precision: u8,
    pub needs_scale: u8,
    pub needs_byte_length: u8,
    pub needs_char_length: u8,
}

pub struct MdbBackend {
    pub capabilities: guint32, /* see MDB_SHEXP_* */
    pub types_table: &'static [MdbBackendType],
    pub type_shortdate: Option<&'static MdbBackendType>,
    pub type_autonum: Option<&'static MdbBackendType>,
    pub short_now: Option<&'static std::ffi::CStr>,
    pub long_now: Option<&'static std::ffi::CStr>,
    pub date_fmt: Option<&'static std::ffi::CStr>,
    pub shortdate_fmt: Option<&'static std::ffi::CStr>,
    pub charset_statement: Option<&'static std::ffi::CStr>,
    pub drop_statement: Option<&'static std::ffi::CStr>,
    pub constaint_not_empty_statement: Option<&'static std::ffi::CStr>,
    pub column_comment_statement: Option<&'static std::ffi::CStr>,
    pub per_column_comment_statement: Option<&'static std::ffi::CStr>,
    pub table_comment_statement: Option<&'static std::ffi::CStr>,
    pub per_table_comment_statement: Option<&'static std::ffi::CStr>,
    pub quote_schema_name: QuoteSchemaNameFunc,
    pub create_table_statement: Option<&'static std::ffi::CStr>,
    pub normalise_case: NormaliseCaseFunc,
}

#[repr(C)]
pub struct MdbStatistics {
    pub collect: gboolean,
    pub pg_reads: std::os::raw::c_ulong,
}

#[repr(C)]
pub struct MdbFile {
    pub stream: *mut MdbStream,
    pub writable: gboolean,
    pub jet_version: guint32,
    pub db_key: guint32,
    pub db_passwd: [c_char; 14],
    pub stats: *mut MdbStatistics,
    /* free map */
    pub map_sz: i32,
    pub free_map: *mut u8,
    /* reference count */
    pub refs: i32,
    pub code_page: guint16,
    pub lang_id: guint16,
}

/// offset to row count on data pages...version dependant
#[repr(C)]
pub struct MdbFormatConstants {
    pub pg_size: isize,
    pub row_count_offset: guint16,
    pub tab_num_rows_offset: guint16,
    pub tab_num_cols_offset: guint16,
    pub tab_num_idxs_offset: guint16,
    pub tab_num_ridxs_offset: guint16,
    pub tab_usage_map_offset: guint16,
    pub tab_first_dpg_offset: guint16,
    pub tab_cols_start_offset: guint16,
    pub tab_ridx_entry_size: guint16,
    pub col_flags_offset: guint16,
    pub col_size_offset: guint16,
    pub col_num_offset: guint16,
    pub tab_col_entry_size: guint16,
    pub tab_free_map_offset: guint16,
    pub tab_col_offset_var: guint16,
    pub tab_col_offset_fixed: guint16,
    pub tab_row_col_num_offset: guint16,
    pub col_scale_offset: guint16,
    pub col_prec_offset: guint16,
}

#[repr(C)]
pub struct MdbHandle {
    pub f: *mut MdbFile,
    pub cur_pg: guint32,
    pub row_num: guint16,
    pub cur_pos: u32,
    pub pg_buf: [u8; MDB_PGSIZE],
    pub alt_pg_buf: [u8; MDB_PGSIZE],
    pub fmt: &'static MdbFormatConstants,
    pub bind_size: usize,
    pub date_fmt: [c_char; 64],
    pub shortdate_fmt: [c_char; 64],
    pub repid_fmt: MdbUuidFormat,
    pub boolean_false_value: *const c_char,
    pub boolean_true_value: *const c_char,
    pub num_catalog: u32,

    // Non-cloneable fields start here
    pub catalog: *mut GPtrArray,
    pub default_backend: *mut MdbBackend,
    pub backend_name: *mut c_char,
    pub relationships_table: *mut MdbTableDef,
    pub relationships_values: [*mut c_char; 5],
    pub stats: *mut MdbStatistics,
    pub backends: *mut GHashTable,
    /* HAVE_ICONV_H build: iconv descriptors */
    pub iconv_in: iconv_t,
    pub iconv_out: iconv_t,
}

#[repr(C)]
pub struct MdbCatalogEntry {
    pub mdb: *mut MdbHandle,
    pub object_name: [c_char; MDB_MAX_OBJ_NAME + 1],
    pub object_type: i32,
    pub table_pg: std::os::raw::c_ulong, /* misnomer since object may not be a table */
    pub props: *mut GPtrArray,           /* GPtrArray of MdbProperties */
    pub flags: i32,
}

impl Default for MdbCatalogEntry {
    fn default() -> Self {
        Self {
            mdb: std::ptr::null_mut(),
            object_name: [0; MDB_MAX_OBJ_NAME + 1],
            object_type: 0,
            table_pg: 0,
            props: std::ptr::null_mut(),
            flags: 0,
        }
    }
}

#[repr(C)]
pub struct MdbProperties {
    pub name: *mut c_char,
    pub hash: *mut GHashTable,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union MdbAny {
    pub i: i32,
    pub d: f64,
    pub s: [c_char; 256],
}

impl Default for MdbAny {
    fn default() -> Self {
        Self { i: 0 }
    }
}

#[repr(C)]
pub struct MdbColumn {
    pub table: *mut MdbTableDef,
    pub name: [c_char; MDB_MAX_OBJ_NAME + 1],
    pub col_type: i32,
    pub col_size: i32,
    pub bind_ptr: *mut c_void,
    pub len_ptr: *mut i32,
    pub properties: *mut GHashTable,
    pub num_sargs: u32,
    pub sargs: *mut GPtrArray,
    pub idx_sarg_cache: *mut GPtrArray,
    pub is_fixed: u8,
    pub query_order: i32,
    /// current column order, does not include deletes
    pub col_num: i32,
    pub cur_value_start: i32,
    pub cur_value_len: i32,
    /* MEMO/OLE readers */
    pub cur_blob_pg_row: guint32,
    pub chunk_size: i32,
    /* numerics only */
    pub col_prec: i32,
    pub col_scale: i32,
    pub is_long_auto: u8,
    pub is_uuid_auto: u8,
    pub props: *mut MdbProperties,
    /* info needed for handling deleted/added columns */
    pub fixed_offset: i32,
    pub var_col_num: u32,
    /// row column number order, including deleted columns
    pub row_col_num: i32,
}

impl Default for MdbColumn {
    fn default() -> Self {
        Self {
            table: std::ptr::null_mut(),
            name: [0; MDB_MAX_OBJ_NAME + 1],
            col_type: 0,
            col_size: 0,
            bind_ptr: std::ptr::null_mut(),
            len_ptr: std::ptr::null_mut(),
            properties: std::ptr::null_mut(),
            num_sargs: 0,
            sargs: std::ptr::null_mut(),
            idx_sarg_cache: std::ptr::null_mut(),
            is_fixed: 0,
            query_order: 0,
            col_num: 0,
            cur_value_start: 0,
            cur_value_len: 0,
            cur_blob_pg_row: 0,
            chunk_size: 0,
            col_prec: 0,
            col_scale: 0,
            is_long_auto: 0,
            is_uuid_auto: 0,
            props: std::ptr::null_mut(),
            fixed_offset: 0,
            var_col_num: 0,
            row_col_num: 0,
        }
    }
}

#[repr(C)]
pub struct mdbsargtree {
    pub op: i32,
    pub col: *mut MdbColumn,
    pub val_type: u8,
    pub value: MdbAny,
    pub parent: *mut c_void,
    pub left: *mut MdbSargNode,
    pub right: *mut MdbSargNode,
}

impl Default for mdbsargtree {
    fn default() -> Self {
        Self {
            op: 0,
            col: std::ptr::null_mut(),
            val_type: 0,
            value: MdbAny::default(),
            parent: std::ptr::null_mut(),
            left: std::ptr::null_mut(),
            right: std::ptr::null_mut(),
        }
    }
}

#[repr(C)]
pub struct MdbIndexPage {
    pub pg: guint32,
    pub start_pos: i32,
    pub offset: i32,
    pub len: i32,
    pub rc: i32,
    pub idx_starts: [guint16; 2000],
    pub cache_value: [u8; 256],
}

impl Default for MdbIndexPage {
    fn default() -> Self {
        Self {
            pg: 0,
            start_pos: 0,
            offset: 0,
            len: 0,
            rc: 0,
            idx_starts: [0; 2000],
            cache_value: [0; 256],
        }
    }
}

#[repr(C)]
pub struct MdbIndexChain {
    pub cur_depth: i32,
    pub last_leaf_found: guint32,
    pub clean_up_mode: i32,
    pub pages: [MdbIndexPage; MDB_MAX_INDEX_DEPTH],
}

impl Default for MdbIndexChain {
    fn default() -> Self {
        Self {
            cur_depth: 0,
            last_leaf_found: 0,
            clean_up_mode: 0,
            pages: std::array::from_fn(|_| MdbIndexPage::default()),
        }
    }
}

#[repr(C)]
pub struct MdbTableDef {
    pub entry: *mut MdbCatalogEntry,
    pub name: [c_char; MDB_MAX_OBJ_NAME + 1],
    pub num_cols: u32,
    pub columns: *mut GPtrArray,
    pub num_rows: u32,
    pub index_start: i32,
    pub num_real_idxs: u32,
    pub num_idxs: u32,
    pub indices: *mut GPtrArray,
    pub first_data_pg: guint32,
    pub cur_pg_num: guint32,
    pub cur_phys_pg: guint32,
    pub cur_row: u32,
    pub noskip_del: i32, /* don't skip deleted rows */
    /* object allocation map */
    pub map_base_pg: guint32,
    pub map_sz: usize,
    pub usage_map: *mut u8,
    /* pages with free space left */
    pub freemap_base_pg: guint32,
    pub freemap_sz: usize,
    pub free_usage_map: *mut u8,
    /* query planner */
    pub sarg_tree: *mut MdbSargNode,
    pub strategy: MdbStrategy,
    pub scan_idx: *mut MdbIndex,
    pub mdbidx: *mut MdbHandle,
    pub chain: *mut MdbIndexChain,
    pub props: *mut MdbProperties,
    pub num_var_cols: u32, /* to know if row has variable columns */
    /* temp table */
    pub is_temp_table: u32,
    pub temp_table_pages: *mut GPtrArray,
}

#[repr(C)]
pub struct mdbindex {
    pub index_num: i32,
    pub name: [c_char; MDB_MAX_OBJ_NAME + 1],
    pub index_type: u8,
    pub first_pg: guint32,
    pub num_rows: i32, /* number rows in index */
    pub num_keys: u32,
    pub key_col_num: [std::os::raw::c_short; MDB_MAX_IDX_COLS],
    pub key_col_order: [u8; MDB_MAX_IDX_COLS],
    pub flags: u8,
    pub table: *mut MdbTableDef,
}

#[repr(C)]
pub struct MdbColumnProp {
    pub name: [c_char; MDB_MAX_OBJ_NAME + 1],
}

#[repr(C)]
#[derive(Default)]
pub struct MdbField {
    pub value: *mut c_void,
    pub siz: i32,
    pub start: i32,
    pub is_null: u8,
    pub is_fixed: u8,
    pub colnum: i32,
    pub offset: i32,
}

#[repr(C)]
#[derive(Default)]
pub struct MdbSarg {
    pub op: i32,
    pub value: MdbAny,
}

/// Pure-Rust replacement for `libc::tm` (broken-down calendar time).
///
/// Mirrors the C `struct tm` layout for the prefix the crate actually uses
/// (everything up to and including `tm_isdst`). Used by the date conversion
/// helpers in `libmdb::data` and the SQL engine's strptime/gmtime emulations.
///
/// Defined here (rather than alongside the date routines) because it is part
/// of the public conversion API.
#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Tm {
    pub tm_sec: i32,
    pub tm_min: i32,
    pub tm_hour: i32,
    pub tm_mday: i32,
    pub tm_mon: i32,
    pub tm_year: i32,
    pub tm_wday: i32,
    pub tm_yday: i32,
    pub tm_isdst: i32,
}

/// Pure-Rust replacement for the C `FILE *` formerly stored in
/// [`MdbFile::stream`]. Either a real OS file or an in-memory buffer.
///
/// `Read` / `Write` / `Seek` are implemented by delegating to the underlying
/// variant. Writes against the in-memory variant fall through to the
/// `Cursor<Box<[u8]>>` (which grows in place, bounded by the boxed slice).
pub enum MdbStream {
    File(std::fs::File),
    Mem(std::io::Cursor<Box<[u8]>>),
}

impl std::io::Read for MdbStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            MdbStream::File(f) => f.read(buf),
            MdbStream::Mem(c) => c.read(buf),
        }
    }
}

impl std::io::Write for MdbStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            MdbStream::File(f) => f.write(buf),
            MdbStream::Mem(c) => c.write(buf),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            MdbStream::File(f) => f.flush(),
            MdbStream::Mem(c) => c.flush(),
        }
    }
}

impl std::io::Seek for MdbStream {
    fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
        match self {
            MdbStream::File(f) => f.seek(pos),
            MdbStream::Mem(c) => c.seek(pos),
        }
    }
    fn stream_position(&mut self) -> std::io::Result<u64> {
        match self {
            MdbStream::File(f) => f.stream_position(),
            MdbStream::Mem(c) => c.stream_position(),
        }
    }
}

/* ------------------------------------------------------------------ */
/* idiomatic accessors over the inline `[c_char; N]` name/format        */
/* buffers (saves callers from `CStr::from_ptr(self.X.as_ptr())`)      */
/* ------------------------------------------------------------------ */

/// Helper: a `[c_char; N]` field is a NUL-terminated C string up to N bytes.
/// Reinterpret as `&[u8]` and slice up to (and including) the NUL terminator.
#[inline]
fn cbuf_to_cstr<const N: usize>(buf: &[c_char; N]) -> &std::ffi::CStr {
    // SAFETY: the buffer's lifetime is tied to `buf`'s borrow. We bound the
    // search to N bytes; `CStr::from_bytes_until_nul` returns an error if no
    // NUL is found (fall back to empty CStr in that pathological case).
    let bytes: &[u8] = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, N) };
    std::ffi::CStr::from_bytes_until_nul(bytes).unwrap_or(c"")
}

impl MdbCatalogEntry {
    /// Object name as a borrowed `&CStr`.
    #[inline]
    pub fn name(&self) -> &std::ffi::CStr {
        cbuf_to_cstr(&self.object_name)
    }
    /// Object name as raw bytes (no trailing NUL).
    #[inline]
    pub fn name_bytes(&self) -> &[u8] {
        self.name().to_bytes()
    }
    /// Object name as a UTF-8 string (lossy on invalid bytes).
    #[inline]
    pub fn name_str(&self) -> std::borrow::Cow<'_, str> {
        self.name().to_string_lossy()
    }
}

impl MdbColumn {
    #[inline]
    pub fn name(&self) -> &std::ffi::CStr {
        cbuf_to_cstr(&self.name)
    }
    #[inline]
    pub fn name_bytes(&self) -> &[u8] {
        self.name().to_bytes()
    }
    #[inline]
    pub fn name_str(&self) -> std::borrow::Cow<'_, str> {
        self.name().to_string_lossy()
    }
}

impl MdbTableDef {
    #[inline]
    pub fn name(&self) -> &std::ffi::CStr {
        cbuf_to_cstr(&self.name)
    }
    #[inline]
    pub fn name_bytes(&self) -> &[u8] {
        self.name().to_bytes()
    }
    #[inline]
    pub fn name_str(&self) -> std::borrow::Cow<'_, str> {
        self.name().to_string_lossy()
    }
}

impl mdbindex {
    #[inline]
    pub fn name(&self) -> &std::ffi::CStr {
        cbuf_to_cstr(&self.name)
    }
    #[inline]
    pub fn name_bytes(&self) -> &[u8] {
        self.name().to_bytes()
    }
    #[inline]
    pub fn name_str(&self) -> std::borrow::Cow<'_, str> {
        self.name().to_string_lossy()
    }
}

impl MdbColumnProp {
    #[inline]
    pub fn name(&self) -> &std::ffi::CStr {
        cbuf_to_cstr(&self.name)
    }
    #[inline]
    pub fn name_bytes(&self) -> &[u8] {
        self.name().to_bytes()
    }
    #[inline]
    pub fn name_str(&self) -> std::borrow::Cow<'_, str> {
        self.name().to_string_lossy()
    }
}

impl MdbHandle {
    /// The current date format (set by `mdb_set_date_fmt`).
    #[inline]
    pub fn date_fmt(&self) -> &std::ffi::CStr {
        cbuf_to_cstr(&self.date_fmt)
    }
    /// The current short-date format (set by `mdb_set_shortdate_fmt`).
    #[inline]
    pub fn shortdate_fmt(&self) -> &std::ffi::CStr {
        cbuf_to_cstr(&self.shortdate_fmt)
    }
}

impl MdbFile {
    /// Database password (empty if none).
    #[inline]
    pub fn db_passwd(&self) -> &std::ffi::CStr {
        cbuf_to_cstr(&self.db_passwd)
    }
}
