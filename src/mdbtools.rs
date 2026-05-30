//! `include/mdbtools.h.in` - shared types, enums and constants for the whole
//! library. The C function prototypes declared in this header are implemented
//! (and therefore translated) in the individual `libmdb/*.rs` modules.

use std::os::raw::{c_char, c_void};

use std::collections::HashMap;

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
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum MdbStrategy {
    #[default]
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
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum MdbUuidFormat {
    /// `"{XXXX-XX-XX-XXXXXXXX}"` format
    #[default]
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

/// `typedef int (*MdbSargTreeFunc)(MdbSargNode *, void *data);`
pub type MdbSargTreeFunc = Option<unsafe extern "C" fn(*mut MdbSargNode, *mut c_void) -> i32>;

/// Backend name-quoting callback: `(schema, name) -> quoted`. `schema` is
/// `None` when there's no namespace. Returns owned bytes (no UTF-8 assumption).
pub type QuoteSchemaNameFunc = Option<fn(Option<&[u8]>, &[u8]) -> Vec<u8>>;
/// Backend case-normalisation callback: `name -> normalised` (owned bytes).
pub type NormaliseCaseFunc = Option<fn(&[u8]) -> Vec<u8>>;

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
    pub capabilities: u32, /* see MDB_SHEXP_* */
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
    pub collect: i32,
    pub pg_reads: u64,
}

#[repr(C)]
pub struct MdbFile {
    pub stream: *mut MdbStream,
    pub writable: i32,
    pub jet_version: u32,
    pub db_key: u32,
    pub db_passwd: [u8; 14],
    pub stats: *mut MdbStatistics,
    /* free map */
    pub map_sz: i32,
    pub free_map: *mut u8,
    /* reference count */
    pub refs: i32,
    pub code_page: u16,
    pub lang_id: u16,
}

/// offset to row count on data pages...version dependant
#[repr(C)]
pub struct MdbFormatConstants {
    pub pg_size: isize,
    pub row_count_offset: u16,
    pub tab_num_rows_offset: u16,
    pub tab_num_cols_offset: u16,
    pub tab_num_idxs_offset: u16,
    pub tab_num_ridxs_offset: u16,
    pub tab_usage_map_offset: u16,
    pub tab_first_dpg_offset: u16,
    pub tab_cols_start_offset: u16,
    pub tab_ridx_entry_size: u16,
    pub col_flags_offset: u16,
    pub col_size_offset: u16,
    pub col_num_offset: u16,
    pub tab_col_entry_size: u16,
    pub tab_free_map_offset: u16,
    pub tab_col_offset_var: u16,
    pub tab_col_offset_fixed: u16,
    pub tab_row_col_num_offset: u16,
    pub col_scale_offset: u16,
    pub col_prec_offset: u16,
}

#[repr(C)]
pub struct MdbHandle {
    pub f: *mut MdbFile,
    pub cur_pg: u32,
    pub row_num: u16,
    pub cur_pos: u32,
    pub pg_buf: [u8; MDB_PGSIZE],
    pub alt_pg_buf: [u8; MDB_PGSIZE],
    pub fmt: &'static MdbFormatConstants,
    pub bind_size: usize,
    pub date_fmt: [u8; 64],
    pub shortdate_fmt: [u8; 64],
    pub repid_fmt: MdbUuidFormat,
    /// Boolean display strings. Point at `'static` byte slices chosen by
    /// `mdb_set_boolean_fmt_*` (no heap; codepage-agnostic bytes).
    pub boolean_false_value: Option<&'static [u8]>,
    pub boolean_true_value: Option<&'static [u8]>,
    pub num_catalog: u32,

    // Non-cloneable fields start here
    /// Catalog entries. Owned `MdbCatalogEntry` values (RAII). Frozen-after-
    /// build: built in one pass by `mdb_read_catalog`, never regrown while a
    /// `MdbTableDef.entry` alias is live, so plain `Vec<T>` is sound. `entry`
    /// aliases an element read-only and never outlives the catalog.
    pub catalog: Vec<MdbCatalogEntry>,
    pub default_backend: *mut MdbBackend,
    /// Active backend name as owned bytes (set by `mdb_set_default_backend`).
    pub backend_name: Vec<u8>,
    pub relationships_table: *mut MdbTableDef,
    pub relationships_values: [*mut c_char; 5],
    pub stats: *mut MdbStatistics,
    /// Registered SQL backends by name. Owned `HashMap`; the `MdbBackend`
    /// values are `Box`-allocated and freed in `mdb_remove_backends`.
    pub backends: HashMap<Vec<u8>, *mut MdbBackend>,
    /* HAVE_ICONV_H build: iconv descriptors */
    pub iconv_in: iconv_t,
    pub iconv_out: iconv_t,
}

impl Default for MdbHandle {
    fn default() -> Self {
        Self {
            f: std::ptr::null_mut(),
            cur_pg: 0,
            row_num: 0,
            cur_pos: 0,
            pg_buf: [0; MDB_PGSIZE],
            alt_pg_buf: [0; MDB_PGSIZE],
            // Placeholder; `mdb_open` sets the real format once the Jet version
            // is known. (Kept a `&'static` so existing `(*mdb).fmt` deref sites
            // are unchanged.)
            fmt: &crate::libmdb::file::MdbJet3Constants,
            bind_size: 0,
            date_fmt: [0; 64],
            shortdate_fmt: [0; 64],
            repid_fmt: MdbUuidFormat::default(),
            boolean_false_value: None,
            boolean_true_value: None,
            num_catalog: 0,
            catalog: Vec::new(),
            default_backend: std::ptr::null_mut(),
            backend_name: Vec::new(),
            relationships_table: std::ptr::null_mut(),
            relationships_values: [std::ptr::null_mut(); 5],
            stats: std::ptr::null_mut(),
            backends: HashMap::new(),
            iconv_in: std::ptr::null_mut(),
            iconv_out: std::ptr::null_mut(),
        }
    }
}

#[repr(C)]
pub struct MdbCatalogEntry {
    pub mdb: *mut MdbHandle,
    pub object_name: [u8; MDB_MAX_OBJ_NAME + 1],
    pub object_type: i32,
    pub table_pg: u64, /* misnomer since object may not be a table */
    /// Property blocks for this catalog object. Owned `MdbProperties` values
    /// (RAII). Assigned whole-Vec once (`mdb_kkd_to_props`), never appended, so
    /// plain `Vec<T>` is sound. Aliased read-only via the scalar
    /// `MdbTableDef.props`/`MdbColumn.props` raw pointers (re-derived from an
    /// element; never outlive the owning entry).
    pub props: Vec<MdbProperties>,
    pub flags: i32,
}

impl Default for MdbCatalogEntry {
    fn default() -> Self {
        Self {
            mdb: std::ptr::null_mut(),
            object_name: [0; MDB_MAX_OBJ_NAME + 1],
            object_type: 0,
            table_pg: 0,
            props: Vec::new(),
            flags: 0,
        }
    }
}

impl Clone for MdbCatalogEntry {
    /// Shallow copy with a fresh-empty `props` (the C `g_memdup` of an entry in
    /// `mdb_clone_handle` always reset `props` to NULL afterwards anyway).
    fn clone(&self) -> Self {
        Self {
            mdb: self.mdb,
            object_name: self.object_name,
            object_type: self.object_type,
            table_pg: self.table_pg,
            props: Vec::new(),
            flags: self.flags,
        }
    }
}

#[repr(C)]
pub struct MdbProperties {
    /// Property-block name (raw bytes, no trailing NUL), or `None`. Owned —
    /// freed when the struct drops. No UTF-8 assumption.
    pub name: Option<Vec<u8>>,
    /// Property name → value, both raw bytes. Keys carry no trailing NUL;
    /// values DO (so `lookup(...).as_ptr() as *const c_char` stays valid for
    /// the C-string consumers). No UTF-8 assumption.
    pub hash: HashMap<Vec<u8>, Vec<u8>>,
}

impl Default for MdbProperties {
    fn default() -> Self {
        Self {
            name: None,
            hash: HashMap::new(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union MdbAny {
    pub i: i32,
    pub d: f64,
    pub s: [u8; 256],
}

impl Default for MdbAny {
    fn default() -> Self {
        Self { i: 0 }
    }
}

#[repr(C)]
pub struct MdbColumn {
    pub table: *mut MdbTableDef,
    pub name: [u8; MDB_MAX_OBJ_NAME + 1],
    pub col_type: i32,
    pub col_size: i32,
    pub bind_ptr: *mut c_void,
    pub len_ptr: *mut i32,
    /// Column properties (currently unused by the read path; kept for parity).
    pub properties: HashMap<Vec<u8>, *mut c_void>,
    pub num_sargs: u32,
    /// Query sargs for this column. Owned `MdbSarg` values (RAII). These Vecs
    /// are frozen-after-build (all pushes precede any element alias), so plain
    /// `Vec<T>` is sound — no stable-address `Box` needed.
    pub sargs: Vec<MdbSarg>,
    pub idx_sarg_cache: Vec<MdbSarg>,
    pub is_fixed: u8,
    pub query_order: i32,
    /// current column order, does not include deletes
    pub col_num: i32,
    pub cur_value_start: i32,
    pub cur_value_len: i32,
    /* MEMO/OLE readers */
    pub cur_blob_pg_row: u32,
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
            properties: HashMap::new(),
            num_sargs: 0,
            sargs: Vec::new(),
            idx_sarg_cache: Vec::new(),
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

impl Clone for MdbColumn {
    /// Shallow copy: scalar/pointer fields are duplicated verbatim, but the
    /// owned sarg caches start fresh-empty (the C code's `g_memdup` of a column
    /// was only ever used for freshly-built temp columns, which carry no
    /// sargs). This avoids two `MdbColumn`s owning the same `MdbSarg` pointers.
    fn clone(&self) -> Self {
        Self {
            table: self.table,
            name: self.name,
            col_type: self.col_type,
            col_size: self.col_size,
            bind_ptr: self.bind_ptr,
            len_ptr: self.len_ptr,
            properties: HashMap::new(),
            num_sargs: 0,
            sargs: Vec::new(),
            idx_sarg_cache: Vec::new(),
            is_fixed: self.is_fixed,
            query_order: self.query_order,
            col_num: self.col_num,
            cur_value_start: self.cur_value_start,
            cur_value_len: self.cur_value_len,
            cur_blob_pg_row: self.cur_blob_pg_row,
            chunk_size: self.chunk_size,
            col_prec: self.col_prec,
            col_scale: self.col_scale,
            is_long_auto: self.is_long_auto,
            is_uuid_auto: self.is_uuid_auto,
            props: self.props,
            fixed_offset: self.fixed_offset,
            var_col_num: self.var_col_num,
            row_col_num: self.row_col_num,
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
    pub pg: u32,
    pub start_pos: i32,
    pub offset: i32,
    pub len: i32,
    pub rc: i32,
    pub idx_starts: [u16; 2000],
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
    pub last_leaf_found: u32,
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
    pub name: [u8; MDB_MAX_OBJ_NAME + 1],
    pub num_cols: u32,
    /// Column list. Owned `Box<MdbColumn>` elements (RAII — freed when the Vec
    /// drops). `Box` keeps each element at a stable heap address, so the raw
    /// `*mut MdbColumn` aliases handed out by `mdb_column` stay valid across
    /// `Vec` growth.
    pub columns: Vec<Box<MdbColumn>>,
    pub num_rows: u32,
    pub index_start: i32,
    pub num_real_idxs: u32,
    pub num_idxs: u32,
    /// Index list. Owned `MdbIndex` values (RAII). Frozen-after-build: the sole
    /// push loop finishes before any `mdb_index`/`scan_idx` alias is taken, and
    /// the Vec is never regrown, so plain `Vec<T>` is sound. `scan_idx` aliases
    /// an element read-only and never outlives the table.
    pub indices: Vec<MdbIndex>,
    pub first_data_pg: u32,
    pub cur_pg_num: u32,
    pub cur_phys_pg: u32,
    pub cur_row: u32,
    pub noskip_del: i32, /* don't skip deleted rows */
    /* object allocation map */
    pub map_base_pg: u32,
    pub map_sz: usize,
    pub usage_map: *mut u8,
    /* pages with free space left */
    pub freemap_base_pg: u32,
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
    /// In-memory pages backing a temp table. The `Vec` is owned by this
    /// struct (so `MdbTableDef` must be `Box`-allocated, not `g_new0`-zeroed);
    /// each element is a `g_malloc`-allocated page buffer still freed manually
    /// in `mdb_free_tabledef`.
    pub temp_table_pages: Vec<*mut u8>,
}

impl Default for MdbTableDef {
    fn default() -> Self {
        Self {
            entry: std::ptr::null_mut(),
            name: [0; MDB_MAX_OBJ_NAME + 1],
            num_cols: 0,
            columns: Vec::new(),
            num_rows: 0,
            index_start: 0,
            num_real_idxs: 0,
            num_idxs: 0,
            indices: Vec::new(),
            first_data_pg: 0,
            cur_pg_num: 0,
            cur_phys_pg: 0,
            cur_row: 0,
            noskip_del: 0,
            map_base_pg: 0,
            map_sz: 0,
            usage_map: std::ptr::null_mut(),
            freemap_base_pg: 0,
            freemap_sz: 0,
            free_usage_map: std::ptr::null_mut(),
            sarg_tree: std::ptr::null_mut(),
            strategy: MdbStrategy::default(),
            scan_idx: std::ptr::null_mut(),
            mdbidx: std::ptr::null_mut(),
            chain: std::ptr::null_mut(),
            props: std::ptr::null_mut(),
            num_var_cols: 0,
            is_temp_table: 0,
            temp_table_pages: Vec::new(),
        }
    }
}

#[repr(C)]
pub struct mdbindex {
    pub index_num: i32,
    pub name: [u8; MDB_MAX_OBJ_NAME + 1],
    pub index_type: u8,
    pub first_pg: u32,
    pub num_rows: i32, /* number rows in index */
    pub num_keys: u32,
    pub key_col_num: [std::os::raw::c_short; MDB_MAX_IDX_COLS],
    pub key_col_order: [u8; MDB_MAX_IDX_COLS],
    pub flags: u8,
    pub table: *mut MdbTableDef,
}

#[repr(C)]
pub struct MdbColumnProp {
    pub name: [u8; MDB_MAX_OBJ_NAME + 1],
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

/// Helper: a `[u8; N]` field is a NUL-terminated string up to N bytes.
/// Slice up to (and not including) the NUL terminator. No UTF-8 assumption —
/// the bytes are returned verbatim (Access stores codepage/UCS-2-derived data).
#[inline]
fn cbuf_bytes<const N: usize>(buf: &[u8; N]) -> &[u8] {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(N);
    &buf[..end]
}

/// Helper: same buffer as a borrowed `&CStr` (kept for the legacy `name()`
/// accessors). Built directly from the byte buffer — no `CStr::from_ptr`.
#[inline]
fn cbuf_to_cstr<const N: usize>(buf: &[u8; N]) -> &std::ffi::CStr {
    std::ffi::CStr::from_bytes_until_nul(buf).unwrap_or(c"")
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
