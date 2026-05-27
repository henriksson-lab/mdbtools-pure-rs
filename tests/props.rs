//! Tests for object/table/column properties (`src/libmdb/props.rs`).
//!
//! These mirror the real flow used by the `mdb-prop` tool: open the database,
//! locate an object in `MSysObjects`, bind `Name` + the `LvProp` column, match a
//! row, `mdb_ole_read_full` the blob, then `mdb_kkd_to_props` / `mdb_dump_props`.
//! They also exercise the higher-level path where `mdb_read_catalog` /
//! `mdb_read_table_by_name` / `mdb_read_columns` populate `MdbTableDef.props`
//! and `MdbColumn.props` automatically.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};

use mdbtools::libmdb::catalog::*;
use mdbtools::libmdb::data::*;
use mdbtools::libmdb::fakeglib::*;
use mdbtools::libmdb::file::*;
use mdbtools::libmdb::props::*;
use mdbtools::libmdb::table::*;
use mdbtools::mdbtools::*;

fn db_path() -> CString {
    CString::new(format!("{}/tests/data/nwind.mdb", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

unsafe fn cstr(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

/// Walk a GHashTable into a Vec<(key, value)> of Rust strings (read-only).
unsafe fn hash_to_pairs(hash: *mut GHashTable) -> Vec<(String, String)> {
    let out: *mut Vec<(String, String)> = Box::into_raw(Box::new(Vec::new()));
    unsafe extern "C" fn collect(key: gpointer, value: gpointer, user: gpointer) {
        let v = &mut *(user as *mut Vec<(String, String)>);
        v.push((cstr(key as *const c_char), cstr(value as *const c_char)));
    }
    g_hash_table_foreach(hash, Some(collect), out as *mut c_void);
    *Box::from_raw(out)
}

/// Read a FILE opened in "w+" back into a Rust String (rewind + read all).
unsafe fn read_back_file(f: *mut libc::FILE) -> String {
    libc::fflush(f);
    libc::fseek(f, 0, libc::SEEK_SET);
    let mut bytes = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = libc::fread(buf.as_mut_ptr() as *mut c_void, 1, buf.len(), f);
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&buf[..n]);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// 1. Mirror the `mdb-prop` flow: locate the "Customers" object in MSysObjects,
///    pull its LvProp OLE blob, parse with `mdb_kkd_to_props`, validate the
///    returned structures, dump them to a temp FILE and inspect the text, then
///    free with `mdb_free_props`.
#[test]
fn test_kkd_to_props_customers_lvprop() {
    unsafe {
        let mdb = mdb_open(db_path().as_ptr(), MdbFileFlags::MDB_NOFLAGS);
        assert!(!mdb.is_null(), "mdb_open returned NULL");

        // Open MSysObjects directly (as mdb-prop does), bind Name + LvProp.
        let table = mdb_read_table_by_name(
            mdb,
            c"MSysObjects".as_ptr() as *mut gchar,
            MDB_ANY,
        );
        assert!(!table.is_null(), "could not read MSysObjects");
        mdb_read_columns(table);
        mdb_rewind_table(table);

        let name = libc::malloc((*mdb).bind_size) as *mut c_char;
        let buf = libc::malloc((*mdb).bind_size);
        mdb_bind_column_by_name(
            table,
            c"Name".as_ptr() as *mut gchar,
            name as *mut c_void,
            std::ptr::null_mut(),
        );
        let col_num = mdb_bind_column_by_name(
            table,
            c"LvProp".as_ptr() as *mut gchar,
            buf,
            std::ptr::null_mut(),
        );
        assert!(col_num >= 1, "LvProp column not found in MSysObjects");

        // Find the "Customers" row that actually carries a property blob.
        let wanted = CString::new("Customers").unwrap();
        let mut kkd: *mut c_void = std::ptr::null_mut();
        let mut size: usize = 0;
        while mdb_fetch_row(table) != 0 {
            if libc::strcmp(name, wanted.as_ptr()) == 0 {
                let col = g_ptr_array_index((*table).columns, (col_num - 1) as usize)
                    as *mut MdbColumn;
                let mut s: usize = 0;
                let blob = mdb_ole_read_full(mdb, col, &mut s);
                if s != 0 && !blob.is_null() {
                    kkd = blob;
                    size = s;
                    break;
                }
                if !blob.is_null() {
                    libc::free(blob);
                }
            }
        }
        assert!(
            !kkd.is_null() && size != 0,
            "no LvProp blob found for any `Customers` object in MSysObjects"
        );
        eprintln!("Customers LvProp blob: {size} bytes");

        let aprops = mdb_kkd_to_props(mdb, kkd, size);
        assert!(!aprops.is_null(), "mdb_kkd_to_props returned NULL");
        assert!(
            (*aprops).len >= 1,
            "expected >=1 MdbProperties, got {}",
            (*aprops).len
        );

        // Inspect each property block: name may be empty/NULL, but hash must
        // be non-null and well-formed.
        let mut all_pairs: Vec<(String, String)> = Vec::new();
        for i in 0..(*aprops).len {
            let props = g_ptr_array_index(aprops, i as usize) as *mut MdbProperties;
            assert!(!props.is_null(), "MdbProperties #{i} is NULL");
            assert!(
                !(*props).hash.is_null(),
                "MdbProperties #{i} has NULL hash"
            );
            let pname = cstr((*props).name); // possibly empty
            let pairs = hash_to_pairs((*props).hash);
            eprintln!("prop block #{i} name={pname:?} entries={:?}", pairs);
            all_pairs.extend(pairs);
        }
        // The Customers object carries a "Description" property in nwind.mdb.
        assert!(
            all_pairs.iter().any(|(k, _)| k == "Description"),
            "expected a `Description` property among Customers props, got keys: {:?}",
            all_pairs.iter().map(|(k, _)| k).collect::<Vec<_>>()
        );

        // Dump to a temp FILE (w+) and read the text back.
        let f = libc::tmpfile();
        assert!(!f.is_null(), "tmpfile() failed");
        for i in 0..(*aprops).len {
            let props = g_ptr_array_index(aprops, i as usize) as *mut MdbProperties;
            mdb_dump_props(props, f, 1);
        }
        let dump = read_back_file(f);
        libc::fclose(f);
        eprintln!("--- mdb_dump_props output ---\n{dump}\n--- end ---");
        assert!(!dump.trim().is_empty(), "mdb_dump_props produced no output");
        // show_name=1 always emits a "name:" header line.
        assert!(dump.contains("name:"), "dump missing `name:` header");
        // And the recognizable Description token from the hash.
        assert!(
            dump.contains("Description"),
            "dump missing the `Description` property token"
        );

        // Free every property block, then the array.
        for i in 0..(*aprops).len {
            let props = g_ptr_array_index(aprops, i as usize) as *mut MdbProperties;
            mdb_free_props(props);
        }
        g_ptr_array_free(aprops, TRUE);

        libc::free(name as *mut c_void);
        libc::free(buf);
        libc::free(kkd);
        mdb_free_tabledef(table);
        mdb_close(mdb);
    }
}

/// 2. The higher-level read flow should populate `MdbTableDef.props` and
///    `MdbColumn.props`. Inspect them leniently: any populated hash must be
///    non-null and walkable without crashing.
#[test]
fn test_table_and_column_props_well_formed() {
    unsafe {
        let mdb = mdb_open(db_path().as_ptr(), MdbFileFlags::MDB_NOFLAGS);
        assert!(!mdb.is_null());
        // mdb_read_catalog parses every object's LvProp into entry->props,
        // which mdb_read_table / mdb_read_columns then propagate.
        let catalog = mdb_read_catalog(mdb, MDB_TABLE);
        assert!(!catalog.is_null());

        let table = mdb_read_table_by_name(
            mdb,
            c"Customers".as_ptr() as *mut gchar,
            MDB_TABLE,
        );
        assert!(!table.is_null(), "mdb_read_table_by_name(Customers) NULL");
        let cols = mdb_read_columns(table);
        assert!(!cols.is_null());

        // Table-level props: may or may not be present, but if present must be
        // well-formed and walkable.
        if !(*table).props.is_null() {
            let tp = (*table).props;
            assert!(
                !(*tp).hash.is_null(),
                "table props present but hash is NULL"
            );
            let pairs = hash_to_pairs((*tp).hash);
            eprintln!(
                "Customers table props name={:?} entries={:?}",
                cstr((*tp).name),
                pairs
            );
            // The Customers table object carries a Description in nwind.mdb.
            let desc = mdb_table_get_prop(table, c"Description".as_ptr());
            assert!(!desc.is_null(), "Customers table missing Description prop");
            assert!(
                cstr(desc).to_lowercase().contains("customer"),
                "table Description didn't mention customer: {:?}",
                cstr(desc)
            );
        } else {
            // NOTE: nwind's table object may not carry a named prop block that
            // matches the table name; that's acceptable.
            eprintln!("Customers table->props is NULL (no matching named block)");
        }

        // Column-level props.
        let ncols = (*table).num_cols as usize;
        let mut cols_with_props = 0usize;
        for i in 0..ncols {
            let col = g_ptr_array_index(cols, i) as *mut MdbColumn;
            let cname = cstr((*col).name.as_ptr());
            if (*col).props.is_null() {
                continue;
            }
            cols_with_props += 1;
            let cp = (*col).props;
            assert!(
                !(*cp).hash.is_null(),
                "column `{cname}` props present but hash is NULL"
            );
            let pairs = hash_to_pairs((*cp).hash);
            eprintln!("column `{cname}` props entries={:?}", pairs);

            // Spot-check the read-only accessor used by the library itself.
            for (k, v) in &pairs {
                let key = CString::new(k.as_str()).unwrap();
                let got = mdb_col_get_prop(col, key.as_ptr());
                assert!(
                    !got.is_null(),
                    "mdb_col_get_prop(`{cname}`, `{k}`) returned NULL despite hash entry"
                );
                assert_eq!(
                    cstr(got),
                    *v,
                    "mdb_col_get_prop value mismatch for `{cname}`/`{k}`"
                );
            }
        }
        eprintln!("{cols_with_props}/{ncols} columns carry props");
        assert!(
            cols_with_props > 0,
            "no Customers columns carried any properties"
        );

        // Concrete checks on the CustomerID column (stable in nwind.mdb).
        let cid = (0..ncols)
            .map(|i| g_ptr_array_index(cols, i) as *mut MdbColumn)
            .find(|c| cstr((**c).name.as_ptr()) == "CustomerID")
            .expect("CustomerID column not found");
        assert!(!(*cid).props.is_null(), "CustomerID has no props");
        let caption = mdb_col_get_prop(cid, c"Caption".as_ptr());
        assert!(!caption.is_null(), "CustomerID missing Caption prop");
        assert_eq!(cstr(caption), "Customer ID");
        let required = mdb_col_get_prop(cid, c"Required".as_ptr());
        assert!(!required.is_null(), "CustomerID missing Required prop");
        assert_eq!(cstr(required), "no", "CustomerID Required mismatch");

        mdb_close(mdb);
    }
}

/// 3. Concrete property assertion: the "Customers" object's LvProp contains a
///    `Description` whose value mentions customer information. We re-derive it
///    through `mdb_kkd_to_props` and assert on the actual stored value.
#[test]
fn test_concrete_description_property_value() {
    unsafe {
        let mdb = mdb_open(db_path().as_ptr(), MdbFileFlags::MDB_NOFLAGS);
        assert!(!mdb.is_null());

        let table = mdb_read_table_by_name(
            mdb,
            c"MSysObjects".as_ptr() as *mut gchar,
            MDB_ANY,
        );
        assert!(!table.is_null());
        mdb_read_columns(table);
        mdb_rewind_table(table);

        let name = libc::malloc((*mdb).bind_size) as *mut c_char;
        let buf = libc::malloc((*mdb).bind_size);
        mdb_bind_column_by_name(
            table,
            c"Name".as_ptr() as *mut gchar,
            name as *mut c_void,
            std::ptr::null_mut(),
        );
        let col_num = mdb_bind_column_by_name(
            table,
            c"LvProp".as_ptr() as *mut gchar,
            buf,
            std::ptr::null_mut(),
        );
        assert!(col_num >= 1);

        let wanted = CString::new("Customers").unwrap();
        let mut description: Option<String> = None;
        while mdb_fetch_row(table) != 0 {
            if libc::strcmp(name, wanted.as_ptr()) != 0 {
                continue;
            }
            let col = g_ptr_array_index((*table).columns, (col_num - 1) as usize)
                as *mut MdbColumn;
            let mut s: usize = 0;
            let kkd = mdb_ole_read_full(mdb, col, &mut s);
            if s == 0 || kkd.is_null() {
                if !kkd.is_null() {
                    libc::free(kkd);
                }
                continue;
            }
            let aprops = mdb_kkd_to_props(mdb, kkd, s);
            if !aprops.is_null() {
                let key = c"Description";
                for i in 0..(*aprops).len {
                    let props = g_ptr_array_index(aprops, i as usize) as *mut MdbProperties;
                    let v = g_hash_table_lookup(
                        (*props).hash,
                        key.as_ptr() as *const c_void,
                    ) as *const c_char;
                    if !v.is_null() {
                        description = Some(cstr(v));
                    }
                }
                for i in 0..(*aprops).len {
                    mdb_free_props(g_ptr_array_index(aprops, i as usize) as *mut MdbProperties);
                }
                g_ptr_array_free(aprops, TRUE);
            }
            libc::free(kkd);
            if description.is_some() {
                break;
            }
        }

        let desc = description.expect("Customers object had no Description property");
        eprintln!("Customers Description = {desc:?}");
        assert!(
            desc.to_lowercase().contains("customer"),
            "Description did not mention `customer`: {desc:?}"
        );

        libc::free(name as *mut c_void);
        libc::free(buf);
        mdb_free_tabledef(table);
        mdb_close(mdb);
    }
}
