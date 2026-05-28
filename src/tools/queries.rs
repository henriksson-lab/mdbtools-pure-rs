//! `queries` subcommand — port of `mdb-queries` (mdbtools/src/util/mdb-queries.c).
//!
//! Lists the queries stored in a database, or dumps the SQL for a named query.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};

use crate::libmdb::catalog::*;
use crate::libmdb::data::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
use crate::libmdb::table::*;
use crate::mdbtools::*;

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
        let mdb: *mut MdbHandle;
        let mut entry: *mut MdbCatalogEntry = std::ptr::null_mut();
        let mut sys_queries: *mut MdbCatalogEntry = std::ptr::null_mut();
        let table: *mut MdbTableDef;
        let mut list_only: c_int = if args.list { 1 } else { 0 };
        let mut found_match: c_int = 0;
        let line_break: c_int = if args.newline { 1 } else { 0 };
        let query_id: *mut c_char;
        let mut query_name: *mut c_char = std::ptr::null_mut();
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
        let attribute = g_malloc(bind_size) as *mut c_char;
        let expression = g_malloc(bind_size) as *mut c_char;
        let flag = g_malloc(bind_size) as *mut c_char;
        let name1 = g_malloc(bind_size) as *mut c_char;
        let name2 = g_malloc(bind_size) as *mut c_char;
        let objectid = g_malloc(bind_size) as *mut c_char;
        let order = g_malloc(bind_size) as *mut c_char;

        //variables for the generation of sql
        let sql_tables = g_malloc(bind_size) as *mut c_char;
        let sql_predicate = g_malloc(bind_size) as *mut c_char;
        let sql_columns = g_malloc(bind_size) as *mut c_char;
        let sql_where = g_malloc(bind_size) as *mut c_char;
        let sql_sorting = g_malloc(bind_size) as *mut c_char;
        // C uses g_malloc (uninitialized); the strcmp(...,"")==0 checks below
        // require these to start empty. Match the well-defined start state.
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

        let mut error: *mut GError = std::ptr::null_mut();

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
            query_name = g_locale_to_utf8(
                query_cs.as_ref().unwrap().as_ptr() as *mut c_char,
                usize::MAX,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut error,
            );
            if query_name.is_null() {
                let msg = CStr::from_ptr((*error).message).to_string_lossy();
                eprintln!("argument parsing failed: {}", msg);
                return 1;
            }
        } else {
            eprint!("Wrong number of arguments.\n\n");
            eprintln!("{}", USAGE_LINE);
            return 1;
        }

        /* open the database */
        mdb = mdb_open(
            file_cs.as_ref().unwrap().as_ptr(),
            MdbFileFlags::MDB_NOFLAGS,
        );
        if mdb.is_null() {
            eprintln!("Couldn't open database.");
            return 1;
        }

        mdb_set_bind_size(mdb, bind_size);

        /* read the catalog */
        if mdb_read_catalog(mdb, MDB_ANY).is_null() {
            eprintln!("File does not appear to be an Access database");
            return 1;
        }

        if list_only != 0 {
            mdb_list_queries(mdb, line_break, delimiter);
        } else {
            /* let's get the entry for the user specified query
            we also want to get the catalog for the MSysQueries table
            while we are here */
            let num_catalog = (*mdb).num_catalog;
            let catalog = (*mdb).catalog;
            for i in 0..num_catalog {
                let temp = g_ptr_array_index(catalog, i as usize) as *mut MdbCatalogEntry;
                let temp_ref: &MdbCatalogEntry = &*temp;

                if temp_ref.name() == CStr::from_ptr(query_name) {
                    entry = temp;
                    found_match = 1;
                } else if temp_ref.name() == c"MSysQueries" {
                    sys_queries = temp;
                }
            }

            if found_match != 0 {
                /* Let's get the id for the query */
                query_id = mdb_get_query_id(mdb, (*entry).object_name.as_mut_ptr());

                let table_t = mdb_read_table(sys_queries);
                table = table_t;

                if !table.is_null() {
                    mdb_read_columns(table);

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
                        if CStr::from_ptr(query_id) == CStr::from_ptr(objectid) {
                            flagint = catoi(CStr::from_ptr(flag).to_bytes());
                            //we have a row for our query
                            match catoi(CStr::from_ptr(attribute).to_bytes()) {
                                3 => {
                                    // predicate
                                    if flagint & 0x30 != 0 {
                                        cstrcpy(buf_mut(sql_predicate), b" TOP ");
                                        cstrcat(
                                            buf_mut(sql_predicate),
                                            CStr::from_ptr(name1).to_bytes(),
                                        );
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
                                    cstrcpy(
                                        buf_mut(sql_where),
                                        CStr::from_ptr(expression).to_bytes(),
                                    );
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

                    mdb_free_tabledef(table);
                }
                g_free(query_id as *mut c_void);
            } else {
                let qn = CStr::from_ptr(query_name).to_string_lossy();
                eprintln!("Couldn't locate the specified query: {}", qn);
            }
        }

        mdb_close(mdb);
        g_free(query_name as *mut c_void);

        0
    }
}

/// void mdb_list_queries(MdbHandle *mdb, int line_break, char *delimiter)
unsafe fn mdb_list_queries(mdb: *mut MdbHandle, line_break: c_int, delimiter: *mut c_char) {
    /* loop over each entry in the catalog */
    let num_catalog = (*mdb).num_catalog;
    let catalog = (*mdb).catalog;
    for i in 0..num_catalog {
        let entry = g_ptr_array_index(catalog, i as usize) as *mut MdbCatalogEntry;
        let entry_ref: &MdbCatalogEntry = &*entry;

        /* if it's a query */
        if entry_ref.object_type == MDB_QUERY {
            let name = entry_ref.name_str();
            if line_break != 0 {
                println!("{}", name);
            } else if !delimiter.is_null() {
                let d = CStr::from_ptr(delimiter).to_string_lossy();
                print!("{}{}", name, d);
            } else {
                print!("{} ", name);
            }
        }
    }
    if line_break == 0 {
        println!();
    }
}

/// char * mdb_get_query_id(MdbHandle *mdb, char *query)
unsafe fn mdb_get_query_id(mdb: *mut MdbHandle, query: *mut c_char) -> *mut c_char {
    let mut entry: *mut MdbCatalogEntry = std::ptr::null_mut();
    let table: *mut MdbTableDef;
    let bind_size = (*mdb).bind_size;
    let id = g_malloc(bind_size) as *mut c_char;
    let name = g_malloc(bind_size) as *mut c_char;

    /* loop over each entry in the catalog */
    let num_catalog = (*mdb).num_catalog;
    let catalog = (*mdb).catalog;
    for i in 0..num_catalog {
        entry = g_ptr_array_index(catalog, i as usize) as *mut MdbCatalogEntry;

        if (*entry).name() == c"MSysObjects" {
            break;
        }
    }

    table = mdb_read_table(entry);

    if !table.is_null() {
        mdb_read_columns(table);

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
                break;
            }
        }
        mdb_free_tabledef(table);
    }

    g_free(name as *mut c_void);

    id
}
