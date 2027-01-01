//! `dump` subcommand (original `mdb-dump`, from `src/extras/mdb-dump.c`).
//!
//! Utility program to make a hex dump of a binary file (such as an mdb file).
//!
//! Ported from `mdbtools/src/extras/mdb-dump.c` (orphaned reference:
//! `src/extras/mdb-dump.rs`). Positionals: `<database> [<page>]`
//! (page may be `0x`-hex or decimal).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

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
    let mut data: [u8; 17] = [0; 17];
    let mut length: usize;
    let mut pg: u64 = 0;
    let mut jet4: i32 = 0;
    let mut pg_size: i32 = 2048;

    eprintln!("mdb-hexdump is deprecated and will disappear in a future version of mdbtools.");
    eprintln!("Please drop us a line if you have any use of it.");
    eprintln!("See https://github.com/mdbtools/mdbtools/issues/197");
    eprintln!();

    if let Some(arg2) = args.page.as_deref() {
        let parsed = if let Some(hex) = arg2.strip_prefix("0x") {
            for ch in hex.chars() {
                outputln!("char {ch}");
            }
            u32::from_str_radix(hex, 16)
        } else {
            arg2.parse::<u32>()
        };
        let Ok(value) = parsed else {
            return 1;
        };
        pg = u64::from(value);
    }
    outputln!("page num {}", pg);

    let mut in_ = match File::open(&args.filename) {
        Ok(f) => f,
        Err(_) => {
            eprintln!("Couldn't open file {}", args.filename);
            return 1;
        }
    };

    if in_.seek(SeekFrom::Start(0x14)).is_err() {
        eprintln!("fread failed at position 0x14");
        return 1;
    }
    match in_.read(&mut data[..1]) {
        Ok(0) | Err(_) => {
            eprintln!("fread failed at position 0x14");
            return 1;
        }
        Ok(_) => {}
    }
    if data[0] != 0 {
        jet4 = 1;
        pg_size = 4096;
    }
    if in_.seek(SeekFrom::Start(pg * pg_size as u64)).is_err() {
        return 1;
    }
    let mut i: u64 = 0;
    loop {
        // Read up to 16 bytes; C uses fread(.,1,16,..) which returns count.
        let mut total = 0usize;
        while total < 16 {
            match in_.read(&mut data[total..16]) {
                Ok(0) => break,
                Ok(n) => total += n,
                Err(e) => return super::util::report_error(e),
            }
        }
        length = total;
        if length == 0 {
            break;
        }
        // "%06lx" of i, then check last 3 hex chars for "000" / "800".
        let addr = format!("{:06x}", i);
        let addr_tail = &addr[addr.len() - 3..];
        if addr_tail == "000" || (jet4 == 0 && addr_tail == "800") {
            outputln!("-- Page 0x{:04x} ({}) --", pg, pg);
            pg += 1;
        }
        output!("{}  ", addr);
        i += length as u64;

        for &byte in &data[..length] {
            output!("{:02x} ", byte);
        }

        output!("  |");

        for &byte in &data[..length] {
            let out = if (0x20..=0x7e).contains(&byte) {
                byte
            } else {
                b'.'
            };
            output!("{}", out as char);
        }
        outputln!("|");
    }

    0
}
