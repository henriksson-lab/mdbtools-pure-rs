//! Translation of `src/libmdb/version.c`

/// MDB_VERSION_NO from mdbver.h (configure.ac sets VERSION to 1.0.1)
const MDB_VERSION_NO: &[u8] = b"1.0.1";

/// const char *mdb_get_version()
///
/// Returns the version string as static bytes (without a trailing NUL).
pub fn mdb_get_version() -> &'static [u8] {
    MDB_VERSION_NO
}
