//! `prole` subcommand — dump an OLE column.
//!
//! Ported from `mdbtools/src/util/prole.c`.
//! C usage: `prole <file> <table.column> [sargs]`.

use std::ffi::CString;
use std::io::Write;
use std::os::raw::{c_char, c_int, c_void};

use crate::mdbtools::*;
use crate::libmdb::file::*;
use crate::libmdb::table::*;
use crate::libmdb::data::*;
use crate::libmdb::sargs::*;
use crate::libmdb::dump::*;

/// Find the first occurrence of `needle` byte in a NUL-terminated C buffer.
/// Returns a pointer to the byte, or null if not found before the NUL.
unsafe fn cstr_chr(s: *mut c_char, needle: u8) -> *mut c_char {
    let mut p = s;
    loop {
        let c = *p as u8;
        if c == needle {
            return p;
        }
        if c == 0 {
            return std::ptr::null_mut();
        }
        p = p.add(1);
    }
}

/// strlen of a NUL-terminated C string.
unsafe fn cstr_len(p: *const c_char) -> usize {
    let mut n = 0usize;
    while *p.add(n) != 0 {
        n += 1;
    }
    n
}

/// strcpy(dst, src): copy src bytes including the NUL terminator into dst.
unsafe fn cstr_cpy(dst: *mut c_char, src: *const c_char) {
    let n = cstr_len(src);
    std::ptr::copy_nonoverlapping(src as *const u8, dst as *mut u8, n + 1);
}

/// Slice view of a NUL-terminated C string. Returns "(null)" bytes for null
/// pointers, matching glibc's printf %s rendering of NULL.
unsafe fn cstr_slice<'a>(p: *const c_char) -> &'a [u8] {
    if p.is_null() {
        return b"(null)";
    }
    let len = cstr_len(p);
    std::slice::from_raw_parts(p as *const u8, len)
}

/// Hand-rolled destructive strtok: scans `*state` for the first byte equal to
/// `delim`, replaces it with NUL, and advances `*state` past it. Returns the
/// start of the token (the previous `*state`), or null when `*state` is null
/// or already at NUL. Mirrors libc strtok's "state via static" by taking a
/// caller-owned mutable cursor instead.
unsafe fn strtok_byte(state: &mut *mut c_char, delim: u8) -> *mut c_char {
    let mut p = *state;
    if p.is_null() {
        return std::ptr::null_mut();
    }
    // libc strtok also skips leading delimiters; the original prole.c never
    // relies on multi-delimiter skipping, but matching its behavior is cheap.
    while *p as u8 == delim {
        p = p.add(1);
    }
    if *p == 0 {
        *state = std::ptr::null_mut();
        return std::ptr::null_mut();
    }
    let start = p;
    while *p != 0 && *p as u8 != delim {
        p = p.add(1);
    }
    if *p == 0 {
        *state = std::ptr::null_mut();
    } else {
        *p = 0;
        *state = p.add(1);
    }
    start
}

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Database file
    pub database: String,
    /// Column to dump, given as `table.column`
    pub table_column: String,
    /// Optional search argument: `column op value`
    pub sargs: Option<String>,
}

/// int main(int argc, char **argv)
pub fn run(args: Args) -> i32 {
    unsafe {
        let c_database = CString::new(args.database.as_str()).unwrap();
        // table.column is modified in place by the C code (the dot is replaced
        // with NUL), so keep it in an owned mutable buffer.
        let mut c_tabcol: Vec<u8> = args.table_column.as_bytes().to_vec();
        c_tabcol.push(0);
        // sargs is destructively tokenized; own a mutable buffer.
        let mut c_sargs_owned: Option<Vec<u8>> = args.sargs.as_ref().map(|s| {
            let mut v = s.as_bytes().to_vec();
            v.push(0);
            v
        });

        let mdb = mdb_open(c_database.as_ptr() as *mut c_char, MdbFileFlags::MDB_NOFLAGS);
        let dot = cstr_chr(c_tabcol.as_mut_ptr() as *mut c_char, b'.');
        let sargname: *mut c_char = match c_sargs_owned.as_mut() {
            Some(v) => v.as_mut_ptr() as *mut c_char,
            None => std::ptr::null_mut(),
        };

        if dot.is_null() {
            // C: fprintf(stderr, "Usage: %s <file> <table.column> [sarg]\n", argv[0]);
            eprintln!("Usage: prole <file> <table.column> [sarg]");
            std::process::exit(1);
        }
        let tabname = c_tabcol.as_mut_ptr() as *mut c_char;
        *dot = b'\0' as c_char;
        let colname = dot.add(1);

        let table = mdb_read_table_by_name(mdb, tabname, MDB_TABLE);

        if !table.is_null() {
            mdb_read_columns(table);
            dump_ole(table, colname, sargname);
            mdb_free_tabledef(table);
        }

        mdb_close(mdb);
        0
    }
}

/// void dump_ole(MdbTableDef *table, char *colname, char *sargname)
unsafe fn dump_ole(table: *mut MdbTableDef, colname: *mut c_char, sargname: *mut c_char) {
    let mut ole_data: [c_char; 200000] = [0; 200000];
    let mut len: c_int = 0;
    let mut sarg: MdbSarg = std::mem::zeroed();

    mdb_bind_column_by_name(table, colname, ole_data.as_mut_ptr() as *mut c_void, &mut len);

    if !sargname.is_null() {
        let mut state: *mut c_char = sargname;
        let sargcol = strtok_byte(&mut state, b' ');
        let sargop = strtok_byte(&mut state, b' ');
        let sargval = strtok_byte(&mut state, b' ');
        // C: printf("col %s op %s val %s\n", sargcol, sargop, sargval);
        {
            let stdout = std::io::stdout();
            let mut stdout = stdout.lock();
            let _ = stdout.write_all(b"col ");
            let _ = stdout.write_all(cstr_slice(sargcol));
            let _ = stdout.write_all(b" op ");
            let _ = stdout.write_all(cstr_slice(sargop));
            let _ = stdout.write_all(b" val ");
            let _ = stdout.write_all(cstr_slice(sargval));
            let _ = stdout.write_all(b"\n");
        }

        sarg.op = MDB_EQUAL; /* only support = for now, sorry */
        if !sargval.is_null() {
            cstr_cpy(sarg.value.s.as_mut_ptr(), sargval);
        }
        mdb_add_sarg_by_name(table, sargcol, &mut sarg);
    }

    mdb_rewind_table(table);
    let mut out = std::io::stdout().lock();
    while mdb_fetch_row(table) != 0 {
        mdb_buffer_dump(&mut out, ole_data.as_ptr() as *const c_void, 0, len as usize);
        let _ = out.write_all(b"---\n");
    }
}
