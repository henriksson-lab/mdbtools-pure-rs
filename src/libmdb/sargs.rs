//! Translation of `src/libmdb/sargs.c`

use crate::libmdb::data::mdb_col_to_string;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::{mdb_get_double, mdb_get_int16, mdb_get_int32, mdb_get_single};
use crate::libmdb::iconv::mdb_unicode2ascii;
use crate::libmdb::like::*;
use crate::libmdb::table::mdb_column;
use crate::mdbtools::*;
use std::cmp::Ordering;
use std::ffi::CStr;
use std::os::raw::{c_char, c_double, c_void};

/// `#define mdb_is_relational_op(x)` from mdbtools.h
#[inline]
fn mdb_is_relational_op(x: i32) -> bool {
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

/// Walk an sarg tree, calling `func` for each node until it requests pruning
/// (returns non-zero). `func` is an idiomatic Rust closure — the former
/// `void *data` userdata is captured by the closure instead.
pub unsafe fn mdb_sql_walk_tree(node: &mut MdbSargNode, func: &mut dyn FnMut(&mut MdbSargNode) -> i32) {
    if func(node) != 0 {
        return;
    }
    let left = sarg_child_ptr(&node.left);
    let right = sarg_child_ptr(&node.right);
    if !left.is_null() {
        mdb_sql_walk_tree(&mut *left, &mut *func);
    }
    if !right.is_null() {
        mdb_sql_walk_tree(&mut *right, &mut *func);
    }
}

/// Raw pointer to a child subtree (or null) — lets the recursive walkers keep
/// their pointer-based traversal now that the edges are owning `Option<Box>`.
#[inline]
pub fn sarg_child_ptr(child: &Option<Box<MdbSargNode>>) -> *mut MdbSargNode {
    match child {
        Some(b) => b.as_ref() as *const MdbSargNode as *mut MdbSargNode,
        None => std::ptr::null_mut(),
    }
}

/// Test a single sarg node against a byte-string column value.
pub unsafe fn mdb_test_string_bytes(node: &MdbSargNode, s: &[u8]) -> i32 {
    let value = node.value.as_bytes();
    if node.op == MDB_LIKE {
        return mdb_like_cmp_bytes(s, value);
    }
    if node.op == MDB_ILIKE {
        return mdb_ilike_cmp_bytes(s, value);
    }
    let ord = value.cmp(s);
    match node.op {
        MDB_EQUAL => (ord == Ordering::Equal) as i32,
        MDB_GT => (ord == Ordering::Less) as i32,
        MDB_LT => (ord == Ordering::Greater) as i32,
        MDB_GTEQ => (ord != Ordering::Greater) as i32,
        MDB_LTEQ => (ord != Ordering::Less) as i32,
        MDB_NEQ => (ord != Ordering::Equal) as i32,
        _ => {
            eprintln!("Calling mdb_test_sarg on unknown operator.  Add code to mdb_test_string() for operator {}", node.op);
            0
        }
    }
}

/// int mdb_test_int(MdbSargNode *node, gint32 i)
pub unsafe fn mdb_test_int(node: &MdbSargNode, i: i32) -> i32 {
    let val: i32 = node.value.as_i32();
    match node.op {
        //fprintf(stderr, "comparing %ld and %ld\n", i, node->value.i);
        MDB_EQUAL => (val == i) as i32,
        MDB_GT => (val < i) as i32,
        MDB_LT => (val > i) as i32,
        MDB_GTEQ => (val <= i) as i32,
        MDB_LTEQ => (val >= i) as i32,
        MDB_NEQ => (val != i) as i32,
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
pub unsafe fn mdb_test_double(op: i32, vd: c_double, d: c_double) -> i32 {
    match op {
        //fprintf(stderr, "comparing %lf and %lf\n", d, node->value.d);
        MDB_EQUAL => (vd == d) as i32,
        MDB_GT => (vd < d) as i32,
        MDB_LT => (vd > d) as i32,
        MDB_GTEQ => (vd <= d) as i32,
        MDB_LTEQ => (vd >= d) as i32,
        MDB_NEQ => (vd != d) as i32,
        _ => {
            eprintln!("Calling mdb_test_sarg on unknown operator.  Add code to mdb_test_double() for operator {}", op);
            0
        }
    }
}

/// Mark indexable sargs in an sarg tree. `table` owns the columns the node's
/// `col` index refers to.
pub unsafe fn mdb_find_indexable_sargs(table: &mut MdbTableDef, node: &mut MdbSargNode) -> i32 {
    let mut sarg = MdbSarg::default();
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
    if mdb_is_relational_op(node.op) {
        if let Some(ci) = node.col {
            //printf("op = %d value = %s\n", node->op, node->value.s);
            sarg.op = node.op;
            sarg.value = node.value.clone();
            mdb_add_sarg(&mut table.columns[ci], &sarg);
        }
    }
    0
}

/// int mdb_test_sarg(MdbHandle *mdb, MdbColumn *col, MdbSargNode *node, MdbField *field)
pub unsafe fn mdb_test_sarg(
    mdb: &mut MdbHandle,
    col: &MdbColumn,
    node: &mut MdbSargNode,
    field: &mut MdbField,
) -> i32 {
    let mut tmpbuf: [u8; 256] = [0; 256];
    let mut ret: i32 = 1;
    let col_ref = &*col;
    let field_ref = &*field;
    let node_ref = &*node;

    if node_ref.op == MDB_ISNULL {
        ret = field_ref.is_null as i32;
    } else if node_ref.op == MDB_NOTNULL {
        ret = (field_ref.is_null == 0) as i32;
    }
    match col_ref.col_type {
        MDB_BOOL => {
            ret = mdb_test_int(node_ref, (field_ref.is_null == 0) as i32);
        }
        MDB_BYTE | MDB_INT | MDB_LONGINT => {
            ret = mdb_test_int(node_ref, field_ref.value.as_i32());
        }
        MDB_FLOAT | MDB_DOUBLE => {
            ret = mdb_test_double(node_ref.op, node_ref.value.as_f64(), field_ref.value.as_f64());
        }
        MDB_TEXT => {
            let bytes = field_ref.value.as_bytes();
            mdb_unicode2ascii(
                mdb,
                bytes.as_ptr() as *const c_char,
                bytes.len(),
                tmpbuf.as_mut_ptr().cast::<c_char>(),
                std::mem::size_of_val(&tmpbuf),
            );
            let len = tmpbuf.iter().position(|&b| b == 0).unwrap_or(tmpbuf.len());
            ret = mdb_test_string_bytes(node_ref, &tmpbuf[..len]);
        }
        MDB_MEMO | MDB_REPID => {
            let page = (*mdb).pg_buf;
            let val = mdb_col_to_string(
                mdb,
                &page,
                field_ref.start,
                col_ref.col_type,
                mdb_get_int32(field_ref.value.as_bytes(), 0) as i32,
            );
            ret = mdb_test_string_bytes(node_ref, &val);
        }
        MDB_DATETIME => {
            ret = mdb_test_double(
                node_ref.op,
                poor_mans_trunc(node_ref.value.as_f64()),
                poor_mans_trunc(field_ref.value.as_f64()),
            );
        }
        _ => {
            eprintln!(
                "Calling mdb_test_sarg on unknown type.  Add code to mdb_test_sarg() for type {}",
                col_ref.col_type
            );
        }
    }
    ret
}

/// int mdb_find_field(int col_num, MdbField *fields, int num_fields)
pub unsafe fn mdb_find_field(col_num: i32, fields: *mut MdbField, num_fields: i32) -> i32 {
    let fields = std::slice::from_raw_parts(fields, num_fields as usize);
    match fields.iter().position(|f| f.colnum == col_num) {
        Some(i) => i as i32,
        None => -1,
    }
}

/// int mdb_test_sarg_node(MdbHandle *mdb, MdbSargNode *node, MdbField *fields, int num_fields)
///
/// `table` owns the columns the node's `col` index refers to (the node tree no
/// longer stores a raw `*mut MdbColumn`).
pub unsafe fn mdb_test_sarg_node(
    mdb: &mut MdbHandle,
    table: &MdbTableDef,
    node: &mut MdbSargNode,
    fields: *mut MdbField,
    num_fields: i32,
) -> i32 {
    let node_ref = &*node;
    if mdb_is_relational_op(node_ref.op) {
        /* for const = const expressions */
        let Some(ci) = node_ref.col else {
            return node_ref.value.as_i32();
        };
        let col: &MdbColumn = table.columns[ci].as_ref();
        let elem = mdb_find_field(col.col_num, fields, num_fields);
        if mdb_test_sarg(mdb, col, node, &mut *fields.add(elem as usize)) == 0 {
            return 0;
        }
    } else {
        /* logical op */
        match node_ref.op {
            MDB_NOT => {
                let left = sarg_child_ptr(&node_ref.left);
                let rc = mdb_test_sarg_node(mdb, table, &mut *left, fields, num_fields);
                return (rc == 0) as i32;
            }
            MDB_AND => {
                let left = sarg_child_ptr(&node_ref.left);
                let right = sarg_child_ptr(&node_ref.right);
                if mdb_test_sarg_node(mdb, table, &mut *left, fields, num_fields) == 0 {
                    return 0;
                }
                return mdb_test_sarg_node(mdb, table, &mut *right, fields, num_fields);
            }
            MDB_OR => {
                let left = sarg_child_ptr(&node_ref.left);
                let right = sarg_child_ptr(&node_ref.right);
                if mdb_test_sarg_node(mdb, table, &mut *left, fields, num_fields) != 0 {
                    return 1;
                }
                return mdb_test_sarg_node(mdb, table, &mut *right, fields, num_fields);
            }
            _ => {}
        }
    }
    1
}

/// int mdb_test_sargs(MdbTableDef *table, MdbField *fields, int num_fields)
pub unsafe fn mdb_test_sargs(
    table: &mut MdbTableDef,
    fields: *mut MdbField,
    num_fields: i32,
) -> i32 {
    let table_ref = &*table;
    let entry: *mut MdbCatalogEntry = &*table_ref.entry as *const MdbCatalogEntry as *mut MdbCatalogEntry;
    let mdb: *mut MdbHandle = (*entry).mdb;

    let node: *mut MdbSargNode = table_ref.sarg_tree;

    /* there may not be a sarg tree */
    if node.is_null() {
        return 1;
    }

    mdb_test_sarg_node(&mut *mdb, &*table, &mut *node, fields, num_fields)
}

/// int mdb_add_sarg(MdbColumn *col, MdbSarg *in_sarg)
pub unsafe fn mdb_add_sarg(col: &mut MdbColumn, in_sarg: &MdbSarg) -> i32 {
    // Deep-copy the borrowed source (the value-equivalent of the old
    // `g_memdup`); `MdbSarg` now owns heap data via `MdbValue`, so a bitwise
    // `ptr::read` would double-own the buffer.
    col.sargs.push(in_sarg.clone());
    col.num_sargs += 1;

    1
}


pub unsafe fn mdb_add_sarg_by_name_bytes(
    table: &mut MdbTableDef,
    colname: &[u8],
    in_sarg: &mut MdbSarg,
) -> i32 {
    let table_ref = &*table;
    for i in 0..table_ref.num_cols {
        let col = mdb_column(&table_ref.columns, i as usize);
        if (*col).name().to_bytes().eq_ignore_ascii_case(colname) {
            return mdb_add_sarg(&mut *col, &*in_sarg);
        }
    }
    /* else didn't find the column return 0! */
    0
}
