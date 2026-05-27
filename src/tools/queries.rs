//! `queries` subcommand — port of `mdb-queries` (mdbtools/src/util/mdb-queries.c).
//!
//! Lists the queries stored in a database, or dumps the SQL for a named query.

use std::ffi::CString;
use std::os::raw::{c_char, c_int, c_void};

use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::data::*;
use crate::libmdb::table::*;
use crate::libmdb::file::*;
use crate::libmdb::catalog::*;

const QUERY_BIND_SIZE: usize = 200000;

/// MDB_FULL_VERSION "@PACKAGE@ v@VERSION@"
const MDB_FULL_VERSION: &[u8] = b"mdbtools v1.0.1\0";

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
        let mut i: u32;
        let mut mdb: *mut MdbHandle;
        let mut entry: *mut MdbCatalogEntry = std::ptr::null_mut();
        let mut sys_queries: *mut MdbCatalogEntry = std::ptr::null_mut();
        let mut temp: *mut MdbCatalogEntry;
        let mut table: *mut MdbTableDef;
        let mut list_only: c_int = if args.list { 1 } else { 0 };
        let mut found_match: c_int = 0;
        let line_break: c_int = if args.newline { 1 } else { 0 };
        let query_id: *mut c_char;
        let mut query_name: *mut c_char = std::ptr::null_mut();
        let bind_size: usize = QUERY_BIND_SIZE;

        // -d delimiter (keep a CString alive for the raw pointer)
        let delimiter_cs = args.delimiter.as_ref().map(|d| CString::new(d.as_str()).unwrap());
        let delimiter: *mut c_char = match &delimiter_cs {
            Some(cs) => cs.as_ptr() as *mut c_char,
            None => std::ptr::null_mut(),
        };

        // variables for the msysqueries table
        let attribute = libc::malloc(bind_size) as *mut c_char;
        let expression = libc::malloc(bind_size) as *mut c_char;
        let flag = libc::malloc(bind_size) as *mut c_char;
        let name1 = libc::malloc(bind_size) as *mut c_char;
        let name2 = libc::malloc(bind_size) as *mut c_char;
        let objectid = libc::malloc(bind_size) as *mut c_char;
        let order = libc::malloc(bind_size) as *mut c_char;

        //variables for the generation of sql
        let sql_tables = libc::malloc(bind_size) as *mut c_char;
        let sql_predicate = libc::malloc(bind_size) as *mut c_char;
        let sql_columns = libc::malloc(bind_size) as *mut c_char;
        let sql_where = libc::malloc(bind_size) as *mut c_char;
        let sql_sorting = libc::malloc(bind_size) as *mut c_char;
        // C uses g_malloc (uninitialized); the strcmp(...,"")==0 checks below
        // require these to start empty. Match the well-defined start state.
        *sql_tables.add(0) = 0;
        *sql_predicate.add(0) = 0;
        *sql_columns.add(0) = 0;
        *sql_where.add(0) = 0;
        *sql_sorting.add(0) = 0;
        let mut flagint: c_int;
        let _ = (name2, order);

        // Reconstruct C-style argv so the original argc-based logic is faithful.
        let mut argv_strings: Vec<CString> = vec![CString::new("mdb-queries").unwrap()];
        if let Some(f) = &args.file {
            argv_strings.push(CString::new(f.as_str()).unwrap());
        }
        if let Some(q) = &args.query_name {
            argv_strings.push(CString::new(q.as_str()).unwrap());
        }
        let mut argv_vec: Vec<*mut c_char> = argv_strings.iter().map(|a| a.as_ptr() as *mut c_char).collect();
        argv_vec.push(std::ptr::null_mut());
        let argc: c_int = argv_strings.len() as c_int;
        let argv: *mut *mut c_char = argv_vec.as_mut_ptr();

        let mut error: *mut GError = std::ptr::null_mut();

        if args.version {
            if argc > 1 {
                // help to stderr (clap usage would differ; print a faithful note)
                libc::fputs(c"Usage:\n  mdbtools queries [OPTION...] <file> <query name> - list or export queries from an Access database\n".as_ptr(), stderr_file());
            }
            libc::fprintf(stdout_file(), c"%s\n".as_ptr(), MDB_FULL_VERSION.as_ptr() as *const c_char);
            return (argc > 1) as i32;
        }

        /* let's turn list_only on if only a database filename was passed */
        if argc == 2 {
            list_only = 1;
        } else if argc == 3 {
            query_name = g_locale_to_utf8(*argv.add(2), usize::MAX, std::ptr::null_mut(), std::ptr::null_mut(), &mut error);
            if query_name.is_null() {
                libc::fprintf(stderr_file(), c"argument parsing failed: %s\n".as_ptr(), (*error).message);
                return 1;
            }
        } else {
            libc::fputs(c"Wrong number of arguments.\n\n".as_ptr(), stderr_file());
            libc::fputs(c"Usage:\n  mdbtools queries [OPTION...] <file> <query name> - list or export queries from an Access database\n".as_ptr(), stderr_file());
            return 1;
        }

        /* open the database */
        mdb = mdb_open(*argv.add(1), MdbFileFlags::MDB_NOFLAGS);
        if mdb.is_null() {
            libc::fprintf(stderr_file(), c"Couldn't open database.\n".as_ptr());
            return 1;
        }

        mdb_set_bind_size(mdb, bind_size);

        /* read the catalog */
        if mdb_read_catalog(mdb, MDB_ANY).is_null() {
            libc::fprintf(stderr_file(), c"File does not appear to be an Access database\n".as_ptr());
            return 1;
        }

        if list_only != 0 {
            mdb_list_queries(mdb, line_break, delimiter);
        } else {
            /* let's get the entry for the user specified query
               we also want to get the catalog for the MSysQueries table
               while we are here */
            i = 0;
            while i < (*mdb).num_catalog {
                temp = g_ptr_array_index((*mdb).catalog, i as usize) as *mut MdbCatalogEntry;

                if libc::strcmp((*temp).object_name.as_ptr(), query_name) == 0 {
                    entry = g_ptr_array_index((*mdb).catalog, i as usize) as *mut MdbCatalogEntry;
                    found_match = 1;
                } else if libc::strcmp((*temp).object_name.as_ptr(), c"MSysQueries".as_ptr()) == 0 {
                    sys_queries = g_ptr_array_index((*mdb).catalog, i as usize) as *mut MdbCatalogEntry;
                }
                i += 1;
            }

            if found_match != 0 {
                /* Let's get the id for the query */
                query_id = mdb_get_query_id(mdb, (*entry).object_name.as_mut_ptr());

                table = mdb_read_table(sys_queries);

                if !table.is_null() {
                    mdb_read_columns(table);

                    mdb_bind_column_by_name(table, c"Attribute".as_ptr() as *mut gchar, attribute as *mut c_void, std::ptr::null_mut());
                    mdb_bind_column_by_name(table, c"Expression".as_ptr() as *mut gchar, expression as *mut c_void, std::ptr::null_mut());
                    mdb_bind_column_by_name(table, c"Flag".as_ptr() as *mut gchar, flag as *mut c_void, std::ptr::null_mut());
                    mdb_bind_column_by_name(table, c"Name1".as_ptr() as *mut gchar, name1 as *mut c_void, std::ptr::null_mut());
                    mdb_bind_column_by_name(table, c"Name2".as_ptr() as *mut gchar, name2 as *mut c_void, std::ptr::null_mut());
                    mdb_bind_column_by_name(table, c"ObjectId".as_ptr() as *mut gchar, objectid as *mut c_void, std::ptr::null_mut());
                    mdb_bind_column_by_name(table, c"Order".as_ptr() as *mut gchar, order as *mut c_void, std::ptr::null_mut());

                    mdb_rewind_table(table);

                    while mdb_fetch_row(table) != 0 {
                        if libc::strcmp(query_id, objectid) == 0 {
                            flagint = libc::atoi(flag);
                            //we have a row for our query
                            match libc::atoi(attribute) {
                                3 => {
                                    // predicate
                                    if flagint & 0x30 != 0 {
                                        libc::strcpy(sql_predicate, c" TOP ".as_ptr());
                                        libc::strcat(sql_predicate, name1);
                                        if flagint & 0x20 != 0 {
                                            libc::strcat(sql_predicate, c" PERCENT".as_ptr());
                                        }
                                    } else if flagint & 0x8 != 0 {
                                        libc::strcpy(sql_predicate, c" DISTINCTROW".as_ptr());
                                    } else if flagint & 0x2 != 0 {
                                        libc::strcpy(sql_predicate, c" DISTINCT".as_ptr());
                                    }
                                }
                                5 => {
                                    // table name
                                    if libc::strcmp(sql_tables, c"".as_ptr()) != 0 {
                                        libc::strcat(sql_tables, c",".as_ptr());
                                    }
                                    libc::sprintf(sql_tables.add(libc::strlen(sql_tables)), c"[%s]".as_ptr(), name1);
                                }
                                6 => {
                                    // column name
                                    if libc::strcmp(sql_columns, c"".as_ptr()) == 0 {
                                        libc::strcpy(sql_columns, expression);
                                    } else {
                                        libc::strcat(sql_columns, c",".as_ptr());
                                        libc::strcat(sql_columns, expression);
                                    }
                                }
                                7 => {
                                    // join/relationship where clause
                                }
                                8 => {
                                    // where clause
                                    libc::strcpy(sql_where, expression);
                                }
                                11 => {
                                    // sorting
                                    if libc::strcmp(sql_sorting, c"".as_ptr()) == 0 {
                                        libc::strcpy(sql_sorting, c"ORDER BY ".as_ptr());
                                        libc::strcat(sql_sorting, expression);
                                        if libc::strcmp(name1, c"D".as_ptr()) == 0 {
                                            libc::strcat(sql_sorting, c" DESCENDING".as_ptr());
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }

                    /* print out the sql statement */
                    if libc::strcmp(sql_where, c"".as_ptr()) == 0 {
                        libc::fprintf(stdout_file(), c"SELECT%s %s FROM %s %s\n".as_ptr(), sql_predicate, sql_columns, sql_tables, sql_sorting);
                    } else {
                        libc::fprintf(stdout_file(), c"SELECT%s %s FROM %s WHERE %s %s\n".as_ptr(), sql_predicate, sql_columns, sql_tables, sql_where, sql_sorting);
                    }

                    mdb_free_tabledef(table);
                }
                libc::free(query_id as *mut c_void);
            } else {
                libc::fprintf(stderr_file(), c"Couldn't locate the specified query: %s\n".as_ptr(), query_name);
            }
        }

        mdb_close(mdb);
        g_free(query_name as *mut c_void);

        0
    }
}

/// void mdb_list_queries(MdbHandle *mdb, int line_break, char *delimiter)
unsafe fn mdb_list_queries(mdb: *mut MdbHandle, line_break: c_int, delimiter: *mut c_char) {
    let mut i: u32;
    let mut entry: *mut MdbCatalogEntry;

    /* loop over each entry in the catalog */
    i = 0;
    while i < (*mdb).num_catalog {
        entry = g_ptr_array_index((*mdb).catalog, i as usize) as *mut MdbCatalogEntry;

        /* if it's a query */
        if (*entry).object_type == MDB_QUERY {
            if line_break != 0 {
                libc::fprintf(stdout_file(), c"%s\n".as_ptr(), (*entry).object_name.as_ptr());
            } else if !delimiter.is_null() {
                libc::fprintf(stdout_file(), c"%s%s".as_ptr(), (*entry).object_name.as_ptr(), delimiter);
            } else {
                libc::fprintf(stdout_file(), c"%s ".as_ptr(), (*entry).object_name.as_ptr());
            }
        }
        i += 1;
    }
    if line_break == 0 {
        libc::fprintf(stdout_file(), c"\n".as_ptr());
    }
}

/// char * mdb_get_query_id(MdbHandle *mdb, char *query)
unsafe fn mdb_get_query_id(mdb: *mut MdbHandle, query: *mut c_char) -> *mut c_char {
    let mut i: u32;
    let mut entry: *mut MdbCatalogEntry = std::ptr::null_mut();
    let table: *mut MdbTableDef;
    let id = libc::malloc((*mdb).bind_size) as *mut c_char;
    let name = libc::malloc((*mdb).bind_size) as *mut c_char;

    /* loop over each entry in the catalog */
    i = 0;
    while i < (*mdb).num_catalog {
        entry = g_ptr_array_index((*mdb).catalog, i as usize) as *mut MdbCatalogEntry;

        if libc::strcmp((*entry).object_name.as_ptr(), c"MSysObjects".as_ptr()) == 0 {
            break;
        }
        i += 1;
    }

    table = mdb_read_table(entry);

    if !table.is_null() {
        mdb_read_columns(table);

        mdb_bind_column_by_name(table, c"Id".as_ptr() as *mut gchar, id as *mut c_void, std::ptr::null_mut());
        mdb_bind_column_by_name(table, c"Name".as_ptr() as *mut gchar, name as *mut c_void, std::ptr::null_mut());

        mdb_rewind_table(table);

        while mdb_fetch_row(table) != 0 {
            if libc::strcmp(query, name) == 0 {
                break;
            }
        }
        mdb_free_tabledef(table);
    }

    libc::free(name as *mut c_void);

    id
}
