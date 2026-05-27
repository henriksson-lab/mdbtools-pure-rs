//! Translation of `src/libmdb/options.c`

use std::os::raw::{c_char, c_int, c_ulong, c_void};
use crate::mdbtools::*;

const DEBUG: bool = true;

/// static TLS unsigned long opts;
static mut opts: c_ulong = 0; // TLS in C

/// static TLS int optset;
static mut optset: c_int = 0; // TLS in C

unsafe fn stderr_file() -> *mut libc::FILE {
    extern "C" {
        static mut stderr: *mut libc::FILE;
    }
    stderr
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
            // Best-effort: forward a fixed number of pointer-sized varargs.
            let a = |n: usize| -> *const c_void { varargs.get(n).copied().unwrap_or(std::ptr::null()) };
            libc::fprintf(stderr_file(), fmt, a(0), a(1), a(2), a(3));
            libc::fprintf(stderr_file(), b"\n\0".as_ptr() as *const c_char);
        }
    }
}

/// static void load_options(void)
unsafe fn load_options() {
    let mut opt: *mut c_char;
    let s: *mut c_char;
    let mut ctx: *mut c_char = std::ptr::null_mut();

    if optset == 0 {
        s = libc::getenv(b"MDBOPTS\0".as_ptr() as *const c_char);
        if !s.is_null() {
            opt = libc::strtok_r(s, b":\0".as_ptr() as *const c_char, &mut ctx);
            while !opt.is_null() {
                if libc::strcmp(opt, b"use_index\0".as_ptr() as *const c_char) == 0 {
                    // HAVE_LIBMSWSTR is not defined; emit the informational message.
                    libc::fprintf(stderr_file(), b"The 'use_index' argument was supplied to MDBOPTS environment variable. However, this feature requires the libmswstr library, which was not found when libmdb was compiled. As a result, the 'use_index' argument will be ignored.\n\nTo enable indexes, you will need to download libmswstr from https://github.com/leecher1337/libmswstr and then recompile libmdb. Note that the 'use_index' feature is largely untested, and may have unexpected results.\n\nTo suppress this warning, run the program again after removing the 'use_index' argument from the MDBOPTS environment variable.\n\0".as_ptr() as *const c_char);
                }
                if libc::strcmp(opt, b"no_memo\0".as_ptr() as *const c_char) == 0 {
                    libc::fprintf(stderr_file(), b"The 'no_memo' argument was supplied to MDBOPTS environment variable. This argument is deprecated, and has no effect.\n\nTo suppress this warning, run the program again after removing the 'no_memo' argument from the MDBOPTS environment variable.\n\0".as_ptr() as *const c_char);
                }
                if libc::strcmp(opt, b"debug_like\0".as_ptr() as *const c_char) == 0 {
                    opts |= MDB_DEBUG_LIKE as c_ulong;
                }
                if libc::strcmp(opt, b"debug_write\0".as_ptr() as *const c_char) == 0 {
                    opts |= MDB_DEBUG_WRITE as c_ulong;
                }
                if libc::strcmp(opt, b"debug_usage\0".as_ptr() as *const c_char) == 0 {
                    opts |= MDB_DEBUG_USAGE as c_ulong;
                }
                if libc::strcmp(opt, b"debug_ole\0".as_ptr() as *const c_char) == 0 {
                    opts |= MDB_DEBUG_OLE as c_ulong;
                }
                if libc::strcmp(opt, b"debug_row\0".as_ptr() as *const c_char) == 0 {
                    opts |= MDB_DEBUG_ROW as c_ulong;
                }
                if libc::strcmp(opt, b"debug_props\0".as_ptr() as *const c_char) == 0 {
                    opts |= MDB_DEBUG_PROPS as c_ulong;
                }
                if libc::strcmp(opt, b"debug_all\0".as_ptr() as *const c_char) == 0 {
                    opts |= MDB_DEBUG_LIKE as c_ulong;
                    opts |= MDB_DEBUG_WRITE as c_ulong;
                    opts |= MDB_DEBUG_USAGE as c_ulong;
                    opts |= MDB_DEBUG_OLE as c_ulong;
                    opts |= MDB_DEBUG_ROW as c_ulong;
                    opts |= MDB_DEBUG_PROPS as c_ulong;
                }
                opt = libc::strtok_r(std::ptr::null_mut(), b":\0".as_ptr() as *const c_char, &mut ctx);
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
