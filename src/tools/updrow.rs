//! `updrow` subcommand — update-row test harness.
//!
//! Ported from `mdbtools/src/util/updrow.c`.
//! C usage: `updrow <file> <table> <sargs> <updstr>`.

use std::ffi::CString;
use std::io::Write;
use std::os::raw::{c_char, c_int, c_void};

use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::*;
use crate::libmdb::table::*;
use crate::libmdb::data::*;
use crate::libmdb::index::*;
use crate::libmdb::write::*;

/// `static MdbSargNode sarg;` inside read_to_row() in the C source.
/// Promoted to a module-level mutable static to match the "static" lifetime
/// (its address is stored into `table->sarg_tree`).
static mut SARG: MdbSargNode = MdbSargNode {
    op: 0,
    col: std::ptr::null_mut(),
    val_type: 0,
    value: MdbAny { i: 0 },
    parent: std::ptr::null_mut(),
    left: std::ptr::null_mut(),
    right: std::ptr::null_mut(),
};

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

/// Slice view of a NUL-terminated C string (no allocation).
unsafe fn cstr_bytes<'a>(p: *const c_char) -> &'a [u8] {
    let n = cstr_len(p);
    std::slice::from_raw_parts(p as *const u8, n)
}

/// ASCII case-insensitive compare of two NUL-terminated C strings (strcasecmp).
unsafe fn cstr_casecmp_eq(a: *const c_char, b: *const c_char) -> bool {
    let mut i = 0usize;
    loop {
        let ca = *a.add(i) as u8;
        let cb = *b.add(i) as u8;
        let la = ca.to_ascii_lowercase();
        let lb = cb.to_ascii_lowercase();
        if la != lb {
            return false;
        }
        if ca == 0 {
            return true;
        }
        i += 1;
    }
}

/// Lenient C-style atoi: skip leading whitespace, accept optional sign, then
/// read decimal digits until non-digit.
unsafe fn cstr_atoi(p: *const c_char) -> c_int {
    if p.is_null() {
        return 0;
    }
    let mut i = 0usize;
    while (*p.add(i) as u8).is_ascii_whitespace() {
        i += 1;
    }
    let mut neg = false;
    let c = *p.add(i) as u8;
    if c == b'+' || c == b'-' {
        neg = c == b'-';
        i += 1;
    }
    let mut n: c_int = 0;
    while (*p.add(i) as u8).is_ascii_digit() {
        n = n.wrapping_mul(10).wrapping_add(((*p.add(i) as u8) - b'0') as c_int);
        i += 1;
    }
    if neg { n.wrapping_neg() } else { n }
}

/// Hand-rolled destructive strtok: see `tools/prole.rs` for the contract.
unsafe fn strtok_byte(state: &mut *mut c_char, delim: u8) -> *mut c_char {
    let mut p = *state;
    if p.is_null() {
        return std::ptr::null_mut();
    }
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

/// Slice view of a NUL-terminated C string. Returns "(null)" bytes for null
/// pointers, matching glibc's printf %s rendering of NULL.
unsafe fn cstr_slice<'a>(p: *const c_char) -> &'a [u8] {
    if p.is_null() {
        return b"(null)";
    }
    cstr_bytes(p)
}

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Database file (opened writable)
    pub database: String,
    /// Table name
    pub table: String,
    /// Search argument: `column op value`
    pub sargs: String,
    /// Update string: `column=value`
    pub updstr: String,
}

/// int main(int argc, char **argv)
pub fn run(args: Args) -> i32 {
    unsafe {
        let c_database = CString::new(args.database.as_str()).unwrap();
        let c_table = CString::new(args.table.as_str()).unwrap();
        // sargs is modified in place by strtok, so use an owned mutable buffer.
        let mut c_sargs: Vec<u8> = args.sargs.as_bytes().to_vec();
        c_sargs.push(0);
        let c_updstr_src = CString::new(args.updstr.as_str()).unwrap();

        let mut data: [c_char; 255] = [0; 255];
        let mut len: c_int = 0;

        let mdb = mdb_open(c_database.as_ptr() as *mut c_char, MdbFileFlags::MDB_WRITABLE);
        let tabname = c_table.as_ptr() as *mut c_char;
        let sargname = c_sargs.as_mut_ptr() as *mut c_char;
        let updstr = g_strdup(c_updstr_src.as_ptr());

        let table = mdb_read_table_by_name(mdb, tabname, MDB_TABLE);

        if !table.is_null() {
            mdb_read_columns(table);
            mdb_read_indices(table);
            // C: printf("updstr %s\n", updstr);
            {
                let stdout = std::io::stdout();
                let mut stdout = stdout.lock();
                let _ = stdout.write_all(b"updstr ");
                let _ = stdout.write_all(cstr_slice(updstr));
                let _ = stdout.write_all(b"\n");
            }

            let mut state: *mut c_char = updstr;
            let colname = strtok_byte(&mut state, b'=');
            let colval = strtok_byte(&mut state, b'=');
            let colnum = mdb_bind_column_by_name(table, colname, data.as_mut_ptr() as *mut c_void, &mut len);
            // C: printf("column %d\n", colnum);
            println!("column {}", colnum);
            read_to_row(table, sargname);
            // C: printf("current value of %s is %s, changing to %s\n", colname, data, colval);
            {
                let stdout = std::io::stdout();
                let mut stdout = stdout.lock();
                let _ = stdout.write_all(b"current value of ");
                let _ = stdout.write_all(cstr_slice(colname));
                let _ = stdout.write_all(b" is ");
                let _ = stdout.write_all(cstr_slice(data.as_ptr()));
                let _ = stdout.write_all(b", changing to ");
                let _ = stdout.write_all(cstr_slice(colval));
                let _ = stdout.write_all(b"\n");
            }

            if !colval.is_null() {
                len = cstr_len(colval) as c_int;
                cstr_cpy(data.as_mut_ptr(), colval);
            } else {
                len = 0;
                data[0] = 0;
            }
            mdb_update_row(table);
            mdb_free_tabledef(table);
        }

        // updstr was duplicated via g_strdup; free with g_free.
        g_free(updstr as *mut c_void);

        mdb_close(mdb);
        0
    }
}

/// void read_to_row(MdbTableDef *table, char *sargname)
unsafe fn read_to_row(table: *mut MdbTableDef, sargname: *mut c_char) {
    let sargcol: *mut c_char;
    let sargop: *mut c_char;
    let sargval: *mut c_char;

    if !sargname.is_null() {
        let mut state: *mut c_char = sargname;
        sargcol = strtok_byte(&mut state, b' ');
        let num_cols = (*table).num_cols;
        let columns = (*table).columns;
        for i in 0..num_cols {
            let col = g_ptr_array_index(columns, i as usize) as *mut MdbColumn;
            if cstr_casecmp_eq((*col).name.as_ptr(), sargcol) {
                SARG.col = col;
                break;
            }
        }

        sargop = strtok_byte(&mut state, b' ');
        sargval = strtok_byte(&mut state, b' ');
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

        SARG.op = MDB_EQUAL; /* only support = for now, sorry */
        SARG.value.i = cstr_atoi(sargval);
        (*table).sarg_tree = std::ptr::addr_of_mut!(SARG);

        // mdb_add_sarg_by_name(table, sargcol, &sarg);
    }

    mdb_rewind_table(table);
    if mdb_fetch_row(table) != 0 {
        // C: printf("row found at page %d row %d\n", cur_phys_pg, cur_row);
        let table_ref: &MdbTableDef = &*table;
        println!("row found at page {} row {}", table_ref.cur_phys_pg, table_ref.cur_row);
    }
}
