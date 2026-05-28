//! `src/libmdb/*.c` - the core MDB library.

pub mod backend;
pub mod catalog;
pub mod data;
pub mod dump;
pub mod fakeglib; // include/mdbfakeglib.h + src/libmdb/fakeglib.c
pub mod file;
pub mod iconv;
pub mod index;
pub mod like;
pub mod map;
pub mod money;
pub mod options;
pub mod props;
pub mod rc4;
pub mod sargs;
pub mod stats;
pub mod table;
pub mod version;
pub mod worktable;
pub mod write;
