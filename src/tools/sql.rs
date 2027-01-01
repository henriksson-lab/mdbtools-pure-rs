//! `sql` subcommand — port of `mdb-sql` (mdbtools/src/util/mdb-sql.c).
//!
//! Interactive SQL shell / batch SQL runner. Reads SQL from stdin (or a file
//! via `-i`), executing on a line equal to `go` or on a `;` terminator.

use std::fs::File;
use std::io::{BufRead, BufReader, IsTerminal, Read, Write};

use super::util::CheckedWriter;
use crate::libmdb::data::{mdb_set_date_fmt, mdb_set_shortdate_fmt};
use crate::libmdb::fakeglib::*;
use crate::libmdb::stats::*;
use crate::mdbtools::*;
use crate::sql::mdbsql::*;

/// MDB_FULL_VERSION "@PACKAGE@ v@VERSION@"
const MDB_FULL_VERSION: &str = "mdbtools v1.0.1";

#[derive(Debug)]
struct SqlOutputOptions {
    headers: bool,
    footers: bool,
    pretty_print: bool,
    showplan: bool,
    noexec: bool,
    short_date: Option<String>,
    date_time: Option<String>,
}

/// `mdb-sql [options] [<file>]`
///
/// Original GOption flags (mdb-sql.c):
///   -d/--delim `<char>`, -P/--no-pretty-print, -H/--no-header,
///   -F/--no-footer, -i/--input `<file>`, -o/--output `<file>`, --version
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

    /// Short date format.
    #[arg(short = 'D', long = "date-format")]
    short_date: Option<String>,
    /// Date and time format.
    #[arg(short = 'T', long = "datetime-format")]
    date_time: Option<String>,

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

/// Find the offset of the trailing `;` (after trimming trailing whitespace)
/// in a NUL-terminated buffer. Returns None if absent.
fn find_sql_terminator(s: &[u8]) -> Option<usize> {
    let len = s.len();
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

struct StatementBuffer {
    bytes: Vec<u8>,
}

impl StatementBuffer {
    fn new(capacity: usize) -> Self {
        let bytes = Vec::with_capacity(capacity);
        Self { bytes }
    }

    fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    fn clear(&mut self) {
        self.bytes.clear();
    }

    fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    fn append_line(&mut self, line: &[u8]) {
        self.bytes.extend_from_slice(line);
        self.bytes.push(b'\n');
    }

    fn terminate_at(&mut self, offset: usize) {
        self.bytes.truncate(offset);
    }
}

/// char *readline(char *prompt) — write prompt to stdout, read one line from
/// stdin via a BufRead reader; strip trailing newline. Returns None at EOF.
fn readline<R: BufRead>(stdin_in: &mut R, prompt: &str) -> std::io::Result<Option<Vec<u8>>> {
    write!(std::io::stdout(), "{}", prompt)?;
    std::io::stdout().flush()?;
    let mut buf = Vec::new();
    if stdin_in.read_until(b'\n', &mut buf)? == 0 {
        return Ok(None);
    }
    if buf.last() == Some(&b'\n') {
        buf.pop();
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    Ok(Some(buf))
}

/// void do_set_cmd(MdbSQL *sql, char *s)
fn do_set_cmd(sql: &mut MdbSQL, s: &[u8], options: &mut SqlOutputOptions) -> bool {
    let mut parts = s.split(|b| matches!(*b, b' ' | b'\t' | b'\n'));
    let Some(level1) = parts.find(|p| !p.is_empty()) else {
        let _ = writeln!(
            std::io::stdout(),
            "Usage: set [stats|showplan|noexec] [on|off]"
        );
        return false;
    };
    if level1 == b"stats" {
        let Some(level2) = parts.find(|p| !p.is_empty()) else {
            let _ = writeln!(std::io::stdout(), "Usage: set stats [on|off]");
            return false;
        };
        let Some(sql_mdb) = sql.mdb.as_deref_mut() else {
            let _ = writeln!(std::io::stdout(), "No database connected");
            return false;
        };
        if level2 == b"on" {
            mdb_stats_on(sql_mdb);
        } else if level2 == b"off" {
            mdb_stats_off(sql_mdb);
            let stdout = std::io::stdout();
            let mut lock = stdout.lock();
            mdb_dump_stats(sql_mdb, &mut lock);
        } else {
            let l2 = String::from_utf8_lossy(level2);
            let _ = writeln!(std::io::stdout(), "Unknown stats option {}", l2);
            let _ = writeln!(std::io::stdout(), "Usage: set stats [on|off]");
            return false;
        }
    } else if level1 == b"showplan" {
        let Some(level2) = parts.find(|p| !p.is_empty()) else {
            let _ = writeln!(std::io::stdout(), "Usage: set showplan [on|off]");
            return false;
        };
        if level2 == b"on" {
            options.showplan = true;
        } else if level2 == b"off" {
            options.showplan = false;
        } else {
            let l2 = String::from_utf8_lossy(level2);
            let _ = writeln!(std::io::stdout(), "Unknown showplan option {}", l2);
            let _ = writeln!(std::io::stdout(), "Usage: set showplan [on|off]");
            return false;
        }
    } else if level1 == b"noexec" {
        let Some(level2) = parts.find(|p| !p.is_empty()) else {
            let _ = writeln!(std::io::stdout(), "Usage: set noexec [on|off]");
            return false;
        };
        if level2 == b"on" {
            options.noexec = true;
        } else if level2 == b"off" {
            options.noexec = false;
        } else {
            let l2 = String::from_utf8_lossy(level2);
            let _ = writeln!(std::io::stdout(), "Unknown noexec option {}", l2);
            let _ = writeln!(std::io::stdout(), "Usage: set noexec [on|off]");
            return false;
        }
    } else {
        let l1 = String::from_utf8_lossy(level1);
        let _ = writeln!(std::io::stdout(), "Unknown set command {}", l1);
        let _ = writeln!(
            std::io::stdout(),
            "Usage: set [stats|showplan|noexec] [on|off]"
        );
        return false;
    }
    true
}

fn set_date_formats(sql: &mut MdbSQL, opts: &SqlOutputOptions) {
    if let Some(db) = sql.mdb.as_deref_mut() {
        if let Some(date) = &opts.short_date {
            mdb_set_shortdate_fmt(db, date.as_bytes());
        }
        if let Some(time) = &opts.date_time {
            mdb_set_date_fmt(db, time.as_bytes());
        }
    }
}

fn run_query(
    out: &mut dyn Write,
    sql: &mut MdbSQL,
    mybuf: &[u8],
    delimiter: Option<&[u8]>,
    options: &SqlOutputOptions,
) -> bool {
    if mybuf.trim_ascii().is_empty() {
        return true;
    }
    if !mdb_sql_run_query(sql, mybuf) || mdb_sql_has_error(sql) != 0 {
        return false;
    }
    set_date_formats(sql, options);
    if let Some(table) = sql.cur_table.as_deref() {
        if options.showplan {
            if let Some(node) = table.sarg_tree.as_deref() {
                mdb_sql_dump_node(node, 0);
            }
            let name = table.name_str();
            if let Some(index) = table
                .scan_idx
                .and_then(|i| table.indices.get(i))
                .filter(|_| table.strategy != MdbStrategy::MDB_TABLE_SCAN)
            {
                let _ = writeln!(
                    std::io::stdout(),
                    "Index scanning {} using {}",
                    name,
                    index.name_str()
                );
            } else {
                let _ = writeln!(std::io::stdout(), "Table scanning {name}");
            }
            if table.strategy == MdbStrategy::MDB_ROWLIST_SCAN {
                let _ = writeln!(std::io::stdout(), "Sorting {} rows", table.row_list.len());
            }
        }
        if !options.noexec {
            if options.pretty_print {
                dump_results_pp(out, sql, options);
            } else {
                dump_results(out, sql, delimiter, options);
            }
        }
    }
    let ok =
        mdb_sql_has_error(sql) == 0 && sql.mdb.as_ref().is_none_or(|db| db.read_error.is_none());
    mdb_sql_reset(sql);
    ok
}

fn print_value_bytes(out: &mut dyn Write, v: &[u8], sz: i32, first: i32) {
    if first != 0 {
        let _ = out.write_all(b"|");
    }
    for i in 0..sz {
        let ch = v.get(i as usize).copied().unwrap_or(b' ');
        let _ = out.write_all(&[ch]);
    }
    let _ = out.write_all(b"|");
}

/// static void print_break(FILE *out, int sz, int first)
fn print_break(out: &mut dyn Write, sz: i32, first: i32) {
    if first != 0 {
        let _ = out.write_all(b"+");
    }
    for _ in 0..sz {
        let _ = out.write_all(b"-");
    }
    let _ = out.write_all(b"+");
}

/// void print_rows_retrieved(FILE *out, unsigned long row_count)
fn print_rows_retrieved(out: &mut dyn Write, row_count: u64) {
    if row_count == 0 {
        let _ = out.write_all(b"No Rows retrieved\n");
    } else if row_count == 1 {
        let _ = out.write_all(b"1 Row retrieved\n");
    } else {
        let _ = writeln!(out, "{} Rows retrieved", row_count);
    }
}

fn sql_bound_values(sql: &MdbSQL) -> impl Iterator<Item = &[u8]> {
    (0..sql.bound_values.len()).map(move |i| mdb_sql_bound_value(sql, i))
}

/// void dump_results(FILE *out, MdbSQL *sql, char *delimiter)
fn dump_results(
    out: &mut dyn Write,
    sql: &mut MdbSQL,
    delimiter: Option<&[u8]>,
    options: &SqlOutputOptions,
) {
    // delim text bytes (default "\t").
    let delim_bytes: &[u8] = delimiter.unwrap_or(b"\t".as_slice());
    if sql.cur_table.is_none() {
        return;
    }

    if options.headers {
        for (idx, sqlcol) in sql.columns.iter().enumerate() {
            if idx != 0 {
                let _ = out.write_all(delim_bytes);
            }
            let _ = out.write_all(sqlcol.name_bytes());
        }
        let _ = out.write_all(b"\n");
    }
    while mdb_sql_fetch_cur_row(sql) != 0 {
        for (idx, v) in sql_bound_values(sql).enumerate() {
            if idx != 0 {
                let _ = out.write_all(delim_bytes);
            }
            let _ = out.write_all(v);
        }
        let _ = out.write_all(b"\n");
    }
    if options.footers {
        print_rows_retrieved(out, sql.row_count as u64);
    }
}

/// void dump_results_pp(FILE *out, MdbSQL *sql)
fn dump_results_pp(out: &mut dyn Write, sql: &mut MdbSQL, options: &SqlOutputOptions) {
    if sql.cur_table.is_none() {
        return;
    }
    let num_columns = sql.columns.len();

    /* print header */
    if options.headers {
        for j in 0..num_columns {
            let sqlcol_ref: &mut MdbSQLColumn = &mut sql.columns[j];
            let name_len = sqlcol_ref.name_bytes().len();
            if name_len > sqlcol_ref.disp_size as usize {
                sqlcol_ref.disp_size = name_len as i32;
            }
            print_break(out, sqlcol_ref.disp_size, (j == 0) as i32);
        }
        let _ = out.write_all(b"\n");

        for j in 0..num_columns {
            let sqlcol_ref: &MdbSQLColumn = &sql.columns[j];
            print_value_bytes(
                out,
                sqlcol_ref.name_bytes(),
                sqlcol_ref.disp_size,
                (j == 0) as i32,
            );
        }
        let _ = out.write_all(b"\n");
    }

    for j in 0..num_columns {
        let sqlcol_ref: &MdbSQLColumn = &sql.columns[j];
        print_break(out, sqlcol_ref.disp_size, (j == 0) as i32);
    }
    let _ = out.write_all(b"\n");

    /* print each row */
    while mdb_sql_fetch_cur_row(sql) != 0 {
        for (j, value) in sql_bound_values(sql).enumerate() {
            let disp_size = sql.columns[j].disp_size;
            print_value_bytes(out, value, disp_size, (j == 0) as i32);
        }
        let _ = out.write_all(b"\n");
    }

    /* footer */
    for j in 0..num_columns {
        let sqlcol_ref: &MdbSQLColumn = &sql.columns[j];
        print_break(out, sqlcol_ref.disp_size, (j == 0) as i32);
    }
    let _ = out.write_all(b"\n");

    if options.footers {
        print_rows_retrieved(out, sql.row_count as u64);
    }
}

use super::util::same_file;
pub fn run(args: Args) -> i32 {
    {
        let mut options = SqlOutputOptions {
            headers: !args.no_header,
            footers: !args.no_footer,
            pretty_print: !args.no_pretty_print,
            showplan: false,
            noexec: false,
            short_date: args.short_date,
            date_time: args.date_time,
        };

        let mut line: usize = 0;
        // Input source: None = interactive (use readline). Some = file/stdin lines.
        let mut in_lines: Option<Box<dyn BufRead>> = None;
        let mut in_from_colon_r: i32 = 0;

        // -d delimiter
        let delimiter: Option<&[u8]> = args.delim.as_deref().map(str::as_bytes);

        // The original counts argc (program name + optional file). With clap the
        // program name is dropped, so argc == 1 + (file present as i32).
        let argc: i32 = args.file.is_some() as i32 + 1;

        if args.version {
            if argc > 1 {
                eprintln!("Usage:\n  mdbtools sql [OPTION...] <file> - Run SQL");
            }
            outputln!("{}", MDB_FULL_VERSION);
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
        // The stdin lock must outlive any borrows of it via Box<dyn BufRead>.
        // We'll create the BufReader on demand below.
        if !stdin_is_tty {
            // Piped stdin -> non-interactive.
            in_lines = Some(Box::new(BufReader::new(std::io::stdin())));
        }
        if let Some(fname) = args.input.as_deref() {
            if fname == "stdin" {
                in_lines = Some(Box::new(BufReader::new(std::io::stdin())));
            } else {
                match File::open(fname) {
                    Ok(f) => in_lines = Some(Box::new(BufReader::new(f))),
                    Err(_) => {
                        eprintln!("Unable to open file {}", fname);
                        return 1;
                    }
                }
            }
        }

        let mut sql = mdb_sql_init();
        if let Some(file) = &args.file {
            if mdb_sql_open(&mut sql, file.as_bytes()).is_none() {
                return 1;
            }
            set_date_formats(&mut sql, &options);
        }
        let output: Box<dyn Write> = if let Some(path) = &args.output {
            if args
                .input
                .as_ref()
                .is_some_and(|p| p != "stdin" && same_file(p, path))
                || args.file.as_ref().is_some_and(|p| {
                    [p.as_str(), &format!("{p}.mdb")].iter().any(|name| {
                        crate::libmdb::file::mdb_find_file(name.as_bytes()).is_some_and(
                            |resolved| same_file(&String::from_utf8_lossy(&resolved), path),
                        )
                    })
                })
            {
                eprintln!("Output would overwrite an input: {path}");
                return 1;
            }
            match File::create(path) {
                Ok(f) => Box::new(std::io::BufWriter::new(f)),
                Err(err) => {
                    eprintln!("Unable to open file {path}: {err}");
                    return 1;
                }
            }
        } else {
            Box::new(std::io::stdout())
        };
        let mut out_sink = CheckedWriter::new(output);
        let mut success = true;
        /* give the buffer an initial size */
        let bufsz = 4096;
        let mut mybuf = StatementBuffer::new(bufsz);

        // For interactive mode we need a persistent BufReader over stdin.
        let mut interactive_stdin = BufReader::new(std::io::stdin());

        let mut s_buf: Vec<u8> = Vec::new();

        'outer: loop {
            line += 1;
            s_buf.clear();

            if let Some(ref mut src) = in_lines {
                match src.read_until(b'\n', &mut s_buf) {
                    Err(err) => {
                        eprintln!("SQL input error: {err}");
                        return 1;
                    }
                    Ok(n) if n != 0 => {
                        if s_buf.last() == Some(&b'\n') {
                            s_buf.pop();
                        }
                        if s_buf.last() == Some(&b'\r') {
                            s_buf.pop();
                        }
                    }
                    Ok(_) => {
                        // EOF.
                        // Backwards compatibility with older MDBTools
                        // Files read from the command line had an
                        // implicit "go" at the end
                        if in_from_colon_r == 0 && !mybuf.is_empty() {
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
                    Ok(Some(bytes)) => s_buf = bytes,
                    Ok(None) => break,
                    Err(err) => {
                        eprintln!("SQL console error: {err}");
                        return 1;
                    }
                }
            }

            if matches!(s_buf.as_slice(), b"exit" | b"quit" | b"bye") {
                break 'outer;
            }

            if line == 1 && (s_buf == b"set" || s_buf.starts_with(b"set ")) {
                let args = s_buf.get(3..).unwrap_or_default();
                success &= do_set_cmd(&mut sql, args, &mut options);
                line = 0;
            } else if s_buf == b"go" {
                line = 0;
                success &= run_query(&mut out_sink, &mut sql, mybuf.bytes(), delimiter, &options);
                if out_sink.status() != 0 {
                    return 1;
                }
                mybuf.clear();
            } else if s_buf == b"reset" {
                line = 0;
                mybuf.clear();
            } else if s_buf.starts_with(b":r") {
                if in_lines.is_some() {
                    eprintln!("Can not handle nested opens");
                    success = false;
                } else {
                    let fname = s_buf[2..].trim_ascii_start();
                    let fname_str = String::from_utf8_lossy(fname).into_owned();
                    match File::open(&fname_str) {
                        Ok(f) => {
                            in_lines = Some(Box::new(BufReader::new(f)));
                            in_from_colon_r = 1;
                        }
                        Err(_) => {
                            eprintln!("Unable to open file {}", fname_str);
                            success = false;
                            mybuf.clear();
                        }
                    }
                }
            } else {
                mybuf.append_line(&s_buf);

                if let Some(off) = find_sql_terminator(mybuf.bytes()) {
                    mybuf.terminate_at(off);
                    line = 0;
                    success &=
                        run_query(&mut out_sink, &mut sql, mybuf.bytes(), delimiter, &options);
                    if out_sink.status() != 0 {
                        return 1;
                    }
                    mybuf.clear();
                }
            }
        }
        // Hand ownership back to `mdb_sql_exit`, which reclaims the box.
        mdb_sql_exit(sql);

        // Drop the in_lines source if any (closes the underlying file).
        drop(in_lines);
        out_sink.status().max(i32::from(!success))
    }
}
