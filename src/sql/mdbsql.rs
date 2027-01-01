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

mod order;
mod values;
pub(crate) use order::OrderColumn;
use order::{resolve_order, sort_rows};
pub use values::*;

fn bytes_lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Bytes of `s` up to (not including) the first NUL — logical C-string content.
#[inline]
fn cstr_prefix(s: &[u8]) -> &[u8] {
    let n = s.iter().position(|&b| b == 0).unwrap_or(s.len());
    &s[..n]
}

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
    pub mdb: Option<Box<MdbHandle>>,
    pub all_columns: i32,
    pub sel_count: i32,
    pub num_columns: u32,
    pub columns: Vec<Box<MdbSQLColumn>>,
    pub num_tables: u32,
    pub tables: Vec<MdbSQLTable>,
    pub cur_table: Option<Box<MdbTableDef>>,
    /// Whether a sarg tree is currently being built (was a non-owning
    /// `Option<NonNull<MdbSargNode>>` alias to the `sarg_stack` root, but it was
    /// only ever tested with `is_some()`/`is_none()`, never dereferenced — so a
    /// plain flag suffices).
    pub has_sarg_tree: bool,
    /// Pending sarg nodes during parse, owned end-to-end (was
    /// `Vec<*mut MdbSargNode>` paired with `Box::into_raw`/`from_raw`). The
    /// stack is the sole owner of the partially-built tree. On teardown the
    /// stack is dropped (freeing every node); on a successful SELECT the root
    /// box is moved out of the stack into the table's owned `sarg_tree`.
    pub sarg_stack: Vec<Box<MdbSargNode>>,
    /// Indices (0-based) into `cur_table`'s column list for each bound output
    /// column, in result-column order. Replaces the old `Vec<*mut c_char>`
    /// that aliased each column's owned `bound_value` buffer: the bytes are now
    /// fetched on demand via [`mdb_sql_bound_value`] keyed off the column index,
    /// which removes a layer of raw aliasing pointers without changing behaviour
    /// (each column buffer is read NUL-terminated, exactly as the C-string
    /// aliases were).
    pub bound_values: Vec<usize>,
    /// C: `void *kludge_ttable_pg`. Dead in this port (only ever initialised to
    /// `None`; never read or written elsewhere), so the raw pointer is replaced
    /// with a pointer-free page-number placeholder rather than kept as a
    /// `NonNull`.
    pub kludge_ttable_pg: Option<u32>,
    pub max_rows: i64,
    pub error_msg: [u8; 1024],
    pub limit: i32,
    pub limit_percent: i32,
    pub row_count: i64,
    pub num_params: u32,
    params: std::collections::BTreeMap<u32, MdbValue>,
    pub(crate) order_by: Vec<OrderColumn>,
}

/// typedef struct { ... } MdbSQLColumn;
pub struct MdbSQLColumn {
    /// Source name before applying the output alias.
    pub col_name: Vec<u8>,
    pub qualifier: Option<Vec<u8>>,
    /// Source index in cur_table.columns, independent of output order.
    pub col: Option<usize>,
    pub name: Vec<u8>,
    pub disp_size: i32,
    /// if Some then cp parameter to here (caller-supplied result-binding target)
    /// KEEP: genuinely external FFI buffer — the application's own ODBC result
    /// buffer, owned outside this library; not convertible to an index/Box.
    pub bind_addr: Option<NonNull<c_void>>,
    pub bind_type: i32,
    /// KEEP: caller-supplied ODBC result-length target (external FFI buffer).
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

/// `#define mdb_sql_has_error(&*sql) ((sql)->error_msg[0] ? 1 : 0)`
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
pub fn yyparse(sql: &mut MdbSQL, lexer: crate::sql::lexer::Lexer) -> i32 {
    crate::sql::parser::yyparse(sql, lexer)
}

/// static MdbSargNode * mdb_sql_alloc_node(void)
///
/// Returns an owned `Box` (was `Box::into_raw`): nodes are now threaded through
/// the parser as owned boxes and only `into_raw`'d once, at the table boundary.
fn mdb_sql_alloc_node() -> Box<MdbSargNode> {
    Box::new(MdbSargNode::default())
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
pub fn mdb_sql_init() -> Box<MdbSQL> {
    Box::new(MdbSQL {
        mdb: None,
        all_columns: 0,
        sel_count: 0,
        num_columns: 0,
        columns: Vec::new(),
        num_tables: 0,
        tables: Vec::new(),
        cur_table: None,
        has_sarg_tree: false,
        sarg_stack: Vec::new(),
        bound_values: Vec::new(),
        kludge_ttable_pg: None,
        max_rows: -1,
        error_msg: [0; 1024],
        limit: -1,
        limit_percent: 0,
        row_count: 0,
        num_params: 0,
        params: Default::default(),
        order_by: Vec::new(),
    })
}

/// Parse and run a SQL query.
///
/// Returns `true` on success and `false` on error (was
/// `Option<NonNull<MdbSQL>>`: the `NonNull` was redundant — it only re-handed
/// the caller the `sql` it already owns, and every caller merely tested
/// `is_some()`/`is_none()` for success). The success/failure semantics are
/// preserved exactly: `false` where the C contract returned `NULL`, `true`
/// where it returned the handle.
pub fn mdb_sql_run_query(sql: &mut MdbSQL, querystr: &[u8]) -> bool {
    let max_rows = sql.max_rows;
    mdb_sql_reset(sql);
    sql.max_rows = max_rows;
    sql.error_msg[0] = 0;
    if parse_sql(sql, querystr) != 0 || mdb_sql_has_error(sql) != 0 {
        mdb_sql_reset(sql);
        return false;
    }
    if let Some(message) = sql.mdb.as_ref().and_then(|db| db.read_error.clone()) {
        mdb_sql_set_error(sql, &message);
        mdb_sql_reset(sql);
        return false;
    }
    if sql.cur_table.is_none() {
        return true;
    }
    if mdb_sql_bind_all(sql) == -1 {
        mdb_sql_set_error(
            sql,
            &format!(
                "Failed to bind columns for '{}' command",
                String::from_utf8_lossy(querystr)
            ),
        );
        return false;
    }

    true
}

/// void mdb_sql_set_maxrow(MdbSQL *sql, int maxrow)
pub fn mdb_sql_set_maxrow(sql: &mut MdbSQL, maxrow: i32) {
    sql.max_rows = maxrow as i64;
}

/// static void mdb_sql_free(MdbSQL *sql)
fn mdb_sql_free(sql: &mut MdbSQL) {
    /* Free MdbTableDef structures	*/
    if let Some(mut cur_table) = sql.cur_table.take() {
        mdb_index_scan_free(&mut cur_table);
        // `mdb_free_tabledef` only `.clear()`s the table's Vecs and `Box::from_raw`
        // drops it (and never frees the raw `sarg_tree` alias) — dropping the owned
        // box here is equivalent.
        drop(cur_table);
    }

    /* Free MdbSQLColumns and MdbSQLTables */
    sql.columns.clear();
    sql.tables.clear();

    /* Free sargs.
     *
     * The owned `sarg_stack` is the sole owner of any pending tree nodes;
     * clearing it drops (frees) every node, including the root. We clear the
     * build flag and the owned stack. On the SELECT success path the root box
     * has already been moved out of the stack into the table's owned
     * `sarg_tree`, so the stack is empty here. */
    sql.has_sarg_tree = false;
    sql.sarg_stack.clear();

    /* Free bindings  */
    mdb_sql_unbind_all(sql);
}

/// void mdb_sql_close(MdbSQL *sql)
pub fn mdb_sql_close(sql: &mut MdbSQL) {
    if let Some(mdb) = sql.mdb.take() {
        // SAFETY: `mdb_close` reclaims the box (it calls `Box::from_raw`), so we
        // hand it `Box::into_raw`.
        mdb_close(mdb);
    } else {
        mdb_sql_set_error(sql, "Not connected.");
    }
}

/// Open a database for a SQL session.
///
/// Returns a non-owning `NonNull` alias to the opened handle (still owned by
/// `sql.mdb` as a `Box`), or `None` on failure. KEPT as `Option<NonNull<..>>`
/// rather than collapsed to `bool` because at least one caller dereferences
/// the returned handle to configure it (e.g. `odbc::do_connect` calls
/// `mdb_set_date_fmt`/`mdb_set_shortdate_fmt` on it); it is a transient,
/// borrow-lifetime alias into `sql.mdb`, not a new owner.
pub fn mdb_sql_open(sql: &mut MdbSQL, db_name: &[u8]) -> Option<NonNull<MdbHandle>> {
    // SAFETY: libmdb file open; the returned `NonNull` points at a freshly
    // heap-allocated handle (via `Box::into_raw` inside `mdb_open`), which we
    // reclaim here as an owned `Box`.
    let mut opened = mdb_open(db_name, MdbFileFlags::MDB_NOFLAGS);
    let has_mdb_suffix = db_name.windows(4).any(|w| w == b".mdb");
    if opened.is_none() && !has_mdb_suffix {
        let mut with_suffix = db_name.to_vec();
        with_suffix.extend_from_slice(b".mdb");
        opened = mdb_open(&with_suffix, MdbFileFlags::MDB_NOFLAGS);
    }
    sql.mdb = opened;
    if sql.mdb.is_none() {
        mdb_sql_set_error(
            sql,
            &format!(
                "Unable to locate database {}",
                String::from_utf8_lossy(db_name)
            ),
        );
    }

    sql.mdb.as_deref_mut().map(NonNull::from)
}

/// void mdb_sql_push_node(MdbSQL *sql, MdbSargNode *node)
///
/// Takes ownership of `node` (was a raw `*mut`). The owned box is pushed onto
/// the stack; `sarg_tree` keeps a non-owning `NonNull` alias to it as the
/// current tree root.
pub fn mdb_sql_push_node(sql: &mut MdbSQL, node: Box<MdbSargNode>) {
    let s: &mut MdbSQL = &mut *sql;
    /*
     * Tree builds from bottom to top, so we should be left with
     * the correct tree root when done
     */
    s.has_sarg_tree = true;
    s.sarg_stack.push(node);
}

/// Pop the most recent pending sarg node from the parser stack, returning ownership.
/// Internal helper used by the tree builders so they can attach owned children
/// without `Box::into_raw`/`from_raw`.
fn mdb_sql_pop_node_owned(sql: &mut MdbSQL) -> Option<Box<MdbSargNode>> {
    let node = sql.sarg_stack.pop();
    sql.has_sarg_tree = !sql.sarg_stack.is_empty();
    node
}

/// Pop the most recent pending sarg node from the parser stack, returning ownership.
///
/// Public API (used by tests): returns the owned `Box` directly (was a
/// `NonNull` produced via `Box::leak`, which leaked the node). The caller now
/// owns the popped node and it is freed when the box drops.
pub fn mdb_sql_pop_node(sql: &mut MdbSQL) -> Option<Box<MdbSargNode>> {
    mdb_sql_pop_node_owned(sql)
}

/// void mdb_sql_add_not(MdbSQL *sql)
pub fn mdb_sql_add_not(sql: &mut MdbSQL) {
    // Pop the popped child as an owned box and attach it directly — no
    // `Box::into_raw`/`from_raw` round-trip.
    let Some(left) = mdb_sql_pop_node_owned(sql) else {
        mdb_sql_set_error(sql, "parse error near 'NOT'");
        mdb_sql_reset(sql);
        return;
    };
    let mut node = mdb_sql_alloc_node();
    node.op = MDB_NOT;
    node.left = Some(left);
    mdb_sql_push_node(sql, node);
}

/// void mdb_sql_add_or(MdbSQL *sql)
pub fn mdb_sql_add_or(sql: &mut MdbSQL) {
    let (Some(right), Some(left)) = (mdb_sql_pop_node_owned(sql), mdb_sql_pop_node_owned(sql))
    else {
        mdb_sql_set_error(sql, "parse error near 'OR'");
        mdb_sql_reset(sql);
        return;
    };
    let mut node = mdb_sql_alloc_node();
    node.op = MDB_OR;
    node.left = Some(left);
    node.right = Some(right);
    mdb_sql_push_node(sql, node);
}

/// void mdb_sql_add_and(MdbSQL *sql)
pub fn mdb_sql_add_and(sql: &mut MdbSQL) {
    let (Some(right), Some(left)) = (mdb_sql_pop_node_owned(sql), mdb_sql_pop_node_owned(sql))
    else {
        mdb_sql_set_error(sql, "parse error near 'AND'");
        mdb_sql_reset(sql);
        return;
    };
    let mut node = mdb_sql_alloc_node();
    node.op = MDB_AND;
    node.left = Some(left);
    node.right = Some(right);
    mdb_sql_push_node(sql, node);
}

/// void mdb_sql_dump_node(MdbSargNode *node, int level)
pub fn mdb_sql_dump_node(node: &MdbSargNode, level: i32) {
    let mylevel = level + 1;

    if level == 0 {
        print!("root  ");
    }
    for _ in 0..mylevel {
        print!("--->");
    }
    let n: &MdbSargNode = node;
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
    // Recurse straight into the owned child boxes via shared borrows
    // (dumping is read-only).
    if let Some(left) = node.left.as_deref() {
        print!("left  ");
        mdb_sql_dump_node(left, mylevel);
    }
    if let Some(right) = node.right.as_deref() {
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
                    if n == 0 || !(1..=12).contains(&val) {
                        return Err(());
                    }
                    tm.tm_mon = val as i32 - 1;
                    di += n;
                }
                b'd' | b'e' => {
                    let (val, n) = read_uint(data, di, 2);
                    if n == 0 || !(1..=31).contains(&val) {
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
    tm.tm_sec = (tod % 60) as i32;
    tm.tm_min = ((tod / 60) % 60) as i32;
    tm.tm_hour = ((tod / 3600) % 24) as i32;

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
    tm.tm_year = (year - 1900) as i32;
    tm.tm_mon = (m as i32) - 1;
    tm.tm_mday = d as i32;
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

pub fn mdb_sql_strptime_bytes(sql: &mut MdbSQL, data: &[u8], format: &[u8]) -> Option<Vec<u8>> {
    match parse_strptime(literal(data), literal(format)) {
        Ok(MdbValue::DateTime(value)) => Some(format!("{value:.6}").into_bytes()),
        Err(message) => {
            mdb_sql_set_error(sql, &message);
            mdb_sql_reset(sql);
            None
        }
        _ => None,
    }
}

fn quoted_body(bytes: &[u8]) -> Option<&[u8]> {
    bytes.strip_prefix(b"'").and_then(|b| b.strip_suffix(b"'"))
}

pub fn mdb_sql_eval_expr_bytes(sql: &mut MdbSQL, left: &[u8], op: i32, right: &[u8]) -> i32 {
    if let Err(message) = eval_literals(sql, literal(left), op, literal(right)) {
        mdb_sql_set_error(sql, &message);
        mdb_sql_reset(sql);
        return 1;
    }
    0
}

pub fn mdb_sql_add_sarg_bytes(
    sql: &mut MdbSQL,
    col_name: &[u8],
    op: i32,
    constant: Option<&[u8]>,
) -> i32 {
    if let Err(message) =
        add_predicate(sql, col_name, op, constant.map(literal).unwrap_or_default())
    {
        mdb_sql_set_error(sql, &message);
        return 1;
    }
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
    add_column(sql, None, column_name.to_vec(), None);
    0
}

pub(crate) fn add_column(
    sql: &mut MdbSQL,
    qualifier: Option<Vec<u8>>,
    col_name: Vec<u8>,
    alias: Option<Vec<u8>>,
) {
    sql.columns.push(Box::new(MdbSQLColumn {
        name: alias.unwrap_or_else(|| col_name.clone()),
        col_name,
        qualifier,
        col: None,
        disp_size: 0,
        bind_addr: None,
        bind_type: 0,
        bind_len: None,
        bind_max: 0,
    }));
    sql.num_columns = sql.columns.len() as u32;
}

pub fn mdb_sql_add_limit_bytes(sql: &mut MdbSQL, limit: &[u8], percent: i32) -> i32 {
    let Some(n) = std::str::from_utf8(limit)
        .ok()
        .and_then(|s| s.parse::<i32>().ok())
    else {
        return 1;
    };
    if n < 0 || (percent != 0 && n > 100) {
        return 1;
    }
    sql.limit = n;
    sql.limit_percent = percent;
    0
}

/// int mdb_sql_get_limit(MdbSQL *sql)
pub fn mdb_sql_get_limit(sql: &MdbSQL) -> i32 {
    sql.limit
}

pub fn mdb_sql_add_table_bytes(sql: &mut MdbSQL, table_name: &[u8]) -> i32 {
    sql.tables.push(MdbSQLTable {
        name: table_name.to_vec(),
        alias: None,
    });
    sql.num_tables = sql.tables.len() as u32;
    0
}

/// void mdb_sql_dump(MdbSQL *sql)
pub fn mdb_sql_dump(sql: &mut MdbSQL) {
    let s: &MdbSQL = &*sql;
    for c in &s.columns {
        println!("column = {}", c.name_string());
    }
    for t in &s.tables {
        println!("table = {}", t.name_string());
    }
}

/// void mdb_sql_exit(MdbSQL *sql)
///
/// Explicit-exit entry point mirroring the C API. Every owned field — the
/// bound-value indices, the sarg stack (`Vec<Box<MdbSargNode>>`), `cur_table`
/// (`Option<Box>`), and the inner `mdb` handle (`Option<Box<MdbHandle>>`) — frees
/// when the `Box` drops, so this is just an explicit `drop`.
pub fn mdb_sql_exit(sql: Box<MdbSQL>) {
    drop(sql);
}

/// void mdb_sql_reset(MdbSQL *sql)
pub fn mdb_sql_reset(sql: &mut MdbSQL) {
    mdb_sql_free(sql);

    let s: &mut MdbSQL = &mut *sql;
    /* Reset columns */
    s.num_columns = 0;

    /* Reset MdbSQL tables */
    s.num_tables = 0;

    s.all_columns = 0;
    s.sel_count = 0;
    s.max_rows = -1;
    s.row_count = 0;
    s.limit = -1;
    s.limit_percent = 0;
    s.order_by.clear();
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
pub fn mdb_sql_listtables(sql: &mut MdbSQL) {
    if sql.mdb.is_none() {
        mdb_sql_set_error(sql, "You must connect to a database first");
        return;
    }
    let mut fields: [MdbField; 1] = std::array::from_fn(|_| MdbField::default());
    let mut row_buffer: [u8; MDB_PGSIZE] = [0; MDB_PGSIZE];
    let mut tmpstr = [0u8; MDB_MAX_OBJ_NAME * 2 + 2];

    // Re-own the freshly heap-allocated temp table as a `Box` for the body, so
    // its fields can be accessed via safe references. It is `mdb`-independent,
    // so `&mut *ttable` and `sql.mdb` are disjoint borrows. Stored into
    // `sql.cur_table` (a `Box`) at the end.
    let mut ttable: Box<MdbTableDef> = {
        let mdb = sql.mdb.as_deref_mut().unwrap();
        if !mdb_read_catalog(mdb, MDB_TABLE) {
            mdb_sql_set_error(sql, "Cannot read database catalog");
            return;
        }
        // SAFETY: `mdb_create_temp_table` returns a fresh `Box::into_raw` ptr we own.
        mdb_create_temp_table(mdb, b"#listtables")
    };
    mdb_sql_add_temp_col(sql, &mut ttable, 0, b"Tables", MDB_TEXT, 30, false);

    let num_catalog = sql.mdb.as_deref().unwrap().catalog.len();
    /* add all user tables in catalog to list */
    for i in 0..num_catalog {
        let mdb = sql.mdb.as_deref_mut().unwrap();
        // Decide membership and copy the name out under a short shared borrow of
        // the catalog, so the later `&mut` use does not alias a live `&` view.
        let Some(entry) = mdb.catalog.get(i) else {
            return;
        };
        if mdb_is_user_table(entry) == 0 {
            continue;
        }
        let name = entry.name_bytes().to_vec();
        let tmpsiz = mdb_ascii2unicode(mdb, &name, &mut tmpstr);
        mdb_fill_temp_field(&mut fields[0], &tmpstr, tmpsiz, false, false, 0, 0);
        let row_size = mdb_pack_row(mdb, &mut ttable, &mut row_buffer, 1, &fields);
        if mdb_add_row_to_pg(mdb, &mut ttable, &row_buffer, row_size) == 0 {
            mdb_sql_set_error(sql, "Could not write temporary result row");
            return;
        }
        ttable.num_rows += 1;
    }
    sql.cur_table = Some(ttable);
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
    if col_num as usize != sql.columns.len() || col_num as usize != ttable.columns.len() {
        return -1;
    }
    let mut tcol = MdbColumn::default();

    mdb_fill_temp_col(&mut tcol, name, col_size, col_type, is_fixed);
    mdb_temp_table_add_col(&mut *ttable, &mut tcol);
    mdb_sql_add_column_bytes(&mut *sql, name);
    let sqlcol: &mut MdbSQLColumn = &mut sql.columns[col_num as usize];
    sqlcol.disp_size = mdb_col_disp_size(&tcol);
    sqlcol.col = Some(col_num as usize);

    0
}

/// void mdb_sql_describe_table(MdbSQL *sql)
pub fn mdb_sql_describe_table(sql: &mut MdbSQL) {
    if sql.mdb.is_none() {
        mdb_sql_set_error(sql, "You must connect to a database first");
        return;
    }
    let mut fields: [MdbField; 3] = std::array::from_fn(|_| MdbField::default());
    let mut tmpstr: [u8; 256] = [0; 256];
    let mut row_buffer: [u8; MDB_PGSIZE] = [0; MDB_PGSIZE];
    let mut col_name = [0u8; MDB_MAX_OBJ_NAME * 2 + 2];
    let mut col_type: [u8; 100] = [0; 100];
    let mut col_size: [u8; 100] = [0; 100];

    // Copy the table name bytes out up front so no borrow of `sql.tables`
    // survives across the later `mdb_sql_set_error`/`mdb_sql_reset` calls.
    let Some(tab) = sql.tables.first() else {
        mdb_sql_set_error(sql, "Missing table");
        return;
    };
    let tab_name = tab.name.clone();
    let tab_name_string = bytes_lossy(&tab_name);

    let mut table: Box<MdbTableDef> = {
        let mdb = sql.mdb.as_deref_mut().unwrap();
        match mdb_read_table_by_name(mdb, &tab_name, MDB_TABLE) {
            // SAFETY: fresh heap allocation from `mdb_read_table_by_name`.
            Some(t) => t,
            None => {
                mdb_sql_set_error(
                    sql,
                    &format!("{} is not a table in this database", tab_name_string),
                );
                /* the column and table names are no good now */
                mdb_sql_reset(sql);
                return;
            }
        }
    };

    {
        let mdb = sql.mdb.as_deref_mut().unwrap();
        // `table` is the live table just read; `mdb` is the live handle.
        if !mdb_read_columns(mdb, &mut table) {
            mdb_sql_set_error(
                sql,
                &format!("Could not read columns of table {}", tab_name_string),
            );
            /* the column and table names are no good now */
            // `table` drops here, equivalent to `mdb_free_tabledef(table)`.
            drop(table);
            mdb_sql_reset(sql);
            return;
        }
    }

    // Re-own the freshly heap-allocated temp table as a `Box` for the body.
    // SAFETY: `mdb_create_temp_table` returns a fresh `Box::into_raw` ptr we own.
    let mut ttable: Box<MdbTableDef> = {
        let mdb = sql.mdb.as_deref_mut().unwrap();
        mdb_create_temp_table(mdb, b"#describe")
    };

    mdb_sql_add_temp_col(sql, &mut ttable, 0, b"Column Name", MDB_TEXT, 30, false);
    mdb_sql_add_temp_col(sql, &mut ttable, 1, b"Type", MDB_TEXT, 20, false);
    mdb_sql_add_temp_col(sql, &mut ttable, 2, b"Size", MDB_TEXT, 10, false);

    for col in &table.columns {
        let mdb = sql.mdb.as_deref_mut().unwrap();
        let mut tmpsiz: i32 = mdb_ascii2unicode(mdb, col.name_bytes(), &mut col_name);
        mdb_fill_temp_field(&mut fields[0], &col_name, tmpsiz, false, false, 0, 0);

        // C: snprintf(tmpstr, sizeof, "%s", mdb_get_colbacktype_string(col))
        {
            let src = mdb_get_colbacktype_string(mdb, col);
            write_into_cbuf_bytes(&mut tmpstr, &String::from_utf8_lossy(&src));
        }
        tmpsiz = mdb_ascii2unicode(mdb, cstr_prefix(&tmpstr), &mut col_type);
        mdb_fill_temp_field(&mut fields[1], &col_type, tmpsiz, false, false, 0, 1);

        // C: snprintf(tmpstr, sizeof, "%d", col->col_size)
        write_into_cbuf_bytes(&mut tmpstr, &col.col_size.to_string());
        tmpsiz = mdb_ascii2unicode(mdb, cstr_prefix(&tmpstr), &mut col_size);
        mdb_fill_temp_field(&mut fields[2], &col_size, tmpsiz, false, false, 0, 2);

        let row_size: i32 = mdb_pack_row(mdb, &mut ttable, &mut row_buffer, 3, &fields) as i32;
        if mdb_add_row_to_pg(mdb, &mut ttable, &row_buffer, row_size) == 0 {
            mdb_sql_set_error(sql, "Could not write temporary result row");
            return;
        }
        ttable.num_rows += 1;
    }

    sql.cur_table = Some(ttable);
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

/// Resolve a single leaf built using the programmatic API.
pub fn mdb_sql_find_sargcol(node: &mut MdbSargNode, table: &mut MdbTableDef) -> i32 {
    i32::from(values::resolve(node, table, None).is_err())
}

fn count_result(sql: &mut MdbSQL, count: u64) {
    // SAFETY: `mdb_create_temp_table` returns a fresh `Box::into_raw` ptr we own.
    let mut ttable: Box<MdbTableDef> = {
        let mdb = sql.mdb.as_deref_mut().unwrap();
        mdb_create_temp_table(mdb, b"#count")
    };
    let mut tmpstr: [u8; 32] = [0; 32];
    let mut row_cnt: [u8; 32] = [0; 32];
    let mut row_buffer: [u8; MDB_PGSIZE] = [0; MDB_PGSIZE];
    let mut fields: [MdbField; 1] = std::array::from_fn(|_| MdbField::default());

    mdb_sql_add_temp_col(sql, &mut ttable, 0, b"count", MDB_TEXT, 30, false);
    // C: snprintf(tmpstr, sizeof, "%d", table->num_rows)
    write_into_cbuf_bytes(&mut tmpstr, &count.to_string());
    let mdb = sql.mdb.as_deref_mut().unwrap();
    let tmpsiz = mdb_ascii2unicode(mdb, cstr_prefix(&tmpstr), &mut row_cnt);
    mdb_fill_temp_field(&mut fields[0], &row_cnt, tmpsiz, false, false, 0, 0);
    let row_size = mdb_pack_row(mdb, &mut ttable, &mut row_buffer, 1, &fields) as i32;
    if mdb_add_row_to_pg(mdb, &mut ttable, &row_buffer, row_size) == 0 {
        mdb_sql_set_error(sql, "Could not write temporary result row");
        return;
    }
    ttable.num_rows += 1;
    sql.cur_table = Some(ttable);
}

pub(crate) fn check_qualifier(sql: &MdbSQL, qualifier: Option<&[u8]>) -> Result<(), String> {
    let Some(name) = qualifier else { return Ok(()) };
    if sql.tables.first().is_some_and(|t| {
        t.name.eq_ignore_ascii_case(name)
            || t.alias
                .as_ref()
                .is_some_and(|a| a.eq_ignore_ascii_case(name))
    }) {
        Ok(())
    } else {
        Err(format!(
            "Table {} is not in the FROM clause",
            bytes_lossy(name)
        ))
    }
}

pub fn mdb_sql_select(sql: &mut MdbSQL) {
    if let Err(message) = select(sql) {
        mdb_sql_set_error(sql, &message);
        mdb_sql_reset(sql);
    }
}

fn select(sql: &mut MdbSQL) -> Result<(), String> {
    let mdb = sql
        .mdb
        .as_deref_mut()
        .ok_or("You must connect to a database first")?;
    let name = sql.tables.first().ok_or("Missing table")?.name_bytes();
    let mut table = mdb_read_table_by_name(mdb, name, MDB_TABLE)
        .ok_or_else(|| format!("{} is not a table in this database", bytes_lossy(name)))?;
    if !mdb_read_columns(mdb, &mut table) {
        return Err(format!(
            "Could not read columns of table {}",
            bytes_lossy(name)
        ));
    }
    if sql.sel_count != 0 && !sql.has_sarg_tree {
        count_result(sql, u64::from(table.num_rows));
        return Ok(());
    }
    mdb_read_indices(mdb, &mut table);
    mdb_rewind_table(&mut table);
    if sql.all_columns != 0 {
        mdb_sql_add_column_bytes(sql, b"*");
    }
    for projection in std::mem::take(&mut sql.columns) {
        check_qualifier(sql, projection.qualifier.as_deref())?;
        if projection.col_name == b"*" {
            for col in &table.columns {
                mdb_sql_add_column_bytes(sql, col.name_bytes());
            }
        } else {
            sql.columns.push(projection);
        }
    }
    sql.num_columns = sql.columns.len() as u32;
    for output in &mut sql.columns {
        let ci = mdb_sql_find_colbyname_bytes(&table, &output.col_name)
            .ok_or_else(|| format!("Column {} not found", bytes_lossy(&output.col_name)))?;
        output.col = Some(ci);
        output.disp_size = mdb_col_disp_size(&table.columns[ci]);
    }
    let order = if sql.sel_count != 0 {
        Vec::new()
    } else {
        resolve_order(sql, &table)?
    };
    let mdb = sql.mdb.as_deref_mut().ok_or("Missing database")?;
    if let Some(mut root) = sql.sarg_stack.pop() {
        let mut result = Ok(());
        mdb_sql_walk_tree(&mut root, &mut |node| {
            if result.is_ok() {
                result = values::resolve(node, &table, Some(mdb));
            }
            i32::from(result.is_err())
        });
        result?;
        mdb_sql_walk_tree(&mut root, &mut |node| {
            mdb_find_indexable_sargs(&mut table, node)
        });
        table.sarg_tree = Some(root);
    }
    sql.has_sarg_tree = false;
    sql.sarg_stack.clear();
    mdb_index_scan_init(mdb, &mut table);
    if sql.sel_count != 0 {
        let mut count = 0u64;
        while mdb_fetch_row(mdb, &mut table) != 0 {
            count += 1;
        }
        mdb_index_scan_free(&mut table);
        if let Some(message) = mdb.read_error.clone() {
            return Err(message);
        }
        count_result(sql, count);
        return Ok(());
    }
    if !order.is_empty() {
        sort_rows(mdb, &mut table, &order);
    }
    if let Some(message) = mdb.read_error.clone() {
        return Err(message);
    }
    if sql.limit >= 0 && sql.limit_percent != 0 {
        sql.limit = (f64::from(table.num_rows) / 100. * f64::from(sql.limit)) as i32;
        sql.limit_percent = 0;
    }
    sql.cur_table = Some(table);
    Ok(())
}

/// Bind SQL output column `colnum` (1-based): the underlying table column
/// allocates an owned `bind_size`-byte buffer. Returns the table column number
/// (1-based) or -1. (Was `void *varaddr, int *len_ptr`.)
///
/// int mdb_sql_bind_column(MdbSQL *sql, int colnum, void *varaddr, int *len_ptr)
pub fn mdb_sql_bind_column(sql: &mut MdbSQL, colnum: i32, bind_size: usize) -> i32 {
    if colnum <= 0 || colnum > sql.num_columns as i32 {
        return -1;
    }

    let Some(output) = sql.columns.get((colnum - 1) as usize) else {
        return -1;
    };
    let Some(table) = sql.cur_table.as_deref_mut() else {
        return -1;
    };
    match output.col {
        Some(i) if i < table.columns.len() => mdb_bind_column(table, i as i32 + 1, bind_size),
        Some(_) => -1,
        None => mdb_bind_column_by_name(table, &output.col_name, bind_size),
    }
}

/// int mdb_sql_bind_all(MdbSQL *sql)
pub fn mdb_sql_bind_all(sql: &mut MdbSQL) -> i32 {
    let Some(mdb) = sql.mdb.as_deref() else {
        return -1;
    };
    let bind_size = mdb.bind_size;
    sql.bound_values.clear();
    if sql.cur_table.is_none() || sql.num_columns as usize != sql.columns.len() {
        return -1;
    }
    for i in 0..sql.num_columns {
        let n = mdb_sql_bind_column(sql, (i + 1) as i32, bind_size);
        if n == -1 {
            mdb_sql_unbind_all(sql);
            return -1;
        }
        // Record the bound column's index in `cur_table`; the bytes are read
        // on demand via `mdb_sql_bound_value` (no stored alias pointer).
        sql.bound_values.push((n - 1) as usize);
    }
    sql.num_columns as i32
}

/// Read the current row's formatted value for bound result column `idx`
/// (0-based), as the NUL-terminated logical C-string bytes from the underlying
/// `cur_table` column. Empty slice if `idx` is out of range or there is no
/// current table. Replaces dereferencing the old `bound_values` alias pointer.
pub fn mdb_sql_bound_value(sql: &MdbSQL, idx: usize) -> &[u8] {
    let Some(&col_idx) = sql.bound_values.get(idx) else {
        return &[];
    };
    let Some(cur_table) = sql.cur_table.as_deref() else {
        return &[];
    };
    let cols = &cur_table.columns;
    let Some(col) = cols.get(col_idx) else {
        return &[];
    };
    cstr_prefix(mdb_col_bound_value(col))
}

/// void mdb_sql_unbind_all(MdbSQL *sql)
pub fn mdb_sql_unbind_all(sql: &mut MdbSQL) {
    // The buffers are owned by the columns now; just drop the stored indices.
    sql.bound_values.clear();
}

/*
 * mdb_sql_fetch_row is now just a wrapper around mdb_fetch_row.
 *   It is left here only for backward compatibility.
 */
/// int mdb_sql_fetch_row(MdbSQL *sql, MdbTableDef *table)
pub fn mdb_sql_fetch_row(sql: &mut MdbSQL, table: &mut MdbTableDef) -> i32 {
    let Some(mdb) = sql.mdb.as_deref_mut() else {
        return 0;
    };
    if (sql.limit >= 0 && sql.row_count >= i64::from(sql.limit))
        || (sql.max_rows > 0 && sql.row_count >= sql.max_rows)
    {
        return 0;
    }
    let rc = mdb_fetch_row(mdb, table);
    if let Some(message) = mdb.read_error.clone() {
        mdb_sql_set_error(sql, &message);
        return 0;
    }
    if rc != 0 {
        sql.row_count = sql.row_count.saturating_add(1);
    }
    rc
}

/// Like [`mdb_sql_fetch_row`] but fetches against the SQL handle's own current
/// table, using disjoint mutable borrows of `sql.mdb` and `sql.cur_table` so no
/// raw-pointer aliasing is needed at the call site.
pub fn mdb_sql_fetch_cur_row(sql: &mut MdbSQL) -> i32 {
    let Some(mdb) = sql.mdb.as_deref_mut() else {
        return 0;
    };
    let Some(cur_table) = sql.cur_table.as_deref_mut() else {
        return 0;
    };
    if (sql.limit >= 0 && sql.row_count >= i64::from(sql.limit))
        || (sql.max_rows > 0 && sql.row_count >= sql.max_rows)
    {
        return 0;
    }
    let rc = mdb_fetch_row(mdb, cur_table);
    if let Some(message) = mdb.read_error.clone() {
        mdb_sql_set_error(sql, &message);
        return 0;
    }
    if rc != 0 {
        sql.row_count = sql.row_count.saturating_add(1);
    }
    rc
}

/// void mdb_sql_dump_results(MdbSQL *sql)
pub fn mdb_sql_dump_results(sql: &mut MdbSQL) {
    let num_columns = sql.columns.len();
    if sql.cur_table.is_none() {
        return;
    }

    /* print header */
    for j in 0..num_columns {
        let sqlcol: &MdbSQLColumn = &sql.columns[j];
        print_break(sqlcol.disp_size, (j == 0) as i32);
    }
    println!();
    for j in 0..num_columns {
        let sqlcol: &MdbSQLColumn = &sql.columns[j];
        print_value_bytes(sqlcol.name_bytes(), sqlcol.disp_size, (j == 0) as i32);
    }
    println!();
    for j in 0..num_columns {
        let sqlcol: &MdbSQLColumn = &sql.columns[j];
        print_break(sqlcol.disp_size, (j == 0) as i32);
    }
    println!();

    /* print each row */
    while mdb_sql_fetch_cur_row(sql) != 0 {
        for j in 0..num_columns {
            let disp_size = sql.columns[j].disp_size;
            let value = mdb_sql_bound_value(sql, j);
            print_value_bytes(value, disp_size, (j == 0) as i32);
        }
        println!();
    }

    /* footer */
    for j in 0..num_columns {
        let sqlcol: &MdbSQLColumn = &sql.columns[j];
        print_break(sqlcol.disp_size, (j == 0) as i32);
    }

    println!();

    /* the column and table names are no good now */
    mdb_sql_reset(sql);
}

/// int parse_sql(MdbSQL * mdb, const c_char* str)
///
/// Faithful port of the C epilogue body in parser.y: set up the (reentrant)
/// scanner over `str`, run `yyparse`, tear the scanner down, return the code.
/// Here the scanner (`Lexer`) is owned by the parser, so we hand it over to
/// `yyparse`, which consumes (and thereby destroys) it on return.
pub fn parse_sql(mdb: &mut MdbSQL, str: &[u8]) -> i32 {
    if let Some(db) = mdb.mdb.as_deref_mut() {
        db.read_error = None;
    }
    if str.contains(&0) {
        mdb_sql_set_error(mdb, "SQL text contains NUL byte");
        return 1;
    }
    let lexer = crate::sql::lexer::Lexer::new(str);
    crate::sql::parser::yyparse(mdb, lexer)
}
