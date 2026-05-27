//! Tests for `src/libmdb/dump.rs`, `version.rs`, `options.rs`.
//!
//! Covers:
//!   * `mdb_get_version` returns the expected version C string.
//!   * `mdb_buffer_dump` hex+ASCII dump format (compared against the exact
//!     output produced by the C `dump.c` for a known 20-byte buffer).
//!   * `mdb_get_option` / `MDBOPTS` parsing via `load_options`.
//!   * `mdb_debug` does not crash with the bit off or on.
//!
//! NOTE: `load_options` (options.rs) caches its result in process-global
//! statics (`opts`/`optset`) on the FIRST call to `mdb_get_option`/`mdb_debug`.
//! After that first call the `MDBOPTS` environment variable is never re-read.
//! Cargo runs each `#[test]` function in the SAME process (threads), so the
//! ordering of options tests within one process matters: whichever options
//! test calls `mdb_get_option` first wins and fixes the cached state for the
//! whole process. To make this deterministic we keep ALL option-state
//! assertions inside a single `#[test]` (`test_options_mdbopts`) that sets the
//! env var before the very first option lookup, and run with
//! `--test-threads=1`.

use mdbtools::libmdb::dump::*;
use mdbtools::libmdb::version::*;
use mdbtools::libmdb::options::*;
use mdbtools::mdbtools::*;
use mdbtools::libmdb::fakeglib::*;

use std::ffi::CStr;
use std::os::raw::{c_char, c_void};

// Several tests here capture process-global fd 1 (stdout) via dup/dup2, and one
// writes to stdout via mdb_debug. cargo runs a binary's #[test]s on parallel
// threads, so those fd manipulations race. Serialize every test in this binary
// behind one lock (poison-tolerant) so `cargo test` is reliable without
// requiring --test-threads=1.
static IO_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn io_guard() -> std::sync::MutexGuard<'static, ()> {
    IO_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// In-process fd-1 capture is unsafe under the parallel libtest harness (which
/// also owns fd 1 and prints progress lines on its own thread). Running the
/// capturing test alone in a child process avoids this: in default (capture)
/// mode libtest prints "test NAME ... ok" only AFTER the test returns, so
/// nothing writes fd 1 during the capture window. The parent just checks the
/// child's exit status.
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

// ---------------------------------------------------------------------------
// version
// ---------------------------------------------------------------------------

#[test]
fn test_mdb_get_version() {
    let _io = io_guard();
    unsafe {
        let p = mdb_get_version();
        assert!(!p.is_null(), "mdb_get_version returned null");
        let s = CStr::from_ptr(p).to_str().expect("version is valid UTF-8");
        assert!(!s.is_empty(), "version string is empty");
        // version.rs sets MDB_VERSION_NO = "1.0.1" (configure.ac AC_INIT 1.0.1).
        assert_eq!(s, "1.0.1", "unexpected version string");
    }
}

// ---------------------------------------------------------------------------
// mdb_buffer_dump
// ---------------------------------------------------------------------------

/// Run `f` while fd 1 (stdout) is redirected to a temp file, then return what
/// was written. `mdb_buffer_dump` uses C `fprintf(stdout, ...)`, so we flush
/// the C stdio buffer around the redirect.
unsafe fn capture_stdout<F: FnOnce()>(f: F) -> String {
    extern "C" {
        static mut stdout: *mut libc::FILE;
    }
    use std::io::{Read, Seek, SeekFrom};

    let mut tmp = std::env::temp_dir();
    tmp.push(format!("mdb_buffer_dump_{}.txt", std::process::id()));
    let cpath = std::ffi::CString::new(tmp.to_str().unwrap()).unwrap();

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
    s
}

#[test]
fn test_mdb_buffer_dump_format() {
    if !in_capture_child() {
        assert!(run_isolated("test_mdb_buffer_dump_format"), "isolated capture run failed");
        return;
    }
    let _io = io_guard();
    // 20 bytes: 16 printable on the first row, then 4 bytes (2 unprintable,
    // 0xff unprintable, 'A' printable) on the second, short, row.
    //   row 0 (offset 0):  "ABCDEFGH01234567"
    //   row 1 (offset 16): 0x00 0x01 0xff 'A' -> ascii "...A"
    let mut buf: Vec<u8> = Vec::new();
    buf.extend_from_slice(b"ABCDEFGH"); // 0x41..0x48
    buf.extend_from_slice(b"01234567"); // 0x30..0x37
    buf.extend_from_slice(&[0x00, 0x01, 0xff, b'A']);
    assert_eq!(buf.len(), 20);

    let out = unsafe {
        capture_stdout(|| {
            mdb_buffer_dump(buf.as_ptr() as *const c_void, 0, buf.len());
        })
    };

    // Reconstruct the exact bytes the C dump.c would emit.
    //
    // First (full) row, k goes 0..16:
    //   "0000x  " (%04llu offset in DECIMAL + "x  ")
    //   16x "%02x " ; after the 8th byte an extra " "
    //   then "  " + asc + "\n"
    let row0_hex = "41 42 43 44 45 46 47 48  30 31 32 33 34 35 36 37 ";
    let expected_row0 = format!("0000x  {}  ABCDEFGH01234567\n", row0_hex);

    // Second (short) row, 4 bytes, k = 0..4:
    //   "0016x  " (offset 16 in DECIMAL)
    //   4x "%02x " ; k stays < 8 so NO mid extra space among data bytes
    //   after loop: k(=4) < 8 -> one " "
    //   then for k in 4..16 (12 iterations) "   " (3 spaces each)
    //   then "  " + asc + "\n"   (asc only has 4 chars; rest are NUL/empty)
    let row1_hex = "00 01 ff 41 ";
    let fill: String = std::iter::repeat("   ").take(12).collect();
    let expected_row1 = format!("0016x  {}{}{}  ...A\n", row1_hex, " ", fill);

    let expected = format!("{}{}", expected_row0, expected_row1);

    assert_eq!(
        out, expected,
        "mdb_buffer_dump output did not match the C format\n--- got ---\n{}\n--- want ---\n{}",
        out, expected
    );

    // Spot checks independent of exact spacing reconstruction.
    assert!(out.contains("0000x  "), "missing offset 0 column");
    assert!(out.contains("0016x  "), "missing offset 16 column (decimal)");
    assert!(out.contains("ABCDEFGH01234567"), "missing printable ascii gutter");
    assert!(out.contains("...A"), "missing short-row ascii gutter");
    assert!(out.contains("41 42 43"), "missing hex bytes");
    assert!(out.contains("ff "), "missing 0xff hex byte");
}

// ---------------------------------------------------------------------------
// options / MDBOPTS  (see NOTE at top of file regarding caching)
// ---------------------------------------------------------------------------

#[test]
fn test_options_mdbopts() {
    let _io = io_guard();
    // IMPORTANT: this must be the FIRST option lookup in the process (or at
    // least the env must be set before any). load_options() caches on first
    // call, so we set MDBOPTS here BEFORE calling mdb_get_option.
    std::env::set_var("MDBOPTS", "debug_all");

    unsafe {
        // debug_all sets LIKE|WRITE|USAGE|OLE|ROW|PROPS.
        assert_eq!(mdb_get_option(MDB_DEBUG_LIKE as std::os::raw::c_ulong), 1, "debug_all -> LIKE");
        assert_eq!(mdb_get_option(MDB_DEBUG_WRITE as std::os::raw::c_ulong), 1, "debug_all -> WRITE");
        assert_eq!(mdb_get_option(MDB_DEBUG_USAGE as std::os::raw::c_ulong), 1, "debug_all -> USAGE");
        assert_eq!(mdb_get_option(MDB_DEBUG_OLE as std::os::raw::c_ulong), 1, "debug_all -> OLE");
        assert_eq!(mdb_get_option(MDB_DEBUG_ROW as std::os::raw::c_ulong), 1, "debug_all -> ROW");
        assert_eq!(mdb_get_option(MDB_DEBUG_PROPS as std::os::raw::c_ulong), 1, "debug_all -> PROPS");

        // debug_all does NOT set MDB_USE_INDEX / MDB_NO_MEMO.
        assert_eq!(mdb_get_option(MDB_USE_INDEX as std::os::raw::c_ulong), 0, "debug_all should not set USE_INDEX");
        assert_eq!(mdb_get_option(MDB_NO_MEMO as std::os::raw::c_ulong), 0, "debug_all should not set NO_MEMO");

        // mdb_debug with a bit that IS set -> should run the fprintf path, no crash.
        let fmt = std::ffi::CString::new("dbg %d").unwrap();
        mdb_debug(MDB_DEBUG_ROW, fmt.as_ptr() as *mut c_char, &[]);

        // mdb_debug with a bit that is NOT set (USE_INDEX) -> silent, no crash.
        mdb_debug(MDB_USE_INDEX, fmt.as_ptr() as *mut c_char, &[]);
    }
}

/// With no/empty MDBOPTS the options resolve to 0. This is asserted in a
/// SEPARATE test process (cargo spawns the test binary once per process when
/// the harness re-execs, but within one binary all tests share the cached
/// statics). To get a clean, unset state regardless of test ordering, we
/// re-exec this test binary as a child with MDBOPTS removed and a marker env
/// var so the child performs the assertion in a pristine process.
#[test]
fn test_options_empty_in_child_process() {
    let _io = io_guard();
    // Child branch: pristine process, MDBOPTS unset/empty -> all options 0.
    if std::env::var("MDB_TEST_EMPTY_CHILD").is_ok() {
        std::env::remove_var("MDBOPTS");
        unsafe {
            assert_eq!(mdb_get_option(MDB_DEBUG_LIKE as std::os::raw::c_ulong), 0);
            assert_eq!(mdb_get_option(MDB_DEBUG_WRITE as std::os::raw::c_ulong), 0);
            assert_eq!(mdb_get_option(MDB_DEBUG_ALL_BITS()), 0);
            assert_eq!(mdb_get_option(MDB_USE_INDEX as std::os::raw::c_ulong), 0);
            // mdb_debug must be a no-op (no crash) when nothing is enabled.
            let fmt = std::ffi::CString::new("never printed").unwrap();
            mdb_debug(MDB_DEBUG_LIKE, fmt.as_ptr() as *mut c_char, &[]);
        }
        return;
    }

    // Parent branch: re-exec just this test with a clean environment.
    let exe = std::env::current_exe().expect("current_exe");
    let status = std::process::Command::new(exe)
        .arg("--exact")
        .arg("test_options_empty_in_child_process")
        .arg("--nocapture")
        .env("MDB_TEST_EMPTY_CHILD", "1")
        .env_remove("MDBOPTS")
        .status()
        .expect("spawn child test process");
    assert!(status.success(), "child empty-MDBOPTS assertions failed");
}

/// Helper: combined debug-all bit mask, for an "any debug bit" check.
#[allow(non_snake_case)]
fn MDB_DEBUG_ALL_BITS() -> std::os::raw::c_ulong {
    (MDB_DEBUG_LIKE
        | MDB_DEBUG_WRITE
        | MDB_DEBUG_USAGE
        | MDB_DEBUG_OLE
        | MDB_DEBUG_ROW
        | MDB_DEBUG_PROPS) as std::os::raw::c_ulong
}
