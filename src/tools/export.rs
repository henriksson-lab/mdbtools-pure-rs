//! `export` subcommand (mdb-export) — ported from mdbtools/src/util/mdb-export.c
//!
//! Flag mapping (clap long/short mirror the original GOptionEntry table):
//!   -H/--no-header, -d/--delimiter, -R/--row-delimiter, -Q/--no-quote,
//!   -q/--quote, -X/--escape, -e/--escape-invisible, -I/--insert,
//!   -N/--namespace, -S/--batch-size, -D/--date-format, -T/--datetime-format,
//!   -0/--null, -b/--bin, -B/--boolean-words, positionals <database> <table>.
//!
//! The original `--version` (long only) is handled by the unified binary's
//! propagated `--version`. clap's auto `-h`/`--help` does not conflict with any
//! real flag here (the tool never used `-h`/`-V` as data flags).

use std::ffi::{CStr, CString};
use std::io::Write;
use std::os::raw::c_char;

use crate::libmdb::backend::*;
use crate::libmdb::data::*;
use crate::libmdb::fakeglib::*;
use crate::mdbtools::*;
use crate::safe::Db;
use crate::tools::util::{
    cstr_bytes, cstring_ptr_or_null, write_cstr, BindBuffers, GPtr, OutputColumn,
};

const EXPORT_BIND_SIZE: usize = 200000;

unsafe fn quoted_backend_name(
    mdb: *mut MdbHandle,
    namespace: *const c_char,
    name: *const c_char,
) -> GPtr<c_char> {
    let quote_schema_name = (*(*mdb).default_backend).quote_schema_name.unwrap();
    let ns: Option<&[u8]> = if namespace.is_null() {
        None
    } else {
        Some(c_str_bytes(namespace))
    };
    let quoted = mdb_normalise_and_replace(mdb, quote_schema_name(ns, c_str_bytes(name)));
    // Copy the owned bytes into a `g_malloc`'d NUL-terminated buffer for `GPtr`.
    let p = g_malloc(quoted.len() + 1) as *mut c_char;
    std::ptr::copy_nonoverlapping(quoted.as_ptr(), p as *mut u8, quoted.len());
    *p.add(quoted.len()) = 0;
    GPtr::from_raw(p)
}

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Suppress header row.
    #[arg(short = 'H', long = "no-header")]
    no_header: bool,

    /// Specify an alternative column delimiter. Default is comma.
    #[arg(short = 'd', long = "delimiter", value_name = "char")]
    delimiter: Option<String>,

    /// Specify a row delimiter
    #[arg(short = 'R', long = "row-delimiter", value_name = "char")]
    row_delimiter: Option<String>,

    /// Don't wrap text-like fields in quotes.
    #[arg(short = 'Q', long = "no-quote")]
    no_quote: bool,

    /// Use <char> to wrap text-like fields. Default is double quote.
    #[arg(short = 'q', long = "quote", value_name = "char")]
    quote: Option<String>,

    /// Use <char> to escape quoted characters within a field. Default is doubling.
    #[arg(short = 'X', long = "escape", value_name = "format")]
    escape: Option<String>,

    /// Use C-style escaping for return (\r), tab (\t), line-feed (\n), and back-slash (\\) characters. Default is to leave as they are.
    #[arg(short = 'e', long = "escape-invisible")]
    escape_invisible: bool,

    /// INSERT statements (instead of CSV)
    #[arg(short = 'I', long = "insert", value_name = "backend")]
    insert: Option<String>,

    /// Prefix identifiers with namespace
    #[arg(short = 'N', long = "namespace", value_name = "namespace")]
    namespace: Option<String>,

    /// Size of insert batches on supported platforms.
    #[arg(
        short = 'S',
        long = "batch-size",
        value_name = "int",
        default_value_t = 1000
    )]
    batch_size: i32,

    /// Set the date format (see strftime(3) for details)
    #[arg(short = 'D', long = "date-format", value_name = "format")]
    date_format: Option<String>,

    /// Set the date/time format (see strftime(3) for details)
    #[arg(short = 'T', long = "datetime-format", value_name = "format")]
    datetime_format: Option<String>,

    /// Use <char> to represent a NULL value
    #[arg(short = '0', long = "null", value_name = "char")]
    null: Option<String>,

    /// Binary export mode
    #[arg(short = 'b', long = "bin", value_name = "strip|raw|octal|hex")]
    bin: Option<String>,

    /// Use TRUE/FALSE in Boolean fields (default is 0/1)
    #[arg(short = 'B', long = "boolean-words")]
    boolean_words: bool,

    /// MDB database file
    #[arg(value_name = "database")]
    database: String,

    /// Table name
    #[arg(value_name = "table")]
    table: String,
}

/// #define is_binary_type(x) (x==MDB_OLE || x==MDB_BINARY || x==MDB_REPID)
#[inline]
fn is_binary_type(x: i32) -> bool {
    x == MDB_OLE || x == MDB_BINARY || x == MDB_REPID
}

/// Pure-Rust equivalent of `libc::strcmp(p, c"foo".as_ptr()) == 0`.
/// Returns false if `p` is null.
unsafe fn cstr_eq(p: *const c_char, expected: &[u8]) -> bool {
    !p.is_null() && cstr_bytes(p) == expected
}

/// static char *escapes(char *s);
fn escapes(s: &str) -> CString {
    let mut out = Vec::with_capacity(s.len());
    let mut encode = false;

    for &b in s.as_bytes() {
        if encode {
            match b {
                b'n' => out.push(b'\n'),
                b't' => out.push(b'\t'),
                b'r' => out.push(b'\r'),
                _ => {
                    out.push(b'\\');
                    out.push(b);
                }
            }
            encode = false;
        } else if b == b'\\' {
            encode = true;
        } else {
            out.push(b);
        }
    }
    if encode {
        out.push(b'\\');
    }
    CString::new(out).unwrap()
}

/// static void format_value(...)
unsafe fn format_value(
    outfile: &mut dyn Write,
    value: *mut c_char,
    length: usize,
    quote_text: i32,
    col_type: i32,
    escape_char: *mut c_char,
    quote_char: *mut c_char,
    bin_mode: i32,
    export_flags: i32,
    backend_name: *mut c_char,
) {
    if cstr_eq(backend_name, b"sqlite")
        && is_binary_type(col_type)
        && bin_mode == MDB_BINEXPORT_HEXADECIMAL
    {
        outfile.write_all(b"X").ok();
        mdb_print_col(
            outfile,
            value,
            quote_text,
            col_type,
            length as i32,
            c"'".as_ptr().cast_mut(),
            escape_char,
            bin_mode | export_flags,
        );
    } else if cstr_eq(backend_name, b"mysql")
        && is_binary_type(col_type)
        && bin_mode == MDB_BINEXPORT_HEXADECIMAL
    {
        outfile.write_all(b"0x").ok();
        mdb_print_col(
            outfile,
            value,
            quote_text,
            col_type,
            length as i32,
            c"".as_ptr().cast_mut(),
            escape_char,
            bin_mode | export_flags,
        );
    } else if cstr_eq(backend_name, b"postgres")
        && is_binary_type(col_type)
        && bin_mode == MDB_BINEXPORT_HEXADECIMAL
    {
        outfile.write_all(b"decode(").ok();
        mdb_print_col(
            outfile,
            value,
            quote_text,
            col_type,
            length as i32,
            c"'".as_ptr().cast_mut(),
            escape_char,
            bin_mode | export_flags,
        );
        outfile.write_all(b", 'hex')").ok();
    } else {
        mdb_print_col(
            outfile,
            value,
            quote_text,
            col_type,
            length as i32,
            quote_char,
            escape_char,
            bin_mode | export_flags,
        );
    }
}

fn opt_to_cstring(opt: &Option<String>) -> Option<CString> {
    opt.as_ref().map(|s| CString::new(s.as_str()).unwrap())
}

pub fn run(args: Args) -> i32 {
    unsafe {
        // Translate clap-parsed args into the original C-style locals.
        let insert_dialect_storage = opt_to_cstring(&args.insert);
        let insert_dialect = cstring_ptr_or_null(&insert_dialect_storage);
        let quote_char_storage = Some(match args.quote.as_deref() {
            Some(quote) => escapes(quote),
            None if cstr_eq(insert_dialect, b"postgres") => CString::new("'").unwrap(),
            None => CString::new("\"").unwrap(),
        });
        let delimiter_storage = Some(match args.delimiter.as_deref() {
            Some(delimiter) => escapes(delimiter),
            None => CString::new(",").unwrap(),
        });
        let row_delimiter_storage = Some(match args.row_delimiter.as_deref() {
            Some(row_delimiter) => escapes(row_delimiter),
            None => CString::new("\n").unwrap(),
        });
        let escape_char_storage = args.escape.as_deref().map(escapes);
        let null_text_storage = Some(match args.null.as_deref() {
            Some(null_text) => escapes(null_text),
            None => CString::new("").unwrap(),
        });
        let shortdate_fmt_storage = opt_to_cstring(&args.date_format);
        let date_fmt_storage = opt_to_cstring(&args.datetime_format);
        let namespace_storage = opt_to_cstring(&args.namespace);

        let delimiter = cstring_ptr_or_null(&delimiter_storage);
        let row_delimiter = cstring_ptr_or_null(&row_delimiter_storage);
        let quote_char = cstring_ptr_or_null(&quote_char_storage);
        let escape_char = cstring_ptr_or_null(&escape_char_storage);
        let shortdate_fmt = cstring_ptr_or_null(&shortdate_fmt_storage);
        let date_fmt = cstring_ptr_or_null(&date_fmt_storage);
        let namespace = cstring_ptr_or_null(&namespace_storage);
        let null_text = cstring_ptr_or_null(&null_text_storage);
        // header_row defaults to 1; --no-header (REVERSE flag) clears it.
        let mut header_row: i32 = !args.no_header as i32;
        // quote_text defaults to 1; --no-quote (REVERSE flag) clears it.
        let quote_text: i32 = !args.no_quote as i32;
        let boolean_words: i32 = args.boolean_words as i32;
        let batch_size: i32 = args.batch_size;
        let escape_cr_lf: i32 = args.escape_invisible as i32;
        let mut export_flags: i32 = 0;
        let bin_mode: i32;
        // Positionals: argv[1] = database, argv[2] = table.
        let table_arg = CString::new(args.table.as_str()).unwrap();
        // We standardize on UTF-8 (no setlocale calls).
        let table_name = table_arg.as_ptr().cast_mut();

        if !insert_dialect.is_null() {
            header_row = 0;
        }

        bin_mode = match args.bin.as_deref() {
            None => MDB_BINEXPORT_RAW,
            Some("strip") => MDB_BINEXPORT_STRIP,
            Some("raw") => MDB_BINEXPORT_RAW,
            Some("octal") => MDB_BINEXPORT_OCTAL,
            Some("hex") => MDB_BINEXPORT_HEXADECIMAL,
            Some(_) => {
                eprintln!("Invalid binary mode");
                return 1;
            }
        };

        if escape_cr_lf != 0 {
            export_flags |= MDB_EXPORT_ESCAPE_CONTROL_CHARS;
        }

        let mut db = match Db::open(&args.database) {
            Ok(db) => db,
            Err(_) => return 1,
        };
        let mdb = db.as_raw();

        if !date_fmt.is_null() {
            mdb_set_date_fmt(&mut *mdb, date_fmt);
        }

        if !shortdate_fmt.is_null() {
            mdb_set_shortdate_fmt(&mut *mdb, shortdate_fmt);
        }

        if boolean_words != 0 {
            mdb_set_boolean_fmt_words(&mut *mdb);
        }

        mdb_set_bind_size(&mut *mdb, EXPORT_BIND_SIZE);

        if !insert_dialect.is_null() {
            if mdb_set_default_backend(mdb, insert_dialect) == 0 {
                eprintln!("Invalid backend type");
                return 1;
            }
        }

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
        if let Err(column) = bound.bind_all(table) {
            eprintln!("Failed to bind column {column}");
            return 1;
        }

        {
            let stdout = std::io::stdout();
            let mut outfile = stdout.lock();

            if header_row != 0 {
                for (_i, col) in columns.iter().enumerate() {
                    if _i != 0 {
                        write_cstr(&mut outfile, delimiter);
                    }
                    write_cstr(&mut outfile, col.name_ptr());
                }
                write_cstr(&mut outfile, row_delimiter);
            }

            if (*(*mdb).default_backend).capabilities & MDB_SHEXP_BULK_INSERT as u32 != 0 {
                let mut counter: i32 = 0;
                while mdb_fetch_row(&mut *table) != 0 {
                    if counter % batch_size == 0 {
                        counter = 0;
                        let quoted_name = quoted_backend_name(mdb, namespace, table_name);
                        outfile.write_all(b"INSERT INTO ").ok();
                        write_cstr(&mut outfile, quoted_name.as_ptr());
                        outfile.write_all(b" (").ok();
                        for (_i, col) in columns.iter().enumerate() {
                            if _i > 0 {
                                outfile.write_all(b", ").ok();
                            }
                            let quoted_name =
                                quoted_backend_name(mdb, std::ptr::null(), col.name_ptr());
                            write_cstr(&mut outfile, quoted_name.as_ptr());
                        }
                        outfile.write_all(b") VALUES ").ok();
                    } else {
                        outfile.write_all(b", ").ok();
                    }
                    outfile.write_all(b"(").ok();
                    for (_i, col) in columns.iter().enumerate() {
                        if _i > 0 {
                            write_cstr(&mut outfile, delimiter);
                        }
                        if bound.is_null(_i) {
                            if !insert_dialect.is_null() {
                                outfile.write_all(b"NULL").ok();
                            } else {
                                write_cstr(&mut outfile, null_text);
                            }
                        } else {
                            if col.col_type() == MDB_OLE {
                                let mut length = 0;
                                let value = GPtr::from_raw(
                                    mdb_ole_read_full(mdb, col.raw(), &mut length).cast(),
                                );
                                format_value(
                                    &mut outfile,
                                    value.as_ptr(),
                                    length,
                                    quote_text,
                                    col.col_type(),
                                    escape_char,
                                    quote_char,
                                    bin_mode,
                                    export_flags,
                                    (*mdb).backend_name,
                                );
                            } else {
                                format_value(
                                    &mut outfile,
                                    bound.value_as_c_char_mut(_i),
                                    bound.len(_i) as usize,
                                    quote_text,
                                    col.col_type(),
                                    escape_char,
                                    quote_char,
                                    bin_mode,
                                    export_flags,
                                    (*mdb).backend_name,
                                );
                            }
                        }
                    }
                    outfile.write_all(b")").ok();
                    if counter % batch_size == batch_size - 1 {
                        outfile.write_all(b";").ok();
                        write_cstr(&mut outfile, row_delimiter);
                    }
                    counter += 1;
                }
                if counter % batch_size != 0 {
                    outfile.write_all(b";").ok();
                    write_cstr(&mut outfile, row_delimiter);
                }
            } else {
                while mdb_fetch_row(&mut *table) != 0 {
                    if !insert_dialect.is_null() {
                        let quoted_name = quoted_backend_name(mdb, namespace, table_name);
                        outfile.write_all(b"INSERT INTO ").ok();
                        write_cstr(&mut outfile, quoted_name.as_ptr());
                        outfile.write_all(b" (").ok();
                        for (_i, col) in columns.iter().enumerate() {
                            if _i > 0 {
                                outfile.write_all(b", ").ok();
                            }
                            let quoted_name =
                                quoted_backend_name(mdb, std::ptr::null(), col.name_ptr());
                            write_cstr(&mut outfile, quoted_name.as_ptr());
                        }
                        outfile.write_all(b") VALUES (").ok();
                    }

                    for (_i, col) in columns.iter().enumerate() {
                        if _i > 0 {
                            write_cstr(&mut outfile, delimiter);
                        }
                        if bound.is_null(_i) {
                            if !insert_dialect.is_null() {
                                outfile.write_all(b"NULL").ok();
                            } else {
                                write_cstr(&mut outfile, null_text);
                            }
                        } else {
                            if col.col_type() == MDB_OLE {
                                let mut length = 0;
                                let value = GPtr::from_raw(
                                    mdb_ole_read_full(mdb, col.raw(), &mut length).cast(),
                                );
                                format_value(
                                    &mut outfile,
                                    value.as_ptr(),
                                    length,
                                    quote_text,
                                    col.col_type(),
                                    escape_char,
                                    quote_char,
                                    bin_mode,
                                    export_flags,
                                    (*mdb).backend_name,
                                );
                            } else {
                                format_value(
                                    &mut outfile,
                                    bound.value_as_c_char_mut(_i),
                                    bound.len(_i) as usize,
                                    quote_text,
                                    col.col_type(),
                                    escape_char,
                                    quote_char,
                                    bin_mode,
                                    export_flags,
                                    (*mdb).backend_name,
                                );
                            }
                        }
                    }
                    if !insert_dialect.is_null() {
                        outfile.write_all(b");").ok();
                    }
                    write_cstr(&mut outfile, row_delimiter);
                }
            }
        }
        0
    }
}
