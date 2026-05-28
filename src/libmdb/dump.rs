//! Translation of `src/libmdb/dump.c`

use std::io::Write;
use std::os::raw::{c_char, c_int, c_long, c_uchar, c_uint, c_void};

/// void mdb_buffer_dump(const void* buf, off_t start, size_t len)
///
/// Translated from the C `dump.c`. The original wrote to `stdout` via
/// `fprintf`. We accept any `std::io::Write` to keep the library output
/// redirectable from Rust callers (tests use a `Vec<u8>` writer).
pub unsafe fn mdb_buffer_dump(
    outfile: &mut dyn Write,
    buf: *const c_void,
    start: c_long,
    len: usize,
) {
    let mut asc: [u8; 20] = [0; 20];
    let mut k: c_int = 0;
    // SAFETY: caller passes `buf[start..start+len]` as valid bytes.
    let bytes: &[c_uchar] =
        std::slice::from_raw_parts((buf as *const c_uchar).add(start as usize), len);

    for j in 0..len {
        let c: u8 = bytes[j];
        if k == 0 {
            // C: fprintf(stdout, "%04" PRIu64 "x  ", (uint64_t)(start+j));
            //
            // Note: original C uses "%04llux  " (decimal offset followed by 'x  ').
            // Reproduce that byte-for-byte: %04 with default width => minimum 4
            // digits, but glibc widens for larger values, matching {:04}.
            let _ = write!(outfile, "{:04}x  ", start as u64 + j as u64);
        }
        let _ = write!(outfile, "{:02x} ", c);
        // C `isprint` matches 0x20..=0x7e in the C/POSIX locale.
        asc[k as usize] = if (0x20..=0x7e).contains(&c) { c } else { b'.' };
        k += 1;
        if k == 8 {
            let _ = write!(outfile, " ");
        }
        if k == 16 {
            // asc is full 16 bytes here; trailing NULs always zero, behaves
            // like printing the C `%s` of `asc` (which is NUL-terminated due
            // to the leftover trailing zero in the 20-byte buffer).
            let _ = writeln!(outfile, "  {}", cstr_from_buf(&asc));
            asc = [0; 20];
            k = 0;
        }
    }
    if k < 8 {
        let _ = write!(outfile, " ");
    }
    for _ in k..16 {
        let _ = write!(outfile, "   ");
    }
    let _ = writeln!(outfile, "  {}", cstr_from_buf(&asc));
}

/// Render the leading NUL-terminated bytes of `asc` as a string, exactly
/// how `printf("%s", asc)` would in C.
fn cstr_from_buf(asc: &[u8]) -> String {
    let nul = asc.iter().position(|&b| b == 0).unwrap_or(asc.len());
    String::from_utf8_lossy(&asc[..nul]).into_owned()
}

/// Convenience wrapper: dump to the process stdout. Matches the historical
/// 3-arg signature so internal debug-path callers in other libmdb files do
/// not need to plumb a writer through.
pub unsafe fn mdb_buffer_dump_stdout(buf: *const c_void, start: c_long, len: usize) {
    let stdout = std::io::stdout();
    let mut lock = stdout.lock();
    mdb_buffer_dump(&mut lock, buf, start, len);
}
