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

use std::io::Write;
use std::os::raw::c_char;

use crate::libmdb::backend::*;
use crate::libmdb::data::*;
use crate::mdbtools::*;
use crate::safe::Db;
use crate::tools::util::{write_cstr_bytes, BindBuffers, OutputColumn};

const EXPORT_BIND_SIZE: usize = 200000;

unsafe fn quoted_backend_name(
    mdb: *mut MdbHandle,
    namespace: Option<&[u8]>,
    // NUL-terminated name bytes; only the bytes up to the first NUL are used.
    name: &[u8],
) -> Vec<u8> {
    let name = &name[..name.iter().position(|&b| b == 0).unwrap_or(name.len())];
    let quote_schema_name = (*(*mdb).default_backend_ptr()).quote_schema_name.unwrap();
    let quoted = mdb_normalise_and_replace(&mut *mdb, quote_schema_name(namespace, name));
    // Own the bytes NUL-terminated for the downstream `write_cstr_bytes`.
    let mut buf = quoted;
    buf.push(0);
    buf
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

/// static char *escapes(char *s);
///
/// Returns a NUL-terminated, owned byte buffer (so it can serve a downstream
/// C-string pointer); the trailing `0` is not part of the logical value.
fn escapes(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() + 1);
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
    out.push(0);
    out
}

/// Logical bytes of a NUL-terminated buffer (everything before the trailing
/// `0`), mirroring `CStr::to_bytes`.
fn vec_content(v: &[u8]) -> &[u8] {
    &v[..v.len().saturating_sub(1)]
}

/// static void format_value(...)
unsafe fn format_value(
    outfile: &mut dyn Write,
    // The value bytes; `length` (passed below) bounds how many are consumed.
    value: &[u8],
    length: usize,
    quote_text: i32,
    col_type: i32,
    escape_char: Option<&[u8]>,
    quote_char: &[u8],
    bin_mode: i32,
    export_flags: i32,
    backend_name: &[u8],
) {
    // Single FFI boundary: `mdb_print_col` still consumes a raw pointer.
    let value = value.as_ptr() as *mut c_char;
    if backend_name == b"sqlite"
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
            b"'",
            escape_char,
            bin_mode | export_flags,
        );
    } else if backend_name == b"mysql"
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
            b"",
            escape_char,
            bin_mode | export_flags,
        );
    } else if backend_name == b"postgres"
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
            b"'",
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

/// Optional string as an owned, NUL-terminated byte buffer (or `None`).
fn opt_to_vec(opt: &Option<String>) -> Option<Vec<u8>> {
    opt.as_ref().map(|s| {
        let mut v = s.as_bytes().to_vec();
        v.push(0);
        v
    })
}

pub fn run(args: Args) -> i32 {
    unsafe {
        // Translate clap-parsed args into the original C-style locals. Each
        // `*_storage` is an owned, NUL-terminated byte buffer so it can back a
        // C-string pointer for the downstream raw calls.
        let insert_dialect_storage = opt_to_vec(&args.insert);
        // Logical (NUL-stripped) bytes of the insert dialect, or `None`.
        let insert_dialect: Option<&[u8]> = insert_dialect_storage.as_deref().map(vec_content);
        let quote_char_storage = Some(match args.quote.as_deref() {
            Some(quote) => escapes(quote),
            None if insert_dialect == Some(b"postgres") => b"'\0".to_vec(),
            None => b"\"\0".to_vec(),
        });
        let delimiter_storage = Some(match args.delimiter.as_deref() {
            Some(delimiter) => escapes(delimiter),
            None => b",\0".to_vec(),
        });
        let row_delimiter_storage = Some(match args.row_delimiter.as_deref() {
            Some(row_delimiter) => escapes(row_delimiter),
            None => b"\n\0".to_vec(),
        });
        let escape_char_storage = args.escape.as_deref().map(escapes);
        let null_text_storage = Some(match args.null.as_deref() {
            Some(null_text) => escapes(null_text),
            None => b"\0".to_vec(),
        });
        let shortdate_fmt_storage = opt_to_vec(&args.date_format);
        let date_fmt_storage = opt_to_vec(&args.datetime_format);
        let namespace_storage = opt_to_vec(&args.namespace);

        let delimiter: &[u8] = delimiter_storage
            .as_ref()
            .map_or(b"" as &[u8], |c| vec_content(c));
        let row_delimiter: &[u8] = row_delimiter_storage
            .as_ref()
            .map_or(b"" as &[u8], |c| vec_content(c));
        let quote_char: &[u8] = quote_char_storage
            .as_ref()
            .map_or(b"" as &[u8], |c| vec_content(c));
        let escape_char: Option<&[u8]> = escape_char_storage.as_ref().map(|c| vec_content(c));
        let namespace: Option<&[u8]> = namespace_storage.as_deref().map(vec_content);
        let null_text: &[u8] = null_text_storage
            .as_ref()
            .map_or(b"" as &[u8], |c| vec_content(c));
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
        let mut table_arg = args.table.as_bytes().to_vec();
        table_arg.push(0);
        // We standardize on UTF-8 (no setlocale calls).
        let table_name: &[u8] = &table_arg;

        if insert_dialect.is_some() {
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

        if let Some(s) = &date_fmt_storage {
            mdb_set_date_fmt(&mut *mdb, vec_content(s));
        }

        if let Some(s) = &shortdate_fmt_storage {
            mdb_set_shortdate_fmt(&mut *mdb, vec_content(s));
        }

        if boolean_words != 0 {
            mdb_set_boolean_fmt_words(&mut *mdb);
        }

        mdb_set_bind_size(&mut *mdb, EXPORT_BIND_SIZE);

        if let Some(dialect) = insert_dialect {
            if mdb_set_default_backend(&mut *mdb, dialect) == 0 {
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
        if let Err(column) = bound.bind_all(&mut *table) {
            eprintln!("Failed to bind column {column}");
            return 1;
        }

        {
            let stdout = std::io::stdout();
            let mut outfile = stdout.lock();

            if header_row != 0 {
                for (_i, col) in columns.iter().enumerate() {
                    if _i != 0 {
                        write_cstr_bytes(&mut outfile, delimiter);
                    }
                    write_cstr_bytes(&mut outfile, col.name_bytes());
                }
                write_cstr_bytes(&mut outfile, row_delimiter);
            }

            if (*(*mdb).default_backend_ptr()).capabilities & MDB_SHEXP_BULK_INSERT as u32 != 0 {
                let mut counter: i32 = 0;
                while mdb_fetch_row(&mut *mdb, &mut *table) != 0 {
                    if counter % batch_size == 0 {
                        counter = 0;
                        let quoted_name = quoted_backend_name(mdb, namespace, table_name);
                        outfile.write_all(b"INSERT INTO ").ok();
                        write_cstr_bytes(&mut outfile, &quoted_name);
                        outfile.write_all(b" (").ok();
                        for (_i, col) in columns.iter().enumerate() {
                            if _i > 0 {
                                outfile.write_all(b", ").ok();
                            }
                            let quoted_name =
                                quoted_backend_name(mdb, None, col.name_bytes());
                            write_cstr_bytes(&mut outfile, &quoted_name);
                        }
                        outfile.write_all(b") VALUES ").ok();
                    } else {
                        outfile.write_all(b", ").ok();
                    }
                    outfile.write_all(b"(").ok();
                    for (_i, col) in columns.iter().enumerate() {
                        if _i > 0 {
                            write_cstr_bytes(&mut outfile, delimiter);
                        }
                        if bound.is_null(_i) {
                            if insert_dialect.is_some() {
                                outfile.write_all(b"NULL").ok();
                            } else {
                                write_cstr_bytes(&mut outfile, null_text);
                            }
                        } else {
                            if col.col_type() == MDB_OLE {
                                let value = mdb_ole_read_full(&mut *mdb, &mut *col.raw());
                                let length = value.len();
                                format_value(
                                    &mut outfile,
                                    &value,
                                    length,
                                    quote_text,
                                    col.col_type(),
                                    escape_char,
                                    quote_char,
                                    bin_mode,
                                    export_flags,
                                    &(*mdb).backend_name,
                                );
                            } else {
                                format_value(
                                    &mut outfile,
                                    bound.value_bytes(_i),
                                    bound.len(_i) as usize,
                                    quote_text,
                                    col.col_type(),
                                    escape_char,
                                    quote_char,
                                    bin_mode,
                                    export_flags,
                                    &(*mdb).backend_name,
                                );
                            }
                        }
                    }
                    outfile.write_all(b")").ok();
                    if counter % batch_size == batch_size - 1 {
                        outfile.write_all(b";").ok();
                        write_cstr_bytes(&mut outfile, row_delimiter);
                    }
                    counter += 1;
                }
                if counter % batch_size != 0 {
                    outfile.write_all(b";").ok();
                    write_cstr_bytes(&mut outfile, row_delimiter);
                }
            } else {
                while mdb_fetch_row(&mut *mdb, &mut *table) != 0 {
                    if insert_dialect.is_some() {
                        let quoted_name = quoted_backend_name(mdb, namespace, table_name);
                        outfile.write_all(b"INSERT INTO ").ok();
                        write_cstr_bytes(&mut outfile, &quoted_name);
                        outfile.write_all(b" (").ok();
                        for (_i, col) in columns.iter().enumerate() {
                            if _i > 0 {
                                outfile.write_all(b", ").ok();
                            }
                            let quoted_name =
                                quoted_backend_name(mdb, None, col.name_bytes());
                            write_cstr_bytes(&mut outfile, &quoted_name);
                        }
                        outfile.write_all(b") VALUES (").ok();
                    }

                    for (_i, col) in columns.iter().enumerate() {
                        if _i > 0 {
                            write_cstr_bytes(&mut outfile, delimiter);
                        }
                        if bound.is_null(_i) {
                            if insert_dialect.is_some() {
                                outfile.write_all(b"NULL").ok();
                            } else {
                                write_cstr_bytes(&mut outfile, null_text);
                            }
                        } else {
                            if col.col_type() == MDB_OLE {
                                let value = mdb_ole_read_full(&mut *mdb, &mut *col.raw());
                                let length = value.len();
                                format_value(
                                    &mut outfile,
                                    &value,
                                    length,
                                    quote_text,
                                    col.col_type(),
                                    escape_char,
                                    quote_char,
                                    bin_mode,
                                    export_flags,
                                    &(*mdb).backend_name,
                                );
                            } else {
                                format_value(
                                    &mut outfile,
                                    bound.value_bytes(_i),
                                    bound.len(_i) as usize,
                                    quote_text,
                                    col.col_type(),
                                    escape_char,
                                    quote_char,
                                    bin_mode,
                                    export_flags,
                                    &(*mdb).backend_name,
                                );
                            }
                        }
                    }
                    if insert_dialect.is_some() {
                        outfile.write_all(b");").ok();
                    }
                    write_cstr_bytes(&mut outfile, row_delimiter);
                }
            }
        }
        0
    }
}
