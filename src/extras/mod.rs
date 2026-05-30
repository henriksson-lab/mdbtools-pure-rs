//! `src/extras/*.c` - helper code used by the extra tools.
//! (`mdb-dump.c` is now the `mdbtools dump` subcommand; see `src/tools/dump.rs`.)
//!
//! `mdbsupport.{c,h}` provided runtime helpers (`dump_int`/`dump_long`/
//! `dump_string`) for C source emitted by the codegen tools; that generated C
//! is never compiled in this Rust port, so the module was removed as dead code.
