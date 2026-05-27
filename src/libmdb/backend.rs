use std::os::raw::{c_char, c_int, c_void, c_uchar};
use std::ptr;
use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::data::*;
use crate::libmdb::table::*;
use crate::libmdb::index::*;
use crate::libmdb::iconv::*;

/* ------------------------------------------------------------------ */
/* local glib-ish helpers not present in fakeglib                      */
/* ------------------------------------------------------------------ */
unsafe fn g_malloc(size: usize) -> *mut c_void {
    libc::malloc(size)
}
unsafe fn g_malloc0(size: usize) -> *mut c_void {
    libc::calloc(1, size)
}
unsafe fn g_free(ptr: *mut c_void) {
    libc::free(ptr)
}
/// g_str_hash callback
unsafe extern "C" fn g_str_hash(v: gconstpointer) -> guint {
    /* glib's djb2-ish hash */
    let mut p = v as *const c_uchar;
    let mut h: u32 = 5381;
    while *p != 0 {
        h = h.wrapping_mul(33).wrapping_add(*p as u32);
        p = p.add(1);
    }
    h
}
unsafe fn g_ascii_strcasecmp(s1: *const c_char, s2: *const c_char) -> c_int {
    libc::strcasecmp(s1, s2)
}

/// static const MdbBackendType mdb_access_types[]
pub static mut mdb_access_types: [MdbBackendType; 17] = [
    MdbBackendType { name: ptr::null_mut(), needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // 0x00
    MdbBackendType { name: c"Boolean".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_BOOL 0x01
    MdbBackendType { name: c"Byte".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_BYTE 0x02
    MdbBackendType { name: c"Integer".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_INT 0x03
    MdbBackendType { name: c"Long Integer".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_LONGINT 0x04
    MdbBackendType { name: c"Currency".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_MONEY 0x05
    MdbBackendType { name: c"Single".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_FLOAT 0x06
    MdbBackendType { name: c"Double".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_DOUBLE 0x07
    MdbBackendType { name: c"DateTime".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_DATETIME 0x08
    MdbBackendType { name: c"Binary".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_BINARY 0x09
    MdbBackendType { name: c"Text".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 1 }, // MDB_TEXT 0x0a
    MdbBackendType { name: c"OLE".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 1, needs_char_length: 0 }, // MDB_OLE 0x0b
    MdbBackendType { name: c"Memo/Hyperlink".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 1 }, // MDB_MEMO 0x0c
    MdbBackendType { name: ptr::null_mut(), needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // 0x0d
    MdbBackendType { name: ptr::null_mut(), needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // 0x0e
    MdbBackendType { name: c"Replication ID".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_REPID 0x0f
    MdbBackendType { name: c"Numeric".as_ptr() as *mut c_char, needs_precision: 1, needs_scale: 1, needs_byte_length: 0, needs_char_length: 0 }, // MDB_NUMERIC 0x10
];

/// static const MdbBackendType mdb_oracle_types[]
pub static mut mdb_oracle_types: [MdbBackendType; 17] = [
    MdbBackendType { name: ptr::null_mut(), needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // 0x00
    MdbBackendType { name: c"NUMBER(1)".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_BOOL
    MdbBackendType { name: c"NUMBER(3)".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_BYTE
    MdbBackendType { name: c"NUMBER(5)".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_INT
    MdbBackendType { name: c"NUMBER(11)".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_LONGINT
    MdbBackendType { name: c"NUMBER(15,2)".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_MONEY
    MdbBackendType { name: c"FLOAT".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_FLOAT
    MdbBackendType { name: c"FLOAT".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_DOUBLE
    MdbBackendType { name: c"TIMESTAMP".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_DATETIME
    MdbBackendType { name: c"BINARY".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_BINARY
    MdbBackendType { name: c"VARCHAR2".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 1 }, // MDB_TEXT
    MdbBackendType { name: c"BLOB".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_OLE
    MdbBackendType { name: c"CLOB".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_MEMO
    MdbBackendType { name: ptr::null_mut(), needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // 0x0d
    MdbBackendType { name: ptr::null_mut(), needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // 0x0e
    MdbBackendType { name: c"NUMBER".as_ptr() as *mut c_char, needs_precision: 1, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_REPID
    MdbBackendType { name: c"NUMBER".as_ptr() as *mut c_char, needs_precision: 1, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_NUMERIC
];

/// static const MdbBackendType mdb_oracle_shortdate_type
pub static mut mdb_oracle_shortdate_type: MdbBackendType =
    MdbBackendType { name: c"DATE".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 };

/// static const MdbBackendType mdb_sybase_types[]
pub static mut mdb_sybase_types: [MdbBackendType; 17] = [
    MdbBackendType { name: ptr::null_mut(), needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // 0x00
    MdbBackendType { name: c"bit".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_BOOL
    MdbBackendType { name: c"char".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 1, needs_char_length: 0 }, // MDB_BYTE
    MdbBackendType { name: c"smallint".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_INT
    MdbBackendType { name: c"int".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_LONGINT
    MdbBackendType { name: c"money".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_MONEY
    MdbBackendType { name: c"real".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_FLOAT
    MdbBackendType { name: c"float".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_DOUBLE
    MdbBackendType { name: c"smalldatetime".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_DATETIME
    MdbBackendType { name: c"varbinary".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 1, needs_char_length: 0 }, // MDB_BINARY
    MdbBackendType { name: c"nvarchar".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 1 }, // MDB_TEXT
    MdbBackendType { name: c"varbinary(max)".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_OLE
    MdbBackendType { name: c"nvarchar(max)".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_MEMO
    MdbBackendType { name: ptr::null_mut(), needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // 0x0d
    MdbBackendType { name: ptr::null_mut(), needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // 0x0e
    MdbBackendType { name: c"Sybase_Replication ID".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_REPID
    MdbBackendType { name: c"numeric".as_ptr() as *mut c_char, needs_precision: 1, needs_scale: 1, needs_byte_length: 0, needs_char_length: 0 }, // MDB_NUMERIC
];

/// static const MdbBackendType mdb_sybase_shortdate_type
pub static mut mdb_sybase_shortdate_type: MdbBackendType =
    MdbBackendType { name: c"DATE".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 };

/// static const MdbBackendType mdb_postgres_types[]
pub static mut mdb_postgres_types: [MdbBackendType; 17] = [
    MdbBackendType { name: ptr::null_mut(), needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // 0x00
    MdbBackendType { name: c"BOOLEAN".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_BOOL
    MdbBackendType { name: c"SMALLINT".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_BYTE
    MdbBackendType { name: c"INTEGER".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_INT
    MdbBackendType { name: c"INTEGER".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_LONGINT
    MdbBackendType { name: c"NUMERIC(15,2)".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_MONEY
    MdbBackendType { name: c"REAL".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_FLOAT
    MdbBackendType { name: c"DOUBLE PRECISION".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_DOUBLE
    MdbBackendType { name: c"TIMESTAMP WITHOUT TIME ZONE".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_DATETIME
    MdbBackendType { name: c"BYTEA".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_BINARY
    MdbBackendType { name: c"VARCHAR".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 1 }, // MDB_TEXT
    MdbBackendType { name: c"BYTEA".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_OLE
    MdbBackendType { name: c"TEXT".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_MEMO
    MdbBackendType { name: ptr::null_mut(), needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // 0x0d
    MdbBackendType { name: ptr::null_mut(), needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // 0x0e
    MdbBackendType { name: c"UUID".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_REPID
    MdbBackendType { name: c"NUMERIC".as_ptr() as *mut c_char, needs_precision: 1, needs_scale: 1, needs_byte_length: 0, needs_char_length: 0 }, // MDB_NUMERIC
];

/// static const MdbBackendType mdb_postgres_shortdate_type
pub static mut mdb_postgres_shortdate_type: MdbBackendType =
    MdbBackendType { name: c"DATE".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 };

/// static const MdbBackendType mdb_postgres_serial_type
pub static mut mdb_postgres_serial_type: MdbBackendType =
    MdbBackendType { name: c"SERIAL".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 };

/// static const MdbBackendType mdb_mysql_types[]
pub static mut mdb_mysql_types: [MdbBackendType; 17] = [
    MdbBackendType { name: ptr::null_mut(), needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // 0x00
    MdbBackendType { name: c"boolean".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_BOOL
    MdbBackendType { name: c"tinyint".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_BYTE
    MdbBackendType { name: c"smallint".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_INT
    MdbBackendType { name: c"int".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_LONGINT
    MdbBackendType { name: c"float".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_MONEY
    MdbBackendType { name: c"float".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_FLOAT
    MdbBackendType { name: c"double".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_DOUBLE
    MdbBackendType { name: c"datetime".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_DATETIME
    MdbBackendType { name: c"blob".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_BINARY
    MdbBackendType { name: c"varchar".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 1 }, // MDB_TEXT
    MdbBackendType { name: c"blob".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_OLE
    MdbBackendType { name: c"text".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_MEMO
    MdbBackendType { name: ptr::null_mut(), needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // 0x0d
    MdbBackendType { name: ptr::null_mut(), needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // 0x0e
    MdbBackendType { name: c"char(38)".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_REPID
    MdbBackendType { name: c"numeric".as_ptr() as *mut c_char, needs_precision: 1, needs_scale: 1, needs_byte_length: 0, needs_char_length: 0 }, // MDB_NUMERIC
];

/// static const MdbBackendType mdb_mysql_shortdate_type
pub static mut mdb_mysql_shortdate_type: MdbBackendType =
    MdbBackendType { name: c"date".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 };

/// static const MdbBackendType mdb_mysql_serial_type
pub static mut mdb_mysql_serial_type: MdbBackendType =
    MdbBackendType { name: c"int not null auto_increment unique".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 };

/// static const MdbBackendType mdb_sqlite_types[]
pub static mut mdb_sqlite_types: [MdbBackendType; 17] = [
    MdbBackendType { name: ptr::null_mut(), needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // 0x00
    MdbBackendType { name: c"INTEGER".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_BOOL
    MdbBackendType { name: c"INTEGER".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_BYTE
    MdbBackendType { name: c"INTEGER".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_INT
    MdbBackendType { name: c"INTEGER".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_LONGINT
    MdbBackendType { name: c"REAL".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_MONEY
    MdbBackendType { name: c"REAL".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_FLOAT
    MdbBackendType { name: c"REAL".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_DOUBLE
    MdbBackendType { name: c"DateTime".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_DATETIME
    MdbBackendType { name: c"BLOB".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_BINARY
    MdbBackendType { name: c"varchar".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_TEXT
    MdbBackendType { name: c"BLOB".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_OLE
    MdbBackendType { name: c"TEXT".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_MEMO
    MdbBackendType { name: ptr::null_mut(), needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // 0x0d
    MdbBackendType { name: ptr::null_mut(), needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // 0x0e
    MdbBackendType { name: c"INTEGER".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_REPID
    MdbBackendType { name: c"INTEGER".as_ptr() as *mut c_char, needs_precision: 0, needs_scale: 0, needs_byte_length: 0, needs_char_length: 0 }, // MDB_NUMERIC
];

/// enum { MDB_BACKEND_ACCESS .. MDB_BACKEND_SQLITE }
pub const MDB_BACKEND_ACCESS: c_int = 1;
pub const MDB_BACKEND_ORACLE: c_int = 2;
pub const MDB_BACKEND_SYBASE: c_int = 3;
pub const MDB_BACKEND_POSTGRES: c_int = 4;
pub const MDB_BACKEND_MYSQL: c_int = 5;
pub const MDB_BACKEND_SQLITE: c_int = 6;

#[repr(C)]
pub enum BackendEnum {
    MDB_BACKEND_ACCESS = 1,
    MDB_BACKEND_ORACLE,
    MDB_BACKEND_SYBASE,
    MDB_BACKEND_POSTGRES,
    MDB_BACKEND_MYSQL,
    MDB_BACKEND_SQLITE,
}

/// static void mdb_drop_backend(gpointer key, gpointer value, gpointer data)
unsafe extern "C" fn mdb_drop_backend(_key: gpointer, value: gpointer, _data: gpointer) {
    let backend = value as *mut MdbBackend;
    g_free(backend as *mut c_void);
}

/// static gchar *passthrough_unchanged(const gchar *str)
unsafe extern "C" fn passthrough_unchanged(str_: *const gchar) -> *mut gchar {
    str_ as *mut gchar
}

/// static gchar *to_lower_case(const gchar *str)
unsafe extern "C" fn to_lower_case(str_: *const gchar) -> *mut gchar {
    g_utf8_strdown(str_, -1)
}

/// gchar *mdb_normalise_and_replace(MdbHandle *mdb, gchar **str)
pub unsafe fn mdb_normalise_and_replace(mdb: *mut MdbHandle, str_: *mut *mut gchar) -> *mut gchar {
    let normalise_case = (*(*mdb).default_backend).normalise_case.unwrap();
    let normalised_str = normalise_case(*str_);
    if normalised_str != *str_ {
        /* Free and replace the old string only and only if a new string was created at a different memory location
         * so that we can account for the case where strings a just passed through unchanged.
         */
        libc::free(*str_ as *mut c_void);
        *str_ = normalised_str;
    }
    *str_
}

/// static gchar* quote_generic(const gchar *value, gchar quote_char, gchar escape_char)
unsafe fn quote_generic(mut value: *const gchar, quote_char: gchar, escape_char: gchar) -> *mut gchar {
    let result = g_malloc(1 + 4 * libc::strlen(value) + 2) as *mut gchar; // worst case scenario
    let mut pr = result;

    *pr = quote_char;
    pr = pr.add(1);
    loop {
        let c: c_uchar = *(value as *const c_uchar);
        value = value.add(1);
        if c == 0 {
            break;
        }
        if c < 32 {
            libc::sprintf(pr, c"\\%03o".as_ptr(), c as c_int);
            pr = pr.add(4);
            continue;
        } else if c == quote_char as c_uchar {
            *pr = escape_char;
            pr = pr.add(1);
        }
        *pr = c as gchar;
        pr = pr.add(1);
    }
    *pr = quote_char;
    pr = pr.add(1);
    *pr = b'\0' as gchar;
    pr = pr.add(1);
    let _ = pr;
    result
}

/// static gchar* quote_schema_name_bracket_merge(const gchar* schema, const gchar *name)
unsafe extern "C" fn quote_schema_name_bracket_merge(schema: *const gchar, name: *const gchar) -> *mut gchar {
    if !schema.is_null() {
        g_strconcat(c"[".as_ptr(), &[schema, c"_".as_ptr(), name, c"]".as_ptr(), ptr::null()])
    } else {
        g_strconcat(c"[".as_ptr(), &[name, c"]".as_ptr(), ptr::null()])
    }
}

/// static gchar* quote_schema_name_dquote(const gchar* schema, const gchar *name)
unsafe extern "C" fn quote_schema_name_dquote(schema: *const gchar, name: *const gchar) -> *mut gchar {
    if !schema.is_null() {
        let frag1 = quote_generic(schema, b'"' as gchar, b'"' as gchar);
        let frag2 = quote_generic(name, b'"' as gchar, b'"' as gchar);
        let result = g_strconcat(frag1, &[c".".as_ptr(), frag2 as *const gchar, ptr::null()]);
        g_free(frag1 as *mut c_void);
        g_free(frag2 as *mut c_void);
        return result;
    }
    quote_generic(name, b'"' as gchar, b'"' as gchar)
}

/// static gchar* quote_schema_name_rquotes_merge(const gchar* schema, const gchar *name)
unsafe extern "C" fn quote_schema_name_rquotes_merge(schema: *const gchar, name: *const gchar) -> *mut gchar {
    if !schema.is_null() {
        let combined = g_strconcat(schema, &[c"_".as_ptr(), name, ptr::null()]);
        let result = quote_generic(combined, b'`' as gchar, b'`' as gchar);
        g_free(combined as *mut c_void);
        return result;
    }
    quote_generic(name, b'`' as gchar, b'`' as gchar)
}

/// static gchar* quote_with_squotes(const gchar* value)
unsafe fn quote_with_squotes(value: *const gchar) -> *mut gchar {
    quote_generic(value, b'\'' as gchar, b'\'' as gchar)
}

/// const MdbBackendType* mdb_get_colbacktype(const MdbColumn *col)
pub unsafe fn mdb_get_colbacktype(col: *const MdbColumn) -> *const MdbBackendType {
    let backend = (*(*(*(*col).table).entry).mdb).default_backend;
    let col_type = (*col).col_type;
    if col_type > MDB_NUMERIC {
        return ptr::null();
    }
    if col_type == MDB_LONGINT && (*col).is_long_auto != 0 && !(*backend).type_autonum.is_null() {
        return (*backend).type_autonum;
    }
    if col_type == MDB_DATETIME && !(*backend).type_shortdate.is_null() {
        if mdb_col_is_shortdate(col) != 0 {
            return (*backend).type_shortdate;
        }
    }
    let entry = (*backend).types_table.add(col_type as usize);
    if *(*entry).name == 0 {
        return ptr::null();
    }
    entry
}

/// const char *mdb_get_colbacktype_string(const MdbColumn *col)
pub unsafe fn mdb_get_colbacktype_string(col: *const MdbColumn) -> *const c_char {
    let type_ = mdb_get_colbacktype(col);
    if type_.is_null() {
        // return NULL;
        thread_local! {
            static BUF: std::cell::UnsafeCell<[c_char; 16]> = const { std::cell::UnsafeCell::new([0; 16]) };
        }
        return BUF.with(|b| {
            let buf = b.get() as *mut c_char;
            libc::snprintf(buf, 16, c"Unknown_%04x".as_ptr(), (*col).col_type);
            buf as *const c_char
        });
    }
    (*type_).name
}

/// int mdb_colbacktype_takes_length(const MdbColumn *col)
pub unsafe fn mdb_colbacktype_takes_length(col: *const MdbColumn) -> c_int {
    let type_ = mdb_get_colbacktype(col);
    if type_.is_null() {
        return 0;
    }
    ((*type_).needs_precision != 0 || (*type_).needs_char_length != 0 || (*type_).needs_byte_length != 0) as c_int
}

/// static int mdb_colbacktype_takes_length_in_characters(const MdbColumn *col)
unsafe fn mdb_colbacktype_takes_length_in_characters(col: *const MdbColumn) -> c_int {
    let type_ = mdb_get_colbacktype(col);
    if type_.is_null() {
        return 0;
    }
    (*type_).needs_char_length as c_int
}

/// void mdb_init_backends(MdbHandle *mdb)
pub unsafe fn mdb_init_backends(mdb: *mut MdbHandle) {
    if !(*mdb).backends.is_null() {
        mdb_remove_backends(mdb);
    }
    (*mdb).backends = g_hash_table_new(Some(g_str_hash), Some(g_str_equal_g));

    mdb_register_backend(mdb, c"access".as_ptr() as *mut c_char,
        (MDB_SHEXP_DROPTABLE | MDB_SHEXP_CST_NOTNULL | MDB_SHEXP_DEFVALUES) as guint32,
        (&raw const mdb_access_types) as *const MdbBackendType, ptr::null(), ptr::null(),
        c"Date()".as_ptr(), c"Date()".as_ptr(),
        ptr::null(),
        ptr::null(),
        c"-- That file uses encoding %s\n".as_ptr(),
        c"DROP TABLE %s;\n".as_ptr(),
        ptr::null(),
        ptr::null(),
        ptr::null(),
        ptr::null(),
        ptr::null(),
        Some(quote_schema_name_bracket_merge));
    mdb_register_backend(mdb, c"sybase".as_ptr() as *mut c_char,
        (MDB_SHEXP_DROPTABLE | MDB_SHEXP_CST_NOTNULL | MDB_SHEXP_CST_NOTEMPTY | MDB_SHEXP_COMMENTS | MDB_SHEXP_DEFVALUES) as guint32,
        (&raw const mdb_sybase_types) as *const MdbBackendType, &raw const mdb_sybase_shortdate_type, ptr::null(),
        c"getdate()".as_ptr(), c"getdate()".as_ptr(),
        ptr::null(),
        ptr::null(),
        c"-- That file uses encoding %s\n".as_ptr(),
        c"DROP TABLE %s;\n".as_ptr(),
        c"ALTER TABLE %s ADD CHECK (%s <>'');\n".as_ptr(),
        c"COMMENT ON COLUMN %s.%s IS %s;\n".as_ptr(),
        ptr::null(),
        c"COMMENT ON TABLE %s IS %s;\n".as_ptr(),
        ptr::null(),
        Some(quote_schema_name_dquote));
    mdb_register_backend(mdb, c"oracle".as_ptr() as *mut c_char,
        (MDB_SHEXP_DROPTABLE | MDB_SHEXP_CST_NOTNULL | MDB_SHEXP_COMMENTS | MDB_SHEXP_INDEXES | MDB_SHEXP_RELATIONS | MDB_SHEXP_DEFVALUES) as guint32,
        (&raw const mdb_oracle_types) as *const MdbBackendType, &raw const mdb_oracle_shortdate_type, ptr::null(),
        c"current_date".as_ptr(), c"sysdate".as_ptr(),
        ptr::null(),
        ptr::null(),
        c"-- That file uses encoding %s\n".as_ptr(),
        c"DROP TABLE %s;\n".as_ptr(),
        ptr::null(),
        c"COMMENT ON COLUMN %s.%s IS %s;\n".as_ptr(),
        ptr::null(),
        c"COMMENT ON TABLE %s IS %s;\n".as_ptr(),
        ptr::null(),
        Some(quote_schema_name_dquote));
    mdbi_register_backend2(mdb, c"postgres".as_ptr() as *mut c_char,
        (MDB_SHEXP_DROPTABLE | MDB_SHEXP_CST_NOTNULL | MDB_SHEXP_CST_NOTEMPTY | MDB_SHEXP_COMMENTS | MDB_SHEXP_INDEXES | MDB_SHEXP_RELATIONS | MDB_SHEXP_DEFVALUES | MDB_SHEXP_BULK_INSERT) as guint32,
        (&raw const mdb_postgres_types) as *const MdbBackendType, &raw const mdb_postgres_shortdate_type, &raw const mdb_postgres_serial_type,
        c"current_date".as_ptr(), c"now()".as_ptr(),
        c"%Y-%m-%d %H:%M:%S".as_ptr(),
        c"%Y-%m-%d".as_ptr(),
        c"SET client_encoding = '%s';\n".as_ptr(),
        c"CREATE TABLE IF NOT EXISTS %s\n".as_ptr(),
        c"DROP TABLE IF EXISTS %s;\n".as_ptr(),
        c"ALTER TABLE %s ADD CHECK (%s <>'');\n".as_ptr(),
        c"COMMENT ON COLUMN %s.%s IS %s;\n".as_ptr(),
        ptr::null(),
        c"COMMENT ON TABLE %s IS %s;\n".as_ptr(),
        ptr::null(),
        Some(quote_schema_name_dquote),
        Some(to_lower_case));
    mdb_register_backend(mdb, c"mysql".as_ptr() as *mut c_char,
        (MDB_SHEXP_DROPTABLE | MDB_SHEXP_CST_NOTNULL | MDB_SHEXP_CST_NOTEMPTY | MDB_SHEXP_INDEXES | MDB_SHEXP_RELATIONS | MDB_SHEXP_DEFVALUES | MDB_SHEXP_BULK_INSERT) as guint32,
        (&raw const mdb_mysql_types) as *const MdbBackendType, &raw const mdb_mysql_shortdate_type, &raw const mdb_mysql_serial_type,
        c"current_date".as_ptr(), c"now()".as_ptr(),
        c"%Y-%m-%d %H:%M:%S".as_ptr(),
        c"%Y-%m-%d".as_ptr(),
        c"-- That file uses encoding %s\n".as_ptr(),
        c"DROP TABLE IF EXISTS %s;\n".as_ptr(),
        c"ALTER TABLE %s ADD CHECK (%s <>'');\n".as_ptr(),
        ptr::null(),
        c"COMMENT %s".as_ptr(),
        ptr::null(),
        c"COMMENT %s".as_ptr(),
        Some(quote_schema_name_rquotes_merge));
    mdb_register_backend(mdb, c"sqlite".as_ptr() as *mut c_char,
        (MDB_SHEXP_DROPTABLE | MDB_SHEXP_DEFVALUES | MDB_SHEXP_BULK_INSERT | MDB_SHEXP_INDEXES | MDB_SHEXP_CST_NOTNULL) as guint32,
        (&raw const mdb_sqlite_types) as *const MdbBackendType, ptr::null(), ptr::null(),
        c"date('now')".as_ptr(), c"date('now')".as_ptr(),
        c"%Y-%m-%d %H:%M:%S".as_ptr(),
        c"%Y-%m-%d".as_ptr(),
        c"-- That file uses encoding %s\n".as_ptr(),
        c"DROP TABLE IF EXISTS %s;\n".as_ptr(),
        ptr::null(),
        ptr::null(),
        ptr::null(),
        ptr::null(),
        ptr::null(),
        Some(quote_schema_name_rquotes_merge));
}

/// g_str_equal callback wrapper matching GEqualFunc signature
unsafe extern "C" fn g_str_equal_g(a: gconstpointer, b: gconstpointer) -> gboolean {
    g_str_equal(a, b)
}

/// MdbBackend *mdbi_register_backend2(...)
pub unsafe fn mdbi_register_backend2(
    mdb: *mut MdbHandle,
    backend_name: *mut c_char,
    capabilities: guint32,
    backend_type: *const MdbBackendType,
    type_shortdate: *const MdbBackendType,
    type_autonum: *const MdbBackendType,
    short_now: *const c_char,
    long_now: *const c_char,
    date_fmt: *const c_char,
    shortdate_fmt: *const c_char,
    charset_statement: *const c_char,
    create_table_statement: *const c_char,
    drop_statement: *const c_char,
    constraint_not_empty_statement: *const c_char,
    column_comment_statement: *const c_char,
    per_column_comment_statement: *const c_char,
    table_comment_statement: *const c_char,
    per_table_comment_statement: *const c_char,
    quote_schema_name: Option<unsafe extern "C" fn(*const gchar, *const gchar) -> *mut gchar>,
    normalise_case: Option<unsafe extern "C" fn(*const gchar) -> *mut gchar>,
) -> *mut MdbBackend {
    let backend = g_malloc0(std::mem::size_of::<MdbBackend>()) as *mut MdbBackend;
    (*backend).capabilities = capabilities;
    (*backend).types_table = backend_type;
    (*backend).type_shortdate = type_shortdate;
    (*backend).type_autonum = type_autonum;
    (*backend).short_now = short_now;
    (*backend).long_now = long_now;
    (*backend).date_fmt = date_fmt;
    (*backend).shortdate_fmt = shortdate_fmt;
    (*backend).charset_statement = charset_statement;
    (*backend).create_table_statement = create_table_statement;
    (*backend).drop_statement = drop_statement;
    (*backend).constaint_not_empty_statement = constraint_not_empty_statement;
    (*backend).column_comment_statement = column_comment_statement;
    (*backend).per_column_comment_statement = per_column_comment_statement;
    (*backend).table_comment_statement = table_comment_statement;
    (*backend).per_table_comment_statement = per_table_comment_statement;
    (*backend).quote_schema_name = quote_schema_name;
    (*backend).normalise_case = normalise_case;
    g_hash_table_insert((*mdb).backends, backend_name as *mut c_void, backend as *mut c_void);
    backend
}

/// void mdb_register_backend(...)
pub unsafe fn mdb_register_backend(
    mdb: *mut MdbHandle,
    backend_name: *mut c_char,
    capabilities: guint32,
    backend_type: *const MdbBackendType,
    type_shortdate: *const MdbBackendType,
    type_autonum: *const MdbBackendType,
    short_now: *const c_char,
    long_now: *const c_char,
    date_fmt: *const c_char,
    shortdate_fmt: *const c_char,
    charset_statement: *const c_char,
    drop_statement: *const c_char,
    constraint_not_empty_statement: *const c_char,
    column_comment_statement: *const c_char,
    per_column_comment_statement: *const c_char,
    table_comment_statement: *const c_char,
    per_table_comment_statement: *const c_char,
    quote_schema_name: Option<unsafe extern "C" fn(*const gchar, *const gchar) -> *mut gchar>,
) {
    mdbi_register_backend2(mdb, backend_name, capabilities,
        backend_type, type_shortdate, type_autonum,
        short_now, long_now,
        date_fmt, shortdate_fmt,
        charset_statement,
        c"CREATE TABLE %s\n".as_ptr(),
        drop_statement,
        constraint_not_empty_statement,
        column_comment_statement,
        per_column_comment_statement,
        table_comment_statement,
        per_table_comment_statement,
        quote_schema_name,
        Some(passthrough_unchanged));
}

/// void mdb_remove_backends(MdbHandle *mdb)
pub unsafe fn mdb_remove_backends(mdb: *mut MdbHandle) {
    g_hash_table_foreach((*mdb).backends, Some(mdb_drop_backend), ptr::null_mut());
    g_hash_table_destroy((*mdb).backends);
}

/// int mdb_set_default_backend(MdbHandle *mdb, const char *backend_name)
pub unsafe fn mdb_set_default_backend(mdb: *mut MdbHandle, backend_name: *const c_char) -> c_int {
    if (*mdb).backends.is_null() {
        mdb_init_backends(mdb);
    }
    let backend = g_hash_table_lookup((*mdb).backends, backend_name as *const c_void) as *mut MdbBackend;
    if !backend.is_null() {
        (*mdb).default_backend = backend;
        g_free((*mdb).backend_name as *mut c_void); // NULL is ok
        (*mdb).backend_name = g_strdup(backend_name);
        (*mdb).relationships_table = ptr::null_mut();
        if !(*backend).date_fmt.is_null() {
            mdb_set_date_fmt(mdb, (*backend).date_fmt);
        } else {
            mdb_set_date_fmt(mdb, c"%x %X".as_ptr());
        }
        if !(*backend).shortdate_fmt.is_null() {
            mdb_set_shortdate_fmt(mdb, (*backend).shortdate_fmt);
        } else {
            mdb_set_shortdate_fmt(mdb, c"%x".as_ptr());
        }
    }
    (!backend.is_null()) as c_int
}

/// static char *mdb_get_index_name(int backend, MdbTableDef *table, MdbIndex *idx)
unsafe fn mdb_get_index_name(backend: c_int, table: *mut MdbTableDef, idx: *mut MdbIndex) -> *mut c_char {
    let index_name: *mut c_char;

    match backend {
        x if x == MDB_BACKEND_MYSQL => {
            // appending table name to index often makes it too long for mysql
            if (*idx).index_type == 1 {
                // for mysql name of primary key is not used
                index_name = g_strdup(c"_pkey".as_ptr());
            } else {
                index_name = g_strdup((*idx).name.as_ptr());
            }
        }
        _ => {
            if (*idx).index_type == 1 {
                index_name = g_strconcat((*table).name.as_ptr(), &[c"_pkey".as_ptr(), ptr::null()]);
            } else {
                index_name = g_strconcat((*table).name.as_ptr(), &[c"_".as_ptr(), (*idx).name.as_ptr(), c"_idx".as_ptr(), ptr::null()]);
            }
        }
    }

    index_name
}

/// static void mdb_print_pk_if_sqlite(FILE *outfile, MdbTableDef *table)
unsafe fn mdb_print_pk_if_sqlite(outfile: *mut libc_FILE, table: *mut MdbTableDef) {
    let mdb = (*(*table).entry).mdb;
    // this is only necessary for sqlite
    if libc::strcmp((*mdb).backend_name, c"sqlite".as_ptr()) != 0 {
        return;
    }

    if (*table).indices.is_null() {
        mdb_read_indices(table);
    }

    for i in 0..(*table).num_idxs {
        let idx = g_ptr_array_index((*table).indices, i as usize) as *mut MdbIndex;
        if (*idx).index_type == 1 {
            libc::fprintf(outfile, c"\t, PRIMARY KEY (".as_ptr());
            for j in 0..(*idx).num_keys {
                if j != 0 {
                    libc::fprintf(outfile, c", ".as_ptr());
                }
                let col = g_ptr_array_index((*table).columns, ((*idx).key_col_num[j as usize] - 1) as usize) as *mut MdbColumn;
                let mut quoted_name = ((*(*mdb).default_backend).quote_schema_name.unwrap())(ptr::null(), (*col).name.as_ptr());
                quoted_name = mdb_normalise_and_replace(mdb, &mut quoted_name);
                libc::fprintf(outfile, c"%s".as_ptr(), quoted_name);
                if (*idx).index_type != 1 && (*idx).key_col_order[j as usize] != 0 {
                    /* no DESC for primary keys */
                    libc::fprintf(outfile, c" DESC".as_ptr());
                }

                g_free(quoted_name as *mut c_void);
            }
            libc::fprintf(outfile, c")\n".as_ptr());
        }
    }
}

/// static void mdb_print_indexes(FILE* outfile, MdbTableDef *table, char *dbnamespace)
unsafe fn mdb_print_indexes(outfile: *mut libc_FILE, table: *mut MdbTableDef, dbnamespace: *mut c_char) {
    let backend: c_int;
    let mdb = (*(*table).entry).mdb;

    if libc::strcmp((*mdb).backend_name, c"postgres".as_ptr()) == 0 {
        backend = MDB_BACKEND_POSTGRES;
    } else if libc::strcmp((*mdb).backend_name, c"mysql".as_ptr()) == 0 {
        backend = MDB_BACKEND_MYSQL;
    } else if libc::strcmp((*mdb).backend_name, c"oracle".as_ptr()) == 0 {
        backend = MDB_BACKEND_ORACLE;
    } else if libc::strcmp((*mdb).backend_name, c"sqlite".as_ptr()) == 0 {
        backend = MDB_BACKEND_SQLITE;
    } else {
        libc::fprintf(outfile, c"-- Indexes are not implemented for %s\n\n".as_ptr(), (*mdb).backend_name);
        return;
    }

    /* read indexes */
    if (*table).indices.is_null() {
        mdb_read_indices(table);
    }

    libc::fprintf(outfile, c"-- CREATE INDEXES ...\n".as_ptr());

    let mut quoted_table_name = ((*(*mdb).default_backend).quote_schema_name.unwrap())(dbnamespace, (*table).name.as_ptr());
    quoted_table_name = ((*(*mdb).default_backend).normalise_case.unwrap())(quoted_table_name);

    for i in 0..(*table).num_idxs {
        let idx = g_ptr_array_index((*table).indices, i as usize) as *mut MdbIndex;
        if (*idx).index_type == 2 {
            continue;
        }
        /* Sqlite3 primary keys have to be issued as a table constraint */
        if (*idx).index_type == 1 && backend == MDB_BACKEND_SQLITE {
            continue;
        }

        let index_name = mdb_get_index_name(backend, table, idx);
        let mut quoted_name = match backend {
            x if x == MDB_BACKEND_POSTGRES => {
                /* PostgreSQL index and constraint names are
                 * never namespaced in DDL (they are always
                 * created in same namespace as table), so
                 * omit namespace.
                 */
                ((*(*mdb).default_backend).quote_schema_name.unwrap())(ptr::null(), index_name)
            }
            _ => {
                ((*(*mdb).default_backend).quote_schema_name.unwrap())(dbnamespace, index_name)
            }
        };

        quoted_name = mdb_normalise_and_replace(mdb, &mut quoted_name);
        if (*idx).num_keys == 0 {
            libc::fprintf(outfile, c"-- WARNING: found no keys for index %s - ignored\n".as_ptr(), quoted_name);
            continue;
        }
        if (*idx).index_type == 1 {
            match backend {
                x if x == MDB_BACKEND_ORACLE || x == MDB_BACKEND_POSTGRES => {
                    libc::fprintf(outfile, c"ALTER TABLE %s ADD CONSTRAINT %s PRIMARY KEY (".as_ptr(), quoted_table_name, quoted_name);
                }
                x if x == MDB_BACKEND_MYSQL => {
                    libc::fprintf(outfile, c"ALTER TABLE %s ADD PRIMARY KEY (".as_ptr(), quoted_table_name);
                }
                _ => {}
            }
        } else {
            match backend {
                x if x == MDB_BACKEND_ORACLE || x == MDB_BACKEND_POSTGRES || x == MDB_BACKEND_SQLITE => {
                    libc::fprintf(outfile, c"CREATE".as_ptr());
                    if (*idx).flags as c_int & MDB_IDX_UNIQUE != 0 {
                        libc::fprintf(outfile, c" UNIQUE".as_ptr());
                    }
                    libc::fprintf(outfile, c" INDEX %s ON %s (".as_ptr(), quoted_name, quoted_table_name);
                }
                x if x == MDB_BACKEND_MYSQL => {
                    libc::fprintf(outfile, c"ALTER TABLE %s ADD".as_ptr(), quoted_table_name);
                    if (*idx).flags as c_int & MDB_IDX_UNIQUE != 0 {
                        libc::fprintf(outfile, c" UNIQUE".as_ptr());
                    }
                    libc::fprintf(outfile, c" INDEX %s (".as_ptr(), quoted_name);
                }
                _ => {}
            }
        }
        g_free(quoted_name as *mut c_void);
        libc::free(index_name as *mut c_void);

        for j in 0..(*idx).num_keys {
            if j != 0 {
                libc::fprintf(outfile, c", ".as_ptr());
            }
            let col = g_ptr_array_index((*table).columns, ((*idx).key_col_num[j as usize] - 1) as usize) as *mut MdbColumn;
            let mut quoted_name = ((*(*mdb).default_backend).quote_schema_name.unwrap())(ptr::null(), (*col).name.as_ptr());
            quoted_name = mdb_normalise_and_replace(mdb, &mut quoted_name);
            libc::fprintf(outfile, c"%s".as_ptr(), quoted_name);
            if (*idx).index_type != 1 && (*idx).key_col_order[j as usize] != 0 {
                /* no DESC for primary keys */
                libc::fprintf(outfile, c" DESC".as_ptr());
            }

            g_free(quoted_name as *mut c_void);
        }
        libc::fprintf(outfile, c");\n".as_ptr());
    }
    libc::fputc(b'\n' as c_int, outfile);

    g_free(quoted_table_name as *mut c_void);
}

/// static char *mdb_get_relationships(MdbHandle *mdb, const gchar *dbnamespace, const char* tablename)
unsafe fn mdb_get_relationships(mdb: *mut MdbHandle, dbnamespace: *const gchar, tablename: *const c_char) -> *mut c_char {
    let mut text: *mut gchar = ptr::null_mut(); /* String to be returned */
    let bound = (*mdb).relationships_values.as_mut_ptr(); /* Bound values */
    let mut backend: c_int = 0;
    let quoted_column_1: *mut c_char;
    let quoted_column_2: *mut c_char;
    let mut quoted_constraint_name: *mut c_char;
    let grbit: libc::c_long;

    if libc::strcmp((*mdb).backend_name, c"oracle".as_ptr()) == 0 {
        backend = MDB_BACKEND_ORACLE;
    } else if libc::strcmp((*mdb).backend_name, c"postgres".as_ptr()) == 0 {
        backend = MDB_BACKEND_POSTGRES;
    } else if libc::strcmp((*mdb).backend_name, c"mysql".as_ptr()) == 0 {
        backend = MDB_BACKEND_MYSQL;
    } else if (*mdb).relationships_table.is_null() {
        return ptr::null_mut();
    }

    if (*mdb).relationships_table.is_null() {
        (*mdb).relationships_table = mdb_read_table_by_name(mdb, c"MSysRelationships".as_ptr() as *mut gchar, MDB_TABLE);
        if (*mdb).relationships_table.is_null() || (*(*mdb).relationships_table).num_rows == 0 {
            libc::fprintf(stderr_file(), c"No MSysRelationships\n".as_ptr());
            return ptr::null_mut();
        }
        if mdb_read_columns((*mdb).relationships_table).is_null() {
            libc::fprintf(stderr_file(), c"Unable to read columns of MSysRelationships\n".as_ptr());
            return ptr::null_mut();
        }
        for i in 0..5 {
            *bound.add(i) = g_malloc0((*mdb).bind_size) as *mut c_char;
        }
        mdb_bind_column_by_name((*mdb).relationships_table, c"szColumn".as_ptr() as *mut gchar, *bound.add(0) as *mut c_void, ptr::null_mut());
        mdb_bind_column_by_name((*mdb).relationships_table, c"szObject".as_ptr() as *mut gchar, *bound.add(1) as *mut c_void, ptr::null_mut());
        mdb_bind_column_by_name((*mdb).relationships_table, c"szReferencedColumn".as_ptr() as *mut gchar, *bound.add(2) as *mut c_void, ptr::null_mut());
        mdb_bind_column_by_name((*mdb).relationships_table, c"szReferencedObject".as_ptr() as *mut gchar, *bound.add(3) as *mut c_void, ptr::null_mut());
        mdb_bind_column_by_name((*mdb).relationships_table, c"grbit".as_ptr() as *mut gchar, *bound.add(4) as *mut c_void, ptr::null_mut());
        mdb_rewind_table((*mdb).relationships_table);
    }
    if (*(*mdb).relationships_table).cur_row >= (*(*mdb).relationships_table).num_rows {
        /* past the last row */
        for i in 0..5 {
            g_free(*bound.add(i) as *mut c_void);
        }
        (*mdb).relationships_table = ptr::null_mut();
        return ptr::null_mut();
    }

    loop {
        if mdb_fetch_row((*mdb).relationships_table) == 0 {
            for i in 0..5 {
                g_free(*bound.add(i) as *mut c_void);
            }
            (*mdb).relationships_table = ptr::null_mut();
            return ptr::null_mut();
        }
        if tablename.is_null() || libc::strcmp(*bound.add(1), tablename) == 0 {
            break;
        }
    }

    let quoted_table_1 = ((*(*mdb).default_backend).quote_schema_name.unwrap())(dbnamespace, *bound.add(1));
    let quoted_table_2 = ((*(*mdb).default_backend).quote_schema_name.unwrap())(dbnamespace, *bound.add(3));
    grbit = libc::atoi(*bound.add(4)) as libc::c_long;
    let constraint_name = g_strconcat(*bound.add(1), &[c"_".as_ptr(), *bound.add(0) as *const c_char, c"_fk".as_ptr(), ptr::null()]);

    match backend {
        x if x == MDB_BACKEND_POSTGRES => {
            /* PostgreSQL index and constraint names are
             * never namespaced in DDL (they are always
             * created in same namespace as table), so
             * omit namespace.  Nor should column names
             * be namespaced.
             */
            quoted_constraint_name = ((*(*mdb).default_backend).quote_schema_name.unwrap())(ptr::null(), constraint_name);
            quoted_constraint_name = mdb_normalise_and_replace(mdb, &mut quoted_constraint_name);
            let mut qc1 = ((*(*mdb).default_backend).quote_schema_name.unwrap())(ptr::null(), *bound.add(0));
            qc1 = mdb_normalise_and_replace(mdb, &mut qc1);
            quoted_column_1 = qc1;
            let mut qc2 = ((*(*mdb).default_backend).quote_schema_name.unwrap())(ptr::null(), *bound.add(2));
            qc2 = mdb_normalise_and_replace(mdb, &mut qc2);
            quoted_column_2 = qc2;
        }
        _ => {
            /* Other databases, namespace constraint and
             * column names.
             */
            quoted_constraint_name = ((*(*mdb).default_backend).quote_schema_name.unwrap())(dbnamespace, constraint_name);
            quoted_column_1 = ((*(*mdb).default_backend).quote_schema_name.unwrap())(dbnamespace, *bound.add(0));
            quoted_column_2 = ((*(*mdb).default_backend).quote_schema_name.unwrap())(dbnamespace, *bound.add(2));
        }
    }
    g_free(constraint_name as *mut c_void);

    if grbit & 0x00000002 != 0 {
        text = g_strconcat(
            c"-- Relationship from ".as_ptr(),
            &[
                quoted_table_1 as *const c_char,
                c" (".as_ptr(), quoted_column_1 as *const c_char, c")".as_ptr(),
                c" to ".as_ptr(), quoted_table_2 as *const c_char, c"(".as_ptr(), quoted_column_2 as *const c_char, c")".as_ptr(),
                c" does not enforce integrity.\n".as_ptr(),
                ptr::null(),
            ]);
    } else {
        match backend {
            x if x == MDB_BACKEND_ORACLE => {
                text = g_strconcat(
                    c"ALTER TABLE ".as_ptr(),
                    &[
                        quoted_table_1 as *const c_char,
                        c" ADD CONSTRAINT ".as_ptr(), quoted_constraint_name as *const c_char,
                        c" FOREIGN KEY (".as_ptr(), quoted_column_1 as *const c_char, c")".as_ptr(),
                        c" REFERENCES ".as_ptr(), quoted_table_2 as *const c_char, c"(".as_ptr(), quoted_column_2 as *const c_char, c")".as_ptr(),
                        if grbit & 0x00001000 != 0 { c" ON DELETE CASCADE".as_ptr() } else { c"".as_ptr() },
                        c";\n".as_ptr(),
                        ptr::null(),
                    ]);
            }
            x if x == MDB_BACKEND_MYSQL => {
                text = g_strconcat(
                    c"ALTER TABLE ".as_ptr(),
                    &[
                        quoted_table_1 as *const c_char,
                        c" ADD CONSTRAINT ".as_ptr(), quoted_constraint_name as *const c_char,
                        c" FOREIGN KEY (".as_ptr(), quoted_column_1 as *const c_char, c")".as_ptr(),
                        c" REFERENCES ".as_ptr(), quoted_table_2 as *const c_char, c"(".as_ptr(), quoted_column_2 as *const c_char, c")".as_ptr(),
                        if grbit & 0x00000100 != 0 { c" ON UPDATE CASCADE".as_ptr() } else { c"".as_ptr() },
                        if grbit & 0x00001000 != 0 { c" ON DELETE CASCADE".as_ptr() } else { c"".as_ptr() },
                        c";\n".as_ptr(),
                        ptr::null(),
                    ]);
            }
            x if x == MDB_BACKEND_POSTGRES => {
                text = g_strconcat(
                    c"ALTER TABLE ".as_ptr(),
                    &[
                        quoted_table_1 as *const c_char,
                        c" ADD CONSTRAINT ".as_ptr(), quoted_constraint_name as *const c_char,
                        c" FOREIGN KEY (".as_ptr(), quoted_column_1 as *const c_char, c")".as_ptr(),
                        c" REFERENCES ".as_ptr(), quoted_table_2 as *const c_char, c"(".as_ptr(), quoted_column_2 as *const c_char, c")".as_ptr(),
                        if grbit & 0x00000100 != 0 { c" ON UPDATE CASCADE".as_ptr() } else { c"".as_ptr() },
                        if grbit & 0x00001000 != 0 { c" ON DELETE CASCADE".as_ptr() } else { c"".as_ptr() },
                        /* On some databases (eg PostgreSQL) we also want to set
                         * the constraints to be optionally deferrable, to
                         * facilitate out of order bulk loading.
                         */
                        c" DEFERRABLE".as_ptr(),
                        c" INITIALLY IMMEDIATE".as_ptr(),
                        c";\n".as_ptr(),
                        ptr::null(),
                    ]);
            }
            _ => {}
        }
    }
    g_free(quoted_table_1 as *mut c_void);
    g_free(quoted_column_1 as *mut c_void);
    g_free(quoted_table_2 as *mut c_void);
    g_free(quoted_column_2 as *mut c_void);
    g_free(quoted_constraint_name as *mut c_void);

    text as *mut c_char
}

/// static void generate_table_schema(FILE *outfile, MdbCatalogEntry *entry, char *dbnamespace, guint32 export_options)
unsafe fn generate_table_schema(outfile: *mut libc_FILE, entry: *mut MdbCatalogEntry, dbnamespace: *mut c_char, export_options: guint32) {
    let mdb = (*entry).mdb;
    let mut col: *mut MdbColumn;
    let mut quoted_name: *mut c_char;

    let mut quoted_table_name = ((*(*mdb).default_backend).quote_schema_name.unwrap())(dbnamespace, (*entry).object_name.as_ptr());
    quoted_table_name = mdb_normalise_and_replace(mdb, &mut quoted_table_name);

    /* drop the table if it exists */
    if export_options & MDB_SHEXP_DROPTABLE as guint32 != 0 {
        libc::fprintf(outfile, (*(*mdb).default_backend).drop_statement, quoted_table_name);
    }

    /* create the table */
    libc::fprintf(outfile, (*(*mdb).default_backend).create_table_statement, quoted_table_name);
    libc::fprintf(outfile, c" (\n".as_ptr());

    let table = mdb_read_table(entry);
    if table.is_null() {
        libc::fprintf(stderr_file(), c"Error: Table %s does not exist\n".as_ptr(), (*entry).object_name.as_ptr());
        return;
    }

    /* get the columns */
    mdb_read_columns(table);

    /* loop over the columns, dumping the names and types */
    for i in 0..(*table).num_cols {
        col = g_ptr_array_index((*table).columns, i as usize) as *mut MdbColumn;

        quoted_name = ((*(*mdb).default_backend).quote_schema_name.unwrap())(ptr::null(), (*col).name.as_ptr());
        quoted_name = mdb_normalise_and_replace(mdb, &mut quoted_name);
        libc::fprintf(outfile, c"\t%s\t\t\t%s".as_ptr(), quoted_name, mdb_get_colbacktype_string(col));
        g_free(quoted_name as *mut c_void);

        if mdb_colbacktype_takes_length(col) != 0 {
            /* more portable version from DW patch */
            if (*col).col_size == 0 {
                libc::fputs(c" (255)".as_ptr(), outfile);
            } else if (*col).col_scale != 0 {
                libc::fprintf(outfile, c" (%d, %d)".as_ptr(), (*col).col_scale, (*col).col_prec);
            } else if is_jet3(mdb) == 0 && mdb_colbacktype_takes_length_in_characters(col) != 0 {
                libc::fprintf(outfile, c" (%d)".as_ptr(), (*col).col_size / 2);
            } else {
                libc::fprintf(outfile, c" (%d)".as_ptr(), (*col).col_size);
            }
        }

        if !(*(*mdb).default_backend).per_column_comment_statement.is_null() && export_options & MDB_SHEXP_COMMENTS as guint32 != 0 {
            let pv = mdb_col_get_prop(col, c"Description".as_ptr());
            if !pv.is_null() {
                let comment = quote_with_squotes(pv);
                libc::fputs(c" ".as_ptr(), outfile);
                libc::fprintf(outfile, (*(*mdb).default_backend).per_column_comment_statement, comment);
                libc::free(comment as *mut c_void);
            }
        }

        if export_options & MDB_SHEXP_CST_NOTNULL as guint32 != 0 {
            if (*col).col_type == MDB_BOOL {
                /* access booleans are never null */
                libc::fputs(c" NOT NULL".as_ptr(), outfile);
            } else {
                let not_null = mdb_col_get_prop(col, c"Required".as_ptr());
                if !not_null.is_null() && *not_null == b'y' as c_char {
                    libc::fputs(c" NOT NULL".as_ptr(), outfile);
                }
            }
        }

        if export_options & MDB_SHEXP_DEFVALUES as guint32 != 0 {
            let mut done = 0;
            if !(*col).props.is_null() {
                let defval = g_hash_table_lookup((*(*col).props).hash, c"DefaultValue".as_ptr() as *const c_void) as *mut gchar;
                if !defval.is_null() {
                    let def_len = libc::strlen(defval);
                    libc::fputs(c" DEFAULT ".as_ptr(), outfile);
                    /* ugly hack to detect the type */
                    if *defval == b'"' as c_char && *defval.add(def_len - 1) == b'"' as c_char {
                        /* this is a string */
                        let output_default = libc::malloc(def_len - 1) as *mut gchar;
                        libc::memcpy(output_default as *mut c_void, defval.add(1) as *const c_void, def_len - 2);
                        *output_default.add(def_len - 2) = 0;
                        let output_default_escaped = quote_with_squotes(output_default);
                        libc::fputs(output_default_escaped, outfile);
                        g_free(output_default_escaped as *mut c_void);
                        libc::free(output_default as *mut c_void);
                    } else if libc::strcmp(defval, c"Yes".as_ptr()) == 0 {
                        libc::fputs(c"TRUE".as_ptr(), outfile);
                    } else if libc::strcmp(defval, c"No".as_ptr()) == 0 {
                        libc::fputs(c"FALSE".as_ptr(), outfile);
                    } else if g_ascii_strcasecmp(defval, c"date()".as_ptr()) == 0 {
                        if mdb_col_is_shortdate(col) != 0 {
                            libc::fputs((*(*mdb).default_backend).short_now, outfile);
                        } else {
                            libc::fputs((*(*mdb).default_backend).long_now, outfile);
                        }
                    } else {
                        libc::fputs(defval, outfile);
                    }
                    done = 1;
                }
            }
            if done == 0 && (*col).col_type == MDB_BOOL {
                /* access booleans are false by default */
                libc::fputs(c" DEFAULT FALSE".as_ptr(), outfile);
            }
        }
        if i < (*table).num_cols - 1 {
            libc::fputs(c", \n".as_ptr(), outfile);
        } else {
            libc::fputs(c"\n".as_ptr(), outfile);
        }
    } /* for */

    if export_options & MDB_SHEXP_INDEXES as guint32 != 0 {
        // sqlite does not support ALTER TABLE PRIMARY KEY, so we need to place it directly into CREATE TABLE
        mdb_print_pk_if_sqlite(outfile, table);
    }

    libc::fputs(c")".as_ptr(), outfile);
    if !(*(*mdb).default_backend).per_table_comment_statement.is_null() && export_options & MDB_SHEXP_COMMENTS as guint32 != 0 {
        let pv = mdb_table_get_prop(table, c"Description".as_ptr());
        if !pv.is_null() {
            let comment = quote_with_squotes(pv);
            libc::fputs(c" ".as_ptr(), outfile);
            libc::fprintf(outfile, (*(*mdb).default_backend).per_table_comment_statement, comment);
            libc::free(comment as *mut c_void);
        }
    }
    libc::fputs(c";\n".as_ptr(), outfile);

    /* Add the constraints on columns */
    for i in 0..(*table).num_cols {
        col = g_ptr_array_index((*table).columns, i as usize) as *mut MdbColumn;
        let props = (*col).props;
        if props.is_null() {
            continue;
        }

        quoted_name = ((*(*mdb).default_backend).quote_schema_name.unwrap())(ptr::null(), (*col).name.as_ptr());
        quoted_name = mdb_normalise_and_replace(mdb, &mut quoted_name);

        if export_options & MDB_SHEXP_CST_NOTEMPTY as guint32 != 0 {
            let pv = mdb_col_get_prop(col, c"AllowZeroLength".as_ptr());
            if !pv.is_null() && *pv == b'n' as c_char {
                libc::fprintf(outfile, (*(*mdb).default_backend).constaint_not_empty_statement, quoted_table_name, quoted_name);
            }
        }

        if !(*(*mdb).default_backend).column_comment_statement.is_null() && export_options & MDB_SHEXP_COMMENTS as guint32 != 0 {
            let pv = mdb_col_get_prop(col, c"Description".as_ptr());
            if !pv.is_null() {
                let comment = quote_with_squotes(pv);
                libc::fprintf(outfile, (*(*mdb).default_backend).column_comment_statement, quoted_table_name, quoted_name, comment);
                g_free(comment as *mut c_void);
            }
        }

        g_free(quoted_name as *mut c_void);
    }

    /* Add the constraints on table */
    if !(*(*mdb).default_backend).table_comment_statement.is_null() && export_options & MDB_SHEXP_COMMENTS as guint32 != 0 {
        let prop_value = mdb_table_get_prop(table, c"Description".as_ptr());
        if !prop_value.is_null() {
            let comment = quote_with_squotes(prop_value);
            libc::fprintf(outfile, (*(*mdb).default_backend).table_comment_statement, quoted_table_name, comment);
            g_free(comment as *mut c_void);
        }
    }
    libc::fputc(b'\n' as c_int, outfile);

    if export_options & MDB_SHEXP_INDEXES as guint32 != 0 {
        // prints all the indexes of that table
        mdb_print_indexes(outfile, table, dbnamespace);
    }

    g_free(quoted_table_name as *mut c_void);

    mdb_free_tabledef(table);
}

/// int mdb_print_schema(MdbHandle *mdb, FILE *outfile, char *tabname, char *dbnamespace, guint32 export_options)
pub unsafe fn mdb_print_schema(mdb: *mut MdbHandle, outfile: *mut libc_FILE, tabname: *mut c_char, dbnamespace: *mut c_char, mut export_options: guint32) -> c_int {
    let mut the_relation: *mut c_char;
    let mut entry: *mut MdbCatalogEntry;
    let mut success = tabname.is_null() as c_int;

    /* clear unsupported options */
    export_options &= (*(*mdb).default_backend).capabilities;

    /* Print out a little message to show that this came from mdb-tools.
       I like to know how something is generated. DW */
    libc::fputs(
        c"-- ----------------------------------------------------------\n\
          -- MDB Tools - A library for reading MS Access database files\n\
          -- Copyright (C) 2000-2011 Brian Bruns and others.\n\
          -- Files in libmdb are licensed under LGPL and the utilities under\n\
          -- the GPL, see COPYING.LIB and COPYING files respectively.\n\
          -- Check out http://mdbtools.sourceforge.net\n\
          -- ----------------------------------------------------------\n\n".as_ptr(),
        outfile);

    let charset = mdb_target_charset(mdb);
    if !charset.is_null() {
        libc::fprintf(outfile, (*(*mdb).default_backend).charset_statement, charset);
        libc::fputc(b'\n' as c_int, outfile);
    }

    for i in 0..(*mdb).num_catalog {
        entry = g_ptr_array_index((*mdb).catalog, i as usize) as *mut MdbCatalogEntry;
        if (*entry).object_type == MDB_TABLE {
            if (!tabname.is_null() && libc::strcmp((*entry).object_name.as_ptr(), tabname) == 0)
                || (tabname.is_null() && mdb_is_user_table(entry) != 0)
            {
                generate_table_schema(outfile, entry, dbnamespace, export_options);
                success = 1;
            }
        }
    }
    libc::fprintf(outfile, c"\n".as_ptr());

    if export_options & MDB_SHEXP_RELATIONS as guint32 != 0 {
        libc::fputs(c"-- CREATE Relationships ...\n".as_ptr(), outfile);
        the_relation = mdb_get_relationships(mdb, dbnamespace, tabname);
        if the_relation.is_null() {
            libc::fputs(c"-- relationships are not implemented for ".as_ptr(), outfile);
            libc::fputs((*mdb).backend_name, outfile);
            libc::fputs(c"\n".as_ptr(), outfile);
        } else {
            loop {
                libc::fputs(the_relation, outfile);
                g_free(the_relation as *mut c_void);
                the_relation = mdb_get_relationships(mdb, dbnamespace, tabname);
                if the_relation.is_null() {
                    break;
                }
            }
        }
    }
    success
}

const MDB_BINEXPORT_MASK: c_int = 0x0F;

#[inline]
fn is_binary_type(x: c_int) -> bool {
    x == MDB_OLE || x == MDB_BINARY || x == MDB_REPID
}
#[inline]
fn is_quote_type(x: c_int) -> bool {
    is_binary_type(x) || x == MDB_TEXT || x == MDB_MEMO || x == MDB_DATETIME
}

/// void mdb_print_col(FILE *outfile, gchar *col_val, int quote_text, int col_type, int bin_len, char *quote_char, char *escape_char, int flags)
pub unsafe fn mdb_print_col(outfile: *mut libc_FILE, mut col_val: *mut gchar, quote_text: c_int, col_type: c_int, mut bin_len: c_int, quote_char: *mut c_char, mut escape_char: *mut c_char, flags: c_int) {
    /* quote_text: Don't quote if 0. */
    let quote_len = libc::strlen(quote_char); /* multibyte */

    let orig_escape_len = if !escape_char.is_null() { libc::strlen(escape_char) } else { 0 };
    let quoting = quote_text != 0 && is_quote_type(col_type);
    let bin_mode = flags & MDB_BINEXPORT_MASK;
    let escape_cr_lf = (flags & MDB_EXPORT_ESCAPE_CONTROL_CHARS) != 0;

    /* double the quote char if no escape char passed */
    if escape_char.is_null() {
        escape_char = quote_char;
    }

    if quoting {
        libc::fputs(quote_char, outfile);
    }

    loop {
        if is_binary_type(col_type) {
            if bin_mode == MDB_BINEXPORT_STRIP {
                break;
            }
            let old = bin_len;
            bin_len -= 1;
            if old == 0 {
                break;
            }
        } else {
            /* use \0 sentry */
            if *col_val == 0 {
                break;
            }
        }

        if is_binary_type(col_type) && bin_mode == MDB_BINEXPORT_OCTAL {
            let v = *(col_val as *const c_uchar);
            col_val = col_val.add(1);
            libc::fprintf(outfile, c"\\%03o".as_ptr(), v as c_int);
        } else if is_binary_type(col_type) && bin_mode == MDB_BINEXPORT_HEXADECIMAL {
            let v = *(col_val as *const c_uchar);
            col_val = col_val.add(1);
            libc::fprintf(outfile, c"%02X".as_ptr(), v as c_int);
        } else if quoting && quote_len != 0 && libc::strncmp(col_val, quote_char, quote_len) == 0 {
            libc::fprintf(outfile, c"%s%s".as_ptr(), escape_char, quote_char);
            col_val = col_val.add(quote_len);
        } else if quoting && orig_escape_len != 0 && libc::strncmp(col_val, escape_char, orig_escape_len) == 0 {
            libc::fprintf(outfile, c"%s%s".as_ptr(), escape_char, escape_char);
            col_val = col_val.add(orig_escape_len);
        } else if escape_cr_lf && is_quote_type(col_type) && *col_val == b'\r' as c_char {
            col_val = col_val.add(1);
            libc::fputc(b'\\' as c_int, outfile);
            libc::fputc(b'r' as c_int, outfile);
        } else if escape_cr_lf && is_quote_type(col_type) && *col_val == b'\n' as c_char {
            col_val = col_val.add(1);
            libc::fputc(b'\\' as c_int, outfile);
            libc::fputc(b'n' as c_int, outfile);
        } else if escape_cr_lf && is_quote_type(col_type) && *col_val == b'\t' as c_char {
            col_val = col_val.add(1);
            libc::fputc(b'\\' as c_int, outfile);
            libc::fputc(b't' as c_int, outfile);
        } else if escape_cr_lf && is_quote_type(col_type) && *col_val == b'\\' as c_char {
            col_val = col_val.add(1);
            libc::fputc(b'\\' as c_int, outfile);
            libc::fputc(b'\\' as c_int, outfile);
        } else {
            let v = *col_val;
            col_val = col_val.add(1);
            libc::fputc(v as c_int, outfile);
        }
    }
    if quoting {
        libc::fputs(quote_char, outfile);
    }
}

/// IS_JET3(mdb) macro: (mdb->f->jet_version==MDB_VER_JET3)
#[inline]
unsafe fn is_jet3(mdb: *mut MdbHandle) -> c_int {
    ((*(*mdb).f).jet_version as c_int == MDB_VER_JET3) as c_int
}

/// helper to obtain the C `stderr` FILE*
#[inline]
unsafe fn stderr_file() -> *mut libc_FILE {
    extern "C" {
        static mut stderr: *mut libc::FILE;
    }
    stderr as *mut libc_FILE
}
