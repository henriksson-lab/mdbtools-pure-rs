//! Tests for the sarg *tree* machinery in `src/libmdb/sargs.rs`:
//!   * leaf predicate evaluation (`mdb_test_string` / `mdb_test_int` /
//!     `mdb_test_double`) across every relational op,
//!   * logical tree evaluation through `mdb_test_sargs` (AND requires both,
//!     OR requires either, NOT inverts), against constructed `MdbField`s,
//!   * end-to-end compound filters on the Customers table fetched through the
//!     real `table->sarg_tree` row-level filter,
//!   * `mdb_sql_walk_tree` visit counting and `mdb_find_indexable_sargs`.
//!
//! Operand-order note (documented in tests/sargs_index.rs): the leaf predicate
//! functions compute the comparison as `node.value <op> field`, e.g.
//! `mdb_test_string` does `strcoll(node.value.s, s)` so `MDB_GT` with value "M"
//! is satisfied by a field string that collates *after* "M".  The int/double
//! variants compute `node.value <op> field` in the same direction.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};

use mdbtools::libmdb::fakeglib::*;
use mdbtools::mdbtools::*;

use mdbtools::libmdb::catalog::mdb_read_catalog;
use mdbtools::libmdb::data::{mdb_bind_column, mdb_fetch_row, mdb_rewind_table};
use mdbtools::libmdb::file::{mdb_close, mdb_open};
use mdbtools::libmdb::iconv::mdb_ascii2unicode;
use mdbtools::libmdb::sargs::{
    mdb_add_sarg, mdb_find_indexable_sargs, mdb_sql_walk_tree, mdb_test_double, mdb_test_int,
    mdb_test_sargs, mdb_test_string_bytes,
};
use mdbtools::libmdb::table::{mdb_column, mdb_read_columns, mdb_read_table_by_name};

fn db_path() -> CString {
    CString::new(format!(
        "{}/tests/data/nwind.mdb",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

unsafe fn cstr(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

unsafe fn find_col(table: *mut MdbTableDef, name: &str) -> *mut MdbColumn {
    let ncols = (*table).num_cols as usize;
    for i in 0..ncols {
        let col = mdb_column(&(*table).columns, i);
        if (*col).name_str() == name {
            return col;
        }
    }
    std::ptr::null_mut()
}

// ---------------------------------------------------------------------------
// 1. Leaf predicates: mdb_test_string / mdb_test_int / mdb_test_double
// ---------------------------------------------------------------------------

unsafe fn mk_str(op: c_int, val: &str) -> MdbSargNode {
    let mut node: MdbSargNode = std::mem::zeroed();
    node.op = op;
    let bytes = val.as_bytes();
    for (i, b) in bytes.iter().enumerate() {
        node.value.s[i] = *b as u8;
    }
    node.value.s[bytes.len()] = 0;
    node
}

unsafe fn s_test(node: &mut MdbSargNode, field: &str) -> c_int {
    let f = CString::new(field).unwrap();
    mdb_test_string_bytes(node, f.to_bytes())
}

#[test]
fn test_string_leaf_all_ops() {
    unsafe {
        // EQUAL
        let mut n = mk_str(MDB_EQUAL, "Germany");
        assert_eq!(s_test(&mut n, "Germany"), 1);
        assert_eq!(s_test(&mut n, "France"), 0);

        // NEQ
        let mut n = mk_str(MDB_NEQ, "Germany");
        assert_eq!(s_test(&mut n, "France"), 1);
        assert_eq!(s_test(&mut n, "Germany"), 0);

        // GT: strcoll(value, field) < 0  =>  field > value
        let mut n = mk_str(MDB_GT, "M");
        assert_eq!(s_test(&mut n, "Norway"), 1, "Norway > M");
        assert_eq!(s_test(&mut n, "Austria"), 0, "Austria !> M");
        assert_eq!(s_test(&mut n, "M"), 0, "M !> M (strict)");

        // LT: strcoll(value, field) > 0  =>  field < value
        let mut n = mk_str(MDB_LT, "M");
        assert_eq!(s_test(&mut n, "Austria"), 1, "Austria < M");
        assert_eq!(s_test(&mut n, "Norway"), 0, "Norway !< M");
        assert_eq!(s_test(&mut n, "M"), 0, "M !< M (strict)");

        // GTEQ / LTEQ boundary (equal satisfies both)
        let mut n = mk_str(MDB_GTEQ, "M");
        assert_eq!(s_test(&mut n, "M"), 1, "M >= M");
        assert_eq!(s_test(&mut n, "Norway"), 1, "Norway >= M");
        assert_eq!(s_test(&mut n, "Austria"), 0, "Austria !>= M");

        let mut n = mk_str(MDB_LTEQ, "M");
        assert_eq!(s_test(&mut n, "M"), 1, "M <= M");
        assert_eq!(s_test(&mut n, "Austria"), 1, "Austria <= M");
        assert_eq!(s_test(&mut n, "Norway"), 0, "Norway !<= M");

        // LIKE (case-sensitive) / ILIKE (case-insensitive)
        let mut n = mk_str(MDB_LIKE, "Ger%");
        assert_eq!(s_test(&mut n, "Germany"), 1);
        assert_eq!(s_test(&mut n, "France"), 0);
        assert_eq!(s_test(&mut n, "germany"), 0, "LIKE is case-sensitive");

        let mut n = mk_str(MDB_ILIKE, "ger%");
        assert_eq!(s_test(&mut n, "Germany"), 1, "ILIKE ignores case");
        assert_eq!(s_test(&mut n, "France"), 0);
    }
}

unsafe fn mk_int(op: c_int, val: c_int) -> MdbSargNode {
    let mut node: MdbSargNode = std::mem::zeroed();
    node.op = op;
    node.val_type = MDB_INT as u8;
    node.value.i = val;
    node
}

#[test]
fn test_int_leaf_all_ops() {
    unsafe {
        let mut n = mk_int(MDB_EQUAL, 10);
        assert_eq!(mdb_test_int(&mut n, 10), 1);
        assert_eq!(mdb_test_int(&mut n, 11), 0);

        let mut n = mk_int(MDB_NEQ, 10);
        assert_eq!(mdb_test_int(&mut n, 11), 1);
        assert_eq!(mdb_test_int(&mut n, 10), 0);

        // GT: value < field => field > value
        let mut n = mk_int(MDB_GT, 10);
        assert_eq!(mdb_test_int(&mut n, 20), 1, "20 > 10");
        assert_eq!(mdb_test_int(&mut n, 5), 0, "5 !> 10");
        assert_eq!(mdb_test_int(&mut n, 10), 0, "10 !> 10");

        // LT: value > field => field < value
        let mut n = mk_int(MDB_LT, 10);
        assert_eq!(mdb_test_int(&mut n, 5), 1, "5 < 10");
        assert_eq!(mdb_test_int(&mut n, 20), 0, "20 !< 10");
        assert_eq!(mdb_test_int(&mut n, 10), 0, "10 !< 10");

        let mut n = mk_int(MDB_GTEQ, 10);
        assert_eq!(mdb_test_int(&mut n, 10), 1, "10 >= 10");
        assert_eq!(mdb_test_int(&mut n, 11), 1, "11 >= 10");
        assert_eq!(mdb_test_int(&mut n, 9), 0, "9 !>= 10");

        let mut n = mk_int(MDB_LTEQ, 10);
        assert_eq!(mdb_test_int(&mut n, 10), 1, "10 <= 10");
        assert_eq!(mdb_test_int(&mut n, 9), 1, "9 <= 10");
        assert_eq!(mdb_test_int(&mut n, 11), 0, "11 !<= 10");

        // val_type DOUBLE path: node.value.d is truncated to gint32 for compare
        let mut nd: MdbSargNode = std::mem::zeroed();
        nd.op = MDB_EQUAL;
        nd.val_type = MDB_DOUBLE as u8;
        nd.value.d = 42.0;
        assert_eq!(
            mdb_test_int(&mut nd, 42),
            1,
            "double-typed 42.0 equals int 42"
        );
        assert_eq!(mdb_test_int(&mut nd, 43), 0);
    }
}

#[test]
fn test_double_leaf_all_ops() {
    unsafe {
        // mdb_test_double(op, vd, d): vd is the sarg value, d is the field value.
        // EQUAL
        assert_eq!(mdb_test_double(MDB_EQUAL, 1.5, 1.5), 1);
        assert_eq!(mdb_test_double(MDB_EQUAL, 1.5, 2.5), 0);
        // NEQ
        assert_eq!(mdb_test_double(MDB_NEQ, 1.5, 2.5), 1);
        assert_eq!(mdb_test_double(MDB_NEQ, 1.5, 1.5), 0);
        // GT: vd < d  => field > value
        assert_eq!(mdb_test_double(MDB_GT, 1.0, 2.0), 1, "2.0 > 1.0");
        assert_eq!(mdb_test_double(MDB_GT, 1.0, 0.5), 0);
        assert_eq!(mdb_test_double(MDB_GT, 1.0, 1.0), 0, "strict");
        // LT: vd > d => field < value
        assert_eq!(mdb_test_double(MDB_LT, 1.0, 0.5), 1, "0.5 < 1.0");
        assert_eq!(mdb_test_double(MDB_LT, 1.0, 2.0), 0);
        assert_eq!(mdb_test_double(MDB_LT, 1.0, 1.0), 0, "strict");
        // GTEQ / LTEQ boundary
        assert_eq!(mdb_test_double(MDB_GTEQ, 1.0, 1.0), 1);
        assert_eq!(mdb_test_double(MDB_GTEQ, 1.0, 2.0), 1);
        assert_eq!(mdb_test_double(MDB_GTEQ, 1.0, 0.5), 0);
        assert_eq!(mdb_test_double(MDB_LTEQ, 1.0, 1.0), 1);
        assert_eq!(mdb_test_double(MDB_LTEQ, 1.0, 0.5), 1);
        assert_eq!(mdb_test_double(MDB_LTEQ, 1.0, 2.0), 0);
    }
}

// ---------------------------------------------------------------------------
// 2. Logical trees via mdb_test_sargs against constructed MdbFields.
//
// mdb_test_sargs reads table->entry->mdb, and for TEXT columns mdb_test_sarg
// runs mdb_unicode2ascii on the raw field bytes.  So we use a real opened
// Customers table (gives a valid mdb + TEXT columns) and feed hand-built
// MdbFields whose `value` holds the on-disk encoding produced by
// mdb_ascii2unicode.
// ---------------------------------------------------------------------------

/// Holder that keeps the encoded field bytes alive for the lifetime of a test.
struct TextField {
    bytes: Vec<u8>,
}

impl TextField {
    /// Encode `s` for `mdb` (Jet3 codepage) into an owned buffer.
    unsafe fn new(mdb: *mut MdbHandle, s: &str) -> TextField {
        let mut buf = vec![0u8; 512];
        let src = CString::new(s).unwrap();
        let n = mdb_ascii2unicode(
            &mut *mdb,
            src.as_ptr(),
            0,
            buf.as_mut_ptr() as *mut c_char,
            buf.len(),
        );
        buf.truncate(n as usize);
        TextField { bytes: buf }
    }

    /// Build an MdbField for `col` pointing at our encoded bytes.
    unsafe fn field(&mut self, col: *mut MdbColumn) -> MdbField {
        let mut f: MdbField = std::mem::zeroed();
        f.value = self.bytes.as_mut_ptr() as *mut c_void;
        f.siz = self.bytes.len() as c_int;
        f.colnum = (*col).col_num;
        f.is_null = 0;
        f.is_fixed = 0;
        f
    }
}

#[test]
fn test_sargs_and_or_not_trees() {
    unsafe {
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        let _ = mdb_read_catalog(&mut *(mdb), MDB_TABLE);
        let tname = CString::new("Customers").unwrap();
        let table = mdb_read_table_by_name(&mut *mdb, tname.as_ptr() as *mut c_char, MDB_TABLE)
            .expect("table not found")
            .as_ptr();
        assert!(!table.is_null());
        let _ = mdb_read_columns(&mut *table);

        let country = find_col(table, "Country");
        let city = find_col(table, "City");
        assert!(!country.is_null() && !city.is_null());
        assert_eq!((*country).col_type, MDB_TEXT);
        assert_eq!((*city).col_type, MDB_TEXT);

        // Leaf nodes: Country = 'Germany', City = 'Berlin'
        let mut leaf_country = mk_str(MDB_EQUAL, "Germany");
        leaf_country.col = country;
        let mut leaf_city = mk_str(MDB_EQUAL, "Berlin");
        leaf_city.col = city;

        // helper to evaluate a tree against (country, city) field values.
        let mut eval = |tree: *mut MdbSargNode, ctry: &str, cty: &str| -> c_int {
            let mut tf_c = TextField::new(mdb, ctry);
            let mut tf_t = TextField::new(mdb, cty);
            let mut fields = [tf_c.field(country), tf_t.field(city)];
            (*table).sarg_tree = tree;
            let r = mdb_test_sargs(&mut *table, fields.as_mut_ptr(), fields.len() as c_int);
            (*table).sarg_tree = std::ptr::null_mut();
            r
        };

        // --- AND tree: Country='Germany' AND City='Berlin' ---
        let mut and_node: MdbSargNode = std::mem::zeroed();
        and_node.op = MDB_AND;
        and_node.left = &mut leaf_country;
        and_node.right = &mut leaf_city;

        assert_eq!(
            eval(&mut and_node, "Germany", "Berlin"),
            1,
            "AND: both match"
        );
        assert_eq!(
            eval(&mut and_node, "Germany", "Munich"),
            0,
            "AND: only left"
        );
        assert_eq!(
            eval(&mut and_node, "France", "Berlin"),
            0,
            "AND: only right"
        );
        assert_eq!(eval(&mut and_node, "France", "Paris"), 0, "AND: neither");

        // --- OR tree: Country='Germany' OR City='Berlin' ---
        let mut or_node: MdbSargNode = std::mem::zeroed();
        or_node.op = MDB_OR;
        or_node.left = &mut leaf_country;
        or_node.right = &mut leaf_city;

        assert_eq!(eval(&mut or_node, "Germany", "Berlin"), 1, "OR: both");
        assert_eq!(eval(&mut or_node, "Germany", "Munich"), 1, "OR: left only");
        assert_eq!(eval(&mut or_node, "France", "Berlin"), 1, "OR: right only");
        assert_eq!(eval(&mut or_node, "France", "Paris"), 0, "OR: neither");

        // --- NOT tree: NOT (Country='Germany') ---
        let mut not_node: MdbSargNode = std::mem::zeroed();
        not_node.op = MDB_NOT;
        not_node.left = &mut leaf_country;

        assert_eq!(
            eval(&mut not_node, "Germany", "x"),
            0,
            "NOT inverts a match"
        );
        assert_eq!(
            eval(&mut not_node, "France", "x"),
            1,
            "NOT inverts a non-match"
        );

        // --- null sarg_tree => always pass ---
        (*table).sarg_tree = std::ptr::null_mut();
        let mut tf = TextField::new(mdb, "anything");
        let mut fields = [tf.field(country)];
        assert_eq!(
            mdb_test_sargs(&mut *table, fields.as_mut_ptr(), 1),
            1,
            "no sarg tree => row always passes"
        );

        mdb_close(mdb);
    }
}

// ---------------------------------------------------------------------------
// 3. End-to-end compound filters fetched through table->sarg_tree.
// ---------------------------------------------------------------------------

#[test]
fn test_end_to_end_and_filter() {
    unsafe {
        // Build the tree wired to a freshly opened table (its columns must be the
        // ones the fetch sees), then fetch through that same table inline.
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        let _ = mdb_read_catalog(&mut *(mdb), MDB_TABLE);
        let tname = CString::new("Customers").unwrap();
        let table = mdb_read_table_by_name(&mut *mdb, tname.as_ptr() as *mut c_char, MDB_TABLE)
            .expect("table not found")
            .as_ptr();
        assert!(!table.is_null());
        let _ = mdb_read_columns(&mut *table);
        let ncols = (*table).num_cols as usize;

        let country = find_col(table, "Country");
        let city = find_col(table, "City");

        let mut leaf_country = mk_str(MDB_EQUAL, "Germany");
        leaf_country.col = country;
        let mut leaf_city = mk_str(MDB_EQUAL, "Berlin");
        leaf_city.col = city;
        let mut and_node: MdbSargNode = std::mem::zeroed();
        and_node.op = MDB_AND;
        and_node.left = &mut leaf_country;
        and_node.right = &mut leaf_city;

        (*table).sarg_tree = &mut and_node;
        mdb_rewind_table(&mut *table);

        let mut bufs: Vec<*mut c_char> = Vec::with_capacity(ncols);
        let mut lens: Vec<c_int> = vec![0; ncols];
        let mut ci = usize::MAX;
        let mut ti = usize::MAX;
        for i in 0..ncols {
            let buf = libc::malloc(MDB_BIND_SIZE) as *mut c_char;
            *buf = 0;
            bufs.push(buf);
            mdb_bind_column(
                &mut *table,
                (i + 1) as c_int,
                buf as *mut c_void,
                &mut lens[i],
            );
            let col = mdb_column(&(*table).columns, i);
            match (*col).name_str().as_ref() {
                "Country" => ci = i,
                "City" => ti = i,
                _ => {}
            }
        }

        let mut rows = 0;
        let mut guard = 0;
        while mdb_fetch_row(&mut *table) != 0 {
            let c = cstr(bufs[ci]);
            let t = cstr(bufs[ti]);
            assert_eq!(c, "Germany", "AND filter leaked non-German row: {c:?}");
            assert_eq!(t, "Berlin", "AND filter leaked non-Berlin row: {t:?}");
            rows += 1;
            guard += 1;
            if guard > 1000 {
                break;
            }
        }
        eprintln!("AND(Country=Germany, City=Berlin) matched {rows} rows");
        assert!(rows > 0, "expected at least one Berlin/Germany customer");

        (*table).sarg_tree = std::ptr::null_mut();
        for b in bufs {
            libc::free(b as *mut c_void);
        }
        mdb_close(mdb);
    }
}

#[test]
fn test_end_to_end_or_filter_is_union() {
    unsafe {
        // Count Germany-only and France-only via two single-leaf trees, then the
        // OR tree, and assert |OR| == |Germany| + |France| (disjoint countries).
        let count_country = |want: &str| -> usize {
            let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
                .expect("mdb_open failed")
                .as_ptr();
            let _ = mdb_read_catalog(&mut *(mdb), MDB_TABLE);
            let tname = CString::new("Customers").unwrap();
            let table = mdb_read_table_by_name(&mut *mdb, tname.as_ptr() as *mut c_char, MDB_TABLE)
                .expect("table not found")
                .as_ptr();
            let _ = mdb_read_columns(&mut *table);
            let country = find_col(table, "Country");
            let mut leaf = mk_str(MDB_EQUAL, want);
            leaf.col = country;
            (*table).sarg_tree = &mut leaf;
            let n = count_rows(table);
            (*table).sarg_tree = std::ptr::null_mut();
            mdb_close(mdb);
            n
        };

        let germany = count_country("Germany");
        let france = count_country("France");
        assert!(germany > 0 && france > 0);

        // OR tree fetched against its own table.
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        let _ = mdb_read_catalog(&mut *(mdb), MDB_TABLE);
        let tname = CString::new("Customers").unwrap();
        let table = mdb_read_table_by_name(&mut *mdb, tname.as_ptr() as *mut c_char, MDB_TABLE)
            .expect("table not found")
            .as_ptr();
        let _ = mdb_read_columns(&mut *table);
        let ncols = (*table).num_cols as usize;
        let country = find_col(table, "Country");

        let mut leaf_g = mk_str(MDB_EQUAL, "Germany");
        leaf_g.col = country;
        let mut leaf_f = mk_str(MDB_EQUAL, "France");
        leaf_f.col = country;
        let mut or_node: MdbSargNode = std::mem::zeroed();
        or_node.op = MDB_OR;
        or_node.left = &mut leaf_g;
        or_node.right = &mut leaf_f;
        (*table).sarg_tree = &mut or_node;
        mdb_rewind_table(&mut *table);

        let mut bufs: Vec<*mut c_char> = Vec::with_capacity(ncols);
        let mut lens: Vec<c_int> = vec![0; ncols];
        let mut ci = usize::MAX;
        for i in 0..ncols {
            let buf = libc::malloc(MDB_BIND_SIZE) as *mut c_char;
            *buf = 0;
            bufs.push(buf);
            mdb_bind_column(
                &mut *table,
                (i + 1) as c_int,
                buf as *mut c_void,
                &mut lens[i],
            );
            let col = mdb_column(&(*table).columns, i);
            if (*col).name_str() == "Country" {
                ci = i;
            }
        }

        let mut or_count = 0;
        let mut guard = 0;
        while mdb_fetch_row(&mut *table) != 0 {
            let c = cstr(bufs[ci]);
            assert!(
                c == "Germany" || c == "France",
                "OR filter leaked country {c:?}"
            );
            or_count += 1;
            guard += 1;
            if guard > 1000 {
                break;
            }
        }
        eprintln!("Germany={germany} France={france} OR={or_count}");
        assert_eq!(
            or_count,
            germany + france,
            "OR result must be the union of the two disjoint country sets"
        );

        (*table).sarg_tree = std::ptr::null_mut();
        for b in bufs {
            libc::free(b as *mut c_void);
        }
        mdb_close(mdb);
    }
}

/// Fetch all rows of a (sarg-tree-installed) table and count them.
unsafe fn count_rows(table: *mut MdbTableDef) -> usize {
    let ncols = (*table).num_cols as usize;
    mdb_rewind_table(&mut *table);
    let mut bufs: Vec<*mut c_char> = Vec::with_capacity(ncols);
    let mut lens: Vec<c_int> = vec![0; ncols];
    for i in 0..ncols {
        let buf = libc::malloc(MDB_BIND_SIZE) as *mut c_char;
        *buf = 0;
        bufs.push(buf);
        mdb_bind_column(
            &mut *table,
            (i + 1) as c_int,
            buf as *mut c_void,
            &mut lens[i],
        );
    }
    let mut n = 0;
    let mut guard = 0;
    while mdb_fetch_row(&mut *table) != 0 {
        n += 1;
        guard += 1;
        if guard > 1000 {
            break;
        }
    }
    for b in bufs {
        libc::free(b as *mut c_void);
    }
    n
}

// ---------------------------------------------------------------------------
// 4. mdb_sql_walk_tree visit counting + mdb_find_indexable_sargs.
// ---------------------------------------------------------------------------

/// MdbSargTreeFunc that counts every node visited and always returns 0
/// (so the walk descends into both children).
unsafe extern "C" fn count_cb(_node: *mut MdbSargNode, data: *mut c_void) -> c_int {
    let counter = data as *mut c_int;
    *counter += 1;
    0
}

/// MdbSargTreeFunc that returns 1 when it sees a logical OR/NOT node, otherwise
/// counts.  Returning non-zero prunes the subtree (mirrors how
/// mdb_find_indexable_sargs short-circuits on OR/NOT).
unsafe extern "C" fn count_prune_or_cb(node: *mut MdbSargNode, data: *mut c_void) -> c_int {
    let counter = data as *mut c_int;
    *counter += 1;
    if (*node).op == MDB_OR || (*node).op == MDB_NOT {
        return 1;
    }
    0
}

#[test]
fn test_walk_tree_visits_all_nodes() {
    unsafe {
        // Tree:        AND
        //             /   \
        //         leaf1   OR
        //                /  \
        //            leaf2  leaf3
        // total = 5 nodes.
        let mut leaf1 = mk_str(MDB_EQUAL, "a");
        let mut leaf2 = mk_str(MDB_EQUAL, "b");
        let mut leaf3 = mk_str(MDB_EQUAL, "c");
        let mut or_node: MdbSargNode = std::mem::zeroed();
        or_node.op = MDB_OR;
        or_node.left = &mut leaf2;
        or_node.right = &mut leaf3;
        let mut and_node: MdbSargNode = std::mem::zeroed();
        and_node.op = MDB_AND;
        and_node.left = &mut leaf1;
        and_node.right = &mut or_node;

        let mut count: c_int = 0;
        mdb_sql_walk_tree(
            &mut and_node,
            Some(count_cb),
            &mut count as *mut c_int as *mut c_void,
        );
        assert_eq!(count, 5, "walk should visit all 5 nodes");

        // With a pruning callback that stops at OR: visits AND, leaf1, OR (then
        // prunes leaf2/leaf3) => 3 nodes.
        let mut count2: c_int = 0;
        mdb_sql_walk_tree(
            &mut and_node,
            Some(count_prune_or_cb),
            &mut count2 as *mut c_int as *mut c_void,
        );
        assert_eq!(count2, 3, "pruning at OR should visit AND, leaf1, OR only");
    }
}

#[test]
fn test_find_indexable_sargs_adds_to_indexed_column() {
    unsafe {
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        let _ = mdb_read_catalog(&mut *(mdb), MDB_TABLE);
        let tname = CString::new("Customers").unwrap();
        let table = mdb_read_table_by_name(&mut *mdb, tname.as_ptr() as *mut c_char, MDB_TABLE)
            .expect("table not found")
            .as_ptr();
        assert!(!table.is_null());
        let _ = mdb_read_columns(&mut *table);

        // CustomerID is the primary key (indexed) column on Customers.
        let pk = find_col(table, "CustomerID");
        assert!(!pk.is_null());
        assert_eq!((*pk).num_sargs, 0, "no sargs registered yet");

        // Relational leaf with a non-null col => should register a sarg.
        let mut leaf = mk_str(MDB_EQUAL, "ALFKI");
        leaf.col = pk;

        // Walk the (single-node) tree with mdb_find_indexable_sargs as the visitor.
        mdb_sql_walk_tree(
            &mut leaf,
            Some(mdb_find_indexable_sargs_cb()),
            std::ptr::null_mut(),
        );
        assert_eq!(
            (*pk).num_sargs,
            1,
            "indexable relational sarg should be added"
        );
        assert!(!(*pk).sargs.is_empty());
        assert_eq!((&(*pk).sargs).len(), 1);
        let added = &(&(*pk).sargs)[0];
        assert_eq!((*added).op, MDB_EQUAL, "added sarg op preserved");

        // A logical OR node returns 1 (not indexable) and adds nothing.
        let other = find_col(table, "City");
        assert!(!other.is_null());
        let mut leaf_l = mk_str(MDB_EQUAL, "x");
        leaf_l.col = other;
        let mut leaf_r = mk_str(MDB_EQUAL, "y");
        leaf_r.col = other;
        let mut or_node: MdbSargNode = std::mem::zeroed();
        or_node.op = MDB_OR;
        or_node.left = &mut leaf_l;
        or_node.right = &mut leaf_r;
        let rc = mdb_find_indexable_sargs(&mut or_node, std::ptr::null_mut());
        assert_eq!(rc, 1, "OR node is not indexable (returns 1 to prune)");
        assert_eq!(
            (*other).num_sargs,
            0,
            "OR node alone must not register a sarg"
        );

        // Direct call on the relational leaf returns 0 (continue walking).
        let mut leaf2 = mk_str(MDB_GT, "B");
        leaf2.col = other;
        let rc2 = mdb_find_indexable_sargs(&mut leaf2, std::ptr::null_mut());
        assert_eq!(rc2, 0, "relational leaf returns 0");
        assert_eq!((*other).num_sargs, 1, "GT leaf registered on City");

        mdb_close(mdb);
    }
}

/// Coerce mdb_find_indexable_sargs into the MdbSargTreeFunc fn-pointer type.
fn mdb_find_indexable_sargs_cb() -> unsafe extern "C" fn(*mut MdbSargNode, *mut c_void) -> c_int {
    // mdb_find_indexable_sargs has the right signature but is `pub unsafe fn`,
    // not `extern "C"`.  Wrap it so the pointer type matches MdbSargTreeFunc.
    unsafe extern "C" fn shim(node: *mut MdbSargNode, data: *mut c_void) -> c_int {
        mdb_find_indexable_sargs(&mut *node, data)
    }
    shim
}
