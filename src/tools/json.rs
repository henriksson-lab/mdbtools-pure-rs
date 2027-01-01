//! `json` subcommand (mdb-json) — ported from mdbtools/src/util/mdb-json.c
//!
//! Flag mapping (clap long/short mirror the original GOptionEntry table):
//!   -D/--date-format, -T/--datetime-format, -U/--no-unprintable,
//!   positionals `<database>` `<table>`.
//!
//! The original `--version` (long only) is handled by the unified binary's
//! propagated `--version`. clap's auto `-h`/`--help` does not conflict with any
//! real flag here.

use std::io::Write;

use crate::libmdb::data::*;
use crate::libmdb::fakeglib::*;
use crate::mdbtools::*;
use crate::safe::Db;
use crate::tools::util::{BindBuffers, OutputColumn};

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

    /// Stop after exporting this many rows (negative means all).
    #[arg(long, allow_negative_numbers = true, value_name = "rows")]
    limit: Option<i32>,

    /// Output one JSON array instead of one object per line.
    #[arg(short = 'A', long)]
    array: bool,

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
const ROW_END: &[u8] = b"}";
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

fn print_quoted_cstr_bytes<W: Write + ?Sized>(outfile: &mut W, value: &[u8], drop_nonascii: bool) {
    let end = value.iter().position(|&b| b == 0).unwrap_or(value.len());
    print_quoted_bytes(outfile, &value[..end], drop_nonascii);
}

/// static void print_binary_value(FILE *outfile, char const * value, int bin_len)
fn print_binary_value<W: Write + ?Sized>(outfile: &mut W, value: &[u8]) {
    outfile.write_all(b"{\"$binary\": \"").ok();
    let encoded = base64encode(value);
    outfile.write_all(&encoded).ok();
    outfile.write_all(b"\", \"$type\": \"00\"}").ok();
}

/// static void print_col(FILE *outfile, char* col_name, c_char *col_val, int col_type, int bin_len)
///
/// `col_val` is the column's full owned output buffer (NUL-terminated when used
/// in the `cstr`/`bin_len == -1` branches); `bin_len == -1` selects
/// NUL-terminated handling, otherwise the first `bin_len` bytes are used.
fn print_col<W: Write + ?Sized>(
    outfile: &mut W,
    col_name: &[u8],
    col_val: &[u8],
    col_type: i32,
    bin_len: i32,
    drop_nonascii: bool,
) {
    print_quoted_cstr_bytes(outfile, col_name, drop_nonascii);
    outfile.write_all(SEPARATOR_CHAR).ok();
    if !is_quote_type(col_type) {
        // raw nul-terminated bytes
        let end = col_val
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(col_val.len());
        outfile.write_all(&col_val[..end]).ok();
    } else if is_binary_type(col_type) {
        let bytes = &col_val[..(bin_len as usize).min(col_val.len())];
        print_binary_value(outfile, bytes);
    } else {
        let bytes = if bin_len == -1 {
            let end = col_val
                .iter()
                .position(|&b| b == 0)
                .unwrap_or(col_val.len());
            &col_val[..end]
        } else {
            &col_val[..(bin_len as usize).min(col_val.len())]
        };
        print_quoted_bytes(outfile, bytes, drop_nonascii);
    }
}

pub fn run(args: Args) -> i32 {
    {
        let drop_nonascii = args.no_unprintable;

        let mut db = match Db::open(&args.database) {
            Ok(db) => db,
            Err(e) => return super::util::report_error(e),
        };

        if let Some(fmt) = args.datetime_format.as_ref() {
            mdb_set_date_fmt(db.handle_mut(), fmt.as_bytes());
        }
        if let Some(fmt) = args.date_format.as_ref() {
            mdb_set_shortdate_fmt(db.handle_mut(), fmt.as_bytes());
        }

        mdb_set_bind_size(db.handle_mut(), EXPORT_BIND_SIZE);

        let mut table_owner = match db.try_read_table(&args.table) {
            Ok(table) => table,
            Err(e) => return super::util::report_error(e),
        };

        // Cache fields that are stable across the fetch loop.
        let columns: Vec<OutputColumn> = table_owner
            .columns()
            .map(|col| OutputColumn::from_column(&col))
            .collect();
        let num_cols = columns.len();

        let (mdb, table) = table_owner.handle_and_def();
        mdb_rewind_table(table);

        let mut bound = BindBuffers::new(num_cols, EXPORT_BIND_SIZE);
        if let Err(column) = bound.bind_all(table) {
            eprintln!("Failed to bind column {column}");
            return 1;
        }

        {
            let stdout = std::io::stdout();
            let mut outfile = super::util::CheckedWriter::new(stdout.lock());
            let mut rows = 0u64;
            let limit = args
                .limit
                .filter(|n| *n >= 0)
                .map_or(u64::MAX, |n| n as u64);
            if args.array {
                outfile.write_all(b"[").ok();
            }
            while rows < limit && mdb_fetch_row(mdb, table) != 0 {
                if args.array && rows != 0 {
                    outfile.write_all(b",\n").ok();
                }
                rows += 1;
                outfile.write_all(ROW_START).ok();
                let mut add_delimiter = false;
                for (i, col) in columns.iter().enumerate() {
                    if bound.is_null(table, i) {
                        continue;
                    }
                    if add_delimiter {
                        outfile.write_all(DELIMITER).ok();
                    }

                    if col.col_type() == MDB_OLE {
                        let value = mdb_ole_read_full(mdb, &mut table.columns[i]);
                        let length = value.len();
                        print_col(
                            &mut outfile,
                            col.name_bytes(),
                            &value,
                            col.col_type(),
                            length as i32,
                            drop_nonascii,
                        );
                    } else {
                        print_col(
                            &mut outfile,
                            col.name_bytes(),
                            bound.value_bytes(table, i),
                            col.col_type(),
                            bound.len(table, i),
                            drop_nonascii,
                        );
                    }
                    add_delimiter = true;
                }
                outfile.write_all(ROW_END).ok();
                if !args.array {
                    outfile.write_all(b"\n").ok();
                }
            }
            if args.array {
                outfile.write_all(b"]\n").ok();
            }
            if let Some(error) = &mdb.read_error {
                eprintln!("{error}");
                return 1;
            }
            outfile.status()
        }
    }
}
