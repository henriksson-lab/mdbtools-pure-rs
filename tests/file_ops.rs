//! Unit/integration tests for the byte-level accessors and writers in
//! `src/libmdb/file.rs` and `src/libmdb/write.rs`, plus the buffer/clone/swap
//! handle operations.
//!
//! The byte accessors are the foundation of the whole reader, so these are
//! exact known-answer tests (specific byte values + endianness), cross-checked
//! against the C in `file.c` / `write.c`.

use std::ffi::CString;
use std::os::raw::c_void;

use mdbtools::libmdb::catalog::*;
use mdbtools::libmdb::fakeglib::*;
use mdbtools::libmdb::file::*;
use mdbtools::libmdb::write::*;
use mdbtools::mdbtools::*;

fn db_path() -> CString {
    let p = format!("{}/tests/data/nwind.mdb", env!("CARGO_MANIFEST_DIR"));
    CString::new(p).unwrap()
}

/// Collect the object names from a freshly-read TABLE catalog.
unsafe fn catalog_table_names(mdb: *mut MdbHandle) -> Vec<String> {
    assert!(
        mdb_read_catalog(&mut *(mdb), MDB_TABLE),
        "mdb_read_catalog returned NULL"
    );
    let catalog = &(*mdb).catalog;
    let len = (&(*mdb).catalog).len();
    let mut names = Vec::new();
    for i in 0..len {
        let entry = &catalog[i] as *const MdbCatalogEntry as *mut MdbCatalogEntry;
        names.push((*entry).name_str().into_owned());
    }
    names
}

/* ------------------------------------------------------------------ */
/* 1. byte-accessor known-answer tests                                 */
/* ------------------------------------------------------------------ */

#[test]
fn test_get_byte() {
    {
        let mut buf: [u8; 4] = [0x00, 0x7f, 0x80, 0xff];
        let p = buf.as_mut_ptr() as *mut c_void;
        assert_eq!(mdb_get_byte(&buf, 0), 0x00);
        assert_eq!(mdb_get_byte(&buf, 1), 0x7f);
        // 0x80 / 0xff must come back as the raw unsigned byte, not sign-extended.
        assert_eq!(mdb_get_byte(&buf, 2), 0x80);
        assert_eq!(mdb_get_byte(&buf, 3), 0xff);
    }
}

#[test]
fn test_get_int16_little_endian() {
    {
        // 0x3412 stored little-endian = [0x12, 0x34]
        let mut buf: [u8; 6] = [0x12, 0x34, 0x00, 0x00, 0xff, 0xff];
        let p = buf.as_mut_ptr() as *mut c_void;
        assert_eq!(mdb_get_int16(&buf, 0), 0x3412);
        assert_eq!(mdb_get_int16(&buf, 2), 0x0000);
        // 0xffff: the C returns an `int` from a uint32 sum, i.e. 65535 (not -1).
        assert_eq!(mdb_get_int16(&buf, 4), 0xffff);
        // offset into the middle: bytes [0x00,0x00] -> 0
        assert_eq!(mdb_get_int16(&buf, 1), 0x0034);
    }
}

#[test]
fn test_get_int32_little_endian() {
    {
        // 0x78563412 little-endian = [0x12,0x34,0x56,0x78]
        let mut buf: [u8; 8] = [0x12, 0x34, 0x56, 0x78, 0xff, 0xff, 0xff, 0xff];
        let p = buf.as_mut_ptr() as *mut c_void;
        assert_eq!(mdb_get_int32(&buf, 0), 0x78563412);
        // 0xffffffff: built from a uint32 sum widened to long => 4294967295,
        // NOT -1 (the C does the same: it returns a positive long).
        assert_eq!(mdb_get_int32(&buf, 4), 0xffffffff_i64 as std::os::raw::c_long);
    }
}

#[test]
fn test_get_int32_msb_big_endian() {
    {
        // 0x12345678 big-endian = [0x12,0x34,0x56,0x78]
        let mut buf: [u8; 4] = [0x12, 0x34, 0x56, 0x78];
        let p = buf.as_mut_ptr() as *mut c_void;
        assert_eq!(mdb_get_int32_msb(&buf, 0), 0x12345678);
    }
}

#[test]
fn test_le_vs_be_same_bytes_differ() {
    {
        // Same four bytes read both ways must give the byte-reversed value.
        let mut buf: [u8; 4] = [0x01, 0x02, 0x03, 0x04];
        let p = buf.as_mut_ptr() as *mut c_void;
        assert_eq!(mdb_get_int32(&buf, 0), 0x04030201);
        assert_eq!(mdb_get_int32_msb(&buf, 0), 0x01020304);
    }
}

#[test]
fn test_get_single_known_ieee754() {
    {
        // 1.0f32 = 0x3F800000, stored little-endian.
        let mut buf = 1.0f32.to_le_bytes().to_vec();
        let p = buf.as_mut_ptr() as *mut c_void;
        assert_eq!(mdb_get_single(&buf, 0), 1.0f32);

        // -2.5f32 round-trips through the LE byte pattern.
        let mut buf2 = (-2.5f32).to_le_bytes().to_vec();
        let p2 = buf2.as_mut_ptr() as *mut c_void;
        assert_eq!(mdb_get_single(&buf2, 0), -2.5f32);
    }
}

#[test]
fn test_get_double_known_ieee754() {
    {
        // 1.0f64 = 0x3FF0000000000000, stored little-endian.
        let mut buf = 1.0f64.to_le_bytes().to_vec();
        let p = buf.as_mut_ptr() as *mut c_void;
        assert_eq!(mdb_get_double(&buf, 0), 1.0f64);

        let mut buf2 = (-2.5f64).to_le_bytes().to_vec();
        let p2 = buf2.as_mut_ptr() as *mut c_void;
        assert_eq!(mdb_get_double(&buf2, 0), -2.5f64);

        // Explicit known byte pattern for 1.0 to lock the LE assumption.
        let mut bytes: [u8; 8] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xF0, 0x3F];
        let pb = bytes.as_mut_ptr() as *mut c_void;
        assert_eq!(mdb_get_double(&bytes, 0), 1.0f64);
    }
}

#[test]
fn test_accessors_respect_offset() {
    {
        // Place a known int32 at a non-zero offset and read it there.
        let mut buf: [u8; 16] = [0; 16];
        buf[5] = 0x12;
        buf[6] = 0x34;
        buf[7] = 0x56;
        buf[8] = 0x78;
        let p = buf.as_mut_ptr() as *mut c_void;
        assert_eq!(mdb_get_int32(&buf, 5), 0x78563412);
        assert_eq!(mdb_get_int16(&buf, 5), 0x3412);
        assert_eq!(mdb_get_byte(&buf, 5), 0x12);
    }
}

/* ------------------------------------------------------------------ */
/* 2. put/get round-trips + exact byte layout                          */
/* ------------------------------------------------------------------ */

#[test]
fn test_put_int16_layout_and_roundtrip() {
    {
        let mut buf: [u8; 4] = [0xAA; 4];
        mdb_put_int16(&mut buf, 0, 0x3412);
        // Little-endian: low byte first.
        assert_eq!(buf[0], 0x12);
        assert_eq!(buf[1], 0x34);
        // bytes beyond the int16 are untouched.
        assert_eq!(buf[2], 0xAA);
        assert_eq!(buf[3], 0xAA);
        let p = buf.as_mut_ptr() as *mut c_void;
        assert_eq!(mdb_get_int16(&buf, 0), 0x3412);
    }
}

#[test]
fn test_put_int32_layout_and_roundtrip() {
    {
        let mut buf: [u8; 8] = [0xAA; 8];
        mdb_put_int32(&mut buf, 0, 0x78563412);
        // Little-endian byte order.
        assert_eq!(&buf[0..4], &[0x12, 0x34, 0x56, 0x78]);
        assert_eq!(&buf[4..8], &[0xAA, 0xAA, 0xAA, 0xAA]);
        let p = buf.as_mut_ptr() as *mut c_void;
        assert_eq!(mdb_get_int32(&buf, 0), 0x78563412);
    }
}

#[test]
fn test_put_int32_msb_layout_and_roundtrip() {
    {
        let mut buf: [u8; 4] = [0; 4];
        mdb_put_int32_msb(&mut buf, 0, 0x12345678);
        // Big-endian byte order: high byte first.
        assert_eq!(&buf[0..4], &[0x12, 0x34, 0x56, 0x78]);
        let p = buf.as_mut_ptr() as *mut c_void;
        assert_eq!(mdb_get_int32_msb(&buf, 0), 0x12345678);
        // And read back as LE it is the byte-reversed value.
        let p = buf.as_mut_ptr() as *mut c_void;
        assert_eq!(mdb_get_int32(&buf, 0), 0x78563412);
    }
}

#[test]
fn test_put_get_at_offset() {
    {
        let mut buf: [u8; 16] = [0; 16];
        mdb_put_int32(&mut buf, 6, 0xDEADBEEF);
        assert_eq!(&buf[6..10], &[0xEF, 0xBE, 0xAD, 0xDE]);
        let p = buf.as_mut_ptr() as *mut c_void;
        assert_eq!(mdb_get_int32(&buf, 6) as u32, 0xDEADBEEF);
    }
}

/* ------------------------------------------------------------------ */
/* 3. mdb_open_buffer: in-memory open works like a file open           */
/* ------------------------------------------------------------------ */

#[test]
fn test_open_buffer_reads_catalog() {
    unsafe {
        let path = db_path();
        let data = std::fs::read(path.to_str().unwrap()).expect("read nwind.mdb");
        // fmemopen keeps the pointer; keep `data` alive for the handle's lifetime.
        let mut data = data;
        let len = data.len();
        let mdb = mdb_open_buffer(
            data.as_mut_ptr() as *mut c_void,
            len,
            MdbFileFlags::MDB_NOFLAGS,
        )
        .expect("mdb_open_buffer returned NULL")
        .as_ptr();
        assert!((*mdb).f.is_some());
        assert_eq!((*mdb).f.as_ref().unwrap().borrow().jet_version, MDB_VER_JET3 as guint32);

        let names = catalog_table_names(mdb);
        eprintln!("buffer-open catalog ({}): {:?}", names.len(), names);
        for expected in ["Customers", "Orders"] {
            assert!(
                names.iter().any(|n| n == expected),
                "expected `{expected}` in in-memory catalog"
            );
        }
        mdb_close(mdb);
        drop(data);
    }
}

/* ------------------------------------------------------------------ */
/* 4. mdb_clone_handle: independent, usable, shared cloneable state    */
/* ------------------------------------------------------------------ */

#[test]
fn test_clone_handle_independent_and_shared_state() {
    unsafe {
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());
        // populate the original's catalog so the clone copies entries.
        let names_orig = catalog_table_names(mdb);
        assert!(names_orig.iter().any(|n| n == "Customers"));

        let refs_before = std::rc::Rc::strong_count((*mdb).f.as_ref().unwrap());

        let clone = mdb_clone_handle(&*(mdb));
        assert!(!clone.is_null(), "mdb_clone_handle returned NULL");
        assert_ne!(clone, mdb, "clone must be a distinct allocation");

        // Cloneable state copied: same jet_version, same fmt pointer (shared
        // static), same file pointer (shared fd), bumped refcount.
        assert_eq!((*clone).f.as_ref().unwrap().borrow().jet_version, (*mdb).f.as_ref().unwrap().borrow().jet_version);
        assert!(
            std::ptr::eq((*clone).fmt, (*mdb).fmt),
            "fmt should be the shared static"
        );
        assert!(
            std::rc::Rc::ptr_eq((*clone).f.as_ref().unwrap(), (*mdb).f.as_ref().unwrap()),
            "clone shares the MdbFile"
        );
        assert_eq!(
            std::rc::Rc::strong_count((*mdb).f.as_ref().unwrap()),
            refs_before + 1,
            "refcount bumped on clone"
        );

        // The clone got its own freshly-built catalog Vec with
        // the same entry names, and each entry now points back at the clone.
        assert_ne!(
            (*clone).catalog.as_ptr(),
            (*mdb).catalog.as_ptr(),
            "clone has its own catalog array"
        );
        assert_eq!((*clone).num_catalog, (*mdb).num_catalog);
        let clone_cat = &(*clone).catalog;
        let mut clone_names = Vec::new();
        for i in 0..clone_cat.len() {
            let entry = &clone_cat[i] as *const MdbCatalogEntry as *mut MdbCatalogEntry;
            // (the `entry.mdb` back-pointer was removed; the handle is threaded
            // explicitly now, so there's nothing to assert about it here)
            clone_names.push((*entry).name_str().into_owned());
        }
        assert!(clone_names.iter().any(|n| n == "Customers"));

        // Both handles independently usable: read pages into each, the page
        // buffers are independent storage.
        assert!(mdb_read_pg(&mut *(mdb), 0) > 0);
        assert!(mdb_read_pg(&mut *(clone), 0) > 0);
        assert_eq!((*mdb).pg_buf[0], 0x00);
        assert_eq!((*clone).pg_buf[0], 0x00);
        // Scribble on the clone's buffer; original must be unaffected.
        (*clone).pg_buf[0] = 0xAB;
        assert_eq!(
            (*mdb).pg_buf[0],
            0x00,
            "clone and original share no page buffer"
        );

        // Closing the clone must drop the shared refcount back, not free the fd.
        mdb_close(clone);
        assert_eq!(
            std::rc::Rc::strong_count((*mdb).f.as_ref().unwrap()),
            refs_before,
            "refcount restored after closing clone"
        );

        // Original still usable after the clone is closed.
        let names_after = catalog_table_names(mdb);
        assert!(names_after.iter().any(|n| n == "Orders"));

        mdb_close(mdb);
    }
}

/* ------------------------------------------------------------------ */
/* 5. mdb_swap_pgbuf: pg_buf <-> alt_pg_buf exchange                   */
/* ------------------------------------------------------------------ */

#[test]
fn test_swap_pgbuf_exchanges_buffers() {
    unsafe {
        let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
            .expect("mdb_open failed")
            .as_ptr();
        assert!(!mdb.is_null());

        // Find two pages with different content. Page 0 (db header) differs from
        // most data/table pages; read page 0 into pg_buf and page 1 into alt.
        assert!(mdb_read_pg(&mut *(mdb), 0) > 0, "read page 0");
        assert!(mdb_read_alt_pg(&mut *(mdb), 1) > 0, "read page 1 into alt");

        // Snapshot both buffers.
        let pg_before: Vec<u8> = (*mdb).pg_buf.to_vec();
        let alt_before: Vec<u8> = (*mdb).alt_pg_buf.to_vec();
        assert_ne!(
            pg_before, alt_before,
            "pages 0 and 1 must differ for a meaningful swap"
        );

        mdb_swap_pgbuf(&mut *mdb);

        let pg_after: Vec<u8> = (*mdb).pg_buf.to_vec();
        let alt_after: Vec<u8> = (*mdb).alt_pg_buf.to_vec();

        assert_eq!(
            pg_after, alt_before,
            "pg_buf must now hold the old alt_pg_buf"
        );
        assert_eq!(
            alt_after, pg_before,
            "alt_pg_buf must now hold the old pg_buf"
        );

        mdb_close(mdb);
    }
}
