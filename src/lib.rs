//! mdbtools - a Rust translation of the C library `mdbtools`,
//! for reading (and partially writing) MS Access database files.
//!
//! The crate mirrors the original C source layout one-to-one:
//!   * `include/mdbtools.h.in`  -> [`mdbtools`]   (shared types, enums, constants)
//!   * `include/mdbprivate.h`   -> [`mdbprivate`] (internal-only declarations)
//!   * `include/mdbsql.h`+`src/sql/mdbsql.c` -> [`sql::mdbsql`]
//!   * `src/libmdb/*.c`         -> [`libmdb`]
//!   * `src/odbc/*.c`           -> [`odbc`]
//!   * `src/extras/*.c`         -> [`extras`]
//!   * `src/fuzz/*.c`           -> [`fuzz`]
//!
//! Each original C function is translated to a single Rust function keeping the
//! original (non-idiomatic) name. GLib types/functions are provided by the
//! `fakeglib` shim (`src/libmdb/fakeglib.rs`, from `include/mdbfakeglib.h`).

#![allow(non_camel_case_types)]
#![allow(non_snake_case)]
#![allow(non_upper_case_globals)]
#![allow(dead_code)]
#![allow(unused_variables)]
#![allow(unused_mut)]
#![allow(unused_assignments)]
#![allow(unused_imports)]
#![allow(clippy::all)]

pub mod mdbtools;
pub mod mdbprivate;
pub mod libmdb;
pub mod sql;
pub mod odbc;
pub mod extras;
pub mod fuzz;
pub mod tools; // clap-based CLI subcommand implementations (one module per tool)
pub mod safe;  // lifetime-checked safe Rust wrapper API

// Re-export the core types and the glib shim at the crate root so that both the
// library modules and the standalone tool binaries can `use mdbtools::*`.
pub use crate::mdbtools::*;
pub use crate::libmdb::fakeglib;
