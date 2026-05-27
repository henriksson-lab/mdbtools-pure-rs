//! Translation of `src/libmdb/dump.c`

use std::os::raw::{c_char, c_int, c_long, c_uchar, c_uint, c_void};

unsafe fn stdout_file() -> *mut libc::FILE {
    extern "C" {
        static mut stdout: *mut libc::FILE;
    }
    stdout
}

/// void mdb_buffer_dump(const void* buf, off_t start, size_t len)
pub unsafe fn mdb_buffer_dump(buf: *const c_void, start: c_long, len: usize) {
    let mut asc: [c_char; 20] = [0; 20];
    let mut k: c_int = 0;

    libc::memset(asc.as_mut_ptr() as *mut c_void, 0, std::mem::size_of_val(&asc));
    k = 0;
    let mut j: usize = 0;
    while j < len {
        let c: c_uint = *(buf as *const c_uchar).add(start as usize + j) as c_uint;
        if k == 0 {
            // C: fprintf(stdout, "%04" PRIu64 "x  ", (uint64_t)(start+j));
            libc::fprintf(
                stdout_file(),
                b"%04llux  \0".as_ptr() as *const c_char,
                (start as u64 + j as u64) as libc::c_ulonglong,
            );
        }
        libc::fprintf(stdout_file(), b"%02x \0".as_ptr() as *const c_char, c as c_uchar as c_uint);
        asc[k as usize] = if libc::isprint(c as c_int) != 0 { c as c_char } else { b'.' as c_char };
        k += 1;
        if k == 8 {
            libc::fprintf(stdout_file(), b" \0".as_ptr() as *const c_char);
        }
        if k == 16 {
            libc::fprintf(stdout_file(), b"  %s\n\0".as_ptr() as *const c_char, asc.as_ptr());
            libc::memset(asc.as_mut_ptr() as *mut c_void, 0, std::mem::size_of_val(&asc));
            k = 0;
        }
        j += 1;
    }
    if k < 8 {
        libc::fprintf(stdout_file(), b" \0".as_ptr() as *const c_char);
    }
    while k < 16 {
        libc::fprintf(stdout_file(), b"   \0".as_ptr() as *const c_char);
        k += 1;
    }
    libc::fprintf(stdout_file(), b"  %s\n\0".as_ptr() as *const c_char, asc.as_ptr());
}
