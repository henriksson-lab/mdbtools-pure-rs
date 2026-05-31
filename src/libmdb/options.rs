//! Translation of `src/libmdb/options.c`

use crate::mdbtools::*;
use std::sync::OnceLock;

/// Debug option bitmask, parsed once (lazily) from the `MDBOPTS` environment
/// variable. The C original used a TLS `unsigned long opts` guarded by a TLS
/// `int optset`; a process-global `OnceLock` is equivalent here (the source is
/// a process-wide env var) and lets `mdb_get_option` be a safe `fn` — the old
/// `static mut` pair required `unsafe`, which in turn forced every `mdb_debug!`
/// call site into an unsafe context.
static OPTS: OnceLock<u64> = OnceLock::new();

/// static void load_options(void)
fn load_options() -> u64 {
    *OPTS.get_or_init(|| {
        let mut opts: u64 = 0;
        if let Ok(s) = std::env::var("MDBOPTS") {
            for opt in s.split(':') {
                match opt {
                    "use_index" => {
                        eprint!("The 'use_index' argument was supplied to MDBOPTS environment variable. However, this feature requires the libmswstr library, which was not found when libmdb was compiled. As a result, the 'use_index' argument will be ignored.\n\nTo enable indexes, you will need to download libmswstr from https://github.com/leecher1337/libmswstr and then recompile libmdb. Note that the 'use_index' feature is largely untested, and may have unexpected results.\n\nTo suppress this warning, run the program again after removing the 'use_index' argument from the MDBOPTS environment variable.\n");
                    }
                    "no_memo" => {
                        eprint!("The 'no_memo' argument was supplied to MDBOPTS environment variable. This argument is deprecated, and has no effect.\n\nTo suppress this warning, run the program again after removing the 'no_memo' argument from the MDBOPTS environment variable.\n");
                    }
                    "debug_like" => opts |= MDB_DEBUG_LIKE as u64,
                    "debug_write" => opts |= MDB_DEBUG_WRITE as u64,
                    "debug_usage" => opts |= MDB_DEBUG_USAGE as u64,
                    "debug_ole" => opts |= MDB_DEBUG_OLE as u64,
                    "debug_row" => opts |= MDB_DEBUG_ROW as u64,
                    "debug_props" => opts |= MDB_DEBUG_PROPS as u64,
                    "debug_all" => {
                        opts |= MDB_DEBUG_LIKE as u64;
                        opts |= MDB_DEBUG_WRITE as u64;
                        opts |= MDB_DEBUG_USAGE as u64;
                        opts |= MDB_DEBUG_OLE as u64;
                        opts |= MDB_DEBUG_ROW as u64;
                        opts |= MDB_DEBUG_PROPS as u64;
                    }
                    _ => {}
                }
            }
        }
        opts
    })
}

/// Rust-format-string replacement for the C `mdb_debug(klass, fmt, ...)`
/// helper. Emits the formatted message to stderr (with an added trailing
/// newline, matching the C version's `fprintf(stderr, "\n")` after each
/// debug line) only when the matching debug option is enabled.
///
/// Used like:
/// ```ignore
/// mdb_debug!(MDB_DEBUG_OLE, "ole len = {} ole flags = {:02x}", ole_len, flags);
/// ```
#[macro_export]
macro_rules! mdb_debug {
    ($klass:expr, $($arg:tt)*) => {
        if $crate::libmdb::options::mdb_get_option($klass as u64) != 0 {
            eprintln!($($arg)*);
        }
    };
}

/// int mdb_get_option(unsigned long optnum)
pub fn mdb_get_option(optnum: u64) -> i32 {
    ((load_options() & optnum) > 0) as i32
}
