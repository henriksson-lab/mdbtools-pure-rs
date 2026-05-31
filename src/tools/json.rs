//! `json` subcommand (mdb-json) — ported from mdbtools/src/util/mdb-json.c
//!
//! Flag mapping (clap long/short mirror the original GOptionEntry table):
//!   -D/--date-format, -T/--datetime-format, -U/--no-unprintable,
//!   positionals <database> <table>.
//!
//! The original `--version` (long only) is handled by the unified binary's
//! propagated `--version`. clap's auto `-h`/`--help` does not conflict with any
//! real flag here.

use std::io::Write;
use std::os::raw::c_char;

use crate::libmdb::data::*;
use crate::libmdb::fakeglib::*;
use crate::mdbtools::*;
use crate::safe::Db;
use crate::tools::util::{cstr_bytes, BindBuffers, GPtr, OutputColumn};

const EXPORT_BIND_SIZE: usize = 200000;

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
fn is_quote_type(x: i32) -> bool {
    x == MDB_TEXT
        || x == MDB_OLE
        || x == MDB_MEMO
        || x == MDB_DATETIME
        || x == MDB_BINARY
        || x == MDB_REPID
}
/// #define is_binary_type(x) (x==MDB_OLE || x==MDB_BINARY || x==MDB_REPID)
#[inline]
fn is_binary_type(x: i32) -> bool {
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

fn print_quoted_bytes<W: Write + ?Sized>(outfile: &mut W, bytes: &[u8], drop_nonascii: bool) {
    outfile.write_all(QUOTE_CHAR).ok();
    for &b in bytes {
        if b == QUOTE_CHAR[0] {
            outfile.write_all(ESCAPE_CHAR).ok();
            outfile.write_all(QUOTE_CHAR).ok();
        } else if b == ESCAPE_CHAR[0] {
            outfile.write_all(ESCAPE_CHAR).ok();
            outfile.write_all(ESCAPE_CHAR).ok();
        } else if b < 0x20 {
            if drop_nonascii {
                outfile.write_all(b" ").ok();
            } else {
                write!(outfile, "\\u00{:02x}", b as i32).ok();
            }
        } else {
            outfile.write_all(&[b]).ok();
        }
    }
    outfile.write_all(QUOTE_CHAR).ok();
}

unsafe fn print_quoted_cstr<W: Write + ?Sized>(
    outfile: &mut W,
    value: *const c_char,
    drop_nonascii: bool,
) {
    print_quoted_bytes(outfile, cstr_bytes(value), drop_nonascii);
}

/// static void print_binary_value(FILE *outfile, char const * value, int bin_len)
fn print_binary_value<W: Write + ?Sized>(outfile: &mut W, value: &[u8]) {
    outfile.write_all(b"{\"$binary\": \"").ok();
    let encoded = base64encode(value);
    outfile.write_all(&encoded).ok();
    outfile.write_all(b"\", \"$type\": \"00\"}").ok();
}

/// static void print_col(FILE *outfile, char* col_name, c_char *col_val, int col_type, int bin_len)
unsafe fn print_col<W: Write + ?Sized>(
    outfile: &mut W,
    col_name: *mut c_char,
    col_val: *mut c_char,
    col_type: i32,
    bin_len: i32,
    drop_nonascii: bool,
) {
    print_quoted_cstr(outfile, col_name, drop_nonascii);
    outfile.write_all(SEPARATOR_CHAR).ok();
    if !is_quote_type(col_type) {
        // raw nul-terminated bytes
        let bytes = cstr_bytes(col_val);
        outfile.write_all(bytes).ok();
    } else if is_binary_type(col_type) {
        let bytes = std::slice::from_raw_parts(col_val as *const u8, bin_len as usize);
        print_binary_value(outfile, bytes);
    } else {
        let bytes = if bin_len == -1 {
            cstr_bytes(col_val)
        } else {
            std::slice::from_raw_parts(col_val as *const u8, bin_len as usize)
        };
        print_quoted_bytes(outfile, bytes, drop_nonascii);
    }
}

pub fn run(args: Args) -> i32 {
    unsafe {
        let drop_nonascii = args.no_unprintable;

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
            mdb_set_date_fmt(&mut *mdb, fmt.to_bytes());
        }
        if let Some(fmt) = &shortdate_fmt {
            mdb_set_shortdate_fmt(&mut *mdb, fmt.to_bytes());
        }

        mdb_set_bind_size(&mut *mdb, EXPORT_BIND_SIZE);

        let Some(table_owner) = db.read_table(&args.table) else {
            eprintln!(
                "Error: Table {} does not exist in this database.",
                args.table
            );
            return 1;
        };
        let table = table_owner.as_raw();

        mdb_rewind_table(&mut *table);

        // Cache fields that are stable across the fetch loop.
        let columns: Vec<OutputColumn> = table_owner
            .columns()
            .map(|col| OutputColumn::from_column(&col))
            .collect();
        let num_cols = columns.len();

        let mut bound = BindBuffers::new(num_cols, EXPORT_BIND_SIZE);
        if let Err(column) = bound.bind_all(&mut *table) {
            eprintln!("Failed to bind column {column}");
            return 1;
        }

        {
            let stdout = std::io::stdout();
            let mut outfile = stdout.lock();
            while mdb_fetch_row(&mut *mdb, &mut *table) != 0 {
                outfile.write_all(ROW_START).ok();
                let mut add_delimiter = false;
                for (i, col) in columns.iter().enumerate() {
                    if bound.is_null(i) {
                        continue;
                    }
                    if add_delimiter {
                        outfile.write_all(DELIMITER).ok();
                    }

                    if col.col_type() == MDB_OLE {
                        let mut length = 0;
                        let value =
                            GPtr::from_raw(mdb_ole_read_full(&mut *mdb, &mut *col.raw(), &mut length).cast());
                        print_col(
                            &mut outfile,
                            col.name_ptr(),
                            value.as_ptr(),
                            col.col_type(),
                            length as i32,
                            drop_nonascii,
                        );
                    } else {
                        print_col(
                            &mut outfile,
                            col.name_ptr(),
                            bound.value_as_c_char_mut(i),
                            col.col_type(),
                            bound.len(i),
                            drop_nonascii,
                        );
                    }
                    add_delimiter = true;
                }
                outfile.write_all(ROW_END).ok();
            }
        }

        0
    }
}
