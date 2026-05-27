//! `parsecsv` subcommand (original `mdb-parsecsv`).
//!
//! Converts a CSV (from an existing database) to a C file: input `FOO.txt`,
//! output `FOO.c`, generating an array of type `FOO`.
//!
//! Ported from `mdbtools/src/util/mdb-parsecsv.c` (orphaned reference:
//! `src/util/mdb-parsecsv.rs`). Positional: `<input>` (extension `.txt` assumed).

use std::os::raw::{c_char, c_int, c_void};

use crate::mdbtools::libc_FILE;

const FILENAMESIZE: usize = 128;
const BUFFERSIZE: usize = 4096;
const LF: c_int = 10;
const NL: c_int = 13;
const C_TRUE: c_int = 1;
const C_FALSE: c_int = 0;

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Input file (assumed extension .txt)
    #[arg(value_name = "file")]
    file: String,
}

#[inline]
unsafe fn stdout_file() -> *mut libc_FILE {
    extern "C" {
        static mut stdout: *mut libc::FILE;
    }
    stdout
}
#[inline]
unsafe fn stderr_file() -> *mut libc_FILE {
    extern "C" {
        static mut stderr: *mut libc::FILE;
    }
    stderr
}

/// void copy_header(FILE *f)
unsafe fn copy_header(f: *mut libc_FILE) {
    libc::fprintf(f, c"/******************************************************************/\n".as_ptr());
    libc::fprintf(f, c"/* THIS IS AN AUTOMATICALLY GENERATED FILE.  DO NOT EDIT IT!!!!!! */\n".as_ptr());
    libc::fprintf(f, c"/******************************************************************/\n".as_ptr());
}

pub fn run(args: Args) -> i32 {
    unsafe {
        // `argv[1]`: input filename, used both for opening and printed verbatim
        // as the generated array's type name.
        let argv1 = std::ffi::CString::new(args.file).unwrap();

        let mut txt_filename: [c_char; FILENAMESIZE] = [0; FILENAMESIZE];
        let mut c_filename: [c_char; FILENAMESIZE] = [0; FILENAMESIZE];
        let txtfile: *mut libc_FILE;
        let cfile: *mut libc_FILE;
        let mut count: c_int;
        let mut input: [c_char; BUFFERSIZE] = [0; BUFFERSIZE];
        let mut location: c_int;
        let mut c: c_int;
        let mut instring: c_int;
        let mut lastcomma: c_int;
        let mut i: c_int;

        libc::fputs(c"mdb-parsecsv is deprecated and will disappear in a future version of mdbtools.\n".as_ptr(), stderr_file());
        libc::fputs(c"Please drop us a line if you have any use of it.\n".as_ptr(), stderr_file());
        libc::fputs(c"See https://github.com/mdbtools/mdbtools/issues/197\n".as_ptr(), stderr_file());
        libc::fputs(c"\n".as_ptr(), stderr_file());

        libc::strcpy(txt_filename.as_mut_ptr(), argv1.as_ptr());
        let mut txtfile_tmp = libc::fopen(txt_filename.as_ptr(), c"r".as_ptr());
        if txtfile_tmp.is_null() {
            libc::strcat(txt_filename.as_mut_ptr(), c".txt".as_ptr());
            txtfile_tmp = libc::fopen(txt_filename.as_ptr(), c"r".as_ptr());
            if txtfile_tmp.is_null() {
                return 1;
            }
        } else {
            /* strip away extension */
            i = libc::strlen(txt_filename.as_ptr()) as c_int;
            while i > 0 && txt_filename[i as usize] != b'.' as c_char {
                i -= 1;
            }
            if txt_filename[i as usize] == b'.' as c_char {
                txt_filename[i as usize] = b'\0' as c_char;
            }
        }
        txtfile = txtfile_tmp;

        libc::strcpy(c_filename.as_mut_ptr(), argv1.as_ptr());
        libc::strcat(c_filename.as_mut_ptr(), c".c".as_ptr());

        cfile = libc::fopen(c_filename.as_ptr(), c"w".as_ptr());

        copy_header(cfile);
        libc::fprintf(cfile, c"\n".as_ptr());
        libc::fprintf(cfile, c"#include <stdio.h>\n".as_ptr());
        libc::fprintf(cfile, c"#include \"types.h\"\n".as_ptr());
        libc::fprintf(cfile, c"#include \"mdbsupport.h\"\n".as_ptr());
        libc::fprintf(cfile, c"\n".as_ptr());

        libc::fprintf(cfile, c"const %s %s_array [] = {\n".as_ptr(), argv1.as_ptr(), argv1.as_ptr());

        c = 0;
        count = 0;
        while c != -1 {
            location = 0;
            libc::memset(input.as_mut_ptr() as *mut c_void, 0, BUFFERSIZE);
            loop {
                c = libc::fgetc(txtfile);
                if c == NL {
                    break;
                }
                if c == -1 {
                    break;
                }
                input[location as usize] = c as c_char;
                location += 1;
            }
            input[location as usize] = b'\0' as c_char;
            if location > 0 {
                if count != 0 {
                    libc::fprintf(cfile, c",\n".as_ptr());
                }
                libc::fprintf(cfile, c"{\t\t\t\t/* %6d */\n\t".as_ptr(), count);
                instring = C_FALSE;
                lastcomma = C_FALSE;
                i = 0;
                while i < location {
                    if instring != 0 {
                        if input[i as usize] == b'\\' as c_char {
                            libc::fprintf(cfile, c"\\\\".as_ptr());
                        } else if input[i as usize] as c_int == LF {
                            libc::fprintf(cfile, c"\\n".as_ptr());
                        } else if input[i as usize] as c_int != NL {
                            libc::fprintf(cfile, c"%c".as_ptr(), input[i as usize] as c_int);
                        }
                        if input[i as usize] == b'"' as c_char {
                            instring = C_FALSE;
                            lastcomma = C_FALSE;
                        }
                    } else {
                        match input[i as usize] as u8 {
                            b',' => {
                                if lastcomma != 0 {
                                    libc::fprintf(cfile, c"\"\"".as_ptr());
                                }
                                libc::fprintf(cfile, c",\n\t".as_ptr());
                                lastcomma = C_TRUE;
                            }
                            b'"' => {
                                libc::fprintf(cfile, c"%c".as_ptr(), input[i as usize] as c_int);
                                lastcomma = C_FALSE;
                                instring = C_TRUE;
                            }
                            _ => {
                                libc::fprintf(cfile, c"%c".as_ptr(), input[i as usize] as c_int);
                                lastcomma = C_FALSE;
                            }
                        }
                    }
                    i += 1;
                }
                if lastcomma != 0 {
                    libc::fprintf(cfile, c"\"\"\n".as_ptr());
                }
                libc::fprintf(cfile, c"\n}".as_ptr());
                count += 1;
            }
            c = libc::fgetc(txtfile);
        }

        libc::fprintf(cfile, c"\n};\n".as_ptr());
        libc::fprintf(cfile, c"\nconst int %s_array_length = %d;\n".as_ptr(), argv1.as_ptr(), count);

        libc::fclose(txtfile);
        libc::fclose(cfile);

        libc::fprintf(stdout_file(), c"count = %d\n".as_ptr(), count);

        0
    }
}
