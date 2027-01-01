use mdbtools::{
    libmdb::{data::*, like::mdb_like_cmp_bytes, map::mdb_map_find_next},
    safe::{Db, Sql},
    MdbColumn, MdbHandle, MDB_FLOAT, MDB_LONGINT, MDB_TABLE,
};
use std::io::ErrorKind;

const SAMPLE: &str = "tests/data/nwind.mdb";

#[test]
fn fallible_open_and_lookup() {
    let absent = "tests/data/missing-database.mdb";
    assert_eq!(Db::open(absent).unwrap_err().kind(), ErrorKind::NotFound);
    assert_eq!(Sql::open(absent).err().unwrap().kind(), ErrorKind::NotFound);
    assert_eq!(
        Db::from_box(Box::default()).unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
    let mut db = Db::open(SAMPLE).unwrap();
    assert_eq!(
        db.try_table_data("Absent").unwrap_err().kind(),
        ErrorKind::NotFound
    );
    assert_eq!(
        db.try_table_data("Invalid\0Name").unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
    for page in [99_999, 99_999, u64::MAX] {
        assert!(db.read_page(page).is_err());
    }
    assert_eq!(db.try_table_data("Customers").unwrap().rows.len(), 91);
}

#[test]
fn short_reads_are_neither_eof_nor_partial_success() {
    let path = std::env::temp_dir().join(format!("mdb-short-read-{}.mdb", std::process::id()));
    let file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)
        .unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let _cleanup = Cleanup(path.clone());
    std::io::copy(&mut std::fs::File::open(SAMPLE).unwrap(), &mut &file).unwrap();
    let mut db = Db::open(&path).unwrap();
    {
        let mut table = db.try_read_table("Customers").unwrap();
        file.set_len(2048).unwrap();
        let mut rows = table.rows();
        assert_eq!(
            rows.try_next_row().err().unwrap().kind(),
            ErrorKind::InvalidData
        );
        assert!(rows.try_next_row().unwrap().is_none());
        assert!(table.try_read_all().is_err());
    }
    assert!(db.try_read_catalog(MDB_TABLE).is_err());
    assert!(db.try_table_data("Customers").is_err());
    file.set_len(1).unwrap();
    assert_eq!(
        Db::open(&path).unwrap_err().kind(),
        ErrorKind::UnexpectedEof
    );
}

#[test]
fn invalid_sizes_and_short_fields() {
    let mut db = MdbHandle::default();
    let mut col = MdbColumn::default();
    assert!(mdb_col_bind(&mut col, 1));
    assert!(!mdb_col_bind(&mut col, usize::MAX));
    assert_eq!(col.bound_value.len(), 1);
    assert!(mdb_ole_read_full(&mut db, &mut col).is_empty());
    assert_eq!(mdb_map_find_next(&mut db, &[0], 8, 0), -1);
    assert!(mdb_col_to_string(&mut db, &[1], 0, MDB_LONGINT, 1).is_empty());
    assert_eq!(
        mdb_col_to_string(&mut db, &0.15f32.to_le_bytes(), 0, MDB_FLOAT, 4),
        b"0.15000001"
    );
}

#[test]
fn like_handles_unicode_and_long_patterns() {
    assert_eq!(mdb_like_cmp_bytes("Å🚲".as_bytes(), b"__"), 1);
    assert_eq!(mdb_like_cmp_bytes(&[0xff], b"_"), 1);
    assert_eq!(mdb_like_cmp_bytes(b"abc", &[b'%'; 65536]), 1);
    assert_eq!(mdb_like_cmp_bytes(b"", b"_"), 0);
}

#[test]
fn binary_values_and_checked_accessors() {
    use mdbtools::libmdb::{catalog::*, index::*, table::*};
    assert!(mdb_column_ref(&[], 0).is_none());
    assert!(mdb_index_ref(&[], 0).is_none());
    assert!(mdb_catalog_entry_ref(&[], 0).is_none());
    assert!(mdb_uuid_to_string(&[0; 15], 0).is_empty());
    assert!(mdb_uuid_to_string(&[0; 16], -1).is_empty());
    let mut db = Db::open(SAMPLE).unwrap();
    let mut table = db.try_read_table("Employees").unwrap();
    let photo = table.columns().position(|c| c.name() == "Photo").unwrap();
    let mut rows = table.rows();
    let mut row = rows.try_next_row().unwrap().unwrap();
    let data = row.try_ole(photo).unwrap().unwrap();
    assert!(data.len() > 4096);
    assert_eq!(row.try_ole(photo).unwrap().unwrap(), data);
    assert!(row.try_ole(usize::MAX).is_err());
}

#[test]
fn independent_money_buffer_and_catalog_bindings() {
    let mut db = Db::open(SAMPLE).unwrap();
    mdb_set_bind_size(db.handle_mut(), 1);
    assert_eq!(db.user_tables().unwrap().len(), 9);
    assert_eq!(db.handle_mut().bind_size, 1);
    assert_eq!(
        mdb_col_to_string(
            db.handle_mut(),
            &12345i64.to_le_bytes(),
            0,
            mdbtools::MDB_MONEY,
            8
        ),
        b"1.2345"
    );
}

#[test]
fn safe_rows_use_their_own_binding_capacity() {
    let mut db = Db::open(SAMPLE).unwrap();
    mdb_set_bind_size(db.handle_mut(), 1);
    {
        let mut table = db.try_read_table("Employees").unwrap();
        let photo = table.columns().position(|c| c.name() == "Photo").unwrap();
        let name = table
            .columns()
            .position(|c| c.name() == "LastName")
            .unwrap();
        let mut rows = table.rows();
        let mut row = rows.try_next_row().unwrap().unwrap();
        assert!(!row.get(name).unwrap().is_empty());
        assert!(row.try_ole(photo).unwrap().unwrap().len() > 4096);
    }
    assert_eq!(db.handle_mut().bind_size, 1);
}

#[test]
fn inline_memo_reads_the_supplied_field() {
    let mut db = Db::open(SAMPLE).unwrap();
    let mut record = vec![0; 16];
    record[4..8].copy_from_slice(&0x80000003u32.to_le_bytes());
    record.extend_from_slice(b"ABC");
    assert_eq!(
        mdb_col_to_string(db.handle_mut(), &record, 4, mdbtools::MDB_MEMO, 15),
        b"ABC"
    );
    record[4..8].copy_from_slice(&0u32.to_le_bytes());
    assert!(mdb_col_to_string(db.handle_mut(), &record, 4, mdbtools::MDB_MEMO, 12).is_empty());
    assert!(db.handle_mut().read_error.is_none());
}

#[test]
fn empty_ole_does_not_read_an_external_page() {
    let mut db = Db::open(SAMPLE).unwrap();
    let mut col = MdbColumn {
        col_type: mdbtools::MDB_OLE,
        cur_value_len: 12,
        ..Default::default()
    };
    assert!(mdb_col_bind(&mut col, 12));
    assert!(mdb_ole_read_full(db.handle_mut(), &mut col).is_empty());
    assert!(db.handle_mut().read_error.is_none());
}

#[test]
fn rounded_midnight_moves_forward_before_the_epoch() {
    for (date, day) in [(-1.999999, 30), (-0.999999, 31), (0.999999, 31)] {
        let mut tm = Default::default();
        mdb_date_to_tm(date, &mut tm);
        assert_eq!(
            (tm.tm_year, tm.tm_mon, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec),
            (-1, 11, day, 0, 0, 0)
        );
    }
}

#[test]
fn row_lookup_stops_at_the_page_count() {
    let mut db = Db::open(SAMPLE).unwrap();
    let mut table = db.try_read_table("Employees").unwrap();
    let (mdb, def) = table.handle_and_def();
    assert_eq!(mdb_fetch_row(mdb, def), 1);
    let count = mdbtools::libmdb::file::mdb_get_int16(&mdb.pg_buf, mdb.fmt.row_count_offset as i32);
    let (mut off, mut len) = (0, 0);
    assert_eq!(mdb_find_row(mdb, count - 1, &mut off, &mut len), 0);
    assert_eq!(mdb_find_row(mdb, count, &mut off, &mut len), -1);
    assert_eq!(mdb_find_end_of_row(mdb, count), -1);
}
