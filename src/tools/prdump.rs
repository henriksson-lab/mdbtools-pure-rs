//! `prdump` subcommand — hex-dump a range of bytes from a page (to stderr).
//!
//! Ported from the original `prdump.c`:
//!
//! ```c
//! main(argc, argv):
//!   if (argc<4) usage; exit(1)
//!   mdb = mdb_open(argv[1], MDB_NOFLAGS);
//!   mdb_read_catalog(mdb, MDB_TABLE);
//!   sscanf(argv[2], "%d", &page);
//!   sscanf(argv[3], "%d", &start);
//!   sscanf(argv[4], "%d", &stop);
//!   mdb_read_pg(mdb, page);
//!   for (j=start; j<stop; j++)
//!     fprintf(stderr, "%4x %4x %c\n", j, mdb->pg_buf[j], mdb->pg_buf[j]);
//!   mdb_close(mdb); return 0;
//! ```
//!
//! Positionals: `<database> <page> <start> <stop>`. The page/start/stop fields
//! are parsed lenient C-style (`sscanf("%d")` semantics) to match the original
//! byte-for-byte.

use std::io::Write;

use crate::safe::Db;

/// `sscanf(s, "%d", &out)` semantics: skip leading whitespace, accept optional
/// `+`/`-`, then read decimal digits. Returns the parsed value (0 if no digits
/// were seen, matching the original C behavior — `sscanf` would leave `out`
/// untouched, but the C callers zero-init their out vars, so the observable
/// effect is the same).
fn c_sscanf_int(bytes: &[u8]) -> i32 {
    let mut i = 0usize;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let mut neg = false;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        neg = bytes[i] == b'-';
        i += 1;
    }
    let mut n: i32 = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        n = n.wrapping_mul(10).wrapping_add((bytes[i] - b'0') as i32);
        i += 1;
    }
    if neg {
        n.wrapping_neg()
    } else {
        n
    }
}

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Database file
    pub database: String,
    /// Page number
    #[arg(allow_hyphen_values = true)]
    pub page: String,
    /// Start byte offset
    #[arg(allow_hyphen_values = true)]
    pub start: String,
    /// Stop byte offset (exclusive)
    #[arg(allow_hyphen_values = true)]
    pub stop: String,
}

pub fn run(args: Args) -> i32 {
    let page = c_sscanf_int(args.page.as_bytes());
    let start = c_sscanf_int(args.start.as_bytes());
    let stop = c_sscanf_int(args.stop.as_bytes());

    let mut db = match Db::open(&args.database) {
        Ok(db) => db,
        Err(e) => return super::util::report_error(e),
    };
    if page < 0 || start < 0 || stop < start {
        return 1;
    }
    let page_buf = match db.read_page(page as u64) {
        Ok(buf) => buf,
        Err(e) => return super::util::report_error(e),
    };

    // C: fprintf(stderr, "%4x %4x %c\n", j, byte, byte)
    //   `%4x` -> lowercase hex, right-justified, width 4, space-padded
    //   `%c`  -> raw byte as a character (printed regardless of printability)
    let stderr = std::io::stderr();
    let mut stderr = stderr.lock();
    if stop as usize > page_buf.len() {
        return 1;
    }
    for j in start..stop {
        let byte = page_buf[j as usize] as i32;
        // C `%4x` treats its argument as unsigned (twos-complement on
        // negative ints) and right-justifies into a 4-wide field.
        // C `%c` emits the raw byte verbatim regardless of printability.
        let _ = write!(stderr, "{:>4x} {:>4x} ", j as u32, byte as u32);
        let _ = stderr.write_all(&[byte as u8]);
        let _ = stderr.write_all(b"\n");
    }

    0
}
