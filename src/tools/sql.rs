//! `sql` subcommand — port of `mdb-sql` (mdbtools/src/util/mdb-sql.c).
//!
//! Interactive SQL shell / batch SQL runner. Reads SQL from stdin (or a file
//! via `-i`), executing on a line equal to `go` or on a `;` terminator.

use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{BufRead, BufReader, IsTerminal, Read, Write};
use std::os::raw::{c_char, c_int, c_ulong, c_void};

use crate::libmdb::fakeglib::*;
use crate::libmdb::stats::*;
use crate::mdbtools::*;
use crate::sql::mdbsql::*;

/// MDB_FULL_VERSION "@PACKAGE@ v@VERSION@"
const MDB_FULL_VERSION: &str = "mdbtools v1.0.1";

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

/// strncmp(a,b,n) == 0 — compare up to n bytes, stopping early on NUL in a.
/// Returns false if a or b is shorter than n bytes.
fn cstr_eq_n(a: &[u8], b: &[u8], n: usize) -> bool {
    if a.len() < n || b.len() < n {
        return false;
    }
    for i in 0..n {
        let ca = a[i];
        let cb = b[i];
        if ca != cb {
            return false;
        }
        if ca == 0 {
            return true;
        }
    }
    true
}

/// strcat: append `src` bytes (excluding NUL) plus terminator to `dst`.
fn cstrcat(dst: &mut [c_char], src: &[u8]) {
    let mut dlen = 0usize;
    while dst[dlen] != 0 {
        dlen += 1;
    }
    for (i, &b) in src.iter().enumerate() {
        dst[dlen + i] = b as c_char;
    }
    dst[dlen + src.len()] = 0;
}

/// Find the offset of the trailing `;` (after trimming trailing whitespace)
/// in a NUL-terminated buffer. Returns None if absent.
fn find_sql_terminator(s: &[u8]) -> Option<usize> {
    // length up to NUL
    let len = s.iter().position(|&b| b == 0).unwrap_or(s.len());
    if len == 0 {
        return None;
    }
    let mut i = len - 1;
    while i > 0 && s[i].is_ascii_whitespace() {
        i -= 1;
    }
    if s[i] == b';' {
        Some(i)
    } else {
        None
    }
}

/// State for the hand-rolled `strtok` (C strtok keeps a static pointer).
/// We model it locally as a struct used by `do_set_cmd`.
struct StrtokState {
    next: *mut c_char,
}
impl StrtokState {
    fn new() -> Self {
        Self {
            next: std::ptr::null_mut(),
        }
    }
    /// Equivalent to `strtok(s, delim)` for the first call (where `s` is non-null)
    /// or `strtok(NULL, delim)` for subsequent calls. Destructive: writes NUL
    /// into the source.
    unsafe fn next_tok(&mut self, s: Option<*mut c_char>, delim: &[u8]) -> *mut c_char {
        let mut p: *mut c_char = if let Some(p) = s { p } else { self.next };
        if p.is_null() {
            return std::ptr::null_mut();
        }
        // Skip leading delimiters.
        while *p != 0 && delim.contains(&(*p as u8)) {
            p = p.add(1);
        }
        if *p == 0 {
            self.next = std::ptr::null_mut();
            return std::ptr::null_mut();
        }
        let start = p;
        // Advance until delim or NUL.
        while *p != 0 && !delim.contains(&(*p as u8)) {
            p = p.add(1);
        }
        if *p == 0 {
            self.next = std::ptr::null_mut();
        } else {
            *p = 0;
            self.next = p.add(1);
        }
        start
    }
}

/// char *readline(char *prompt) — write prompt to stdout, read one line from
/// stdin via a BufRead reader; strip trailing newline. Returns None at EOF.
fn readline<R: BufRead>(stdin_in: &mut R, prompt: &str) -> Option<Vec<u8>> {
    print!("{}", prompt);
    let _ = std::io::stdout().flush();
    let mut buf: Vec<u8> = Vec::new();
    match stdin_in.read_until(b'\n', &mut buf) {
        Ok(0) => None,
        Ok(_) => {
            // Strip trailing '\n'. (The original walked back from the end
            // looking for '\n' specifically.)
            if let Some(&last) = buf.last() {
                if last == b'\n' {
                    buf.pop();
                }
            }
            Some(buf)
        }
        Err(_) => None,
    }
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
    let mut tok = StrtokState::new();
    let level1 = tok.next_tok(Some(s), b" \t\n");
    if level1.is_null() {
        println!("Usage: set [stats|showplan|noexec] [on|off]");
        return;
    }
    if CStr::from_ptr(level1) == c"stats" {
        let level2 = tok.next_tok(None, b" \t");
        if level2.is_null() {
            println!("Usage: set stats [on|off]");
            return;
        }
        let sql_mdb = (*sql).mdb;
        if CStr::from_ptr(level2) == c"on" {
            mdb_stats_on(sql_mdb);
        } else if CStr::from_ptr(level2) == c"off" {
            mdb_stats_off(sql_mdb);
            let stdout = std::io::stdout();
            let mut lock = stdout.lock();
            mdb_dump_stats(sql_mdb, &mut lock);
        } else {
            let l2 = CStr::from_ptr(level2).to_string_lossy();
            println!("Unknown stats option {}", l2);
            println!("Usage: set stats [on|off]");
        }
    } else if CStr::from_ptr(level1) == c"showplan" {
        let level2 = tok.next_tok(None, b" \t");
        if level2.is_null() {
            println!("Usage: set showplan [on|off]");
            return;
        }
        if CStr::from_ptr(level2) == c"on" {
            SHOWPLAN = 1;
        } else if CStr::from_ptr(level2) == c"off" {
            SHOWPLAN = 0;
        } else {
            let l2 = CStr::from_ptr(level2).to_string_lossy();
            println!("Unknown showplan option {}", l2);
            println!("Usage: set showplan [on|off]");
        }
    } else if CStr::from_ptr(level1) == c"noexec" {
        let level2 = tok.next_tok(None, b" \t");
        if level2.is_null() {
            println!("Usage: set noexec [on|off]");
            return;
        }
        if CStr::from_ptr(level2) == c"on" {
            NOEXEC = 1;
        } else if CStr::from_ptr(level2) == c"off" {
            NOEXEC = 0;
        } else {
            let l2 = CStr::from_ptr(level2).to_string_lossy();
            println!("Unknown noexec option {}", l2);
            println!("Usage: set noexec [on|off]");
        }
    } else {
        let l1 = CStr::from_ptr(level1).to_string_lossy();
        println!("Unknown set command {}", l1);
        println!("Usage: set [stats|showplan|noexec] [on|off]");
    }
}

/// void run_query(FILE *out, MdbSQL *sql, char *mybuf, char *delimiter)
unsafe fn run_query(
    out: &mut dyn Write,
    sql: *mut MdbSQL,
    mybuf: *mut c_char,
    delimiter: *mut c_char,
) {
    let table: *mut MdbTableDef;

    mdb_sql_run_query(sql, mybuf);
    if mdb_sql_has_error(sql) == 0 {
        if SHOWPLAN != 0 {
            table = (*sql).cur_table;
            let table_ref: &MdbTableDef = &*table;
            if !table_ref.sarg_tree.is_null() {
                mdb_sql_dump_node(table_ref.sarg_tree, 0);
            }
            let name = table_ref.name_str();
            if table_ref.strategy == MdbStrategy::MDB_TABLE_SCAN {
                println!("Table scanning {}", name);
            } else {
                let idx_name = (*table_ref.scan_idx).name_str();
                println!("Index scanning {} using {}", name, idx_name);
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
unsafe fn print_value(out: &mut dyn Write, v: *mut c_char, sz: c_int, first: c_int) {
    if first != 0 {
        let _ = out.write_all(b"|");
    }
    let vlen = strlen_utf(v);
    let vb = CStr::from_ptr(v).to_bytes();
    let _ = out.write_all(vb);
    for _ in vlen..sz {
        let _ = out.write_all(b" ");
    }
    let _ = out.write_all(b"|");
}

/// static void print_break(FILE *out, int sz, int first)
fn print_break(out: &mut dyn Write, sz: c_int, first: c_int) {
    if first != 0 {
        let _ = out.write_all(b"+");
    }
    for _ in 0..sz {
        let _ = out.write_all(b"-");
    }
    let _ = out.write_all(b"+");
}

/// void print_rows_retrieved(FILE *out, unsigned long row_count)
fn print_rows_retrieved(out: &mut dyn Write, row_count: c_ulong) {
    if row_count == 0 {
        let _ = out.write_all(b"No Rows retrieved\n");
    } else if row_count == 1 {
        let _ = out.write_all(b"1 Row retrieved\n");
    } else {
        let _ = writeln!(out, "{} Rows retrieved", row_count);
    }
    let _ = out.flush();
}

/// void dump_results(FILE *out, MdbSQL *sql, char *delimiter)
unsafe fn dump_results(out: &mut dyn Write, sql: *mut MdbSQL, delimiter: *mut c_char) {
    // delim text bytes (default "\t").
    let delim_bytes: Vec<u8> = if !delimiter.is_null() {
        CStr::from_ptr(delimiter).to_bytes().to_vec()
    } else {
        b"\t".to_vec()
    };
    let num_columns = (*sql).num_columns;
    let last = num_columns - 1;
    let columns = (*sql).columns;
    let bound_values = (*sql).bound_values;
    let cur_table = (*sql).cur_table;

    if HEADERS != 0 {
        for j in 0..last {
            let sqlcol = g_ptr_array_index(columns, j as usize) as *mut MdbSQLColumn;
            let _ = out.write_all(CStr::from_ptr((*sqlcol).name).to_bytes());
            let _ = out.write_all(&delim_bytes);
        }
        let sqlcol = g_ptr_array_index(columns, last as usize) as *mut MdbSQLColumn;
        let _ = out.write_all(CStr::from_ptr((*sqlcol).name).to_bytes());
        let _ = out.write_all(b"\n");
        let _ = out.flush();
    }
    while mdb_sql_fetch_row(sql, cur_table) != 0 {
        for j in 0..last {
            let v = g_ptr_array_index(bound_values, j as usize) as *mut c_char;
            let _ = out.write_all(CStr::from_ptr(v).to_bytes());
            let _ = out.write_all(&delim_bytes);
        }
        let v = g_ptr_array_index(bound_values, last as usize) as *mut c_char;
        let _ = out.write_all(CStr::from_ptr(v).to_bytes());
        let _ = out.write_all(b"\n");
        let _ = out.flush();
    }
    if FOOTERS != 0 {
        print_rows_retrieved(out, (*sql).row_count as c_ulong);
    }
}

/// void dump_results_pp(FILE *out, MdbSQL *sql)
unsafe fn dump_results_pp(out: &mut dyn Write, sql: *mut MdbSQL) {
    let num_columns = (*sql).num_columns;
    let columns = (*sql).columns;
    let cur_table = (*sql).cur_table;
    let bound_values = (*sql).bound_values;

    /* print header */
    if HEADERS != 0 {
        for j in 0..num_columns {
            let sqlcol = g_ptr_array_index(columns, j as usize) as *mut MdbSQLColumn;
            let sqlcol_ref: &mut MdbSQLColumn = &mut *sqlcol;
            let name_len = CStr::from_ptr(sqlcol_ref.name).to_bytes().len();
            if name_len > sqlcol_ref.disp_size as usize {
                sqlcol_ref.disp_size = name_len as c_int;
            }
            print_break(out, sqlcol_ref.disp_size, (j == 0) as c_int);
        }
        let _ = out.write_all(b"\n");
        let _ = out.flush();
        for j in 0..num_columns {
            let sqlcol = g_ptr_array_index(columns, j as usize) as *mut MdbSQLColumn;
            let sqlcol_ref: &MdbSQLColumn = &*sqlcol;
            print_value(
                out,
                sqlcol_ref.name,
                sqlcol_ref.disp_size,
                (j == 0) as c_int,
            );
        }
        let _ = out.write_all(b"\n");
        let _ = out.flush();
    }

    for j in 0..num_columns {
        let sqlcol = g_ptr_array_index(columns, j as usize) as *mut MdbSQLColumn;
        let sqlcol_ref: &MdbSQLColumn = &*sqlcol;
        print_break(out, sqlcol_ref.disp_size, (j == 0) as c_int);
    }
    let _ = out.write_all(b"\n");
    let _ = out.flush();

    /* print each row */
    while mdb_sql_fetch_row(sql, cur_table) != 0 {
        for j in 0..num_columns {
            let sqlcol = g_ptr_array_index(columns, j as usize) as *mut MdbSQLColumn;
            let sqlcol_ref: &MdbSQLColumn = &*sqlcol;
            print_value(
                out,
                g_ptr_array_index(bound_values, j as usize) as *mut c_char,
                sqlcol_ref.disp_size,
                (j == 0) as c_int,
            );
        }
        let _ = out.write_all(b"\n");
        let _ = out.flush();
    }

    /* footer */
    for j in 0..num_columns {
        let sqlcol = g_ptr_array_index(columns, j as usize) as *mut MdbSQLColumn;
        let sqlcol_ref: &MdbSQLColumn = &*sqlcol;
        print_break(out, sqlcol_ref.disp_size, (j == 0) as c_int);
    }
    let _ = out.write_all(b"\n");
    let _ = out.flush();
    if FOOTERS != 0 {
        print_rows_retrieved(out, (*sql).row_count as c_ulong);
    }
}

/// Generic line reader. EOF returns None.
trait LineSource {
    fn read_line(&mut self, max: usize) -> Option<Vec<u8>>;
}

struct FileLines(BufReader<File>);
impl LineSource for FileLines {
    fn read_line(&mut self, max: usize) -> Option<Vec<u8>> {
        read_fgets_line(&mut self.0, max)
    }
}

struct StdinLines<R: BufRead>(R);
impl<R: BufRead> LineSource for StdinLines<R> {
    fn read_line(&mut self, max: usize) -> Option<Vec<u8>> {
        read_fgets_line(&mut self.0, max)
    }
}

/// fgets emulation: read up to `max-1` bytes or up to '\n' (inclusive). EOF
/// with no bytes -> None.
fn read_fgets_line<R: BufRead>(r: &mut R, max: usize) -> Option<Vec<u8>> {
    let mut buf: Vec<u8> = Vec::new();
    let cap = max - 1;
    while buf.len() < cap {
        let chunk = match r.fill_buf() {
            Ok(b) if b.is_empty() => break,
            Ok(b) => b,
            Err(_) => break,
        };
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

/// `out` either writes to a file or to stdout. We hold both options separately
/// because `StdoutLock` and `BufWriter<File>` have different types.
enum OutputSink {
    Stdout(std::io::Stdout),
    File(std::io::BufWriter<File>),
}
impl OutputSink {
    fn as_writer(&mut self) -> &mut dyn Write {
        match self {
            OutputSink::Stdout(s) => {
                // For each call we acquire a fresh lock to write. Returning a
                // Stdout reference yields a `&mut dyn Write` that internally
                // takes the lock per write call — matches the line-flushed
                // semantics of the original (fflush after each write).
                s
            }
            OutputSink::File(f) => f,
        }
    }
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

        let mut line: c_int = 0;
        let mut mybuf: *mut c_char;
        let mut bufsz: usize;
        let sql: *mut MdbSQL;
        // Input source: None = interactive (use readline). Some = file/stdin lines.
        let mut in_lines: Option<Box<dyn LineSource>> = None;
        let mut in_from_colon_r: c_int = 0;

        // -d delimiter
        let delimiter_cs = args
            .delim
            .as_ref()
            .map(|d| CString::new(d.as_str()).unwrap());
        let delimiter: *mut c_char = match &delimiter_cs {
            Some(cs) => cs.as_ptr() as *mut c_char,
            None => std::ptr::null_mut(),
        };

        // The original counts argc (program name + optional file). With clap the
        // program name is dropped, so argc == 1 + (file present as i32).
        let file_cs = args
            .file
            .as_ref()
            .map(|f| CString::new(f.as_str()).unwrap());
        let argc: c_int = file_cs.is_some() as c_int + 1;

        if args.version {
            if argc > 1 {
                eprintln!("Usage:\n  mdbtools sql [OPTION...] <file> - Run SQL");
            }
            println!("{}", MDB_FULL_VERSION);
            return (argc > 1) as i32;
        }

        // argc>2 cannot happen (single optional positional), but keep faithful.
        if argc > 2 {
            eprint!("Wrong number of arguments.\n\n");
            eprintln!("Usage:\n  mdbtools sql [OPTION...] <file> - Run SQL");
            return 1;
        }

        // Determine input source. mdb-sql semantics:
        //   - If stdin is not a TTY (e.g. piped), read SQL from stdin.
        //   - If `-i stdin`, also use stdin.
        //   - If `-i FILE`, open the file for reading.
        //   - Otherwise interactive readline against stdin (with prompt).
        let stdin = std::io::stdin();
        let stdin_is_tty = stdin.is_terminal();
        // The stdin lock must outlive any borrows of it via Box<dyn LineSource>.
        // We'll create the BufReader on demand below.
        if !stdin_is_tty {
            // Piped stdin -> non-interactive.
            in_lines = Some(Box::new(StdinLines(BufReader::new(std::io::stdin()))));
        }
        if let Some(fname) = args.input.as_deref() {
            if fname == "stdin" {
                in_lines = Some(Box::new(StdinLines(BufReader::new(std::io::stdin()))));
            } else {
                match File::open(fname) {
                    Ok(f) => in_lines = Some(Box::new(FileLines(BufReader::new(f)))),
                    Err(_) => {
                        eprintln!("Unable to open file {}", fname);
                        return 1;
                    }
                }
            }
        }

        // Output sink: -o FILE or stdout.
        let mut out_sink: OutputSink = match args.output.as_deref() {
            Some(fname) => match File::create(fname) {
                Ok(f) => OutputSink::File(std::io::BufWriter::new(f)),
                Err(_) => {
                    eprintln!("Unable to open file {}", fname);
                    return 1;
                }
            },
            None => OutputSink::Stdout(std::io::stdout()),
        };

        // Original calls setlocale; the engine itself does not depend on it now.
        // initialize the SQL engine
        sql = mdb_sql_init();
        if argc == 2 {
            mdb_sql_open(sql, file_cs.as_ref().unwrap().as_ptr() as *mut c_char);
        }

        /* give the buffer an initial size */
        bufsz = 4096;
        mybuf = g_malloc(bufsz) as *mut c_char;
        *mybuf.add(0) = b'\0' as c_char;

        // For interactive mode we need a persistent BufReader over stdin.
        let mut interactive_stdin = BufReader::new(std::io::stdin());

        let mut s_buf: Vec<u8> = Vec::new();

        'outer: loop {
            line += 1;
            s_buf.clear();

            if let Some(ref mut src) = in_lines {
                match src.read_line(bufsz) {
                    Some(mut bytes) => {
                        // Strip trailing '\n' as the C code did.
                        if bytes.last() == Some(&b'\n') {
                            bytes.pop();
                        }
                        s_buf = bytes;
                    }
                    None => {
                        // EOF.
                        // Backwards compatibility with older MDBTools
                        // Files read from the command line had an
                        // implicit "go" at the end
                        if in_from_colon_r == 0 && CStr::from_ptr(mybuf).to_bytes().len() != 0 {
                            s_buf = b"go".to_vec();
                        } else if in_from_colon_r != 0 {
                            line = 0;
                            // Close the colon-r input and revert to whatever was active before.
                            in_lines = None;
                            in_from_colon_r = 0;
                            continue;
                        } else {
                            break;
                        }
                    }
                }
            } else {
                // Interactive readline.
                let prompt = format!("{} => ", line);
                match readline(&mut interactive_stdin, &prompt) {
                    Some(bytes) => {
                        s_buf = bytes;
                    }
                    None => break,
                }
            }

            // Ensure NUL termination for legacy C-string consumers (sql engine).
            s_buf.push(0);
            let s = s_buf.as_mut_ptr() as *mut c_char;

            let s_cstr = CStr::from_ptr(s);
            if s_cstr == c"exit" || s_cstr == c"quit" || s_cstr == c"bye" {
                break 'outer;
            }

            // For cstr_eq_n we need byte slices including NUL terminator.
            let s_bytes_nul = &s_buf[..]; // includes the trailing NUL
            if line == 1 && (cstr_eq_n(s_bytes_nul, b"set \0", 4) || s_cstr == c"set") {
                // do_set_cmd is destructive on its buffer (strtok); call on
                // s+3 (pointing at the space after "set", or the trailing NUL
                // if exactly "set").
                do_set_cmd(sql, s.add(3));
                line = 0;
            } else if s_cstr == c"go" {
                line = 0;
                run_query(out_sink.as_writer(), sql, mybuf, delimiter);
                *mybuf.add(0) = b'\0' as c_char;
            } else if s_cstr == c"reset" {
                line = 0;
                *mybuf.add(0) = b'\0' as c_char;
            } else if cstr_eq_n(s_bytes_nul, b":r\0", 2) {
                let mut fname = s.add(2);
                if in_lines.is_some() {
                    eprintln!("Can not handle nested opens");
                } else {
                    while *fname != 0 && (*fname as u8).is_ascii_whitespace() {
                        fname = fname.add(1);
                    }
                    let fname_str = CStr::from_ptr(fname).to_string_lossy().into_owned();
                    match File::open(&fname_str) {
                        Ok(f) => {
                            in_lines = Some(Box::new(FileLines(BufReader::new(f))));
                            in_from_colon_r = 1;
                        }
                        Err(_) => {
                            eprintln!("Unable to open file {}", fname_str);
                            *mybuf.add(0) = 0;
                        }
                    }
                }
            } else {
                let s_len = CStr::from_ptr(s).to_bytes().len();
                while CStr::from_ptr(mybuf).to_bytes().len() + s_len > bufsz {
                    bufsz *= 2;
                    mybuf = g_realloc(mybuf as *mut c_void, bufsz) as *mut c_char;
                }
                let s_bytes = CStr::from_ptr(s).to_bytes().to_vec();
                let mybuf_slice = std::slice::from_raw_parts_mut(mybuf, bufsz);
                cstrcat(mybuf_slice, &s_bytes);
                /* preserve line numbering for the parser */
                cstrcat(mybuf_slice, b"\n");

                // find_sql_terminator on the buffer (NUL-terminated).
                let mybuf_full = std::slice::from_raw_parts(mybuf as *const u8, bufsz);
                if let Some(off) = find_sql_terminator(mybuf_full) {
                    *mybuf.add(off) = b'\0' as c_char;
                    line = 0;
                    run_query(out_sink.as_writer(), sql, mybuf, delimiter);
                    *mybuf.add(0) = b'\0' as c_char;
                }
            }
        }
        mdb_sql_exit(sql);

        g_free(mybuf as *mut c_void);
        // Drop the in_lines source if any (closes the underlying file).
        drop(in_lines);
        // Flush output sink.
        if let OutputSink::File(ref mut f) = out_sink {
            let _ = f.flush();
        }

        let _ = delimiter; // backing CString owns storage

        // Silence unused (interactive_stdin always touched; may be unread if
        // input was piped and never returned to interactive mode).
        let _ = &mut interactive_stdin;

        0
    }
}
