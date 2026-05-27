//! `json` subcommand (mdb-json) — ported from mdbtools/src/util/mdb-json.c
//!
//! Flag mapping (clap long/short mirror the original GOptionEntry table):
//!   -D/--date-format, -T/--datetime-format, -U/--no-unprintable,
//!   positionals <database> <table>.
//!
//! The original `--version` (long only) is handled by the unified binary's
//! propagated `--version`. clap's auto `-h`/`--help` does not conflict with any
//! real flag here.

use std::ffi::CString;
use std::os::raw::{c_char, c_int, c_void};

use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::data::*;
use crate::libmdb::table::*;
use crate::libmdb::file::*;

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
fn is_quote_type(x: c_int) -> bool {
    x == MDB_TEXT || x == MDB_OLE || x == MDB_MEMO || x == MDB_DATETIME || x == MDB_BINARY || x == MDB_REPID
}
/// #define is_binary_type(x) (x==MDB_OLE || x==MDB_BINARY || x==MDB_REPID)
#[inline]
fn is_binary_type(x: c_int) -> bool {
    x == MDB_OLE || x == MDB_BINARY || x == MDB_REPID
}

unsafe fn g_malloc(size: usize) -> *mut c_void {
    libc::malloc(size)
}
unsafe fn g_malloc0(size: usize) -> *mut c_void {
    libc::calloc(1, size)
}
unsafe fn g_free(ptr: *mut c_void) {
    libc::free(ptr)
}

#[inline]
unsafe fn stdout_file() -> *mut libc_FILE {
    extern "C" {
        static mut stdout: *mut libc::FILE;
    }
    stdout
}
#[inline]
unsafe fn stderr_file() -> *mut libc_FILE {
    extern "C" {
        static mut stderr: *mut libc::FILE;
    }
    stderr
}

/// base64.h: static int base64encode(const void* data_buf, size_t dataLength, char* result, size_t resultSize)
unsafe fn base64encode(data_buf: *const c_void, data_length: usize, result: *mut c_char, result_size: usize) -> c_int {
    const BASE64CHARS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let data = data_buf as *const u8;
    let mut result_index: usize = 0;
    let mut x: usize;
    let mut n: u32;
    let mut pad_count = data_length % 3;

    x = 0;
    while x < data_length {
        n = (*data.add(x) as u32) << 16;

        if (x + 1) < data_length {
            n += (*data.add(x + 1) as u32) << 8;
        }
        if (x + 2) < data_length {
            n += *data.add(x + 2) as u32;
        }

        let n0 = ((n >> 18) & 63) as u8;
        let n1 = ((n >> 12) & 63) as u8;
        let n2 = ((n >> 6) & 63) as u8;
        let n3 = (n & 63) as u8;

        if result_index >= result_size { return 1; }
        *result.add(result_index) = BASE64CHARS[n0 as usize] as c_char; result_index += 1;
        if result_index >= result_size { return 1; }
        *result.add(result_index) = BASE64CHARS[n1 as usize] as c_char; result_index += 1;

        if (x + 1) < data_length {
            if result_index >= result_size { return 1; }
            *result.add(result_index) = BASE64CHARS[n2 as usize] as c_char; result_index += 1;
        }
        if (x + 2) < data_length {
            if result_index >= result_size { return 1; }
            *result.add(result_index) = BASE64CHARS[n3 as usize] as c_char; result_index += 1;
        }
        x += 3;
    }

    if pad_count > 0 {
        while pad_count < 3 {
            if result_index >= result_size { return 1; }
            *result.add(result_index) = b'=' as c_char; result_index += 1;
            pad_count += 1;
        }
    }
    if result_index >= result_size { return 1; }
    *result.add(result_index) = 0;
    0
}

/// static char *quote_char = "\"";
static mut quote_char: *const c_char = c"\"".as_ptr();
/// static char *escape_char = "\\";
static mut escape_char: *const c_char = c"\\".as_ptr();
/// static char *separator_char = ":";
static mut separator_char: *const c_char = c":".as_ptr();
/// static char *row_start = "{";
static mut row_start: *const c_char = c"{".as_ptr();
/// static char *row_end = "}\n";
static mut row_end: *const c_char = c"}\n".as_ptr();
/// static char *delimiter = ",";
static mut delimiter: *const c_char = c",".as_ptr();
/// static size_t quote_len = 1;
static mut quote_len: usize = 1;
/// static size_t orig_escape_len = 1;
static mut orig_escape_len: usize = 1;
/// static int drop_nonascii = 0;
static mut drop_nonascii: c_int = 0;

/// static void print_quoted_value(FILE *outfile, char* value, int bin_len)
unsafe fn print_quoted_value(outfile: *mut libc_FILE, mut value: *mut c_char, mut bin_len: c_int) {
    libc::fputs(quote_char, outfile);
    let is_binary = bin_len != -1;
    loop {
        if is_binary {
            let cur = bin_len;
            bin_len -= 1;
            if cur == 0 {
                break;
            }
        } else {
            if *value == 0 {
                break;
            }
        }

        if quote_len != 0 && libc::strncmp(value, quote_char, quote_len) == 0 {
            libc::fprintf(outfile, c"%s%s".as_ptr(), escape_char, quote_char);
            value = value.add(quote_len);
        } else if orig_escape_len != 0 && libc::strncmp(value, escape_char, orig_escape_len) == 0 {
            libc::fprintf(outfile, c"%s%s".as_ptr(), escape_char, escape_char);
            value = value.add(orig_escape_len);
        } else if (*value as u8) < 0x20 {
            if drop_nonascii != 0 {
                libc::fputc(b' ' as c_int, outfile);
                value = value.add(1);
            } else {
                libc::fprintf(outfile, c"\\u00%02x".as_ptr(), *(value as *const u8) as c_int);
                value = value.add(1);
            }
        } else {
            libc::fputc(*value as c_int, outfile);
            value = value.add(1);
        }
    }
    libc::fputs(quote_char, outfile);
}

/// static void print_binary_value(FILE *outfile, char const * value, int bin_len)
unsafe fn print_binary_value(outfile: *mut libc_FILE, value: *const c_char, bin_len: c_int) {
    libc::fputs(c"{\"$binary\": \"".as_ptr(), outfile);
    let base64_buf_len: usize = (bin_len as usize / 3 + 1) * 4 + 1;
    let base64_buf = g_malloc(base64_buf_len) as *mut c_char;
    if base64encode(value as *const c_void, bin_len as usize, base64_buf, base64_buf_len) != 0 {
        libc::fprintf(stderr_file(), c"Error: Base64 serialization failed.\n".as_ptr());
    }
    libc::fputs(base64_buf, outfile);
    g_free(base64_buf as *mut c_void);
    libc::fputs(c"\", \"$type\": \"00\"}".as_ptr(), outfile);
}

/// static void print_col(FILE *outfile, char* col_name, gchar *col_val, int col_type, int bin_len)
unsafe fn print_col(
    outfile: *mut libc_FILE,
    col_name: *mut c_char,
    col_val: *mut gchar,
    col_type: c_int,
    mut bin_len: c_int,
) {
    print_quoted_value(outfile, col_name, -1);
    libc::fputs(separator_char, outfile);
    if is_quote_type(col_type) {
        if is_binary_type(col_type) {
            print_binary_value(outfile, col_val, bin_len);
            bin_len = -1;
            let _ = bin_len;
        } else {
            print_quoted_value(outfile, col_val, bin_len);
        }
    } else {
        libc::fputs(col_val, outfile);
    }
}

pub fn run(args: Args) -> i32 {
    unsafe {
        let mut i: u32;
        let mdb: *mut MdbHandle;
        let table: *mut MdbTableDef;
        let mut col: *mut MdbColumn;
        let bound_values: *mut *mut c_char;
        let bound_lens: *mut c_int;
        let outfile: *mut libc_FILE = stdout_file();

        let date_fmt: *mut c_char = match &args.datetime_format {
            Some(s) => g_strdup(CString::new(s.as_str()).unwrap().as_ptr()),
            None => std::ptr::null_mut(),
        };
        let shortdate_fmt: *mut c_char = match &args.date_format {
            Some(s) => g_strdup(CString::new(s.as_str()).unwrap().as_ptr()),
            None => std::ptr::null_mut(),
        };
        let mut value: *mut c_char;
        let mut length: usize;
        let table_name: *mut c_char;

        // --no-unprintable sets the module-level drop_nonascii flag.
        drop_nonascii = if args.no_unprintable { 1 } else { 0 };

        let db_path = CString::new(args.database.as_str()).unwrap();
        let table_arg = CString::new(args.table.as_str()).unwrap();

        let locale = libc::setlocale(libc::LC_CTYPE, c"".as_ptr());
        let mut error: *mut GError = std::ptr::null_mut();
        table_name = g_locale_to_utf8(table_arg.as_ptr() as *mut c_char, usize::MAX, std::ptr::null_mut(), std::ptr::null_mut(), &mut error);
        if table_name.is_null() {
            libc::fprintf(stderr_file(), c"argument parsing failed: %s\n".as_ptr(), (*error).message);
            return 1;
        }
        libc::setlocale(libc::LC_CTYPE, locale);

        mdb = mdb_open(db_path.as_ptr() as *mut c_char, MdbFileFlags::MDB_NOFLAGS);
        if mdb.is_null() {
            g_free(table_name as *mut c_void);
            return 1;
        }

        if !date_fmt.is_null() {
            mdb_set_date_fmt(mdb, date_fmt);
        }
        if !shortdate_fmt.is_null() {
            mdb_set_shortdate_fmt(mdb, shortdate_fmt);
        }

        mdb_set_bind_size(mdb, EXPORT_BIND_SIZE);

        table = mdb_read_table_by_name(mdb, table_name, MDB_TABLE);
        if table.is_null() {
            libc::fprintf(stderr_file(), c"Error: Table %s does not exist in this database.\n".as_ptr(), table_name);
            mdb_close(mdb);
            return 1;
        }

        /* read table */
        mdb_read_columns(table);
        mdb_rewind_table(table);

        bound_values = g_malloc((*table).num_cols as usize * std::mem::size_of::<*mut c_char>()) as *mut *mut c_char;
        bound_lens = g_malloc((*table).num_cols as usize * std::mem::size_of::<c_int>()) as *mut c_int;
        i = 0;
        while i < (*table).num_cols {
            *bound_values.add(i as usize) = g_malloc0(EXPORT_BIND_SIZE) as *mut c_char;
            let ret = mdb_bind_column(table, i as c_int + 1, *bound_values.add(i as usize) as *mut c_void, bound_lens.add(i as usize));
            if ret == -1 {
                libc::fprintf(stderr_file(), c"Failed to bind column %d\n".as_ptr(), i as c_int + 1);
                mdb_close(mdb);
                return 1;
            }
            i += 1;
        }

        while mdb_fetch_row(table) != 0 {
            libc::fputs(row_start, outfile);
            let mut add_delimiter: c_int = 0;
            i = 0;
            while i < (*table).num_cols {
                col = g_ptr_array_index((*table).columns, i as usize) as *mut MdbColumn;
                if *bound_lens.add(i as usize) != 0 {
                    if add_delimiter != 0 {
                        libc::fputs(delimiter, outfile);
                        add_delimiter = 0;
                    }

                    if (*col).col_type == MDB_OLE {
                        length = 0;
                        value = mdb_ole_read_full(mdb, col, &mut length) as *mut c_char;
                    } else {
                        value = *bound_values.add(i as usize);
                        length = *bound_lens.add(i as usize) as usize;
                    }
                    print_col(outfile, (*col).name.as_mut_ptr(), value, (*col).col_type, length as c_int);
                    add_delimiter = 1;
                    if (*col).col_type == MDB_OLE {
                        libc::free(value as *mut c_void);
                    }
                }
                i += 1;
            }
            libc::fputs(row_end, outfile);
        }

        /* free the memory used to bind */
        i = 0;
        while i < (*table).num_cols {
            g_free(*bound_values.add(i as usize) as *mut c_void);
            i += 1;
        }
        g_free(bound_values as *mut c_void);
        g_free(bound_lens as *mut c_void);
        mdb_free_tabledef(table);
        g_free(table_name as *mut c_void);
        g_free(date_fmt as *mut c_void);
        g_free(shortdate_fmt as *mut c_void);

        mdb_close(mdb);
        0
    }
}
