//! Translation of `src/libmdb/sargs.c`

use crate::libmdb::data::{mdb_col_to_string, mdbi_fixed_value_ok};
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::{mdb_get_double, mdb_get_int16, mdb_get_int32, mdb_get_single};
use crate::libmdb::iconv::mdb_unicode2ascii;
use crate::libmdb::like::*;
use crate::mdbtools::*;
use std::cmp::Ordering;
use std::os::raw::c_double;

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
pub fn mdb_sql_walk_tree(node: &mut MdbSargNode, func: &mut dyn FnMut(&mut MdbSargNode) -> i32) {
    if func(node) != 0 {
        return;
    }
    if let Some(left) = node.left.as_deref_mut() {
        mdb_sql_walk_tree(left, func);
    }
    if let Some(right) = node.right.as_deref_mut() {
        mdb_sql_walk_tree(right, func);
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
pub fn mdb_test_string_bytes(node: &MdbSargNode, s: &[u8]) -> i32 {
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

/// int mdb_test_int(MdbSargNode *node, i32 i)
pub fn mdb_test_int(node: &MdbSargNode, i: i32) -> i32 {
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
pub fn mdb_test_double(op: i32, vd: c_double, d: c_double) -> i32 {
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
pub fn mdb_find_indexable_sargs(table: &mut MdbTableDef, node: &mut MdbSargNode) -> i32 {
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
        if let Some(col) = node.col.and_then(|ci| table.columns.get_mut(ci)) {
            if matches!(node.op, MDB_ISNULL | MDB_NOTNULL)
                || (col.col_type == MDB_LONGINT && !node.value.is_int())
            {
                return 0;
            }
            //printf("op = %d value = %s\n", node->op, node->value.s);
            sarg.op = node.op;
            sarg.value = node.value.clone();
            mdb_add_sarg(col, &sarg);
        }
    }
    0
}

/// JET NUMERIC stores the sign followed by four little-endian 32-bit
/// words in order from most to least significant.
pub(crate) fn numeric_value(bytes: &[u8], scale: i32) -> Option<f64> {
    let mut magnitude = 0u128;
    for chunk in bytes.get(1..17)?.as_chunks::<4>().0 {
        magnitude = (magnitude << 32) | u128::from(u32::from_le_bytes(*chunk));
    }
    let sign = if bytes[0] & 0x80 != 0 { -1. } else { 1. };
    Some(sign * magnitude as f64 / 10f64.powi(scale.clamp(0, 255)))
}

fn field_null(mdb: &mut MdbHandle, col: &MdbColumn, field: &MdbField) -> bool {
    col.col_type != MDB_BOOL
        && (field.is_null != 0
            || !field.value.is_set()
            || field.siz < 0
            || !mdbi_fixed_value_ok(mdb, col.col_type, field.siz))
}

pub fn mdb_test_sarg(
    mdb: &mut MdbHandle,
    col: &MdbColumn,
    node: &MdbSargNode,
    field: &mut MdbField,
) -> i32 {
    let null = field_null(mdb, col, field);
    match node.op {
        MDB_ISNULL => return i32::from(null),
        MDB_NOTNULL => return i32::from(!null),
        _ if null => return 0,
        _ => {}
    }
    let mut expected = node.value.as_f64();
    let value = &field.value;
    let actual = match col.col_type {
        MDB_BOOL => f64::from(field.is_null == 0),
        MDB_BYTE | MDB_LONGINT => value.as_f64(),
        MDB_INT => f64::from(value.as_i32() as i16),
        MDB_COMPLEX => match value {
            MdbValue::Int(i) => f64::from(*i),
            _ => f64::from(mdb_get_int32(value.as_bytes(), 0) as i32),
        },
        MDB_FLOAT => {
            expected = f64::from(expected as f32);
            value.as_f64()
        }
        MDB_DOUBLE => value.as_f64(),
        MDB_DATETIME => {
            expected = poor_mans_trunc(expected);
            poor_mans_trunc(value.as_f64())
        }
        MDB_MONEY => {
            let amount = if let MdbValue::Money(m) = value {
                *m
            } else {
                let Some(raw) = value.as_bytes().first_chunk::<8>() else {
                    return 0;
                };
                i64::from_le_bytes(*raw)
            };
            amount as f64 / 10000.
        }
        MDB_NUMERIC => {
            let Some(number) = numeric_value(value.as_bytes(), col.col_prec) else {
                return 0;
            };
            number
        }
        MDB_TEXT => {
            let mut tmpbuf = [0; 1024];
            mdb_unicode2ascii(mdb, value.as_bytes(), &mut tmpbuf);
            let len = tmpbuf.iter().position(|&b| b == 0).unwrap_or(tmpbuf.len());
            return mdb_test_string_bytes(node, &tmpbuf[..len]);
        }
        MDB_MEMO | MDB_REPID => {
            if field.start < 0 || field.start as usize + field.siz as usize > mdb.pg_buf.len() {
                return 0;
            }
            let page = mdb.pg_buf;
            let bytes = mdb_col_to_string(mdb, &page, field.start, col.col_type, field.siz);
            return mdb_test_string_bytes(node, &bytes);
        }
        _ => return 0,
    };
    mdb_test_double(node.op, expected, actual)
}

/// int mdb_find_field(int col_num, MdbField *fields, int num_fields)
/// (the `num_fields` count is implied by the slice length)
pub fn mdb_find_field(col_num: i32, fields: &[MdbField]) -> i32 {
    match fields.iter().position(|f| f.colnum == col_num) {
        Some(i) => i as i32,
        None => -1,
    }
}

/// int mdb_test_sarg_node(MdbHandle *mdb, MdbSargNode *node, MdbField *fields, int num_fields)
///
/// `table` owns the columns the node's `col` index refers to (the node tree no
/// longer stores a raw `*mut MdbColumn`).
pub fn mdb_test_sarg_node(
    mdb: &mut MdbHandle,
    table: &MdbTableDef,
    node: &MdbSargNode,
    fields: &mut [MdbField],
) -> i32 {
    i32::from(evaluate(mdb, table, node, fields) == Some(true))
}

// None is SQL UNKNOWN. Collapse it to false only at the WHERE boundary.
fn evaluate(
    mdb: &mut MdbHandle,
    table: &MdbTableDef,
    node: &MdbSargNode,
    fields: &mut [MdbField],
) -> Option<bool> {
    if mdb_is_relational_op(node.op) {
        let Some(ci) = node.col else {
            let value = node.value.as_i32();
            return (value >= 0).then_some(value != 0);
        };
        let col = table.columns.get(ci)?;
        // Cracked fields carry the column position, not the physical column
        // number. They can differ after a column is deleted.
        let index = if fields
            .get(ci)
            .is_some_and(|field| field.colnum == ci as i32)
        {
            ci
        } else {
            fields.iter().position(|field| field.colnum == ci as i32)?
        };
        let field = fields.get_mut(index)?;
        if !matches!(node.op, MDB_ISNULL | MDB_NOTNULL) && field_null(mdb, col, field) {
            return None;
        }
        return Some(mdb_test_sarg(mdb, col, node, field) != 0);
    }
    let lhs = evaluate(mdb, table, node.left.as_deref()?, fields);
    let mut rhs = || evaluate(mdb, table, node.right.as_deref()?, fields);
    match node.op {
        MDB_NOT => lhs.map(|b| !b),
        MDB_AND if lhs == Some(false) => Some(false),
        MDB_OR if lhs == Some(true) => Some(true),
        MDB_AND => match rhs() {
            Some(false) => Some(false),
            Some(true) => lhs,
            None => None,
        },
        MDB_OR => match rhs() {
            Some(true) => Some(true),
            Some(false) => lhs,
            None => None,
        },
        _ => None,
    }
}

/// int mdb_test_sargs(MdbTableDef *table, MdbField *fields, int num_fields)
pub fn mdb_test_sargs(
    mdb: &mut MdbHandle,
    table: &mut MdbTableDef,
    fields: &mut [MdbField],
) -> i32 {
    /* there may not be a sarg tree */
    let Some(node) = table.sarg_tree.as_deref() else {
        return 1;
    };

    mdb_test_sarg_node(&mut *mdb, table, node, fields)
}

/// int mdb_add_sarg(MdbColumn *col, MdbSarg *in_sarg)
pub fn mdb_add_sarg(col: &mut MdbColumn, in_sarg: &MdbSarg) -> i32 {
    // Deep-copy the borrowed source (the value-equivalent of the old
    // `g_memdup`); `MdbSarg` now owns heap data via `MdbValue`, so a bitwise
    // `ptr::read` would double-own the buffer.
    col.sargs.push(in_sarg.clone());
    col.num_sargs = col.sargs.len() as u32;
    col.idx_sarg_cache.clear();

    1
}

pub fn mdb_add_sarg_by_name_bytes(
    table: &mut MdbTableDef,
    colname: &[u8],
    in_sarg: &mut MdbSarg,
) -> i32 {
    for col in &mut table.columns {
        if col.name_bytes().eq_ignore_ascii_case(colname) {
            return mdb_add_sarg(col, in_sarg);
        }
    }
    /* else didn't find the column return 0! */
    0
}
