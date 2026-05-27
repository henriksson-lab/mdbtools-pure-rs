//! `import` subcommand — port of `mdb-import` (mdbtools/src/util/mdb-import.c).
//!
//! Imports a delimited file into an existing table. Opens the database WRITABLE.

use std::ffi::CString;
use std::os::raw::{c_char, c_int, c_void};

use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::data::*;
use crate::libmdb::table::*;
use crate::libmdb::file::*;
use crate::libmdb::index::*;
use crate::libmdb::write::*;

const MAX_ROW_SIZE: usize = 4096;

/// MDB_FULL_VERSION "@PACKAGE@ v@VERSION@"
const MDB_FULL_VERSION: &[u8] = b"mdbtools v1.0.1\0";

unsafe fn g_malloc(size: usize) -> *mut c_void {
    libc::malloc(size)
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

pub fn run(args: Args) -> i32 {
    unsafe {
        let mut i: c_int;
        let row: c_int;
        let mdb: *mut MdbHandle;
        let table: *mut MdbTableDef;
        let fields: *mut MdbField;
        let mut line: [c_char; MAX_ROW_SIZE] = [0; MAX_ROW_SIZE];
        let mut num_fields: c_int;
        /* doesn't handle tables > 256 columns.  Can that happen? */
        let r#in: *mut libc_FILE;
        let header_rows: c_int = args.header;

        // -d delimiter; default "," (matches C g_strdup(",")).
        let delimiter_cs = CString::new(args.delimiter.as_deref().unwrap_or(",")).unwrap();
        let delimiter: *mut c_char = delimiter_cs.as_ptr() as *mut c_char;

        // Reconstruct C-style argv so the original argc-based logic is faithful.
        let mut argv_strings: Vec<CString> = vec![CString::new("mdb-import").unwrap()];
        for a in &args.rest {
            argv_strings.push(CString::new(a.as_str()).unwrap());
        }
        let mut argv_vec: Vec<*mut c_char> = argv_strings.iter().map(|a| a.as_ptr() as *mut c_char).collect();
        argv_vec.push(std::ptr::null_mut());
        let argc: c_int = argv_strings.len() as c_int;
        let argv: *mut *mut c_char = argv_vec.as_mut_ptr();

        if args.version {
            if argc > 1 {
                libc::fputs(c"Usage:\n  mdbtools import [OPTION...] <mdbfile> <table> <csvfile> - import data into MDB file\n".as_ptr(), stderr_file());
            }
            libc::fprintf(stdout_file(), c"%s\n".as_ptr(), MDB_FULL_VERSION.as_ptr() as *const c_char);
            return (argc > 1) as i32;
        }

        if argc != 4 {
            libc::fputs(c"Wrong number of arguments.\n\n".as_ptr(), stderr_file());
            libc::fputs(c"Usage:\n  mdbtools import [OPTION...] <mdbfile> <table> <csvfile> - import data into MDB file\n".as_ptr(), stderr_file());
            return 1;
        }

        mdb = mdb_open(*argv.add(1), MdbFileFlags::MDB_WRITABLE);
        if mdb.is_null() {
            return 1;
        }

        table = mdb_read_table_by_name(mdb, *argv.add(2), MDB_TABLE);
        if table.is_null() {
            libc::fprintf(stderr_file(), c"Table %s not found in database\n".as_ptr(), *argv.add(2));
            return 1;
        }
        mdb_read_columns(table);
        mdb_read_indices(table);
        mdb_rewind_table(table);

        /*
         * open the CSV file and read any header rows
         */
        r#in = libc::fopen(*argv.add(3), c"r".as_ptr());
        if r#in.is_null() {
            libc::fprintf(stderr_file(), c"Can not open file %s\n".as_ptr(), *argv.add(3));
            return 1;
        }
        i = 0;
        while i < header_rows {
            if libc::fgets(line.as_mut_ptr(), std::mem::size_of_val(&line) as c_int, r#in).is_null() {
                libc::fprintf(stderr_file(), c"Error while reading header column #%d. Check -H parameter.\n".as_ptr(), i);
                return 1;
            }
            i += 1;
        }

        row = 1;
        fields = libc::calloc((*table).num_cols as usize, std::mem::size_of::<MdbField>()) as *mut MdbField;
        while !libc::fgets(line.as_mut_ptr(), std::mem::size_of_val(&line) as c_int, r#in).is_null() {
            num_fields = prep_row(table, line.as_mut_ptr(), fields, delimiter);
            if num_fields == 0 {
                libc::fprintf(stderr_file(), c"Aborting import at row %d\n".as_ptr(), row);
                return 1;
            }
            /*
             * all the prep work is done, let's add the row
             */
            mdb_insert_row(table, num_fields, fields);
        }

        mdb_free_tabledef(table);
        libc::fclose(r#in);
        mdb_close(mdb);

        g_free(fields as *mut c_void);
        let _ = delimiter; // backing storage owned by delimiter_cs

        0
    }
}

/// void free_values(MdbField *fields, int num_fields)
unsafe fn free_values(fields: *mut MdbField, num_fields: c_int) {
    for i in 0..num_fields {
        if (*fields.add(i as usize)).is_null == 0 {
            g_free((*fields.add(i as usize)).value);
        }
    }
}

/// int convert_field(MdbColumn *col, char *s, MdbField *field)
unsafe fn convert_field(col: *mut MdbColumn, s: *mut c_char, field: *mut MdbField) -> c_int {
    let mut c: *mut c_char = std::ptr::null_mut();
    let mut any: MdbAny = std::mem::zeroed();

    (*field).colnum = (*col).col_num;
    (*field).is_fixed = (*col).is_fixed;
    match (*col).col_type {
        MDB_TEXT => {
            (*field).value = g_strdup(s) as *mut c_void;
            (*field).siz = libc::strlen(s) as c_int;
        }
        MDB_BYTE => {
            any.i = libc::strtol(s, &mut c, 16) as c_int;
            if *c != 0 { return 1; }
            (*field).siz = mdb_col_fixed_size(col);
            (*field).value = g_malloc((*field).siz as usize);
            *((*field).value as *mut std::os::raw::c_uchar) = any.i as std::os::raw::c_uchar;
        }
        MDB_INT => {
            any.i = libc::strtol(s, &mut c, 16) as c_int;
            if *c != 0 { return 1; }
            (*field).siz = mdb_col_fixed_size(col);
            (*field).value = g_malloc((*field).siz as usize);
            mdb_put_int16((*field).value, 0, any.i as guint32);
        }
        MDB_LONGINT => {
            any.i = libc::strtol(s, &mut c, 16) as c_int;
            if *c != 0 { return 1; }
            (*field).siz = mdb_col_fixed_size(col);
            (*field).value = g_malloc((*field).siz as usize);
            mdb_put_int32((*field).value, 0, any.i as guint32);
        }
        MDB_BOOL => {
            if *s == b'1' as c_char {
                (*field).is_null = 1;
            } else if *s == b'0' as c_char {
                (*field).is_null = 0;
            } else {
                libc::fprintf(stderr_file(), c"%c is not a valid value for type BOOLEAN\n".as_ptr(), *s as c_int);
                return 1;
            }
        }
        _ => {
            libc::fprintf(stderr_file(), c"Conversion of type %02x not supported yet.\n".as_ptr(), (*col).col_type);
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
    i = 0;
    loop {
        let s = *sarray.add(i as usize);
        if s.is_null() {
            break;
        }
        if libc::strlen(s) == 0 {
            i += 1;
            continue;
        }
        if i >= (*table).num_cols {
            libc::fprintf(stderr_file(), c"Number of columns in file exceeds number in table.\n".as_ptr());
            g_strfreev(sarray);
            return 0;
        }
        if *s.add(0) == b'"' as c_char && *s.add(libc::strlen(s) - 1) == b'"' as c_char {
            *s.add(libc::strlen(s) - 1) = b'\0' as c_char;
            libc::memmove(s.add(1) as *mut c_void, s as *const c_void, libc::strlen(s));
        }
        libc::printf(c"field = %s\n".as_ptr(), s);
        let col = g_ptr_array_index((*table).columns, i as usize) as *mut MdbColumn;
        if convert_field(col, s, fields.add(i as usize)) != 0 {
            libc::fprintf(stderr_file(), c"Format error in column %d\n".as_ptr(), i as c_int + 1);
            g_strfreev(sarray);
            return 0;
        }
        i += 1;
    }
    g_strfreev(sarray);

    /*
     * verify number of columns in table against number in row
     */
    if i < (*table).num_cols {
        libc::fprintf(stderr_file(), c"Row has %d columns, but table has %d\n".as_ptr(), i as c_int, (*table).num_cols);
        free_values(fields, i as c_int);
        return 0;
    }
    (i - 1) as c_int
}
