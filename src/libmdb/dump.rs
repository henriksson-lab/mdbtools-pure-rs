//! Translation of `src/libmdb/dump.c`

use std::io::Write;

/// void mdb_buffer_dump(const void* buf, off_t start, size_t len)
///
/// Translated from the C `dump.c`. The original wrote to `stdout` via
/// `fprintf`. We accept any `std::io::Write` to keep the library output
/// redirectable from Rust callers (tests use a `Vec<u8>` writer).
pub fn mdb_buffer_dump(outfile: &mut dyn Write, buf: &[u8], start: usize, len: usize) {
    let _ = try_buffer_dump(outfile, buf, start, len);
}

/// Write a hex dump and propagate the first output error.
pub fn try_buffer_dump(
    outfile: &mut dyn Write,
    buf: &[u8],
    start: usize,
    len: usize,
) -> std::io::Result<()> {
    let mut asc: [u8; 20] = [0; 20];
    let mut k = 0usize;

    for j in 0..len.min(buf.len().saturating_sub(start)) {
        let c: u8 = buf[start + j];
        if k == 0 {
            // C: fprintf(stdout, "%04" PRIu64 "x  ", (uint64_t)(start+j));
            //
            // Note: original C uses "%04llux  " (decimal offset followed by 'x  ').
            // Reproduce that byte-for-byte: %04 with default width => minimum 4
            // digits, but glibc widens for larger values, matching {:04}.
            write!(outfile, "{:04}x  ", start + j)?;
        }
        write!(outfile, "{:02x} ", c)?;
        // C `isprint` matches 0x20..=0x7e in the C/POSIX locale.
        asc[k] = if (0x20..=0x7e).contains(&c) { c } else { b'.' };
        k += 1;
        if k == 8 {
            write!(outfile, " ")?;
        }
        if k == 16 {
            // asc is full 16 bytes here; trailing NULs always zero, behaves
            // like printing the C `%s` of `asc` (which is NUL-terminated due
            // to the leftover trailing zero in the 20-byte buffer).
            writeln!(outfile, "  {}", cstr_from_buf(&asc))?;
            asc = [0; 20];
            k = 0;
        }
    }
    if k < 8 {
        write!(outfile, " ")?;
    }
    for _ in k..16 {
        write!(outfile, "   ")?;
    }
    writeln!(outfile, "  {}", cstr_from_buf(&asc))?;
    Ok(())
}

/// Render the leading NUL-terminated bytes of `asc` as a string, exactly
/// how `printf("%s", asc)` would in C.
fn cstr_from_buf(asc: &[u8]) -> std::borrow::Cow<'_, str> {
    let nul = asc.iter().position(|&b| b == 0).unwrap_or(asc.len());
    String::from_utf8_lossy(&asc[..nul])
}

/// Convenience wrapper: dump to the process stdout. Matches the historical
/// 3-arg signature so internal debug-path callers in other libmdb files do
/// not need to plumb a writer through.
pub fn mdb_buffer_dump_stdout(buf: &[u8], start: usize, len: usize) {
    let stdout = std::io::stdout();
    let mut lock = stdout.lock();
    mdb_buffer_dump(&mut lock, buf, start, len);
}
