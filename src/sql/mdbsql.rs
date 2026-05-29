//! Translation of `include/mdbsql.h` + `src/sql/mdbsql.c` - the SQL engine.

use crate::libmdb::backend::*;
use crate::libmdb::catalog::*;
use crate::libmdb::data::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
use crate::libmdb::iconv::*;
use crate::libmdb::index::*;
use crate::libmdb::like::*;
use crate::libmdb::sargs::*;
use crate::libmdb::table::*;
use crate::libmdb::worktable::*;
use crate::libmdb::write::*;
use crate::mdbtools::*;
use std::ffi::CStr;
use std::os::raw::{c_char, c_int, c_long, c_uchar, c_uint, c_void};

/* ------------------------------------------------------------------ */
/* local glib-ish helpers not present in fakeglib                      */
/* ------------------------------------------------------------------ */
// `g_malloc0` / `g_free` / `g_ascii_strcasecmp` come from fakeglib via the
// glob import above; no shadowing wrappers are needed.

/// Lenient atol over a byte slice: skip leading whitespace, optional sign,
/// parse base-10 digits, stop at first non-digit. Matches the C `atol`
/// behaviour the parser relies on (no error reporting; returns 0 on no
/// digits).
fn r_atol_bytes(bytes: &[u8]) -> c_long {
    let mut i = 0usize;
    // skip ASCII whitespace
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r' | b'\x0b' | b'\x0c') {
        i += 1;
    }
    let mut neg = false;
    if i < bytes.len() {
        match bytes[i] {
            b'+' => i += 1,
            b'-' => {
                neg = true;
                i += 1;
            }
            _ => {}
        }
    }
    let mut v: c_long = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        v = v.wrapping_mul(10).wrapping_add((bytes[i] - b'0') as c_long);
        i += 1;
    }
    if neg {
        -v
    } else {
        v
    }
}

#[inline]
unsafe fn cstr_bytes<'a>(p: *const c_char) -> &'a [u8] {
    CStr::from_ptr(p).to_bytes()
}

#[inline]
unsafe fn cstr_len(p: *const c_char) -> usize {
    cstr_bytes(p).len()
}

fn bytes_lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

unsafe fn dup_bytes_nul(bytes: &[u8]) -> *mut c_char {
    let dst = g_malloc(bytes.len() + 1) as *mut u8;
    if dst.is_null() {
        return std::ptr::null_mut();
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
    *dst.add(bytes.len()) = 0;
    dst.cast::<c_char>()
}

fn with_nul<T>(bytes: &[u8], f: impl FnOnce(*const c_char) -> T) -> T {
    let mut owned = Vec::with_capacity(bytes.len() + 1);
    owned.extend_from_slice(bytes);
    owned.push(0);
    f(owned.as_ptr().cast::<c_char>())
}

fn with_nul_mut<T>(bytes: &[u8], f: impl FnOnce(*mut c_char) -> T) -> T {
    let mut owned = Vec::with_capacity(bytes.len() + 1);
    owned.extend_from_slice(bytes);
    owned.push(0);
    f(owned.as_mut_ptr().cast::<c_char>())
}

/// Lenient strtod over a byte slice: optional sign, digits, optional
/// fractional part, optional exponent. Matches `libc::strtod` on success for
/// these forms; returns 0.0 on no parseable digits.
fn r_strtod_bytes(bytes: &[u8]) -> f64 {
    // Trim leading ASCII whitespace.
    let mut start = 0usize;
    while start < bytes.len()
        && matches!(
            bytes[start],
            b' ' | b'\t' | b'\n' | b'\r' | b'\x0b' | b'\x0c'
        )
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
pub struct MdbSQLColumn {
    pub name: Vec<u8>,
    pub disp_size: c_int,
    /// if !NULL then cp parameter to here
    pub bind_addr: *mut c_void,
    pub bind_type: c_int,
    pub bind_len: *mut c_int,
    pub bind_max: c_int,
}

/// typedef struct { ... } MdbSQLTable;
pub struct MdbSQLTable {
    pub name: Vec<u8>,
    pub alias: Option<Vec<u8>>,
}

impl MdbSQLColumn {
    pub fn name_bytes(&self) -> &[u8] {
        &self.name
    }

    pub fn name_string(&self) -> String {
        bytes_lossy(&self.name)
    }
}

impl MdbSQLTable {
    pub fn name_bytes(&self) -> &[u8] {
        &self.name
    }

    pub fn name_string(&self) -> String {
        bytes_lossy(&self.name)
    }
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
    if sql.error_msg[0] != 0 {
        1
    } else {
        0
    }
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
    g_new0::<MdbSargNode>()
}

/// Copy a Rust string into a fixed-size NUL-terminated C buffer (passed as
/// `&mut [u8]`) with snprintf-like truncation semantics.
fn write_into_cbuf_bytes(dst: &mut [u8], s: &str) {
    if dst.is_empty() {
        return;
    }
    let bytes = s.as_bytes();
    let max = dst.len() - 1;
    let n = bytes.len().min(max);
    dst[..n].copy_from_slice(&bytes[..n]);
    dst[n] = 0;
}

/// FFI-boundary shim around `write_into_cbuf_bytes`.
#[inline]
unsafe fn write_into_cbuf(dst: *mut c_char, dst_size: usize, s: &str) {
    if dst_size == 0 || dst.is_null() {
        return;
    }
    let buf = std::slice::from_raw_parts_mut(dst as *mut u8, dst_size);
    write_into_cbuf_bytes(buf, s);
}

/// Set `sql->error_msg` to `msg` (truncated to fit; NUL-terminated) and emit
/// the same string to stderr — direct Rust replacement for the original
/// variadic `mdb_sql_error`.
pub(crate) unsafe fn mdb_sql_set_error(sql: *mut MdbSQL, msg: &str) {
    let buf = &mut (*sql).error_msg;
    let bytes = msg.as_bytes();
    let n = bytes.len().min(buf.len() - 1);
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf.as_mut_ptr() as *mut u8, n);
    buf[n] = 0;
    eprintln!("{}", msg);
}

/// MdbSQL *mdb_sql_init()
pub unsafe fn mdb_sql_init() -> *mut MdbSQL {
    let sql = g_new0::<MdbSQL>();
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

/// MdbSQL* mdb_sql_run_query (MdbSQL* sql, const c_char* querystr)
pub unsafe fn mdb_sql_run_query(sql: *mut MdbSQL, querystr: *const c_char) -> *mut MdbSQL {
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
        mdb_sql_set_error(
            sql,
            &format!(
                "Could not parse '{}' command",
                CStr::from_ptr(querystr).to_string_lossy()
            ),
        );
        mdb_sql_reset(sql);
        return std::ptr::null_mut();
    }

    if (*sql).cur_table.is_null() {
        /* Invalid column name? (should get caught by mdb_sql_select,
         * but it appeared to happen anyway with 0.5) */
        mdb_sql_set_error(
            sql,
            &format!(
                "Got no result for '{}' command",
                CStr::from_ptr(querystr).to_string_lossy()
            ),
        );
        return std::ptr::null_mut();
    }

    if mdb_sql_bind_all(sql) == -1 {
        mdb_sql_set_error(
            sql,
            &format!(
                "Failed to bind columns for '{}' command",
                CStr::from_ptr(querystr).to_string_lossy()
            ),
        );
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
        let c = g_ptr_array_item::<MdbSQLColumn>(columns, i as usize);
        drop(Box::from_raw(c));
    }
    g_ptr_array_free(columns, TRUE);
}

/// static void mdb_sql_free_tables(GPtrArray *tables)
unsafe fn mdb_sql_free_tables(tables: *mut GPtrArray) {
    if tables.is_null() {
        return;
    }
    for i in 0..(*tables).len {
        let t = g_ptr_array_item::<MdbSQLTable>(tables, i as usize);
        drop(Box::from_raw(t));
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
        mdb_sql_set_error(sql, "Not connected.");
    }
}

/// MdbHandle *mdb_sql_open(MdbSQL *sql, char *db_name)
pub unsafe fn mdb_sql_open(sql: *mut MdbSQL, db_name: *mut c_char) -> *mut MdbHandle {
    (*sql).mdb = mdb_open(db_name, MdbFileFlags::MDB_NOFLAGS);
    let has_mdb_suffix = CStr::from_ptr(db_name)
        .to_bytes()
        .windows(4)
        .any(|w| w == b".mdb");
    if (*sql).mdb.is_null() && !has_mdb_suffix {
        let tmpstr = g_strconcat(db_name, &[c".mdb".as_ptr(), std::ptr::null()]);
        (*sql).mdb = mdb_open(tmpstr, MdbFileFlags::MDB_NOFLAGS);
        g_free(tmpstr as *mut c_void);
    }
    if (*sql).mdb.is_null() {
        mdb_sql_set_error(
            sql,
            &format!(
                "Unable to locate database {}",
                CStr::from_ptr(db_name).to_string_lossy()
            ),
        );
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
        mdb_sql_set_error(sql, "parse error near 'NOT'");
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
        mdb_sql_set_error(sql, "parse error near 'OR'");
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
        mdb_sql_set_error(sql, "parse error near 'AND'");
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
    CStr::from_ptr(p)
        .to_bytes()
        .iter()
        .map(|&b| b as char)
        .collect()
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
fn r_strptime(data: &[u8], format: &[u8], tm: &mut Tm) -> Result<(), ()> {
    let mut di = 0usize;
    let mut fi = 0usize;
    while fi < format.len() {
        let fc = format[fi];
        let dc = if di < data.len() { data[di] } else { 0 };
        if fc == b'%' {
            fi += 1;
            if fi >= format.len() {
                // dangling '%' — treat as no-match
                return Err(());
            }
            let spec = format[fi];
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
                    if n == 0 {
                        return Err(());
                    }
                    tm.tm_year = val as i32 - 1900;
                    di += n;
                }
                b'y' => {
                    let (val, n) = read_uint(data, di, 2);
                    if n == 0 {
                        return Err(());
                    }
                    let yr = if val < 69 { 2000 + val } else { 1900 + val };
                    tm.tm_year = yr as i32 - 1900;
                    di += n;
                }
                b'm' => {
                    let (val, n) = read_uint(data, di, 2);
                    if n == 0 || val < 1 || val > 12 {
                        return Err(());
                    }
                    tm.tm_mon = val as i32 - 1;
                    di += n;
                }
                b'd' | b'e' => {
                    let (val, n) = read_uint(data, di, 2);
                    if n == 0 || val < 1 || val > 31 {
                        return Err(());
                    }
                    tm.tm_mday = val as i32;
                    di += n;
                }
                b'H' => {
                    let (val, n) = read_uint(data, di, 2);
                    if n == 0 || val > 23 {
                        return Err(());
                    }
                    tm.tm_hour = val as i32;
                    di += n;
                }
                b'M' => {
                    let (val, n) = read_uint(data, di, 2);
                    if n == 0 || val > 59 {
                        return Err(());
                    }
                    tm.tm_min = val as i32;
                    di += n;
                }
                b'S' => {
                    let (val, n) = read_uint(data, di, 2);
                    if n == 0 || val > 60 {
                        return Err(());
                    }
                    tm.tm_sec = val as i32;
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
            while di < data.len()
                && matches!(data[di], b' ' | b'\t' | b'\n' | b'\r' | b'\x0b' | b'\x0c')
            {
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
    let era = if z >= 0 {
        z / 146097
    } else {
        (z - 146096) / 146097
    };
    let doe = (z - era * 146097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365; // [0, 399]
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = if m <= 2 { y + 1 } else { y };
    (*tm).tm_year = (year - 1900) as i32;
    (*tm).tm_mon = (m as i32) - 1;
    (*tm).tm_mday = d as i32;
}

/// Read up to `max` ASCII decimal digits starting at `data[off]`. Returns
/// `(value, consumed_count)`; `consumed_count == 0` if no digit was read.
fn read_uint(data: &[u8], off: usize, max: usize) -> (u32, usize) {
    let mut v: u32 = 0;
    let mut n: usize = 0;
    while n < max && off + n < data.len() {
        let b = data[off + n];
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
pub unsafe fn mdb_sql_strptime(
    sql: *mut MdbSQL,
    data: *mut c_char,
    format: *mut c_char,
) -> *mut c_char {
    match mdb_sql_strptime_bytes(sql, cstr_bytes(data), cstr_bytes(format)) {
        Some(bytes) => dup_bytes_nul(&bytes),
        None => std::ptr::null_mut(),
    }
}

pub unsafe fn mdb_sql_strptime_bytes(
    sql: *mut MdbSQL,
    data: &[u8],
    format: &[u8],
) -> Option<Vec<u8>> {
    let data = match quoted_body(data) {
        Some(body) => body,
        None => {
            mdb_sql_set_error(sql, "First parameter of strptime (data) must be a string.");
            mdb_sql_reset(sql);
            return None;
        }
    };
    let format = match quoted_body(format) {
        Some(body) => body,
        None => {
            mdb_sql_set_error(
                sql,
                "Second parameter of strptime (format) must be a string.",
            );
            mdb_sql_reset(sql);
            return None;
        }
    };
    mdb_sql_strptime_unquoted_bytes(sql, data, format)
}

unsafe fn mdb_sql_strptime_unquoted_bytes(
    sql: *mut MdbSQL,
    data_bytes: &[u8],
    format_bytes: &[u8],
) -> Option<Vec<u8>> {
    let mut tm: Tm = Tm::default();
    let mut date: f64 = 0.0;

    if r_strptime(data_bytes, format_bytes, &mut tm).is_err() {
        mdb_sql_set_error(
            sql,
            &format!(
                "strptime('{}','{}') failed.",
                bytes_lossy(data_bytes),
                bytes_lossy(format_bytes)
            ),
        );
        mdb_sql_reset(sql);
        return None;
    }
    mdb_tm_to_date(&mut tm, &mut date);
    /* It seems that when just using a time offset without date in strptime,
     * we always get 1 as decimal part, een though it should be 0 for time */
    if date < 2.0 && date > 1.0 {
        date -= 1.0;
    }
    // C builds with the system locale's decimal point in mind and forces '.'
    // after the fact. Rust's `{:.6}` always emits '.'.
    Some(format!("{:.6}", date).into_bytes())
}

fn quoted_body(bytes: &[u8]) -> Option<&[u8]> {
    bytes.strip_prefix(b"'").and_then(|b| b.strip_suffix(b"'"))
}

/// int mdb_sql_eval_expr(MdbSQL *sql, char *const1, int op, char *const2)
/* evaluate a expression involving 2 constants and add answer to the stack */
pub unsafe fn mdb_sql_eval_expr(
    sql: *mut MdbSQL,
    const1: *mut c_char,
    op: c_int,
    const2: *mut c_char,
) -> c_int {
    mdb_sql_eval_expr_bytes(sql, cstr_bytes(const1), op, cstr_bytes(const2))
}

pub unsafe fn mdb_sql_eval_expr_bytes(
    sql: *mut MdbSQL,
    const1: &[u8],
    op: c_int,
    const2: &[u8],
) -> c_int {
    let val1: c_long;
    let val2: c_long;
    let value: c_long;
    let mut compar: c_long = 0;
    let mut illop: c_uchar = 0;

    if const1.first() == Some(&b'\'') && const2.first() == Some(&b'\'') {
        use std::cmp::Ordering;
        let ord = const1.cmp(const2);
        value = match ord {
            Ordering::Less => -1,
            Ordering::Equal => 0,
            Ordering::Greater => 1,
        };
        match op {
            MDB_EQUAL => compar = if value != 0 { 0 } else { 1 },
            MDB_GT => compar = (value > 0) as c_long,
            MDB_GTEQ => compar = (value >= 0) as c_long,
            MDB_LT => compar = (value < 0) as c_long,
            MDB_LTEQ => compar = (value <= 0) as c_long,
            MDB_LIKE => {
                compar = with_nul(const1, |c1| {
                    with_nul(const2, |c2| mdb_like_cmp(c1.cast_mut(), c2.cast_mut()))
                }) as c_long
            }
            MDB_ILIKE => {
                compar = with_nul(const1, |c1| {
                    with_nul(const2, |c2| mdb_ilike_cmp(c1.cast_mut(), c2.cast_mut()))
                }) as c_long
            }
            MDB_NEQ => compar = if value != 0 { 1 } else { 0 },
            _ => illop = 1,
        }
    } else if const1.first() != Some(&b'\'') && const2.first() != Some(&b'\'') {
        val1 = r_atol_bytes(const1);
        val2 = r_atol_bytes(const2);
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
        mdb_sql_set_error(sql, "Comparison of strings and numbers not allowed.");
        /* the column and table names are no good now */
        mdb_sql_reset(sql);
        return 1;
    }
    if illop != 0 {
        mdb_sql_set_error(sql, "Illegal operator used for comparison of literals.");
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
pub unsafe fn mdb_sql_add_sarg(
    sql: *mut MdbSQL,
    col_name: *mut c_char,
    op: c_int,
    constant: *mut c_char,
) -> c_int {
    let constant = if constant.is_null() {
        None
    } else {
        Some(cstr_bytes(constant))
    };
    mdb_sql_add_sarg_bytes(sql, cstr_bytes(col_name), op, constant)
}

pub unsafe fn mdb_sql_add_sarg_bytes(
    sql: *mut MdbSQL,
    col_name: &[u8],
    op: c_int,
    constant: Option<&[u8]>,
) -> c_int {
    let node: *mut MdbSargNode = mdb_sql_alloc_node();
    {
        let n: &mut MdbSargNode = &mut *node;
        n.op = op;
        /* stash the column name until we finish with the grammar */
        n.parent = dup_bytes_nul(col_name) as *mut c_void;

        if let Some(constant) = constant {
            if constant.first() == Some(&b'\'') {
                // Copy the contents between the surrounding quotes into the
                // fixed C-compatible sarg value buffer.
                let buf_size = std::mem::size_of_val(&n.value.s);
                let body_len = constant.len().saturating_sub(2);
                let max = buf_size.saturating_sub(1).min(body_len);
                let body = constant.get(1..1 + max).unwrap_or_default();
                for (k, &b) in body.iter().enumerate() {
                    n.value.s[k] = b as c_char;
                }
                n.value.s[max] = 0;
                n.val_type = MDB_TEXT as c_uchar;
            } else {
                if constant.iter().any(|&b| b == b'.') {
                    // C code rewrote the dot to the locale's decimal point before
                    // calling strtod; here our strtod expects '.' so the byte stays
                    // as is.
                    n.value.d = r_strtod_bytes(constant);
                    n.val_type = MDB_DOUBLE as c_uchar;
                } else {
                    n.value.i = r_atol_bytes(constant) as c_int;
                    n.val_type = MDB_INT as c_uchar;
                }
            }
        } else {
            /* XXX - do we need to check operator? */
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
    mdb_sql_add_column_bytes(sql, cstr_bytes(column_name))
}

pub unsafe fn mdb_sql_add_column_bytes(sql: *mut MdbSQL, column_name: &[u8]) -> c_int {
    let s: &mut MdbSQL = &mut *sql;
    let c = Box::new(MdbSQLColumn {
        name: column_name.to_vec(),
        disp_size: 0,
        bind_addr: std::ptr::null_mut(),
        bind_type: 0,
        bind_len: std::ptr::null_mut(),
        bind_max: 0,
    });
    g_ptr_array_add(s.columns, Box::into_raw(c) as *mut c_void);
    s.num_columns += 1;
    0
}

/// int mdb_sql_add_limit(MdbSQL *sql, char *limit, int percent)
pub unsafe fn mdb_sql_add_limit(sql: *mut MdbSQL, limit: *mut c_char, percent: c_int) -> c_int {
    mdb_sql_add_limit_bytes(sql, cstr_bytes(limit), percent)
}

pub unsafe fn mdb_sql_add_limit_bytes(sql: *mut MdbSQL, limit: &[u8], percent: c_int) -> c_int {
    let s: &mut MdbSQL = &mut *sql;
    s.limit = r_atol_bytes(limit) as c_int;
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
pub unsafe fn mdb_sql_add_function1(
    _sql: *mut MdbSQL,
    func_name: *mut c_char,
    arg1: *mut c_char,
) -> c_int {
    // C: fprintf(stderr, "calling function %s with %s", func_name, arg1) — no
    // newline. We replicate via eprint! to keep the byte stream identical.
    eprint!(
        "calling function {} with {}",
        cstr_lossy(func_name),
        cstr_lossy(arg1)
    );
    0
}

/// int mdb_sql_add_table(MdbSQL *sql, char *table_name)
pub unsafe fn mdb_sql_add_table(sql: *mut MdbSQL, table_name: *mut c_char) -> c_int {
    mdb_sql_add_table_bytes(sql, cstr_bytes(table_name))
}

pub unsafe fn mdb_sql_add_table_bytes(sql: *mut MdbSQL, table_name: &[u8]) -> c_int {
    let s: &mut MdbSQL = &mut *sql;
    let t = Box::new(MdbSQLTable {
        name: table_name.to_vec(),
        alias: None,
    });
    g_ptr_array_add(s.tables, Box::into_raw(t) as *mut c_void);
    s.num_tables += 1;
    0
}

/// void mdb_sql_dump(MdbSQL *sql)
pub unsafe fn mdb_sql_dump(sql: *mut MdbSQL) {
    let s: &MdbSQL = &*sql;
    for i in 0..s.num_columns {
        let c = &*g_ptr_array_item::<MdbSQLColumn>(s.columns, i as usize);
        println!("column = {}", c.name_string());
    }
    for i in 0..s.num_tables {
        let t = &*g_ptr_array_item::<MdbSQLTable>(s.tables, i as usize);
        println!("table = {}", t.name_string());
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
    let vlen = cstr_len(v) as c_int;
    for i in 0..sz {
        let ch = if i >= vlen {
            b' '
        } else {
            *v.add(i as usize) as u8
        };
        print!("{}", ch as char);
    }
    print!("|");
}

fn print_value_bytes(v: &[u8], sz: c_int, first: c_int) {
    if first != 0 {
        print!("|");
    }
    for i in 0..sz {
        let ch = v.get(i as usize).copied().unwrap_or(b' ');
        print!("{}", ch as char);
    }
    print!("|");
}

/// void mdb_sql_listtables(MdbSQL *sql)
pub unsafe fn mdb_sql_listtables(sql: *mut MdbSQL) {
    let mdb: *mut MdbHandle = (*sql).mdb;
    let mut fields: [MdbField; 1] = std::array::from_fn(|_| MdbField::default());
    let mut row_buffer: [c_uchar; MDB_PGSIZE] = [0; MDB_PGSIZE];
    let mut tmpstr: [u8; 100] = [0; 100];

    if mdb.is_null() {
        mdb_sql_set_error(sql, "You must connect to a database first");
        return;
    }
    mdb_read_catalog(mdb, MDB_TABLE);

    let ttable: *mut MdbTableDef =
        mdb_create_temp_table(mdb, c"#listtables".as_ptr() as *mut c_char);
    mdb_sql_add_temp_col(
        sql,
        ttable,
        0,
        c"Tables".as_ptr() as *mut c_char,
        MDB_TEXT,
        30,
        0,
    );

    let num_catalog = (*mdb).num_catalog;
    let catalog = (*mdb).catalog;
    /* add all user tables in catalog to list */
    for i in 0..num_catalog {
        let entry = g_ptr_array_item::<MdbCatalogEntry>(catalog, i as usize);
        if mdb_is_user_table(entry) != 0 {
            //col = g_ptr_array_index(table->columns,0);
            let tmpsiz = mdb_ascii2unicode(
                mdb,
                (*entry).name().as_ptr(),
                0,
                tmpstr.as_mut_ptr().cast::<c_char>(),
                std::mem::size_of_val(&tmpstr),
            );
            mdb_fill_temp_field(
                &mut fields[0],
                tmpstr.as_mut_ptr() as *mut c_void,
                tmpsiz,
                0,
                0,
                0,
                0,
            );
            let row_size = mdb_pack_row(ttable, row_buffer.as_mut_ptr(), 1, fields.as_mut_ptr());
            mdb_add_row_to_pg(ttable, row_buffer.as_mut_ptr(), row_size as c_int);
            (*ttable).num_rows += 1;
        }
    }
    (*sql).cur_table = ttable;
}

/// int mdb_sql_add_temp_col(MdbSQL *sql, MdbTableDef *ttable, int col_num, char *name, int col_type, int col_size, int is_fixed)
pub unsafe fn mdb_sql_add_temp_col(
    sql: *mut MdbSQL,
    ttable: *mut MdbTableDef,
    col_num: c_int,
    name: *mut c_char,
    col_type: c_int,
    col_size: c_int,
    is_fixed: c_int,
) -> c_int {
    let mut tcol = MdbColumn::default();

    mdb_fill_temp_col(&mut tcol, name, col_size, col_type, is_fixed);
    mdb_temp_table_add_col(ttable, &mut tcol);
    mdb_sql_add_column(sql, name);
    let sqlcol: &mut MdbSQLColumn =
        &mut *g_ptr_array_item::<MdbSQLColumn>((*sql).columns, col_num as usize);
    sqlcol.disp_size = mdb_col_disp_size(&mut tcol);

    0
}

/// void mdb_sql_describe_table(MdbSQL *sql)
pub unsafe fn mdb_sql_describe_table(sql: *mut MdbSQL) {
    let mdb: *mut MdbHandle = (*sql).mdb;
    let mut fields: [MdbField; 3] = std::array::from_fn(|_| MdbField::default());
    let mut tmpstr: [u8; 256] = [0; 256];
    let mut row_buffer: [c_uchar; MDB_PGSIZE] = [0; MDB_PGSIZE];
    let mut col_name: [u8; 100] = [0; 100];
    let mut col_type: [u8; 100] = [0; 100];
    let mut col_size: [u8; 100] = [0; 100];

    if mdb.is_null() {
        mdb_sql_set_error(sql, "You must connect to a database first");
        return;
    }

    let sql_tab: &MdbSQLTable = &*g_ptr_array_item::<MdbSQLTable>((*sql).tables, 0);

    let table: *mut MdbTableDef = with_nul_mut(sql_tab.name_bytes(), |name| {
        mdb_read_table_by_name(mdb, name, MDB_TABLE)
    });
    if table.is_null() {
        mdb_sql_set_error(
            sql,
            &format!("{} is not a table in this database", sql_tab.name_string()),
        );
        /* the column and table names are no good now */
        mdb_sql_reset(sql);
        return;
    }

    if mdb_read_columns(table).is_null() {
        mdb_sql_set_error(
            sql,
            &format!("Could not read columns of table {}", sql_tab.name_string()),
        );
        /* the column and table names are no good now */
        mdb_sql_reset(sql);
        return;
    }

    let ttable: *mut MdbTableDef = mdb_create_temp_table(mdb, c"#describe".as_ptr() as *mut c_char);

    mdb_sql_add_temp_col(
        sql,
        ttable,
        0,
        c"Column Name".as_ptr() as *mut c_char,
        MDB_TEXT,
        30,
        0,
    );
    mdb_sql_add_temp_col(
        sql,
        ttable,
        1,
        c"Type".as_ptr() as *mut c_char,
        MDB_TEXT,
        20,
        0,
    );
    mdb_sql_add_temp_col(
        sql,
        ttable,
        2,
        c"Size".as_ptr() as *mut c_char,
        MDB_TEXT,
        10,
        0,
    );

    let num_cols = (*table).num_cols;
    let columns_arr = (*table).columns;
    for i in 0..num_cols {
        let col: *mut MdbColumn = g_ptr_array_item::<MdbColumn>(columns_arr, i as usize);
        let mut tmpsiz: c_int = mdb_ascii2unicode(
            mdb,
            (*col).name().as_ptr(),
            0,
            col_name.as_mut_ptr().cast::<c_char>(),
            std::mem::size_of_val(&col_name),
        );
        mdb_fill_temp_field(
            &mut fields[0],
            col_name.as_mut_ptr() as *mut c_void,
            tmpsiz,
            0,
            0,
            0,
            0,
        );

        // C: snprintf(tmpstr, sizeof, "%s", mdb_get_colbacktype_string(col))
        {
            let src = mdb_get_colbacktype_string(col);
            write_into_cbuf(
                tmpstr.as_mut_ptr().cast::<c_char>(),
                std::mem::size_of_val(&tmpstr),
                &cstr_lossy(src),
            );
        }
        tmpsiz = mdb_ascii2unicode(
            mdb,
            tmpstr.as_ptr().cast::<c_char>(),
            0,
            col_type.as_mut_ptr().cast::<c_char>(),
            std::mem::size_of_val(&col_type),
        );
        mdb_fill_temp_field(
            &mut fields[1],
            col_type.as_mut_ptr() as *mut c_void,
            tmpsiz,
            0,
            0,
            0,
            1,
        );

        // C: snprintf(tmpstr, sizeof, "%d", col->col_size)
        write_into_cbuf(
            tmpstr.as_mut_ptr().cast::<c_char>(),
            std::mem::size_of_val(&tmpstr),
            &(*col).col_size.to_string(),
        );
        tmpsiz = mdb_ascii2unicode(
            mdb,
            tmpstr.as_ptr().cast::<c_char>(),
            0,
            col_size.as_mut_ptr().cast::<c_char>(),
            std::mem::size_of_val(&col_size),
        );
        mdb_fill_temp_field(
            &mut fields[2],
            col_size.as_mut_ptr() as *mut c_void,
            tmpsiz,
            0,
            0,
            0,
            2,
        );

        let row_size: c_int =
            mdb_pack_row(ttable, row_buffer.as_mut_ptr(), 3, fields.as_mut_ptr()) as c_int;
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
        let col = g_ptr_array_item::<MdbColumn>(t.columns, i as usize);
        if g_ascii_strcasecmp((*col).name().as_ptr(), name) == 0 {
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
unsafe extern "C" fn mdb_find_indexable_sargs_cb(
    node: *mut MdbSargNode,
    data: *mut c_void,
) -> c_int {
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
        mdb_sql_set_error(sql, "You must connect to a database first");
        return;
    }

    if (*sql).num_tables == 0 {
        return;
    }
    sql_tab = g_ptr_array_item::<MdbSQLTable>((*sql).tables, 0);

    table = with_nul_mut((*sql_tab).name_bytes(), |name| {
        mdb_read_table_by_name(mdb, name, MDB_TABLE)
    });
    if table.is_null() {
        mdb_sql_set_error(
            sql,
            &format!(
                "{} is not a table in this database",
                (*sql_tab).name_string()
            ),
        );
        /* the column and table names are no good now */
        mdb_sql_reset(sql);
        return;
    }
    if mdb_read_columns(table).is_null() {
        mdb_sql_set_error(
            sql,
            &format!(
                "Could not read columns of table {}",
                (*sql_tab).name_string()
            ),
        );
        /* the column and table names are no good now */
        mdb_sql_reset(sql);
        return;
    }

    if (*sql).sel_count != 0 && (*sql).sarg_tree.is_null() {
        let ttable: *mut MdbTableDef =
            mdb_create_temp_table(mdb, c"#count".as_ptr() as *mut c_char);
        let mut tmpstr: [u8; 32] = [0; 32];
        let mut row_cnt: [u8; 32] = [0; 32];
        let mut row_buffer: [c_uchar; MDB_PGSIZE] = [0; MDB_PGSIZE];
        let mut fields: [MdbField; 1] = std::array::from_fn(|_| MdbField::default());
        let row_size: c_int;
        let tmpsiz: c_int;

        mdb_sql_add_temp_col(
            sql,
            ttable,
            0,
            c"count".as_ptr() as *mut c_char,
            MDB_TEXT,
            30,
            0,
        );
        // C: snprintf(tmpstr, sizeof, "%d", table->num_rows)
        write_into_cbuf(
            tmpstr.as_mut_ptr().cast::<c_char>(),
            std::mem::size_of_val(&tmpstr),
            &(*table).num_rows.to_string(),
        );
        tmpsiz = mdb_ascii2unicode(
            mdb,
            tmpstr.as_ptr().cast::<c_char>(),
            0,
            row_cnt.as_mut_ptr().cast::<c_char>(),
            std::mem::size_of_val(&row_cnt),
        );
        mdb_fill_temp_field(
            &mut fields[0],
            row_cnt.as_mut_ptr() as *mut c_void,
            tmpsiz,
            0,
            0,
            0,
            0,
        );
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
            col = g_ptr_array_item::<MdbColumn>((*table).columns, i as usize);
            mdb_sql_add_column(sql, (*col).name.as_mut_ptr());
        }
    }
    /* verify all specified columns exist in this table */
    for i in 0..(*sql).num_columns {
        sqlcol = g_ptr_array_item::<MdbSQLColumn>((*sql).columns, i as usize);
        found = 0;
        for j in 0..(*table).num_cols {
            col = g_ptr_array_item::<MdbColumn>((*table).columns, j as usize);
            if (*sqlcol)
                .name_bytes()
                .eq_ignore_ascii_case((*col).name().to_bytes())
            {
                (*sqlcol).disp_size = mdb_col_disp_size(col);
                found = 1;
                break;
            }
        }
        if found == 0 {
            mdb_sql_set_error(
                sql,
                &format!("Column {} not found", (*sqlcol).name_string()),
            );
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
        mdb_sql_walk_tree(
            (*sql).sarg_tree,
            Some(mdb_sql_find_sargcol_cb),
            table as gpointer,
        );
        mdb_sql_walk_tree(
            (*sql).sarg_tree,
            Some(mdb_find_indexable_sargs_cb),
            std::ptr::null_mut(),
        );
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
pub unsafe fn mdb_sql_bind_column(
    sql: *mut MdbSQL,
    colnum: c_int,
    varaddr: *mut c_void,
    len_ptr: *mut c_int,
) -> c_int {
    let s: &MdbSQL = &*sql;
    if colnum <= 0 || colnum > s.num_columns as c_int {
        return -1;
    }

    /* sql columns are traditionally 1 based, so decrement colnum */
    let sqlcol = &*g_ptr_array_item::<MdbSQLColumn>(s.columns, (colnum - 1) as usize);
    with_nul_mut(sqlcol.name_bytes(), |name| {
        mdb_bind_column_by_name(s.cur_table, name, varaddr, len_ptr)
    })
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
        g_free(g_ptr_array_item::<c_void>(bound_values, i as usize));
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
        let sqlcol: &MdbSQLColumn = &*g_ptr_array_item::<MdbSQLColumn>(columns, j as usize);
        print_break(sqlcol.disp_size, (j == 0) as c_int);
    }
    println!();
    for j in 0..num_columns {
        let sqlcol: &MdbSQLColumn = &*g_ptr_array_item::<MdbSQLColumn>(columns, j as usize);
        print_value_bytes(sqlcol.name_bytes(), sqlcol.disp_size, (j == 0) as c_int);
    }
    println!();
    for j in 0..num_columns {
        let sqlcol: &MdbSQLColumn = &*g_ptr_array_item::<MdbSQLColumn>(columns, j as usize);
        print_break(sqlcol.disp_size, (j == 0) as c_int);
    }
    println!();

    /* print each row */
    while mdb_fetch_row(cur_table) != 0 {
        for j in 0..num_columns {
            let sqlcol: &MdbSQLColumn = &*g_ptr_array_item::<MdbSQLColumn>(columns, j as usize);
            print_value(
                g_ptr_array_item::<c_char>(bound_values, j as usize),
                sqlcol.disp_size,
                (j == 0) as c_int,
            );
        }
        println!();
    }

    /* footer */
    for j in 0..num_columns {
        let sqlcol: &MdbSQLColumn = &*g_ptr_array_item::<MdbSQLColumn>(columns, j as usize);
        print_break(sqlcol.disp_size, (j == 0) as c_int);
    }

    println!();

    /* the column and table names are no good now */
    mdb_sql_reset(sql);
}

/// MdbSQLSarg *mdb_sql_alloc_sarg(void)
// Declared in mdbsql.h; the parser allocates a zeroed MdbSQLSarg (g_malloc0).
pub unsafe fn mdb_sql_alloc_sarg() -> *mut MdbSQLSarg {
    g_new0::<MdbSQLSarg>()
}

/// int parse_sql(MdbSQL * mdb, const c_char* str)
///
/// Faithful port of the C epilogue body in parser.y: set up the (reentrant)
/// scanner over `str`, run `yyparse`, tear the scanner down, return the code.
/// Here the scanner (`Lexer`) is owned by the parser, so we hand it over to
/// `yyparse`, which consumes (and thereby destroys) it on return.
pub unsafe fn parse_sql(mdb: *mut MdbSQL, str: *const c_char) -> c_int {
    let lexer = crate::sql::lexer::Lexer::new(str);
    crate::sql::parser::yyparse(mdb, lexer)
}
