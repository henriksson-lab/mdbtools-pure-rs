//! `parsecsv` subcommand (original `mdb-parsecsv`).
//!
//! Converts a CSV (from an existing database) to a C file: input `FOO.txt`,
//! output `FOO.c`, generating an array of type `FOO`.
//!
//! Ported from `mdbtools/src/util/mdb-parsecsv.c` (orphaned reference:
//! `src/util/mdb-parsecsv.rs`). Positional: `<input>` (extension `.txt` assumed).

use std::fs::File;
use std::io::{BufWriter, Read, Write};

const BUFFERSIZE: usize = 4096;
const LF: u8 = 10;
const NL: u8 = 13;

#[derive(clap::Args, Debug)]
pub struct Args {
    /// Input file (assumed extension .txt)
    #[arg(value_name = "file")]
    file: String,
}

/// void copy_header(FILE *f)
fn copy_header<W: Write>(f: &mut W) {
    let _ = f.write_all(b"/******************************************************************/\n");
    let _ = f.write_all(b"/* THIS IS AN AUTOMATICALLY GENERATED FILE.  DO NOT EDIT IT!!!!!! */\n");
    let _ = f.write_all(b"/******************************************************************/\n");
}

pub fn run(args: Args) -> i32 {
    // `argv[1]`: input filename, used both for opening and printed verbatim
    // as the generated array's type name.
    let argv1_orig = args.file;

    eprintln!("mdb-parsecsv is deprecated and will disappear in a future version of mdbtools.");
    eprintln!("Please drop us a line if you have any use of it.");
    eprintln!("See https://github.com/mdbtools/mdbtools/issues/197");
    eprintln!();

    // The C code uses a fixed 128-byte buffer for txt_filename. We try the
    // bare filename first; on failure we append ".txt" and retry. The C
    // `argv[1]` value (used in %s for the generated identifier) is not
    // modified by the extension-strip code path; it remains the original
    // command-line argument.
    let mut txt_filename = argv1_orig.clone();
    let argv1_typename = argv1_orig.clone();
    let txt_open = match File::open(&txt_filename) {
        Ok(f) => Some(f),
        Err(_) => {
            txt_filename.push_str(".txt");
            File::open(&txt_filename).ok()
        }
    };
    let mut txtfile = match txt_open {
        Some(f) => f,
        None => return 1,
    };

    if super::util::same_file(&txt_filename, &format!("{}.c", argv1_orig)) {
        return 1;
    }
    let cfile = match File::create(format!("{}.c", argv1_orig)) {
        Ok(f) => f,
        Err(e) => return super::util::report_error(e),
    };
    let mut cfile = super::util::CheckedWriter::new(BufWriter::new(cfile));

    copy_header(&mut cfile);
    let _ = cfile.write_all(b"\n");
    let _ = cfile.write_all(b"#include <stdio.h>\n");
    let _ = cfile.write_all(b"#include \"types.h\"\n");
    let _ = cfile.write_all(b"#include \"mdbsupport.h\"\n");
    let _ = cfile.write_all(b"\n");

    let _ = writeln!(
        cfile,
        "const {} {}_array [] = {{",
        argv1_typename, argv1_typename
    );

    // Read entire txt file into a byte buffer to make fgetc trivial.
    let mut all = Vec::new();
    if txtfile.read_to_end(&mut all).is_err() {
        return 1;
    }
    let mut count = 0usize;
    for input in all.split(|b| matches!(*b, b'\r' | b'\n')) {
        if !input.is_empty() {
            if count != 0 {
                let _ = cfile.write_all(b",\n");
            }
            // "{\t\t\t\t/* %6d */\n\t" — 6-wide right-justified.
            let _ = write!(cfile, "{{\t\t\t\t/* {:>6} */\n\t", count);
            let mut instring = false;
            let mut lastcomma = false;
            for &ch in input {
                if instring {
                    if ch == b'\\' {
                        let _ = cfile.write_all(b"\\\\");
                    } else if ch == LF {
                        let _ = cfile.write_all(b"\\n");
                    } else if ch != NL {
                        let _ = cfile.write_all(&[ch]);
                    }
                    if ch == b'"' {
                        instring = false;
                        lastcomma = false;
                    }
                } else {
                    match ch {
                        b',' => {
                            if lastcomma {
                                let _ = cfile.write_all(b"\"\"");
                            }
                            let _ = cfile.write_all(b",\n\t");
                            lastcomma = true;
                        }
                        b'"' => {
                            let _ = cfile.write_all(&[ch]);
                            lastcomma = false;
                            instring = true;
                        }
                        _ => {
                            let _ = cfile.write_all(&[ch]);
                            lastcomma = false;
                        }
                    }
                }
            }
            if lastcomma {
                let _ = cfile.write_all(b"\"\"\n");
            }
            let _ = cfile.write_all(b"\n}");
            count += 1;
        }
    }

    let _ = cfile.write_all(b"\n};\n");
    let _ = write!(
        cfile,
        "\nconst int {}_array_length = {};\n",
        argv1_typename, count
    );

    if cfile.status() != 0 {
        return 1;
    }

    outputln!("count = {}", count);

    0
}
