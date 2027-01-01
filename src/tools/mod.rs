//! Implementations of the CLI tools, one module per original mdbtools binary.
//!
//! Each module exposes:
//!   * `pub struct Args` deriving [`clap::Args`] — the subcommand's arguments
//!     (mirroring the original tool's flags), and
//!   * `pub fn run(args: Args) -> i32` — the tool's logic, returning an exit code.
//!
//! The unified binary (`src/bin/mdbtools.rs`) wires each module into a clap
//! subcommand and dispatches to its `run`.

// The frontends are callable from other Rust code. A closed pipe must
// report a command failure instead of unwinding through the caller.
macro_rules! output {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        if write!(std::io::stdout().lock(),$($arg)*).is_err(){return 1;}
    }};
}
macro_rules! outputln {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        if writeln!(std::io::stdout().lock(),$($arg)*).is_err(){return 1;}
    }};
}
macro_rules! eprintln {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _=writeln!(std::io::stderr().lock(),$($arg)*);
    }};
}
macro_rules! eprint {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _=write!(std::io::stderr().lock(),$($arg)*);
    }};
}
mod util;

// mdb-* user tools
pub mod array; // mdb-array
pub mod count; // mdb-count
pub mod dump;
pub mod export; // mdb-export
pub mod header; // mdb-header
pub mod import; // mdb-import
pub mod json; // mdb-json
pub mod parsecsv; // mdb-parsecsv
pub mod prop; // mdb-prop
pub mod queries; // mdb-queries
pub mod schema; // mdb-schema
pub mod sql; // mdb-sql
pub mod tables; // mdb-tables
pub mod ver; // mdb-ver // extras/mdb-dump

// low-level debug tools
pub mod prcat;
pub mod prdata;
pub mod prdump;
pub mod prfreemap;
pub mod prindex;
pub mod prkkd;
pub mod prole;
pub mod prtable;
pub mod sargtest;
pub mod updrow;
