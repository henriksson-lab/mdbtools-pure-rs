//! `src/libmdb/*.c` - the core MDB library.

pub mod fakeglib; // include/mdbfakeglib.h + src/libmdb/fakeglib.c
pub mod version;
pub mod file;
pub mod catalog;
pub mod table;
pub mod data;
pub mod money;
pub mod dump;
pub mod backend;
pub mod sargs;
pub mod index;
pub mod stats;
pub mod like;
pub mod write;
pub mod map;
pub mod props;
pub mod worktable;
pub mod options;
pub mod iconv;
pub mod rc4;
