//! `include/mdbprivate.h`
//!
//! Internal-only declarations (no `MDB_`/`mdb_` public prefix, or functions
//! used only within mdbtools). The implementations live in the `.c` file that
//! defines them, so the Rust translation re-exports from those modules:
//!   * `mdbi_rc4`                 -> [`crate::libmdb::rc4`]
//!   * `mdbi_register_backend2`   -> [`crate::libmdb::backend`]

pub use crate::libmdb::backend::mdbi_register_backend2;
pub use crate::libmdb::rc4::mdbi_rc4;
