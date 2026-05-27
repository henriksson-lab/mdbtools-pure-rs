//! `sql` subcommand — port of `mdb-sql` (mdbtools/src/util/mdb-sql.c).
//!
//! Interactive SQL shell / batch SQL runner. Reads SQL from stdin (or a file
//! via `-i`), executing on a line equal to `go` or on a `;` terminator.

use std::ffi::CString;
use std::os::raw::{c_char, c_int, c_ulong, c_void};

use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::stats::*;
use crate::sql::mdbsql::*;

/// MDB_FULL_VERSION "@PACKAGE@ v@VERSION@"
const MDB_FULL_VERSION: &[u8] = b"mdbtools v1.0.1\0";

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
#[inline]
unsafe fn stdin_file() -> *mut libc_FILE {
    extern "C" {
        static mut stdin: *mut libc::FILE;
    }
    stdin
}

/// int headers = 1;
static mut HEADERS: c_int = 1;
/// int footers = 1;
static mut FOOTERS: c_int = 1;
/// int pretty_print = 1;
static mut PRETTY_PRINT: c_int = 1;
/// int showplan = 0;
static mut SHOWPLAN: c_int = 0;
/// int noexec = 0;
static mut NOEXEC: c_int = 0;

/// `mdb-sql [options] [<file>]`
///
/// Original GOption flags (mdb-sql.c):
///   -d/--delim <char>, -P/--no-pretty-print, -H/--no-header,
///   -F/--no-footer, -i/--input <file>, -o/--output <file>, --version
#[derive(clap::Args, Debug)]
#[command(
    about = "Run SQL",
    // mdb-sql.c's --version is a plain long-only flag (not clap's auto -V);
    // disable clap's auto --version so the manual `version` flag matches.
    disable_version_flag = true
)]
pub struct Args {
    /// Use this delimiter.
    #[arg(short = 'd', long = "delim", value_name = "char")]
    delim: Option<String>,

    /// Don't pretty print
    #[arg(short = 'P', long = "no-pretty-print")]
    no_pretty_print: bool,

    /// Don't print header
    #[arg(short = 'H', long = "no-header")]
    no_header: bool,

    /// Don't print footer
    #[arg(short = 'F', long = "no-footer")]
    no_footer: bool,

    /// Read SQL from specified file
    #[arg(short = 'i', long = "input", value_name = "file")]
    input: Option<String>,

    /// Write result to specified file
    #[arg(short = 'o', long = "output", value_name = "file")]
    output: Option<String>,

    /// Show mdbtools version and exit
    #[arg(long = "version")]
    version: bool,

    /// Database file (optional)
    #[arg(value_name = "file")]
    file: Option<String>,
}

/// char *readline(char *prompt)
unsafe fn readline(prompt: *mut c_char) -> *mut c_char {
    let mut line: [c_char; 1000] = [0; 1000];
    let mut i: c_int;

    libc::fputs(prompt, stdout_file());
    if libc::fgets(line.as_mut_ptr(), std::mem::size_of_val(&line) as c_int, stdin_file()).is_null() {
        return std::ptr::null_mut();
    }
    i = libc::strlen(line.as_ptr()) as c_int;
    while i > 0 {
        if line[i as usize] == b'\n' as c_char {
            line[i as usize] = b'\0' as c_char;
            break;
        }
        i -= 1;
    }

    g_strdup(line.as_ptr())
}

/// static int strlen_utf(const char *s)
unsafe fn strlen_utf(mut s: *const c_char) -> c_int {
    let mut len = 0;
    while *s != 0 {
        if (*s as u8 & 0xc0) != 0x80 {
            len += 1;
        }
        s = s.add(1);
    }
    len
}

/// void do_set_cmd(MdbSQL *sql, char *s)
unsafe fn do_set_cmd(sql: *mut MdbSQL, s: *mut c_char) {
    let level1: *mut c_char;
    let level2: *mut c_char;
    level1 = libc::strtok(s, c" \t\n".as_ptr());
    if level1.is_null() {
        libc::printf(c"Usage: set [stats|showplan|noexec] [on|off]\n".as_ptr());
        return;
    }
    if libc::strcmp(level1, c"stats".as_ptr()) == 0 {
        level2 = libc::strtok(std::ptr::null_mut(), c" \t".as_ptr());
        if level2.is_null() {
            libc::printf(c"Usage: set stats [on|off]\n".as_ptr());
            return;
        }
        if libc::strcmp(level2, c"on".as_ptr()) == 0 {
            mdb_stats_on((*sql).mdb);
        } else if libc::strcmp(level2, c"off".as_ptr()) == 0 {
            mdb_stats_off((*sql).mdb);
            mdb_dump_stats((*sql).mdb);
        } else {
            libc::printf(c"Unknown stats option %s\n".as_ptr(), level2);
            libc::printf(c"Usage: set stats [on|off]\n".as_ptr());
        }
    } else if libc::strcmp(level1, c"showplan".as_ptr()) == 0 {
        level2 = libc::strtok(std::ptr::null_mut(), c" \t".as_ptr());
        if level2.is_null() {
            libc::printf(c"Usage: set showplan [on|off]\n".as_ptr());
            return;
        }
        if libc::strcmp(level2, c"on".as_ptr()) == 0 {
            SHOWPLAN = 1;
        } else if libc::strcmp(level2, c"off".as_ptr()) == 0 {
            SHOWPLAN = 0;
        } else {
            libc::printf(c"Unknown showplan option %s\n".as_ptr(), level2);
            libc::printf(c"Usage: set showplan [on|off]\n".as_ptr());
        }
    } else if libc::strcmp(level1, c"noexec".as_ptr()) == 0 {
        level2 = libc::strtok(std::ptr::null_mut(), c" \t".as_ptr());
        if level2.is_null() {
            libc::printf(c"Usage: set noexec [on|off]\n".as_ptr());
            return;
        }
        if libc::strcmp(level2, c"on".as_ptr()) == 0 {
            NOEXEC = 1;
        } else if libc::strcmp(level2, c"off".as_ptr()) == 0 {
            NOEXEC = 0;
        } else {
            libc::printf(c"Unknown noexec option %s\n".as_ptr(), level2);
            libc::printf(c"Usage: set noexec [on|off]\n".as_ptr());
        }
    } else {
        libc::printf(c"Unknown set command %s\n".as_ptr(), level1);
        libc::printf(c"Usage: set [stats|showplan|noexec] [on|off]\n".as_ptr());
    }
}

/// void run_query(FILE *out, MdbSQL *sql, char *mybuf, char *delimiter)
unsafe fn run_query(
    out: *mut libc_FILE,
    sql: *mut MdbSQL,
    mybuf: *mut c_char,
    delimiter: *mut c_char,
) {
    let table: *mut MdbTableDef;

    mdb_sql_run_query(sql, mybuf);
    if mdb_sql_has_error(sql) == 0 {
        if SHOWPLAN != 0 {
            table = (*sql).cur_table;
            if !(*table).sarg_tree.is_null() {
                mdb_sql_dump_node((*table).sarg_tree, 0);
            }
            if (*(*sql).cur_table).strategy == MdbStrategy::MDB_TABLE_SCAN {
                libc::printf(c"Table scanning %s\n".as_ptr(), (*table).name.as_ptr());
            } else {
                libc::printf(c"Index scanning %s using %s\n".as_ptr(), (*table).name.as_ptr(), (*(*table).scan_idx).name.as_ptr());
            }
        }
        /* If noexec != on, dump results */
        if NOEXEC == 0 {
            if PRETTY_PRINT != 0 {
                dump_results_pp(out, sql);
            } else {
                dump_results(out, sql, delimiter);
            }
        }
        mdb_sql_reset(sql);
    }
}

/// void print_value(FILE *out, char *v, int sz, int first)
unsafe fn print_value(out: *mut libc_FILE, v: *mut c_char, sz: c_int, first: c_int) {
    let mut i: c_int;
    let vlen: c_int;

    if first != 0 {
        libc::fputc(b'|' as c_int, out);
    }
    vlen = strlen_utf(v);
    libc::fputs(v, out);
    i = vlen;
    while i < sz {
        libc::fputc(b' ' as c_int, out);
        i += 1;
    }
    libc::fputc(b'|' as c_int, out);
}

/// static void print_break(FILE *out, int sz, int first)
unsafe fn print_break(out: *mut libc_FILE, sz: c_int, first: c_int) {
    let mut i: c_int;
    if first != 0 {
        libc::fputc(b'+' as c_int, out);
    }
    i = 0;
    while i < sz {
        libc::fputc(b'-' as c_int, out);
        i += 1;
    }
    libc::fputc(b'+' as c_int, out);
}

/// void print_rows_retrieved(FILE *out, unsigned long row_count)
unsafe fn print_rows_retrieved(out: *mut libc_FILE, row_count: c_ulong) {
    if row_count == 0 {
        libc::fprintf(out, c"No Rows retrieved\n".as_ptr());
    } else if row_count == 1 {
        libc::fprintf(out, c"1 Row retrieved\n".as_ptr());
    } else {
        libc::fprintf(out, c"%lu Rows retrieved\n".as_ptr(), row_count);
    }
    libc::fflush(out);
}

/// void dump_results(FILE *out, MdbSQL *sql, char *delimiter)
unsafe fn dump_results(out: *mut libc_FILE, sql: *mut MdbSQL, delimiter: *mut c_char) {
    let mut j: u32;
    let mut sqlcol: *mut MdbSQLColumn;

    if HEADERS != 0 {
        j = 0;
        while j < (*sql).num_columns - 1 {
            sqlcol = g_ptr_array_index((*sql).columns, j as usize) as *mut MdbSQLColumn;
            libc::fprintf(out, c"%s%s".as_ptr(), (*sqlcol).name, if !delimiter.is_null() { delimiter } else { c"\t".as_ptr() as *mut c_char });
            j += 1;
        }
        sqlcol = g_ptr_array_index((*sql).columns, ((*sql).num_columns - 1) as usize) as *mut MdbSQLColumn;
        libc::fprintf(out, c"%s".as_ptr(), (*sqlcol).name);
        libc::fprintf(out, c"\n".as_ptr());
        libc::fflush(out);
    }
    while mdb_sql_fetch_row(sql, (*sql).cur_table) != 0 {
        j = 0;
        while j < (*sql).num_columns - 1 {
            sqlcol = g_ptr_array_index((*sql).columns, j as usize) as *mut MdbSQLColumn;
            let _ = sqlcol;
            libc::fprintf(out, c"%s%s".as_ptr(), g_ptr_array_index((*sql).bound_values, j as usize) as *mut c_char, if !delimiter.is_null() { delimiter } else { c"\t".as_ptr() as *mut c_char });
            j += 1;
        }
        sqlcol = g_ptr_array_index((*sql).columns, ((*sql).num_columns - 1) as usize) as *mut MdbSQLColumn;
        let _ = sqlcol;
        libc::fprintf(out, c"%s".as_ptr(), g_ptr_array_index((*sql).bound_values, ((*sql).num_columns - 1) as usize) as *mut c_char);
        libc::fprintf(out, c"\n".as_ptr());
        libc::fflush(out);
    }
    if FOOTERS != 0 {
        print_rows_retrieved(out, (*sql).row_count as c_ulong);
    }
}

/// void dump_results_pp(FILE *out, MdbSQL *sql)
unsafe fn dump_results_pp(out: *mut libc_FILE, sql: *mut MdbSQL) {
    let mut j: u32;
    let mut sqlcol: *mut MdbSQLColumn;

    /* print header */
    if HEADERS != 0 {
        j = 0;
        while j < (*sql).num_columns {
            sqlcol = g_ptr_array_index((*sql).columns, j as usize) as *mut MdbSQLColumn;
            if libc::strlen((*sqlcol).name) > (*sqlcol).disp_size as usize {
                (*sqlcol).disp_size = libc::strlen((*sqlcol).name) as c_int;
            }
            print_break(out, (*sqlcol).disp_size, (j == 0) as c_int);
            j += 1;
        }
        libc::fprintf(out, c"\n".as_ptr());
        libc::fflush(out);
        j = 0;
        while j < (*sql).num_columns {
            sqlcol = g_ptr_array_index((*sql).columns, j as usize) as *mut MdbSQLColumn;
            print_value(out, (*sqlcol).name, (*sqlcol).disp_size, (j == 0) as c_int);
            j += 1;
        }
        libc::fprintf(out, c"\n".as_ptr());
        libc::fflush(out);
    }

    j = 0;
    while j < (*sql).num_columns {
        sqlcol = g_ptr_array_index((*sql).columns, j as usize) as *mut MdbSQLColumn;
        print_break(out, (*sqlcol).disp_size, (j == 0) as c_int);
        j += 1;
    }
    libc::fprintf(out, c"\n".as_ptr());
    libc::fflush(out);

    /* print each row */
    while mdb_sql_fetch_row(sql, (*sql).cur_table) != 0 {
        j = 0;
        while j < (*sql).num_columns {
            sqlcol = g_ptr_array_index((*sql).columns, j as usize) as *mut MdbSQLColumn;
            print_value(out, g_ptr_array_index((*sql).bound_values, j as usize) as *mut c_char, (*sqlcol).disp_size, (j == 0) as c_int);
            j += 1;
        }
        libc::fprintf(out, c"\n".as_ptr());
        libc::fflush(out);
    }

    /* footer */
    j = 0;
    while j < (*sql).num_columns {
        sqlcol = g_ptr_array_index((*sql).columns, j as usize) as *mut MdbSQLColumn;
        print_break(out, (*sqlcol).disp_size, (j == 0) as c_int);
        j += 1;
    }
    libc::fprintf(out, c"\n".as_ptr());
    libc::fflush(out);
    if FOOTERS != 0 {
        print_rows_retrieved(out, (*sql).row_count as c_ulong);
    }
}

/// static char *find_sql_terminator(char *s)
unsafe fn find_sql_terminator(s: *mut c_char) -> *mut c_char {
    let mut sp: *mut c_char;
    let len = libc::strlen(s) as c_int;

    if len == 0 {
        return std::ptr::null_mut();
    }

    sp = s.add((len - 1) as usize);
    while sp > s && libc::isspace(*sp as c_int) != 0 {
        sp = sp.sub(1);
    }

    if *sp == b';' as c_char {
        return sp;
    }

    std::ptr::null_mut()
}

pub fn run(args: Args) -> i32 {
    unsafe {
        // Initialize the REVERSE-flag globals from clap. Each --no-* flag, when
        // present, flips the (default-true) value to 0; the others toggle ints.
        HEADERS = if args.no_header { 0 } else { 1 };
        FOOTERS = if args.no_footer { 0 } else { 1 };
        PRETTY_PRINT = if args.no_pretty_print { 0 } else { 1 };
        SHOWPLAN = 0;
        NOEXEC = 0;

        let mut s: *mut c_char = std::ptr::null_mut();
        let mut prompt: [c_char; 20] = [0; 20];
        let mut line: c_int = 0;
        let mut mybuf: *mut c_char;
        let mut bufsz: usize;
        let sql: *mut MdbSQL;
        let mut r#in: *mut libc_FILE = std::ptr::null_mut();
        let mut out: *mut libc_FILE = std::ptr::null_mut();
        let mut in_from_colon_r: c_int = 0;
        let mut locale: *mut c_char;

        // -d delimiter
        let delimiter_cs = args.delim.as_ref().map(|d| CString::new(d.as_str()).unwrap());
        let delimiter: *mut c_char = match &delimiter_cs {
            Some(cs) => cs.as_ptr() as *mut c_char,
            None => std::ptr::null_mut(),
        };
        // -i input filename
        let filename_in_cs = args.input.as_ref().map(|f| CString::new(f.as_str()).unwrap());
        let filename_in: *mut c_char = match &filename_in_cs {
            Some(cs) => cs.as_ptr() as *mut c_char,
            None => std::ptr::null_mut(),
        };
        // -o output filename
        let filename_out_cs = args.output.as_ref().map(|f| CString::new(f.as_str()).unwrap());
        let filename_out: *mut c_char = match &filename_out_cs {
            Some(cs) => cs.as_ptr() as *mut c_char,
            None => std::ptr::null_mut(),
        };

        // Reconstruct C-style argv so the original argc-based logic is faithful.
        let mut argv_strings: Vec<CString> = vec![CString::new("mdb-sql").unwrap()];
        if let Some(f) = &args.file {
            argv_strings.push(CString::new(f.as_str()).unwrap());
        }
        let mut argv_vec: Vec<*mut c_char> = argv_strings.iter().map(|a| a.as_ptr() as *mut c_char).collect();
        argv_vec.push(std::ptr::null_mut());
        let argc: c_int = argv_strings.len() as c_int;
        let argv: *mut *mut c_char = argv_vec.as_mut_ptr();

        if args.version {
            if argc > 1 {
                libc::fputs(c"Usage:\n  mdbtools sql [OPTION...] <file> - Run SQL\n".as_ptr(), stderr_file());
            }
            libc::fprintf(stdout_file(), c"%s\n".as_ptr(), MDB_FULL_VERSION.as_ptr() as *const c_char);
            return (argc > 1) as i32;
        }

        // argc>2 cannot happen (single optional positional), but keep faithful.
        if argc > 2 {
            libc::fputs(c"Wrong number of arguments.\n\n".as_ptr(), stderr_file());
            libc::fputs(c"Usage:\n  mdbtools sql [OPTION...] <file> - Run SQL\n".as_ptr(), stderr_file());
            return 1;
        }

        /* If input is coming from a pipe */
        if libc::isatty(libc::fileno(stdin_file())) == 0 {
            r#in = stdin_file();
        }
        if !filename_in.is_null() {
            if libc::strcmp(filename_in, c"stdin".as_ptr()) == 0 {
                r#in = stdin_file();
            } else {
                r#in = libc::fopen(filename_in, c"r".as_ptr());
                if r#in.is_null() {
                    libc::fprintf(stderr_file(), c"Unable to open file %s\n".as_ptr(), filename_in);
                    return 1;
                }
            }
        }
        if !filename_out.is_null() {
            out = libc::fopen(filename_out, c"w".as_ptr());
            if out.is_null() {
                libc::fprintf(stderr_file(), c"Unable to open file %s\n".as_ptr(), filename_out);
                return 1;
            }
        }

        libc::setlocale(libc::LC_COLLATE, c"".as_ptr());
        /* initialize the SQL engine */
        sql = mdb_sql_init();
        if argc == 2 {
            mdb_sql_open(sql, *argv.add(1));
        }

        /* give the buffer an initial size */
        bufsz = 4096;
        mybuf = libc::malloc(bufsz) as *mut c_char;
        *mybuf.add(0) = b'\0' as c_char;

        loop {
            line += 1;
            if !s.is_null() {
                libc::free(s as *mut c_void);
                s = std::ptr::null_mut();
            }

            if !r#in.is_null() {
                s = libc::calloc(bufsz, 1) as *mut c_char;
                if libc::fgets(s, bufsz as c_int, r#in).is_null() {
                    // Backwards compatibility with older MDBTools
                    // Files read from the command line had an
                    // implicit "go" at the end
                    if in_from_colon_r == 0 && libc::strlen(mybuf) != 0 {
                        libc::strcpy(s, c"go".as_ptr());
                    } else if in_from_colon_r != 0 {
                        line = 0;
                        libc::fclose(r#in);
                        r#in = std::ptr::null_mut();
                        in_from_colon_r = 0;
                    } else {
                        break;
                    }
                } else if *s.add(libc::strlen(s) - 1) == b'\n' as c_char {
                    *s.add(libc::strlen(s) - 1) = 0;
                }
            } else {
                libc::snprintf(prompt.as_mut_ptr(), std::mem::size_of_val(&prompt), c"%d => ".as_ptr(), line);
                locale = libc::setlocale(libc::LC_CTYPE, c"".as_ptr());
                let l = readline(prompt.as_mut_ptr());
                libc::setlocale(libc::LC_CTYPE, locale);
                if l.is_null() {
                    break;
                }
                s = g_locale_to_utf8(l, usize::MAX, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
                libc::free(l as *mut c_void);
            }

            if libc::strcmp(s, c"exit".as_ptr()) == 0 || libc::strcmp(s, c"quit".as_ptr()) == 0 || libc::strcmp(s, c"bye".as_ptr()) == 0 {
                break;
            }

            if line == 1 && (libc::strncmp(s, c"set ".as_ptr(), 4) == 0 || libc::strcmp(s, c"set".as_ptr()) == 0) {
                do_set_cmd(sql, s.add(3));
                line = 0;
            } else if libc::strcmp(s, c"go".as_ptr()) == 0 {
                line = 0;
                run_query(if !out.is_null() { out } else { stdout_file() }, sql, mybuf, delimiter);
                *mybuf.add(0) = b'\0' as c_char;
            } else if libc::strcmp(s, c"reset".as_ptr()) == 0 {
                line = 0;
                *mybuf.add(0) = b'\0' as c_char;
            } else if libc::strncmp(s, c":r".as_ptr(), 2) == 0 {
                let mut fname = s.add(2);
                if !r#in.is_null() {
                    libc::fprintf(stderr_file(), c"Can not handle nested opens\n".as_ptr());
                } else {
                    while *fname != 0 && libc::isspace(*fname as c_int) != 0 {
                        fname = fname.add(1);
                    }
                    r#in = libc::fopen(fname, c"r".as_ptr());
                    if r#in.is_null() {
                        libc::fprintf(stderr_file(), c"Unable to open file %s\n".as_ptr(), fname);
                        *mybuf.add(0) = 0;
                    } else {
                        in_from_colon_r = 1;
                    }
                }
            } else {
                let p: *mut c_char;

                while libc::strlen(mybuf) + libc::strlen(s) > bufsz {
                    bufsz *= 2;
                    mybuf = libc::realloc(mybuf as *mut c_void, bufsz) as *mut c_char;
                }
                libc::strcat(mybuf, s);
                /* preserve line numbering for the parser */
                libc::strcat(mybuf, c"\n".as_ptr());

                p = find_sql_terminator(mybuf);
                if !p.is_null() {
                    *p = b'\0' as c_char;
                    line = 0;
                    run_query(if !out.is_null() { out } else { stdout_file() }, sql, mybuf, delimiter);
                    *mybuf.add(0) = b'\0' as c_char;
                }
            }
        }
        mdb_sql_exit(sql);

        libc::free(mybuf as *mut c_void);
        if !s.is_null() {
            libc::free(s as *mut c_void);
        }
        if !out.is_null() {
            libc::fclose(out);
        }
        if !r#in.is_null() && r#in != stdin_file() {
            libc::fclose(r#in);
        }

        let _ = (delimiter, filename_in, filename_out); // backing CStrings own storage

        0
    }
}
