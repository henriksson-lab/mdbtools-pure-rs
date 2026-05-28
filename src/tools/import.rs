//! `import` subcommand — port of `mdb-import` (mdbtools/src/util/mdb-import.c).
//!
//! Imports a delimited file into an existing table. Opens the database WRITABLE.

use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::os::raw::{c_char, c_int, c_void};

use crate::libmdb::data::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
use crate::libmdb::index::*;
use crate::libmdb::table::*;
use crate::libmdb::write::*;
use crate::mdbtools::*;

const MAX_ROW_SIZE: usize = 4096;

/// MDB_FULL_VERSION "@PACKAGE@ v@VERSION@"
const MDB_FULL_VERSION: &str = "mdbtools v1.0.1";

/// `mdb-import [options] <mdbfile> <table> <csvfile>`
///
/// Original GOption flags (mdb-import.c):
///   -H/--header <row> (skip header rows), -d/--delimiter <char>, --version
#[derive(clap::Args, Debug)]
#[command(
    about = "import data into MDB file",
    // mdb-import.c's --version is a plain long-only flag (not clap's auto -V);
    // disable clap's auto --version so the manual `version` flag matches.
    disable_version_flag = true
)]
pub struct Args {
    /// skip <rows> header rows
    #[arg(short = 'H', long = "header", value_name = "row", default_value_t = 0)]
    header: i32,

    /// Specify a column delimiter
    #[arg(short = 'd', long = "delimiter", value_name = "char")]
    delimiter: Option<String>,

    /// Show mdbtools version and exit
    #[arg(long = "version")]
    version: bool,

    /// Trailing positionals: <mdbfile> <table> <csvfile>
    #[arg(value_name = "args")]
    rest: Vec<String>,
}

const USAGE_LINE: &str =
    "Usage:\n  mdbtools import [OPTION...] <mdbfile> <table> <csvfile> - import data into MDB file";

pub fn run(args: Args) -> i32 {
    unsafe {
        let row: c_int;
        let mdb: *mut MdbHandle;
        let table: *mut MdbTableDef;
        let fields: *mut MdbField;
        let mut num_fields: c_int;
        let header_rows: c_int = args.header;

        // -d delimiter; default "," (matches C g_strdup(",")).
        let delimiter_cs = CString::new(args.delimiter.as_deref().unwrap_or(",")).unwrap();
        let delimiter: *mut c_char = delimiter_cs.as_ptr() as *mut c_char;

        // The original counts argc (program name + positionals). With clap the
        // program name is dropped, so argc == 1 + number of positionals.
        let positionals: Vec<CString> = args
            .rest
            .iter()
            .map(|a| CString::new(a.as_str()).unwrap())
            .collect();
        let argc: c_int = positionals.len() as c_int + 1;

        if args.version {
            if argc > 1 {
                eprintln!("{}", USAGE_LINE);
            }
            println!("{}", MDB_FULL_VERSION);
            return (argc > 1) as i32;
        }

        if argc != 4 {
            eprint!("Wrong number of arguments.\n\n");
            eprintln!("{}", USAGE_LINE);
            return 1;
        }

        mdb = mdb_open(positionals[0].as_ptr(), MdbFileFlags::MDB_WRITABLE);
        if mdb.is_null() {
            return 1;
        }

        table = mdb_read_table_by_name(mdb, positionals[1].as_ptr() as *mut c_char, MDB_TABLE);
        if table.is_null() {
            let tname = positionals[1].to_string_lossy();
            eprintln!("Table {} not found in database", tname);
            return 1;
        }
        mdb_read_columns(table);
        mdb_read_indices(table);
        mdb_rewind_table(table);

        /*
         * open the CSV file and read any header rows
         */
        let csv_path = positionals[2].to_string_lossy();
        let in_file = match File::open(csv_path.as_ref()) {
            Ok(f) => f,
            Err(_) => {
                eprintln!("Can not open file {}", csv_path);
                return 1;
            }
        };
        let mut in_reader = BufReader::new(in_file);
        for i in 0..header_rows {
            if read_fgets_line(&mut in_reader, MAX_ROW_SIZE).is_none() {
                eprintln!(
                    "Error while reading header column #{}. Check -H parameter.",
                    i
                );
                return 1;
            }
        }

        row = 1;
        let _ = row; // mirror C: declared but only incremented in the original (also constant in original; see line below).
                     // C: fields = (MdbField *) g_malloc0(sizeof(MdbField) * table->num_cols);
                     // (Original used calloc.) Use g_malloc0 for zero-init.
        let table_num_cols = (*table).num_cols;
        let fields_bytes = std::mem::size_of::<MdbField>() * table_num_cols as usize;
        fields = g_malloc0(fields_bytes) as *mut MdbField;

        loop {
            let Some(mut line_bytes) = read_fgets_line(&mut in_reader, MAX_ROW_SIZE) else {
                break;
            };
            // Ensure NUL-terminated (the C code passes a C string into prep_row).
            line_bytes.push(0);
            num_fields = prep_row(
                table,
                line_bytes.as_mut_ptr() as *mut c_char,
                fields,
                delimiter,
            );
            if num_fields == 0 {
                eprintln!("Aborting import at row {}", row);
                return 1;
            }
            /*
             * all the prep work is done, let's add the row
             */
            mdb_insert_row(table, num_fields, fields);
        }

        mdb_free_tabledef(table);
        drop(in_reader);
        mdb_close(mdb);

        g_free(fields as *mut c_void);
        let _ = delimiter; // backing storage owned by delimiter_cs

        0
    }
}

/// Emulate C's `fgets(line, MAX_ROW_SIZE, in)` semantics: read up to
/// MAX_ROW_SIZE-1 bytes or up to and including '\n'; return None at EOF
/// with no bytes read.
fn read_fgets_line<R: BufRead>(r: &mut R, max: usize) -> Option<Vec<u8>> {
    let mut buf: Vec<u8> = Vec::new();
    let cap = max - 1;
    while buf.len() < cap {
        let chunk = match r.fill_buf() {
            Ok(b) if b.is_empty() => break,
            Ok(b) => b,
            Err(_) => break,
        };
        // Find '\n' or copy remaining capacity.
        let take = cap - buf.len();
        if let Some(nl_rel) = chunk.iter().take(take).position(|&b| b == b'\n') {
            buf.extend_from_slice(&chunk[..=nl_rel]);
            r.consume(nl_rel + 1);
            return Some(buf);
        } else {
            let n = chunk.len().min(take);
            buf.extend_from_slice(&chunk[..n]);
            r.consume(n);
        }
    }
    if buf.is_empty() {
        None
    } else {
        Some(buf)
    }
}

/// void free_values(MdbField *fields, int num_fields)
unsafe fn free_values(fields: *mut MdbField, num_fields: c_int) {
    for i in 0..num_fields {
        let field_ref: &MdbField = &*fields.add(i as usize);
        if field_ref.is_null == 0 {
            g_free(field_ref.value);
        }
    }
}

/// Parse leading signed hex digits and return (value, offset_of_first_unparsed_byte).
/// Caller passes a slice including the trailing NUL; the returned offset stops at NUL
/// or at the first non-hex byte (whichever comes first).
fn strtol_hex(s: &[u8]) -> (i64, usize) {
    let mut i = 0usize;
    // Skip whitespace.
    while i < s.len() && s[i] != 0 && s[i].is_ascii_whitespace() {
        i += 1;
    }
    let mut neg = false;
    if i < s.len() && s[i] == b'-' {
        neg = true;
        i += 1;
    } else if i < s.len() && s[i] == b'+' {
        i += 1;
    }
    // Optional 0x/0X prefix.
    if i + 1 < s.len() && s[i] == b'0' && (s[i + 1] == b'x' || s[i + 1] == b'X') {
        i += 2;
    }
    let mut v: i64 = 0;
    while i < s.len() && s[i] != 0 {
        let c = s[i];
        let d = if c.is_ascii_digit() {
            (c - b'0') as i64
        } else if (b'a'..=b'f').contains(&c) {
            (c - b'a') as i64 + 10
        } else if (b'A'..=b'F').contains(&c) {
            (c - b'A') as i64 + 10
        } else {
            break;
        };
        v = v.saturating_mul(16).saturating_add(d);
        i += 1;
    }
    (if neg { -v } else { v }, i)
}

/// int convert_field(MdbColumn *col, char *s, MdbField *field)
unsafe fn convert_field(col: *mut MdbColumn, s: *mut c_char, field: *mut MdbField) -> c_int {
    let mut any: MdbAny = std::mem::zeroed();

    let col_ref: &MdbColumn = &*col;
    let field_ref: &mut MdbField = &mut *field;
    field_ref.colnum = col_ref.col_num;
    field_ref.is_fixed = col_ref.is_fixed;
    match col_ref.col_type {
        MDB_TEXT => {
            field_ref.value = g_strdup(s) as *mut c_void;
            field_ref.siz = CStr::from_ptr(s).to_bytes().len() as c_int;
        }
        MDB_BYTE => {
            let s_bytes = CStr::from_ptr(s).to_bytes_with_nul();
            let (v, end) = strtol_hex(s_bytes);
            any.i = v as c_int;
            if s_bytes[end] != 0 {
                return 1;
            }
            field_ref.siz = mdb_col_fixed_size(col);
            field_ref.value = g_malloc(field_ref.siz as usize);
            *(field_ref.value as *mut std::os::raw::c_uchar) = any.i as std::os::raw::c_uchar;
        }
        MDB_INT => {
            let s_bytes = CStr::from_ptr(s).to_bytes_with_nul();
            let (v, end) = strtol_hex(s_bytes);
            any.i = v as c_int;
            if s_bytes[end] != 0 {
                return 1;
            }
            field_ref.siz = mdb_col_fixed_size(col);
            field_ref.value = g_malloc(field_ref.siz as usize);
            mdb_put_int16(field_ref.value, 0, any.i as guint32);
        }
        MDB_LONGINT => {
            let s_bytes = CStr::from_ptr(s).to_bytes_with_nul();
            let (v, end) = strtol_hex(s_bytes);
            any.i = v as c_int;
            if s_bytes[end] != 0 {
                return 1;
            }
            field_ref.siz = mdb_col_fixed_size(col);
            field_ref.value = g_malloc(field_ref.siz as usize);
            mdb_put_int32(field_ref.value, 0, any.i as guint32);
        }
        MDB_BOOL => {
            if *s == b'1' as c_char {
                field_ref.is_null = 1;
            } else if *s == b'0' as c_char {
                field_ref.is_null = 0;
            } else {
                eprintln!("{} is not a valid value for type BOOLEAN", *s as u8 as char);
                return 1;
            }
        }
        _ => {
            eprintln!(
                "Conversion of type {:02x} not supported yet.",
                col_ref.col_type
            );
            return 1;
        }
    }
    0
}

/// int prep_row(MdbTableDef *table, char *line, MdbField *fields, char *delim)
unsafe fn prep_row(
    table: *mut MdbTableDef,
    line: *mut c_char,
    fields: *mut MdbField,
    delim: *mut c_char,
) -> c_int {
    let mut i: u32;

    /*
     * pull apart the row and turn it into something respectable
     */
    g_strdelimit(line, delim, b'\n' as c_char);
    let sarray = g_strsplit(line, c"\n".as_ptr(), 0);
    let num_cols = (*table).num_cols;
    let columns = (*table).columns;
    i = 0;
    loop {
        let s = *sarray.add(i as usize);
        if s.is_null() {
            break;
        }
        let slen = CStr::from_ptr(s).to_bytes().len();
        if slen == 0 {
            i += 1;
            continue;
        }
        if i >= num_cols {
            eprintln!("Number of columns in file exceeds number in table.");
            g_strfreev(sarray);
            return 0;
        }
        if *s.add(0) == b'"' as c_char && *s.add(slen - 1) == b'"' as c_char {
            *s.add(slen - 1) = b'\0' as c_char;
            // memmove(s+1, s, strlen(s)) — preserve original (likely-buggy) semantics
            // by copying `slen` bytes from `s` to `s+1` (overlapping → ptr::copy).
            std::ptr::copy(s as *const u8, s.add(1) as *mut u8, slen);
        }
        // "field = %s\n"
        let s_str = CStr::from_ptr(s).to_string_lossy();
        println!("field = {}", s_str);
        let col = g_ptr_array_index(columns, i as usize) as *mut MdbColumn;
        if convert_field(col, s, fields.add(i as usize)) != 0 {
            eprintln!("Format error in column {}", i as c_int + 1);
            g_strfreev(sarray);
            return 0;
        }
        i += 1;
    }
    g_strfreev(sarray);

    /*
     * verify number of columns in table against number in row
     */
    if i < num_cols {
        eprintln!("Row has {} columns, but table has {}", i, num_cols);
        free_values(fields, i as c_int);
        return 0;
    }
    (i - 1) as c_int
}
