//! Translation of `src/libmdb/sargs.c`

use std::os::raw::{c_char, c_double, c_int, c_void};
use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::like::*;
use crate::libmdb::iconv::mdb_unicode2ascii;
use crate::libmdb::file::{mdb_get_int16, mdb_get_int32, mdb_get_single, mdb_get_double};
use crate::libmdb::data::mdb_col_to_string;

unsafe fn stderr_file() -> *mut libc::FILE {
    extern "C" {
        static mut stderr: *mut libc::FILE;
    }
    stderr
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

/// void mdb_sql_walk_tree(MdbSargNode *node, MdbSargTreeFunc func, gpointer data)
pub unsafe fn mdb_sql_walk_tree(node: *mut MdbSargNode, func: MdbSargTreeFunc, data: gpointer) {
    if (func.unwrap())(node, data) != 0 {
        return;
    }
    if !(*node).left.is_null() {
        mdb_sql_walk_tree((*node).left, func, data);
    }
    if !(*node).right.is_null() {
        mdb_sql_walk_tree((*node).right, func, data);
    }
}

/// int mdb_test_string(MdbSargNode *node, char *s)
pub unsafe fn mdb_test_string(node: *mut MdbSargNode, s: *mut c_char) -> c_int {
    let rc: c_int;

    if (*node).op == MDB_LIKE {
        return mdb_like_cmp(s, (*node).value.s.as_mut_ptr());
    }
    if (*node).op == MDB_ILIKE {
        return mdb_ilike_cmp(s, (*node).value.s.as_mut_ptr());
    }
    rc = libc::strcoll((*node).value.s.as_ptr(), s);
    match (*node).op {
        MDB_EQUAL => {
            if rc == 0 {
                return 1;
            }
        }
        MDB_GT => {
            if rc < 0 {
                return 1;
            }
        }
        MDB_LT => {
            if rc > 0 {
                return 1;
            }
        }
        MDB_GTEQ => {
            if rc <= 0 {
                return 1;
            }
        }
        MDB_LTEQ => {
            if rc >= 0 {
                return 1;
            }
        }
        MDB_NEQ => {
            if rc != 0 {
                return 1;
            }
        }
        _ => {
            libc::fprintf(
                stderr_file(),
                b"Calling mdb_test_sarg on unknown operator.  Add code to mdb_test_string() for operator %d\n\0".as_ptr() as *const c_char,
                (*node).op,
            );
        }
    }
    0
}

/// int mdb_test_int(MdbSargNode *node, gint32 i)
pub unsafe fn mdb_test_int(node: *mut MdbSargNode, i: gint32) -> c_int {
    let val: gint32 = if (*node).val_type as c_int == MDB_INT {
        (*node).value.i as gint32
    } else {
        (*node).value.d as gint32
    };
    match (*node).op {
        MDB_EQUAL => {
            //fprintf(stderr, "comparing %ld and %ld\n", i, node->value.i);
            if val == i {
                return 1;
            }
        }
        MDB_GT => {
            if val < i {
                return 1;
            }
        }
        MDB_LT => {
            if val > i {
                return 1;
            }
        }
        MDB_GTEQ => {
            if val <= i {
                return 1;
            }
        }
        MDB_LTEQ => {
            if val >= i {
                return 1;
            }
        }
        MDB_NEQ => {
            if val != i {
                return 1;
            }
        }
        _ => {
            libc::fprintf(
                stderr_file(),
                b"Calling mdb_test_sarg on unknown operator.  Add code to mdb_test_int() for operator %d\n\0".as_ptr() as *const c_char,
                (*node).op,
            );
        }
    }
    0
}

/// static double poor_mans_trunc(double x)
///
/// Actually used to not rely on libm.
/// Maybe there is a cleaner and faster solution?
unsafe fn poor_mans_trunc(mut x: c_double) -> c_double {
    let mut buf: [c_char; 16] = [0; 16];
    libc::snprintf(
        buf.as_mut_ptr(),
        std::mem::size_of_val(&buf),
        b"%.6f\0".as_ptr() as *const c_char,
        x,
    );
    libc::sscanf(buf.as_ptr(), b"%lf\0".as_ptr() as *const c_char, &mut x);
    x
}

/// int mdb_test_double(int op, double vd, double d)
pub unsafe fn mdb_test_double(op: c_int, vd: c_double, d: c_double) -> c_int {
    let mut ret: c_int = 0;
    match op {
        MDB_EQUAL => {
            //fprintf(stderr, "comparing %lf and %lf\n", d, node->value.d);
            ret = (vd == d) as c_int;
        }
        MDB_GT => {
            ret = (vd < d) as c_int;
        }
        MDB_LT => {
            ret = (vd > d) as c_int;
        }
        MDB_GTEQ => {
            ret = (vd <= d) as c_int;
        }
        MDB_LTEQ => {
            ret = (vd >= d) as c_int;
        }
        MDB_NEQ => {
            ret = (vd != d) as c_int;
        }
        _ => {
            libc::fprintf(
                stderr_file(),
                b"Calling mdb_test_sarg on unknown operator.  Add code to mdb_test_double() for operator %d\n\0".as_ptr() as *const c_char,
                op,
            );
        }
    }
    ret
}

/// int mdb_find_indexable_sargs(MdbSargNode *node, gpointer data)
pub unsafe fn mdb_find_indexable_sargs(node: *mut MdbSargNode, _data: gpointer) -> c_int {
    let mut sarg: MdbSarg = std::mem::zeroed();

    if (*node).op == MDB_OR || (*node).op == MDB_NOT {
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
    if mdb_is_relational_op((*node).op) && !(*node).col.is_null() {
        //printf("op = %d value = %s\n", node->op, node->value.s);
        sarg.op = (*node).op;
        sarg.value = std::ptr::read(&(*node).value);
        mdb_add_sarg((*node).col, &mut sarg);
    }
    0
}

/// int mdb_test_sarg(MdbHandle *mdb, MdbColumn *col, MdbSargNode *node, MdbField *field)
pub unsafe fn mdb_test_sarg(mdb: *mut MdbHandle, col: *mut MdbColumn, node: *mut MdbSargNode, field: *mut MdbField) -> c_int {
    let mut tmpbuf: [c_char; 256] = [0; 256];
    let val: *mut c_char;
    let mut ret: c_int = 1;

    if (*node).op == MDB_ISNULL {
        ret = (*field).is_null as c_int;
    } else if (*node).op == MDB_NOTNULL {
        ret = ((*field).is_null == 0) as c_int;
    }
    match (*col).col_type {
        MDB_BOOL => {
            ret = mdb_test_int(node, ((*field).is_null == 0) as gint32);
        }
        MDB_BYTE => {
            ret = mdb_test_int(node, *((*field).value as *mut c_char).add(0) as gint32);
        }
        MDB_INT => {
            ret = mdb_test_int(node, mdb_get_int16((*field).value, 0) as gint32);
        }
        MDB_LONGINT => {
            ret = mdb_test_int(node, mdb_get_int32((*field).value, 0) as gint32);
        }
        MDB_FLOAT => {
            ret = mdb_test_double(
                (*node).op,
                if (*node).val_type as c_int == MDB_INT {
                    (*node).value.i as c_double
                } else {
                    (*node).value.d
                },
                mdb_get_single((*field).value, 0) as c_double,
            );
        }
        MDB_DOUBLE => {
            ret = mdb_test_double(
                (*node).op,
                if (*node).val_type as c_int == MDB_INT {
                    (*node).value.i as c_double
                } else {
                    (*node).value.d
                },
                mdb_get_double((*field).value, 0),
            );
        }
        MDB_TEXT => {
            mdb_unicode2ascii(
                mdb,
                (*field).value as *const c_char,
                (*field).siz as usize,
                tmpbuf.as_mut_ptr(),
                std::mem::size_of_val(&tmpbuf),
            );
            ret = mdb_test_string(node, tmpbuf.as_mut_ptr());
        }
        MDB_MEMO | MDB_REPID => {
            val = mdb_col_to_string(
                mdb,
                (*mdb).pg_buf.as_mut_ptr() as *mut c_void,
                (*field).start,
                (*col).col_type,
                mdb_get_int32((*field).value, 0) as c_int,
            );
            //printf("%s\n",val);
            ret = mdb_test_string(node, val);
            libc::free(val as *mut c_void);
        }
        MDB_DATETIME => {
            ret = mdb_test_double(
                (*node).op,
                poor_mans_trunc((*node).value.d),
                poor_mans_trunc(mdb_get_double((*field).value, 0)),
            );
        }
        _ => {
            libc::fprintf(
                stderr_file(),
                b"Calling mdb_test_sarg on unknown type.  Add code to mdb_test_sarg() for type %d\n\0".as_ptr() as *const c_char,
                (*col).col_type,
            );
        }
    }
    ret
}

/// int mdb_find_field(int col_num, MdbField *fields, int num_fields)
pub unsafe fn mdb_find_field(col_num: c_int, fields: *mut MdbField, num_fields: c_int) -> c_int {
    let mut i: c_int = 0;
    while i < num_fields {
        if (*fields.add(i as usize)).colnum == col_num {
            return i;
        }
        i += 1;
    }
    -1
}

/// int mdb_test_sarg_node(MdbHandle *mdb, MdbSargNode *node, MdbField *fields, int num_fields)
pub unsafe fn mdb_test_sarg_node(mdb: *mut MdbHandle, node: *mut MdbSargNode, fields: *mut MdbField, num_fields: c_int) -> c_int {
    let elem: c_int;
    let col: *mut MdbColumn;
    let rc: c_int;

    if mdb_is_relational_op((*node).op) {
        col = (*node).col;
        /* for const = const expressions */
        if col.is_null() {
            return (*node).value.i;
        }
        elem = mdb_find_field((*col).col_num, fields, num_fields);
        if mdb_test_sarg(mdb, col, node, fields.add(elem as usize)) == 0 {
            return 0;
        }
    } else {
        /* logical op */
        match (*node).op {
            MDB_NOT => {
                rc = mdb_test_sarg_node(mdb, (*node).left, fields, num_fields);
                return (rc == 0) as c_int;
            }
            MDB_AND => {
                if mdb_test_sarg_node(mdb, (*node).left, fields, num_fields) == 0 {
                    return 0;
                }
                return mdb_test_sarg_node(mdb, (*node).right, fields, num_fields);
            }
            MDB_OR => {
                if mdb_test_sarg_node(mdb, (*node).left, fields, num_fields) != 0 {
                    return 1;
                }
                return mdb_test_sarg_node(mdb, (*node).right, fields, num_fields);
            }
            _ => {}
        }
    }
    1
}

/// int mdb_test_sargs(MdbTableDef *table, MdbField *fields, int num_fields)
pub unsafe fn mdb_test_sargs(table: *mut MdbTableDef, fields: *mut MdbField, num_fields: c_int) -> c_int {
    let node: *mut MdbSargNode;
    let entry: *mut MdbCatalogEntry = (*table).entry;
    let mdb: *mut MdbHandle = (*entry).mdb;

    node = (*table).sarg_tree;

    /* there may not be a sarg tree */
    if node.is_null() {
        return 1;
    }

    mdb_test_sarg_node(mdb, node, fields, num_fields)
}

/// int mdb_add_sarg(MdbColumn *col, MdbSarg *in_sarg)
pub unsafe fn mdb_add_sarg(col: *mut MdbColumn, in_sarg: *mut MdbSarg) -> c_int {
    let sarg: *mut MdbSarg;
    if (*col).sargs.is_null() {
        (*col).sargs = g_ptr_array_new();
    }
    sarg = g_memdup(in_sarg as *const c_void, std::mem::size_of::<MdbSarg>()) as *mut MdbSarg;
    g_ptr_array_add((*col).sargs, sarg as *mut c_void);
    (*col).num_sargs += 1;

    1
}

/// int mdb_add_sarg_by_name(MdbTableDef *table, char *colname, MdbSarg *in_sarg)
pub unsafe fn mdb_add_sarg_by_name(table: *mut MdbTableDef, colname: *mut c_char, in_sarg: *mut MdbSarg) -> c_int {
    let mut col: *mut MdbColumn;
    let mut i: std::os::raw::c_uint = 0;

    while i < (*table).num_cols {
        col = g_ptr_array_index((*table).columns, i as usize) as *mut MdbColumn;
        if libc::strcasecmp((*col).name.as_ptr(), colname) == 0 {
            return mdb_add_sarg(col, in_sarg);
        }
        i += 1;
    }
    /* else didn't find the column return 0! */
    0
}
