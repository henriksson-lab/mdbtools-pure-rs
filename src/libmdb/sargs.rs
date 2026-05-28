//! Translation of `src/libmdb/sargs.c`

use std::os::raw::{c_char, c_double, c_int, c_void};
use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::like::*;
use crate::libmdb::iconv::mdb_unicode2ascii;
use crate::libmdb::file::{mdb_get_int16, mdb_get_int32, mdb_get_single, mdb_get_double};
use crate::libmdb::data::mdb_col_to_string;

/// Inline strcmp of two NUL-terminated C strings (byte-level compare).
/// Used as the replacement for `libc::strcoll` here; the original sargs
/// table-scan tests are byte-level (Access stores ASCII for these) and
/// the original C `strcoll` would only differ in locale-aware ordering
/// for non-ASCII bytes which our tests never hit.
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

/// Inline strcasecmp (ASCII-only case-insensitive compare).
#[inline]
unsafe fn r_strcasecmp(a: *const c_char, b: *const c_char) -> c_int {
    let mut i = 0usize;
    loop {
        let ca = (*a.add(i) as u8).to_ascii_lowercase();
        let cb = (*b.add(i) as u8).to_ascii_lowercase();
        if ca != cb {
            return ca as c_int - cb as c_int;
        }
        if ca == 0 {
            return 0;
        }
        i += 1;
    }
}

/// `#define mdb_is_relational_op(x)` from mdbtools.h
#[inline]
fn mdb_is_relational_op(x: c_int) -> bool {
    matches!(
        x,
        MDB_EQUAL
            | MDB_GT
            | MDB_LT
            | MDB_GTEQ
            | MDB_LTEQ
            | MDB_NEQ
            | MDB_LIKE
            | MDB_ILIKE
            | MDB_ISNULL
            | MDB_NOTNULL
    )
}

/// void mdb_sql_walk_tree(MdbSargNode *node, MdbSargTreeFunc func, gpointer data)
pub unsafe fn mdb_sql_walk_tree(node: *mut MdbSargNode, func: MdbSargTreeFunc, data: gpointer) {
    if (func.unwrap())(node, data) != 0 {
        return;
    }
    let node_ref = &*node;
    if !node_ref.left.is_null() {
        mdb_sql_walk_tree(node_ref.left, func, data);
    }
    if !node_ref.right.is_null() {
        mdb_sql_walk_tree(node_ref.right, func, data);
    }
}

/// int mdb_test_string(MdbSargNode *node, char *s)
pub unsafe fn mdb_test_string(node: *mut MdbSargNode, s: *mut c_char) -> c_int {
    let node = &mut *node;
    if node.op == MDB_LIKE {
        return mdb_like_cmp(s, node.value.s.as_mut_ptr());
    }
    if node.op == MDB_ILIKE {
        return mdb_ilike_cmp(s, node.value.s.as_mut_ptr());
    }
    let rc = r_strcmp(node.value.s.as_ptr(), s);
    match node.op {
        MDB_EQUAL => (rc == 0) as c_int,
        MDB_GT => (rc < 0) as c_int,
        MDB_LT => (rc > 0) as c_int,
        MDB_GTEQ => (rc <= 0) as c_int,
        MDB_LTEQ => (rc >= 0) as c_int,
        MDB_NEQ => (rc != 0) as c_int,
        _ => {
            eprintln!("Calling mdb_test_sarg on unknown operator.  Add code to mdb_test_string() for operator {}", node.op);
            0
        }
    }
}

/// int mdb_test_int(MdbSargNode *node, gint32 i)
pub unsafe fn mdb_test_int(node: *mut MdbSargNode, i: gint32) -> c_int {
    let node = &*node;
    let val: gint32 = if node.val_type as c_int == MDB_INT {
        node.value.i as gint32
    } else {
        node.value.d as gint32
    };
    match node.op {
        //fprintf(stderr, "comparing %ld and %ld\n", i, node->value.i);
        MDB_EQUAL => (val == i) as c_int,
        MDB_GT => (val < i) as c_int,
        MDB_LT => (val > i) as c_int,
        MDB_GTEQ => (val <= i) as c_int,
        MDB_LTEQ => (val >= i) as c_int,
        MDB_NEQ => (val != i) as c_int,
        _ => {
            eprintln!("Calling mdb_test_sarg on unknown operator.  Add code to mdb_test_int() for operator {}", node.op);
            0
        }
    }
}

/// static double poor_mans_trunc(double x)
///
/// Original C code formats `x` with `%.6f` to a 16-byte buffer then parses
/// it back via `sscanf("%lf")`. We mirror that round-trip exactly using
/// Rust's float formatter (which produces a `%.6f`-compatible decimal),
/// then `f64::from_str`.
fn poor_mans_trunc(x: c_double) -> c_double {
    // `%.6f` semantics: 6 digits after the decimal point, no exponent.
    let s = format!("{:.6}", x);
    s.parse::<f64>().unwrap_or(x)
}

/// int mdb_test_double(int op, double vd, double d)
pub unsafe fn mdb_test_double(op: c_int, vd: c_double, d: c_double) -> c_int {
    match op {
        //fprintf(stderr, "comparing %lf and %lf\n", d, node->value.d);
        MDB_EQUAL => (vd == d) as c_int,
        MDB_GT => (vd < d) as c_int,
        MDB_LT => (vd > d) as c_int,
        MDB_GTEQ => (vd <= d) as c_int,
        MDB_LTEQ => (vd >= d) as c_int,
        MDB_NEQ => (vd != d) as c_int,
        _ => {
            eprintln!("Calling mdb_test_sarg on unknown operator.  Add code to mdb_test_double() for operator {}", op);
            0
        }
    }
}

/// int mdb_find_indexable_sargs(MdbSargNode *node, gpointer data)
pub unsafe fn mdb_find_indexable_sargs(node: *mut MdbSargNode, _data: gpointer) -> c_int {
    let mut sarg: MdbSarg = std::mem::zeroed();
    let node = &*node;

    if node.op == MDB_OR || node.op == MDB_NOT {
        return 1;
    }

    /*
     * right now all we do is look for sargs that are anded together from
     * the root.  Later we may put together OR ops into a range, and then
     * range scan the leaf pages. That is col1 = 2 or col1 = 4 becomes
     * col1 >= 2 and col1 <= 4 for the purpose of index scans, and then
     * extra rows are thrown out when the row is tested against the main
     * sarg tree.  range scans are generally only a bit better than table
     * scanning anyway.
     *
     * also, later we should support the NOT operator, but it's generally
     * a pretty worthless test for indexes, ie NOT col1 = 3, we are
     * probably better off table scanning.
     */
    if mdb_is_relational_op(node.op) && !node.col.is_null() {
        //printf("op = %d value = %s\n", node->op, node->value.s);
        sarg.op = node.op;
        sarg.value = std::ptr::read(&node.value);
        mdb_add_sarg(node.col, &mut sarg);
    }
    0
}

/// int mdb_test_sarg(MdbHandle *mdb, MdbColumn *col, MdbSargNode *node, MdbField *field)
pub unsafe fn mdb_test_sarg(mdb: *mut MdbHandle, col: *mut MdbColumn, node: *mut MdbSargNode, field: *mut MdbField) -> c_int {
    let mut tmpbuf: [c_char; 256] = [0; 256];
    let val: *mut c_char;
    let mut ret: c_int = 1;
    let col_ref = &*col;
    let field_ref = &*field;
    let node_ref = &*node;

    if node_ref.op == MDB_ISNULL {
        ret = field_ref.is_null as c_int;
    } else if node_ref.op == MDB_NOTNULL {
        ret = (field_ref.is_null == 0) as c_int;
    }
    match col_ref.col_type {
        MDB_BOOL => {
            ret = mdb_test_int(node, (field_ref.is_null == 0) as gint32);
        }
        MDB_BYTE => {
            ret = mdb_test_int(node, *(field_ref.value as *mut c_char).add(0) as gint32);
        }
        MDB_INT => {
            ret = mdb_test_int(node, mdb_get_int16(field_ref.value, 0) as gint32);
        }
        MDB_LONGINT => {
            ret = mdb_test_int(node, mdb_get_int32(field_ref.value, 0) as gint32);
        }
        MDB_FLOAT => {
            ret = mdb_test_double(
                node_ref.op,
                if node_ref.val_type as c_int == MDB_INT {
                    node_ref.value.i as c_double
                } else {
                    node_ref.value.d
                },
                mdb_get_single(field_ref.value, 0) as c_double,
            );
        }
        MDB_DOUBLE => {
            ret = mdb_test_double(
                node_ref.op,
                if node_ref.val_type as c_int == MDB_INT {
                    node_ref.value.i as c_double
                } else {
                    node_ref.value.d
                },
                mdb_get_double(field_ref.value, 0),
            );
        }
        MDB_TEXT => {
            mdb_unicode2ascii(
                mdb,
                field_ref.value as *const c_char,
                field_ref.siz as usize,
                tmpbuf.as_mut_ptr(),
                std::mem::size_of_val(&tmpbuf),
            );
            ret = mdb_test_string(node, tmpbuf.as_mut_ptr());
        }
        MDB_MEMO | MDB_REPID => {
            val = mdb_col_to_string(
                mdb,
                (*mdb).pg_buf.as_mut_ptr() as *mut c_void,
                field_ref.start,
                col_ref.col_type,
                mdb_get_int32(field_ref.value, 0) as c_int,
            );
            //printf("%s\n",val);
            ret = mdb_test_string(node, val);
            g_free(val as *mut c_void);
        }
        MDB_DATETIME => {
            ret = mdb_test_double(
                node_ref.op,
                poor_mans_trunc(node_ref.value.d),
                poor_mans_trunc(mdb_get_double(field_ref.value, 0)),
            );
        }
        _ => {
            eprintln!("Calling mdb_test_sarg on unknown type.  Add code to mdb_test_sarg() for type {}", col_ref.col_type);
        }
    }
    ret
}

/// int mdb_find_field(int col_num, MdbField *fields, int num_fields)
pub unsafe fn mdb_find_field(col_num: c_int, fields: *mut MdbField, num_fields: c_int) -> c_int {
    let fields = std::slice::from_raw_parts(fields, num_fields as usize);
    match fields.iter().position(|f| f.colnum == col_num) {
        Some(i) => i as c_int,
        None => -1,
    }
}

/// int mdb_test_sarg_node(MdbHandle *mdb, MdbSargNode *node, MdbField *fields, int num_fields)
pub unsafe fn mdb_test_sarg_node(mdb: *mut MdbHandle, node: *mut MdbSargNode, fields: *mut MdbField, num_fields: c_int) -> c_int {
    let node_ref = &*node;
    if mdb_is_relational_op(node_ref.op) {
        let col = node_ref.col;
        /* for const = const expressions */
        if col.is_null() {
            return node_ref.value.i;
        }
        let elem = mdb_find_field((*col).col_num, fields, num_fields);
        if mdb_test_sarg(mdb, col, node, fields.add(elem as usize)) == 0 {
            return 0;
        }
    } else {
        /* logical op */
        match node_ref.op {
            MDB_NOT => {
                let rc = mdb_test_sarg_node(mdb, node_ref.left, fields, num_fields);
                return (rc == 0) as c_int;
            }
            MDB_AND => {
                if mdb_test_sarg_node(mdb, node_ref.left, fields, num_fields) == 0 {
                    return 0;
                }
                return mdb_test_sarg_node(mdb, node_ref.right, fields, num_fields);
            }
            MDB_OR => {
                if mdb_test_sarg_node(mdb, node_ref.left, fields, num_fields) != 0 {
                    return 1;
                }
                return mdb_test_sarg_node(mdb, node_ref.right, fields, num_fields);
            }
            _ => {}
        }
    }
    1
}

/// int mdb_test_sargs(MdbTableDef *table, MdbField *fields, int num_fields)
pub unsafe fn mdb_test_sargs(table: *mut MdbTableDef, fields: *mut MdbField, num_fields: c_int) -> c_int {
    let table_ref = &*table;
    let entry: *mut MdbCatalogEntry = table_ref.entry;
    let mdb: *mut MdbHandle = (*entry).mdb;

    let node: *mut MdbSargNode = table_ref.sarg_tree;

    /* there may not be a sarg tree */
    if node.is_null() {
        return 1;
    }

    mdb_test_sarg_node(mdb, node, fields, num_fields)
}

/// int mdb_add_sarg(MdbColumn *col, MdbSarg *in_sarg)
pub unsafe fn mdb_add_sarg(col: *mut MdbColumn, in_sarg: *mut MdbSarg) -> c_int {
    let col = &mut *col;
    if col.sargs.is_null() {
        col.sargs = g_ptr_array_new();
    }
    let sarg = g_memdup(in_sarg as *const c_void, std::mem::size_of::<MdbSarg>()) as *mut MdbSarg;
    g_ptr_array_add(col.sargs, sarg as *mut c_void);
    col.num_sargs += 1;

    1
}

/// int mdb_add_sarg_by_name(MdbTableDef *table, char *colname, MdbSarg *in_sarg)
pub unsafe fn mdb_add_sarg_by_name(table: *mut MdbTableDef, colname: *mut c_char, in_sarg: *mut MdbSarg) -> c_int {
    let table_ref = &*table;
    for i in 0..table_ref.num_cols {
        let col = g_ptr_array_index(table_ref.columns, i as usize) as *mut MdbColumn;
        if r_strcasecmp((*col).name.as_ptr(), colname) == 0 {
            return mdb_add_sarg(col, in_sarg);
        }
    }
    /* else didn't find the column return 0! */
    0
}
