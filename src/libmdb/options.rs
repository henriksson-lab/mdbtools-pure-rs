//! Translation of `src/libmdb/options.c`

use std::os::raw::{c_char, c_int, c_ulong, c_void};
use crate::mdbtools::*;

const DEBUG: bool = true;

/// static TLS unsigned long opts;
static mut opts: c_ulong = 0; // TLS in C

/// static TLS int optset;
static mut optset: c_int = 0; // TLS in C

/// Format a C-style printf-ish call into a Rust String, supporting the
/// subset of conversions actually used by `mdb_debug` callers in this crate
/// (`%s` for C strings, `%d` for ints, `%02x`/`%02X` for hex bytes,
/// `%x`/`%X` for c_int hex, and `%%`). All other conversions are echoed
/// literally as the C `vfprintf` would.
unsafe fn format_debug(fmt: *const c_char, varargs: &[*const c_void]) -> String {
    let mut out = String::new();
    let mut i = 0usize;
    let mut argi = 0usize;
    while *fmt.add(i) != 0 {
        let c = *fmt.add(i) as u8;
        if c != b'%' {
            out.push(c as char);
            i += 1;
            continue;
        }
        // parse a conversion: % [flags] [width] [.precision] [length] specifier
        let start = i;
        i += 1;
        // flags
        while matches!(*fmt.add(i) as u8, b'-' | b'+' | b' ' | b'#' | b'0') {
            i += 1;
        }
        // width
        while (*fmt.add(i) as u8).is_ascii_digit() {
            i += 1;
        }
        // precision
        if *fmt.add(i) as u8 == b'.' {
            i += 1;
            while (*fmt.add(i) as u8).is_ascii_digit() {
                i += 1;
            }
        }
        // length modifier
        while matches!(*fmt.add(i) as u8, b'l' | b'h' | b'z' | b'j' | b't' | b'L') {
            i += 1;
        }
        let spec = *fmt.add(i) as u8;
        if spec == 0 {
            // truncated format string; flush literal `%...`
            for k in start..i {
                out.push(*fmt.add(k) as u8 as char);
            }
            break;
        }
        i += 1;
        let arg = varargs.get(argi).copied().unwrap_or(std::ptr::null());
        match spec {
            b'%' => out.push('%'),
            b's' => {
                let p = arg as *const c_char;
                if p.is_null() {
                    out.push_str("(null)");
                } else {
                    let mut k = 0usize;
                    while *p.add(k) != 0 {
                        out.push(*p.add(k) as u8 as char);
                        k += 1;
                    }
                }
                argi += 1;
            }
            b'd' | b'i' => {
                // arg is pointer-sized; treat as signed
                let v = arg as isize;
                out.push_str(&v.to_string());
                argi += 1;
            }
            b'u' => {
                let v = arg as usize;
                out.push_str(&v.to_string());
                argi += 1;
            }
            b'x' => {
                let v = arg as usize;
                out.push_str(&format!("{:x}", v));
                argi += 1;
            }
            b'X' => {
                let v = arg as usize;
                out.push_str(&format!("{:X}", v));
                argi += 1;
            }
            b'p' => {
                out.push_str(&format!("{:p}", arg));
                argi += 1;
            }
            b'c' => {
                let v = arg as usize as u8;
                out.push(v as char);
                argi += 1;
            }
            _ => {
                // unsupported specifier — echo it literally
                for k in start..i {
                    out.push(*fmt.add(k) as u8 as char);
                }
            }
        }
    }
    out
}

/// void mdb_debug(int klass, char *fmt, ...)
// variadic in C
pub unsafe fn mdb_debug(klass: c_int, fmt: *mut c_char, varargs: &[*const c_void]) {
    if DEBUG {
        if optset == 0 {
            load_options();
        }
        if (klass as c_ulong & opts) != 0 {
            // C: vfprintf(stderr, fmt, ap); fprintf(stderr, "\n");
            eprintln!("{}", format_debug(fmt, varargs));
        }
    }
}

/// static void load_options(void)
unsafe fn load_options() {
    if optset != 0 {
        return;
    }
    let env = std::env::var("MDBOPTS").ok();
    if let Some(s) = env {
        for opt in s.split(':') {
            match opt {
                "use_index" => {
                    eprint!("The 'use_index' argument was supplied to MDBOPTS environment variable. However, this feature requires the libmswstr library, which was not found when libmdb was compiled. As a result, the 'use_index' argument will be ignored.\n\nTo enable indexes, you will need to download libmswstr from https://github.com/leecher1337/libmswstr and then recompile libmdb. Note that the 'use_index' feature is largely untested, and may have unexpected results.\n\nTo suppress this warning, run the program again after removing the 'use_index' argument from the MDBOPTS environment variable.\n");
                }
                "no_memo" => {
                    eprint!("The 'no_memo' argument was supplied to MDBOPTS environment variable. This argument is deprecated, and has no effect.\n\nTo suppress this warning, run the program again after removing the 'no_memo' argument from the MDBOPTS environment variable.\n");
                }
                "debug_like" => opts |= MDB_DEBUG_LIKE as c_ulong,
                "debug_write" => opts |= MDB_DEBUG_WRITE as c_ulong,
                "debug_usage" => opts |= MDB_DEBUG_USAGE as c_ulong,
                "debug_ole" => opts |= MDB_DEBUG_OLE as c_ulong,
                "debug_row" => opts |= MDB_DEBUG_ROW as c_ulong,
                "debug_props" => opts |= MDB_DEBUG_PROPS as c_ulong,
                "debug_all" => {
                    opts |= MDB_DEBUG_LIKE as c_ulong;
                    opts |= MDB_DEBUG_WRITE as c_ulong;
                    opts |= MDB_DEBUG_USAGE as c_ulong;
                    opts |= MDB_DEBUG_OLE as c_ulong;
                    opts |= MDB_DEBUG_ROW as c_ulong;
                    opts |= MDB_DEBUG_PROPS as c_ulong;
                }
                _ => {}
            }
        }
    }
    optset = 1;
}

/// int mdb_get_option(unsigned long optnum)
pub unsafe fn mdb_get_option(optnum: c_ulong) -> c_int {
    if optset == 0 {
        load_options();
    }
    ((opts & optnum) > 0) as c_int
}
