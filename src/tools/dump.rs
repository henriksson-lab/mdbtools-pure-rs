//! `dump` subcommand (original `mdb-dump`, from `src/extras/mdb-dump.c`).
//!
//! Utility program to make a hex dump of a binary file (such as an mdb file).
//!
//! Ported from `mdbtools/src/extras/mdb-dump.c` (orphaned reference:
//! `src/extras/mdb-dump.rs`). Positionals: `<database> [<page>]`
//! (page may be `0x`-hex or decimal).

use std::os::raw::{c_char, c_int, c_void};

extern "C" {
    static mut stderr: *mut libc::FILE;
    static mut stdout: *mut libc::FILE;
}

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Database file
    #[arg(value_name = "filename")]
    filename: String,
    /// Page number (0x-prefixed hex or decimal)
    #[arg(value_name = "page number")]
    page: Option<String>,
}

pub fn run(args: Args) -> i32 {
    unsafe {
        let argv1 = std::ffi::CString::new(args.filename).unwrap();
        // argv[2] is parsed byte-for-byte (strncmp/strlen/atol), so keep a CString.
        let argv2 = args.page.map(|p| std::ffi::CString::new(p).unwrap());

        let mut i: libc::c_ulong = 0;
        let mut j: libc::c_uint;
        let mut data: [libc::c_uchar; 17] = [0; 17];
        let mut length: usize;
        let mut pg: c_int = 0;
        let mut addr: [c_char; 10] = [0; 10];
        let mut jet4: c_int = 0;
        let mut pg_size: c_int = 2048;

        libc::fputs(
            c"mdb-hexdump is deprecated and will disappear in a future version of mdbtools.\n"
                .as_ptr(),
            stderr,
        );
        libc::fputs(
            c"Please drop us a line if you have any use of it.\n".as_ptr(),
            stderr,
        );
        libc::fputs(
            c"See https://github.com/mdbtools/mdbtools/issues/197\n".as_ptr(),
            stderr,
        );
        libc::fputs(c"\n".as_ptr(), stderr);

        if let Some(arg2) = argv2.as_ref() {
            let arg2 = arg2.as_ptr();
            if libc::strncmp(arg2, c"0x".as_ptr(), 2) == 0 {
                i = 2;
                while i < libc::strlen(arg2) as libc::c_ulong {
                    pg *= 16;
                    let ch = *arg2.add(i as usize);
                    libc::printf(c"char %c\n".as_ptr(), ch as c_int);
                    pg += if ch > b'9' as c_char {
                        (ch - b'a' as c_char + 10) as c_int
                    } else {
                        (ch - b'0' as c_char) as c_int
                    };
                    i += 1;
                }
            } else {
                pg = libc::atol(arg2) as c_int;
            }
        }
        libc::printf(c"page num %d\n".as_ptr(), pg);

        let in_: *mut libc::FILE = libc::fopen(argv1.as_ptr(), c"r".as_ptr());
        if in_.is_null() {
            libc::fprintf(stderr, c"Couldn't open file %s\n".as_ptr(), argv1.as_ptr());
            std::process::exit(1);
        }
        libc::fseek(in_, 0x14, libc::SEEK_SET);
        length = libc::fread(data.as_mut_ptr() as *mut c_void, 1, 1, in_);
        if length == 0 {
            libc::fprintf(stderr, c"fread failed at position 0x14\n".as_ptr());
            std::process::exit(1);
        }
        if data[0] != 0 {
            jet4 = 1;
            pg_size = 4096;
        }
        libc::fseek(in_, (pg * pg_size) as libc::c_long, libc::SEEK_SET);
        i = 0;
        loop {
            length = libc::fread(data.as_mut_ptr() as *mut c_void, 1, 16, in_);
            if length == 0 {
                break;
            }
            libc::snprintf(
                addr.as_mut_ptr(),
                std::mem::size_of_val(&addr),
                c"%06lx".as_ptr(),
                i,
            );
            if libc::strcmp(addr.as_ptr().add(3), c"000".as_ptr()) == 0
                || (jet4 == 0 && libc::strcmp(addr.as_ptr().add(3), c"800".as_ptr()) == 0)
            {
                libc::fprintf(stdout, c"-- Page 0x%04x (%d) --\n".as_ptr(), pg, pg);
                pg += 1;
            }
            libc::fprintf(stdout, c"%s  ".as_ptr(), addr.as_ptr());
            i += length as libc::c_ulong;

            j = 0;
            while (j as usize) < length {
                libc::fprintf(stdout, c"%02x ".as_ptr(), data[j as usize] as c_int);
                j += 1;
            }

            libc::fprintf(stdout, c"  |".as_ptr());

            j = 0;
            while (j as usize) < length {
                let ch = data[j as usize];
                let out = if libc::isprint(ch as c_int) != 0 {
                    ch as c_int
                } else {
                    b'.' as c_int
                };
                libc::fprintf(stdout, c"%c".as_ptr(), out);
                j += 1;
            }
            libc::fprintf(stdout, c"|\n".as_ptr());
        }

        0
    }
}
