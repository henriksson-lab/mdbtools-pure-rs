//! `import` subcommand — port of `mdb-import` (mdbtools/src/util/mdb-import.c).
//!
//! Imports a delimited file into an existing table. Opens the database WRITABLE.

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::os::raw::c_char;

use crate::libmdb::data::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::index::*;
use crate::libmdb::write::*;
use crate::mdbtools::*;
use crate::safe::Db;
use crate::tools::util::cstr_len;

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
    {
        let header_rows: i32 = args.header;

        // -d delimiter; default ",".
        let delimiter: &[u8] = args.delimiter.as_deref().unwrap_or(",").as_bytes();

        // The original counts argc (program name + positionals). With clap the
        // program name is dropped, so argc == 1 + number of positionals.
        let argc: i32 = args.rest.len() as i32 + 1;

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

        let mut db = match Db::open_writable(&args.rest[0]) {
            Ok(db) => db,
            Err(_) => return 1,
        };
        let Some(mut table_owner) = db.read_table(&args.rest[1]) else {
            eprintln!("Table {} not found in database", args.rest[1]);
            return 1;
        };
        let columns: Vec<ImportColumn> = table_owner
            .columns()
            .map(|col| ImportColumn {
                raw: col.as_raw(),
                col_num: col.col_num(),
                is_fixed: col.is_fixed() as u8,
                col_type: col.col_type(),
            })
            .collect();
        let (mdb, table) = table_owner.handle_and_def();
        mdb_read_indices(mdb, table);
        mdb_rewind_table(table);

        /*
         * open the CSV file and read any header rows
         */
        let csv_path = &args.rest[2];
        let in_file = match File::open(csv_path) {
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

        let row: i32 = 1; // Mirrors the original, which reports a constant row number.
        let table_num_cols = table.num_cols;
        let mut row_fields = ImportRow::new(table_num_cols as usize);

        loop {
            row_fields.clear();
            let Some(mut line_bytes) = read_fgets_line(&mut in_reader, MAX_ROW_SIZE) else {
                break;
            };
            // Ensure NUL-terminated (the C code passes a C string into prep_row).
            line_bytes.push(0);
            // SAFETY: `prep_row` does C-string parsing over the NUL-terminated
            // `line_bytes` and reads each `ImportColumn`'s captured raw pointer;
            // the buffer is live and NUL-bounded for the call.
            let num_fields = unsafe { prep_row(&columns, &mut line_bytes, delimiter, &mut row_fields) };
            if num_fields == 0 {
                eprintln!("Aborting import at row {}", row);
                return 1;
            }
            /*
             * all the prep work is done, let's add the row
             */
            mdb_insert_row(mdb, table, num_fields, row_fields.as_slice());
        }

        drop(in_reader);

        0
    }
}

struct ImportRow {
    fields: Vec<MdbField>,
}

struct ImportColumn {
    raw: *mut MdbColumn,
    col_num: i32,
    is_fixed: u8,
    col_type: i32,
}

impl ImportRow {
    fn new(columns: usize) -> Self {
        let mut fields = Vec::with_capacity(columns);
        fields.resize_with(columns, MdbField::default);
        Self { fields }
    }

    fn clear(&mut self) {
        for field in &mut self.fields {
            *field = MdbField::default();
        }
    }

    fn as_slice(&self) -> &[MdbField] {
        &self.fields
    }

    fn field_mut(&mut self, idx: usize) -> &mut MdbField {
        &mut self.fields[idx]
    }

    fn push_value(&mut self, field_idx: usize, bytes: Vec<u8>, size: i32) {
        // `bytes` is already on-disk-encoded by convert_field; the packer's
        // Binary passthrough copies `size` of them verbatim.
        let field = self.field_mut(field_idx);
        field.value = MdbValue::Binary(bytes);
        field.siz = size;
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
unsafe fn convert_field(
    col: &ImportColumn,
    s: *mut c_char,
    row: &mut ImportRow,
    field_idx: usize,
) -> i32 {
    {
        let field = row.field_mut(field_idx);
        field.colnum = col.col_num;
        field.is_fixed = col.is_fixed;
    }
    match col.col_type {
        MDB_TEXT => {
            row.push_value(
                field_idx,
                c_str_bytes_with_nul(s).to_vec(),
                c_str_bytes(s).len() as i32,
            );
        }
        MDB_BYTE => {
            let s_bytes = c_str_bytes_with_nul(s);
            let (v, end) = strtol_hex(s_bytes);
            let int_value = v as i32;
            if s_bytes[end] != 0 {
                return 1;
            }
            let size = mdb_col_fixed_size(&*col.raw);
            let mut bytes = vec![0u8; size as usize];
            bytes[0] = int_value as u8;
            row.push_value(field_idx, bytes, size);
        }
        MDB_INT => {
            let s_bytes = c_str_bytes_with_nul(s);
            let (v, end) = strtol_hex(s_bytes);
            let int_value = v as i32;
            if s_bytes[end] != 0 {
                return 1;
            }
            let size = mdb_col_fixed_size(&*col.raw);
            let mut bytes = vec![0u8; size as usize];
            mdb_put_int16(&mut bytes, 0, int_value as u32);
            row.push_value(field_idx, bytes, size);
        }
        MDB_LONGINT => {
            let s_bytes = c_str_bytes_with_nul(s);
            let (v, end) = strtol_hex(s_bytes);
            let int_value = v as i32;
            if s_bytes[end] != 0 {
                return 1;
            }
            let size = mdb_col_fixed_size(&*col.raw);
            let mut bytes = vec![0u8; size as usize];
            mdb_put_int32(&mut bytes, 0, int_value as u32);
            row.push_value(field_idx, bytes, size);
        }
        MDB_BOOL => {
            let field = row.field_mut(field_idx);
            if *s == b'1' as c_char {
                field.is_null = 1;
            } else if *s == b'0' as c_char {
                field.is_null = 0;
            } else {
                eprintln!("{} is not a valid value for type BOOLEAN", *s as u8 as char);
                return 1;
            }
        }
        _ => {
            eprintln!("Conversion of type {:02x} not supported yet.", col.col_type);
            return 1;
        }
    }
    0
}

/// int prep_row(MdbTableDef *table, char *line, MdbField *fields, char *delim)
///
/// `line` is a NUL-terminated byte buffer (the trailing NUL bounds the row).
unsafe fn prep_row(
    columns: &[ImportColumn],
    line: &mut [u8],
    delim: &[u8],
    row: &mut ImportRow,
) -> i32 {
    let mut i: u32;

    /*
     * pull apart the row and turn it into something respectable
     */
    {
        let delims = delim;
        for b in line.iter_mut() {
            if *b == 0 {
                break;
            }
            if delims.contains(b) {
                *b = b'\n';
            }
        }
    }
    // Equivalent of `g_strsplit(line, "\n", 0)`: split the C-string (up to NUL)
    // on each '\n' into owned, mutable, NUL-terminated byte buffers. The
    // quote-stripping and `convert_field` below mutate these in place, so each
    // field needs its own owned storage with a spare slot for a trailing NUL.
    let line_to_nul = &line[..line.iter().position(|&b| b == 0).unwrap_or(line.len())];
    let mut sarray: Vec<Vec<u8>> = line_to_nul
        .split(|&b| b == b'\n')
        .map(|seg| {
            let mut v = Vec::with_capacity(seg.len() + 1);
            v.extend_from_slice(seg);
            v.push(0);
            v
        })
        .collect();
    let num_cols = columns.len();
    i = 0;
    loop {
        let Some(field_buf) = sarray.get_mut(i as usize) else {
            break;
        };
        let s: *mut c_char = field_buf.as_mut_ptr().cast::<c_char>();
        let slen = cstr_len(s);
        if slen == 0 {
            i += 1;
            continue;
        }
        if i as usize >= num_cols {
            eprintln!("Number of columns in file exceeds number in table.");
            return 0;
        }
        if *s.add(0) == b'"' as c_char && *s.add(slen - 1) == b'"' as c_char {
            *s.add(slen - 1) = b'\0' as c_char;
            // memmove(s+1, s, strlen(s)) — preserve original (likely-buggy) semantics
            // by copying `slen` bytes from `s` to `s+1` (overlapping → ptr::copy).
            std::ptr::copy(s as *const u8, s.add(1) as *mut u8, slen);
        }
        // "field = %s\n"
        let s_str = String::from_utf8_lossy(c_str_bytes(s));
        println!("field = {}", s_str);
        let col = &columns[i as usize];
        if convert_field(col, s, row, i as usize) != 0 {
            eprintln!("Format error in column {}", i as i32 + 1);
            return 0;
        }
        i += 1;
    }

    /*
     * verify number of columns in table against number in row
     */
    if (i as usize) < num_cols {
        eprintln!("Row has {} columns, but table has {}", i, num_cols);
        return 0;
    }
    (i - 1) as i32
}
