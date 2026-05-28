//! `json` subcommand (mdb-json) — ported from mdbtools/src/util/mdb-json.c
//!
//! Flag mapping (clap long/short mirror the original GOptionEntry table):
//!   -D/--date-format, -T/--datetime-format, -U/--no-unprintable,
//!   positionals <database> <table>.
//!
//! The original `--version` (long only) is handled by the unified binary's
//! propagated `--version`. clap's auto `-h`/`--help` does not conflict with any
//! real flag here.

use std::ffi::CStr;
use std::io::Write;
use std::os::raw::{c_char, c_int, c_void};

use crate::libmdb::data::*;
use crate::libmdb::fakeglib::*;
use crate::mdbtools::*;
use crate::safe::Db;
use crate::tools::util::GPtr;

const EXPORT_BIND_SIZE: usize = 200000;

struct JsonColumn {
    raw: *mut MdbColumn,
    name: std::ffi::CString,
    col_type: c_int,
}

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Set the date format (see strftime(3) for details)
    #[arg(short = 'D', long = "date-format", value_name = "format")]
    date_format: Option<String>,

    /// Set the date/time format (see strftime(3) for details)
    #[arg(short = 'T', long = "datetime-format", value_name = "format")]
    datetime_format: Option<String>,

    /// Change unprintable characters to spaces (otherwise escaped as \u00XX)
    #[arg(short = 'U', long = "no-unprintable")]
    no_unprintable: bool,

    /// MDB database file
    #[arg(value_name = "database")]
    database: String,

    /// Table name
    #[arg(value_name = "table")]
    table: String,
}

/// #define is_quote_type(x) (x==MDB_TEXT || x==MDB_OLE || x==MDB_MEMO || x==MDB_DATETIME || x==MDB_BINARY || x==MDB_REPID)
#[inline]
fn is_quote_type(x: c_int) -> bool {
    x == MDB_TEXT
        || x == MDB_OLE
        || x == MDB_MEMO
        || x == MDB_DATETIME
        || x == MDB_BINARY
        || x == MDB_REPID
}
/// #define is_binary_type(x) (x==MDB_OLE || x==MDB_BINARY || x==MDB_REPID)
#[inline]
fn is_binary_type(x: c_int) -> bool {
    x == MDB_OLE || x == MDB_BINARY || x == MDB_REPID
}

/// Pure-Rust base64 encoder, returning a freshly-allocated Vec<u8> (no nul).
fn base64encode(data: &[u8]) -> Vec<u8> {
    const BASE64CHARS: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let data_length = data.len();
    let mut out = Vec::with_capacity((data_length / 3 + 1) * 4);
    let mut x = 0usize;
    while x < data_length {
        let mut n: u32 = (data[x] as u32) << 16;
        if (x + 1) < data_length {
            n += (data[x + 1] as u32) << 8;
        }
        if (x + 2) < data_length {
            n += data[x + 2] as u32;
        }

        out.push(BASE64CHARS[((n >> 18) & 63) as usize]);
        out.push(BASE64CHARS[((n >> 12) & 63) as usize]);
        if (x + 1) < data_length {
            out.push(BASE64CHARS[((n >> 6) & 63) as usize]);
        }
        if (x + 2) < data_length {
            out.push(BASE64CHARS[(n & 63) as usize]);
        }
        x += 3;
    }
    let mut pad_count = data_length % 3;
    if pad_count > 0 {
        while pad_count < 3 {
            out.push(b'=');
            pad_count += 1;
        }
    }
    out
}

/// In the C, these are mutable globals because they referenced static C strings.
/// In Rust we just use byte literals (matching the historical defaults).
const QUOTE_CHAR: &[u8] = b"\"";
const ESCAPE_CHAR: &[u8] = b"\\";
const SEPARATOR_CHAR: &[u8] = b":";
const ROW_START: &[u8] = b"{";
const ROW_END: &[u8] = b"}\n";
const DELIMITER: &[u8] = b",";

/// Runtime flag (default 0). Mirrors `static int drop_nonascii` in C.
static mut DROP_NONASCII: c_int = 0;

/// static void print_quoted_value(FILE *outfile, char* value, int bin_len)
unsafe fn print_quoted_value<W: Write + ?Sized>(
    outfile: &mut W,
    mut value: *const c_char,
    mut bin_len: c_int,
) {
    outfile.write_all(QUOTE_CHAR).ok();
    let is_binary = bin_len != -1;
    loop {
        if is_binary {
            let cur = bin_len;
            bin_len -= 1;
            if cur == 0 {
                break;
            }
        } else if *value == 0 {
            break;
        }

        // Compare leading bytes against QUOTE_CHAR / ESCAPE_CHAR (both
        // historically length-1).
        let b = *(value as *const u8);
        if b == QUOTE_CHAR[0] {
            outfile.write_all(ESCAPE_CHAR).ok();
            outfile.write_all(QUOTE_CHAR).ok();
            value = value.add(QUOTE_CHAR.len());
        } else if b == ESCAPE_CHAR[0] {
            outfile.write_all(ESCAPE_CHAR).ok();
            outfile.write_all(ESCAPE_CHAR).ok();
            value = value.add(ESCAPE_CHAR.len());
        } else if b < 0x20 {
            if DROP_NONASCII != 0 {
                outfile.write_all(b" ").ok();
                value = value.add(1);
            } else {
                write!(outfile, "\\u00{:02x}", b as c_int).ok();
                value = value.add(1);
            }
        } else {
            outfile.write_all(&[b]).ok();
            value = value.add(1);
        }
    }
    outfile.write_all(QUOTE_CHAR).ok();
}

/// static void print_binary_value(FILE *outfile, char const * value, int bin_len)
unsafe fn print_binary_value<W: Write + ?Sized>(
    outfile: &mut W,
    value: *const c_char,
    bin_len: c_int,
) {
    outfile.write_all(b"{\"$binary\": \"").ok();
    let slice = std::slice::from_raw_parts(value as *const u8, bin_len as usize);
    let encoded = base64encode(slice);
    outfile.write_all(&encoded).ok();
    outfile.write_all(b"\", \"$type\": \"00\"}").ok();
}

/// static void print_col(FILE *outfile, char* col_name, gchar *col_val, int col_type, int bin_len)
unsafe fn print_col<W: Write + ?Sized>(
    outfile: &mut W,
    col_name: *mut c_char,
    col_val: *mut gchar,
    col_type: c_int,
    bin_len: c_int,
) {
    print_quoted_value(outfile, col_name, -1);
    outfile.write_all(SEPARATOR_CHAR).ok();
    if !is_quote_type(col_type) {
        // raw nul-terminated bytes
        let bytes = CStr::from_ptr(col_val).to_bytes();
        outfile.write_all(bytes).ok();
    } else if is_binary_type(col_type) {
        print_binary_value(outfile, col_val, bin_len);
    } else {
        print_quoted_value(outfile, col_val, bin_len);
    }
}

pub fn run(args: Args) -> i32 {
    unsafe {
        // --no-unprintable sets the module-level drop_nonascii flag.
        DROP_NONASCII = args.no_unprintable as c_int;

        let mut db = match Db::open(&args.database) {
            Ok(db) => db,
            Err(_) => return 1,
        };
        let mdb = db.as_raw();

        let date_fmt = args
            .datetime_format
            .as_ref()
            .map(|s| std::ffi::CString::new(s.as_str()).unwrap());
        let shortdate_fmt = args
            .date_format
            .as_ref()
            .map(|s| std::ffi::CString::new(s.as_str()).unwrap());
        if let Some(fmt) = &date_fmt {
            mdb_set_date_fmt(mdb, fmt.as_ptr() as *mut c_char);
        }
        if let Some(fmt) = &shortdate_fmt {
            mdb_set_shortdate_fmt(mdb, fmt.as_ptr() as *mut c_char);
        }

        mdb_set_bind_size(mdb, EXPORT_BIND_SIZE);

        let Some(table_owner) = db.read_table(&args.table) else {
            eprintln!(
                "Error: Table {} does not exist in this database.",
                args.table
            );
            return 1;
        };
        let table = table_owner.as_raw();

        mdb_rewind_table(table);

        // Cache fields that are stable across the fetch loop.
        let columns: Vec<JsonColumn> = table_owner
            .columns()
            .map(|col| JsonColumn {
                raw: col.as_raw(),
                name: std::ffi::CString::new(col.name()).unwrap(),
                col_type: col.col_type(),
            })
            .collect();
        let num_cols = columns.len();

        let mut bound_values: Vec<Box<[u8]>> = Vec::with_capacity(num_cols);
        let mut bound_lens: Vec<c_int> = vec![0; num_cols];
        for _ in 0..num_cols {
            bound_values.push(vec![0; EXPORT_BIND_SIZE].into_boxed_slice());
        }
        for i in 0..num_cols {
            let ret = mdb_bind_column(
                table,
                i as c_int + 1,
                bound_values[i].as_mut_ptr() as *mut c_void,
                &mut bound_lens[i],
            );
            if ret == -1 {
                eprintln!("Failed to bind column {}", i as c_int + 1);
                return 1;
            }
        }

        {
            let stdout = std::io::stdout();
            let mut outfile = stdout.lock();
            while mdb_fetch_row(table) != 0 {
                outfile.write_all(ROW_START).ok();
                let mut add_delimiter: c_int = 0;
                for (i, col) in columns.iter().enumerate() {
                    if bound_lens[i] != 0 {
                        if add_delimiter != 0 {
                            outfile.write_all(DELIMITER).ok();
                            add_delimiter = 0;
                        }

                        if col.col_type == MDB_OLE {
                            let mut length = 0;
                            let value = GPtr::from_raw(
                                mdb_ole_read_full(mdb, col.raw, &mut length) as *mut c_char,
                            );
                            print_col(
                                &mut outfile,
                                col.name.as_ptr() as *mut c_char,
                                value.as_ptr(),
                                col.col_type,
                                length as c_int,
                            );
                        } else {
                            print_col(
                                &mut outfile,
                                col.name.as_ptr() as *mut c_char,
                                bound_values[i].as_mut_ptr() as *mut c_char,
                                col.col_type,
                                bound_lens[i],
                            );
                        }
                        add_delimiter = 1;
                    }
                }
                outfile.write_all(ROW_END).ok();
            }
        }

        0
    }
}
