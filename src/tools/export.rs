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
use std::os::raw::{c_char, c_int, c_void};

use crate::libmdb::backend::*;
use crate::libmdb::data::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
use crate::libmdb::table::*;
use crate::mdbtools::*;

const EXPORT_BIND_SIZE: usize = 200000;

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
fn is_binary_type(x: c_int) -> bool {
    x == MDB_OLE || x == MDB_BINARY || x == MDB_REPID
}

/// Pure-Rust equivalent of `libc::strcmp(p, c"foo".as_ptr()) == 0`.
/// Returns false if `p` is null.
unsafe fn cstr_eq(p: *const c_char, expected: &[u8]) -> bool {
    !p.is_null() && CStr::from_ptr(p).to_bytes() == expected
}

/// static char *escapes(char *s);
/// Takes ownership of `s` (frees it) and returns a newly-allocated string.
unsafe fn escapes(s_in: *mut c_char) -> *mut c_char {
    let d = g_strdup(s_in);
    let mut t = d;
    let mut s = s_in;
    let orig = s_in;
    let mut encode: u8 = 0;

    while *s != 0 {
        if encode != 0 {
            match *s as u8 {
                b'n' => {
                    *t = b'\n' as c_char;
                    t = t.add(1);
                }
                b't' => {
                    *t = b'\t' as c_char;
                    t = t.add(1);
                }
                b'r' => {
                    *t = b'\r' as c_char;
                    t = t.add(1);
                }
                _ => {
                    *t = b'\\' as c_char;
                    t = t.add(1);
                    *t = *s;
                    t = t.add(1);
                }
            }
            encode = 0;
        } else if *s == b'\\' as c_char {
            encode = 1;
        } else {
            *t = *s;
            t = t.add(1);
        }
        s = s.add(1);
    }
    *t = b'\0' as c_char;
    g_free(orig as *mut c_void);
    d
}

/// static void format_value(...)
unsafe fn format_value(
    outfile: &mut dyn Write,
    value: *mut c_char,
    length: usize,
    quote_text: c_int,
    col_type: c_int,
    escape_char: *mut c_char,
    quote_char: *mut c_char,
    bin_mode: c_int,
    export_flags: c_int,
    backend_name: *mut c_char,
) {
    if cstr_eq(backend_name, b"sqlite")
        && is_binary_type(col_type)
        && bin_mode == MDB_BINEXPORT_HEXADECIMAL
    {
        let quote_char_binary_sqlite = g_strdup(c"'".as_ptr());
        outfile.write_all(b"X").ok();
        mdb_print_col(
            outfile,
            value,
            quote_text,
            col_type,
            length as c_int,
            quote_char_binary_sqlite,
            escape_char,
            bin_mode | export_flags,
        );
        g_free(quote_char_binary_sqlite as *mut c_void);
    } else if cstr_eq(backend_name, b"mysql")
        && is_binary_type(col_type)
        && bin_mode == MDB_BINEXPORT_HEXADECIMAL
    {
        let quote_char_binary_sqlite = g_strdup(c"".as_ptr());
        outfile.write_all(b"0x").ok();
        mdb_print_col(
            outfile,
            value,
            quote_text,
            col_type,
            length as c_int,
            quote_char_binary_sqlite,
            escape_char,
            bin_mode | export_flags,
        );
        g_free(quote_char_binary_sqlite as *mut c_void);
    } else if cstr_eq(backend_name, b"postgres")
        && is_binary_type(col_type)
        && bin_mode == MDB_BINEXPORT_HEXADECIMAL
    {
        let quote_char_binary_postgres = g_strdup(c"'".as_ptr());
        outfile.write_all(b"decode(").ok();
        mdb_print_col(
            outfile,
            value,
            quote_text,
            col_type,
            length as c_int,
            quote_char_binary_postgres,
            escape_char,
            bin_mode | export_flags,
        );
        outfile.write_all(b", 'hex')").ok();
        g_free(quote_char_binary_postgres as *mut c_void);
    } else {
        mdb_print_col(
            outfile,
            value,
            quote_text,
            col_type,
            length as c_int,
            quote_char,
            escape_char,
            bin_mode | export_flags,
        );
    }
}

/// Allocate a C string (via g_strdup) from a Rust String option; null if None.
unsafe fn opt_to_cstr(opt: &Option<String>) -> *mut c_char {
    match opt {
        Some(s) => {
            let cs = CString::new(s.as_str()).unwrap();
            g_strdup(cs.as_ptr())
        }
        None => std::ptr::null_mut(),
    }
}

/// Write a NUL-terminated C string to a Write sink (no trailing newline).
unsafe fn write_cstr(w: &mut dyn Write, p: *const c_char) {
    if p.is_null() {
        return;
    }
    let bytes = CStr::from_ptr(p).to_bytes();
    w.write_all(bytes).ok();
}

pub fn run(args: Args) -> i32 {
    unsafe {
        let mdb: *mut MdbHandle;
        let table: *mut MdbTableDef;
        let mut col: *mut MdbColumn;
        let bound_values: *mut *mut c_char;
        let bound_lens: *mut c_int;

        // Translate clap-parsed args into the original C-style locals.
        let mut delimiter: *mut c_char = opt_to_cstr(&args.delimiter);
        let mut row_delimiter: *mut c_char = opt_to_cstr(&args.row_delimiter);
        let mut quote_char: *mut c_char = opt_to_cstr(&args.quote);
        let mut escape_char: *mut c_char = opt_to_cstr(&args.escape);
        // header_row defaults to 1; --no-header (REVERSE flag) clears it.
        let mut header_row: c_int = !args.no_header as c_int;
        // quote_text defaults to 1; --no-quote (REVERSE flag) clears it.
        let quote_text: c_int = !args.no_quote as c_int;
        let boolean_words: c_int = args.boolean_words as c_int;
        let batch_size: c_int = args.batch_size;
        let escape_cr_lf: c_int = args.escape_invisible as c_int;
        let insert_dialect: *mut c_char = opt_to_cstr(&args.insert);
        let shortdate_fmt: *mut c_char = opt_to_cstr(&args.date_format);
        let date_fmt: *mut c_char = opt_to_cstr(&args.datetime_format);
        let namespace: *mut c_char = opt_to_cstr(&args.namespace);
        let str_bin_mode: *mut c_char = opt_to_cstr(&args.bin);
        let mut null_text: *mut c_char = opt_to_cstr(&args.null);
        let mut export_flags: c_int = 0;
        let bin_mode: c_int;
        let mut value: *mut c_char;
        let mut length: usize;
        let table_name: *mut c_char;

        // Positionals: argv[1] = database, argv[2] = table.
        let db_path = CString::new(args.database.as_str()).unwrap();
        let table_arg = CString::new(args.table.as_str()).unwrap();

        // We standardize on UTF-8 (no setlocale calls).
        let mut error: *mut GError = std::ptr::null_mut();
        table_name = g_locale_to_utf8(
            table_arg.as_ptr() as *mut c_char,
            usize::MAX,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut error,
        );
        if table_name.is_null() {
            let msg = CStr::from_ptr((*error).message).to_string_lossy();
            eprintln!("argument parsing failed: {}", msg);
            return 1;
        }

        /* Process options */
        if !quote_char.is_null() {
            quote_char = escapes(quote_char);
        } else if cstr_eq(insert_dialect, b"postgres") {
            quote_char = g_strdup(c"'".as_ptr());
        } else {
            quote_char = g_strdup(c"\"".as_ptr());
        }

        if !delimiter.is_null() {
            delimiter = escapes(delimiter);
        } else {
            delimiter = g_strdup(c",".as_ptr());
        }

        if !row_delimiter.is_null() {
            row_delimiter = escapes(row_delimiter);
        } else {
            row_delimiter = g_strdup(c"\n".as_ptr());
        }

        if !escape_char.is_null() {
            escape_char = escapes(escape_char);
        }

        if !insert_dialect.is_null() {
            header_row = 0;
        }

        if !null_text.is_null() {
            null_text = escapes(null_text);
        } else {
            null_text = g_strdup(c"".as_ptr());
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

        /* Open file */
        mdb = mdb_open(db_path.as_ptr() as *mut c_char, MdbFileFlags::MDB_NOFLAGS);
        if mdb.is_null() {
            return 1;
        }

        if !date_fmt.is_null() {
            mdb_set_date_fmt(mdb, date_fmt);
        }

        if !shortdate_fmt.is_null() {
            mdb_set_shortdate_fmt(mdb, shortdate_fmt);
        }

        if boolean_words != 0 {
            mdb_set_boolean_fmt_words(mdb);
        }

        mdb_set_bind_size(mdb, EXPORT_BIND_SIZE);

        if !insert_dialect.is_null() {
            if mdb_set_default_backend(mdb, insert_dialect) == 0 {
                eprintln!("Invalid backend type");
                return 1;
            }
        }

        table = mdb_read_table_by_name(mdb, table_name, MDB_TABLE);
        if table.is_null() {
            let name = CStr::from_ptr(table_name).to_string_lossy();
            eprintln!("Error: Table {} does not exist in this database.", name);
            return 1;
        }

        /* read table */
        mdb_read_columns(table);
        mdb_rewind_table(table);

        // Cache fields that are stable across the fetch loop.
        let num_cols = (*table).num_cols;
        let columns = (*table).columns;

        bound_values =
            g_malloc(num_cols as usize * std::mem::size_of::<*mut c_char>()) as *mut *mut c_char;
        bound_lens = g_malloc(num_cols as usize * std::mem::size_of::<c_int>()) as *mut c_int;
        for _i in 0..num_cols {
            *bound_values.add(_i as usize) = g_malloc0(EXPORT_BIND_SIZE) as *mut c_char;
            let r = mdb_bind_column(
                table,
                _i as c_int + 1,
                *bound_values.add(_i as usize) as *mut c_void,
                bound_lens.add(_i as usize),
            );
            if r == -1 {
                eprintln!("Failed to bind column {}", _i as c_int + 1);
                return 1;
            }
        }

        {
            let stdout = std::io::stdout();
            let mut outfile = stdout.lock();

            if header_row != 0 {
                for _i in 0..num_cols {
                    col = g_ptr_array_index(columns, _i as usize) as *mut MdbColumn;
                    if _i != 0 {
                        write_cstr(&mut outfile, delimiter);
                    }
                    write_cstr(&mut outfile, (*col).name().as_ptr());
                }
                write_cstr(&mut outfile, row_delimiter);
            }

            if (*(*mdb).default_backend).capabilities & MDB_SHEXP_BULK_INSERT as guint32 != 0 {
                let mut counter: c_int = 0;
                while mdb_fetch_row(table) != 0 {
                    if counter % batch_size == 0 {
                        counter = 0;
                        let mut quoted_name: *mut c_char;
                        quoted_name = ((*(*mdb).default_backend).quote_schema_name.unwrap())(
                            namespace, table_name,
                        );
                        quoted_name = mdb_normalise_and_replace(mdb, &mut quoted_name);
                        outfile.write_all(b"INSERT INTO ").ok();
                        write_cstr(&mut outfile, quoted_name);
                        outfile.write_all(b" (").ok();
                        g_free(quoted_name as *mut c_void);
                        for _i in 0..num_cols {
                            if _i > 0 {
                                outfile.write_all(b", ").ok();
                            }
                            col = g_ptr_array_index(columns, _i as usize) as *mut MdbColumn;
                            quoted_name = ((*(*mdb).default_backend).quote_schema_name.unwrap())(
                                std::ptr::null(),
                                (*col).name().as_ptr(),
                            );
                            quoted_name = mdb_normalise_and_replace(mdb, &mut quoted_name);
                            write_cstr(&mut outfile, quoted_name);
                            g_free(quoted_name as *mut c_void);
                        }
                        outfile.write_all(b") VALUES ").ok();
                    } else {
                        outfile.write_all(b", ").ok();
                    }
                    outfile.write_all(b"(").ok();
                    for _i in 0..num_cols {
                        if _i > 0 {
                            write_cstr(&mut outfile, delimiter);
                        }
                        col = g_ptr_array_index(columns, _i as usize) as *mut MdbColumn;
                        let col_type = (*col).col_type;
                        if *bound_lens.add(_i as usize) == 0 {
                            if !insert_dialect.is_null() {
                                outfile.write_all(b"NULL").ok();
                            } else {
                                write_cstr(&mut outfile, null_text);
                            }
                        } else {
                            if col_type == MDB_OLE {
                                length = 0;
                                value = mdb_ole_read_full(mdb, col, &mut length) as *mut c_char;
                            } else {
                                value = *bound_values.add(_i as usize);
                                length = *bound_lens.add(_i as usize) as usize;
                            }
                            format_value(
                                &mut outfile,
                                value,
                                length,
                                quote_text,
                                col_type,
                                escape_char,
                                quote_char,
                                bin_mode,
                                export_flags,
                                (*mdb).backend_name,
                            );
                            if col_type == MDB_OLE {
                                g_free(value as *mut c_void);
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
                while mdb_fetch_row(table) != 0 {
                    if !insert_dialect.is_null() {
                        let mut quoted_name: *mut c_char;
                        quoted_name = ((*(*mdb).default_backend).quote_schema_name.unwrap())(
                            namespace, table_name,
                        );
                        quoted_name = mdb_normalise_and_replace(mdb, &mut quoted_name);
                        outfile.write_all(b"INSERT INTO ").ok();
                        write_cstr(&mut outfile, quoted_name);
                        outfile.write_all(b" (").ok();
                        g_free(quoted_name as *mut c_void);
                        for _i in 0..num_cols {
                            if _i > 0 {
                                outfile.write_all(b", ").ok();
                            }
                            col = g_ptr_array_index(columns, _i as usize) as *mut MdbColumn;
                            quoted_name = ((*(*mdb).default_backend).quote_schema_name.unwrap())(
                                std::ptr::null(),
                                (*col).name().as_ptr(),
                            );
                            quoted_name = mdb_normalise_and_replace(mdb, &mut quoted_name);
                            write_cstr(&mut outfile, quoted_name);
                            g_free(quoted_name as *mut c_void);
                        }
                        outfile.write_all(b") VALUES (").ok();
                    }

                    for _i in 0..num_cols {
                        if _i > 0 {
                            write_cstr(&mut outfile, delimiter);
                        }
                        col = g_ptr_array_index(columns, _i as usize) as *mut MdbColumn;
                        let col_type = (*col).col_type;
                        if *bound_lens.add(_i as usize) == 0 {
                            if !insert_dialect.is_null() {
                                outfile.write_all(b"NULL").ok();
                            } else {
                                write_cstr(&mut outfile, null_text);
                            }
                        } else {
                            if col_type == MDB_OLE {
                                length = 0;
                                value = mdb_ole_read_full(mdb, col, &mut length) as *mut c_char;
                            } else {
                                value = *bound_values.add(_i as usize);
                                length = *bound_lens.add(_i as usize) as usize;
                            }
                            format_value(
                                &mut outfile,
                                value,
                                length,
                                quote_text,
                                col_type,
                                escape_char,
                                quote_char,
                                bin_mode,
                                export_flags,
                                (*mdb).backend_name,
                            );
                            if col_type == MDB_OLE {
                                g_free(value as *mut c_void);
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

        /* free the memory used to bind */
        for _i in 0..num_cols {
            g_free(*bound_values.add(_i as usize) as *mut c_void);
        }
        g_free(bound_values as *mut c_void);
        g_free(bound_lens as *mut c_void);
        mdb_free_tabledef(table);

        mdb_close(mdb);

        g_free(quote_char as *mut c_void);
        g_free(delimiter as *mut c_void);
        g_free(row_delimiter as *mut c_void);
        g_free(insert_dialect as *mut c_void);
        g_free(date_fmt as *mut c_void);
        g_free(escape_char as *mut c_void);
        g_free(namespace as *mut c_void);
        g_free(str_bin_mode as *mut c_void);
        g_free(table_name as *mut c_void);
        g_free(null_text as *mut c_void);
        g_free(shortdate_fmt as *mut c_void);
        0
    }
}
