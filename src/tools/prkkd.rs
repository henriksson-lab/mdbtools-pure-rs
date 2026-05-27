//! `prkkd` subcommand — KKD dumper.
//!
//! The entire body of the C `main()` is guarded by `#if 0`, so the program
//! simply returns 0. We preserve the original CLI shape (`<database> <table>`)
//! by accepting optional positionals that are otherwise ignored.

/// prkkd: usage in C is `<file> <table>`, but the real body is `#if 0`, so it
/// just returns 0 regardless of arguments.
#[derive(clap::Args, Debug)]
pub struct Args {
    /// Database file (unused; body is `#if 0` in the C source)
    pub database: Option<String>,
    /// Table name (unused; body is `#if 0` in the C source)
    pub table: Option<String>,
}

pub fn run(_args: Args) -> i32 {
    // #if 0
    //     MdbHandle *mdb;
    //     MdbTableDef *table;
    //     ...
    //     mdb_kkd_dump(table->entry);
    //     mdb_close(mdb);
    // #endif
    0
}
