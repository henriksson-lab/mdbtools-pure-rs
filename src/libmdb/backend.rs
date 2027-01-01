use crate::libmdb::data::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::iconv::*;
use crate::libmdb::index::*;
use crate::libmdb::table::*;
use crate::mdbtools::*;
use std::io::Write;
use std::os::raw::c_char;
use std::ptr;

/// Helper: format a backend "template" (a `*const c_char` C printf format
/// string that only ever uses `%s` placeholders) by substituting C-string
/// arguments. Used in place of `fprintf(outfile, template_cstr, arg1, ...)`
/// because all backend statement formats in this file consist solely of
/// `%s` (and literal text).
/// `printf`-style emitter supporting only `%s` (and `%%`), matching the subset
/// the backend DDL templates use. `fmt` is a backend template string (`None`
/// when the backend leaves that statement unset); each `%s` consumes the next
/// byte-slice from `args`.
fn write_cprintf_args(outfile: &mut dyn Write, fmt: Option<&[u8]>, args: &[&[u8]]) {
    let Some(bytes) = fmt else {
        return;
    };
    let mut i = 0usize;
    let mut a = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'%' {
            // Skip optional flags/width/precision until a conversion char.
            let mut j = i + 1;
            while j < bytes.len() && !bytes[j].is_ascii_alphabetic() && bytes[j] != b'%' {
                j += 1;
            }
            if j >= bytes.len() {
                let _ = outfile.write_all(&bytes[i..]);
                return;
            }
            let conv = bytes[j];
            match conv {
                b'%' => {
                    let _ = outfile.write_all(b"%");
                }
                b's' => {
                    if a < args.len() {
                        let _ = outfile.write_all(args[a]);
                    }
                    a += 1;
                }
                _ => {
                    // Unsupported conversion: emit the raw spec for debugging.
                    let _ = outfile.write_all(&bytes[i..=j]);
                }
            }
            i = j + 1;
        } else {
            let mut k = i;
            while k < bytes.len() && bytes[k] != b'%' {
                k += 1;
            }
            let _ = outfile.write_all(&bytes[i..k]);
            i = k;
        }
    }
}

/// Write bytes to `outfile` verbatim (equivalent to `fputs` in C).
fn write_cstr(outfile: &mut dyn Write, s: &[u8]) {
    let _ = outfile.write_all(s);
}

/* ------------------------------------------------------------------ */
/* local helpers (built on top of fakeglib / std)                      */
/* ------------------------------------------------------------------ */

/// `strcasecmp(s1, s2)` — case-insensitive ASCII equality.
fn g_ascii_str_eq_ignore_case(s1: &[u8], s2: &[u8]) -> bool {
    s1.eq_ignore_ascii_case(s2)
}

/// Keep the first error from legacy formatters that return no I/O status.
pub(crate) struct CheckedWriter<W> {
    inner: W,
    error: Option<std::io::Error>,
}
impl<W: Write> CheckedWriter<W> {
    pub(crate) fn new(inner: W) -> Self {
        Self { inner, error: None }
    }
    pub(crate) fn status(&mut self) -> i32 {
        if let Err(err) = self.flush() {
            let _ = writeln!(std::io::stderr(), "Output error: {err}");
            1
        } else {
            0
        }
    }
}
impl<W: Write> Write for CheckedWriter<W> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if self.error.is_none() {
            self.error = self.inner.write_all(data).err();
        }
        // Let callers finish their operations and report the error on flush.
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        if self.error.is_none() {
            self.error = self.inner.flush().err();
        }
        match &self.error {
            Some(err) => Err(std::io::Error::new(err.kind(), err.to_string())),
            None => Ok(()),
        }
    }
}

/// static const MdbBackendType mdb_access_types[]
pub static mdb_access_types: [MdbBackendType; 17] = [
    MdbBackendType {
        name: None,
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // 0x00
    MdbBackendType {
        name: Some(b"Boolean"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_BOOL 0x01
    MdbBackendType {
        name: Some(b"Byte"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_BYTE 0x02
    MdbBackendType {
        name: Some(b"Integer"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_INT 0x03
    MdbBackendType {
        name: Some(b"Long Integer"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_LONGINT 0x04
    MdbBackendType {
        name: Some(b"Currency"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_MONEY 0x05
    MdbBackendType {
        name: Some(b"Single"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_FLOAT 0x06
    MdbBackendType {
        name: Some(b"Double"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_DOUBLE 0x07
    MdbBackendType {
        name: Some(b"DateTime"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_DATETIME 0x08
    MdbBackendType {
        name: Some(b"Binary"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_BINARY 0x09
    MdbBackendType {
        name: Some(b"Text"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 1,
    }, // MDB_TEXT 0x0a
    MdbBackendType {
        name: Some(b"OLE"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 1,
        needs_char_length: 0,
    }, // MDB_OLE 0x0b
    MdbBackendType {
        name: Some(b"Memo/Hyperlink"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 1,
    }, // MDB_MEMO 0x0c
    MdbBackendType {
        name: None,
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // 0x0d
    MdbBackendType {
        name: None,
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // 0x0e
    MdbBackendType {
        name: Some(b"Replication ID"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_REPID 0x0f
    MdbBackendType {
        name: Some(b"Numeric"),
        needs_precision: 1,
        needs_scale: 1,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_NUMERIC 0x10
];

/// static const MdbBackendType mdb_oracle_types[]
pub static mdb_oracle_types: [MdbBackendType; 17] = [
    MdbBackendType {
        name: None,
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // 0x00
    MdbBackendType {
        name: Some(b"NUMBER(1)"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_BOOL
    MdbBackendType {
        name: Some(b"NUMBER(3)"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_BYTE
    MdbBackendType {
        name: Some(b"NUMBER(5)"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_INT
    MdbBackendType {
        name: Some(b"NUMBER(11)"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_LONGINT
    MdbBackendType {
        name: Some(b"NUMBER(15,2)"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_MONEY
    MdbBackendType {
        name: Some(b"FLOAT"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_FLOAT
    MdbBackendType {
        name: Some(b"FLOAT"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_DOUBLE
    MdbBackendType {
        name: Some(b"TIMESTAMP"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_DATETIME
    MdbBackendType {
        name: Some(b"BINARY"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_BINARY
    MdbBackendType {
        name: Some(b"VARCHAR2"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 1,
    }, // MDB_TEXT
    MdbBackendType {
        name: Some(b"BLOB"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_OLE
    MdbBackendType {
        name: Some(b"CLOB"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_MEMO
    MdbBackendType {
        name: None,
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // 0x0d
    MdbBackendType {
        name: None,
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // 0x0e
    MdbBackendType {
        name: Some(b"NUMBER"),
        needs_precision: 1,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_REPID
    MdbBackendType {
        name: Some(b"NUMBER"),
        needs_precision: 1,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_NUMERIC
];

/// static const MdbBackendType mdb_oracle_shortdate_type
pub static mdb_oracle_shortdate_type: MdbBackendType = MdbBackendType {
    name: Some(b"DATE"),
    needs_precision: 0,
    needs_scale: 0,
    needs_byte_length: 0,
    needs_char_length: 0,
};

/// static const MdbBackendType mdb_sybase_types[]
pub static mdb_sybase_types: [MdbBackendType; 17] = [
    MdbBackendType {
        name: None,
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // 0x00
    MdbBackendType {
        name: Some(b"bit"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_BOOL
    MdbBackendType {
        name: Some(b"char"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 1,
        needs_char_length: 0,
    }, // MDB_BYTE
    MdbBackendType {
        name: Some(b"smallint"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_INT
    MdbBackendType {
        name: Some(b"int"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_LONGINT
    MdbBackendType {
        name: Some(b"money"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_MONEY
    MdbBackendType {
        name: Some(b"real"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_FLOAT
    MdbBackendType {
        name: Some(b"float"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_DOUBLE
    MdbBackendType {
        name: Some(b"smalldatetime"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_DATETIME
    MdbBackendType {
        name: Some(b"varbinary"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 1,
        needs_char_length: 0,
    }, // MDB_BINARY
    MdbBackendType {
        name: Some(b"nvarchar"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 1,
    }, // MDB_TEXT
    MdbBackendType {
        name: Some(b"varbinary(max)"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_OLE
    MdbBackendType {
        name: Some(b"nvarchar(max)"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_MEMO
    MdbBackendType {
        name: None,
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // 0x0d
    MdbBackendType {
        name: None,
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // 0x0e
    MdbBackendType {
        name: Some(b"Sybase_Replication ID"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_REPID
    MdbBackendType {
        name: Some(b"numeric"),
        needs_precision: 1,
        needs_scale: 1,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_NUMERIC
];

/// static const MdbBackendType mdb_sybase_shortdate_type
pub static mdb_sybase_shortdate_type: MdbBackendType = MdbBackendType {
    name: Some(b"DATE"),
    needs_precision: 0,
    needs_scale: 0,
    needs_byte_length: 0,
    needs_char_length: 0,
};

/// static const MdbBackendType mdb_postgres_types[]
pub static mdb_postgres_types: [MdbBackendType; 17] = [
    MdbBackendType {
        name: None,
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // 0x00
    MdbBackendType {
        name: Some(b"BOOLEAN"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_BOOL
    MdbBackendType {
        name: Some(b"SMALLINT"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_BYTE
    MdbBackendType {
        name: Some(b"INTEGER"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_INT
    MdbBackendType {
        name: Some(b"INTEGER"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_LONGINT
    MdbBackendType {
        name: Some(b"NUMERIC(15,2)"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_MONEY
    MdbBackendType {
        name: Some(b"REAL"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_FLOAT
    MdbBackendType {
        name: Some(b"DOUBLE PRECISION"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_DOUBLE
    MdbBackendType {
        name: Some(b"TIMESTAMP WITHOUT TIME ZONE"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_DATETIME
    MdbBackendType {
        name: Some(b"BYTEA"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_BINARY
    MdbBackendType {
        name: Some(b"VARCHAR"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 1,
    }, // MDB_TEXT
    MdbBackendType {
        name: Some(b"BYTEA"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_OLE
    MdbBackendType {
        name: Some(b"TEXT"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_MEMO
    MdbBackendType {
        name: None,
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // 0x0d
    MdbBackendType {
        name: None,
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // 0x0e
    MdbBackendType {
        name: Some(b"UUID"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_REPID
    MdbBackendType {
        name: Some(b"NUMERIC"),
        needs_precision: 1,
        needs_scale: 1,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_NUMERIC
];

/// static const MdbBackendType mdb_postgres_shortdate_type
pub static mdb_postgres_shortdate_type: MdbBackendType = MdbBackendType {
    name: Some(b"DATE"),
    needs_precision: 0,
    needs_scale: 0,
    needs_byte_length: 0,
    needs_char_length: 0,
};

/// static const MdbBackendType mdb_postgres_serial_type
pub static mdb_postgres_serial_type: MdbBackendType = MdbBackendType {
    name: Some(b"SERIAL"),
    needs_precision: 0,
    needs_scale: 0,
    needs_byte_length: 0,
    needs_char_length: 0,
};

/// static const MdbBackendType mdb_mysql_types[]
pub static mdb_mysql_types: [MdbBackendType; 17] = [
    MdbBackendType {
        name: None,
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // 0x00
    MdbBackendType {
        name: Some(b"boolean"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_BOOL
    MdbBackendType {
        name: Some(b"tinyint"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_BYTE
    MdbBackendType {
        name: Some(b"smallint"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_INT
    MdbBackendType {
        name: Some(b"int"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_LONGINT
    MdbBackendType {
        name: Some(b"float"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_MONEY
    MdbBackendType {
        name: Some(b"float"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_FLOAT
    MdbBackendType {
        name: Some(b"double"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_DOUBLE
    MdbBackendType {
        name: Some(b"datetime"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_DATETIME
    MdbBackendType {
        name: Some(b"blob"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_BINARY
    MdbBackendType {
        name: Some(b"varchar"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 1,
    }, // MDB_TEXT
    MdbBackendType {
        name: Some(b"blob"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_OLE
    MdbBackendType {
        name: Some(b"text"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_MEMO
    MdbBackendType {
        name: None,
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // 0x0d
    MdbBackendType {
        name: None,
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // 0x0e
    MdbBackendType {
        name: Some(b"char(38)"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_REPID
    MdbBackendType {
        name: Some(b"numeric"),
        needs_precision: 1,
        needs_scale: 1,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_NUMERIC
];

/// static const MdbBackendType mdb_mysql_shortdate_type
pub static mdb_mysql_shortdate_type: MdbBackendType = MdbBackendType {
    name: Some(b"date"),
    needs_precision: 0,
    needs_scale: 0,
    needs_byte_length: 0,
    needs_char_length: 0,
};

/// static const MdbBackendType mdb_mysql_serial_type
pub static mdb_mysql_serial_type: MdbBackendType = MdbBackendType {
    name: Some(b"int not null auto_increment unique"),
    needs_precision: 0,
    needs_scale: 0,
    needs_byte_length: 0,
    needs_char_length: 0,
};

/// static const MdbBackendType mdb_sqlite_types[]
pub static mdb_sqlite_types: [MdbBackendType; 17] = [
    MdbBackendType {
        name: None,
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // 0x00
    MdbBackendType {
        name: Some(b"INTEGER"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_BOOL
    MdbBackendType {
        name: Some(b"INTEGER"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_BYTE
    MdbBackendType {
        name: Some(b"INTEGER"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_INT
    MdbBackendType {
        name: Some(b"INTEGER"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_LONGINT
    MdbBackendType {
        name: Some(b"REAL"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_MONEY
    MdbBackendType {
        name: Some(b"REAL"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_FLOAT
    MdbBackendType {
        name: Some(b"REAL"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_DOUBLE
    MdbBackendType {
        name: Some(b"DateTime"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_DATETIME
    MdbBackendType {
        name: Some(b"BLOB"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_BINARY
    MdbBackendType {
        name: Some(b"varchar"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_TEXT
    MdbBackendType {
        name: Some(b"BLOB"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_OLE
    MdbBackendType {
        name: Some(b"TEXT"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_MEMO
    MdbBackendType {
        name: None,
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // 0x0d
    MdbBackendType {
        name: None,
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // 0x0e
    MdbBackendType {
        name: Some(b"INTEGER"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_REPID
    MdbBackendType {
        name: Some(b"INTEGER"),
        needs_precision: 0,
        needs_scale: 0,
        needs_byte_length: 0,
        needs_char_length: 0,
    }, // MDB_NUMERIC
];

/// enum { MDB_BACKEND_ACCESS .. MDB_BACKEND_SQLITE }
pub const MDB_BACKEND_ACCESS: i32 = 1;
pub const MDB_BACKEND_ORACLE: i32 = 2;
pub const MDB_BACKEND_SYBASE: i32 = 3;
pub const MDB_BACKEND_POSTGRES: i32 = 4;
pub const MDB_BACKEND_MYSQL: i32 = 5;
pub const MDB_BACKEND_SQLITE: i32 = 6;

#[repr(C)]
pub enum BackendEnum {
    MDB_BACKEND_ACCESS = 1,
    MDB_BACKEND_ORACLE,
    MDB_BACKEND_SYBASE,
    MDB_BACKEND_POSTGRES,
    MDB_BACKEND_MYSQL,
    MDB_BACKEND_SQLITE,
}

/// `normalise_case` impl: pass the name through unchanged.
fn passthrough_unchanged(s: &[u8]) -> Vec<u8> {
    s.to_vec()
}

/// `normalise_case` impl: ASCII-lowercase the name.
fn to_lower_case(s: &[u8]) -> Vec<u8> {
    s.to_ascii_lowercase()
}

/// Apply the active backend's case-normalisation to `s`, returning the result.
pub fn mdb_normalise_and_replace(mdb: &mut MdbHandle, s: Vec<u8>) -> Vec<u8> {
    if let Some(normalise) = mdb.default_backend().and_then(|b| b.normalise_case) {
        normalise(&s)
    } else {
        s
    }
}

/// Quote `value`, wrapping it in `quote_char` and doubling any embedded
/// `quote_char` with `escape_char`; control bytes (<32) become `\NNN` octal.
fn quote_generic(value: &[u8], quote_char: u8, escape_char: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(value.len() + 2);
    out.push(quote_char);
    for &c in value {
        if c < 32 {
            // `sprintf("\\%03o", c)` — backslash + 3 octal digits.
            out.push(b'\\');
            out.push(b'0' + ((c >> 6) & 0x7));
            out.push(b'0' + ((c >> 3) & 0x7));
            out.push(b'0' + (c & 0x7));
        } else {
            if c == quote_char {
                out.push(escape_char);
            }
            out.push(c);
        }
    }
    out.push(quote_char);
    out
}

/// `quote_schema_name` impl: `[schema_name]` (bracket-merged).
fn quote_schema_name_bracket_merge(schema: Option<&[u8]>, name: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    if let Some(schema) = schema {
        out.extend_from_slice(schema);
        out.push(b'_');
    }
    out.extend_from_slice(name);
    let mut quoted = quote_generic(&out, b']', b']');
    quoted[0] = b'[';
    quoted
}

/// `quote_schema_name` impl: `"schema"."name"` (double-quoted).
fn quote_schema_name_dquote(schema: Option<&[u8]>, name: &[u8]) -> Vec<u8> {
    match schema {
        Some(s) => {
            let mut out = quote_generic(s, b'"', b'"');
            out.push(b'.');
            out.extend_from_slice(&quote_generic(name, b'"', b'"'));
            out
        }
        None => quote_generic(name, b'"', b'"'),
    }
}

/// `quote_schema_name` impl: `` `schema_name` `` (back-quoted, merged).
fn quote_schema_name_rquotes_merge(schema: Option<&[u8]>, name: &[u8]) -> Vec<u8> {
    match schema {
        Some(s) => {
            let mut combined = s.to_vec();
            combined.push(b'_');
            combined.extend_from_slice(name);
            quote_generic(&combined, b'`', b'`')
        }
        None => quote_generic(name, b'`', b'`'),
    }
}

/// Quote `value` with single quotes (for SQL string literals).
fn quote_with_squotes(value: &[u8]) -> Vec<u8> {
    quote_generic(value, b'\'', b'\'')
}

/// const MdbBackendType* mdb_get_colbacktype(const MdbColumn *col)
///
/// Returns `None` (was a NULL `*const MdbBackendType`) when the column has no
/// backend type. The borrow is tied to `mdb`, into whose backend tables the
/// result points.
pub fn mdb_get_colbacktype<'a>(mdb: &'a MdbHandle, col: &MdbColumn) -> Option<&'a MdbBackendType> {
    let c = col;
    let backend = mdb.default_backend()?;
    let col_type = if c.col_type == MDB_COMPLEX {
        MDB_LONGINT
    } else {
        c.col_type
    };
    if !(0..=MDB_NUMERIC).contains(&col_type) {
        return None;
    }
    if c.col_type == MDB_LONGINT && c.is_long_auto != 0 {
        if let Some(t) = backend.type_autonum {
            return Some(t);
        }
    }
    if col_type == MDB_DATETIME {
        if let Some(t) = backend.type_shortdate {
            if mdb_col_is_shortdate(col) != 0 {
                return Some(t);
            }
        }
    }
    let entry = backend.types_table.get(col_type as usize)?;
    if entry.name?.is_empty() {
        return None;
    }
    Some(entry)
}

/// const char *mdb_get_colbacktype_string(const MdbColumn *col)
///
/// Returns the backend type name as bytes (without a trailing NUL). For an
/// unrecognised type the C original formatted `"Unknown_%04x"`; an empty Vec
/// is returned only in the (defensive) case of a typed entry with no name.
pub fn mdb_get_colbacktype_string(mdb: &MdbHandle, col: &MdbColumn) -> Vec<u8> {
    let type_ = match mdb_get_colbacktype(mdb, col) {
        Some(t) => t,
        None => {
            // sprintf-equivalent of "Unknown_%04x".
            let v = col.col_type as u16;
            let hex = b"0123456789abcdef";
            let mut out = b"Unknown_".to_vec();
            out.push(hex[((v >> 12) & 0xf) as usize]);
            out.push(hex[((v >> 8) & 0xf) as usize]);
            out.push(hex[((v >> 4) & 0xf) as usize]);
            out.push(hex[(v & 0xf) as usize]);
            return out;
        }
    };
    type_.name.map_or_else(Vec::new, |c| c.to_vec())
}

/// int mdb_colbacktype_takes_length(const MdbColumn *col)
pub fn mdb_colbacktype_takes_length(mdb: &MdbHandle, col: &MdbColumn) -> i32 {
    let type_ = match mdb_get_colbacktype(mdb, col) {
        Some(t) => t,
        None => return 0,
    };
    (type_.needs_precision != 0 || type_.needs_char_length != 0 || type_.needs_byte_length != 0)
        as i32
}

/// static int mdb_colbacktype_takes_length_in_characters(const MdbColumn *col)
fn mdb_colbacktype_takes_length_in_characters(mdb: &MdbHandle, col: &MdbColumn) -> i32 {
    let type_ = match mdb_get_colbacktype(mdb, col) {
        Some(t) => t,
        None => return 0,
    };
    type_.needs_char_length as i32
}

/// void mdb_init_backends(MdbHandle *mdb)
pub fn mdb_init_backends(mdb: &mut MdbHandle) {
    if !mdb.backends.is_empty() {
        mdb_remove_backends(mdb);
    }
    mdb.backends = std::collections::HashMap::new();

    mdb_register_backend(
        mdb,
        b"access",
        (MDB_SHEXP_DROPTABLE | MDB_SHEXP_CST_NOTNULL | MDB_SHEXP_DEFVALUES) as u32,
        &mdb_access_types,
        None,
        None,
        Some(b"Date()"),
        Some(b"Date()"),
        None,
        None,
        Some(b"-- That file uses encoding %s\n"),
        Some(b"DROP TABLE %s;\n"),
        None,
        None,
        None,
        None,
        None,
        Some(quote_schema_name_bracket_merge),
    );
    mdb_register_backend(
        mdb,
        b"sybase",
        (MDB_SHEXP_DROPTABLE
            | MDB_SHEXP_CST_NOTNULL
            | MDB_SHEXP_CST_NOTEMPTY
            | MDB_SHEXP_COMMENTS
            | MDB_SHEXP_DEFVALUES) as u32,
        &mdb_sybase_types,
        Some(&mdb_sybase_shortdate_type),
        None,
        Some(b"getdate()"),
        Some(b"getdate()"),
        None,
        None,
        Some(b"-- That file uses encoding %s\n"),
        Some(b"DROP TABLE %s;\n"),
        Some(b"ALTER TABLE %s ADD CHECK (%s <>'');\n"),
        Some(b"COMMENT ON COLUMN %s.%s IS %s;\n"),
        None,
        Some(b"COMMENT ON TABLE %s IS %s;\n"),
        None,
        Some(quote_schema_name_dquote),
    );
    mdb_register_backend(
        mdb,
        b"oracle",
        (MDB_SHEXP_DROPTABLE
            | MDB_SHEXP_CST_NOTNULL
            | MDB_SHEXP_COMMENTS
            | MDB_SHEXP_INDEXES
            | MDB_SHEXP_RELATIONS
            | MDB_SHEXP_DEFVALUES) as u32,
        &mdb_oracle_types,
        Some(&mdb_oracle_shortdate_type),
        None,
        Some(b"current_date"),
        Some(b"sysdate"),
        None,
        None,
        Some(b"-- That file uses encoding %s\n"),
        Some(b"DROP TABLE %s;\n"),
        None,
        Some(b"COMMENT ON COLUMN %s.%s IS %s;\n"),
        None,
        Some(b"COMMENT ON TABLE %s IS %s;\n"),
        None,
        Some(quote_schema_name_dquote),
    );
    mdbi_register_backend2(
        mdb,
        b"postgres",
        (MDB_SHEXP_DROPTABLE
            | MDB_SHEXP_CST_NOTNULL
            | MDB_SHEXP_CST_NOTEMPTY
            | MDB_SHEXP_COMMENTS
            | MDB_SHEXP_INDEXES
            | MDB_SHEXP_RELATIONS
            | MDB_SHEXP_DEFVALUES
            | MDB_SHEXP_BULK_INSERT) as u32,
        &mdb_postgres_types,
        Some(&mdb_postgres_shortdate_type),
        Some(&mdb_postgres_serial_type),
        Some(b"current_date"),
        Some(b"now()"),
        Some(b"%Y-%m-%d %H:%M:%S"),
        Some(b"%Y-%m-%d"),
        Some(b"SET client_encoding = '%s';\n"),
        Some(b"CREATE TABLE IF NOT EXISTS %s\n"),
        Some(b"DROP TABLE IF EXISTS %s;\n"),
        Some(b"ALTER TABLE %s ADD CHECK (%s <>'');\n"),
        Some(b"COMMENT ON COLUMN %s.%s IS %s;\n"),
        None,
        Some(b"COMMENT ON TABLE %s IS %s;\n"),
        None,
        Some(quote_schema_name_dquote),
        Some(to_lower_case),
    );
    mdb_register_backend(
        mdb,
        b"mysql",
        (MDB_SHEXP_DROPTABLE
            | MDB_SHEXP_CST_NOTNULL
            | MDB_SHEXP_CST_NOTEMPTY
            | MDB_SHEXP_INDEXES
            | MDB_SHEXP_RELATIONS
            | MDB_SHEXP_DEFVALUES
            | MDB_SHEXP_BULK_INSERT) as u32,
        &mdb_mysql_types,
        Some(&mdb_mysql_shortdate_type),
        Some(&mdb_mysql_serial_type),
        Some(b"current_date"),
        Some(b"now()"),
        Some(b"%Y-%m-%d %H:%M:%S"),
        Some(b"%Y-%m-%d"),
        Some(b"-- That file uses encoding %s\n"),
        Some(b"DROP TABLE IF EXISTS %s;\n"),
        Some(b"ALTER TABLE %s ADD CHECK (%s <>'');\n"),
        None,
        Some(b"COMMENT %s"),
        None,
        Some(b"COMMENT %s"),
        Some(quote_schema_name_rquotes_merge),
    );
    mdb_register_backend(
        mdb,
        b"sqlite",
        (MDB_SHEXP_DROPTABLE
            | MDB_SHEXP_DEFVALUES
            | MDB_SHEXP_BULK_INSERT
            | MDB_SHEXP_INDEXES
            | MDB_SHEXP_CST_NOTNULL
            | MDB_SHEXP_RELATIONS) as u32,
        &mdb_sqlite_types,
        None,
        None,
        Some(b"date('now')"),
        Some(b"date('now')"),
        Some(b"%Y-%m-%d %H:%M:%S"),
        Some(b"%Y-%m-%d"),
        Some(b"-- That file uses encoding %s\n"),
        Some(b"DROP TABLE IF EXISTS %s;\n"),
        None,
        None,
        None,
        None,
        None,
        Some(quote_schema_name_rquotes_merge),
    );
}

/// MdbBackend *mdbi_register_backend2(...)
#[allow(
    clippy::too_many_arguments,
    reason = "Keep the upstream public signature"
)]
pub fn mdbi_register_backend2(
    mdb: &mut MdbHandle,
    backend_name: &[u8],
    capabilities: u32,
    backend_type: &'static [MdbBackendType],
    type_shortdate: Option<&'static MdbBackendType>,
    type_autonum: Option<&'static MdbBackendType>,
    short_now: Option<&'static [u8]>,
    long_now: Option<&'static [u8]>,
    date_fmt: Option<&'static [u8]>,
    shortdate_fmt: Option<&'static [u8]>,
    charset_statement: Option<&'static [u8]>,
    create_table_statement: Option<&'static [u8]>,
    drop_statement: Option<&'static [u8]>,
    constraint_not_empty_statement: Option<&'static [u8]>,
    column_comment_statement: Option<&'static [u8]>,
    per_column_comment_statement: Option<&'static [u8]>,
    table_comment_statement: Option<&'static [u8]>,
    per_table_comment_statement: Option<&'static [u8]>,
    quote_schema_name: QuoteSchemaNameFunc,
    normalise_case: NormaliseCaseFunc,
) -> *mut MdbBackend {
    let backend = Box::new(MdbBackend {
        capabilities,
        types_table: backend_type,
        type_shortdate,
        type_autonum,
        short_now,
        long_now,
        date_fmt,
        shortdate_fmt,
        charset_statement,
        drop_statement,
        constaint_not_empty_statement: constraint_not_empty_statement,
        column_comment_statement,
        per_column_comment_statement,
        table_comment_statement,
        per_table_comment_statement,
        quote_schema_name,
        create_table_statement,
        normalise_case,
    });
    mdb.backends.insert(backend_name.to_vec(), backend);
    // Return a raw alias into the owned `Box` (stable heap address); the
    // `default_backend` field still holds such a raw pointer (Phase 3 target).
    mdb.backends
        .get(backend_name)
        .map(|b| b.as_ref() as *const MdbBackend as *mut MdbBackend)
        .unwrap_or(std::ptr::null_mut())
}

/// void mdb_register_backend(...)
#[allow(
    clippy::too_many_arguments,
    reason = "Keep the upstream public signature"
)]
pub fn mdb_register_backend(
    mdb: &mut MdbHandle,
    backend_name: &[u8],
    capabilities: u32,
    backend_type: &'static [MdbBackendType],
    type_shortdate: Option<&'static MdbBackendType>,
    type_autonum: Option<&'static MdbBackendType>,
    short_now: Option<&'static [u8]>,
    long_now: Option<&'static [u8]>,
    date_fmt: Option<&'static [u8]>,
    shortdate_fmt: Option<&'static [u8]>,
    charset_statement: Option<&'static [u8]>,
    drop_statement: Option<&'static [u8]>,
    constraint_not_empty_statement: Option<&'static [u8]>,
    column_comment_statement: Option<&'static [u8]>,
    per_column_comment_statement: Option<&'static [u8]>,
    table_comment_statement: Option<&'static [u8]>,
    per_table_comment_statement: Option<&'static [u8]>,
    quote_schema_name: QuoteSchemaNameFunc,
) {
    mdbi_register_backend2(
        mdb,
        backend_name,
        capabilities,
        backend_type,
        type_shortdate,
        type_autonum,
        short_now,
        long_now,
        date_fmt,
        shortdate_fmt,
        charset_statement,
        Some(b"CREATE TABLE %s\n"),
        drop_statement,
        constraint_not_empty_statement,
        column_comment_statement,
        per_column_comment_statement,
        table_comment_statement,
        per_table_comment_statement,
        quote_schema_name,
        Some(passthrough_unchanged),
    );
}

/// void mdb_remove_backends(MdbHandle *mdb)
pub fn mdb_remove_backends(mdb: &mut MdbHandle) {
    // Owned `Box<MdbBackend>` values drop with the map; `default_backend()`
    // then resolves to None.
    mdb.backends.clear();
}

/// int mdb_set_default_backend(MdbHandle *mdb, const char *backend_name)
pub fn mdb_set_default_backend(mdb: &mut MdbHandle, backend_name: &[u8]) -> i32 {
    if mdb.backends.is_empty() {
        mdb_init_backends(mdb);
    }
    // Snapshot the (Copy) format fields from the registered backend up front so
    // we don't need to keep the `mdb.backends` borrow alive while mutating `mdb`.
    let fmts = mdb
        .backends
        .get(backend_name)
        .map(|b| (b.date_fmt, b.shortdate_fmt));
    if let Some((date_fmt, shortdate_fmt)) = fmts {
        {
            let m = &mut *mdb;
            m.backend_name = backend_name.to_vec();
            m.relationships_table = None;
        }
        match date_fmt {
            Some(s) => mdb_set_date_fmt(&mut *mdb, s),
            None => mdb_set_date_fmt(&mut *mdb, b"%x %X"),
        }
        match shortdate_fmt {
            Some(s) => mdb_set_shortdate_fmt(&mut *mdb, s),
            None => mdb_set_shortdate_fmt(&mut *mdb, b"%x"),
        }
    }
    fmts.is_some() as i32
}

/// static char *mdb_get_index_name(int backend, MdbTableDef *table, MdbIndex *idx)
fn mdb_get_index_name(backend: i32, table: &MdbTableDef, idx: &MdbIndex) -> Vec<u8> {
    let idx_ref = idx;

    match backend {
        x if x == MDB_BACKEND_MYSQL => {
            // appending table name to index often makes it too long for mysql
            if idx_ref.index_type == 1 {
                // for mysql name of primary key is not used
                b"_pkey".to_vec()
            } else {
                idx_ref.name().to_bytes().to_vec()
            }
        }
        _ => {
            let t = table;
            if idx_ref.index_type == 1 {
                [t.name().to_bytes(), b"_pkey"].concat()
            } else {
                [
                    t.name().to_bytes(),
                    b"_",
                    idx_ref.name().to_bytes(),
                    b"_idx",
                ]
                .concat()
            }
        }
    }
}

fn index_column<'a>(
    table: &'a MdbTableDef,
    index: &MdbIndex,
    position: usize,
) -> Option<&'a MdbColumn> {
    let number = usize::try_from(*index.key_col_num.get(position)?).ok()?;
    table.columns.get(number.checked_sub(1)?).map(Box::as_ref)
}

/// static void mdb_print_pk_if_sqlite(FILE *outfile, MdbTableDef *table)
fn mdb_print_pk_if_sqlite(mdb: &mut MdbHandle, outfile: &mut dyn Write, table: &mut MdbTableDef) {
    // this is only necessary for sqlite
    if mdb.backend_name != b"sqlite" {
        return;
    }

    if table.indices.is_empty() && !mdb_read_indices(mdb, table) {
        return;
    }

    let t = &*table;
    let Some(quote_schema_name) = mdb.default_backend().and_then(|b| b.quote_schema_name) else {
        return;
    };
    for idx_ref in &t.indices {
        if idx_ref.index_type == 1 && idx_ref.num_keys != 0 {
            let _ = write!(outfile, "\t, PRIMARY KEY (");
            for j in 0..idx_ref.num_keys {
                if j != 0 {
                    let _ = write!(outfile, ", ");
                }
                let Some(col) = index_column(t, idx_ref, j as usize) else {
                    mdb.read_error = Some("Invalid index column".into());
                    return;
                };
                let quoted_name = mdb_normalise_and_replace(
                    &mut *mdb,
                    quote_schema_name(None, col.name().to_bytes()),
                );
                let _ = outfile.write_all(&quoted_name);
                if idx_ref.index_type != 1 && idx_ref.key_col_order[j as usize] != 0 {
                    /* no DESC for primary keys */
                    let _ = write!(outfile, " DESC");
                }
            }
            let _ = writeln!(outfile, ")");
        }
    }
}

/// static void mdb_print_indexes(FILE* outfile, MdbTableDef *table, char *dbnamespace)
fn mdb_print_indexes(
    mdb: &mut MdbHandle,
    outfile: &mut dyn Write,
    table: &mut MdbTableDef,
    dbnamespace: Option<&[u8]>,
) {
    let backend_name_bytes: &[u8] = &mdb.backend_name;
    let backend: i32 = if backend_name_bytes == b"postgres" {
        MDB_BACKEND_POSTGRES
    } else if backend_name_bytes == b"mysql" {
        MDB_BACKEND_MYSQL
    } else if backend_name_bytes == b"oracle" {
        MDB_BACKEND_ORACLE
    } else if backend_name_bytes == b"sqlite" {
        MDB_BACKEND_SQLITE
    } else {
        let bn = String::from_utf8_lossy(backend_name_bytes);
        let _ = write!(outfile, "-- Indexes are not implemented for {}\n\n", bn);
        return;
    };

    /* read indexes */
    if table.indices.is_empty() && !mdb_read_indices(mdb, table) {
        return;
    }

    let _ = writeln!(outfile, "-- CREATE INDEXES ...");

    let Some(be) = mdb.default_backend() else {
        return;
    };
    let Some(quote_schema_name) = be.quote_schema_name else {
        return;
    };
    let normalise_case = be.normalise_case.unwrap_or(passthrough_unchanged);
    let ns: Option<&[u8]> = dbnamespace;
    // Read-only view of the table; the `&mut`-taking calls below only borrow
    // `mdb` (a separate parameter), so a plain shared borrow borrow-checks.
    let t = &*table;
    let quoted_table_name = normalise_case(&quote_schema_name(ns, t.name().to_bytes()));

    for idx_ref in &t.indices {
        if idx_ref.index_type == 2 {
            continue;
        }
        /* Sqlite3 primary keys have to be issued as a table constraint */
        if idx_ref.index_type == 1 && backend == MDB_BACKEND_SQLITE {
            continue;
        }

        let index_name = mdb_get_index_name(backend, t, idx_ref);
        let quoted_name = match backend {
            // PostgreSQL index/constraint names are never namespaced in DDL.
            x if x == MDB_BACKEND_POSTGRES => quote_schema_name(None, &index_name),
            _ => quote_schema_name(ns, &index_name),
        };
        let quoted_name = mdb_normalise_and_replace(&mut *mdb, quoted_name);
        if idx_ref.num_keys == 0 {
            let qn = String::from_utf8_lossy(&quoted_name);
            let _ = writeln!(
                outfile,
                "-- WARNING: found no keys for index {} - ignored",
                qn
            );
            continue;
        }
        if idx_ref.index_type == 1 {
            match backend {
                x if x == MDB_BACKEND_ORACLE || x == MDB_BACKEND_POSTGRES => {
                    let qt = String::from_utf8_lossy(&quoted_table_name);
                    let qn = String::from_utf8_lossy(&quoted_name);
                    let _ = write!(
                        outfile,
                        "ALTER TABLE {} ADD CONSTRAINT {} PRIMARY KEY (",
                        qt, qn
                    );
                }
                x if x == MDB_BACKEND_MYSQL => {
                    let qt = String::from_utf8_lossy(&quoted_table_name);
                    let _ = write!(outfile, "ALTER TABLE {} ADD PRIMARY KEY (", qt);
                }
                _ => {}
            }
        } else {
            match backend {
                x if x == MDB_BACKEND_ORACLE
                    || x == MDB_BACKEND_POSTGRES
                    || x == MDB_BACKEND_SQLITE =>
                {
                    let _ = write!(outfile, "CREATE");
                    if idx_ref.flags as i32 & MDB_IDX_UNIQUE != 0 {
                        let _ = write!(outfile, " UNIQUE");
                    }
                    let qn = String::from_utf8_lossy(&quoted_name);
                    let qt = String::from_utf8_lossy(&quoted_table_name);
                    let _ = write!(outfile, " INDEX {} ON {} (", qn, qt);
                }
                x if x == MDB_BACKEND_MYSQL => {
                    let qt = String::from_utf8_lossy(&quoted_table_name);
                    let _ = write!(outfile, "ALTER TABLE {} ADD", qt);
                    if idx_ref.flags as i32 & MDB_IDX_UNIQUE != 0 {
                        let _ = write!(outfile, " UNIQUE");
                    }
                    let qn = String::from_utf8_lossy(&quoted_name);
                    let _ = write!(outfile, " INDEX {} (", qn);
                }
                _ => {}
            }
        }

        for j in 0..idx_ref.num_keys {
            if j != 0 {
                let _ = write!(outfile, ", ");
            }
            let Some(col) = index_column(t, idx_ref, j as usize) else {
                mdb.read_error = Some("Invalid index column".into());
                return;
            };
            let quoted_name = mdb_normalise_and_replace(
                &mut *mdb,
                quote_schema_name(None, col.name().to_bytes()),
            );
            let _ = outfile.write_all(&quoted_name);
            if idx_ref.index_type != 1 && idx_ref.key_col_order[j as usize] != 0 {
                /* no DESC for primary keys */
                let _ = write!(outfile, " DESC");
            }
        }
        let _ = writeln!(outfile, ");");
    }
    let _ = writeln!(outfile);
}

/// NUL-terminated value of the relationships table's bound column whose index
/// is `rel_cols[i]`, as a byte slice into the bound buffer (valid until the next
/// fetch). Returns `&[]` when the slot is unbound — matching the old
/// `c_str_bytes(mdb_col_bound_ptr(...))` path, which yielded an empty slice for
/// both an absent column and an unbound one (`mdb_col_bound_ptr` returns null
/// unless `col.bound`).
fn rel_colbytes<'t>(rt: &'t MdbTableDef, rel_cols: &[Option<usize>], i: usize) -> &'t [u8] {
    match rel_cols[i] {
        Some(idx) if rt.columns[idx].bound => {
            let buf = &rt.columns[idx].bound_value;
            let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
            &buf[..end]
        }
        _ => &[],
    }
}

fn system_table(mdb: &MdbHandle, name: &[u8]) -> bool {
    mdb.catalog.iter().any(|e| {
        e.object_type == MDB_TABLE && e.name_bytes() == name && mdb_is_system_table(e) != 0
    })
}

#[derive(Debug)]
struct SqliteKey {
    relationship: Vec<u8>,
    column: Vec<u8>,
    parent: Vec<u8>,
    parent_column: Vec<u8>,
    ordinal: i32,
    flags: i32,
}

fn print_sqlite_keys(mdb: &mut MdbHandle, out: &mut dyn Write, name: &[u8]) {
    let Some(idx) = mdb
        .catalog
        .iter()
        .position(|e| e.object_type == MDB_TABLE && e.name_bytes() == b"MSysRelationships")
    else {
        return;
    };
    let mut entry = std::mem::take(&mut mdb.catalog[idx]);
    let rels = mdb_read_table(mdb, &mut entry);
    mdb.catalog[idx] = entry;
    let Some(mut rels) = rels else {
        return;
    };
    if rels.num_rows == 0 || !mdb_read_columns(mdb, &mut rels) {
        return;
    }
    let names: [&[u8]; 7] = [
        b"szRelationship",
        b"szObject",
        b"szColumn",
        b"szReferencedObject",
        b"szReferencedColumn",
        b"icolumn",
        b"grbit",
    ];
    let cols = names.map(|n| {
        usize::try_from(mdb_bind_column_by_name(&mut rels, n, mdb.bind_size))
            .ok()
            .and_then(|i| i.checked_sub(1))
    });
    if cols.iter().any(Option::is_none) {
        return;
    }
    mdb_rewind_table(&mut rels);
    let mut keys = Vec::new();
    while mdb_fetch_row(mdb, &mut rels) != 0 {
        let field = |i| rel_colbytes(&rels, &cols, i);
        let number = |i| {
            String::from_utf8_lossy(field(i))
                .parse::<i32>()
                .unwrap_or_default()
        };
        let flags = number(6);
        if field(1) != name || system_table(mdb, field(3)) || flags & 2 != 0 {
            continue;
        }
        keys.push(SqliteKey {
            relationship: field(0).to_vec(),
            column: field(2).to_vec(),
            parent: field(3).to_vec(),
            parent_column: field(4).to_vec(),
            ordinal: number(5),
            flags,
        });
    }
    write_sqlite_keys(mdb, out, &mut keys);
}

fn write_sqlite_keys(mdb: &mut MdbHandle, out: &mut dyn Write, keys: &mut [SqliteKey]) {
    let Some(quote) = mdb.default_backend().and_then(|b| b.quote_schema_name) else {
        return;
    };
    keys.sort_by(|a, b| {
        a.relationship
            .cmp(&b.relationship)
            .then(a.ordinal.cmp(&b.ordinal))
    });
    for group in keys.chunk_by(|a, b| a.relationship == b.relationship) {
        let first = &group[0];
        let _ = out.write_all(b"\t, FOREIGN KEY (");
        for parent in [false, true] {
            if parent {
                let _ = out.write_all(b") REFERENCES ");
                let _ = out.write_all(&mdb_normalise_and_replace(mdb, quote(None, &first.parent)));
                let _ = out.write_all(b" (");
            }
            for (i, key) in group.iter().enumerate() {
                if i != 0 {
                    let _ = out.write_all(b", ");
                }
                let column = if parent {
                    &key.parent_column
                } else {
                    &key.column
                };
                let _ = out.write_all(&mdb_normalise_and_replace(mdb, quote(None, column)));
            }
        }
        let _ = out.write_all(b")");
        if first.flags & 0x100 != 0 {
            let _ = out.write_all(b" ON UPDATE CASCADE");
        }
        if first.flags & 0x1000 != 0 {
            let _ = out.write_all(b" ON DELETE CASCADE");
        }
        let _ = out.write_all(b"\n");
    }
}

/// static char *mdb_get_relationships(MdbHandle *mdb, const c_char *dbnamespace, const char* tablename)
fn mdb_get_relationships(
    mdb: &mut MdbHandle,
    dbnamespace: Option<&[u8]>,
    tablename: Option<&[u8]>,
) -> Option<Vec<u8>> {
    let mut backend: i32 = 0;

    {
        let backend_name_bytes: &[u8] = &mdb.backend_name;
        if backend_name_bytes == b"oracle" {
            backend = MDB_BACKEND_ORACLE;
        } else if backend_name_bytes == b"postgres" {
            backend = MDB_BACKEND_POSTGRES;
        } else if backend_name_bytes == b"mysql" {
            backend = MDB_BACKEND_MYSQL;
        } else if mdb.relationships_table.is_none() {
            return None;
        }
    }

    // First call: read MSysRelationships, bind the 5 columns, rewind. The table
    // def is built as a local owned `Box` (disjoint from `&mut mdb`) and only
    // stored into `mdb.relationships_table` once fully set up.
    if mdb.relationships_table.is_none() {
        let mut rt = match mdb_read_table_by_name(mdb, b"MSysRelationships", MDB_TABLE) {
            Some(t) if t.num_rows > 0 => t,
            _ => {
                eprintln!("No MSysRelationships");
                return None;
            }
        };
        if !mdb_read_columns(mdb, &mut rt) {
            eprintln!("Unable to read columns of MSysRelationships");
            return None;
        }
        let bind_size = mdb.bind_size;
        let names: [&[u8]; 5] = [
            b"szColumn",
            b"szObject",
            b"szReferencedColumn",
            b"szReferencedObject",
            b"grbit",
        ];
        for (i, name) in names.iter().enumerate() {
            let n = mdb_bind_column_by_name(&mut rt, name, bind_size);
            // Store the 0-based column index into the relationships table's
            // columns (resolved via `rel_colbytes` after each fetch).
            mdb.relationships_cols[i] = if n < 1 { None } else { Some((n - 1) as usize) };
        }
        mdb_rewind_table(&mut rt);
        mdb.relationships_table = Some(rt);
    }

    // The column indices are a small `Copy` array; snapshot them so row reads
    // (`rel_colbytes`) need no borrow of `mdb`.
    let rel_cols = mdb.relationships_cols;

    // Take the relationships table out of `mdb` so `mdb_fetch_row(mdb, &mut rt)`
    // borrows two disjoint allocations (the table def lives inside `mdb`). It is
    // handed back at the end on the success path; the end-of-iteration paths
    // leave `mdb.relationships_table == None`.
    let mut rt = mdb.relationships_table.take()?;

    loop {
        if mdb_fetch_row(mdb, &mut rt) == 0 {
            return None;
        }
        if tablename.map_or_else(
            || {
                !system_table(mdb, rel_colbytes(&rt, &rel_cols, 1))
                    && !system_table(mdb, rel_colbytes(&rt, &rel_cols, 3))
            },
            |t| rel_colbytes(&rt, &rel_cols, 1) == t,
        ) {
            break;
        }
    }

    let quote_schema_name = mdb.default_backend()?.quote_schema_name?;
    let ns: Option<&[u8]> = dbnamespace;
    let quoted_table_1: Vec<u8> =
        mdb_normalise_and_replace(mdb, quote_schema_name(ns, rel_colbytes(&rt, &rel_cols, 1)));
    let quoted_table_2: Vec<u8> =
        mdb_normalise_and_replace(mdb, quote_schema_name(ns, rel_colbytes(&rt, &rel_cols, 3)));
    let grbit: i64 = {
        // Lenient atoi-like parse (matches libc::atoi semantics on garbage):
        // skip leading whitespace, optional sign, then base-10 digits.
        let b = rel_colbytes(&rt, &rel_cols, 4);
        let mut i = 0usize;
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let neg = i < b.len() && b[i] == b'-';
        if i < b.len() && (b[i] == b'-' || b[i] == b'+') {
            i += 1;
        }
        let mut acc: i64 = 0;
        while i < b.len() && b[i].is_ascii_digit() {
            acc = acc.wrapping_mul(10).wrapping_add((b[i] - b'0') as i64);
            i += 1;
        }
        if neg {
            -acc
        } else {
            acc
        }
    };
    let mut constraint_name: Vec<u8> = rel_colbytes(&rt, &rel_cols, 1).to_vec();
    constraint_name.extend_from_slice(b"_");
    constraint_name.extend_from_slice(rel_colbytes(&rt, &rel_cols, 0));
    constraint_name.extend_from_slice(b"_fk");

    let (quoted_constraint_name, quoted_column_1, quoted_column_2): (Vec<u8>, Vec<u8>, Vec<u8>) =
        match backend {
            x if x == MDB_BACKEND_POSTGRES => {
                /* PostgreSQL index and constraint names are
                 * never namespaced in DDL (they are always
                 * created in same namespace as table), so
                 * omit namespace.  Nor should column names
                 * be namespaced.
                 */
                (
                    mdb_normalise_and_replace(mdb, quote_schema_name(None, &constraint_name)),
                    mdb_normalise_and_replace(
                        mdb,
                        quote_schema_name(None, rel_colbytes(&rt, &rel_cols, 0)),
                    ),
                    mdb_normalise_and_replace(
                        mdb,
                        quote_schema_name(None, rel_colbytes(&rt, &rel_cols, 2)),
                    ),
                )
            }
            _ => {
                /* Other databases, namespace constraint and
                 * column names.
                 */
                (
                    quote_schema_name(ns, &constraint_name),
                    quote_schema_name(ns, rel_colbytes(&rt, &rel_cols, 0)),
                    quote_schema_name(ns, rel_colbytes(&rt, &rel_cols, 2)),
                )
            }
        };

    // Done reading this row's bound values; hand the table back to `mdb` so the
    // next call resumes from the current cursor position.
    mdb.relationships_table = Some(rt);

    let mut text: Option<Vec<u8>> = None;
    if grbit & 0x00000002 != 0 {
        let mut t: Vec<u8> = Vec::new();
        t.extend_from_slice(b"-- Relationship from ");
        t.extend_from_slice(&quoted_table_1);
        t.extend_from_slice(b" (");
        t.extend_from_slice(&quoted_column_1);
        t.extend_from_slice(b")");
        t.extend_from_slice(b" to ");
        t.extend_from_slice(&quoted_table_2);
        t.extend_from_slice(b"(");
        t.extend_from_slice(&quoted_column_2);
        t.extend_from_slice(b")");
        t.extend_from_slice(b" does not enforce integrity.\n");
        text = Some(t);
    } else {
        match backend {
            x if x == MDB_BACKEND_ORACLE => {
                let mut t: Vec<u8> = Vec::new();
                t.extend_from_slice(b"ALTER TABLE ");
                t.extend_from_slice(&quoted_table_1);
                t.extend_from_slice(b" ADD CONSTRAINT ");
                t.extend_from_slice(&quoted_constraint_name);
                t.extend_from_slice(b" FOREIGN KEY (");
                t.extend_from_slice(&quoted_column_1);
                t.extend_from_slice(b")");
                t.extend_from_slice(b" REFERENCES ");
                t.extend_from_slice(&quoted_table_2);
                t.extend_from_slice(b"(");
                t.extend_from_slice(&quoted_column_2);
                t.extend_from_slice(b")");
                if grbit & 0x00001000 != 0 {
                    t.extend_from_slice(b" ON DELETE CASCADE");
                }
                t.extend_from_slice(b";\n");
                text = Some(t);
            }
            x if x == MDB_BACKEND_MYSQL => {
                let mut t: Vec<u8> = Vec::new();
                t.extend_from_slice(b"ALTER TABLE ");
                t.extend_from_slice(&quoted_table_1);
                t.extend_from_slice(b" ADD CONSTRAINT ");
                t.extend_from_slice(&quoted_constraint_name);
                t.extend_from_slice(b" FOREIGN KEY (");
                t.extend_from_slice(&quoted_column_1);
                t.extend_from_slice(b")");
                t.extend_from_slice(b" REFERENCES ");
                t.extend_from_slice(&quoted_table_2);
                t.extend_from_slice(b"(");
                t.extend_from_slice(&quoted_column_2);
                t.extend_from_slice(b")");
                if grbit & 0x00000100 != 0 {
                    t.extend_from_slice(b" ON UPDATE CASCADE");
                }
                if grbit & 0x00001000 != 0 {
                    t.extend_from_slice(b" ON DELETE CASCADE");
                }
                t.extend_from_slice(b";\n");
                text = Some(t);
            }
            x if x == MDB_BACKEND_POSTGRES => {
                let mut t: Vec<u8> = Vec::new();
                t.extend_from_slice(b"ALTER TABLE ");
                t.extend_from_slice(&quoted_table_1);
                t.extend_from_slice(b" ADD CONSTRAINT ");
                t.extend_from_slice(&quoted_constraint_name);
                t.extend_from_slice(b" FOREIGN KEY (");
                t.extend_from_slice(&quoted_column_1);
                t.extend_from_slice(b")");
                t.extend_from_slice(b" REFERENCES ");
                t.extend_from_slice(&quoted_table_2);
                t.extend_from_slice(b"(");
                t.extend_from_slice(&quoted_column_2);
                t.extend_from_slice(b")");
                if grbit & 0x00000100 != 0 {
                    t.extend_from_slice(b" ON UPDATE CASCADE");
                }
                if grbit & 0x00001000 != 0 {
                    t.extend_from_slice(b" ON DELETE CASCADE");
                }
                /* On some databases (eg PostgreSQL) we also want to set
                 * the constraints to be optionally deferrable, to
                 * facilitate out of order bulk loading.
                 */
                t.extend_from_slice(b" DEFERRABLE");
                t.extend_from_slice(b" INITIALLY IMMEDIATE");
                t.extend_from_slice(b";\n");
                text = Some(t);
            }
            _ => {}
        }
    }

    text
}

/// static void generate_table_schema(FILE *outfile, MdbCatalogEntry *entry, char *dbnamespace, u32 export_options)
fn generate_table_schema(
    mdb: &mut MdbHandle,
    outfile: &mut dyn Write,
    entry: &mut MdbCatalogEntry,
    dbnamespace: Option<&[u8]>,
    export_options: u32,
) -> bool {
    // Copy the entry name out up front so no borrow of `entry` survives across
    // the later `mdb_read_table(&mut *mdb, entry)` (&mut) call.
    let entry_name: Vec<u8> = entry.name_bytes().to_vec();
    let mut quoted_name: Vec<u8>;
    // Copy the (Copy) backend fields we need into locals up front, releasing
    // the `&MdbBackend` borrow so the `&mut *mdb` helpers below can run.
    let Some(backend) = mdb.default_backend() else {
        return false;
    };
    let Some(quote_schema_name) = backend.quote_schema_name else {
        return false;
    };
    let drop_statement = backend.drop_statement;
    let create_table_statement = backend.create_table_statement;
    let per_column_comment_statement = backend.per_column_comment_statement;
    let short_now = backend.short_now;
    let long_now = backend.long_now;
    let constaint_not_empty_statement = backend.constaint_not_empty_statement;
    let column_comment_statement = backend.column_comment_statement;
    let per_table_comment_statement = backend.per_table_comment_statement;
    let table_comment_statement = backend.table_comment_statement;
    let ns: Option<&[u8]> = dbnamespace;

    let Some(table) = mdb_read_table(&mut *mdb, entry) else {
        eprintln!(
            "Error: Table {} does not exist",
            String::from_utf8_lossy(&entry_name)
        );
        return false;
    };
    // `table` is the owned `Box` from `mdb_read_table`; dropped at the end
    // (equivalent to `mdb_free_tabledef`, which only `.clear()`s its Vecs).
    let mut table = table;

    /* get the columns */
    if !mdb_read_columns(mdb, &mut table) {
        eprintln!(
            "Error: Unable to read the columns of table {}",
            String::from_utf8_lossy(&entry_name)
        );
        return false;
    }

    let quoted_table_name: Vec<u8> =
        mdb_normalise_and_replace(&mut *mdb, quote_schema_name(ns, &entry_name));

    /* drop the table if it exists */
    if export_options & MDB_SHEXP_DROPTABLE as u32 != 0 {
        write_cprintf_args(outfile, drop_statement, &[&quoted_table_name]);
    }

    /* create the table */
    write_cprintf_args(outfile, create_table_statement, &[&quoted_table_name]);
    let _ = writeln!(outfile, " (");

    let num_cols = table.num_cols;
    /* loop over the columns, dumping the names and types */
    for i in 0..num_cols {
        let c: &MdbColumn = &table.columns[i as usize];

        quoted_name =
            mdb_normalise_and_replace(&mut *mdb, quote_schema_name(None, c.name().to_bytes()));
        let qn = String::from_utf8_lossy(&quoted_name);
        let tp = mdb_get_colbacktype_string(&*mdb, c);
        let tp_s = String::from_utf8_lossy(&tp);
        let _ = write!(outfile, "\t{}\t\t\t{}", qn, tp_s);

        if mdb_colbacktype_takes_length(&*mdb, c) != 0 {
            /* more portable version from DW patch */
            if c.col_size == 0 {
                let _ = write!(outfile, " (255)");
            } else if c.col_scale != 0 {
                let _ = write!(outfile, " ({}, {})", c.col_scale, c.col_prec);
            } else if is_jet3(&*mdb) == 0
                && mdb_colbacktype_takes_length_in_characters(&*mdb, c) != 0
            {
                let _ = write!(outfile, " ({})", c.col_size / 2);
            } else {
                let _ = write!(outfile, " ({})", c.col_size);
            }
        }

        if per_column_comment_statement.is_some() && export_options & MDB_SHEXP_COMMENTS as u32 != 0
        {
            if let Some(pv) = mdb_col_get_prop(c, b"Description") {
                let comment = quote_with_squotes(&pv);
                let _ = write!(outfile, " ");
                write_cprintf_args(outfile, per_column_comment_statement, &[&comment]);
            }
        }

        if export_options & MDB_SHEXP_CST_NOTNULL as u32 != 0 {
            if c.col_type == MDB_BOOL {
                /* access booleans are never null */
                let _ = write!(outfile, " NOT NULL");
            } else {
                if let Some(not_null) = mdb_col_get_prop(c, b"Required") {
                    if not_null.first() == Some(&b'y') {
                        let _ = write!(outfile, " NOT NULL");
                    }
                }
            }
        }

        if export_options & MDB_SHEXP_DEFVALUES as u32 != 0 {
            let mut done = 0;
            if let Some(defval) = mdb_col_get_prop(c, b"DefaultValue") {
                let _ = write!(outfile, " DEFAULT ");
                /* ugly hack to detect the type */
                if defval.len() >= 2
                    && defval.first() == Some(&b'"')
                    && defval.last() == Some(&b'"')
                {
                    /* this is a string: strip the surrounding quotes, re-quote */
                    let escaped = quote_with_squotes(&defval[1..defval.len() - 1]);
                    let _ = outfile.write_all(&escaped);
                } else if defval == b"Yes" {
                    let _ = write!(outfile, "TRUE");
                } else if defval == b"No" {
                    let _ = write!(outfile, "FALSE");
                } else if g_ascii_str_eq_ignore_case(&defval, b"date()") {
                    let now = if mdb_col_is_shortdate(c) != 0 {
                        short_now
                    } else {
                        long_now
                    };
                    if let Some(now) = now {
                        write_cstr(outfile, now);
                    }
                } else {
                    let _ = outfile.write_all(&defval);
                }
                done = 1;
            }
            if done == 0 && c.col_type == MDB_BOOL {
                /* access booleans are false by default */
                let _ = write!(outfile, " DEFAULT FALSE");
            }
        }
        if i < num_cols - 1 {
            let _ = writeln!(outfile, ", ");
        } else {
            let _ = writeln!(outfile);
        }
    } /* for */

    if export_options & MDB_SHEXP_INDEXES as u32 != 0 {
        // sqlite does not support ALTER TABLE PRIMARY KEY, so we need to place it directly into CREATE TABLE
        mdb_print_pk_if_sqlite(&mut *mdb, outfile, &mut table);
    }

    if export_options & MDB_SHEXP_RELATIONS as u32 != 0 && mdb.backend_name == b"sqlite" {
        print_sqlite_keys(mdb, outfile, &entry_name);
    }
    let _ = write!(outfile, ")");
    if per_table_comment_statement.is_some() && export_options & MDB_SHEXP_COMMENTS as u32 != 0 {
        if let Some(pv) = mdb_table_get_prop(&table, b"Description") {
            let comment = quote_with_squotes(&pv);
            let _ = write!(outfile, " ");
            write_cprintf_args(outfile, per_table_comment_statement, &[&comment]);
        }
    }
    let _ = writeln!(outfile, ";");

    /* Add the constraints on columns */
    for i in 0..num_cols {
        let c: &MdbColumn = &table.columns[i as usize];
        if c.props.is_none() {
            continue;
        }

        quoted_name =
            mdb_normalise_and_replace(&mut *mdb, quote_schema_name(None, c.name().to_bytes()));

        if export_options & MDB_SHEXP_CST_NOTEMPTY as u32 != 0
            && mdb_col_get_prop(c, b"AllowZeroLength").is_some_and(|pv| pv.first() == Some(&b'n'))
        {
            write_cprintf_args(
                outfile,
                constaint_not_empty_statement,
                &[&quoted_table_name, &quoted_name],
            );
        }

        if column_comment_statement.is_some() && export_options & MDB_SHEXP_COMMENTS as u32 != 0 {
            if let Some(pv) = mdb_col_get_prop(c, b"Description") {
                let comment = quote_with_squotes(&pv);
                write_cprintf_args(
                    outfile,
                    column_comment_statement,
                    &[&quoted_table_name, &quoted_name, &comment],
                );
            }
        }
    }

    /* Add the constraints on table */
    if table_comment_statement.is_some() && export_options & MDB_SHEXP_COMMENTS as u32 != 0 {
        if let Some(prop_value) = mdb_table_get_prop(&table, b"Description") {
            let comment = quote_with_squotes(&prop_value);
            write_cprintf_args(
                outfile,
                table_comment_statement,
                &[&quoted_table_name, &comment],
            );
        }
    }
    let _ = writeln!(outfile);

    if export_options & MDB_SHEXP_INDEXES as u32 != 0 {
        // prints all the indexes of that table
        mdb_print_indexes(&mut *mdb, outfile, &mut table, dbnamespace);
    }

    // `table` drops here, equivalent to `mdb_free_tabledef(table)`.
    true
}

/// int mdb_print_schema(MdbHandle *mdb, FILE *outfile, char *tabname, char *dbnamespace, u32 export_options)
pub fn mdb_print_schema(
    mdb: &mut MdbHandle,
    outfile: &mut dyn Write,
    tabname: Option<&[u8]>,
    dbnamespace: Option<&[u8]>,
    mut export_options: u32,
) -> i32 {
    let mut sink = CheckedWriter::new(outfile);
    let outfile = &mut sink;
    let mut success = tabname.is_none() as i32;
    let ns = dbnamespace;
    let tab = tabname;
    // Copy the (Copy) backend fields we need before the `&mut *mdb` calls.
    let Some(backend) = mdb.default_backend() else {
        return 0;
    };
    let capabilities = backend.capabilities;
    let charset_statement = backend.charset_statement;

    /* clear unsupported options */
    export_options &= capabilities;

    /* Print out a little message to show that this came from mdb-tools.
    I like to know how something is generated. DW */
    let _ = outfile.write_all(
        b"-- ----------------------------------------------------------\n\
          -- MDB Tools - A library for reading MS Access database files\n\
          -- Copyright (C) 2000-2011 Brian Bruns and others.\n\
          -- Files in libmdb are licensed under LGPL and the utilities under\n\
          -- the GPL, see COPYING.LIB and COPYING files respectively.\n\
          -- Check out http://mdbtools.sourceforge.net\n\
          -- ----------------------------------------------------------\n\n",
    );

    let charset = mdb_target_charset(mdb);
    if !charset.is_empty() {
        write_cprintf_args(outfile, charset_statement, &[charset]);
        let _ = outfile.write_all(b"\n");
    }

    let num_catalog = mdb.catalog.len();
    for i in 0..num_catalog {
        let idx = i;
        let Some(e) = mdb.catalog.get(idx) else {
            return 0;
        };
        if e.object_type == MDB_TABLE
            && (tab.is_some_and(|t| e.name_bytes() == t)
                || (tab.is_none() && mdb_is_user_table(e) != 0))
        {
            // `generate_table_schema` needs `&mut *mdb` and the catalog entry,
            // which lives inside `mdb` — move it out (leaving a `Default`
            // placeholder) for two disjoint borrows, then put it back. `gts`
            // only reads the entry + `mdb_read_table` (which never reads
            // `mdb.catalog`), so the placeholder is invisible. (No clone, no raw.)
            let mut entry_owned = std::mem::take(&mut mdb.catalog[idx]);
            let ok = generate_table_schema(mdb, outfile, &mut entry_owned, ns, export_options);
            mdb.catalog[idx] = entry_owned;
            if !ok {
                return 0;
            }
            success = 1;
        }
    }
    let _ = outfile.write_all(b"\n");

    if export_options & MDB_SHEXP_RELATIONS as u32 != 0 && mdb.backend_name != b"sqlite" {
        let _ = outfile.write_all(b"-- CREATE Relationships ...\n");
        match mdb_get_relationships(mdb, ns, tab) {
            None if matches!(
                mdb.backend_name.as_slice(),
                b"postgres" | b"mysql" | b"oracle"
            ) =>
            {
                let _ = writeln!(outfile, "-- (none)");
            }
            None => {
                let _ = outfile.write_all(b"-- relationships are not implemented for ");
                let _ = outfile.write_all(&mdb.backend_name);
                let _ = outfile.write_all(b"\n");
            }
            Some(first) => {
                let mut the_relation = Some(first);
                while let Some(rel) = the_relation {
                    write_cstr(outfile, &rel);
                    the_relation = mdb_get_relationships(mdb, ns, tab);
                }
            }
        }
    }
    if outfile.flush().is_err() || mdb.read_error.is_some() {
        return 0;
    }
    success
}

const MDB_BINEXPORT_MASK: i32 = 0x0F;

#[inline]
fn is_binary_type(x: i32) -> bool {
    x == MDB_OLE || x == MDB_BINARY || x == MDB_REPID
}
#[inline]
fn is_quote_type(x: i32) -> bool {
    is_binary_type(x) || x == MDB_TEXT || x == MDB_MEMO || x == MDB_DATETIME
}

/// void mdb_print_col(FILE *outfile, c_char *col_val, int quote_text, int col_type, int bin_len, char *quote_char, char *escape_char, int flags)
#[allow(
    clippy::too_many_arguments,
    reason = "Keep the upstream public signature"
)]
pub fn mdb_print_col(
    outfile: &mut dyn Write,
    col_val: &[u8],
    quote_text: i32,
    col_type: i32,
    bin_len: i32,
    quote_char: &[u8],
    escape_char: Option<&[u8]>,
    flags: i32,
) {
    /* quote_text: Don't quote if 0. */
    let quote_len = quote_char.len(); /* multibyte */

    let orig_escape_len = escape_char.map_or(0, |e| e.len());
    let quoting = quote_text != 0 && is_quote_type(col_type);
    let bin_mode = flags & MDB_BINEXPORT_MASK;
    let escape_cr_lf = (flags & MDB_EXPORT_ESCAPE_CONTROL_CHARS) != 0;

    /* double the quote char if no escape char passed */
    let escape_char: &[u8] = escape_char.unwrap_or(quote_char);

    if quoting {
        write_cstr(outfile, quote_char);
    }

    // Cursor into `col_val` (was a walking `*mut c_char`). Text mode reads a
    // NUL-terminated string; binary mode reads `bin_len` bytes.
    let mut pos: usize = 0;
    let end = if is_binary_type(col_type) {
        if matches!(bin_mode, MDB_BINEXPORT_STRIP | MDB_BINEXPORT_NULL) {
            0
        } else {
            (bin_len.max(0) as usize).min(col_val.len())
        }
    } else {
        col_val
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(col_val.len())
    };
    let cur = |i: usize| col_val[i];
    while pos < end {
        if is_binary_type(col_type) && bin_mode == MDB_BINEXPORT_OCTAL {
            let v = cur(pos);
            pos += 1;
            let _ = write!(outfile, "\\{:03o}", v as i32);
        } else if is_binary_type(col_type) && bin_mode == MDB_BINEXPORT_HEXADECIMAL {
            let v = cur(pos);
            pos += 1;
            let _ = write!(outfile, "{:02X}", v as i32);
        } else if quoting && quote_len != 0 && col_val[pos..end].starts_with(quote_char) {
            write_cstr(outfile, escape_char);
            write_cstr(outfile, quote_char);
            pos += quote_len;
        } else if quoting && orig_escape_len != 0 && col_val[pos..end].starts_with(escape_char) {
            write_cstr(outfile, escape_char);
            write_cstr(outfile, escape_char);
            pos += orig_escape_len;
        } else if escape_cr_lf && is_quote_type(col_type) && cur(pos) == b'\r' {
            pos += 1;
            let _ = outfile.write_all(b"\\r");
        } else if escape_cr_lf && is_quote_type(col_type) && cur(pos) == b'\n' {
            pos += 1;
            let _ = outfile.write_all(b"\\n");
        } else if escape_cr_lf && is_quote_type(col_type) && cur(pos) == b'\t' {
            pos += 1;
            let _ = outfile.write_all(b"\\t");
        } else if escape_cr_lf && is_quote_type(col_type) && cur(pos) == b'\\' {
            pos += 1;
            let _ = outfile.write_all(b"\\\\");
        } else {
            let v = cur(pos);
            pos += 1;
            let _ = outfile.write_all(&[v]);
        }
    }
    if quoting {
        write_cstr(outfile, quote_char);
    }
}

/// IS_JET3(mdb) macro: (mdb->f->jet_version==MDB_VER_JET3)
#[inline]
fn is_jet3(mdb: &MdbHandle) -> i32 {
    i32::from(
        mdb.f
            .as_ref()
            .is_some_and(|f| f.borrow().jet_version as i32 == MDB_VER_JET3),
    )
}

// (The former `stderr_file()` helper is no longer needed; error messages now
//  go through Rust's `eprintln!`.)

#[cfg(test)]
mod schema_tests {
    use super::*;
    #[test]
    fn complex_columns_are_regular_integers() {
        let mut mdb = MdbHandle::default();
        assert_ne!(mdb_set_default_backend(&mut mdb, b"postgres"), 0);
        let col = MdbColumn {
            col_type: MDB_COMPLEX,
            is_long_auto: 1,
            ..Default::default()
        };
        let int = MdbColumn {
            col_type: MDB_LONGINT,
            ..Default::default()
        };
        assert_eq!(
            mdb_get_colbacktype_string(&mdb, &col),
            mdb_get_colbacktype_string(&mdb, &int)
        );
        assert_eq!(
            quote_schema_name_bracket_merge(Some(b"db"), b"a]b"),
            b"[db_a]]b]"
        );
    }
    #[test]
    fn composite_foreign_keys_follow_ordinal_order() {
        let mut mdb = MdbHandle::default();
        assert_ne!(mdb_set_default_backend(&mut mdb, b"sqlite"), 0);
        let key = |ordinal: i32| SqliteKey {
            ordinal,
            flags: 0x1100,
            relationship: b"fk".to_vec(),
            parent: b"parent".to_vec(),
            column: format!("child{ordinal}").into_bytes(),
            parent_column: format!("pk{ordinal}").into_bytes(),
        };
        let mut out = Vec::new();
        write_sqlite_keys(&mut mdb, &mut out, &mut [key(2), key(1)]);
        assert_eq!(out,b"\t, FOREIGN KEY (\x60child1\x60, \x60child2\x60) REFERENCES \x60parent\x60 (\x60pk1\x60, \x60pk2\x60) ON UPDATE CASCADE ON DELETE CASCADE\n");
    }
}
