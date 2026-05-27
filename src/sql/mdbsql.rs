//! Translation of `include/mdbsql.h` + `src/sql/mdbsql.c` - the SQL engine.

use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
use crate::libmdb::catalog::*;
use crate::libmdb::table::*;
use crate::libmdb::data::*;
use crate::libmdb::backend::*;
use crate::libmdb::sargs::*;
use crate::libmdb::index::*;
use crate::libmdb::like::*;
use crate::libmdb::worktable::*;
use crate::libmdb::write::*;
use crate::libmdb::iconv::*;
use std::os::raw::{c_char, c_int, c_long, c_uchar, c_uint, c_void};

/* ------------------------------------------------------------------ */
/* local glib-ish helpers not present in fakeglib                      */
/* ------------------------------------------------------------------ */
unsafe fn g_malloc0(size: usize) -> *mut c_void {
    libc::calloc(1, size)
}
unsafe fn g_free(ptr: *mut c_void) {
    libc::free(ptr)
}
unsafe fn g_ascii_strcasecmp(s1: *const c_char, s2: *const c_char) -> c_int {
    libc::strcasecmp(s1, s2)
}
unsafe fn stderr_ptr() -> *mut libc::FILE {
    extern "C" {
        static mut stderr: *mut libc::FILE;
    }
    stderr
}
unsafe fn stdout_ptr() -> *mut libc::FILE {
    extern "C" {
        static mut stdout: *mut libc::FILE;
    }
    stdout
}

/// `#define mdb_is_relational_op(x)` from mdbtools.h
#[inline]
fn mdb_is_relational_op(x: c_int) -> bool {
    x == MDB_EQUAL
        || x == MDB_GT
        || x == MDB_LT
        || x == MDB_GTEQ
        || x == MDB_LTEQ
        || x == MDB_NEQ
        || x == MDB_LIKE
        || x == MDB_ILIKE
        || x == MDB_ISNULL
        || x == MDB_NOTNULL
}

/// typedef struct MdbSQL { ... } MdbSQL;
#[repr(C)]
pub struct MdbSQL {
    pub mdb: *mut MdbHandle,
    pub all_columns: c_int,
    pub sel_count: c_int,
    pub num_columns: c_uint,
    pub columns: *mut GPtrArray,
    pub num_tables: c_uint,
    pub tables: *mut GPtrArray,
    pub cur_table: *mut MdbTableDef,
    pub sarg_tree: *mut MdbSargNode,
    pub sarg_stack: *mut GList,
    pub bound_values: *mut GPtrArray,
    pub kludge_ttable_pg: *mut c_uchar,
    pub max_rows: c_long,
    pub error_msg: [c_char; 1024],
    pub limit: c_int,
    pub limit_percent: c_int,
    pub row_count: c_long,
}

/// typedef struct { ... } MdbSQLColumn;
#[repr(C)]
pub struct MdbSQLColumn {
    pub name: *mut c_char,
    pub disp_size: c_int,
    /// if !NULL then cp parameter to here
    pub bind_addr: *mut c_void,
    pub bind_type: c_int,
    pub bind_len: *mut c_int,
    pub bind_max: c_int,
}

/// typedef struct { ... } MdbSQLTable;
#[repr(C)]
pub struct MdbSQLTable {
    pub name: *mut c_char,
    pub alias: *mut c_char,
}

/// typedef struct { ... } MdbSQLSarg;
#[repr(C)]
pub struct MdbSQLSarg {
    pub col_name: *mut c_char,
    pub sarg: *mut MdbSarg,
}

/// #define mdb_sql_has_error(sql) ((sql)->error_msg[0] ? 1 : 0)
pub unsafe fn mdb_sql_has_error(sql: *mut MdbSQL) -> c_int {
    if (*sql).error_msg[0] != 0 { 1 } else { 0 }
}

/// #define mdb_sql_last_error(sql) ((sql)->error_msg)
pub unsafe fn mdb_sql_last_error(sql: *mut MdbSQL) -> *mut c_char {
    (*sql).error_msg.as_mut_ptr()
}

/// int yyparse (struct sql_context*)
///
/// The canonical implementation lives in `crate::sql::parser`.  This wrapper
/// keeps the historical name available from `mdbsql`; `parse_sql` calls the
/// real entry point directly (it owns the lexer it must hand over).
pub unsafe fn yyparse(sql: *mut MdbSQL, lexer: crate::sql::lexer::Lexer) -> c_int {
    crate::sql::parser::yyparse(sql, lexer)
}

/// static MdbSargNode * mdb_sql_alloc_node(void)
unsafe fn mdb_sql_alloc_node() -> *mut MdbSargNode {
    g_malloc0(std::mem::size_of::<MdbSargNode>()) as *mut MdbSargNode
}

/// void mdb_sql_error(MdbSQL* sql, const char* fmt, ...)
// variadic in C; best-effort faithful translation. The original uses vsnprintf
// to format the variadic args into sql->error_msg, then prints it to stderr.
pub unsafe fn mdb_sql_error(sql: *mut MdbSQL, fmt: *const c_char, varargs: &[*const c_void]) {
    // Format into sql->error_msg, emulating vsnprintf via snprintf with the
    // collected variadic arguments.
    let buf = (*sql).error_msg.as_mut_ptr();
    let size = std::mem::size_of_val(&(*sql).error_msg);
    match varargs.len() {
        0 => {
            libc::snprintf(buf, size, fmt);
        }
        1 => {
            libc::snprintf(buf, size, fmt, varargs[0]);
        }
        2 => {
            libc::snprintf(buf, size, fmt, varargs[0], varargs[1]);
        }
        _ => {
            libc::snprintf(buf, size, fmt, varargs[0], varargs[1], varargs[2]);
        }
    }

    libc::fprintf(stderr_ptr(), c"%s\n".as_ptr(), buf);
}

/// MdbSQL *mdb_sql_init()
pub unsafe fn mdb_sql_init() -> *mut MdbSQL {
    let sql = g_malloc0(std::mem::size_of::<MdbSQL>()) as *mut MdbSQL;
    (*sql).columns = g_ptr_array_new();
    (*sql).tables = g_ptr_array_new();
    (*sql).bound_values = g_ptr_array_new();
    (*sql).sarg_tree = std::ptr::null_mut();
    (*sql).sarg_stack = std::ptr::null_mut();
    (*sql).max_rows = -1;
    (*sql).limit = -1;
    (*sql).limit_percent = 0;

    sql
}

/// MdbSQL* mdb_sql_run_query (MdbSQL* sql, const gchar* querystr)
pub unsafe fn mdb_sql_run_query(sql: *mut MdbSQL, querystr: *const gchar) -> *mut MdbSQL {
    if sql.is_null() {
        return std::ptr::null_mut();
    }
    if querystr.is_null() {
        return std::ptr::null_mut();
    }

    (*sql).error_msg[0] = b'\0' as c_char;

    if parse_sql(sql, querystr) != 0 {
        /* end unsafe */
        mdb_sql_error(sql, c"Could not parse '%s' command".as_ptr(), &[querystr as *const c_void]);
        mdb_sql_reset(sql);
        return std::ptr::null_mut();
    }

    if (*sql).cur_table.is_null() {
        /* Invalid column name? (should get caught by mdb_sql_select,
         * but it appeared to happen anyway with 0.5) */
        mdb_sql_error(sql, c"Got no result for '%s' command".as_ptr(), &[querystr as *const c_void]);
        return std::ptr::null_mut();
    }

    if mdb_sql_bind_all(sql) == -1 {
        mdb_sql_error(sql, c"Failed to bind columns for '%s' command".as_ptr(), &[querystr as *const c_void]);
        return std::ptr::null_mut();
    }

    sql
}

/// void mdb_sql_set_maxrow(MdbSQL *sql, int maxrow)
pub unsafe fn mdb_sql_set_maxrow(sql: *mut MdbSQL, maxrow: c_int) {
    (*sql).max_rows = maxrow as c_long;
}

/// static void mdb_sql_free_columns(GPtrArray *columns)
unsafe fn mdb_sql_free_columns(columns: *mut GPtrArray) {
    let mut i: c_int;
    if columns.is_null() {
        return;
    }
    i = 0;
    while (i as guint) < (*columns).len {
        let c = g_ptr_array_index(columns, i as usize) as *mut MdbSQLColumn;
        g_free((*c).name as *mut c_void);
        g_free(c as *mut c_void);
        i += 1;
    }
    g_ptr_array_free(columns, TRUE);
}

/// static void mdb_sql_free_tables(GPtrArray *tables)
unsafe fn mdb_sql_free_tables(tables: *mut GPtrArray) {
    let mut i: c_int;
    if tables.is_null() {
        return;
    }
    i = 0;
    while (i as guint) < (*tables).len {
        let t = g_ptr_array_index(tables, i as usize) as *mut MdbSQLTable;
        g_free((*t).name as *mut c_void);
        g_free(t as *mut c_void);
        i += 1;
    }
    g_ptr_array_free(tables, TRUE);
}

/// static void mdb_sql_free(MdbSQL *sql)
unsafe fn mdb_sql_free(sql: *mut MdbSQL) {
    /* Free MdbTableDef structures	*/
    if !(*sql).cur_table.is_null() {
        mdb_index_scan_free((*sql).cur_table);
        mdb_free_tabledef((*sql).cur_table);
        (*sql).cur_table = std::ptr::null_mut();
    }

    /* Free MdbSQLColumns and MdbSQLTables */
    mdb_sql_free_columns((*sql).columns);
    mdb_sql_free_tables((*sql).tables);

    /* Free sargs */
    if !(*sql).sarg_tree.is_null() {
        mdb_sql_free_tree((*sql).sarg_tree);
        (*sql).sarg_tree = std::ptr::null_mut();
    }

    g_list_free((*sql).sarg_stack);
    (*sql).sarg_stack = std::ptr::null_mut();

    /* Free bindings  */
    mdb_sql_unbind_all(sql);
    g_ptr_array_free((*sql).bound_values, TRUE);
}

/// void mdb_sql_close(MdbSQL *sql)
pub unsafe fn mdb_sql_close(sql: *mut MdbSQL) {
    if !(*sql).mdb.is_null() {
        mdb_close((*sql).mdb);
        (*sql).mdb = std::ptr::null_mut();
    } else {
        mdb_sql_error(sql, c"Not connected.".as_ptr(), &[]);
    }
}

/// MdbHandle *mdb_sql_open(MdbSQL *sql, char *db_name)
pub unsafe fn mdb_sql_open(sql: *mut MdbSQL, db_name: *mut c_char) -> *mut MdbHandle {
    (*sql).mdb = mdb_open(db_name, MdbFileFlags::MDB_NOFLAGS);
    if (*sql).mdb.is_null() && libc::strstr(db_name, c".mdb".as_ptr()).is_null() {
        let tmpstr = g_strconcat(db_name, &[c".mdb".as_ptr(), std::ptr::null()]);
        (*sql).mdb = mdb_open(tmpstr, MdbFileFlags::MDB_NOFLAGS);
        g_free(tmpstr as *mut c_void);
    }
    if (*sql).mdb.is_null() {
        mdb_sql_error(sql, c"Unable to locate database %s".as_ptr(), &[db_name as *const c_void]);
    }

    (*sql).mdb
}

/// void mdb_sql_free_tree(MdbSargNode *tree)
pub unsafe fn mdb_sql_free_tree(tree: *mut MdbSargNode) {
    if !(*tree).left.is_null() {
        mdb_sql_free_tree((*tree).left);
    }
    if !(*tree).right.is_null() {
        mdb_sql_free_tree((*tree).right);
    }
    if !(*tree).parent.is_null() {
        g_free((*tree).parent);
    }
    g_free(tree as *mut c_void);
}

/// void mdb_sql_push_node(MdbSQL *sql, MdbSargNode *node)
pub unsafe fn mdb_sql_push_node(sql: *mut MdbSQL, node: *mut MdbSargNode) {
    (*sql).sarg_stack = g_list_append((*sql).sarg_stack, node as *mut c_void);
    /*
     * Tree builds from bottom to top, so we should be left with
     * the correct tree root when done
     */
    (*sql).sarg_tree = node;
}

/// MdbSargNode *mdb_sql_pop_node(MdbSQL *sql)
pub unsafe fn mdb_sql_pop_node(sql: *mut MdbSQL) -> *mut MdbSargNode {
    let glist: *mut GList;
    let node: *mut MdbSargNode;

    glist = g_list_last((*sql).sarg_stack);
    if glist.is_null() {
        return std::ptr::null_mut();
    }

    node = (*glist).data as *mut MdbSargNode;
    (*sql).sarg_stack = g_list_remove((*sql).sarg_stack, node as *mut c_void);
    node
}

/// void mdb_sql_add_not(MdbSQL *sql)
pub unsafe fn mdb_sql_add_not(sql: *mut MdbSQL) {
    let node: *mut MdbSargNode;
    let left: *mut MdbSargNode;

    left = mdb_sql_pop_node(sql);
    if left.is_null() {
        mdb_sql_error(sql, c"parse error near 'NOT'".as_ptr(), &[]);
        mdb_sql_reset(sql);
        return;
    }
    node = mdb_sql_alloc_node();
    (*node).op = MDB_NOT;
    (*node).left = left;
    mdb_sql_push_node(sql, node);
}

/// void mdb_sql_add_or(MdbSQL *sql)
pub unsafe fn mdb_sql_add_or(sql: *mut MdbSQL) {
    let node: *mut MdbSargNode;
    let left: *mut MdbSargNode;
    let right: *mut MdbSargNode;

    left = mdb_sql_pop_node(sql);
    right = mdb_sql_pop_node(sql);
    if left.is_null() || right.is_null() {
        mdb_sql_error(sql, c"parse error near 'OR'".as_ptr(), &[]);
        mdb_sql_reset(sql);
        return;
    }
    node = mdb_sql_alloc_node();
    (*node).op = MDB_OR;
    (*node).left = left;
    (*node).right = right;
    mdb_sql_push_node(sql, node);
}

/// void mdb_sql_add_and(MdbSQL *sql)
pub unsafe fn mdb_sql_add_and(sql: *mut MdbSQL) {
    let node: *mut MdbSargNode;
    let left: *mut MdbSargNode;
    let right: *mut MdbSargNode;

    left = mdb_sql_pop_node(sql);
    right = mdb_sql_pop_node(sql);
    if left.is_null() || right.is_null() {
        mdb_sql_error(sql, c"parse error near 'AND'".as_ptr(), &[]);
        mdb_sql_reset(sql);
        return;
    }
    node = mdb_sql_alloc_node();
    (*node).op = MDB_AND;
    (*node).left = left;
    (*node).right = right;
    mdb_sql_push_node(sql, node);
}

/// void mdb_sql_dump_node(MdbSargNode *node, int level)
pub unsafe fn mdb_sql_dump_node(node: *mut MdbSargNode, level: c_int) {
    let mut i: c_int;
    let mylevel = level + 1;

    if level == 0 {
        libc::printf(c"root  ".as_ptr());
    }
    i = 0;
    while i < mylevel {
        libc::printf(c"--->".as_ptr());
        i += 1;
    }
    match (*node).op {
        MDB_OR => {
            libc::printf(c" or\n".as_ptr());
        }
        MDB_AND => {
            libc::printf(c" and\n".as_ptr());
        }
        MDB_NOT => {
            libc::printf(c" not\n".as_ptr());
        }
        MDB_LT => {
            libc::printf(c" < %d\n".as_ptr(), (*node).value.i);
        }
        MDB_GT => {
            libc::printf(c" > %d\n".as_ptr(), (*node).value.i);
        }
        MDB_LIKE => {
            libc::printf(c" like %s\n".as_ptr(), (*node).value.s.as_ptr());
        }
        MDB_ILIKE => {
            libc::printf(c" ilike %s\n".as_ptr(), (*node).value.s.as_ptr());
        }
        MDB_EQUAL => {
            libc::printf(c" = %d\n".as_ptr(), (*node).value.i);
        }
        _ => {}
    }
    if !(*node).left.is_null() {
        libc::printf(c"left  ".as_ptr());
        mdb_sql_dump_node((*node).left, mylevel);
    }
    if !(*node).right.is_null() {
        libc::printf(c"right ".as_ptr());
        mdb_sql_dump_node((*node).right, mylevel);
    }
}

/// char *mdb_sql_strptime(MdbSQL *sql, char *data, char *format)
/* Parses date format specifier into JET date representation (double) */
pub unsafe fn mdb_sql_strptime(sql: *mut MdbSQL, mut data: *mut c_char, mut format: *mut c_char) -> *mut c_char {
    let mut p: *mut c_char;
    let pszDate: *mut c_char;
    let mut tm: libc::tm = std::mem::zeroed();
    let mut date: f64 = 0.0;

    if *data != b'\'' as c_char || {
        p = data.add(libc::strlen(data) - 1);
        *p != b'\'' as c_char
    } {
        mdb_sql_error(sql, c"First parameter of strptime (data) must be a string.".as_ptr(), &[]);
        mdb_sql_reset(sql);
        return std::ptr::null_mut();
    }
    *p = 0;
    data = data.add(1);
    if *format != b'\'' as c_char || {
        p = format.add(libc::strlen(format) - 1);
        *p != b'\'' as c_char
    } {
        mdb_sql_error(sql, c"Second parameter of strptime (format) must be a string.".as_ptr(), &[]);
        mdb_sql_reset(sql);
        return std::ptr::null_mut();
    }
    *p = 0;
    format = format.add(1);
    if libc::strptime(data, format, &mut tm).is_null() {
        mdb_sql_error(sql, c"strptime('%s','%s') failed.".as_ptr(), &[data as *const c_void, format as *const c_void]);
        mdb_sql_reset(sql);
        return std::ptr::null_mut();
    }
    mdb_tm_to_date(&mut tm, &mut date);
    /* It seems that when just using a time offset without date in strptime,
     * we always get 1 as decimal part, een though it should be 0 for time */
    if date < 2.0 && date > 1.0 {
        date -= 1.0;
    }
    pszDate = libc::malloc(16) as *mut c_char;
    if !pszDate.is_null() {
        let cLocale = *(*libc::localeconv()).decimal_point;
        let mut p: *mut c_char;
        libc::snprintf(pszDate, 16, c"%lf".as_ptr(), date);
        if cLocale != b'.' as c_char {
            p = pszDate;
            while *p != 0 {
                if *p == cLocale {
                    *p = b'.' as c_char;
                }
                p = p.add(1);
            }
        }
    }
    pszDate
}

/// int mdb_sql_eval_expr(MdbSQL *sql, char *const1, int op, char *const2)
/* evaluate a expression involving 2 constants and add answer to the stack */
pub unsafe fn mdb_sql_eval_expr(sql: *mut MdbSQL, const1: *mut c_char, op: c_int, const2: *mut c_char) -> c_int {
    let val1: c_long;
    let val2: c_long;
    let value: c_long;
    let mut compar: c_long = 0;
    let mut illop: c_uchar = 0;
    let node: *mut MdbSargNode;

    if *const1 == b'\'' as c_char && *const2 == b'\'' as c_char {
        value = libc::strcoll(const1, const2) as c_long;
        match op {
            MDB_EQUAL => compar = if value != 0 { 0 } else { 1 },
            MDB_GT => compar = (value > 0) as c_long,
            MDB_GTEQ => compar = (value >= 0) as c_long,
            MDB_LT => compar = (value < 0) as c_long,
            MDB_LTEQ => compar = (value <= 0) as c_long,
            MDB_LIKE => compar = mdb_like_cmp(const1, const2) as c_long,
            MDB_ILIKE => compar = mdb_ilike_cmp(const1, const2) as c_long,
            MDB_NEQ => compar = if value != 0 { 1 } else { 0 },
            _ => illop = 1,
        }
    } else if *const1 != b'\'' as c_char && *const2 != b'\'' as c_char {
        val1 = libc::atol(const1);
        val2 = libc::atol(const2);
        match op {
            MDB_EQUAL => compar = (val1 == val2) as c_long,
            MDB_GT => compar = (val1 > val2) as c_long,
            MDB_GTEQ => compar = (val1 >= val2) as c_long,
            MDB_LT => compar = (val1 < val2) as c_long,
            MDB_LTEQ => compar = (val1 <= val2) as c_long,
            MDB_NEQ => compar = (val1 != val2) as c_long,
            _ => illop = 1,
        }
    } else {
        mdb_sql_error(sql, c"Comparison of strings and numbers not allowed.".as_ptr(), &[]);
        /* the column and table names are no good now */
        mdb_sql_reset(sql);
        return 1;
    }
    if illop != 0 {
        mdb_sql_error(sql, c"Illegal operator used for comparison of literals.".as_ptr(), &[]);
        /* the column and table names are no good now */
        mdb_sql_reset(sql);
        return 1;
    }
    node = mdb_sql_alloc_node();
    (*node).op = MDB_EQUAL;
    (*node).col = std::ptr::null_mut();
    (*node).value.i = if compar != 0 { 1 } else { 0 };
    mdb_sql_push_node(sql, node);
    0
}

/// int mdb_sql_add_sarg(MdbSQL *sql, char *col_name, int op, char *constant)
pub unsafe fn mdb_sql_add_sarg(sql: *mut MdbSQL, col_name: *mut c_char, op: c_int, constant: *mut c_char) -> c_int {
    let p: *mut c_char;
    let node: *mut MdbSargNode;

    node = mdb_sql_alloc_node();
    (*node).op = op;
    /* stash the column name until we finish with the grammar */
    (*node).parent = g_strdup(col_name) as *mut c_void;

    if constant.is_null() {
        /* XXX - do we need to check operator? */
        mdb_sql_push_node(sql, node);
        return 0;
    }
    /* FIX ME -- we should probably just be storing the ascii value until the
    ** column definition can be checked for validity
    */
    if *constant == b'\'' as c_char {
        libc::snprintf(
            (*node).value.s.as_mut_ptr(),
            std::mem::size_of_val(&(*node).value.s),
            c"%.*s".as_ptr(),
            (libc::strlen(constant) as c_int) - 2,
            constant.add(1),
        );
        (*node).val_type = MDB_TEXT as c_uchar;
    } else {
        p = libc::strchr(constant, b'.' as c_int);
        if !p.is_null() {
            *p = *(*libc::localeconv()).decimal_point;
            (*node).value.d = libc::strtod(constant, std::ptr::null_mut());
            (*node).val_type = MDB_DOUBLE as c_uchar;
        } else {
            (*node).value.i = libc::atoi(constant);
            (*node).val_type = MDB_INT as c_uchar;
        }
    }

    mdb_sql_push_node(sql, node);

    0
}

/// void mdb_sql_all_columns(MdbSQL *sql)
pub unsafe fn mdb_sql_all_columns(sql: *mut MdbSQL) {
    (*sql).all_columns = 1;
}

/// void mdb_sql_sel_count(MdbSQL *sql)
pub unsafe fn mdb_sql_sel_count(sql: *mut MdbSQL) {
    (*sql).sel_count = 1;
}

/// int mdb_sql_add_column(MdbSQL *sql, char *column_name)
pub unsafe fn mdb_sql_add_column(sql: *mut MdbSQL, column_name: *mut c_char) -> c_int {
    let c = g_malloc0(std::mem::size_of::<MdbSQLColumn>()) as *mut MdbSQLColumn;
    (*c).name = g_strdup(column_name);
    g_ptr_array_add((*sql).columns, c as *mut c_void);
    (*sql).num_columns += 1;
    0
}

/// int mdb_sql_add_limit(MdbSQL *sql, char *limit, int percent)
pub unsafe fn mdb_sql_add_limit(sql: *mut MdbSQL, limit: *mut c_char, percent: c_int) -> c_int {
    (*sql).limit = libc::atoi(limit);
    (*sql).limit_percent = percent;

    if (*sql).limit_percent != 0 && ((*sql).limit < 0 || (*sql).limit > 100) {
        return 1;
    }

    0
}

/// int mdb_sql_get_limit(MdbSQL *sql)
pub unsafe fn mdb_sql_get_limit(sql: *mut MdbSQL) -> c_int {
    (*sql).limit
}

/// int mdb_sql_add_function1(MdbSQL *sql, char *func_name, char *arg1)
pub unsafe fn mdb_sql_add_function1(_sql: *mut MdbSQL, func_name: *mut c_char, arg1: *mut c_char) -> c_int {
    libc::fprintf(stderr_ptr(), c"calling function %s with %s".as_ptr(), func_name, arg1);
    0
}

/// int mdb_sql_add_table(MdbSQL *sql, char *table_name)
pub unsafe fn mdb_sql_add_table(sql: *mut MdbSQL, table_name: *mut c_char) -> c_int {
    let t = g_malloc0(std::mem::size_of::<MdbSQLTable>()) as *mut MdbSQLTable;
    (*t).name = g_strdup(table_name);
    (*t).alias = std::ptr::null_mut();
    g_ptr_array_add((*sql).tables, t as *mut c_void);
    (*sql).num_tables += 1;
    0
}

/// void mdb_sql_dump(MdbSQL *sql)
pub unsafe fn mdb_sql_dump(sql: *mut MdbSQL) {
    let mut i: c_uint;
    let mut c: *mut MdbSQLColumn = std::ptr::null_mut();
    let mut t: *mut MdbSQLTable = std::ptr::null_mut();

    i = 0;
    while i < (*sql).num_columns {
        c = g_ptr_array_index((*sql).columns, i as usize) as *mut MdbSQLColumn;
        libc::printf(c"column = %s\n".as_ptr(), (*c).name);
        i += 1;
    }
    i = 0;
    while i < (*sql).num_tables {
        t = g_ptr_array_index((*sql).tables, i as usize) as *mut MdbSQLTable;
        libc::printf(c"table = %s\n".as_ptr(), (*t).name);
        i += 1;
    }
    let _ = (c, t);
}

/// void mdb_sql_exit(MdbSQL *sql)
pub unsafe fn mdb_sql_exit(sql: *mut MdbSQL) {
    mdb_sql_free(sql);
    if !(*sql).mdb.is_null() {
        mdb_close((*sql).mdb);
    }

    /* Cleanup the SQL engine object */
    g_free(sql as *mut c_void);
}

/// void mdb_sql_reset(MdbSQL *sql)
pub unsafe fn mdb_sql_reset(sql: *mut MdbSQL) {
    mdb_sql_free(sql);

    /* Reset columns */
    (*sql).num_columns = 0;
    (*sql).columns = g_ptr_array_new();

    /* Reset MdbSQL tables */
    (*sql).num_tables = 0;
    (*sql).tables = g_ptr_array_new();

    /* Reset bindings */
    (*sql).bound_values = g_ptr_array_new();

    (*sql).all_columns = 0;
    (*sql).sel_count = 0;
    (*sql).max_rows = -1;
    (*sql).row_count = 0;
    (*sql).limit = -1;
}

/// static void print_break(int sz, int first)
unsafe fn print_break(sz: c_int, first: c_int) {
    let mut i: c_int;
    if first != 0 {
        libc::fprintf(stdout_ptr(), c"+".as_ptr());
    }
    i = 0;
    while i < sz {
        libc::fprintf(stdout_ptr(), c"-".as_ptr());
        i += 1;
    }
    libc::fprintf(stdout_ptr(), c"+".as_ptr());
}

/// static void print_value(char *v, int sz, int first)
unsafe fn print_value(v: *mut c_char, sz: c_int, first: c_int) {
    let mut i: c_int;
    let vlen: c_int;

    if first != 0 {
        libc::fprintf(stdout_ptr(), c"|".as_ptr());
    }
    vlen = libc::strlen(v) as c_int;
    i = 0;
    while i < sz {
        let ch = if i >= vlen { b' ' as c_int } else { *v.add(i as usize) as c_int };
        libc::fprintf(stdout_ptr(), c"%c".as_ptr(), ch);
        i += 1;
    }
    libc::fprintf(stdout_ptr(), c"|".as_ptr());
}

/// void mdb_sql_listtables(MdbSQL *sql)
pub unsafe fn mdb_sql_listtables(sql: *mut MdbSQL) {
    let mut i: c_uint;
    let mut entry: *mut MdbCatalogEntry;
    let mdb: *mut MdbHandle = (*sql).mdb;
    let mut fields: [MdbField; 1] = std::mem::zeroed();
    let mut row_buffer: [c_uchar; MDB_PGSIZE] = [0; MDB_PGSIZE];
    // row_size and tmpsiz are declared at top in C; here they live in the loop body.
    let ttable: *mut MdbTableDef;
    let mut tmpstr: [gchar; 100] = [0; 100];

    if mdb.is_null() {
        mdb_sql_error(sql, c"You must connect to a database first".as_ptr(), &[]);
        return;
    }
    mdb_read_catalog(mdb, MDB_TABLE);

    ttable = mdb_create_temp_table(mdb, c"#listtables".as_ptr() as *mut c_char);
    mdb_sql_add_temp_col(sql, ttable, 0, c"Tables".as_ptr() as *mut c_char, MDB_TEXT, 30, 0);

    /* add all user tables in catalog to list */
    i = 0;
    while i < (*mdb).num_catalog {
        entry = g_ptr_array_index((*mdb).catalog, i as usize) as *mut MdbCatalogEntry;
        if mdb_is_user_table(entry) != 0 {
            //col = g_ptr_array_index(table->columns,0);
            let tmpsiz = mdb_ascii2unicode(
                mdb,
                (*entry).object_name.as_ptr(),
                0,
                tmpstr.as_mut_ptr(),
                std::mem::size_of_val(&tmpstr),
            );
            mdb_fill_temp_field(&mut fields[0], tmpstr.as_mut_ptr() as *mut c_void, tmpsiz, 0, 0, 0, 0);
            let row_size = mdb_pack_row(ttable, row_buffer.as_mut_ptr(), 1, fields.as_mut_ptr());
            mdb_add_row_to_pg(ttable, row_buffer.as_mut_ptr(), row_size as c_int);
            (*ttable).num_rows += 1;
        }
        i += 1;
    }
    (*sql).cur_table = ttable;
}

/// int mdb_sql_add_temp_col(MdbSQL *sql, MdbTableDef *ttable, int col_num, char *name, int col_type, int col_size, int is_fixed)
pub unsafe fn mdb_sql_add_temp_col(sql: *mut MdbSQL, ttable: *mut MdbTableDef, col_num: c_int, name: *mut c_char, col_type: c_int, col_size: c_int, is_fixed: c_int) -> c_int {
    let mut tcol: MdbColumn = std::mem::zeroed();
    let sqlcol: *mut MdbSQLColumn;

    mdb_fill_temp_col(&mut tcol, name, col_size, col_type, is_fixed);
    mdb_temp_table_add_col(ttable, &mut tcol);
    mdb_sql_add_column(sql, name);
    sqlcol = g_ptr_array_index((*sql).columns, col_num as usize) as *mut MdbSQLColumn;
    (*sqlcol).disp_size = mdb_col_disp_size(&mut tcol);

    0
}

/// void mdb_sql_describe_table(MdbSQL *sql)
pub unsafe fn mdb_sql_describe_table(sql: *mut MdbSQL) {
    let ttable: *mut MdbTableDef;
    let table: *mut MdbTableDef;
    let sql_tab: *mut MdbSQLTable;
    let mdb: *mut MdbHandle = (*sql).mdb;
    let mut col: *mut MdbColumn;
    let mut i: c_uint;
    let mut fields: [MdbField; 3] = std::mem::zeroed();
    let mut tmpstr: [c_char; 256] = [0; 256];
    let mut row_buffer: [c_uchar; MDB_PGSIZE] = [0; MDB_PGSIZE];
    let mut row_size: c_int;
    let mut col_name: [gchar; 100] = [0; 100];
    let mut col_type: [gchar; 100] = [0; 100];
    let mut col_size: [gchar; 100] = [0; 100];
    let mut tmpsiz: c_int;

    if mdb.is_null() {
        mdb_sql_error(sql, c"You must connect to a database first".as_ptr(), &[]);
        return;
    }

    sql_tab = g_ptr_array_index((*sql).tables, 0) as *mut MdbSQLTable;

    table = mdb_read_table_by_name(mdb, (*sql_tab).name, MDB_TABLE);
    if table.is_null() {
        mdb_sql_error(sql, c"%s is not a table in this database".as_ptr(), &[(*sql_tab).name as *const c_void]);
        /* the column and table names are no good now */
        mdb_sql_reset(sql);
        return;
    }

    if mdb_read_columns(table).is_null() {
        mdb_sql_error(sql, c"Could not read columns of table %s".as_ptr(), &[(*sql_tab).name as *const c_void]);
        /* the column and table names are no good now */
        mdb_sql_reset(sql);
        return;
    }

    ttable = mdb_create_temp_table(mdb, c"#describe".as_ptr() as *mut c_char);

    mdb_sql_add_temp_col(sql, ttable, 0, c"Column Name".as_ptr() as *mut c_char, MDB_TEXT, 30, 0);
    mdb_sql_add_temp_col(sql, ttable, 1, c"Type".as_ptr() as *mut c_char, MDB_TEXT, 20, 0);
    mdb_sql_add_temp_col(sql, ttable, 2, c"Size".as_ptr() as *mut c_char, MDB_TEXT, 10, 0);

    i = 0;
    while i < (*table).num_cols {
        col = g_ptr_array_index((*table).columns, i as usize) as *mut MdbColumn;
        tmpsiz = mdb_ascii2unicode(mdb, (*col).name.as_ptr(), 0, col_name.as_mut_ptr(), std::mem::size_of_val(&col_name));
        mdb_fill_temp_field(&mut fields[0], col_name.as_mut_ptr() as *mut c_void, tmpsiz, 0, 0, 0, 0);

        libc::snprintf(tmpstr.as_mut_ptr(), std::mem::size_of_val(&tmpstr), c"%s".as_ptr(), mdb_get_colbacktype_string(col));
        tmpsiz = mdb_ascii2unicode(mdb, tmpstr.as_ptr(), 0, col_type.as_mut_ptr(), std::mem::size_of_val(&col_type));
        mdb_fill_temp_field(&mut fields[1], col_type.as_mut_ptr() as *mut c_void, tmpsiz, 0, 0, 0, 1);

        libc::snprintf(tmpstr.as_mut_ptr(), std::mem::size_of_val(&tmpstr), c"%d".as_ptr(), (*col).col_size);
        tmpsiz = mdb_ascii2unicode(mdb, tmpstr.as_ptr(), 0, col_size.as_mut_ptr(), std::mem::size_of_val(&col_size));
        mdb_fill_temp_field(&mut fields[2], col_size.as_mut_ptr() as *mut c_void, tmpsiz, 0, 0, 0, 2);

        row_size = mdb_pack_row(ttable, row_buffer.as_mut_ptr(), 3, fields.as_mut_ptr()) as c_int;
        mdb_add_row_to_pg(ttable, row_buffer.as_mut_ptr(), row_size);
        (*ttable).num_rows += 1;
        i += 1;
    }

    /* the column and table names are no good now */
    //mdb_sql_reset(sql);
    (*sql).cur_table = ttable;
}

/// MdbColumn *mdb_sql_find_colbyname(MdbTableDef *table, char *name)
pub unsafe fn mdb_sql_find_colbyname(table: *mut MdbTableDef, name: *mut c_char) -> *mut MdbColumn {
    let mut i: c_uint;
    let mut col: *mut MdbColumn;

    i = 0;
    while i < (*table).num_cols {
        col = g_ptr_array_index((*table).columns, i as usize) as *mut MdbColumn;
        if g_ascii_strcasecmp((*col).name.as_ptr(), name) == 0 {
            return col;
        }
        i += 1;
    }
    std::ptr::null_mut()
}

/// int mdb_sql_find_sargcol(MdbSargNode *node, gpointer data)
pub unsafe fn mdb_sql_find_sargcol(node: *mut MdbSargNode, data: gpointer) -> c_int {
    let table: *mut MdbTableDef = data as *mut MdbTableDef;
    let col: *mut MdbColumn;

    if !mdb_is_relational_op((*node).op) {
        return 0;
    }
    if (*node).parent.is_null() {
        return 0;
    }

    col = mdb_sql_find_colbyname(table, (*node).parent as *mut c_char);
    if !col.is_null() {
        (*node).col = col;
        /* Do conversion to required target value type.
         * Plain integers are UNIX timestamps for backwards compatibility of parser
         */
        if (*col).col_type == MDB_DATETIME && (*node).val_type as c_int == MDB_INT {
            // regular gmtime on Windows uses thread-local storage
            let mut tm: libc::tm = std::mem::zeroed();
            let mut t: libc::time_t = (*node).value.i as libc::time_t;
            let tmp = libc::gmtime_r(&mut t, &mut tm);
            mdb_tm_to_date(tmp, &mut (*node).value.d);
            (*node).val_type = MDB_DOUBLE as c_uchar;
        }
    }
    0
}

/* extern "C" trampolines so these can be passed as MdbSargTreeFunc to
 * mdb_sql_walk_tree (which expects a C-ABI function pointer). */
unsafe extern "C" fn mdb_sql_find_sargcol_cb(node: *mut MdbSargNode, data: *mut c_void) -> c_int {
    mdb_sql_find_sargcol(node, data)
}
unsafe extern "C" fn mdb_find_indexable_sargs_cb(node: *mut MdbSargNode, data: *mut c_void) -> c_int {
    mdb_find_indexable_sargs(node, data)
}

/// void mdb_sql_select(MdbSQL *sql)
pub unsafe fn mdb_sql_select(sql: *mut MdbSQL) {
    let mut i: c_uint;
    let mut j: c_uint;
    let mdb: *mut MdbHandle = (*sql).mdb;
    let table: *mut MdbTableDef;
    let sql_tab: *mut MdbSQLTable;
    let mut col: *mut MdbColumn;
    let mut sqlcol: *mut MdbSQLColumn;
    let mut found: c_int = 0;

    if mdb.is_null() {
        mdb_sql_error(sql, c"You must connect to a database first".as_ptr(), &[]);
        return;
    }

    if (*sql).num_tables == 0 {
        return;
    }
    sql_tab = g_ptr_array_index((*sql).tables, 0) as *mut MdbSQLTable;

    table = mdb_read_table_by_name(mdb, (*sql_tab).name, MDB_TABLE);
    if table.is_null() {
        mdb_sql_error(sql, c"%s is not a table in this database".as_ptr(), &[(*sql_tab).name as *const c_void]);
        /* the column and table names are no good now */
        mdb_sql_reset(sql);
        return;
    }
    if mdb_read_columns(table).is_null() {
        mdb_sql_error(sql, c"Could not read columns of table %s".as_ptr(), &[(*sql_tab).name as *const c_void]);
        /* the column and table names are no good now */
        mdb_sql_reset(sql);
        return;
    }

    if (*sql).sel_count != 0 && (*sql).sarg_tree.is_null() {
        let ttable: *mut MdbTableDef = mdb_create_temp_table(mdb, c"#count".as_ptr() as *mut c_char);
        let mut tmpstr: [c_char; 32] = [0; 32];
        let mut row_cnt: [gchar; 32] = [0; 32];
        let mut row_buffer: [c_uchar; MDB_PGSIZE] = [0; MDB_PGSIZE];
        let mut fields: [MdbField; 1] = std::mem::zeroed();
        let row_size: c_int;
        let tmpsiz: c_int;

        mdb_sql_add_temp_col(sql, ttable, 0, c"count".as_ptr() as *mut c_char, MDB_TEXT, 30, 0);
        libc::snprintf(tmpstr.as_mut_ptr(), std::mem::size_of_val(&tmpstr), c"%d".as_ptr(), (*table).num_rows);
        tmpsiz = mdb_ascii2unicode(mdb, tmpstr.as_ptr(), 0, row_cnt.as_mut_ptr(), std::mem::size_of_val(&row_cnt));
        mdb_fill_temp_field(&mut fields[0], row_cnt.as_mut_ptr() as *mut c_void, tmpsiz, 0, 0, 0, 0);
        row_size = mdb_pack_row(ttable, row_buffer.as_mut_ptr(), 1, fields.as_mut_ptr()) as c_int;
        mdb_add_row_to_pg(ttable, row_buffer.as_mut_ptr(), row_size);
        (*ttable).num_rows += 1;
        (*sql).cur_table = ttable;
        mdb_free_tabledef(table);
        return;
    }

    mdb_read_indices(table);
    mdb_rewind_table(table);

    if (*sql).all_columns != 0 {
        i = 0;
        while i < (*table).num_cols {
            col = g_ptr_array_index((*table).columns, i as usize) as *mut MdbColumn;
            mdb_sql_add_column(sql, (*col).name.as_mut_ptr());
            i += 1;
        }
    }
    /* verify all specified columns exist in this table */
    i = 0;
    while i < (*sql).num_columns {
        sqlcol = g_ptr_array_index((*sql).columns, i as usize) as *mut MdbSQLColumn;
        found = 0;
        j = 0;
        while j < (*table).num_cols {
            col = g_ptr_array_index((*table).columns, j as usize) as *mut MdbColumn;
            if g_ascii_strcasecmp((*sqlcol).name, (*col).name.as_ptr()) == 0 {
                (*sqlcol).disp_size = mdb_col_disp_size(col);
                found = 1;
                break;
            }
            j += 1;
        }
        if found == 0 {
            mdb_sql_error(sql, c"Column %s not found".as_ptr(), &[(*sqlcol).name as *const c_void]);
            mdb_index_scan_free(table);
            mdb_free_tabledef(table);
            mdb_sql_reset(sql);
            return;
        }
        i += 1;
    }

    /*
     * resolve column names to MdbColumn structs
     */
    if !(*sql).sarg_tree.is_null() {
        mdb_sql_walk_tree((*sql).sarg_tree, Some(mdb_sql_find_sargcol_cb), table as gpointer);
        mdb_sql_walk_tree((*sql).sarg_tree, Some(mdb_find_indexable_sargs_cb), std::ptr::null_mut());
    }
    /*
     * move the sarg_tree.
     * XXX - this won't work when we implement joins
     */
    (*table).sarg_tree = (*sql).sarg_tree;
    (*sql).sarg_tree = std::ptr::null_mut();

    (*sql).cur_table = table;
    mdb_index_scan_init(mdb, table);

    /* We know how many rows there are, so convert limit percentage
     * to an row count */
    if (*sql).limit != -1 && (*sql).limit_percent != 0 {
        (*sql).limit = ((*table).num_rows as f64 / 100.0 * (*sql).limit as f64) as c_int;
        (*sql).limit_percent = 0;
    }

    let _ = found;
}

/// int mdb_sql_bind_column(MdbSQL *sql, int colnum, void *varaddr, int *len_ptr)
pub unsafe fn mdb_sql_bind_column(sql: *mut MdbSQL, colnum: c_int, varaddr: *mut c_void, len_ptr: *mut c_int) -> c_int {
    let sqlcol: *mut MdbSQLColumn;

    if colnum <= 0 || colnum > (*sql).num_columns as c_int {
        return -1;
    }

    /* sql columns are traditionally 1 based, so decrement colnum */
    sqlcol = g_ptr_array_index((*sql).columns, (colnum - 1) as usize) as *mut MdbSQLColumn;
    mdb_bind_column_by_name((*sql).cur_table, (*sqlcol).name, varaddr, len_ptr)
}

/// int mdb_sql_bind_all(MdbSQL *sql)
pub unsafe fn mdb_sql_bind_all(sql: *mut MdbSQL) -> c_int {
    let mut i: c_uint;
    let mut bound_value: *mut c_void;

    i = 0;
    while i < (*sql).num_columns {
        bound_value = g_malloc0((*(*sql).mdb).bind_size);
        g_ptr_array_add((*sql).bound_values, bound_value);
        if mdb_sql_bind_column(sql, (i + 1) as c_int, bound_value, std::ptr::null_mut()) == -1 {
            mdb_sql_unbind_all(sql);
            return -1;
        }
        i += 1;
    }
    (*sql).num_columns as c_int
}

/// void mdb_sql_unbind_all(MdbSQL *sql)
pub unsafe fn mdb_sql_unbind_all(sql: *mut MdbSQL) {
    let mut i: c_uint;

    i = 0;
    while i < (*(*sql).bound_values).len {
        g_free(g_ptr_array_index((*sql).bound_values, i as usize));
        i += 1;
    }
}

/*
 * mdb_sql_fetch_row is now just a wrapper around mdb_fetch_row.
 *   It is left here only for backward compatibility.
 */
/// int mdb_sql_fetch_row(MdbSQL *sql, MdbTableDef *table)
pub unsafe fn mdb_sql_fetch_row(sql: *mut MdbSQL, table: *mut MdbTableDef) -> c_int {
    let rc = mdb_fetch_row(table);
    if rc != 0 {
        if (*sql).limit >= 0 && (*sql).row_count + 1 > (*sql).limit as c_long {
            return 0;
        }
        (*sql).row_count += 1;
    }
    rc
}

/// void mdb_sql_dump_results(MdbSQL *sql)
pub unsafe fn mdb_sql_dump_results(sql: *mut MdbSQL) {
    let mut j: c_uint;
    let mut sqlcol: *mut MdbSQLColumn;

    /* print header */
    j = 0;
    while j < (*sql).num_columns {
        sqlcol = g_ptr_array_index((*sql).columns, j as usize) as *mut MdbSQLColumn;
        print_break((*sqlcol).disp_size, (j == 0) as c_int);
        j += 1;
    }
    libc::fprintf(stdout_ptr(), c"\n".as_ptr());
    j = 0;
    while j < (*sql).num_columns {
        sqlcol = g_ptr_array_index((*sql).columns, j as usize) as *mut MdbSQLColumn;
        print_value((*sqlcol).name, (*sqlcol).disp_size, (j == 0) as c_int);
        j += 1;
    }
    libc::fprintf(stdout_ptr(), c"\n".as_ptr());
    j = 0;
    while j < (*sql).num_columns {
        sqlcol = g_ptr_array_index((*sql).columns, j as usize) as *mut MdbSQLColumn;
        print_break((*sqlcol).disp_size, (j == 0) as c_int);
        j += 1;
    }
    libc::fprintf(stdout_ptr(), c"\n".as_ptr());

    /* print each row */
    while mdb_fetch_row((*sql).cur_table) != 0 {
        j = 0;
        while j < (*sql).num_columns {
            sqlcol = g_ptr_array_index((*sql).columns, j as usize) as *mut MdbSQLColumn;
            print_value(
                g_ptr_array_index((*sql).bound_values, j as usize) as *mut c_char,
                (*sqlcol).disp_size,
                (j == 0) as c_int,
            );
            j += 1;
        }
        libc::fprintf(stdout_ptr(), c"\n".as_ptr());
    }

    /* footer */
    j = 0;
    while j < (*sql).num_columns {
        sqlcol = g_ptr_array_index((*sql).columns, j as usize) as *mut MdbSQLColumn;
        print_break((*sqlcol).disp_size, (j == 0) as c_int);
        j += 1;
    }

    libc::fprintf(stdout_ptr(), c"\n".as_ptr());

    /* the column and table names are no good now */
    mdb_sql_reset(sql);
}

/// MdbSQLSarg *mdb_sql_alloc_sarg(void)
// Declared in mdbsql.h; the parser allocates a zeroed MdbSQLSarg (g_malloc0).
pub unsafe fn mdb_sql_alloc_sarg() -> *mut MdbSQLSarg {
    g_malloc0(std::mem::size_of::<MdbSQLSarg>()) as *mut MdbSQLSarg
}

/// int parse_sql(MdbSQL * mdb, const gchar* str)
///
/// Faithful port of the C epilogue body in parser.y: set up the (reentrant)
/// scanner over `str`, run `yyparse`, tear the scanner down, return the code.
/// Here the scanner (`Lexer`) is owned by the parser, so we hand it over to
/// `yyparse`, which consumes (and thereby destroys) it on return.
pub unsafe fn parse_sql(mdb: *mut MdbSQL, str: *const gchar) -> c_int {
    let lexer = crate::sql::lexer::Lexer::new(str);
    crate::sql::parser::yyparse(mdb, lexer)
}
