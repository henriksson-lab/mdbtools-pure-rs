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
// `g_malloc0` / `g_free` / `g_ascii_strcasecmp` come from fakeglib via the
// glob import above; no shadowing wrappers are needed.

/// Inline strlen of a NUL-terminated C string.
#[inline]
unsafe fn r_strlen(p: *const c_char) -> usize {
    let mut n = 0usize;
    while *p.add(n) != 0 { n += 1; }
    n
}

/// Inline strchr: find first occurrence of byte `c` in NUL-terminated `s`.
#[inline]
unsafe fn r_strchr(s: *const c_char, c: c_int) -> *mut c_char {
    let target = c as u8;
    let mut i = 0usize;
    loop {
        let b = *s.add(i) as u8;
        if b == target {
            return s.add(i) as *mut c_char;
        }
        if b == 0 {
            return std::ptr::null_mut();
        }
        i += 1;
    }
}

/// Inline strstr: find `needle` substring in `haystack`. Returns pointer
/// into `haystack` or null.
#[inline]
unsafe fn r_strstr(haystack: *const c_char, needle: *const c_char) -> *mut c_char {
    let nlen = r_strlen(needle);
    if nlen == 0 {
        return haystack as *mut c_char;
    }
    let mut i = 0usize;
    while *haystack.add(i) != 0 {
        let mut j = 0usize;
        while j < nlen
            && *haystack.add(i + j) != 0
            && *haystack.add(i + j) == *needle.add(j)
        {
            j += 1;
        }
        if j == nlen {
            return haystack.add(i) as *mut c_char;
        }
        i += 1;
    }
    std::ptr::null_mut()
}

/// Inline strcmp of two NUL-terminated C strings.
#[inline]
unsafe fn r_strcmp(a: *const c_char, b: *const c_char) -> c_int {
    let mut i = 0usize;
    loop {
        let ca = *a.add(i) as u8;
        let cb = *b.add(i) as u8;
        if ca != cb {
            return ca as c_int - cb as c_int;
        }
        if ca == 0 {
            return 0;
        }
        i += 1;
    }
}

/// Lenient atoi/atol: skip leading whitespace, optional sign, parse base-10
/// digits, stop at first non-digit. Matches the C `atoi`/`atol` behaviour
/// the parser relies on (no error reporting; returns 0 on no digits).
#[inline]
unsafe fn r_atol(p: *const c_char) -> c_long {
    let mut i = 0usize;
    // skip ASCII whitespace
    while matches!(*p.add(i) as u8, b' ' | b'\t' | b'\n' | b'\r' | b'\x0b' | b'\x0c') {
        i += 1;
    }
    let mut neg = false;
    match *p.add(i) as u8 {
        b'+' => i += 1,
        b'-' => { neg = true; i += 1; }
        _ => {}
    }
    let mut v: c_long = 0;
    while (*p.add(i) as u8).is_ascii_digit() {
        v = v.wrapping_mul(10).wrapping_add(((*p.add(i) as u8) - b'0') as c_long);
        i += 1;
    }
    if neg { -v } else { v }
}

#[inline]
unsafe fn r_atoi(p: *const c_char) -> c_int {
    r_atol(p) as c_int
}

/// Lenient strtod for the subset of inputs the SQL parser feeds us:
/// optional sign, digits, optional fractional part, optional exponent.
/// Matches `libc::strtod` on success for these forms; returns 0.0 on no
/// parseable digits.
#[inline]
unsafe fn r_strtod(p: *const c_char) -> f64 {
    let len = r_strlen(p);
    let bytes = std::slice::from_raw_parts(p as *const u8, len);
    // Trim leading ASCII whitespace.
    let mut start = 0usize;
    while start < bytes.len()
        && matches!(bytes[start], b' ' | b'\t' | b'\n' | b'\r' | b'\x0b' | b'\x0c')
    {
        start += 1;
    }
    // Find the longest prefix that parses as a float per Rust's parser,
    // mirroring strtod's "consume as much as you can" behaviour. The SQL
    // parser only feeds simple decimal forms here, so a single try with
    // the whole tail is sufficient; if that fails, walk back one char at
    // a time.
    let mut end = bytes.len();
    while end > start {
        if let Ok(s) = std::str::from_utf8(&bytes[start..end]) {
            if let Ok(v) = s.parse::<f64>() {
                return v;
            }
        }
        end -= 1;
    }
    0.0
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
    let sql = &*sql;
    if sql.error_msg[0] != 0 { 1 } else { 0 }
}

/// #define mdb_sql_last_error(sql) ((sql)->error_msg)
pub unsafe fn mdb_sql_last_error(sql: *mut MdbSQL) -> *mut c_char {
    let sql = &mut *sql;
    sql.error_msg.as_mut_ptr()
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

/// Format a C-style printf format string with the SQL parser's variadic
/// argument pack into a Rust `String`. Supports the subset of conversions
/// actually used by the callers in this file:
///   `%s`  - NUL-terminated C string pointer
///   `%d` / `%i` - signed integer (pointer-sized)
///   `%lf` - floating point ("%lf" with default precision = 6 like printf)
///   `%c`  - char
///   `%%`  - literal `%`
/// Width / precision modifiers are accepted; `%.*s` honours its first vararg
/// as the precision (matching mdb_sql_add_sarg's use).
unsafe fn vformat_c(fmt: *const c_char, varargs: &[*const c_void]) -> String {
    let mut out = String::new();
    let mut i = 0usize;
    let mut argi = 0usize;
    while *fmt.add(i) != 0 {
        let c = *fmt.add(i) as u8;
        if c != b'%' {
            out.push(c as char);
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        // flags
        while matches!(*fmt.add(i) as u8, b'-' | b'+' | b' ' | b'#' | b'0') {
            i += 1;
        }
        // width
        let mut width: Option<usize> = None;
        if *fmt.add(i) as u8 == b'*' {
            let w = varargs.get(argi).copied().unwrap_or(std::ptr::null()) as isize;
            argi += 1;
            if w >= 0 {
                width = Some(w as usize);
            }
            i += 1;
        } else {
            let mut w = 0usize;
            let mut any = false;
            while (*fmt.add(i) as u8).is_ascii_digit() {
                w = w * 10 + ((*fmt.add(i) as u8) - b'0') as usize;
                any = true;
                i += 1;
            }
            if any { width = Some(w); }
        }
        // precision
        let mut precision: Option<usize> = None;
        if *fmt.add(i) as u8 == b'.' {
            i += 1;
            if *fmt.add(i) as u8 == b'*' {
                let p = varargs.get(argi).copied().unwrap_or(std::ptr::null()) as isize;
                argi += 1;
                if p >= 0 {
                    precision = Some(p as usize);
                }
                i += 1;
            } else {
                let mut p = 0usize;
                let mut any = false;
                while (*fmt.add(i) as u8).is_ascii_digit() {
                    p = p * 10 + ((*fmt.add(i) as u8) - b'0') as usize;
                    any = true;
                    i += 1;
                }
                if any { precision = Some(p); }
            }
        }
        // length modifier (l, ll, h, hh, z, j, t, L) – accept and ignore
        while matches!(*fmt.add(i) as u8, b'l' | b'h' | b'z' | b'j' | b't' | b'L') {
            i += 1;
        }
        let spec = *fmt.add(i) as u8;
        if spec == 0 {
            for k in start..i {
                out.push(*fmt.add(k) as u8 as char);
            }
            break;
        }
        i += 1;
        let arg = varargs.get(argi).copied().unwrap_or(std::ptr::null());
        match spec {
            b'%' => out.push('%'),
            b's' => {
                let p = arg as *const c_char;
                let mut text = String::new();
                if p.is_null() {
                    text.push_str("(null)");
                } else {
                    let mut k = 0usize;
                    while *p.add(k) != 0 {
                        text.push(*p.add(k) as u8 as char);
                        k += 1;
                    }
                }
                let s = match precision {
                    Some(prec) if prec < text.len() => &text[..prec],
                    _ => &text[..],
                };
                match width {
                    Some(w) if w > s.len() => {
                        out.push_str(&" ".repeat(w - s.len()));
                        out.push_str(s);
                    }
                    _ => out.push_str(s),
                }
                argi += 1;
            }
            b'd' | b'i' => {
                let v = arg as isize;
                out.push_str(&v.to_string());
                argi += 1;
            }
            b'u' => {
                let v = arg as usize;
                out.push_str(&v.to_string());
                argi += 1;
            }
            b'x' => {
                out.push_str(&format!("{:x}", arg as usize));
                argi += 1;
            }
            b'X' => {
                out.push_str(&format!("{:X}", arg as usize));
                argi += 1;
            }
            b'c' => {
                out.push((arg as usize as u8) as char);
                argi += 1;
            }
            b'f' | b'g' | b'e' | b'F' | b'G' | b'E' => {
                // Floating-point conversions can't be passed through a
                // pointer-sized varargs vector portably; the only float
                // formatter the SQL engine relies on is in
                // `mdb_sql_strptime`, which formats via Rust directly.
                // Echo the format spec literally if we ever hit one.
                for k in start..i {
                    out.push(*fmt.add(k) as u8 as char);
                }
                argi += 1;
            }
            _ => {
                for k in start..i {
                    out.push(*fmt.add(k) as u8 as char);
                }
            }
        }
    }
    out
}

/// Copy a Rust string into a fixed-size NUL-terminated C buffer with
/// snprintf-like truncation semantics.
unsafe fn write_into_cbuf(dst: *mut c_char, dst_size: usize, s: &str) {
    if dst_size == 0 {
        return;
    }
    let bytes = s.as_bytes();
    let max = dst_size - 1;
    let n = bytes.len().min(max);
    for k in 0..n {
        *dst.add(k) = bytes[k] as c_char;
    }
    *dst.add(n) = 0;
}

/// void mdb_sql_error(MdbSQL* sql, const char* fmt, ...)
// variadic in C; best-effort faithful translation. The original uses vsnprintf
// to format the variadic args into sql->error_msg, then prints it to stderr.
pub unsafe fn mdb_sql_error(sql: *mut MdbSQL, fmt: *const c_char, varargs: &[*const c_void]) {
    let s: &mut MdbSQL = &mut *sql;
    let buf = s.error_msg.as_mut_ptr();
    let size = std::mem::size_of_val(&s.error_msg);
    let formatted = vformat_c(fmt, varargs);
    write_into_cbuf(buf, size, &formatted);

    // The C code does `fprintf(stderr, "%s\n", buf)`. Use the (possibly
    // truncated) NUL-terminated buffer contents.
    let nul_pos = (0..size).take_while(|&k| *buf.add(k) != 0).count();
    let bytes = std::slice::from_raw_parts(buf as *const u8, nul_pos);
    eprintln!("{}", std::str::from_utf8(bytes).unwrap_or(""));
}

/// MdbSQL *mdb_sql_init()
pub unsafe fn mdb_sql_init() -> *mut MdbSQL {
    let sql = g_malloc0(std::mem::size_of::<MdbSQL>()) as *mut MdbSQL;
    {
        let s: &mut MdbSQL = &mut *sql;
        s.columns = g_ptr_array_new();
        s.tables = g_ptr_array_new();
        s.bound_values = g_ptr_array_new();
        s.sarg_tree = std::ptr::null_mut();
        s.sarg_stack = std::ptr::null_mut();
        s.max_rows = -1;
        s.limit = -1;
        s.limit_percent = 0;
    }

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

    {
        let s: &mut MdbSQL = &mut *sql;
        s.error_msg[0] = b'\0' as c_char;
    }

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
    let s: &mut MdbSQL = &mut *sql;
    s.max_rows = maxrow as c_long;
}

/// static void mdb_sql_free_columns(GPtrArray *columns)
unsafe fn mdb_sql_free_columns(columns: *mut GPtrArray) {
    if columns.is_null() {
        return;
    }
    for i in 0..(*columns).len {
        let c = g_ptr_array_index(columns, i as usize) as *mut MdbSQLColumn;
        g_free((*c).name as *mut c_void);
        g_free(c as *mut c_void);
    }
    g_ptr_array_free(columns, TRUE);
}

/// static void mdb_sql_free_tables(GPtrArray *tables)
unsafe fn mdb_sql_free_tables(tables: *mut GPtrArray) {
    if tables.is_null() {
        return;
    }
    for i in 0..(*tables).len {
        let t = g_ptr_array_index(tables, i as usize) as *mut MdbSQLTable;
        g_free((*t).name as *mut c_void);
        g_free(t as *mut c_void);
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
    if (*sql).mdb.is_null() && r_strstr(db_name, c".mdb".as_ptr()).is_null() {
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
    let (left, right, parent) = {
        let t: &MdbSargNode = &*tree;
        (t.left, t.right, t.parent)
    };
    if !left.is_null() {
        mdb_sql_free_tree(left);
    }
    if !right.is_null() {
        mdb_sql_free_tree(right);
    }
    if !parent.is_null() {
        g_free(parent);
    }
    g_free(tree as *mut c_void);
}

/// void mdb_sql_push_node(MdbSQL *sql, MdbSargNode *node)
pub unsafe fn mdb_sql_push_node(sql: *mut MdbSQL, node: *mut MdbSargNode) {
    let s: &mut MdbSQL = &mut *sql;
    s.sarg_stack = g_list_append(s.sarg_stack, node as *mut c_void);
    /*
     * Tree builds from bottom to top, so we should be left with
     * the correct tree root when done
     */
    s.sarg_tree = node;
}

/// MdbSargNode *mdb_sql_pop_node(MdbSQL *sql)
pub unsafe fn mdb_sql_pop_node(sql: *mut MdbSQL) -> *mut MdbSargNode {
    let s: &mut MdbSQL = &mut *sql;
    let glist: *mut GList = g_list_last(s.sarg_stack);
    if glist.is_null() {
        return std::ptr::null_mut();
    }

    let node: *mut MdbSargNode = (*glist).data as *mut MdbSargNode;
    s.sarg_stack = g_list_remove(s.sarg_stack, node as *mut c_void);
    node
}

/// void mdb_sql_add_not(MdbSQL *sql)
pub unsafe fn mdb_sql_add_not(sql: *mut MdbSQL) {
    let left: *mut MdbSargNode = mdb_sql_pop_node(sql);
    if left.is_null() {
        mdb_sql_error(sql, c"parse error near 'NOT'".as_ptr(), &[]);
        mdb_sql_reset(sql);
        return;
    }
    let node = mdb_sql_alloc_node();
    {
        let n: &mut MdbSargNode = &mut *node;
        n.op = MDB_NOT;
        n.left = left;
    }
    mdb_sql_push_node(sql, node);
}

/// void mdb_sql_add_or(MdbSQL *sql)
pub unsafe fn mdb_sql_add_or(sql: *mut MdbSQL) {
    let left: *mut MdbSargNode = mdb_sql_pop_node(sql);
    let right: *mut MdbSargNode = mdb_sql_pop_node(sql);
    if left.is_null() || right.is_null() {
        mdb_sql_error(sql, c"parse error near 'OR'".as_ptr(), &[]);
        mdb_sql_reset(sql);
        return;
    }
    let node = mdb_sql_alloc_node();
    {
        let n: &mut MdbSargNode = &mut *node;
        n.op = MDB_OR;
        n.left = left;
        n.right = right;
    }
    mdb_sql_push_node(sql, node);
}

/// void mdb_sql_add_and(MdbSQL *sql)
pub unsafe fn mdb_sql_add_and(sql: *mut MdbSQL) {
    let left: *mut MdbSargNode = mdb_sql_pop_node(sql);
    let right: *mut MdbSargNode = mdb_sql_pop_node(sql);
    if left.is_null() || right.is_null() {
        mdb_sql_error(sql, c"parse error near 'AND'".as_ptr(), &[]);
        mdb_sql_reset(sql);
        return;
    }
    let node = mdb_sql_alloc_node();
    {
        let n: &mut MdbSargNode = &mut *node;
        n.op = MDB_AND;
        n.left = left;
        n.right = right;
    }
    mdb_sql_push_node(sql, node);
}

/// Render `(*node).value.s` (a NUL-terminated C byte buffer) as a UTF-8
/// best-effort `String` for human display.
unsafe fn cstr_lossy(p: *const c_char) -> String {
    let mut s = String::new();
    let mut k = 0usize;
    while *p.add(k) != 0 {
        s.push(*p.add(k) as u8 as char);
        k += 1;
    }
    s
}

/// void mdb_sql_dump_node(MdbSargNode *node, int level)
pub unsafe fn mdb_sql_dump_node(node: *mut MdbSargNode, level: c_int) {
    let mylevel = level + 1;

    if level == 0 {
        print!("root  ");
    }
    for _ in 0..mylevel {
        print!("--->");
    }
    let n: &MdbSargNode = &*node;
    match n.op {
        MDB_OR => {
            println!(" or");
        }
        MDB_AND => {
            println!(" and");
        }
        MDB_NOT => {
            println!(" not");
        }
        MDB_LT => {
            println!(" < {}", n.value.i);
        }
        MDB_GT => {
            println!(" > {}", n.value.i);
        }
        MDB_LIKE => {
            println!(" like {}", cstr_lossy(n.value.s.as_ptr()));
        }
        MDB_ILIKE => {
            println!(" ilike {}", cstr_lossy(n.value.s.as_ptr()));
        }
        MDB_EQUAL => {
            println!(" = {}", n.value.i);
        }
        _ => {}
    }
    let left = n.left;
    let right = n.right;
    if !left.is_null() {
        print!("left  ");
        mdb_sql_dump_node(left, mylevel);
    }
    if !right.is_null() {
        print!("right ");
        mdb_sql_dump_node(right, mylevel);
    }
}

/// Hand-rolled `strptime` for the conversions used by the SQL engine.
/// Supports a useful subset of POSIX strptime directives:
///   %Y - 4-digit year
///   %y - 2-digit year (00-68 -> 2000+, 69-99 -> 1900+)
///   %m - month (1-12)
///   %d - day of month (1-31)
///   %H - hour (0-23)
///   %M - minute (0-59)
///   %S - second (0-60)
///   %%  - literal '%'
/// Literal characters in `format` must match `data` byte-for-byte (a
/// single space in the format matches one or more whitespace bytes in
/// data, mirroring POSIX).
/// On success `*tm` is populated and `Ok(())` is returned; on parse
/// failure `Err(())` is returned and `*tm` is left as the C `tm` zero
/// initialiser the caller supplied.
unsafe fn r_strptime(data: *const c_char, format: *const c_char, tm: *mut Tm) -> Result<(), ()> {
    let mut di = 0usize;
    let mut fi = 0usize;
    loop {
        let fc = *format.add(fi) as u8;
        if fc == 0 {
            break;
        }
        let dc = *data.add(di) as u8;
        if fc == b'%' {
            fi += 1;
            let spec = *format.add(fi) as u8;
            if spec == 0 {
                // dangling '%' — treat as no-match
                return Err(());
            }
            fi += 1;
            match spec {
                b'%' => {
                    if dc != b'%' {
                        return Err(());
                    }
                    di += 1;
                }
                b'Y' => {
                    let (val, n) = read_uint(data, di, 4);
                    if n == 0 { return Err(()); }
                    (*tm).tm_year = val as i32 - 1900;
                    di += n;
                }
                b'y' => {
                    let (val, n) = read_uint(data, di, 2);
                    if n == 0 { return Err(()); }
                    let yr = if val < 69 { 2000 + val } else { 1900 + val };
                    (*tm).tm_year = yr as i32 - 1900;
                    di += n;
                }
                b'm' => {
                    let (val, n) = read_uint(data, di, 2);
                    if n == 0 || val < 1 || val > 12 { return Err(()); }
                    (*tm).tm_mon = val as i32 - 1;
                    di += n;
                }
                b'd' | b'e' => {
                    let (val, n) = read_uint(data, di, 2);
                    if n == 0 || val < 1 || val > 31 { return Err(()); }
                    (*tm).tm_mday = val as i32;
                    di += n;
                }
                b'H' => {
                    let (val, n) = read_uint(data, di, 2);
                    if n == 0 || val > 23 { return Err(()); }
                    (*tm).tm_hour = val as i32;
                    di += n;
                }
                b'M' => {
                    let (val, n) = read_uint(data, di, 2);
                    if n == 0 || val > 59 { return Err(()); }
                    (*tm).tm_min = val as i32;
                    di += n;
                }
                b'S' => {
                    let (val, n) = read_uint(data, di, 2);
                    if n == 0 || val > 60 { return Err(()); }
                    (*tm).tm_sec = val as i32;
                    di += n;
                }
                _ => {
                    // Unsupported directive; conservatively bail.
                    return Err(());
                }
            }
        } else if fc == b' ' {
            // POSIX: any whitespace in fmt matches any (possibly empty)
            // whitespace run in data. Match every ASCII whitespace byte
            // we see in data.
            fi += 1;
            while matches!(*data.add(di) as u8, b' ' | b'\t' | b'\n' | b'\r' | b'\x0b' | b'\x0c') {
                di += 1;
            }
        } else {
            if dc != fc {
                return Err(());
            }
            di += 1;
            fi += 1;
        }
    }
    Ok(())
}

/// Convert a 64-bit UNIX timestamp (seconds since 1970-01-01 00:00:00 UTC)
/// into a `Tm`, mirroring `gmtime_r`. Only populates the date/time
/// fields the SQL engine actually consumes (tm_year, tm_mon, tm_mday,
/// tm_hour, tm_min, tm_sec). Handles the full positive and negative
/// timestamp range via day-of-epoch arithmetic.
unsafe fn unix_to_tm(t: i64, tm: *mut Tm) {
    let secs_per_day: i64 = 86400;
    let mut days = t.div_euclid(secs_per_day);
    let mut tod = t.rem_euclid(secs_per_day);
    if tod < 0 {
        tod += secs_per_day;
        days -= 1;
    }
    (*tm).tm_sec = (tod % 60) as i32;
    (*tm).tm_min = ((tod / 60) % 60) as i32;
    (*tm).tm_hour = ((tod / 3600) % 24) as i32;

    // Days since 1970-01-01 -> calendar date using Howard Hinnant's
    // civil_from_days algorithm.
    let z = days + 719468;
    let era = if z >= 0 { z / 146097 } else { (z - 146096) / 146097 };
    let doe = (z - era * 146097) as u64; // [0, 146096]
    let yoe = (doe - doe/1460 + doe/36524 - doe/146096) / 365; // [0, 399]
    let y = yoe as i64 + era * 400;
    let doy = doe - (365*yoe + yoe/4 - yoe/100); // [0, 365]
    let mp = (5*doy + 2) / 153; // [0, 11]
    let d = doy - (153*mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = if m <= 2 { y + 1 } else { y };
    (*tm).tm_year = (year - 1900) as i32;
    (*tm).tm_mon = (m as i32) - 1;
    (*tm).tm_mday = d as i32;
}

/// Read up to `max` ASCII decimal digits starting at `data[off]`. Returns
/// `(value, consumed_count)`; `consumed_count == 0` if no digit was read.
unsafe fn read_uint(data: *const c_char, off: usize, max: usize) -> (u32, usize) {
    let mut v: u32 = 0;
    let mut n: usize = 0;
    while n < max {
        let b = *data.add(off + n) as u8;
        if !b.is_ascii_digit() {
            break;
        }
        v = v * 10 + (b - b'0') as u32;
        n += 1;
    }
    (v, n)
}

/// char *mdb_sql_strptime(MdbSQL *sql, char *data, char *format)
/* Parses date format specifier into JET date representation (double) */
pub unsafe fn mdb_sql_strptime(sql: *mut MdbSQL, mut data: *mut c_char, mut format: *mut c_char) -> *mut c_char {
    let mut p: *mut c_char;
    let pszDate: *mut c_char;
    let mut tm: Tm = Tm::default();
    let mut date: f64 = 0.0;

    if *data != b'\'' as c_char || {
        p = data.add(r_strlen(data) - 1);
        *p != b'\'' as c_char
    } {
        mdb_sql_error(sql, c"First parameter of strptime (data) must be a string.".as_ptr(), &[]);
        mdb_sql_reset(sql);
        return std::ptr::null_mut();
    }
    *p = 0;
    data = data.add(1);
    if *format != b'\'' as c_char || {
        p = format.add(r_strlen(format) - 1);
        *p != b'\'' as c_char
    } {
        mdb_sql_error(sql, c"Second parameter of strptime (format) must be a string.".as_ptr(), &[]);
        mdb_sql_reset(sql);
        return std::ptr::null_mut();
    }
    *p = 0;
    format = format.add(1);
    if r_strptime(data, format, &mut tm).is_err() {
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
    pszDate = g_malloc(16) as *mut c_char;
    if !pszDate.is_null() {
        // C builds with the system locale's decimal point in mind and
        // forces '.' after the fact. Rust's `{:.6}` always emits '.'.
        let s = format!("{:.6}", date);
        let bytes = s.as_bytes();
        let max = 15usize;
        let n = bytes.len().min(max);
        for k in 0..n {
            *pszDate.add(k) = bytes[k] as c_char;
        }
        *pszDate.add(n) = 0;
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

    if *const1 == b'\'' as c_char && *const2 == b'\'' as c_char {
        value = r_strcmp(const1, const2) as c_long;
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
        val1 = r_atol(const1);
        val2 = r_atol(const2);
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
    let node: *mut MdbSargNode = mdb_sql_alloc_node();
    {
        let n: &mut MdbSargNode = &mut *node;
        n.op = MDB_EQUAL;
        n.col = std::ptr::null_mut();
        n.value.i = if compar != 0 { 1 } else { 0 };
    }
    mdb_sql_push_node(sql, node);
    0
}

/// int mdb_sql_add_sarg(MdbSQL *sql, char *col_name, int op, char *constant)
pub unsafe fn mdb_sql_add_sarg(sql: *mut MdbSQL, col_name: *mut c_char, op: c_int, constant: *mut c_char) -> c_int {
    let node: *mut MdbSargNode = mdb_sql_alloc_node();
    {
        let n: &mut MdbSargNode = &mut *node;
        n.op = op;
        /* stash the column name until we finish with the grammar */
        n.parent = g_strdup(col_name) as *mut c_void;

        if constant.is_null() {
            /* XXX - do we need to check operator? */
            // Drop borrow before passing raw `node` ptr
        } else if *constant == b'\'' as c_char {
            // C: snprintf(node->value.s, sizeof, "%.*s", strlen(constant)-2, constant+1)
            // - skip leading quote, write up to strlen-2 bytes (i.e. the contents
            //   between the surrounding quotes), bounded by buffer size, NUL term.
            let buf_size = std::mem::size_of_val(&n.value.s);
            let body_len = r_strlen(constant).saturating_sub(2);
            let max = buf_size.saturating_sub(1).min(body_len);
            let src = constant.add(1);
            let dst = n.value.s.as_mut_ptr();
            for k in 0..max {
                *dst.add(k) = *src.add(k);
            }
            *dst.add(max) = 0;
            n.val_type = MDB_TEXT as c_uchar;
        } else {
            let p: *mut c_char = r_strchr(constant, b'.' as c_int);
            if !p.is_null() {
                // C code rewrote the dot to the locale's decimal point before
                // calling strtod; here our strtod expects '.' so the byte stays
                // as is.
                n.value.d = r_strtod(constant);
                n.val_type = MDB_DOUBLE as c_uchar;
            } else {
                n.value.i = r_atoi(constant);
                n.val_type = MDB_INT as c_uchar;
            }
        }
    }

    mdb_sql_push_node(sql, node);

    0
}

/// void mdb_sql_all_columns(MdbSQL *sql)
pub unsafe fn mdb_sql_all_columns(sql: *mut MdbSQL) {
    let s: &mut MdbSQL = &mut *sql;
    s.all_columns = 1;
}

/// void mdb_sql_sel_count(MdbSQL *sql)
pub unsafe fn mdb_sql_sel_count(sql: *mut MdbSQL) {
    let s: &mut MdbSQL = &mut *sql;
    s.sel_count = 1;
}

/// int mdb_sql_add_column(MdbSQL *sql, char *column_name)
pub unsafe fn mdb_sql_add_column(sql: *mut MdbSQL, column_name: *mut c_char) -> c_int {
    let s: &mut MdbSQL = &mut *sql;
    let c = g_malloc0(std::mem::size_of::<MdbSQLColumn>()) as *mut MdbSQLColumn;
    (*c).name = g_strdup(column_name);
    g_ptr_array_add(s.columns, c as *mut c_void);
    s.num_columns += 1;
    0
}

/// int mdb_sql_add_limit(MdbSQL *sql, char *limit, int percent)
pub unsafe fn mdb_sql_add_limit(sql: *mut MdbSQL, limit: *mut c_char, percent: c_int) -> c_int {
    let s: &mut MdbSQL = &mut *sql;
    s.limit = r_atoi(limit);
    s.limit_percent = percent;

    if s.limit_percent != 0 && (s.limit < 0 || s.limit > 100) {
        return 1;
    }

    0
}

/// int mdb_sql_get_limit(MdbSQL *sql)
pub unsafe fn mdb_sql_get_limit(sql: *mut MdbSQL) -> c_int {
    let s: &MdbSQL = &*sql;
    s.limit
}

/// int mdb_sql_add_function1(MdbSQL *sql, char *func_name, char *arg1)
pub unsafe fn mdb_sql_add_function1(_sql: *mut MdbSQL, func_name: *mut c_char, arg1: *mut c_char) -> c_int {
    // C: fprintf(stderr, "calling function %s with %s", func_name, arg1) — no
    // newline. We replicate via eprint! to keep the byte stream identical.
    eprint!("calling function {} with {}", cstr_lossy(func_name), cstr_lossy(arg1));
    0
}

/// int mdb_sql_add_table(MdbSQL *sql, char *table_name)
pub unsafe fn mdb_sql_add_table(sql: *mut MdbSQL, table_name: *mut c_char) -> c_int {
    let s: &mut MdbSQL = &mut *sql;
    let t = g_malloc0(std::mem::size_of::<MdbSQLTable>()) as *mut MdbSQLTable;
    (*t).name = g_strdup(table_name);
    (*t).alias = std::ptr::null_mut();
    g_ptr_array_add(s.tables, t as *mut c_void);
    s.num_tables += 1;
    0
}

/// void mdb_sql_dump(MdbSQL *sql)
pub unsafe fn mdb_sql_dump(sql: *mut MdbSQL) {
    let s: &MdbSQL = &*sql;
    for i in 0..s.num_columns {
        let c = &*(g_ptr_array_index(s.columns, i as usize) as *const MdbSQLColumn);
        println!("column = {}", cstr_lossy(c.name));
    }
    for i in 0..s.num_tables {
        let t = &*(g_ptr_array_index(s.tables, i as usize) as *const MdbSQLTable);
        println!("table = {}", cstr_lossy(t.name));
    }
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

    let s: &mut MdbSQL = &mut *sql;
    /* Reset columns */
    s.num_columns = 0;
    s.columns = g_ptr_array_new();

    /* Reset MdbSQL tables */
    s.num_tables = 0;
    s.tables = g_ptr_array_new();

    /* Reset bindings */
    s.bound_values = g_ptr_array_new();

    s.all_columns = 0;
    s.sel_count = 0;
    s.max_rows = -1;
    s.row_count = 0;
    s.limit = -1;
}

/// static void print_break(int sz, int first)
unsafe fn print_break(sz: c_int, first: c_int) {
    if first != 0 {
        print!("+");
    }
    for _ in 0..sz {
        print!("-");
    }
    print!("+");
}

/// static void print_value(char *v, int sz, int first)
unsafe fn print_value(v: *mut c_char, sz: c_int, first: c_int) {
    if first != 0 {
        print!("|");
    }
    let vlen = r_strlen(v) as c_int;
    for i in 0..sz {
        let ch = if i >= vlen { b' ' } else { *v.add(i as usize) as u8 };
        print!("{}", ch as char);
    }
    print!("|");
}

/// void mdb_sql_listtables(MdbSQL *sql)
pub unsafe fn mdb_sql_listtables(sql: *mut MdbSQL) {
    let mdb: *mut MdbHandle = (*sql).mdb;
    let mut fields: [MdbField; 1] = std::mem::zeroed();
    let mut row_buffer: [c_uchar; MDB_PGSIZE] = [0; MDB_PGSIZE];
    let mut tmpstr: [gchar; 100] = [0; 100];

    if mdb.is_null() {
        mdb_sql_error(sql, c"You must connect to a database first".as_ptr(), &[]);
        return;
    }
    mdb_read_catalog(mdb, MDB_TABLE);

    let ttable: *mut MdbTableDef = mdb_create_temp_table(mdb, c"#listtables".as_ptr() as *mut c_char);
    mdb_sql_add_temp_col(sql, ttable, 0, c"Tables".as_ptr() as *mut c_char, MDB_TEXT, 30, 0);

    let num_catalog = (*mdb).num_catalog;
    let catalog = (*mdb).catalog;
    /* add all user tables in catalog to list */
    for i in 0..num_catalog {
        let entry = g_ptr_array_index(catalog, i as usize) as *mut MdbCatalogEntry;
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
    }
    (*sql).cur_table = ttable;
}

/// int mdb_sql_add_temp_col(MdbSQL *sql, MdbTableDef *ttable, int col_num, char *name, int col_type, int col_size, int is_fixed)
pub unsafe fn mdb_sql_add_temp_col(sql: *mut MdbSQL, ttable: *mut MdbTableDef, col_num: c_int, name: *mut c_char, col_type: c_int, col_size: c_int, is_fixed: c_int) -> c_int {
    let mut tcol: MdbColumn = std::mem::zeroed();

    mdb_fill_temp_col(&mut tcol, name, col_size, col_type, is_fixed);
    mdb_temp_table_add_col(ttable, &mut tcol);
    mdb_sql_add_column(sql, name);
    let sqlcol: &mut MdbSQLColumn = &mut *(g_ptr_array_index((*sql).columns, col_num as usize) as *mut MdbSQLColumn);
    sqlcol.disp_size = mdb_col_disp_size(&mut tcol);

    0
}

/// void mdb_sql_describe_table(MdbSQL *sql)
pub unsafe fn mdb_sql_describe_table(sql: *mut MdbSQL) {
    let mdb: *mut MdbHandle = (*sql).mdb;
    let mut fields: [MdbField; 3] = std::mem::zeroed();
    let mut tmpstr: [c_char; 256] = [0; 256];
    let mut row_buffer: [c_uchar; MDB_PGSIZE] = [0; MDB_PGSIZE];
    let mut col_name: [gchar; 100] = [0; 100];
    let mut col_type: [gchar; 100] = [0; 100];
    let mut col_size: [gchar; 100] = [0; 100];

    if mdb.is_null() {
        mdb_sql_error(sql, c"You must connect to a database first".as_ptr(), &[]);
        return;
    }

    let sql_tab: &MdbSQLTable = &*(g_ptr_array_index((*sql).tables, 0) as *const MdbSQLTable);

    let table: *mut MdbTableDef = mdb_read_table_by_name(mdb, sql_tab.name, MDB_TABLE);
    if table.is_null() {
        mdb_sql_error(sql, c"%s is not a table in this database".as_ptr(), &[sql_tab.name as *const c_void]);
        /* the column and table names are no good now */
        mdb_sql_reset(sql);
        return;
    }

    if mdb_read_columns(table).is_null() {
        mdb_sql_error(sql, c"Could not read columns of table %s".as_ptr(), &[sql_tab.name as *const c_void]);
        /* the column and table names are no good now */
        mdb_sql_reset(sql);
        return;
    }

    let ttable: *mut MdbTableDef = mdb_create_temp_table(mdb, c"#describe".as_ptr() as *mut c_char);

    mdb_sql_add_temp_col(sql, ttable, 0, c"Column Name".as_ptr() as *mut c_char, MDB_TEXT, 30, 0);
    mdb_sql_add_temp_col(sql, ttable, 1, c"Type".as_ptr() as *mut c_char, MDB_TEXT, 20, 0);
    mdb_sql_add_temp_col(sql, ttable, 2, c"Size".as_ptr() as *mut c_char, MDB_TEXT, 10, 0);

    let num_cols = (*table).num_cols;
    let columns_arr = (*table).columns;
    for i in 0..num_cols {
        let col: *mut MdbColumn = g_ptr_array_index(columns_arr, i as usize) as *mut MdbColumn;
        let mut tmpsiz: c_int = mdb_ascii2unicode(mdb, (*col).name.as_ptr(), 0, col_name.as_mut_ptr(), std::mem::size_of_val(&col_name));
        mdb_fill_temp_field(&mut fields[0], col_name.as_mut_ptr() as *mut c_void, tmpsiz, 0, 0, 0, 0);

        // C: snprintf(tmpstr, sizeof, "%s", mdb_get_colbacktype_string(col))
        {
            let src = mdb_get_colbacktype_string(col);
            write_into_cbuf(tmpstr.as_mut_ptr(), std::mem::size_of_val(&tmpstr), &cstr_lossy(src));
        }
        tmpsiz = mdb_ascii2unicode(mdb, tmpstr.as_ptr(), 0, col_type.as_mut_ptr(), std::mem::size_of_val(&col_type));
        mdb_fill_temp_field(&mut fields[1], col_type.as_mut_ptr() as *mut c_void, tmpsiz, 0, 0, 0, 1);

        // C: snprintf(tmpstr, sizeof, "%d", col->col_size)
        write_into_cbuf(tmpstr.as_mut_ptr(), std::mem::size_of_val(&tmpstr), &(*col).col_size.to_string());
        tmpsiz = mdb_ascii2unicode(mdb, tmpstr.as_ptr(), 0, col_size.as_mut_ptr(), std::mem::size_of_val(&col_size));
        mdb_fill_temp_field(&mut fields[2], col_size.as_mut_ptr() as *mut c_void, tmpsiz, 0, 0, 0, 2);

        let row_size: c_int = mdb_pack_row(ttable, row_buffer.as_mut_ptr(), 3, fields.as_mut_ptr()) as c_int;
        mdb_add_row_to_pg(ttable, row_buffer.as_mut_ptr(), row_size);
        (*ttable).num_rows += 1;
    }

    /* the column and table names are no good now */
    //mdb_sql_reset(sql);
    (*sql).cur_table = ttable;
}

/// MdbColumn *mdb_sql_find_colbyname(MdbTableDef *table, char *name)
pub unsafe fn mdb_sql_find_colbyname(table: *mut MdbTableDef, name: *mut c_char) -> *mut MdbColumn {
    let t: &MdbTableDef = &*table;
    for i in 0..t.num_cols {
        let col = g_ptr_array_index(t.columns, i as usize) as *mut MdbColumn;
        if g_ascii_strcasecmp((*col).name.as_ptr(), name) == 0 {
            return col;
        }
    }
    std::ptr::null_mut()
}

/// int mdb_sql_find_sargcol(MdbSargNode *node, gpointer data)
pub unsafe fn mdb_sql_find_sargcol(node: *mut MdbSargNode, data: gpointer) -> c_int {
    let table: *mut MdbTableDef = data as *mut MdbTableDef;
    let n: &mut MdbSargNode = &mut *node;

    if !mdb_is_relational_op(n.op) {
        return 0;
    }
    if n.parent.is_null() {
        return 0;
    }

    let col: *mut MdbColumn = mdb_sql_find_colbyname(table, n.parent as *mut c_char);
    if !col.is_null() {
        n.col = col;
        /* Do conversion to required target value type.
         * Plain integers are UNIX timestamps for backwards compatibility of parser
         */
        if (*col).col_type == MDB_DATETIME && n.val_type as c_int == MDB_INT {
            // Hand-rolled gmtime: convert UNIX timestamp seconds into
            // a `Tm`, populating only the fields `mdb_tm_to_date`
            // reads (tm_year, tm_mon, tm_mday, tm_hour, tm_min, tm_sec).
            let mut tm: Tm = Tm::default();
            let t = n.value.i as i64;
            unix_to_tm(t, &mut tm);
            mdb_tm_to_date(&mut tm, &mut n.value.d);
            n.val_type = MDB_DOUBLE as c_uchar;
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
        // C: snprintf(tmpstr, sizeof, "%d", table->num_rows)
        write_into_cbuf(tmpstr.as_mut_ptr(), std::mem::size_of_val(&tmpstr), &(*table).num_rows.to_string());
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
        for i in 0..(*table).num_cols {
            col = g_ptr_array_index((*table).columns, i as usize) as *mut MdbColumn;
            mdb_sql_add_column(sql, (*col).name.as_mut_ptr());
        }
    }
    /* verify all specified columns exist in this table */
    for i in 0..(*sql).num_columns {
        sqlcol = g_ptr_array_index((*sql).columns, i as usize) as *mut MdbSQLColumn;
        found = 0;
        for j in 0..(*table).num_cols {
            col = g_ptr_array_index((*table).columns, j as usize) as *mut MdbColumn;
            if g_ascii_strcasecmp((*sqlcol).name, (*col).name.as_ptr()) == 0 {
                (*sqlcol).disp_size = mdb_col_disp_size(col);
                found = 1;
                break;
            }
        }
        if found == 0 {
            mdb_sql_error(sql, c"Column %s not found".as_ptr(), &[(*sqlcol).name as *const c_void]);
            mdb_index_scan_free(table);
            mdb_free_tabledef(table);
            mdb_sql_reset(sql);
            return;
        }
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
    let s: &MdbSQL = &*sql;
    if colnum <= 0 || colnum > s.num_columns as c_int {
        return -1;
    }

    /* sql columns are traditionally 1 based, so decrement colnum */
    let sqlcol = &*(g_ptr_array_index(s.columns, (colnum - 1) as usize) as *const MdbSQLColumn);
    mdb_bind_column_by_name(s.cur_table, sqlcol.name, varaddr, len_ptr)
}

/// int mdb_sql_bind_all(MdbSQL *sql)
pub unsafe fn mdb_sql_bind_all(sql: *mut MdbSQL) -> c_int {
    for i in 0..(*sql).num_columns {
        let bound_value = g_malloc0((*(*sql).mdb).bind_size);
        g_ptr_array_add((*sql).bound_values, bound_value);
        if mdb_sql_bind_column(sql, (i + 1) as c_int, bound_value, std::ptr::null_mut()) == -1 {
            mdb_sql_unbind_all(sql);
            return -1;
        }
    }
    (*sql).num_columns as c_int
}

/// void mdb_sql_unbind_all(MdbSQL *sql)
pub unsafe fn mdb_sql_unbind_all(sql: *mut MdbSQL) {
    let bound_values = (*sql).bound_values;
    let len = (*bound_values).len;
    for i in 0..len {
        g_free(g_ptr_array_index(bound_values, i as usize));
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
        let s: &mut MdbSQL = &mut *sql;
        if s.limit >= 0 && s.row_count + 1 > s.limit as c_long {
            return 0;
        }
        s.row_count += 1;
    }
    rc
}

/// void mdb_sql_dump_results(MdbSQL *sql)
pub unsafe fn mdb_sql_dump_results(sql: *mut MdbSQL) {
    let num_columns = (*sql).num_columns;
    let columns = (*sql).columns;
    let cur_table = (*sql).cur_table;
    let bound_values = (*sql).bound_values;

    /* print header */
    for j in 0..num_columns {
        let sqlcol: &MdbSQLColumn = &*(g_ptr_array_index(columns, j as usize) as *const MdbSQLColumn);
        print_break(sqlcol.disp_size, (j == 0) as c_int);
    }
    println!();
    for j in 0..num_columns {
        let sqlcol: &MdbSQLColumn = &*(g_ptr_array_index(columns, j as usize) as *const MdbSQLColumn);
        print_value(sqlcol.name, sqlcol.disp_size, (j == 0) as c_int);
    }
    println!();
    for j in 0..num_columns {
        let sqlcol: &MdbSQLColumn = &*(g_ptr_array_index(columns, j as usize) as *const MdbSQLColumn);
        print_break(sqlcol.disp_size, (j == 0) as c_int);
    }
    println!();

    /* print each row */
    while mdb_fetch_row(cur_table) != 0 {
        for j in 0..num_columns {
            let sqlcol: &MdbSQLColumn = &*(g_ptr_array_index(columns, j as usize) as *const MdbSQLColumn);
            print_value(
                g_ptr_array_index(bound_values, j as usize) as *mut c_char,
                sqlcol.disp_size,
                (j == 0) as c_int,
            );
        }
        println!();
    }

    /* footer */
    for j in 0..num_columns {
        let sqlcol: &MdbSQLColumn = &*(g_ptr_array_index(columns, j as usize) as *const MdbSQLColumn);
        print_break(sqlcol.disp_size, (j == 0) as c_int);
    }

    println!();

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
