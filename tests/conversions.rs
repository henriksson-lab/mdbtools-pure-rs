//! Focused unit tests for the low-level value conversions in
//! `src/libmdb/data.rs` (dates, UUIDs, generic column stringification) and
//! `src/libmdb/money.rs` (money / numeric decimal rendering).
//!
//! Expected outputs are derived from the upstream C source
//! (`mdbtools/src/libmdb/data.c`, `money.c`). Where a value is computed by
//! hand it is documented inline.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};

use mdbtools::libmdb::data::*;
use mdbtools::libmdb::fakeglib::*;
use mdbtools::libmdb::money::*;
use mdbtools::mdbtools::*;

use mdbtools::libmdb::file::{mdb_close, mdb_open};

fn db_path() -> CString {
    let p = format!("{}/tests/data/nwind.mdb", env!("CARGO_MANIFEST_DIR"));
    CString::new(p).unwrap()
}

unsafe fn take_string(p: *mut c_char) -> String {
    assert!(!p.is_null(), "conversion returned NULL");
    let s = CStr::from_ptr(p).to_string_lossy().into_owned();
    g_free(p as *mut c_void);
    s
}

/// `mdb_col_to_string` now returns owned `Vec<u8>`; render it lossily.
fn col_str(v: Vec<u8>) -> String {
    String::from_utf8_lossy(&v).into_owned()
}

/// Open a real handle so that fields like `date_fmt`, `bind_size`, `repid_fmt`
/// and `pg_buf` are initialized exactly as in production.
unsafe fn open() -> *mut MdbHandle {
    let mdb = mdb_open(db_path().to_bytes(), MdbFileFlags::MDB_NOFLAGS)
        .expect("mdb_open failed")
        .as_ptr();
    assert!(!mdb.is_null(), "mdb_open failed");
    mdb
}

// ---------------------------------------------------------------------------
// 1. DATE round-trip
// ---------------------------------------------------------------------------

/// `mdb_tm_to_date` for 1994-11-16 00:00:00.
///
/// From data.c: time = yr*365 + yr/4 - yr/100 + yr/400 + cal[mon] + mday - 693959.
/// yr=1994, mon=10 (November, 0-based), mday=16, non-leap so cal[10]=304:
///   1994*365 = 727810
///   +1994/4 (498) -1994/100 (19) +1994/400 (4) = 728293
///   +304 +16 - 693959 = 34654
/// So the Access serial for 1994-11-16 is 34654.0.
#[test]
fn test_tm_to_date_known_serial() {
    unsafe {
        let mut t: Tm = Tm::default();
        t.tm_year = 1994 - 1900;
        t.tm_mon = 10; // November (0-based)
        t.tm_mday = 16;
        t.tm_hour = 0;
        t.tm_min = 0;
        t.tm_sec = 0;

        let mut td: f64 = 0.0;
        mdb_tm_to_date(&mut t, &mut td);
        eprintln!("1994-11-16 -> serial {td}");
        assert_eq!(td, 34654.0, "unexpected Access serial for 1994-11-16");
    }
}

/// Round-trip several broken-down times through serial and back.
#[test]
fn test_date_round_trip() {
    unsafe {
        // (year, mon0, mday, hour, min, sec)
        // NOTE: mdbtools' two date routines are not perfect inverses in leap
        // years. mdb_tm_to_date's forward formula (yr*365 + yr/4 - yr/100 +
        // yr/400 + cal[mon] + mday) already counts the *current* year's leap
        // day via yr/4, while mdb_date_to_tm reconstructs the year from day
        // blocks; the net effect is a consistent +1 day when the year is a
        // leap year. This is faithful to the C source (data.c). We therefore
        // assert an exact round-trip only for non-leap years, and verify the
        // leap-year case separately below.
        let cases = [
            (1994, 10, 16, 0, 0, 0),
            (1900, 2, 1, 6, 30, 0), // 1900 is NOT a leap year
            (2023, 6, 4, 12, 0, 0),
            (1899, 11, 30, 0, 0, 0), // the epoch day itself
            (2001, 0, 1, 1, 1, 1),
        ];

        for (yr, mon, mday, hour, min, sec) in cases {
            let mut t: Tm = Tm::default();
            t.tm_year = yr - 1900;
            t.tm_mon = mon;
            t.tm_mday = mday;
            t.tm_hour = hour;
            t.tm_min = min;
            t.tm_sec = sec;

            let mut td: f64 = 0.0;
            mdb_tm_to_date(&mut t, &mut td);

            let mut back: Tm = Tm::default();
            mdb_date_to_tm(td, &mut back);

            eprintln!(
                "{yr:04}-{:02}-{mday:02} {hour:02}:{min:02}:{sec:02} -> {td} -> y={} m={} d={} {}:{}:{}",
                mon + 1,
                back.tm_year + 1900,
                back.tm_mon + 1,
                back.tm_mday,
                back.tm_hour,
                back.tm_min,
                back.tm_sec,
            );

            assert_eq!(
                back.tm_year,
                yr - 1900,
                "year mismatch for {yr}-{}",
                mon + 1
            );
            assert_eq!(back.tm_mon, mon, "month mismatch for {yr}-{}", mon + 1);
            assert_eq!(back.tm_mday, mday, "day mismatch for {yr}-{}", mon + 1);
            assert_eq!(back.tm_hour, hour, "hour mismatch for {yr}-{}", mon + 1);
            assert_eq!(back.tm_min, min, "min mismatch for {yr}-{}", mon + 1);
            assert_eq!(back.tm_sec, sec, "sec mismatch for {yr}-{}", mon + 1);
        }
    }
}

/// Document (and lock in) the leap-year round-trip behavior described above:
/// for a leap year, mdb_tm_to_date -> mdb_date_to_tm returns a date exactly one
/// day later than the input. This mirrors the upstream C and guards against an
/// accidental change to either routine.
#[test]
fn test_date_leap_year_offset_is_faithful() {
    unsafe {
        let mut t: Tm = Tm::default();
        t.tm_year = 1996 - 1900;
        t.tm_mon = 6; // July
        t.tm_mday = 4;
        let mut td: f64 = 0.0;
        mdb_tm_to_date(&mut t, &mut td);

        let mut back: Tm = Tm::default();
        mdb_date_to_tm(td, &mut back);
        eprintln!(
            "leap-year 1996-07-04 round-trips to {}-{}-{}",
            back.tm_year + 1900,
            back.tm_mon + 1,
            back.tm_mday
        );
        // NOTE: faithful-to-C off-by-one in leap years.
        assert_eq!(back.tm_year, 1996 - 1900);
        assert_eq!(back.tm_mon, 6);
        assert_eq!(
            back.tm_mday, 5,
            "expected the known +1 day leap-year offset"
        );
    }
}

// ---------------------------------------------------------------------------
// 2. UUID formatting
// ---------------------------------------------------------------------------

/// Build a known 16-byte buffer and check both formats.
///
/// From data.c `mdb_uuid_to_string_fmt`: the first three groups are emitted
/// little-endian (bytes p+3,p+2,p+1,p then p+5,p+4 then p+7,p+6) and the rest
/// big-endian. With bytes 0x00..0x0F at positions 0..15:
///   group1 = bytes 3,2,1,0 = 03020100
///   group2 = bytes 5,4     = 0504
///   group3 = bytes 7,6     = 0706
///   tail   = bytes 8..15   = 08090A0B0C0D0E0F
#[test]
fn test_uuid_formats() {
    unsafe {
        let buf: [u8; 16] = [
            0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, 0x0C, 0x0D,
            0x0E, 0x0F,
        ];

        // Default: braces, 4-2-2-8 grouping.
        // The C MDB_BRACES_4_2_2_8 format is literally
        //   {%02X%02X%02X%02X-%02X%02X-%02X%02X-%02X...%02X}
        // i.e. groups of 4-2-2 then the remaining 8 bytes WITHOUT a separating
        // hyphen (4-2-2-8), so there are only 3 hyphens, not 4.
        let braces = col_str(mdb_uuid_to_string(buf.as_ptr() as *const c_void, 0));
        eprintln!("braces  = {braces}");
        assert_eq!(braces, "{03020100-0504-0706-08090A0B0C0D0E0F}");
        assert_eq!(braces.len(), 37); // 32 hex + 3 hyphens + 2 braces
        assert!(braces.starts_with('{') && braces.ends_with('}'));

        // Explicit braces format must match the default.
        let braces2 = col_str(mdb_uuid_to_string_fmt(
            buf.as_ptr() as *const c_void,
            0,
            MdbUuidFormat::MDB_BRACES_4_2_2_8,
        ));
        assert_eq!(braces, braces2);

        // No-braces, 4-2-2-2-6 grouping.
        let nobraces = col_str(mdb_uuid_to_string_fmt(
            buf.as_ptr() as *const c_void,
            0,
            MdbUuidFormat::MDB_NOBRACES_4_2_2_2_6,
        ));
        eprintln!("nobrace = {nobraces}");
        assert_eq!(nobraces, "03020100-0504-0706-0809-0A0B0C0D0E0F");
        assert_eq!(nobraces.len(), 36); // 32 hex + 4 hyphens
        assert!(!nobraces.contains('{'));

        // Hyphen positions for the canonical form.
        let hyphens: Vec<usize> = nobraces
            .char_indices()
            .filter(|(_, c)| *c == '-')
            .map(|(i, _)| i)
            .collect();
        assert_eq!(hyphens, vec![8, 13, 18, 23]);

        // Everything else must be uppercase hex.
        for c in nobraces.chars().filter(|c| *c != '-') {
            assert!(
                c.is_ascii_hexdigit() && !c.is_ascii_lowercase(),
                "non-uppercase-hex char {c}"
            );
        }

        // A non-zero start offset should read from the correct position.
        let buf2: [u8; 18] = [
            0xAA, 0xBB, // padding before the uuid
            0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, 0x0C, 0x0D,
            0x0E, 0x0F,
        ];
        let off = col_str(mdb_uuid_to_string_fmt(
            buf2.as_ptr() as *const c_void,
            2,
            MdbUuidFormat::MDB_NOBRACES_4_2_2_2_6,
        ));
        assert_eq!(off, "03020100-0504-0706-0809-0A0B0C0D0E0F");
    }
}

// ---------------------------------------------------------------------------
// 3. mdb_col_to_string for the fixed-width scalar datatypes
// ---------------------------------------------------------------------------

#[test]
fn test_col_to_string_scalars() {
    unsafe {
        let mdb = open();

        // We pass our own buffer to mdb_col_to_string (the `buf` argument), so
        // its contents are independent of the file's page buffer.

        // MDB_BYTE: unsigned 8-bit, printed with %hhu.
        {
            let buf: [u8; 1] = [200];
            let s = col_str(mdb_col_to_string(
                &mut *mdb,
                buf.as_ptr() as *mut c_void,
                0,
                MDB_BYTE,
                1,
            ));
            assert_eq!(s, "200");
        }

        // MDB_INT: signed 16-bit little-endian, printed with %hd.
        {
            // -2 = 0xFFFE little-endian
            let buf: [u8; 2] = [0xFE, 0xFF];
            let s = col_str(mdb_col_to_string(
                &mut *mdb,
                buf.as_ptr() as *mut c_void,
                0,
                MDB_INT,
                2,
            ));
            assert_eq!(s, "-2");

            let buf2: [u8; 2] = [0x39, 0x30]; // 0x3039 = 12345
            let s2 = col_str(mdb_col_to_string(
                &mut *mdb,
                buf2.as_ptr() as *mut c_void,
                0,
                MDB_INT,
                2,
            ));
            assert_eq!(s2, "12345");
        }

        // MDB_LONGINT: signed 32-bit little-endian, printed with %d.
        {
            // -1 = 0xFFFFFFFF
            let buf: [u8; 4] = [0xFF, 0xFF, 0xFF, 0xFF];
            let s = col_str(mdb_col_to_string(
                &mut *mdb,
                buf.as_ptr() as *mut c_void,
                0,
                MDB_LONGINT,
                4,
            ));
            assert_eq!(s, "-1");

            let buf2: [u8; 4] = [0x40, 0xE2, 0x01, 0x00]; // 123456
            let s2 = col_str(mdb_col_to_string(
                &mut *mdb,
                buf2.as_ptr() as *mut c_void,
                0,
                MDB_LONGINT,
                4,
            ));
            assert_eq!(s2, "123456");
        }

        // MDB_FLOAT: 32-bit IEEE little-endian, printed with %.8g.
        {
            let v: f32 = 1.5;
            let buf = v.to_le_bytes();
            let s = col_str(mdb_col_to_string(
                &mut *mdb,
                buf.as_ptr() as *mut c_void,
                0,
                MDB_FLOAT,
                4,
            ));
            assert_eq!(s, "1.5");
        }

        // MDB_DOUBLE: 64-bit IEEE little-endian, printed with %.16lg.
        {
            let v: f64 = 3.25;
            let buf = v.to_le_bytes();
            let s = col_str(mdb_col_to_string(
                &mut *mdb,
                buf.as_ptr() as *mut c_void,
                0,
                MDB_DOUBLE,
                8,
            ));
            assert_eq!(s, "3.25");
        }

        // MDB_DATETIME: serial 34654.0 (1994-11-16) with the default %x %X fmt.
        // The exact rendered string is locale-dependent (strftime), so we only
        // assert it is the C-locale style and non-empty rather than an exact
        // match.
        {
            let buf = (34654.0f64).to_le_bytes();
            let s = col_str(mdb_col_to_string(
                &mut *mdb,
                buf.as_ptr() as *mut c_void,
                0,
                MDB_DATETIME,
                8,
            ));
            eprintln!("datetime 34654 -> `{s}`");
            // NOTE: strftime output depends on the active locale; just require
            // it mention 1994 and the day-of-month 16.
            assert!(s.contains("94"), "datetime string `{s}` missing year");
            assert!(s.contains("16"), "datetime string `{s}` missing day");
        }

        mdb_close(mdb);
    }
}

/// MDB_BOOL is rendered specially by `mdb_xfer_bound_bool`, not by
/// `mdb_col_to_string`. Confirm the default (numbers) boolean format strings
/// are what the C sets up: false="0", true="1" (default after mdb_open).
#[test]
fn test_bool_format_strings() {
    unsafe {
        let mdb = open();
        // mdb_open installs mdb_set_boolean_fmt_numbers by default.
        let f = String::from_utf8_lossy((*mdb).boolean_false_value.unwrap_or(b"")).into_owned();
        let t = String::from_utf8_lossy((*mdb).boolean_true_value.unwrap_or(b"")).into_owned();
        eprintln!("bool false=`{f}` true=`{t}`");
        assert_eq!(f, "0");
        assert_eq!(t, "1");
        mdb_close(mdb);
    }
}

// ---------------------------------------------------------------------------
// 4. MONEY / NUMERIC
// ---------------------------------------------------------------------------

/// mdb_money_to_string reads 8 little-endian bytes from `mdb->pg_buf[start]`,
/// treats them as a scaled (scale=4) two's-complement integer, and renders a
/// fixed-point decimal. So raw int64 = value * 10000.
#[test]
fn test_money_to_string() {
    unsafe {
        let mdb = open();

        unsafe fn money(mdb: *mut MdbHandle, raw: i64) -> String {
            let bytes = raw.to_le_bytes();
            let pg = (*mdb).pg_buf.as_mut_ptr();
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), pg, 8);
            col_str(mdb_money_to_string(&*mdb, 0))
        }

        // 1.0000  (10000)
        assert_eq!(money(mdb, 10_000), "1.0000");
        // 0 -> array_to_string keeps the 4 scale digits: "0.0000"
        assert_eq!(money(mdb, 0), "0.0000");
        // 12.3450 (123450)
        assert_eq!(money(mdb, 123_450), "12.3450");
        // negative: -1.5000 (-15000)
        assert_eq!(money(mdb, -15_000), "-1.5000");
        // a larger value 1234567.8900
        assert_eq!(money(mdb, 12_345_678_900), "1234567.8900");

        mdb_close(mdb);
    }
}

/// mdb_numeric_to_string: byte at `start` holds the sign (0x80 = negative),
/// followed by a 16-byte little-endian-within-4-byte-groups integer; `prec`
/// here positions the decimal point (passed as the `scale` arg to
/// array_to_string).
#[test]
fn test_numeric_to_string() {
    unsafe {
        let mdb = open();

        // Helper: write sign byte + 16 magnitude bytes laid out as four 32-bit
        // little-endian groups (matching the idx = 12 - 4*(i/4) + i%4 reorder),
        // i.e. just store the value as a 128-bit little-endian magnitude in the
        // four consecutive 32-bit words. Simplest: put the whole magnitude in
        // the first 32-bit word.
        unsafe fn numeric(
            mdb: *mut MdbHandle,
            neg: bool,
            mag_lo32: u32,
            scale: c_int,
            prec: c_int,
        ) -> String {
            let pg = (*mdb).pg_buf.as_mut_ptr();
            std::ptr::write_bytes(pg, 0, 17);
            *pg = if neg { 0x80 } else { 0x00 };
            // The 16 magnitude bytes start at file offset 1. The reorder
            //   idx = 12 - 4*(i/4) + i%4
            // makes the LAST 4-byte group (file bytes 13..17, i.e. magnitude
            // bytes[12..16]) the least-significant word, read little-endian.
            // So store the low 32 bits there.
            let lo = mag_lo32.to_le_bytes();
            std::ptr::copy_nonoverlapping(lo.as_ptr(), pg.add(13), 4);
            col_str(mdb_numeric_to_string(&*mdb, 0, scale, prec))
        }

        // value 0
        assert_eq!(numeric(mdb, false, 0, 0, 0), "0");

        // 12345 with prec(scale)=0 -> "12345"
        assert_eq!(numeric(mdb, false, 12345, 0, 0), "12345");

        // 12345 with decimal point at position 2 -> "123.45"
        assert_eq!(numeric(mdb, false, 12345, 2, 2), "123.45");

        // negative 100 with point at 2 -> "-1.00"
        assert_eq!(numeric(mdb, true, 100, 2, 2), "-1.00");

        mdb_close(mdb);
    }
}

/// Cross-check money rendering against a real Products.UnitPrice value by
/// reading the table through the normal binding path and confirming the
/// currency column renders as a 4-decimal fixed-point string.
#[test]
fn test_real_products_unitprice() {
    use mdbtools::libmdb::catalog::mdb_read_catalog;
    use mdbtools::libmdb::data::{mdb_bind_column, mdb_fetch_row, mdb_rewind_table};
    use mdbtools::libmdb::table::{mdb_column, mdb_read_columns, mdb_read_table_by_name};

    unsafe {
        let mdb = open();
        let _ = mdb_read_catalog(&mut *(mdb), MDB_TABLE);
        let tname = CString::new("Products").unwrap();
        let table = mdb_read_table_by_name(&mut *mdb, tname.as_ptr() as *mut c_char, MDB_TABLE)
            .expect("table not found")
            .as_ptr();
        assert!(!table.is_null(), "Products table not found");
        assert!(mdb_read_columns(&mut *table), "mdb_read_columns failed");
        let cols = &(*table).columns;
        let ncols = (*table).num_cols as usize;

        let mut price_idx = None;
        for i in 0..ncols {
            let c = mdb_column(cols, i);
            let name = (*c).name_str();
            if name == "UnitPrice" {
                assert_eq!((*c).col_type, MDB_MONEY, "UnitPrice should be MDB_MONEY");
                price_idx = Some(i);
            }
        }
        let price_idx = price_idx.expect("UnitPrice column not found");

        mdb_rewind_table(&mut *table);
        let mut bufs: Vec<*mut c_char> = Vec::with_capacity(ncols);
        let mut lens: Vec<c_int> = vec![0; ncols];
        for i in 0..ncols {
            let buf = libc::malloc(MDB_BIND_SIZE) as *mut c_char;
            bufs.push(buf);
            mdb_bind_column(
                &mut *table,
                (i + 1) as c_int,
                buf as *mut c_void,
                &mut lens[i],
            );
        }

        let mut checked = 0;
        while mdb_fetch_row(&mut *table) != 0 && checked < 5 {
            let s = CStr::from_ptr(bufs[price_idx])
                .to_string_lossy()
                .into_owned();
            eprintln!("UnitPrice = `{s}`");
            // currency always renders with exactly 4 decimal places.
            assert!(s.contains('.'), "money `{s}` has no decimal point");
            let frac = s.rsplit('.').next().unwrap();
            assert_eq!(frac.len(), 4, "money `{s}` should have 4 decimal digits");
            checked += 1;
        }
        assert!(checked > 0, "no Products rows fetched");

        for b in bufs {
            libc::free(b as *mut c_void);
        }
        mdb_close(mdb);
    }
}
