//! Tests for `src/libmdb/map.rs` (free-page maps) and `src/libmdb/stats.rs`
//! (page-read statistics), driven against the bundled Northwind sample.
//!
//! These mirror real usage: `mdb_stats_on`/`mdb_dump_stats`/`mdb_stats_off`
//! around a table scan, and the free-map walk performed by the `prfreemap`
//! tool via `mdb_map_find_next` / `mdb_map_find_next_freepage`.

use std::ffi::CString;
use std::os::raw::{c_char, c_int, c_uint, c_void};

use mdbtools::libmdb::map::*;
use mdbtools::libmdb::stats::*;
use mdbtools::libmdb::file::*;
use mdbtools::libmdb::table::*;
use mdbtools::libmdb::catalog::*;
use mdbtools::libmdb::write::*;
use mdbtools::mdbtools::*;
use mdbtools::libmdb::fakeglib::*;

use mdbtools::libmdb::data::{mdb_bind_column, mdb_fetch_row, mdb_rewind_table};

// `test_stats_*` capture process-global fd 1 (stdout) via dup/dup2. cargo runs
// a binary's #[test]s on parallel threads, so serialize every test in this
// binary behind one poison-tolerant lock for reliable `cargo test`.
static IO_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn io_guard() -> std::sync::MutexGuard<'static, ()> {
    IO_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Run an fd-1-capturing test alone in a child process (default capture mode),
/// so no concurrent harness output pollutes the capture. Parent checks exit.
fn in_capture_child() -> bool {
    std::env::var("MDB_CAPTURE_CHILD").is_ok()
}
fn run_isolated(test_name: &str) -> bool {
    let exe = std::env::current_exe().expect("current_exe");
    std::process::Command::new(exe)
        .args(["--exact", test_name])
        .env("MDB_CAPTURE_CHILD", "1")
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Strip libtest harness progress lines that can leak into a captured fd 1,
/// preserving exact bytes of everything else.
fn strip_harness(s: &str) -> String {
    s.split_inclusive('\n')
        .filter(|line| {
            let t = line.trim_end_matches(['\n', '\r']);
            !((t.starts_with("test ") && t.contains(" ... "))
                || (t.starts_with("running ") && (t.ends_with(" test") || t.ends_with(" tests")))
                || t.starts_with("test result:")
                || t == "failures:")
        })
        .collect()
}

fn db_path() -> CString {
    CString::new(format!("{}/tests/data/nwind.mdb", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// Open nwind, read the named table (after populating the catalog) and its columns.
unsafe fn open_table(name: &str) -> (*mut MdbHandle, *mut MdbTableDef) {
    let mdb = mdb_open(db_path().as_ptr(), MdbFileFlags::MDB_NOFLAGS);
    assert!(!mdb.is_null(), "mdb_open returned NULL");
    let _ = mdb_read_catalog(mdb, MDB_TABLE);
    let tname = CString::new(name).unwrap();
    let table = mdb_read_table_by_name(mdb, tname.as_ptr() as *mut c_char, MDB_TABLE);
    assert!(!table.is_null(), "mdb_read_table_by_name({name}) returned NULL");
    let cols = mdb_read_columns(table);
    assert!(!cols.is_null(), "mdb_read_columns({name}) returned NULL");
    (mdb, table)
}

/// Bind every column and fetch all rows (capped), so a real page-read scan happens.
unsafe fn scan_all_rows(table: *mut MdbTableDef, cap: usize) -> usize {
    let ncols = (*table).num_cols as usize;
    mdb_rewind_table(table);
    let mut bufs: Vec<*mut c_char> = Vec::with_capacity(ncols);
    let mut lens: Vec<c_int> = vec![0; ncols];
    for i in 0..ncols {
        let buf = libc::malloc(MDB_BIND_SIZE) as *mut c_char;
        assert!(!buf.is_null());
        bufs.push(buf);
        mdb_bind_column(table, (i + 1) as c_int, buf as *mut c_void, &mut lens[i]);
    }
    let mut rows = 0usize;
    while mdb_fetch_row(table) != 0 {
        rows += 1;
        if rows >= cap {
            break;
        }
    }
    for b in bufs {
        libc::free(b as *mut c_void);
    }
    rows
}

/// Run `f` while fd 1 (stdout) is redirected to a temp file, then return what
/// was written. `mdb_dump_stats` uses C `fprintf(stdout, ...)`, so we flush the
/// C stdio buffer around the redirect.
unsafe fn capture_stdout<F: FnOnce()>(f: F) -> String {
    extern "C" {
        static mut stdout: *mut libc::FILE;
    }
    use std::io::{Read, Seek, SeekFrom};

    let mut tmp = std::env::temp_dir();
    tmp.push(format!("mdb_dump_stats_{}.txt", std::process::id()));
    let cpath = CString::new(tmp.to_str().unwrap()).unwrap();

    libc::fflush(stdout);
    let saved = libc::dup(1);
    assert!(saved >= 0, "dup(1) failed");
    let fd = libc::open(
        cpath.as_ptr(),
        libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC,
        0o644,
    );
    assert!(fd >= 0, "open temp file failed");
    libc::dup2(fd, 1);

    f();

    libc::fflush(stdout);
    libc::dup2(saved, 1);
    libc::close(saved);
    libc::close(fd);

    let mut s = String::new();
    let mut file = std::fs::File::open(&tmp).expect("reopen temp file");
    file.seek(SeekFrom::Start(0)).ok();
    file.read_to_string(&mut s).expect("read temp file");
    let _ = std::fs::remove_file(&tmp);
    strip_harness(&s)
}

/// STATS: scanning a table with collection on must increment `pg_reads`, and
/// turning it off must stop further increments. Also dump stats to a temp file.
#[test]
fn test_stats_counts_page_reads() {
    if !in_capture_child() {
        assert!(run_isolated("test_stats_counts_page_reads"), "isolated capture run failed");
        return;
    }
    let _io = io_guard();
    unsafe {
        let (mdb, table) = open_table("Orders");

        mdb_stats_on(mdb);
        assert!(!(*mdb).stats.is_null(), "stats struct not allocated by mdb_stats_on");
        assert_eq!((*(*mdb).stats).collect, TRUE, "collect flag not set after mdb_stats_on");

        let rows = scan_all_rows(table, 1000);
        eprintln!("Orders: fetched {rows} rows");
        assert!(rows > 0, "fetched zero rows from Orders");

        let reads_after_scan = (*(*mdb).stats).pg_reads;
        eprintln!("pg_reads after scan = {reads_after_scan}");
        assert!(
            reads_after_scan > 0,
            "expected pg_reads > 0 after a full table scan, got {reads_after_scan}"
        );
        assert_eq!((*(*mdb).stats).collect, TRUE, "collect should still be on");

        // Capture mdb_dump_stats output (it writes to stdout) into a temp file
        // by temporarily redirecting fd 1, then confirm the expected text.
        let dumped = capture_stdout(|| mdb_dump_stats(mdb));
        eprintln!("mdb_dump_stats produced: {dumped:?}");
        assert!(
            dumped.contains("Physical Page Reads:"),
            "mdb_dump_stats output missing expected header: {dumped:?}"
        );
        assert!(
            dumped.contains(&reads_after_scan.to_string()),
            "mdb_dump_stats did not report the current pg_reads ({reads_after_scan}): {dumped:?}"
        );

        // Turn stats off: further page reads must NOT be counted.
        mdb_stats_off(mdb);
        assert_eq!((*(*mdb).stats).collect, FALSE, "collect flag not cleared by mdb_stats_off");
        let reads_at_off = (*(*mdb).stats).pg_reads;

        // Re-scan: this forces fresh page reads, but counting is disabled.
        let rows2 = scan_all_rows(table, 1000);
        assert!(rows2 > 0, "second scan fetched zero rows");
        let reads_after_off = (*(*mdb).stats).pg_reads;
        eprintln!("pg_reads after stats_off + rescan = {reads_after_off} (was {reads_at_off})");
        assert_eq!(
            reads_after_off, reads_at_off,
            "pg_reads kept incrementing after mdb_stats_off"
        );

        mdb_close(mdb);
    }
}

/// mdb_dump_stats must be a safe no-op when stats were never enabled.
#[test]
fn test_dump_stats_without_collection_is_noop() {
    let _io = io_guard();
    unsafe {
        let mdb = mdb_open(db_path().as_ptr(), MdbFileFlags::MDB_NOFLAGS);
        assert!(!mdb.is_null());
        assert!((*mdb).stats.is_null(), "stats should be NULL on a fresh handle");
        // Must not crash / dereference NULL.
        mdb_dump_stats(mdb);
        mdb_stats_off(mdb); // also a no-op on NULL stats
        mdb_close(mdb);
    }
}

/// FREE MAP: mirror prfreemap.c. Walk a table's free-space usage map with
/// `mdb_map_find_next`, collecting page numbers; it must yield plausible pages
/// and eventually terminate (return 0), never looping forever. Then exercise
/// `mdb_map_find_next_freepage`.
#[test]
fn test_free_map_walk() {
    let _io = io_guard();
    unsafe {
        let (mdb, table) = open_table("Customers");

        let map = (*table).free_usage_map;
        let map_sz = (*table).freemap_sz;
        assert!(!map.is_null(), "free_usage_map not populated");
        assert!(map_sz > 0, "freemap_sz is zero");
        let map_type = *map.add(0);
        eprintln!("Customers free map: type={map_type}, sz={map_sz}");
        // mdb_map_find_next only understands map types 0 and 1.
        assert!(map_type == 0 || map_type == 1, "unexpected free-map type {map_type}");

        // Walk like prfreemap: start at page 0, feed each result back as start_pg.
        let mut pgnum: gint32 = 0;
        let mut pages: Vec<gint32> = Vec::new();
        let mut iters = 0;
        loop {
            pgnum = mdb_map_find_next(mdb, map, map_sz as c_uint, pgnum as guint32);
            iters += 1;
            // mdb_map_find_next returns 0 on EOF, -1 on error, else a page number.
            if pgnum <= 0 {
                break;
            }
            pages.push(pgnum);
            // Hard safety cap: the walk MUST terminate well before this.
            assert!(iters < 100_000, "free-map walk did not terminate");
        }
        eprintln!(
            "free-map walk: {} pages found, terminated with {pgnum} after {iters} iters: {:?}",
            pages.len(),
            &pages[..pages.len().min(20)]
        );
        // Must terminate cleanly (EOF == 0), not an error (-1).
        assert_eq!(pgnum, 0, "free-map walk ended in error (-1), not clean EOF");
        // Every reported free page must be a plausible, positive page number.
        for &p in &pages {
            assert!(p > 0, "free-map yielded non-positive page {p}");
        }
        // NOTE: the exact set/count of free pages in nwind.mdb is not asserted;
        // a small read-only sample DB may legitimately report zero free pages.

        // mdb_map_find_next_freepage: must return a valid page (>0), or 0/-1
        // (0 => would allocate a new page; -1 => map read error), never crash.
        for &row_size in &[1, 100, 1000] {
            let fp = mdb_map_find_next_freepage(table, row_size);
            eprintln!("mdb_map_find_next_freepage(row_size={row_size}) = {fp}");
            assert!(
                fp >= -1,
                "mdb_map_find_next_freepage returned implausible value {fp}"
            );
            if fp > 0 {
                // A returned free page should be one the walk also reported.
                assert!(
                    pages.contains(&fp),
                    "freepage {fp} not among free-map pages {:?}",
                    pages
                );
            }
        }

        mdb_close(mdb);
    }
}

/// Cross-check `mdb_pg_get_freespace` (read-only) on a real data page: it must
/// return a sane value in [0, pg_size).
#[test]
fn test_pg_get_freespace_sane() {
    let _io = io_guard();
    unsafe {
        let (mdb, table) = open_table("Customers");

        let pg_size = (*(*mdb).fmt).pg_size as c_int;
        let first_dpg = (*table).first_data_pg;
        assert!(first_dpg > 0, "first_data_pg not set");

        // Load the first data page into pg_buf, then query its free space.
        let got = mdb_read_pg(mdb, first_dpg as std::os::raw::c_ulong);
        assert_eq!(got, pg_size as isize, "did not read a full data page");

        let free = mdb_pg_get_freespace(mdb);
        eprintln!("first data page {first_dpg}: freespace={free}, pg_size={pg_size}");
        assert!(free >= 0, "freespace negative ({free})");
        assert!(free < pg_size, "freespace {free} >= page size {pg_size}");

        mdb_close(mdb);
    }
}
