//! `include/mdbtools.h.in` - shared types, enums and constants for the whole
//! library. The C function prototypes declared in this header are implemented
//! (and therefore translated) in the individual `libmdb/*.rs` modules.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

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

/// locale handle (platform dependent); ODBC-only. Only ever holds the sentinel
/// `1` (set locale) or `0` (unset) and is never dereferenced, so an integer
/// handle models it without raw pointers.
pub type mdb_locale_t = usize;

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

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum MdbStrategy {
    #[default]
    MDB_TABLE_SCAN,
    MDB_LEAF_SCAN,
    MDB_INDEX_SCAN,
    MDB_ROWLIST_SCAN,
}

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
pub const MDB_BINEXPORT_NULL: i32 = 4;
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

/// Backend name-quoting callback: `(schema, name) -> quoted`. `schema` is
/// `None` when there's no namespace. Returns owned bytes (no UTF-8 assumption).
pub type QuoteSchemaNameFunc = Option<fn(Option<&[u8]>, &[u8]) -> Vec<u8>>;
/// Backend case-normalisation callback: `name -> normalised` (owned bytes).
pub type NormaliseCaseFunc = Option<fn(&[u8]) -> Vec<u8>>;

/* ------------------------------------------------------------------ */
/* structs                                                             */
/* ------------------------------------------------------------------ */
pub struct MdbBackendType {
    pub name: Option<&'static [u8]>,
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
    pub short_now: Option<&'static [u8]>,
    pub long_now: Option<&'static [u8]>,
    pub date_fmt: Option<&'static [u8]>,
    pub shortdate_fmt: Option<&'static [u8]>,
    pub charset_statement: Option<&'static [u8]>,
    pub drop_statement: Option<&'static [u8]>,
    pub constaint_not_empty_statement: Option<&'static [u8]>,
    pub column_comment_statement: Option<&'static [u8]>,
    pub per_column_comment_statement: Option<&'static [u8]>,
    pub table_comment_statement: Option<&'static [u8]>,
    pub per_table_comment_statement: Option<&'static [u8]>,
    pub quote_schema_name: QuoteSchemaNameFunc,
    pub create_table_statement: Option<&'static [u8]>,
    pub normalise_case: NormaliseCaseFunc,
}

#[derive(Default)]
pub struct MdbStatistics {
    pub collect: i32,
    pub pg_reads: u64,
}

pub struct MdbFile {
    /// The underlying file/buffer stream, owned. Shared between cloned handles
    /// via the enclosing `Rc<RefCell<MdbFile>>` (see `MdbHandle.f`).
    pub stream: MdbStream,
    pub writable: i32,
    pub jet_version: u32,
    pub db_key: u32,
    pub db_passwd: [u8; 14],
    pub code_page: u16,
    pub lang_id: u16,
}

/// offset to row count on data pages...version dependant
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

pub struct MdbHandle {
    /// The (possibly shared) file handle. Cloned handles (`mdb_clone_handle`,
    /// used for index scans) share the same `MdbFile` via `Rc`; `RefCell`
    /// gives the interior mutability the stream/init writes need.
    pub f: Option<Rc<RefCell<MdbFile>>>,
    pub cur_pg: u32,
    pub warned_short_types: [u8; 32],
    pub warned_types: [u8; 32],
    pub read_error: Option<String>,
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
    /// Active backend name as owned bytes (set by `mdb_set_default_backend`);
    /// the active backend itself is resolved on demand via
    /// [`MdbHandle::default_backend`].
    pub backend_name: Vec<u8>,
    /// Cached MSysRelationships table, iterated by `mdb_get_relationships`.
    /// Owned (was a leaked `*mut MdbTableDef`); dropping frees it.
    pub relationships_table: Option<Box<MdbTableDef>>,
    /// The 5 bound columns of MSysRelationships, iterated by
    /// `mdb_get_relationships`. Stored as 0-based indices into
    /// `relationships_table`'s `columns` Vec (resolved at use time); a slot is
    /// `None` when the corresponding column is absent.
    pub relationships_cols: [Option<usize>; 5],
    pub stats: Option<MdbStatistics>,
    /// Registered SQL backends by name. Owned `Box<MdbBackend>` values (RAII).
    pub backends: HashMap<Vec<u8>, Box<MdbBackend>>,
    /* iconv conversion descriptors (None until `mdb_iconv_init`) */
    pub iconv_in: Option<crate::libmdb::iconv::IconvDesc>,
    pub iconv_out: Option<crate::libmdb::iconv::IconvDesc>,
}

impl Default for MdbHandle {
    fn default() -> Self {
        Self {
            f: None,
            cur_pg: 0,
            warned_short_types: [0; 32],
            warned_types: [0; 32],
            read_error: None,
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
            backend_name: Vec::new(),
            relationships_table: None,
            relationships_cols: [None; 5],
            stats: None,
            backends: HashMap::new(),
            iconv_in: None,
            iconv_out: None,
        }
    }
}

pub struct MdbCatalogEntry {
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
            object_name: self.object_name,
            object_type: self.object_type,
            table_pg: self.table_pg,
            props: Vec::new(),
            flags: self.flags,
        }
    }
}

#[derive(Clone, Default)]
pub struct MdbProperties {
    /// Property-block name (raw bytes, no trailing NUL), or `None`. Owned —
    /// freed when the struct drops. No UTF-8 assumption.
    pub name: Option<Vec<u8>>,
    /// Property name → value, both raw bytes. Keys carry no trailing NUL;
    /// values DO (so `lookup(...).as_ptr() as *const c_char` stays valid for
    /// the C-string consumers). No UTF-8 assumption.
    pub hash: HashMap<Vec<u8>, Vec<u8>>,
}

/// A typed Access value. Replaces the old `MdbAny` C union (`i`/`d`/`s`) and,
/// progressively, the `*mut c_void` byte buffers throughout the value pipeline.
/// No UTF-8 assumption — textual data is raw codepage bytes.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum MdbValue {
    #[default]
    Null,
    Bool(bool),
    Int(i32),
    Double(f64),
    Money(i64),
    /// JET date serial (days since 1899-12-30, fractional = time of day).
    DateTime(f64),
    Text(Vec<u8>),
    Binary(Vec<u8>),
    Memo(Vec<u8>),
    Repid([u8; 16]),
    /// Decimal stored as its rendered digit bytes.
    Numeric(Vec<u8>),
}

impl MdbValue {
    /// Integer view (for `INT`-ish comparisons): `Double` truncates, `Bool`
    /// maps to 0/1, everything else is 0.
    pub fn as_i32(&self) -> i32 {
        match self {
            MdbValue::Int(i) => *i,
            MdbValue::Double(d) | MdbValue::DateTime(d) => *d as i32,
            MdbValue::Bool(b) => *b as i32,
            MdbValue::Money(m) => *m as i32,
            _ => 0,
        }
    }
    /// Float view (for `FLOAT`/`DOUBLE`/`DATETIME` comparisons).
    pub fn as_f64(&self) -> f64 {
        match self {
            MdbValue::Double(d) | MdbValue::DateTime(d) => *d,
            MdbValue::Int(i) => *i as f64,
            MdbValue::Money(m) => *m as f64,
            _ => 0.0,
        }
    }
    /// Raw byte view of a textual/binary value (empty for non-byte variants).
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            MdbValue::Text(v) | MdbValue::Binary(v) | MdbValue::Memo(v) | MdbValue::Numeric(v) => v,
            MdbValue::Repid(b) => b,
            _ => &[],
        }
    }
    /// True when this value was parsed as an integer literal (the old
    /// `val_type == MDB_INT` check used by the DATETIME sarg coercion).
    pub fn is_int(&self) -> bool {
        matches!(self, MdbValue::Int(_))
    }

    /// True when a value is actually present (the old `!field.value.is_null()`
    /// pointer test used by the temp-table pack path).
    pub fn is_set(&self) -> bool {
        !matches!(self, MdbValue::Null)
    }

    /// Decode the raw on-disk field bytes of a column of `col_type` into a
    /// typed value. This is the single source of truth for cracking a row
    /// field — `mdb_crack_row` and the index-key path both call it, so the
    /// numeric reads here mirror the old `mdb_test_sarg` byte interpretation
    /// exactly (little-endian, matching `mdb_get_int16`/`int32`/`single`/
    /// `double`). Textual/blob types keep their raw codepage bytes (no UTF-8
    /// assumption); MEMO/OLE in-row bytes are the LVAL reference, read lazily
    /// by the consumer.
    pub fn decode(col_type: i32, bytes: &[u8]) -> MdbValue {
        let b = |i: usize| -> u32 { bytes.get(i).copied().unwrap_or(0) as u32 };
        match col_type {
            MDB_BOOL => MdbValue::Null, // truth lives in the null bitmask
            MDB_BYTE => MdbValue::Int(b(0) as i32),
            MDB_INT => MdbValue::Int((b(0) | (b(1) << 8)) as i32),
            MDB_LONGINT => MdbValue::Int((b(0) | (b(1) << 8) | (b(2) << 16) | (b(3) << 24)) as i32),
            MDB_FLOAT => {
                let g = b(0) | (b(1) << 8) | (b(2) << 16) | (b(3) << 24);
                MdbValue::Double(f32::from_bits(g) as f64)
            }
            MDB_DOUBLE | MDB_DATETIME => {
                let g = (b(0) as u64)
                    | ((b(1) as u64) << 8)
                    | ((b(2) as u64) << 16)
                    | ((b(3) as u64) << 24)
                    | ((b(4) as u64) << 32)
                    | ((b(5) as u64) << 40)
                    | ((b(6) as u64) << 48)
                    | ((b(7) as u64) << 56);
                let d = f64::from_bits(g);
                if col_type == MDB_DATETIME {
                    MdbValue::DateTime(d)
                } else {
                    MdbValue::Double(d)
                }
            }
            MDB_TEXT => MdbValue::Text(bytes.to_vec()),
            MDB_MEMO => MdbValue::Memo(bytes.to_vec()),
            // OLE / BINARY / NUMERIC / REPID / MONEY: keep the raw on-disk bytes.
            _ => MdbValue::Binary(bytes.to_vec()),
        }
    }

    /// Encode this value back to its on-disk byte representation for a column
    /// of `col_type` (inverse of [`MdbValue::decode`], used by
    /// `mdb_pack_row`). Numeric variants re-encode little-endian at the
    /// column's natural width; byte-carrying variants pass through verbatim,
    /// so crack→pack of an unchanged column is byte-exact.
    pub fn to_disk_bytes(&self, col_type: i32) -> Vec<u8> {
        match self {
            MdbValue::Null | MdbValue::Bool(_) => Vec::new(),
            MdbValue::Int(v) => match col_type {
                MDB_BYTE => vec![*v as u8],
                MDB_INT => (*v as u16).to_le_bytes().to_vec(),
                _ => (*v).to_le_bytes().to_vec(),
            },
            MdbValue::Double(d) => {
                if col_type == MDB_FLOAT {
                    (*d as f32).to_bits().to_le_bytes().to_vec()
                } else {
                    d.to_bits().to_le_bytes().to_vec()
                }
            }
            MdbValue::DateTime(d) => d.to_bits().to_le_bytes().to_vec(),
            MdbValue::Money(m) => m.to_le_bytes().to_vec(),
            MdbValue::Text(v) | MdbValue::Binary(v) | MdbValue::Memo(v) | MdbValue::Numeric(v) => {
                v.clone()
            }
            MdbValue::Repid(b) => b.to_vec(),
        }
    }
}

pub struct MdbColumn {
    pub name: [u8; MDB_MAX_OBJ_NAME + 1],
    pub col_type: i32,
    pub col_size: i32,
    /// Whether this column is bound for output. When set, each fetched row
    /// formats this column's value into `bound_value` (replacing the old
    /// `bind_ptr`/`len_ptr` raw user pointers — the column now owns its buffer).
    pub bound: bool,
    /// Owned output buffer, sized at bind time. Holds the NUL-terminated
    /// formatted display string (or raw OLE bytes) of the current row's value.
    pub bound_value: Vec<u8>,
    /// Number of meaningful bytes written into `bound_value` for the current
    /// row (the old `*len_ptr`).
    pub bound_len: i32,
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
    pub cur_value_is_null: u8,
    /* MEMO/OLE readers */
    pub cur_blob_pg_row: u32,
    pub chunk_size: i32,
    /* numerics only */
    pub col_prec: i32,
    pub col_scale: i32,
    pub is_long_auto: u8,
    pub is_uuid_auto: u8,
    /// This column's own property block, cloned from the catalog entry at read
    /// time (was first a `*mut MdbProperties` alias, then an index into
    /// `entry.props`). Owning it removes the `col.table` back-pointer that the
    /// index-based form needed to reach `entry.props`.
    pub props: Option<MdbProperties>,
    /* info needed for handling deleted/added columns */
    pub fixed_offset: i32,
    pub var_col_num: u32,
    /// row column number order, including deleted columns
    pub row_col_num: i32,
}

impl Default for MdbColumn {
    fn default() -> Self {
        Self {
            name: [0; MDB_MAX_OBJ_NAME + 1],
            col_type: 0,
            col_size: 0,
            bound: false,
            bound_value: Vec::new(),
            bound_len: 0,
            num_sargs: 0,
            sargs: Vec::new(),
            idx_sarg_cache: Vec::new(),
            is_fixed: 0,
            query_order: 0,
            col_num: 0,
            cur_value_start: 0,
            cur_value_len: 0,
            cur_value_is_null: 0,
            cur_blob_pg_row: 0,
            chunk_size: 0,
            col_prec: 0,
            col_scale: 0,
            is_long_auto: 0,
            is_uuid_auto: 0,
            props: None,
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
            name: self.name,
            col_type: self.col_type,
            col_size: self.col_size,
            // Binding state is per-handle output wiring, not duplicated into a
            // cloned (temp) column.
            bound: false,
            bound_value: Vec::new(),
            bound_len: 0,
            num_sargs: 0,
            sargs: Vec::new(),
            idx_sarg_cache: Vec::new(),
            is_fixed: self.is_fixed,
            query_order: self.query_order,
            col_num: self.col_num,
            cur_value_start: self.cur_value_start,
            cur_value_len: self.cur_value_len,
            cur_value_is_null: self.cur_value_is_null,
            cur_blob_pg_row: self.cur_blob_pg_row,
            chunk_size: self.chunk_size,
            col_prec: self.col_prec,
            col_scale: self.col_scale,
            is_long_auto: self.is_long_auto,
            is_uuid_auto: self.is_uuid_auto,
            props: self.props.clone(),
            fixed_offset: self.fixed_offset,
            var_col_num: self.var_col_num,
            row_col_num: self.row_col_num,
        }
    }
}

pub struct mdbsargtree {
    pub op: i32,
    /// Column this leaf predicate tests: an index into the scanned table's
    /// `columns` (was a `*mut MdbColumn` alias). `None` for const-vs-const nodes.
    pub col: Option<usize>,
    pub value: MdbValue,
    /// Owning child edges of the sarg tree (was `*mut MdbSargNode`). Dropping a
    /// node recursively drops its subtree.
    pub left: Option<Box<MdbSargNode>>,
    pub right: Option<Box<MdbSargNode>>,
    /// Column name this sarg applies to (was a `Box::into_raw`'d `Vec<u8>`
    /// behind a `*mut c_void`).
    pub parent: Option<Vec<u8>>,
}

impl Default for mdbsargtree {
    fn default() -> Self {
        Self {
            op: 0,
            col: None,
            value: MdbValue::Null,
            left: None,
            right: None,
            parent: None,
        }
    }
}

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

pub struct MdbIndexChain {
    pub cur_depth: i32,
    pub last_leaf_found: u32,
    pub visited_leaves: std::collections::HashSet<u32>,
    pub clean_up_mode: i32,
    pub pages: [MdbIndexPage; MDB_MAX_INDEX_DEPTH],
}

impl Default for MdbIndexChain {
    fn default() -> Self {
        Self {
            cur_depth: 0,
            last_leaf_found: 0,
            visited_leaves: Default::default(),
            clean_up_mode: 0,
            pages: std::array::from_fn(|_| MdbIndexPage::default()),
        }
    }
}

pub struct MdbTableDef {
    /// The catalog entry this table was read from. Owned (a clone of the
    /// read-only `mdb.catalog` entry, or a dummy for temp tables) — was a
    /// `*mut MdbCatalogEntry` back-pointer alias. `entry.mdb` still reaches the
    /// handle.
    pub entry: Box<MdbCatalogEntry>,
    pub name: [u8; MDB_MAX_OBJ_NAME + 1],
    pub num_cols: u32,
    /// Column list. Owned `Box<MdbColumn>` elements (RAII — freed when the Vec
    /// drops). `Box` keeps each element at a stable heap address, so the raw
    /// `*mut MdbColumn` aliases handed out by `mdb_column` stay valid across
    /// `Vec` growth.
    pub columns: Vec<Box<MdbColumn>>,
    pub num_rows: u32,
    pub index_start: i32,
    pub row_list: Vec<u32>,
    pub index_start_pg: u32,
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
    pub usage_map: Vec<u8>,
    /* pages with free space left */
    pub freemap_base_pg: u32,
    pub freemap_sz: usize,
    pub free_usage_map: Vec<u8>,
    /* query planner */
    // Owns the active sarg tree (was a `NonNull` alias + a `Box::into_raw`
    // handoff from `MdbSQL::sarg_stack`). Now a plain owned `Box`: it moves out
    // of the stack into here, and drops recursively with the table (its
    // `left`/`right` children are also owned `Box`es). `None` when no sargs apply.
    pub sarg_tree: Option<Box<MdbSargNode>>,
    pub strategy: MdbStrategy,
    /// Index used by an index scan: an index into [`indices`](Self::indices)
    /// (was a `*mut MdbIndex` alias).
    pub scan_idx: Option<usize>,
    /// Cloned handle used to walk the index during an index scan. Owned (was a
    /// `*mut MdbHandle`); freed via `mdb_close` in `mdb_index_scan_free`.
    pub mdbidx: Option<Box<MdbHandle>>,
    pub chain: Option<Box<MdbIndexChain>>,
    /// Index of this table's property set within the owning
    /// `MdbCatalogEntry.props` (was a `*mut MdbProperties` alias).
    pub props: Option<usize>,
    pub num_var_cols: u32, /* to know if row has variable columns */
    /* temp table */
    pub is_temp_table: u32,
    /// In-memory pages backing a temp table. The `Vec` is owned by this
    /// struct (so `MdbTableDef` must be `Box`-allocated, not `g_new0`-zeroed);
    /// each element is a `g_malloc`-allocated page buffer still freed manually
    /// in `mdb_free_tabledef`.
    pub temp_table_pages: Vec<Vec<u8>>,
}

impl Default for MdbTableDef {
    fn default() -> Self {
        Self {
            entry: Box::new(MdbCatalogEntry::default()),
            name: [0; MDB_MAX_OBJ_NAME + 1],
            num_cols: 0,
            columns: Vec::new(),
            num_rows: 0,
            index_start: 0,
            row_list: Vec::new(),
            index_start_pg: 0,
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
            usage_map: Vec::new(),
            freemap_base_pg: 0,
            freemap_sz: 0,
            free_usage_map: Vec::new(),
            sarg_tree: None,
            strategy: MdbStrategy::default(),
            scan_idx: None,
            mdbidx: None,
            chain: None,
            props: None,
            num_var_cols: 0,
            is_temp_table: 0,
            temp_table_pages: Vec::new(),
        }
    }
}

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
}

impl Default for mdbindex {
    // Manual (not derived): the `name` array is larger than 32 elements, which
    // the `Default` derive macro doesn't cover. Value-equivalent to the old
    // `g_new0` / `std::mem::zeroed()` all-zero initialisation.
    fn default() -> Self {
        Self {
            index_num: 0,
            name: [0; MDB_MAX_OBJ_NAME + 1],
            index_type: 0,
            first_pg: 0,
            num_rows: 0,
            num_keys: 0,
            key_col_num: [0; MDB_MAX_IDX_COLS],
            key_col_order: [0; MDB_MAX_IDX_COLS],
            flags: 0,
        }
    }
}

#[derive(Default, Clone)]
pub struct MdbField {
    pub value: MdbValue,
    pub siz: i32,
    pub start: i32,
    pub is_null: u8,
    pub is_fixed: u8,
    pub colnum: i32,
    pub offset: i32,
}

#[derive(Default, Clone)]
pub struct MdbSarg {
    pub op: i32,
    pub value: MdbValue,
}

/// Pure-Rust replacement for `libc::tm` (broken-down calendar time).
///
/// Mirrors the C `struct tm` layout for the prefix the crate actually uses
/// (everything up to and including `tm_isdst`). Used by the date conversion
/// helpers in `libmdb::data` and the SQL engine's strptime/gmtime emulations.
///
/// Defined here (rather than alongside the date routines) because it is part
/// of the public conversion API.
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

impl MdbHandle {
    /// The active SQL backend, resolved from `backend_name` (was the
    /// `default_backend: *mut MdbBackend` alias into `backends`).
    #[inline]
    pub fn default_backend(&self) -> Option<&MdbBackend> {
        self.backends.get(&self.backend_name).map(|b| b.as_ref())
    }
    /// Raw-pointer view of [`default_backend`](Self::default_backend) for the
    /// call sites that still thread a `*const MdbBackend`. Null if unset.
    #[inline]
    pub fn default_backend_ptr(&self) -> *const MdbBackend {
        self.default_backend()
            .map_or(std::ptr::null(), |b| b as *const MdbBackend)
    }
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
