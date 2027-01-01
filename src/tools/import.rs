//! `import` subcommand — port of `mdb-import` (mdbtools/src/util/mdb-import.c).
//!
//! Imports a delimited file into an existing table. Opens the database WRITABLE.

use std::fs::File;
use std::io::{BufRead, BufReader};

use crate::libmdb::data::*;
use crate::libmdb::iconv::mdb_ascii2unicode;
use crate::libmdb::index::*;
use crate::libmdb::write::*;
use crate::mdbtools::*;
use crate::safe::Db;

/// MDB_FULL_VERSION "@PACKAGE@ v@VERSION@"
const MDB_FULL_VERSION: &str = "mdbtools v1.0.1";

/// `mdb-import [options] <mdbfile> <table> <csvfile>`
///
/// Original GOption flags (mdb-import.c):
///   -H/--header `<row>` (skip header rows), -d/--delimiter `<char>`, --version
#[derive(clap::Args, Debug)]
#[command(
    about = "import data into MDB file",
    // mdb-import.c's --version is a plain long-only flag (not clap's auto -V);
    // disable clap's auto --version so the manual `version` flag matches.
    disable_version_flag = true
)]
pub struct Args {
    /// skip `<rows>` header rows
    #[arg(short = 'H', long = "header", value_name = "row", default_value_t = 0)]
    header: i32,

    /// Specify a column delimiter
    #[arg(short = 'd', long = "delimiter", value_name = "char")]
    delimiter: Option<String>,

    /// Show mdbtools version and exit
    #[arg(long = "version")]
    version: bool,

    /// Trailing positionals: `<mdbfile>` `<table>` `<csvfile>`
    #[arg(value_name = "args")]
    rest: Vec<String>,
}

const USAGE_LINE: &str =
    "Usage:\n  mdbtools import [OPTION...] <mdbfile> <table> <csvfile> - import data into MDB file";

pub fn run(args: Args) -> i32 {
    {
        let header_rows: i32 = args.header;

        // -d delimiter; default ",".
        let delimiter: &[u8] = args.delimiter.as_deref().unwrap_or(",").as_bytes();

        // The original counts argc (program name + positionals). With clap the
        // program name is dropped, so argc == 1 + number of positionals.
        let argc: i32 = args.rest.len() as i32 + 1;

        if args.version {
            if argc > 1 {
                eprintln!("{}", USAGE_LINE);
            }
            outputln!("{}", MDB_FULL_VERSION);
            return (argc > 1) as i32;
        }

        if argc != 4 {
            eprint!("Wrong number of arguments.\n\n");
            eprintln!("{}", USAGE_LINE);
            return 1;
        }

        let mut db = match Db::open_writable(&args.rest[0]) {
            Ok(db) => db,
            Err(e) => return super::util::report_error(e),
        };
        let mut table_owner = match db.try_read_table(&args.rest[1]) {
            Ok(table) => table,
            Err(e) => return super::util::report_error(e),
        };
        let (mdb, table) = table_owner.handle_and_def();
        let columns: Vec<_> = table
            .columns
            .iter()
            .map(|col| ImportColumn {
                col_num: col.col_num,
                is_fixed: col.is_fixed,
                col_type: col.col_type,
                size: col.col_size,
            })
            .collect();
        if !mdb_read_indices(mdb, table) {
            return 1;
        }
        mdb_rewind_table(table);

        /*
         * open the CSV file and read any header rows
         */
        let csv_path = &args.rest[2];
        let in_file = match File::open(csv_path) {
            Ok(f) => f,
            Err(_) => {
                eprintln!("Can not open file {}", csv_path);
                return 1;
            }
        };
        let mut in_reader = BufReader::new(in_file);
        let mut line = Vec::new();
        let mut row = 0usize;
        let mut fields = Vec::with_capacity(columns.len());
        loop {
            line.clear();
            match in_reader.read_until(b'\n', &mut line) {
                Ok(0) if row < (header_rows.max(0) as usize) => {
                    eprintln!("Missing header row");
                    return 1;
                }
                Ok(0) => break,
                Ok(_) => row += 1,
                Err(err) => {
                    eprintln!("Import input error: {err}");
                    return 1;
                }
            }
            if row <= header_rows.max(0) as usize {
                continue;
            }
            while matches!(line.last(), Some(b'\r' | b'\n')) {
                line.pop();
            }
            fields.clear();
            for (i, raw) in line.split(|c| delimiter.contains(c)).enumerate() {
                let Some(col) = columns.get(i) else {
                    eprintln!("Number of columns in file exceeds number in table.");
                    return 1;
                };
                let Some(field) = convert_field(mdb, col, raw) else {
                    eprintln!("Format error in column {} at row {row}", i + 1);
                    return 1;
                };
                fields.push(field);
            }
            if fields.len() != columns.len() {
                eprintln!(
                    "Row has {} columns, but table has {}",
                    fields.len(),
                    columns.len()
                );
                return 1;
            }
            if mdb_insert_row(mdb, table, fields.len() as i32, &fields) == 0 {
                eprintln!("Aborting import at row {row}");
                return 1;
            }
        }
        drop(in_reader);

        0
    }
}

struct ImportColumn {
    col_num: i32,
    is_fixed: u8,
    col_type: i32,
    size: i32,
}

fn convert_field(mdb: &mut MdbHandle, col: &ImportColumn, raw: &[u8]) -> Option<MdbField> {
    let mut field = MdbField {
        colnum: col.col_num,
        is_fixed: col.is_fixed,
        is_null: u8::from(raw.is_empty()),
        ..Default::default()
    };
    if raw.is_empty() {
        if col.is_fixed != 0 {
            field.siz = col.size;
        }
        return Some(field);
    }
    let value = raw
        .strip_prefix(b"\"")
        .and_then(|s| s.strip_suffix(b"\""))
        .unwrap_or(raw);
    let text = std::str::from_utf8(value).ok()?;
    use std::io::Write;
    writeln!(std::io::stdout(), "field = {text}").ok()?;
    let bytes = match col.col_type {
        MDB_TEXT => encode_text(mdb, value, col.size)?,
        MDB_BYTE | MDB_INT | MDB_LONGINT => {
            // The import utility reads integers in base 16.
            let hex = text.trim_start();
            let digits = hex
                .strip_prefix("0x")
                .or_else(|| hex.strip_prefix("0X"))
                .unwrap_or(hex);
            let v = i64::from_str_radix(digits, 16).ok()?;
            match col.col_type {
                MDB_BYTE => vec![u8::try_from(v).ok()?],
                MDB_INT if (i16::MIN as i64..=u16::MAX as i64).contains(&v) => {
                    (v as i16).to_le_bytes().to_vec()
                }
                MDB_LONGINT if (i32::MIN as i64..=u32::MAX as i64).contains(&v) => {
                    (v as i32).to_le_bytes().to_vec()
                }
                _ => return None,
            }
        }
        MDB_BOOL if matches!(value, b"1" | b"0") => {
            field.is_null = u8::from(value == b"0");
            Vec::new()
        }
        _ => return None,
    };
    field.siz = i32::try_from(bytes.len()).ok()?;
    field.value = MdbValue::Binary(bytes);
    Some(field)
}

pub(super) fn encode_text(mdb: &mut MdbHandle, value: &[u8], size: i32) -> Option<Vec<u8>> {
    let width = if mdb.fmt.pg_size == 2048 { 1 } else { 2 };
    let text = std::str::from_utf8(value).ok()?;
    if text.encode_utf16().count().checked_mul(width)? > usize::try_from(size).ok()? {
        return None;
    }
    let mut out = vec![0; value.len().checked_mul(2)?.checked_add(2)?];
    let n = usize::try_from(mdb_ascii2unicode(mdb, value, &mut out)).ok()?;
    if !value.is_empty() && n == 0 {
        return None;
    }
    out.truncate(n);
    Some(out)
}
