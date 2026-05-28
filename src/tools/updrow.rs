//! `updrow` subcommand — update-row test harness.
//!
//! Ported from `mdbtools/src/util/updrow.c`.
//! C usage: `updrow <file> <table> <sargs> <updstr>`.

use std::ffi::CStr;
use std::io::Write;
use std::os::raw::{c_char, c_int, c_void};

use crate::libmdb::data::*;
use crate::libmdb::index::*;
use crate::libmdb::write::*;
use crate::mdbtools::*;
use crate::safe::Db;
use crate::tools::util::{cstr_bytes, cstr_bytes_or_null, cstr_copy, strtok_byte};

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

/// ASCII case-insensitive compare of two NUL-terminated C strings (strcasecmp).
fn cstr_casecmp_eq(a: &CStr, b: &CStr) -> bool {
    a.to_bytes().eq_ignore_ascii_case(b.to_bytes())
}

/// Lenient C-style atoi: skip leading whitespace, accept optional sign, then
/// read decimal digits until non-digit.
fn cstr_atoi(s: &[u8]) -> c_int {
    let mut i = 0usize;
    while i < s.len() && s[i].is_ascii_whitespace() {
        i += 1;
    }
    let mut neg = false;
    if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
        neg = s[i] == b'-';
        i += 1;
    }
    let mut n: c_int = 0;
    while i < s.len() && s[i].is_ascii_digit() {
        n = n.wrapping_mul(10).wrapping_add((s[i] - b'0') as c_int);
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
        // sargs is modified in place by strtok, so use an owned mutable buffer.
        let mut c_sargs: Vec<u8> = args.sargs.as_bytes().to_vec();
        c_sargs.push(0);
        let mut c_updstr: Vec<u8> = args.updstr.as_bytes().to_vec();
        c_updstr.push(0);

        let mut data = vec![0 as c_char; 255].into_boxed_slice();
        let mut len: c_int = 0;

        let mut db = match Db::open_writable(&args.database) {
            Ok(db) => db,
            Err(_) => return 1,
        };
        let sargname = c_sargs.as_mut_ptr() as *mut c_char;
        let updstr = c_updstr.as_mut_ptr() as *mut c_char;

        if let Some(table_owner) = db.read_table(&args.table) {
            let table = table_owner.as_raw();
            let columns: Vec<*mut MdbColumn> =
                table_owner.columns().map(|col| col.as_raw()).collect();
            mdb_read_indices(table);
            // C: printf("updstr %s\n", updstr);
            {
                let stdout = std::io::stdout();
                let mut stdout = stdout.lock();
                let _ = stdout.write_all(b"updstr ");
                let _ = stdout.write_all(cstr_bytes_or_null(updstr));
                let _ = stdout.write_all(b"\n");
            }

            let mut state: *mut c_char = updstr;
            let colname = strtok_byte(&mut state, b'=');
            let colval = strtok_byte(&mut state, b'=');
            let colnum =
                mdb_bind_column_by_name(table, colname, data.as_mut_ptr() as *mut c_void, &mut len);
            // C: printf("column %d\n", colnum);
            println!("column {}", colnum);
            read_to_row(table, sargname, &columns);
            // C: printf("current value of %s is %s, changing to %s\n", colname, data, colval);
            {
                let stdout = std::io::stdout();
                let mut stdout = stdout.lock();
                let _ = stdout.write_all(b"current value of ");
                let _ = stdout.write_all(cstr_bytes_or_null(colname));
                let _ = stdout.write_all(b" is ");
                let _ = stdout.write_all(cstr_bytes_or_null(data.as_ptr()));
                let _ = stdout.write_all(b", changing to ");
                let _ = stdout.write_all(cstr_bytes_or_null(colval));
                let _ = stdout.write_all(b"\n");
            }

            if !colval.is_null() {
                let colval_bytes = cstr_bytes(colval);
                len = colval_bytes.len() as c_int;
                cstr_copy(&mut data, colval_bytes);
            } else {
                len = 0;
                data[0] = 0;
            }
            mdb_update_row(table);
        }

        0
    }
}

/// void read_to_row(MdbTableDef *table, char *sargname)
unsafe fn read_to_row(table: *mut MdbTableDef, sargname: *mut c_char, columns: &[*mut MdbColumn]) {
    let sargcol: *mut c_char;
    let sargop: *mut c_char;
    let sargval: *mut c_char;

    if !sargname.is_null() {
        let mut state: *mut c_char = sargname;
        sargcol = strtok_byte(&mut state, b' ');
        for &col in columns {
            if cstr_casecmp_eq((*col).name(), CStr::from_ptr(sargcol)) {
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
            let _ = stdout.write_all(cstr_bytes_or_null(sargcol));
            let _ = stdout.write_all(b" op ");
            let _ = stdout.write_all(cstr_bytes_or_null(sargop));
            let _ = stdout.write_all(b" val ");
            let _ = stdout.write_all(cstr_bytes_or_null(sargval));
            let _ = stdout.write_all(b"\n");
        }

        SARG.op = MDB_EQUAL; /* only support = for now, sorry */
        SARG.value.i = if sargval.is_null() {
            0
        } else {
            cstr_atoi(cstr_bytes(sargval))
        };
        (*table).sarg_tree = std::ptr::addr_of_mut!(SARG);

        // mdb_add_sarg_by_name(table, sargcol, &sarg);
    }

    mdb_rewind_table(table);
    if mdb_fetch_row(table) != 0 {
        // C: printf("row found at page %d row %d\n", cur_phys_pg, cur_row);
        let table_ref: &MdbTableDef = &*table;
        println!(
            "row found at page {} row {}",
            table_ref.cur_phys_pg, table_ref.cur_row
        );
    }
}
