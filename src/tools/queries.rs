//! `queries` subcommand — port of `mdb-queries` (mdbtools/src/util/mdb-queries.c).
//!
//! Lists the queries stored in a database, or dumps the SQL for a named query.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};

use crate::libmdb::data::*;
use crate::libmdb::fakeglib::*;
use crate::mdbtools::*;
use crate::safe::{Catalog, Db};
use crate::tools::util::{cstr_append, cstr_bytes, cstr_copy, cstring_ptr_or_null, RawBuffer};

const QUERY_BIND_SIZE: usize = 200000;

/// MDB_FULL_VERSION "@PACKAGE@ v@VERSION@"
const MDB_FULL_VERSION: &str = "mdbtools v1.0.1";

const USAGE_LINE: &str = "Usage:\n  mdbtools queries [OPTION...] <file> <query name> - list or export queries from an Access database";

/// lenient atoi: parse optional sign, leading decimal digits.
fn catoi(s: &[u8]) -> i32 {
    let mut i = 0usize;
    while i < s.len() && s[i].is_ascii_whitespace() {
        i += 1;
    }
    let mut neg = false;
    if i < s.len() && s[i] == b'-' {
        neg = true;
        i += 1;
    } else if i < s.len() && s[i] == b'+' {
        i += 1;
    }
    let mut v: i64 = 0;
    while i < s.len() && s[i].is_ascii_digit() {
        v = v.saturating_mul(10).saturating_add((s[i] - b'0') as i64);
        i += 1;
    }
    let v = if neg { -v } else { v };
    v as i32
}

struct QueryFields {
    attribute: RawBuffer,
    expression: RawBuffer,
    flag: RawBuffer,
    name1: RawBuffer,
    name2: RawBuffer,
    objectid: RawBuffer,
    order: RawBuffer,
}

impl QueryFields {
    fn new(size: usize) -> Self {
        Self {
            attribute: RawBuffer::new(size),
            expression: RawBuffer::new(size),
            flag: RawBuffer::new(size),
            name1: RawBuffer::new(size),
            name2: RawBuffer::new(size),
            objectid: RawBuffer::new(size),
            order: RawBuffer::new(size),
        }
    }
}

struct SqlParts {
    tables: RawBuffer,
    predicate: RawBuffer,
    columns: RawBuffer,
    where_clause: RawBuffer,
    sorting: RawBuffer,
}

impl SqlParts {
    fn new(size: usize) -> Self {
        Self {
            tables: RawBuffer::new(size),
            predicate: RawBuffer::new(size),
            columns: RawBuffer::new(size),
            where_clause: RawBuffer::new(size),
            sorting: RawBuffer::new(size),
        }
    }
}

/// `mdb-queries [options] <file> [query name]`
///
/// Original GOption flags (mdb-queries.c):
///   -L/--list, -1/--newline, -d/--delimiter <delim>, --version
#[derive(clap::Args, Debug)]
#[command(
    about = "list or export queries from an Access database",
    // mdb-queries.c does not use -h/-V as real flags, but its --version is a
    // plain long-only flag printing the mdbtools version (NOT clap's auto one);
    // disable clap's auto --version so our manual `version` flag matches.
    disable_version_flag = true
)]
pub struct Args {
    /// List queries in the database (default if no query name is passed)
    #[arg(short = 'L', long = "list")]
    list: bool,

    /// Use newline as the delimiter (used in conjunction with listing)
    #[arg(short = '1', long = "newline")]
    newline: bool,

    /// Specify delimiter to use
    #[arg(short = 'd', long = "delimiter", value_name = "delim")]
    delimiter: Option<String>,

    /// Show mdbtools version and exit
    #[arg(long = "version")]
    version: bool,

    /// Database file
    #[arg(value_name = "file")]
    file: Option<String>,

    /// Query name to export (omit to list)
    #[arg(value_name = "query name")]
    query_name: Option<String>,
}

pub fn run(args: Args) -> i32 {
    unsafe {
        let mut list_only: c_int = if args.list { 1 } else { 0 };
        let line_break: c_int = if args.newline { 1 } else { 0 };
        let mut query_name_cs: Option<CString> = None;
        let bind_size: usize = QUERY_BIND_SIZE;

        // -d delimiter (keep a CString alive for the raw pointer)
        let delimiter_cs = args
            .delimiter
            .as_ref()
            .map(|d| CString::new(d.as_str()).unwrap());
        let delimiter = cstring_ptr_or_null(&delimiter_cs);

        let mut fields = QueryFields::new(bind_size);
        let mut sql = SqlParts::new(bind_size);
        let attribute = fields.attribute.as_mut_c_char();
        let expression = fields.expression.as_mut_c_char();
        let flag = fields.flag.as_mut_c_char();
        let name1 = fields.name1.as_mut_c_char();
        let objectid = fields.objectid.as_mut_c_char();
        let mut flagint: c_int;

        // The original counts argc (program name + positionals). With clap the
        // program name is dropped, so argc == 1 + number of positionals present.
        let file_cs = args
            .file
            .as_ref()
            .map(|f| CString::new(f.as_str()).unwrap());
        let query_cs = args
            .query_name
            .as_ref()
            .map(|q| CString::new(q.as_str()).unwrap());
        let argc: c_int = 1 + file_cs.is_some() as c_int + query_cs.is_some() as c_int;

        if args.version {
            if argc > 1 {
                // help to stderr (clap usage would differ; print a faithful note)
                eprintln!("{}", USAGE_LINE);
            }
            println!("{}", MDB_FULL_VERSION);
            return (argc > 1) as i32;
        }

        /* let's turn list_only on if only a database filename was passed */
        if argc == 2 {
            list_only = 1;
        } else if argc == 3 {
            query_name_cs = query_cs;
        } else {
            eprint!("Wrong number of arguments.\n\n");
            eprintln!("{}", USAGE_LINE);
            return 1;
        }

        /* open the database */
        let mut db = match Db::open(args.file.as_ref().unwrap()) {
            Ok(db) => db,
            Err(_) => {
                eprintln!("Couldn't open database.");
                return 1;
            }
        };
        let mdb = db.as_raw();

        mdb_set_bind_size(mdb, bind_size);

        /* read the catalog */
        let catalog = match db.read_catalog(MDB_ANY) {
            Some(catalog) => catalog,
            None => {
                eprintln!("File does not appear to be an Access database");
                return 1;
            }
        };

        if list_only != 0 {
            list_queries(&catalog, line_break, delimiter);
        } else {
            let query_name = query_name_cs.as_ref().unwrap().as_c_str();
            /* let's get the entry for the user specified query */
            let query_object_name = catalog
                .iter()
                .find(|entry| {
                    entry.object_type() == MDB_QUERY && (*entry.as_raw()).name() == query_name
                })
                .map(|entry| CStr::from_ptr((*entry.as_raw()).object_name.as_ptr()).to_owned());

            let Some(query_object_name) = query_object_name else {
                let qn = query_name.to_string_lossy();
                eprintln!("Couldn't locate the specified query: {}", qn);
                return 0;
            };

            drop(catalog);

            /* Let's get the id for the query */
            let Some(query_id) = mdb_get_query_id(&mut db, query_object_name.as_ptr()) else {
                return 0;
            };

            let Some(table_owner) = db.read_table("MSysQueries") else {
                return 0;
            };
            let table = table_owner.as_raw();

            fields.attribute.bind_by_cstr(table, c"Attribute", None);
            fields.expression.bind_by_cstr(table, c"Expression", None);
            fields.flag.bind_by_cstr(table, c"Flag", None);
            fields.name1.bind_by_cstr(table, c"Name1", None);
            fields.name2.bind_by_cstr(table, c"Name2", None);
            fields.objectid.bind_by_cstr(table, c"ObjectId", None);
            fields.order.bind_by_cstr(table, c"Order", None);

            mdb_rewind_table(table);

            while mdb_fetch_row(table) != 0 {
                if query_id.as_c_str() == CStr::from_ptr(objectid) {
                    flagint = catoi(cstr_bytes(flag));
                    //we have a row for our query
                    match catoi(cstr_bytes(attribute)) {
                        3 => {
                            // predicate
                            if flagint & 0x30 != 0 {
                                cstr_copy(sql.predicate.as_mut_c_chars(), b" TOP ");
                                cstr_append(sql.predicate.as_mut_c_chars(), cstr_bytes(name1));
                                if flagint & 0x20 != 0 {
                                    cstr_append(sql.predicate.as_mut_c_chars(), b" PERCENT");
                                }
                            } else if flagint & 0x8 != 0 {
                                cstr_copy(sql.predicate.as_mut_c_chars(), b" DISTINCTROW");
                            } else if flagint & 0x2 != 0 {
                                cstr_copy(sql.predicate.as_mut_c_chars(), b" DISTINCT");
                            }
                        }
                        5 => {
                            // table name
                            if !sql.tables.is_empty_cstr() {
                                cstr_append(sql.tables.as_mut_c_chars(), b",");
                            }
                            cstr_append(sql.tables.as_mut_c_chars(), b"[");
                            cstr_append(sql.tables.as_mut_c_chars(), cstr_bytes(name1));
                            cstr_append(sql.tables.as_mut_c_chars(), b"]");
                        }
                        6 => {
                            // column name
                            let expr_bytes = cstr_bytes(expression);
                            if sql.columns.is_empty_cstr() {
                                cstr_copy(sql.columns.as_mut_c_chars(), expr_bytes);
                            } else {
                                cstr_append(sql.columns.as_mut_c_chars(), b",");
                                cstr_append(sql.columns.as_mut_c_chars(), expr_bytes);
                            }
                        }
                        7 => {
                            // join/relationship where clause
                        }
                        8 => {
                            // where clause
                            cstr_copy(sql.where_clause.as_mut_c_chars(), cstr_bytes(expression));
                        }
                        11 => {
                            // sorting
                            if sql.sorting.is_empty_cstr() {
                                cstr_copy(sql.sorting.as_mut_c_chars(), b"ORDER BY ");
                                cstr_append(sql.sorting.as_mut_c_chars(), cstr_bytes(expression));
                                if CStr::from_ptr(name1) == c"D" {
                                    cstr_append(sql.sorting.as_mut_c_chars(), b" DESCENDING");
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }

            /* print out the sql statement */
            // Use to_string_lossy on each C buffer for %s emission.
            let pred = CStr::from_ptr(sql.predicate.as_c_char()).to_string_lossy();
            let cols = CStr::from_ptr(sql.columns.as_c_char()).to_string_lossy();
            let tabs = CStr::from_ptr(sql.tables.as_c_char()).to_string_lossy();
            let sortv = CStr::from_ptr(sql.sorting.as_c_char()).to_string_lossy();
            if sql.where_clause.is_empty_cstr() {
                println!("SELECT{} {} FROM {} {}", pred, cols, tabs, sortv);
            } else {
                let wh = CStr::from_ptr(sql.where_clause.as_c_char()).to_string_lossy();
                println!(
                    "SELECT{} {} FROM {} WHERE {} {}",
                    pred, cols, tabs, wh, sortv
                );
            }
        }

        0
    }
}

/// void mdb_list_queries(MdbHandle *mdb, int line_break, char *delimiter)
unsafe fn list_queries(catalog: &Catalog<'_>, line_break: c_int, delimiter: *mut c_char) {
    for entry in catalog
        .iter()
        .filter(|entry| entry.object_type() == MDB_QUERY)
    {
        let name = entry.name();
        if line_break != 0 {
            println!("{}", name);
        } else if !delimiter.is_null() {
            let d = CStr::from_ptr(delimiter).to_string_lossy();
            print!("{}{}", name, d);
        } else {
            print!("{} ", name);
        }
    }
    if line_break == 0 {
        println!();
    }
}

/// char * mdb_get_query_id(MdbHandle *mdb, char *query)
unsafe fn mdb_get_query_id(db: &mut Db, query: *const c_char) -> Option<CString> {
    let mdb = db.as_raw();
    let bind_size = (*mdb).bind_size;
    let mut id = RawBuffer::new(bind_size);
    let mut name = RawBuffer::new(bind_size);

    let table_owner = db.read_table("MSysObjects")?;
    let table = table_owner.as_raw();

    let mut result = None;
    id.bind_by_cstr(table, c"Id", None);
    name.bind_by_cstr(table, c"Name", None);

    mdb_rewind_table(table);

    while mdb_fetch_row(table) != 0 {
        if CStr::from_ptr(query) == CStr::from_ptr(name.as_c_char()) {
            result = Some(CStr::from_ptr(id.as_c_char()).to_owned());
            break;
        }
    }

    result
}
