//! Translation of `src/libmdb/catalog.c`

use crate::libmdb::data::{
    mdb_bind_column_by_name, mdb_col_bound_len, mdb_col_bound_value, mdb_fetch_row,
    mdb_ole_read_full, mdb_rewind_table,
};
use crate::libmdb::fakeglib::*;
use crate::libmdb::props::{mdb_free_props, mdb_kkd_to_props};
use crate::libmdb::table::{mdb_column_ref, mdb_free_tabledef, mdb_read_columns, mdb_read_table};
use crate::mdbtools::*;
use std::io::Write;
use std::ptr::NonNull;

/* ------------------------------------------------------------------ */
/* local glib-ish helpers (now built on top of fakeglib / std)         */
/* ------------------------------------------------------------------ */

/// `strcasecmp(s1, s2)` — case-insensitive ASCII equality.
fn ascii_str_eq_ignore_case(s1: &[u8], s2: &[u8]) -> bool {
    s1.eq_ignore_ascii_case(s2)
}

fn c_atol_bytes(bytes: &[u8]) -> i64 {
    let mut i = 0;
    while i < bytes.len() && (bytes[i] as char).is_ascii_whitespace() {
        i += 1;
    }
    let mut neg = false;
    if i < bytes.len() && bytes[i] == b'+' {
        i += 1;
    } else if i < bytes.len() && bytes[i] == b'-' {
        neg = true;
        i += 1;
    }
    let mut acc: i64 = 0;
    while i < bytes.len() {
        let d = bytes[i];
        if !d.is_ascii_digit() {
            break;
        }
        acc = acc.wrapping_mul(10).wrapping_add((d - b'0') as i64);
        i += 1;
    }
    if neg {
        acc.wrapping_neg()
    } else {
        acc
    }
}

#[inline]
fn c_atoi_bytes(bytes: &[u8]) -> i32 {
    c_atol_bytes(bytes) as i32
}

fn nul_terminated_bytes(buf: &[u8]) -> &[u8] {
    let end = buf.iter().position(|&byte| byte == 0).unwrap_or(buf.len());
    &buf[..end]
}

/// Copy bytes into a fixed-size byte buffer with NUL termination,
/// equivalent to `snprintf(dst, dst_len, "%s", src)`.
fn copy_bytes_into(dst: &mut [u8], src: &[u8]) {
    if dst.is_empty() {
        return;
    }
    let cap = dst.len() - 1;
    let n = src.len().min(cap);
    dst[..n].copy_from_slice(&src[..n]);
    dst[n] = 0;
}

fn copy_cstr_into(dst: &mut [u8], src: &[u8]) {
    copy_bytes_into(dst, src);
}

/// const char *mdb_get_objtype_string(int obj_type)
///
/// Returns the static object-type name (without a trailing NUL), or `None`
/// when `obj_type` is out of range (the C original returned NULL here).
pub fn mdb_get_objtype_string(obj_type: i32) -> Option<&'static [u8]> {
    const type_name: [&[u8]; 12] = [
        b"Form",
        b"Table",
        b"Macro",
        b"System Table",
        b"Report",
        b"Query",
        b"Linked Table",
        b"Module",
        b"Relationship",
        b"Unknown 0x09",
        b"User Info",
        b"Database",
    ];

    if obj_type < 0 || obj_type >= type_name.len() as i32 {
        None
    } else {
        Some(type_name[obj_type as usize])
    }
}

/// void mdb_free_catalog(MdbHandle *mdb)
pub fn mdb_free_catalog(mdb: &mut MdbHandle) {
    mdb.num_catalog = 0;
    if mdb.catalog.is_empty() {
        return;
    }
    for mut entry in mdb.catalog.drain(..) {
        for prop in entry.props.drain(..) {
            mdb_free_props(prop);
        }
        // `entry: MdbCatalogEntry` drops here, freeing the entry value.
    }
}

/// Index a catalog entry list.
#[inline]
pub fn mdb_catalog_entry(cat: &[MdbCatalogEntry], i: usize) -> *mut MdbCatalogEntry {
    cat.get(i).map_or(std::ptr::null_mut(), |entry| {
        std::ptr::from_ref(entry).cast_mut()
    })
}

/// Safe shared-reference accessor for a catalog entry list element.
#[inline]
pub fn mdb_catalog_entry_ref(cat: &[MdbCatalogEntry], i: usize) -> Option<&MdbCatalogEntry> {
    cat.get(i)
}

/// Read catalog entries for `objtype` into `mdb.catalog`.
pub fn mdb_read_catalog(mdb: &mut MdbHandle, objtype: i32) -> bool {
    // Internal catalog bindings must not truncate IDs or names when callers
    // request small output buffers for their own tables.
    let saved = std::mem::replace(&mut mdb.bind_size, MDB_BIND_SIZE);
    let ok = read_catalog_inner(mdb, objtype);
    mdb.bind_size = saved;
    if !ok {
        mdb_free_catalog(mdb);
    }
    ok
}

fn read_catalog_inner(mdb: &mut MdbHandle, objtype: i32) -> bool {
    mdb.read_error = None;
    let mut table: Option<Box<MdbTableDef>> = None;
    let mut msysobj = MdbCatalogEntry::default();

    if !mdb.catalog.is_empty() {
        mdb_free_catalog(mdb);
    }
    let bind_size;
    {
        let m = &mut *mdb;
        m.catalog.clear();
        m.num_catalog = 0;
        bind_size = m.bind_size;
    }

    /* dummy up a catalog entry so we may read the table def. `msysobj` is
     * already a clean `MdbCatalogEntry::default()` (proper empty `props` Vec);
     * do NOT `write_bytes(0)` it — that would null the Vec, which is UB once the
     * entry is cloned into `MdbTableDef.entry`. */
    {
        let m = &mut msysobj;
        m.object_type = MDB_TABLE;
        m.table_pg = 2;
        let dst = &mut m.object_name[..];
        copy_cstr_into(dst, b"MSysObjects");
    }

    /* mdb_table_dump(&msysobj); */

    {
        table = mdb_read_table(&mut *mdb, &mut msysobj);
        let Some(table_ptr) = table else {
            let n = msysobj.name_str();
            eprintln!("Unable to read table {}", n);
            mdb_free_catalog(mdb);
            mdb.read_error
                .get_or_insert_with(|| "cannot read catalog".into());
            return false;
        };
        // Move the read table into `table_box`; clearing `table` to `None`
        // ensures the cleanup path below doesn't try to free it again.
        table = None;
        let mut table_box = table_ptr;

        if !mdb_read_columns(&mut *mdb, &mut table_box) {
            let n = msysobj.name_str();
            eprintln!("Unable to read columns of table {}", n);
            mdb_free_catalog(mdb);
            mdb.read_error
                .get_or_insert_with(|| "cannot read catalog".into());
            return false;
        }

        let col_id = mdb_bind_column_by_name(&mut table_box, b"Id", bind_size);
        let col_name = mdb_bind_column_by_name(&mut table_box, b"Name", bind_size);
        let col_type = mdb_bind_column_by_name(&mut table_box, b"Type", bind_size);
        let col_flags = mdb_bind_column_by_name(&mut table_box, b"Flags", bind_size);
        if col_id == -1 || col_name == -1 || col_type == -1 || col_flags == -1 {
            let n = msysobj.name_str();
            eprintln!(
                "Unable to bind columns from table {} ({} columns found)",
                n, table_box.num_cols
            );
            mdb_free_catalog(mdb);
            mdb.read_error
                .get_or_insert_with(|| "cannot read catalog".into());
            return false;
        }
        let i = mdb_bind_column_by_name(&mut table_box, b"LvProp", bind_size);
        if i == -1 {
            let n = msysobj.name_str();
            eprintln!("Unable to bind column LvProp from table {}", n);
            mdb_free_catalog(mdb);
            mdb.read_error
                .get_or_insert_with(|| "cannot read catalog".into());
            return false;
        }
        // Column indices to read each bound value from after every fetch.
        // (Re-borrowed each iteration via `mdb_column_ref` so we never hold a
        // column borrow across the `mdb_fetch_row` mutation of the table.)
        let col_id_i = (col_id - 1) as usize;
        let col_name_i = (col_name - 1) as usize;
        let col_type_i = (col_type - 1) as usize;
        let col_flags_i = (col_flags - 1) as usize;
        let col_props_i = (i - 1) as usize;

        mdb_rewind_table(&mut table_box);

        while mdb_fetch_row(&mut *mdb, &mut table_box) != 0 {
            let cols = &table_box.columns;
            let col_type_p = &cols[col_type_i];
            let type_ = c_atoi_bytes(nul_terminated_bytes(mdb_col_bound_value(col_type_p)));
            if objtype == MDB_ANY || type_ == objtype {
                //fprintf(stderr, "obj_id: %10ld objtype: %-3d (0x%04x) obj_name: %s\n",
                //	(atol(obj_id) & 0x00FFFFFF), type, type, obj_name);
                let mut entry_val = MdbCatalogEntry::default();
                {
                    let cols = &table_box.columns;
                    let col_name_p = &cols[col_name_i];
                    let col_id_p = &cols[col_id_i];
                    let col_flags_p = &cols[col_flags_i];
                    let e = &mut entry_val;
                    let dst = &mut e.object_name[..];
                    copy_bytes_into(dst, nul_terminated_bytes(mdb_col_bound_value(col_name_p)));
                    e.object_type = type_ & 0x7F;
                    e.table_pg = (c_atol_bytes(nul_terminated_bytes(mdb_col_bound_value(col_id_p)))
                        & 0x00FFFFFF) as u64;
                    e.flags =
                        c_atol_bytes(nul_terminated_bytes(mdb_col_bound_value(col_flags_p))) as i32;
                }
                // Push the value; the entry we just appended stays the last
                // catalog element for the rest of this iteration (no further
                // push happens), so we re-borrow it via `last_mut()` to write
                // its `props` after the intervening `&mut *mdb` calls finish.
                mdb.num_catalog += 1;
                mdb.catalog.push(entry_val);
                if mdb_col_bound_len(&table_box.columns[col_props_i]) != 0 {
                    let col_props = &mut table_box.columns[col_props_i];
                    let kkd = mdb_ole_read_full(&mut *mdb, col_props);
                    if !kkd.is_empty() {
                        let props = mdb_kkd_to_props(&mut *mdb, &kkd);
                        mdb.catalog.last_mut().unwrap().props = props;
                    }
                }
            }
        }
        //mdb_dump_catalog(mdb, MDB_TABLE);

        // `table_box` drops here, freeing the table def (Vec fields drop with it).
    }

    // cleanup: only reached when the read table was never moved into `table_box`.
    if let Some(table) = table {
        mdb_free_tabledef(table);
    }

    mdb.read_error.is_none()
}

/// Find a catalog entry by name. Returns the 0-based index into `mdb.catalog`
/// (resolve via `mdb_catalog_entry_ref(&mdb.catalog, idx)`), or `None`.
pub fn mdb_get_catalogentry_by_name(mdb: &mut MdbHandle, name: &[u8]) -> Option<usize> {
    let mdb_ref = &*mdb;
    for (i, entry) in mdb_ref.catalog.iter().enumerate() {
        if ascii_str_eq_ignore_case(entry.name().to_bytes(), name) {
            return Some(i);
        }
    }
    None
}

/// void mdb_dump_catalog(MdbHandle *mdb, FILE *outfile, int obj_type)
///
/// (The original C wrote unconditionally to `stdout`; the Rust port takes any
///  `std::io::Write` for testability.)
pub fn mdb_dump_catalog(
    mdb: &mut MdbHandle,
    outfile: &mut dyn Write,
    obj_type: i32,
) -> std::io::Result<()> {
    if !mdb_read_catalog(mdb, obj_type) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "cannot read catalog",
        ));
    }
    for entry in &mdb.catalog {
        if obj_type == MDB_ANY || entry.object_type == obj_type {
            // %-12s / %-48s / %06lx
            let type_s = String::from_utf8_lossy(
                mdb_get_objtype_string(entry.object_type).unwrap_or(b"Unknown"),
            );
            let name_s = entry.name_str();
            writeln!(
                outfile,
                "Type: {:<12} Name: {:<48} Page: {:06x}",
                type_s, name_s, entry.table_pg,
            )?;
        }
    }
    Ok(())
}
