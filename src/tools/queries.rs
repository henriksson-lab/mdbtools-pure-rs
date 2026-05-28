//! `queries` subcommand — port of `mdb-queries` (mdbtools/src/util/mdb-queries.c).
//!
//! Lists the queries stored in a database, or dumps the SQL for a named query.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};

use crate::libmdb::data::*;
use crate::libmdb::fakeglib::*;
use crate::mdbtools::*;
use crate::safe::{Catalog, Db};

const QUERY_BIND_SIZE: usize = 200000;

/// MDB_FULL_VERSION "@PACKAGE@ v@VERSION@"
const MDB_FULL_VERSION: &str = "mdbtools v1.0.1";

const USAGE_LINE: &str = "Usage:\n  mdbtools queries [OPTION...] <file> <query name> - list or export queries from an Access database";

/// strcpy(dst, src) — copies src bytes plus NUL terminator into dst.
fn cstrcpy(dst: &mut [c_char], src: &[u8]) {
    for (i, &b) in src.iter().enumerate() {
        dst[i] = b as c_char;
    }
    dst[src.len()] = 0;
}

/// strcat(dst, src) — appends src to dst (which is NUL-terminated).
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

/// Helper: build a mutable slice spanning the bind buffer for `&mut [c_char]`-taking helpers.
/// SAFETY: caller asserts `p` points to an allocation of at least `QUERY_BIND_SIZE` bytes.
unsafe fn buf_mut<'a>(p: *mut c_char) -> &'a mut [c_char] {
    std::slice::from_raw_parts_mut(p, QUERY_BIND_SIZE)
}

fn bind_buffer(size: usize) -> Box<[c_char]> {
    vec![0; size].into_boxed_slice()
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
        let delimiter: *mut c_char = match &delimiter_cs {
            Some(cs) => cs.as_ptr() as *mut c_char,
            None => std::ptr::null_mut(),
        };

        // variables for the msysqueries table
        let mut attribute_buf = bind_buffer(bind_size);
        let mut expression_buf = bind_buffer(bind_size);
        let mut flag_buf = bind_buffer(bind_size);
        let mut name1_buf = bind_buffer(bind_size);
        let mut name2_buf = bind_buffer(bind_size);
        let mut objectid_buf = bind_buffer(bind_size);
        let mut order_buf = bind_buffer(bind_size);
        let attribute = attribute_buf.as_mut_ptr();
        let expression = expression_buf.as_mut_ptr();
        let flag = flag_buf.as_mut_ptr();
        let name1 = name1_buf.as_mut_ptr();
        let name2 = name2_buf.as_mut_ptr();
        let objectid = objectid_buf.as_mut_ptr();
        let order = order_buf.as_mut_ptr();

        //variables for the generation of sql
        let mut sql_tables_buf = bind_buffer(bind_size);
        let mut sql_predicate_buf = bind_buffer(bind_size);
        let mut sql_columns_buf = bind_buffer(bind_size);
        let mut sql_where_buf = bind_buffer(bind_size);
        let mut sql_sorting_buf = bind_buffer(bind_size);
        let sql_tables = sql_tables_buf.as_mut_ptr();
        let sql_predicate = sql_predicate_buf.as_mut_ptr();
        let sql_columns = sql_columns_buf.as_mut_ptr();
        let sql_where = sql_where_buf.as_mut_ptr();
        let sql_sorting = sql_sorting_buf.as_mut_ptr();
        // The strcmp(...,"")==0 checks below require these to start empty.
        // Match the well-defined start state explicitly.
        *sql_tables.add(0) = 0;
        *sql_predicate.add(0) = 0;
        *sql_columns.add(0) = 0;
        *sql_where.add(0) = 0;
        *sql_sorting.add(0) = 0;
        let mut flagint: c_int;
        let _ = (name2, order);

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

            mdb_bind_column_by_name(
                table,
                c"Attribute".as_ptr() as *mut gchar,
                attribute as *mut c_void,
                std::ptr::null_mut(),
            );
            mdb_bind_column_by_name(
                table,
                c"Expression".as_ptr() as *mut gchar,
                expression as *mut c_void,
                std::ptr::null_mut(),
            );
            mdb_bind_column_by_name(
                table,
                c"Flag".as_ptr() as *mut gchar,
                flag as *mut c_void,
                std::ptr::null_mut(),
            );
            mdb_bind_column_by_name(
                table,
                c"Name1".as_ptr() as *mut gchar,
                name1 as *mut c_void,
                std::ptr::null_mut(),
            );
            mdb_bind_column_by_name(
                table,
                c"Name2".as_ptr() as *mut gchar,
                name2 as *mut c_void,
                std::ptr::null_mut(),
            );
            mdb_bind_column_by_name(
                table,
                c"ObjectId".as_ptr() as *mut gchar,
                objectid as *mut c_void,
                std::ptr::null_mut(),
            );
            mdb_bind_column_by_name(
                table,
                c"Order".as_ptr() as *mut gchar,
                order as *mut c_void,
                std::ptr::null_mut(),
            );

            mdb_rewind_table(table);

            while mdb_fetch_row(table) != 0 {
                if query_id.as_c_str() == CStr::from_ptr(objectid) {
                    flagint = catoi(CStr::from_ptr(flag).to_bytes());
                    //we have a row for our query
                    match catoi(CStr::from_ptr(attribute).to_bytes()) {
                        3 => {
                            // predicate
                            if flagint & 0x30 != 0 {
                                cstrcpy(buf_mut(sql_predicate), b" TOP ");
                                cstrcat(buf_mut(sql_predicate), CStr::from_ptr(name1).to_bytes());
                                if flagint & 0x20 != 0 {
                                    cstrcat(buf_mut(sql_predicate), b" PERCENT");
                                }
                            } else if flagint & 0x8 != 0 {
                                cstrcpy(buf_mut(sql_predicate), b" DISTINCTROW");
                            } else if flagint & 0x2 != 0 {
                                cstrcpy(buf_mut(sql_predicate), b" DISTINCT");
                            }
                        }
                        5 => {
                            // table name
                            if *sql_tables != 0 {
                                cstrcat(buf_mut(sql_tables), b",");
                            }
                            // sprintf("[%s]", name1) at end of sql_tables.
                            let name1_bytes = CStr::from_ptr(name1).to_bytes();
                            let tables_slice = buf_mut(sql_tables);
                            let mut dlen = 0usize;
                            while tables_slice[dlen] != 0 {
                                dlen += 1;
                            }
                            tables_slice[dlen] = b'[' as c_char;
                            for (i, &b) in name1_bytes.iter().enumerate() {
                                tables_slice[dlen + 1 + i] = b as c_char;
                            }
                            tables_slice[dlen + 1 + name1_bytes.len()] = b']' as c_char;
                            tables_slice[dlen + 2 + name1_bytes.len()] = 0;
                        }
                        6 => {
                            // column name
                            let expr_bytes = CStr::from_ptr(expression).to_bytes();
                            if *sql_columns == 0 {
                                cstrcpy(buf_mut(sql_columns), expr_bytes);
                            } else {
                                cstrcat(buf_mut(sql_columns), b",");
                                cstrcat(buf_mut(sql_columns), expr_bytes);
                            }
                        }
                        7 => {
                            // join/relationship where clause
                        }
                        8 => {
                            // where clause
                            cstrcpy(buf_mut(sql_where), CStr::from_ptr(expression).to_bytes());
                        }
                        11 => {
                            // sorting
                            if *sql_sorting == 0 {
                                cstrcpy(buf_mut(sql_sorting), b"ORDER BY ");
                                cstrcat(
                                    buf_mut(sql_sorting),
                                    CStr::from_ptr(expression).to_bytes(),
                                );
                                if CStr::from_ptr(name1) == c"D" {
                                    cstrcat(buf_mut(sql_sorting), b" DESCENDING");
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }

            /* print out the sql statement */
            // Use to_string_lossy on each C buffer for %s emission.
            let pred = CStr::from_ptr(sql_predicate).to_string_lossy();
            let cols = CStr::from_ptr(sql_columns).to_string_lossy();
            let tabs = CStr::from_ptr(sql_tables).to_string_lossy();
            let sortv = CStr::from_ptr(sql_sorting).to_string_lossy();
            if *sql_where == 0 {
                println!("SELECT{} {} FROM {} {}", pred, cols, tabs, sortv);
            } else {
                let wh = CStr::from_ptr(sql_where).to_string_lossy();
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
    let mut id_buf = bind_buffer(bind_size);
    let mut name_buf = bind_buffer(bind_size);
    let id = id_buf.as_mut_ptr();
    let name = name_buf.as_mut_ptr();

    let table_owner = db.read_table("MSysObjects")?;
    let table = table_owner.as_raw();

    let mut result = None;
    mdb_bind_column_by_name(
        table,
        c"Id".as_ptr() as *mut gchar,
        id as *mut c_void,
        std::ptr::null_mut(),
    );
    mdb_bind_column_by_name(
        table,
        c"Name".as_ptr() as *mut gchar,
        name as *mut c_void,
        std::ptr::null_mut(),
    );

    mdb_rewind_table(table);

    while mdb_fetch_row(table) != 0 {
        if CStr::from_ptr(query) == CStr::from_ptr(name) {
            result = Some(CStr::from_ptr(id).to_owned());
            break;
        }
    }

    result
}
