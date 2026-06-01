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
use std::os::raw::{c_char, c_void};
use std::ptr::NonNull;

/* ------------------------------------------------------------------ */
/* local glib-ish helpers not present in fakeglib                      */
/* ------------------------------------------------------------------ */
// `g_malloc0` / `g_free` / `g_ascii_strcasecmp` come from fakeglib via the
// glob import above; no shadowing wrappers are needed.

/// Lenient atol over a byte slice: skip leading whitespace, optional sign,
/// parse base-10 digits, stop at first non-digit. Matches the C `atol`
/// behaviour the parser relies on (no error reporting; returns 0 on no
/// digits).
fn r_atol_bytes(bytes: &[u8]) -> i64 {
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
    let mut v: i64 = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        v = v.wrapping_mul(10).wrapping_add((bytes[i] - b'0') as i64);
        i += 1;
    }
    if neg {
        -v
    } else {
        v
    }
}

fn bytes_lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Bytes of `s` up to (not including) the first NUL — logical C-string content.
#[inline]
fn cstr_prefix(s: &[u8]) -> &[u8] {
    let n = s.iter().position(|&b| b == 0).unwrap_or(s.len());
    &s[..n]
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
fn mdb_is_relational_op(x: i32) -> bool {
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
    pub mdb: Option<NonNull<MdbHandle>>,
    pub all_columns: i32,
    pub sel_count: i32,
    pub num_columns: u32,
    pub columns: Vec<Box<MdbSQLColumn>>,
    pub num_tables: u32,
    pub tables: Vec<MdbSQLTable>,
    pub cur_table: Option<NonNull<MdbTableDef>>,
    pub sarg_tree: Option<NonNull<MdbSargNode>>,
    pub sarg_stack: Vec<*mut MdbSargNode>,
    /// Indices (0-based) into `cur_table`'s column list for each bound output
    /// column, in result-column order. Replaces the old `Vec<*mut c_char>`
    /// that aliased each column's owned `bound_value` buffer: the bytes are now
    /// fetched on demand via [`mdb_sql_bound_value`] keyed off the column index,
    /// which removes a layer of raw aliasing pointers without changing behaviour
    /// (each column buffer is read NUL-terminated, exactly as the C-string
    /// aliases were).
    pub bound_values: Vec<usize>,
    pub kludge_ttable_pg: Option<NonNull<u8>>,
    pub max_rows: i64,
    pub error_msg: [u8; 1024],
    pub limit: i32,
    pub limit_percent: i32,
    pub row_count: i64,
}

/// typedef struct { ... } MdbSQLColumn;
pub struct MdbSQLColumn {
    pub name: Vec<u8>,
    pub disp_size: i32,
    /// if Some then cp parameter to here (caller-supplied result-binding target)
    pub bind_addr: Option<NonNull<c_void>>,
    pub bind_type: i32,
    pub bind_len: Option<NonNull<i32>>,
    pub bind_max: i32,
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

/// #define mdb_sql_has_error(&*sql) ((sql)->error_msg[0] ? 1 : 0)
pub fn mdb_sql_has_error(sql: &MdbSQL) -> i32 {
    if sql.error_msg[0] != 0 {
        1
    } else {
        0
    }
}

/// #define mdb_sql_last_error(sql) ((sql)->error_msg)
pub fn mdb_sql_last_error(sql: &mut MdbSQL) -> &[u8] {
    let buf = &sql.error_msg[..];
    let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    &buf[..len]
}

/// int yyparse (struct sql_context*)
///
/// The canonical implementation lives in `crate::sql::parser`.  This wrapper
/// keeps the historical name available from `mdbsql`; `parse_sql` calls the
/// real entry point directly (it owns the lexer it must hand over).
pub unsafe fn yyparse(sql: &mut MdbSQL, lexer: crate::sql::lexer::Lexer) -> i32 {
    crate::sql::parser::yyparse(sql, lexer)
}

/// static MdbSargNode * mdb_sql_alloc_node(void)
fn mdb_sql_alloc_node() -> *mut MdbSargNode {
    // Box (not `g_new0`): the node owns an `MdbValue` which can carry a `Vec`,
    // so it must be properly constructed and dropped (see `mdb_sql_free_tree`).
    Box::into_raw(Box::new(MdbSargNode::default()))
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


/// Set `sql->error_msg` to `msg` (truncated to fit; NUL-terminated) and emit
/// the same string to stderr — direct Rust replacement for the original
/// variadic `mdb_sql_error`.
pub(crate) fn mdb_sql_set_error(sql: &mut MdbSQL, msg: &str) {
    let buf = &mut sql.error_msg;
    let bytes = msg.as_bytes();
    let n = bytes.len().min(buf.len() - 1);
    buf[..n].copy_from_slice(&bytes[..n]);
    buf[n] = 0;
    eprintln!("{}", msg);
}

/// MdbSQL *mdb_sql_init()
pub unsafe fn mdb_sql_init() -> *mut MdbSQL {
    let sql = Box::into_raw(Box::new(MdbSQL {
        mdb: None,
        all_columns: 0,
        sel_count: 0,
        num_columns: 0,
        columns: Vec::new(),
        num_tables: 0,
        tables: Vec::new(),
        cur_table: None,
        sarg_tree: None,
        sarg_stack: Vec::new(),
        bound_values: Vec::new(),
        kludge_ttable_pg: None,
        max_rows: -1,
        error_msg: [0; 1024],
        limit: -1,
        limit_percent: 0,
        row_count: 0,
    }));
    {
        let s: &mut MdbSQL = &mut *sql;
        s.sarg_tree = None;
        s.max_rows = -1;
        s.limit = -1;
        s.limit_percent = 0;
    }

    sql
}

/// Parse and run a SQL query, returning the SQL handle on success.
pub unsafe fn mdb_sql_run_query(
    sql: *mut MdbSQL,
    querystr: &[u8],
) -> Option<NonNull<MdbSQL>> {
    if sql.is_null() {
        return None;
    }

    {
        let s: &mut MdbSQL = &mut *sql;
        s.error_msg[0] = 0;
    }

    if parse_sql(&mut *sql, querystr) != 0 {
        /* end unsafe */
        mdb_sql_set_error(
            &mut *sql,
            &format!(
                "Could not parse '{}' command",
                String::from_utf8_lossy(querystr)
            ),
        );
        mdb_sql_reset(&mut *sql);
        return None;
    }

    if (*sql).cur_table.is_none() {
        /* Invalid column name? (should get caught by mdb_sql_select,
         * but it appeared to happen anyway with 0.5) */
        mdb_sql_set_error(
            &mut *sql,
            &format!(
                "Got no result for '{}' command",
                String::from_utf8_lossy(querystr)
            ),
        );
        return None;
    }

    if mdb_sql_bind_all(&mut *sql) == -1 {
        mdb_sql_set_error(
            &mut *sql,
            &format!(
                "Failed to bind columns for '{}' command",
                String::from_utf8_lossy(querystr)
            ),
        );
        return None;
    }

    NonNull::new(sql)
}

/// void mdb_sql_set_maxrow(MdbSQL *sql, int maxrow)
pub fn mdb_sql_set_maxrow(sql: &mut MdbSQL, maxrow: i32) {
    (*sql).max_rows = maxrow as i64;
}

/// Free SQL column descriptors.
fn mdb_sql_free_columns(columns: &mut Vec<Box<MdbSQLColumn>>) {
    for _c in columns.drain(..) {
        // The owned Box drops at end of each iteration.
    }
}

/// Free SQL table descriptors.
fn mdb_sql_free_tables(tables: &mut Vec<MdbSQLTable>) {
    // Owned `MdbSQLTable` values drop on clear (name `Vec<u8>` / alias freed).
    tables.clear();
}

/// static void mdb_sql_free(MdbSQL *sql)
unsafe fn mdb_sql_free(sql: &mut MdbSQL) {
    /* Free MdbTableDef structures	*/
    if let Some(cur_table) = (*sql).cur_table.take() {
        mdb_index_scan_free(&mut *cur_table.as_ptr());
        mdb_free_tabledef(cur_table.as_ptr());
    }

    /* Free MdbSQLColumns and MdbSQLTables */
    mdb_sql_free_columns(&mut (*sql).columns);
    mdb_sql_free_tables(&mut (*sql).tables);

    /* Free sargs */
    if let Some(sarg_tree) = (*sql).sarg_tree.take() {
        mdb_sql_free_tree(sarg_tree.as_ptr());
    }

    (*sql).sarg_stack.clear();

    /* Free bindings  */
    mdb_sql_unbind_all(sql);
}

/// void mdb_sql_close(MdbSQL *sql)
pub unsafe fn mdb_sql_close(sql: &mut MdbSQL) {
    if let Some(mdb) = (*sql).mdb.take() {
        mdb_close(mdb.as_ptr());
    } else {
        mdb_sql_set_error(&mut *sql, "Not connected.");
    }
}

/// Open a database for a SQL session.
pub unsafe fn mdb_sql_open(sql: &mut MdbSQL, db_name: &[u8]) -> Option<NonNull<MdbHandle>> {
    (*sql).mdb = mdb_open(db_name, MdbFileFlags::MDB_NOFLAGS);
    let has_mdb_suffix = db_name.windows(4).any(|w| w == b".mdb");
    if (*sql).mdb.is_none() && !has_mdb_suffix {
        let mut with_suffix = db_name.to_vec();
        with_suffix.extend_from_slice(b".mdb");
        (*sql).mdb = mdb_open(&with_suffix, MdbFileFlags::MDB_NOFLAGS);
    }
    if (*sql).mdb.is_none() {
        mdb_sql_set_error(
            &mut *sql,
            &format!(
                "Unable to locate database {}",
                String::from_utf8_lossy(db_name)
            ),
        );
    }

    (*sql).mdb
}

/// void mdb_sql_free_tree(MdbSargNode *tree)
pub unsafe fn mdb_sql_free_tree(tree: *mut MdbSargNode) {
    // The root was `Box::into_raw`'d by `mdb_sql_alloc_node`; reconstituting and
    // dropping it recursively drops the whole tree — the `left`/`right` box
    // edges and the `parent` Vec (and any Vec inside an `MdbValue`) all free
    // themselves.
    drop(Box::from_raw(tree));
}

/// void mdb_sql_push_node(MdbSQL *sql, MdbSargNode *node)
pub fn mdb_sql_push_node(sql: &mut MdbSQL, node: *mut MdbSargNode) {
    let s: &mut MdbSQL = &mut *sql;
    s.sarg_stack.push(node);
    /*
     * Tree builds from bottom to top, so we should be left with
     * the correct tree root when done
     */
    s.sarg_tree = NonNull::new(node);
}

/// Pop the oldest pending sarg node from the parser stack.
pub fn mdb_sql_pop_node(sql: &mut MdbSQL) -> Option<NonNull<MdbSargNode>> {
    let s: &mut MdbSQL = &mut *sql;
    if s.sarg_stack.is_empty() {
        None
    } else {
        NonNull::new(s.sarg_stack.remove(0))
    }
}

/// void mdb_sql_add_not(MdbSQL *sql)
pub unsafe fn mdb_sql_add_not(sql: &mut MdbSQL) {
    let Some(left) = mdb_sql_pop_node(sql) else {
        mdb_sql_set_error(&mut *sql, "parse error near 'NOT'");
        mdb_sql_reset(sql);
        return;
    };
    let left = left.as_ptr();
    let node = mdb_sql_alloc_node();
    {
        let n: &mut MdbSargNode = &mut *node;
        n.op = MDB_NOT;
        // Take ownership of the popped child into this node's box edge.
        n.left = Some(Box::from_raw(left));
    }
    mdb_sql_push_node(sql, node);
}

/// void mdb_sql_add_or(MdbSQL *sql)
pub unsafe fn mdb_sql_add_or(sql: &mut MdbSQL) {
    let (Some(left), Some(right)) = (mdb_sql_pop_node(sql), mdb_sql_pop_node(sql)) else {
        mdb_sql_set_error(&mut *sql, "parse error near 'OR'");
        mdb_sql_reset(sql);
        return;
    };
    let left = left.as_ptr();
    let right = right.as_ptr();
    let node = mdb_sql_alloc_node();
    {
        let n: &mut MdbSargNode = &mut *node;
        n.op = MDB_OR;
        n.left = Some(Box::from_raw(left));
        n.right = Some(Box::from_raw(right));
    }
    mdb_sql_push_node(sql, node);
}

/// void mdb_sql_add_and(MdbSQL *sql)
pub unsafe fn mdb_sql_add_and(sql: &mut MdbSQL) {
    let (Some(left), Some(right)) = (mdb_sql_pop_node(sql), mdb_sql_pop_node(sql)) else {
        mdb_sql_set_error(&mut *sql, "parse error near 'AND'");
        mdb_sql_reset(sql);
        return;
    };
    let left = left.as_ptr();
    let right = right.as_ptr();
    let node = mdb_sql_alloc_node();
    {
        let n: &mut MdbSargNode = &mut *node;
        n.op = MDB_AND;
        n.left = Some(Box::from_raw(left));
        n.right = Some(Box::from_raw(right));
    }
    mdb_sql_push_node(sql, node);
}

/// Render `(*node).value.s` (a NUL-terminated C byte buffer) as a UTF-8
/// best-effort `String` for human display.
unsafe fn cstr_lossy(p: *const c_char) -> String {
    c_str_bytes(p).iter().map(|&b| b as char).collect()
}

/// void mdb_sql_dump_node(MdbSargNode *node, int level)
pub unsafe fn mdb_sql_dump_node(node: &mut MdbSargNode, level: i32) {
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
            println!(" < {}", n.value.as_i32());
        }
        MDB_GT => {
            println!(" > {}", n.value.as_i32());
        }
        MDB_LIKE => {
            println!(" like {}", String::from_utf8_lossy(n.value.as_bytes()));
        }
        MDB_ILIKE => {
            println!(" ilike {}", String::from_utf8_lossy(n.value.as_bytes()));
        }
        MDB_EQUAL => {
            println!(" = {}", n.value.as_i32());
        }
        _ => {}
    }
    // Take raw child pointers out of the Option<Box> links so we can drop the
    // shared `&*node` borrow before recursing with a fresh &mut.
    let left = sarg_child_ptr(&n.left);
    let right = sarg_child_ptr(&n.right);
    if let Some(left) = NonNull::new(left) {
        print!("left  ");
        mdb_sql_dump_node(&mut *left.as_ptr(), mylevel);
    }
    if let Some(right) = NonNull::new(right) {
        print!("right ");
        mdb_sql_dump_node(&mut *right.as_ptr(), mylevel);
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
fn unix_to_tm(t: i64, tm: &mut Tm) {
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


pub unsafe fn mdb_sql_strptime_bytes(
    sql: &mut MdbSQL,
    data: &[u8],
    format: &[u8],
) -> Option<Vec<u8>> {
    let data = match quoted_body(data) {
        Some(body) => body,
        None => {
            mdb_sql_set_error(
                &mut *sql,
                "First parameter of strptime (data) must be a string.",
            );
            mdb_sql_reset(sql);
            return None;
        }
    };
    let format = match quoted_body(format) {
        Some(body) => body,
        None => {
            mdb_sql_set_error(
                &mut *sql,
                "Second parameter of strptime (format) must be a string.",
            );
            mdb_sql_reset(sql);
            return None;
        }
    };
    mdb_sql_strptime_unquoted_bytes(sql, data, format)
}

unsafe fn mdb_sql_strptime_unquoted_bytes(
    sql: &mut MdbSQL,
    data_bytes: &[u8],
    format_bytes: &[u8],
) -> Option<Vec<u8>> {
    let mut tm: Tm = Tm::default();
    let mut date: f64 = 0.0;

    if r_strptime(data_bytes, format_bytes, &mut tm).is_err() {
        mdb_sql_set_error(
            &mut *sql,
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


pub unsafe fn mdb_sql_eval_expr_bytes(
    sql: &mut MdbSQL,
    const1: &[u8],
    op: i32,
    const2: &[u8],
) -> i32 {
    let val1: i64;
    let val2: i64;
    let value: i64;
    let mut compar: i64 = 0;
    let mut illop: u8 = 0;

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
            MDB_GT => compar = (value > 0) as i64,
            MDB_GTEQ => compar = (value >= 0) as i64,
            MDB_LT => compar = (value < 0) as i64,
            MDB_LTEQ => compar = (value <= 0) as i64,
            MDB_LIKE => compar = mdb_like_cmp_bytes(const1, const2) as i64,
            MDB_ILIKE => compar = mdb_ilike_cmp_bytes(const1, const2) as i64,
            MDB_NEQ => compar = if value != 0 { 1 } else { 0 },
            _ => illop = 1,
        }
    } else if const1.first() != Some(&b'\'') && const2.first() != Some(&b'\'') {
        val1 = r_atol_bytes(const1);
        val2 = r_atol_bytes(const2);
        match op {
            MDB_EQUAL => compar = (val1 == val2) as i64,
            MDB_GT => compar = (val1 > val2) as i64,
            MDB_GTEQ => compar = (val1 >= val2) as i64,
            MDB_LT => compar = (val1 < val2) as i64,
            MDB_LTEQ => compar = (val1 <= val2) as i64,
            MDB_NEQ => compar = (val1 != val2) as i64,
            _ => illop = 1,
        }
    } else {
        mdb_sql_set_error(&mut *sql, "Comparison of strings and numbers not allowed.");
        /* the column and table names are no good now */
        mdb_sql_reset(sql);
        return 1;
    }
    if illop != 0 {
        mdb_sql_set_error(
            &mut *sql,
            "Illegal operator used for comparison of literals.",
        );
        /* the column and table names are no good now */
        mdb_sql_reset(sql);
        return 1;
    }
    let node: *mut MdbSargNode = mdb_sql_alloc_node();
    {
        let n: &mut MdbSargNode = &mut *node;
        n.op = MDB_EQUAL;
        n.col = None;
        n.value = MdbValue::Int(if compar != 0 { 1 } else { 0 });
    }
    mdb_sql_push_node(sql, node);
    0
}


pub unsafe fn mdb_sql_add_sarg_bytes(
    sql: &mut MdbSQL,
    col_name: &[u8],
    op: i32,
    constant: Option<&[u8]>,
) -> i32 {
    let node: *mut MdbSargNode = mdb_sql_alloc_node();
    {
        let n: &mut MdbSargNode = &mut *node;
        n.op = op;
        /* stash the column name until we finish with the grammar */
        n.parent = Some(col_name.to_vec());

        if let Some(constant) = constant {
            if constant.first() == Some(&b'\'') {
                // The contents between the surrounding quotes are the text value
                // (raw codepage bytes; no UTF-8 assumption, no fixed-size cap).
                let body = constant
                    .get(1..constant.len().saturating_sub(1))
                    .unwrap_or_default();
                n.value = MdbValue::Text(body.to_vec());
            } else if constant.iter().any(|&b| b == b'.') {
                // C code rewrote the dot to the locale's decimal point before
                // calling strtod; here our strtod expects '.' so the byte stays
                // as is.
                n.value = MdbValue::Double(r_strtod_bytes(constant));
            } else {
                n.value = MdbValue::Int(r_atol_bytes(constant) as i32);
            }
        } else {
            /* XXX - do we need to check operator? */
        }
    }

    mdb_sql_push_node(sql, node);

    0
}

/// void mdb_sql_all_columns(MdbSQL *sql)
pub fn mdb_sql_all_columns(sql: &mut MdbSQL) {
    sql.all_columns = 1;
}

/// void mdb_sql_sel_count(MdbSQL *sql)
pub fn mdb_sql_sel_count(sql: &mut MdbSQL) {
    sql.sel_count = 1;
}


pub fn mdb_sql_add_column_bytes(sql: &mut MdbSQL, column_name: &[u8]) -> i32 {
    sql.columns.push(Box::new(MdbSQLColumn {
        name: column_name.to_vec(),
        disp_size: 0,
        bind_addr: None,
        bind_type: 0,
        bind_len: None,
        bind_max: 0,
    }));
    sql.num_columns += 1;
    0
}


pub fn mdb_sql_add_limit_bytes(sql: &mut MdbSQL, limit: &[u8], percent: i32) -> i32 {
    sql.limit = r_atol_bytes(limit) as i32;
    sql.limit_percent = percent;

    if sql.limit_percent != 0 && (sql.limit < 0 || sql.limit > 100) {
        return 1;
    }

    0
}

/// int mdb_sql_get_limit(MdbSQL *sql)
pub fn mdb_sql_get_limit(sql: &MdbSQL) -> i32 {
    sql.limit
}

/// int mdb_sql_add_function1(MdbSQL *sql, char *func_name, char *arg1)
pub unsafe fn mdb_sql_add_function1(
    _sql: &mut MdbSQL,
    func_name: *mut c_char,
    arg1: *mut c_char,
) -> i32 {
    // C: fprintf(stderr, "calling function %s with %s", func_name, arg1) — no
    // newline. We replicate via eprint! to keep the byte stream identical.
    eprint!(
        "calling function {} with {}",
        cstr_lossy(func_name),
        cstr_lossy(arg1)
    );
    0
}


pub fn mdb_sql_add_table_bytes(sql: &mut MdbSQL, table_name: &[u8]) -> i32 {
    sql.tables.push(MdbSQLTable {
        name: table_name.to_vec(),
        alias: None,
    });
    sql.num_tables += 1;
    0
}

/// void mdb_sql_dump(MdbSQL *sql)
pub fn mdb_sql_dump(sql: &mut MdbSQL) {
    let s: &MdbSQL = &*sql;
    for i in 0..s.num_columns {
        let c = &s.columns[i as usize];
        println!("column = {}", c.name_string());
    }
    for i in 0..s.num_tables {
        let t = &s.tables[i as usize];
        println!("table = {}", t.name_string());
    }
}

/// void mdb_sql_exit(MdbSQL *sql)
pub unsafe fn mdb_sql_exit(sql: *mut MdbSQL) {
    mdb_sql_free(&mut *sql);
    if let Some(mdb) = (*sql).mdb.take() {
        mdb_close(mdb.as_ptr());
    }

    /* Cleanup the SQL engine object */
    drop(Box::from_raw(sql));
}

/// void mdb_sql_reset(MdbSQL *sql)
pub unsafe fn mdb_sql_reset(sql: &mut MdbSQL) {
    mdb_sql_free(sql);

    let s: &mut MdbSQL = &mut *sql;
    /* Reset columns */
    s.num_columns = 0;
    s.columns.clear();

    /* Reset MdbSQL tables */
    s.num_tables = 0;
    s.tables.clear();

    /* Reset bindings */
    s.bound_values.clear();

    s.all_columns = 0;
    s.sel_count = 0;
    s.max_rows = -1;
    s.row_count = 0;
    s.limit = -1;
}

/// static void print_break(int sz, int first)
fn print_break(sz: i32, first: i32) {
    if first != 0 {
        print!("+");
    }
    for _ in 0..sz {
        print!("-");
    }
    print!("+");
}

/// static void print_value(char *v, int sz, int first)
fn print_value_bytes(v: &[u8], sz: i32, first: i32) {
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
pub unsafe fn mdb_sql_listtables(sql: &mut MdbSQL) {
    let Some(mdb) = (*sql).mdb else {
        mdb_sql_set_error(&mut *sql, "You must connect to a database first");
        return;
    };
    let mdb = mdb.as_ptr();
    let mut fields: [MdbField; 1] = std::array::from_fn(|_| MdbField::default());
    let mut row_buffer: [u8; MDB_PGSIZE] = [0; MDB_PGSIZE];
    let mut tmpstr: [u8; 100] = [0; 100];

    mdb_read_catalog(&mut *(mdb), MDB_TABLE);

    let ttable: *mut MdbTableDef =
        mdb_create_temp_table(&mut *mdb, b"#listtables");
    mdb_sql_add_temp_col(
        sql,
        &mut *ttable,
        0,
        b"Tables",
        MDB_TEXT,
        30,
        false,
    );

    let num_catalog = (*mdb).num_catalog;
    /* add all user tables in catalog to list */
    for i in 0..num_catalog {
        // Decide membership and copy the name out under a short shared borrow of
        // the catalog, so the later `&mut *mdb` does not alias a live `&` view.
        let entry = mdb_catalog_entry_ref(&(*mdb).catalog, i as usize);
        if mdb_is_user_table(entry) == 0 {
            continue;
        }
        let name = entry.name_bytes().to_vec();
        let tmpsiz = mdb_ascii2unicode(&mut *mdb, &name, &mut tmpstr);
        mdb_fill_temp_field(
            &mut fields[0],
            &tmpstr,
            tmpsiz,
            false,
            false,
            0,
            0,
        );
        let row_size = mdb_pack_row(&mut *mdb, &mut *ttable, &mut row_buffer, 1, &fields);
        mdb_add_row_to_pg(&mut *mdb, &mut *ttable, &row_buffer[..row_size as usize], row_size as i32);
        (*ttable).num_rows += 1;
    }
    (*sql).cur_table = NonNull::new(ttable);
}

/// int mdb_sql_add_temp_col(MdbSQL *sql, MdbTableDef *ttable, int col_num, char *name, int col_type, int col_size, int is_fixed)
pub fn mdb_sql_add_temp_col(
    sql: &mut MdbSQL,
    ttable: &mut MdbTableDef,
    col_num: i32,
    name: &[u8],
    col_type: i32,
    col_size: i32,
    is_fixed: bool,
) -> i32 {
    let mut tcol = MdbColumn::default();

    mdb_fill_temp_col(&mut tcol, name, col_size, col_type, is_fixed);
    mdb_temp_table_add_col(&mut *ttable, &mut tcol);
    mdb_sql_add_column_bytes(&mut *sql, name);
    let sqlcol: &mut MdbSQLColumn = &mut (*sql).columns[col_num as usize];
    sqlcol.disp_size = mdb_col_disp_size(&mut tcol);

    0
}

/// void mdb_sql_describe_table(MdbSQL *sql)
pub unsafe fn mdb_sql_describe_table(sql: &mut MdbSQL) {
    let Some(mdb) = (*sql).mdb else {
        mdb_sql_set_error(&mut *sql, "You must connect to a database first");
        return;
    };
    let mdb = mdb.as_ptr();
    let mut fields: [MdbField; 3] = std::array::from_fn(|_| MdbField::default());
    let mut tmpstr: [u8; 256] = [0; 256];
    let mut row_buffer: [u8; MDB_PGSIZE] = [0; MDB_PGSIZE];
    let mut col_name: [u8; 100] = [0; 100];
    let mut col_type: [u8; 100] = [0; 100];
    let mut col_size: [u8; 100] = [0; 100];

    // Untracked alias (via raw ptr) so the read-only `sql_tab` view does not
    // conflict with the later `&mut *sql` error/reset calls — the box keeps a
    // stable address for the duration.
    let sql_tab: &MdbSQLTable = &*({
        let t = &(*sql).tables;
        &t[0] as *const MdbSQLTable
    });

    let Some(table) = mdb_read_table_by_name(&mut *mdb, sql_tab.name_bytes(), MDB_TABLE) else {
        mdb_sql_set_error(
            &mut *sql,
            &format!("{} is not a table in this database", sql_tab.name_string()),
        );
        /* the column and table names are no good now */
        mdb_sql_reset(sql);
        return;
    };
    let table = table.as_ptr();

    if !mdb_read_columns(&mut *mdb, &mut *table) {
        mdb_sql_set_error(
            &mut *sql,
            &format!("Could not read columns of table {}", sql_tab.name_string()),
        );
        /* the column and table names are no good now */
        mdb_sql_reset(sql);
        return;
    }

    let ttable: *mut MdbTableDef = mdb_create_temp_table(&mut *mdb, b"#describe");

    mdb_sql_add_temp_col(
        sql,
        &mut *ttable,
        0,
        b"Column Name",
        MDB_TEXT,
        30,
        false,
    );
    mdb_sql_add_temp_col(
        sql,
        &mut *ttable,
        1,
        b"Type",
        MDB_TEXT,
        20,
        false,
    );
    mdb_sql_add_temp_col(
        sql,
        &mut *ttable,
        2,
        b"Size",
        MDB_TEXT,
        10,
        false,
    );

    let num_cols = (*table).num_cols;
    for i in 0..num_cols {
        let col: &MdbColumn = mdb_column_ref(&(*table).columns, i as usize);
        let mut tmpsiz: i32 = mdb_ascii2unicode(&mut *mdb, col.name_bytes(), &mut col_name);
        mdb_fill_temp_field(
            &mut fields[0],
            &col_name,
            tmpsiz,
            false,
            false,
            0,
            0,
        );

        // C: snprintf(tmpstr, sizeof, "%s", mdb_get_colbacktype_string(col))
        {
            let src = mdb_get_colbacktype_string(&*mdb, col);
            write_into_cbuf_bytes(&mut tmpstr, &String::from_utf8_lossy(&src));
        }
        tmpsiz = mdb_ascii2unicode(&mut *mdb, cstr_prefix(&tmpstr), &mut col_type);
        mdb_fill_temp_field(
            &mut fields[1],
            &col_type,
            tmpsiz,
            false,
            false,
            0,
            1,
        );

        // C: snprintf(tmpstr, sizeof, "%d", col->col_size)
        write_into_cbuf_bytes(&mut tmpstr, &col.col_size.to_string());
        tmpsiz = mdb_ascii2unicode(&mut *mdb, cstr_prefix(&tmpstr), &mut col_size);
        mdb_fill_temp_field(
            &mut fields[2],
            &col_size,
            tmpsiz,
            false,
            false,
            0,
            2,
        );

        let row_size: i32 =
            mdb_pack_row(&mut *mdb, &mut *ttable, &mut row_buffer, 3, &fields) as i32;
        mdb_add_row_to_pg(&mut *mdb, &mut *ttable, &row_buffer[..row_size as usize], row_size);
        (*ttable).num_rows += 1;
    }

    /* the column and table names are no good now */
    //mdb_sql_reset(sql);
    (*sql).cur_table = NonNull::new(ttable);
}


/// Find the (0-based) index of the column whose name matches `name`
/// case-insensitively, scanning the first `num_cols` columns.
fn mdb_sql_find_colbyname_bytes(table: &MdbTableDef, name: &[u8]) -> Option<usize> {
    table
        .columns
        .iter()
        .take(table.num_cols as usize)
        .position(|col| col.name_bytes().eq_ignore_ascii_case(name))
}

/// Resolve a sarg node's parent name to a table column.
pub unsafe fn mdb_sql_find_sargcol(node: &mut MdbSargNode, table: &mut MdbTableDef) -> i32 {
    let n: &mut MdbSargNode = &mut *node;

    if !mdb_is_relational_op(n.op) {
        return 0;
    }
    // Clone the stashed parent column name so the borrow of `n` ends before we
    // write `n.col` below.
    let Some(parent) = n.parent.clone() else {
        return 0;
    };

    if let Some(col_idx) = mdb_sql_find_colbyname_bytes(table, &parent) {
        n.col = Some(col_idx);
        let col_type = table.columns[col_idx].col_type;
        /* Do conversion to required target value type.
         * Plain integers are UNIX timestamps for backwards compatibility of parser
         */
        if col_type == MDB_DATETIME && n.value.is_int() {
            // Hand-rolled gmtime: convert UNIX timestamp seconds into
            // a `Tm`, populating only the fields `mdb_tm_to_date`
            // reads (tm_year, tm_mon, tm_mday, tm_hour, tm_min, tm_sec).
            let mut tm: Tm = Tm::default();
            let t = n.value.as_i32() as i64;
            unix_to_tm(t, &mut tm);
            let mut d = 0.0f64;
            mdb_tm_to_date(&mut tm, &mut d);
            n.value = MdbValue::DateTime(d);
        }
    }
    0
}


/// void mdb_sql_select(MdbSQL *sql)
pub unsafe fn mdb_sql_select(sql: &mut MdbSQL) {
    let Some(mdb) = (*sql).mdb else {
        mdb_sql_set_error(&mut *sql, "You must connect to a database first");
        return;
    };
    let mdb = mdb.as_ptr();
    let table: *mut MdbTableDef;
    let sql_tab: *mut MdbSQLTable;
    let mut sqlcol: *mut MdbSQLColumn;
    let mut found: i32 = 0;

    if (*sql).num_tables == 0 {
        return;
    }
    sql_tab = {
        let t = &mut (*sql).tables;
        &mut t[0] as *mut MdbSQLTable
    };

    let Some(table_ptr) = mdb_read_table_by_name(&mut *mdb, (*sql_tab).name_bytes(), MDB_TABLE) else {
        mdb_sql_set_error(
            &mut *sql,
            &format!(
                "{} is not a table in this database",
                (*sql_tab).name_string()
            ),
        );
        /* the column and table names are no good now */
        mdb_sql_reset(sql);
        return;
    };
    table = table_ptr.as_ptr();
    if !mdb_read_columns(&mut *mdb, &mut *table) {
        mdb_sql_set_error(
            &mut *sql,
            &format!(
                "Could not read columns of table {}",
                (*sql_tab).name_string()
            ),
        );
        /* the column and table names are no good now */
        mdb_sql_reset(sql);
        return;
    }

    if (*sql).sel_count != 0 && (*sql).sarg_tree.is_none() {
        let ttable: *mut MdbTableDef =
            mdb_create_temp_table(&mut *mdb, b"#count");
        let mut tmpstr: [u8; 32] = [0; 32];
        let mut row_cnt: [u8; 32] = [0; 32];
        let mut row_buffer: [u8; MDB_PGSIZE] = [0; MDB_PGSIZE];
        let mut fields: [MdbField; 1] = std::array::from_fn(|_| MdbField::default());
        let row_size: i32;
        let tmpsiz: i32;

        mdb_sql_add_temp_col(
            sql,
            &mut *ttable,
            0,
            b"count",
            MDB_TEXT,
            30,
            false,
        );
        // C: snprintf(tmpstr, sizeof, "%d", table->num_rows)
        write_into_cbuf_bytes(&mut tmpstr, &(*table).num_rows.to_string());
        tmpsiz = mdb_ascii2unicode(&mut *mdb, cstr_prefix(&tmpstr), &mut row_cnt);
        mdb_fill_temp_field(
            &mut fields[0],
            &row_cnt,
            tmpsiz,
            false,
            false,
            0,
            0,
        );
        row_size = mdb_pack_row(&mut *mdb, &mut *ttable, &mut row_buffer, 1, &fields) as i32;
        mdb_add_row_to_pg(&mut *mdb, &mut *ttable, &row_buffer[..row_size as usize], row_size);
        (*ttable).num_rows += 1;
        (*sql).cur_table = NonNull::new(ttable);
        mdb_free_tabledef(table);
        return;
    }

    mdb_read_indices(&mut *mdb, &mut *table);
    mdb_rewind_table(&mut *table);

    if (*sql).all_columns != 0 {
        for i in 0..(*table).num_cols {
            let name = mdb_column_ref(&(*table).columns, i as usize)
                .name_bytes()
                .to_vec();
            mdb_sql_add_column_bytes(&mut *sql, &name);
        }
    }
    /* verify all specified columns exist in this table */
    for i in 0..(*sql).num_columns {
        sqlcol = (*sql).columns[i as usize].as_mut() as *mut MdbSQLColumn;
        found = 0;
        for j in 0..(*table).num_cols {
            let col = mdb_column_ref(&(*table).columns, j as usize);
            if (*sqlcol)
                .name_bytes()
                .eq_ignore_ascii_case(col.name_bytes())
            {
                (*sqlcol).disp_size = mdb_col_disp_size(col);
                found = 1;
                break;
            }
        }
        if found == 0 {
            mdb_sql_set_error(
                &mut *sql,
                &format!("Column {} not found", (*sqlcol).name_string()),
            );
            mdb_index_scan_free(&mut *table);
            mdb_free_tabledef(table);
            mdb_sql_reset(sql);
            return;
        }
    }

    /*
     * resolve column names to MdbColumn structs
     */
    if let Some(sarg_tree) = (*sql).sarg_tree {
        let sarg_tree = sarg_tree.as_ptr();
        mdb_sql_walk_tree(&mut *sarg_tree, &mut |n| unsafe {
            mdb_sql_find_sargcol(n, &mut *table)
        });
        mdb_sql_walk_tree(&mut *sarg_tree, &mut |n| unsafe {
            mdb_find_indexable_sargs(&mut *table, n)
        });
    }
    /*
     * move the sarg_tree.
     * XXX - this won't work when we implement joins
     */
    (*table).sarg_tree = (*sql).sarg_tree.take();

    (*sql).cur_table = NonNull::new(table);
    mdb_index_scan_init(&mut *mdb, &mut *table);

    /* We know how many rows there are, so convert limit percentage
     * to an row count */
    if (*sql).limit != -1 && (*sql).limit_percent != 0 {
        (*sql).limit = ((*table).num_rows as f64 / 100.0 * (*sql).limit as f64) as i32;
        (*sql).limit_percent = 0;
    }

    let _ = found;
}

/// Bind SQL output column `colnum` (1-based): the underlying table column
/// allocates an owned `bind_size`-byte buffer. Returns the table column number
/// (1-based) or -1. (Was `void *varaddr, int *len_ptr`.)
///
/// int mdb_sql_bind_column(MdbSQL *sql, int colnum, void *varaddr, int *len_ptr)
pub unsafe fn mdb_sql_bind_column(sql: &mut MdbSQL, colnum: i32, bind_size: usize) -> i32 {
    let s: &MdbSQL = &*sql;
    if colnum <= 0 || colnum > s.num_columns as i32 {
        return -1;
    }

    /* sql columns are traditionally 1 based, so decrement colnum */
    let sqlcol = &s.columns[(colnum - 1) as usize];
    let Some(cur_table) = s.cur_table else {
        return -1;
    };
    mdb_bind_column_by_name(&mut *cur_table.as_ptr(), sqlcol.name_bytes(), bind_size)
}

/// int mdb_sql_bind_all(MdbSQL *sql)
pub unsafe fn mdb_sql_bind_all(sql: &mut MdbSQL) -> i32 {
    let Some(mdb) = (*sql).mdb else {
        return -1;
    };
    let bind_size = (*mdb.as_ptr()).bind_size;
    if (*sql).cur_table.is_none() {
        return -1;
    }
    for i in 0..(*sql).num_columns {
        let n = mdb_sql_bind_column(sql, (i + 1) as i32, bind_size);
        if n == -1 {
            mdb_sql_unbind_all(sql);
            return -1;
        }
        // Record the bound column's index in `cur_table`; the bytes are read
        // on demand via `mdb_sql_bound_value` (no stored alias pointer).
        (*sql).bound_values.push((n - 1) as usize);
    }
    (*sql).num_columns as i32
}

/// Read the current row's formatted value for bound result column `idx`
/// (0-based), as the NUL-terminated logical C-string bytes from the underlying
/// `cur_table` column. Empty slice if `idx` is out of range or there is no
/// current table. Replaces dereferencing the old `bound_values` alias pointer.
pub fn mdb_sql_bound_value(sql: &MdbSQL, idx: usize) -> &[u8] {
    let Some(&col_idx) = sql.bound_values.get(idx) else {
        return &[];
    };
    let Some(cur_table) = sql.cur_table else {
        return &[];
    };
    // SAFETY: `cur_table` is a live table whose columns outlive this borrow;
    // we only take a shared reference to its column list.
    let cols = unsafe { &cur_table.as_ref().columns };
    if col_idx >= cols.len() {
        return &[];
    }
    let col = mdb_column_ref(cols, col_idx);
    cstr_prefix(mdb_col_bound_value(col))
}

/// void mdb_sql_unbind_all(MdbSQL *sql)
pub fn mdb_sql_unbind_all(sql: &mut MdbSQL) {
    // The buffers are owned by the columns now; just drop the stored indices.
    (*sql).bound_values.clear();
}

/*
 * mdb_sql_fetch_row is now just a wrapper around mdb_fetch_row.
 *   It is left here only for backward compatibility.
 */
/// int mdb_sql_fetch_row(MdbSQL *sql, MdbTableDef *table)
pub unsafe fn mdb_sql_fetch_row(sql: &mut MdbSQL, table: &mut MdbTableDef) -> i32 {
    let mdb: *mut MdbHandle = (*sql).mdb.map_or(std::ptr::null_mut(), |h| h.as_ptr());
    let rc = mdb_fetch_row(&mut *mdb, &mut *table);
    if rc != 0 {
        let s: &mut MdbSQL = &mut *sql;
        if s.limit >= 0 && s.row_count + 1 > s.limit as i64 {
            return 0;
        }
        s.row_count += 1;
    }
    rc
}

/// void mdb_sql_dump_results(MdbSQL *sql)
pub unsafe fn mdb_sql_dump_results(sql: &mut MdbSQL) {
    let num_columns = (*sql).num_columns;
    let Some(cur_table) = (*sql).cur_table else {
        return;
    };
    let cur_table = cur_table.as_ptr();
    let mdb: *mut MdbHandle = (*sql).mdb.map_or(std::ptr::null_mut(), |h| h.as_ptr());

    /* print header */
    for j in 0..num_columns {
        let sqlcol: &MdbSQLColumn = &(*sql).columns[j as usize];
        print_break(sqlcol.disp_size, (j == 0) as i32);
    }
    println!();
    for j in 0..num_columns {
        let sqlcol: &MdbSQLColumn = &(*sql).columns[j as usize];
        print_value_bytes(sqlcol.name_bytes(), sqlcol.disp_size, (j == 0) as i32);
    }
    println!();
    for j in 0..num_columns {
        let sqlcol: &MdbSQLColumn = &(*sql).columns[j as usize];
        print_break(sqlcol.disp_size, (j == 0) as i32);
    }
    println!();

    /* print each row */
    while mdb_fetch_row(&mut *mdb, &mut *cur_table) != 0 {
        for j in 0..num_columns {
            let disp_size = (*sql).columns[j as usize].disp_size;
            let value = mdb_sql_bound_value(&*sql, j as usize);
            print_value_bytes(value, disp_size, (j == 0) as i32);
        }
        println!();
    }

    /* footer */
    for j in 0..num_columns {
        let sqlcol: &MdbSQLColumn = &(*sql).columns[j as usize];
        print_break(sqlcol.disp_size, (j == 0) as i32);
    }

    println!();

    /* the column and table names are no good now */
    mdb_sql_reset(sql);
}

/// MdbSQLSarg *mdb_sql_alloc_sarg(void)
// Declared in mdbsql.h; the parser allocates a zeroed MdbSQLSarg (g_malloc0).
pub fn mdb_sql_alloc_sarg() -> *mut MdbSQLSarg {
    Box::into_raw(Box::new(MdbSQLSarg {
        col_name: std::ptr::null_mut(),
        sarg: std::ptr::null_mut(),
    }))
}

/// int parse_sql(MdbSQL * mdb, const c_char* str)
///
/// Faithful port of the C epilogue body in parser.y: set up the (reentrant)
/// scanner over `str`, run `yyparse`, tear the scanner down, return the code.
/// Here the scanner (`Lexer`) is owned by the parser, so we hand it over to
/// `yyparse`, which consumes (and thereby destroys) it on return.
pub unsafe fn parse_sql(mdb: &mut MdbSQL, str: &[u8]) -> i32 {
    let lexer = crate::sql::lexer::Lexer::new(str);
    crate::sql::parser::yyparse(mdb, lexer)
}
